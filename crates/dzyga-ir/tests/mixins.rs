//! Errors in mixins that are seen before the run.

use dzyga_ir::lower;
use dzyga_syntax::{Sources, parse};

/// The code each error points to, and its text.
fn errors(source: &str) -> Vec<(&str, String)> {
    let lowered = lower(&parse(source).unwrap_or_else(|e| panic!("{e:?}\n{source}")));
    let errors = lowered.program.err().unwrap_or(lowered.type_errors);
    let errors = errors.into_iter();
    let errors = errors.map(|e| (&source[e.span.start..e.span.end], e.message));
    errors.collect()
}

/// There is exactly one error, it points to `place` and has all these words.
#[track_caller]
fn check_error(source: &str, place: &str, words: &[&str]) {
    let errors = errors(source);
    let [(found, message)] = errors.as_slice() else {
        panic!("{errors:?}\n{source}");
    };
    assert_eq!(*found, place, "{message}\n{source}");
    for word in words {
        assert!(
            message.contains(word),
            "no {word:?} in {message:?}\n{source}"
        );
    }
}

#[track_caller]
fn check_ok(source: &str) {
    let lowered = lower(&parse(source).unwrap());
    let errors = lowered.program.err().unwrap_or_default();
    if let Some(error) = errors.iter().chain(&lowered.type_errors).next() {
        panic!("{}", error.render(&Sources::one("test", source)));
    }
}

/// The method `hello` with this body.
fn hello(body: &str) -> String {
    format!("def hello : String\n{body}\nend")
}

const NAMED: &str = "mixin Named\n  def hello : String\n    \"hi\"\n  end\nend\n";
const SHAPE: &str = "mixin Shape\n  abstract def area : Int\nend\n";

// Declaration

#[test]
fn taken_name() {
    for other in [
        "class Shape\nend",
        "module Shape\nend",
        "Shape = 5",
        "mixin Shape\nend",
    ] {
        let source = format!("mixin Shape\nend\n{other}");
        let errors = errors(&source);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].1.contains("`Shape`"), "{errors:?}");
    }
}

#[test]
fn mixin_as_a_value() {
    let is_mixin = "`Shape` is a mixin";
    check_error("mixin Shape\nend\nx = Shape", "Shape", &[is_mixin]);
    let source = "mixin Shape\nend\nclass Square < Shape\nend";
    check_error(source, "Shape", &[is_mixin, "`include Shape`"]);
    let source = "mixin Shape\nend\nShape.new";
    let errors = errors(source);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].0.starts_with("Shape"), "{errors:?}");
    assert!(errors[0].1.contains(is_mixin), "{errors:?}");
}

#[test]
fn mixin_instead_of_an_error() {
    let source = "mixin Shape\nend\ndef f raises Shape\nend";
    check_error(source, "Shape", &["`Shape` is a mixin"]);
    let source = "mixin Shape\nend\ndef f\n  raise Shape\nend";
    let errors = errors(source);
    assert!(errors[0].1.contains("a mixin"), "{errors:?}");
}

// `include`

#[test]
fn repeated_include() {
    let source = format!("{NAMED}class User\n  include Named\n  include Named\nend");
    check_error(&source, "Named", &["mixin `Named`", "class `User`"]);
    let errors = lower(&parse(&source).unwrap()).program.unwrap_err();
    assert_eq!(errors[0].span.start, source.rfind("Named").unwrap());
}

#[test]
fn not_a_mixin() {
    let source = "module Shop\nend\nclass User\n  include Shop\nend";
    check_error(source, "Shop", &["`Shop` is a module"]);
    let source = "class User\n  include Nope\nend\nputs User.new.size";
    check_error(source, "Nope", &["there is no mixin `Nope`"]);
    let source = "class User\n  include Comparabl::Nope\nend";
    check_error(source, "Comparabl::Nope", &["`Comparabl`"]);
    let source = "class User\n  include String\nend";
    check_error(source, "String", &["a built-in type"]);
    let source = "class Base\nend\nstruct User\n  include Base\nend";
    check_error(source, "Base", &["`Base` is a class"]);
}

#[test]
fn circle() {
    let source = "mixin A\n  include B\nend\nmixin B\n  include A\nend\nclass C\n  include A\nend";
    check_error(source, "A", &["mixin `A` includes itself"]);
    let source = "mixin A\n  include A\nend";
    check_error(source, "A", &["mixin `A` includes itself"]);
}

#[test]
fn long_chain() {
    let mut source = String::from("mixin M0\n  def hello : Int\n    1\n  end\nend\n");
    for i in 1..300 {
        source += &format!("mixin M{i}\n  include M{}\nend\n", i - 1);
    }
    source += "class C\n  include M299\nend\nputs C.new.hello";
    check_ok(&source);
}

// What is visible in a mixin

#[test]
fn name_from_the_type() {
    for code in ["puts name", "puts self.name"] {
        let source = format!(
            "mixin Greeting\n  def hello\n    {code}\n  end\nend\n\
             class User\n  include Greeting\n  name : String\nend\n\
             class Dog\n  include Greeting\n  name : String\nend"
        );
        let errors = errors(&source);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].0.ends_with("name"), "{errors:?}");
        assert!(errors[0].1.contains("`abstract def name`"), "{errors:?}");
    }
}

#[test]
fn unused_mixin_is_checked() {
    let source = "mixin A\n  def hello\n    puts sise\n  end\nend";
    check_error(source, "sise", &["`sise`"]);
    let source = "mixin A\n  def hello : Int\n    \"a\"\n  end\nend";
    check_error(source, "\"a\"", &["`Int`", "`String`"]);
}

#[test]
fn type_error_is_reported_once() {
    let source = "mixin A\n  size : Int = \"a\"\n  def hello : Int\n    \"b\"\n  end\nend\n\
                  class B\n  include A\nend\nstruct C\n  include A\nend";
    let errors = errors(source);
    let places: Vec<&str> = errors.iter().map(|(place, _)| *place).collect();
    assert_eq!(places, ["\"a\"", "\"b\""], "{errors:?}");
}

#[test]
fn warnings_are_not_repeated() {
    let source = "mixin A\n  def f(n : Int) : Int\n    case n\n      in _ then 1\n      in 5 then 2\n    \
                  end\n  end\nend\nclass B\n  include A\nend\nclass C\n  include A\nend";
    let warnings = lower(&parse(source).unwrap()).warnings;
    assert_eq!(warnings.len(), 1, "{warnings:?}");
}

// Fields

#[test]
fn field_is_missing_in_new() {
    let source = "mixin A\n  created_at : Int\nend\n\
                  class User\n  include A\n  name : String\nend\nUser.new(name: \"Anya\")";
    let errors = errors(source);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].0.starts_with("User.new"), "{errors:?}");
    assert!(errors[0].1.contains("created_at"), "{errors:?}");
}

const COUNTED: &str = "mixin Counted\n  count : Int = 0\nend\n";

#[test]
fn write_in_the_type() {
    let source =
        format!("{COUNTED}class User\n  include Counted\n  def f\n    count = 5\n  end\nend");
    check_error(&source, "count", &["mixin `Counted`", "`self.count"]);
    let source = format!(
        "{COUNTED}class User\n  include Counted\n  def f\n    [1].each {{ |count| puts count }}\n  \
         end\nend"
    );
    check_error(&source, "count", &["`count`", "mixin `Counted`"]);
}

#[test]
fn another_type_of_a_field() {
    let source = "mixin A\n  pool : Int = 5\nend\nclass User\n  include A\n  pool : Float = 5\nend";
    check_error(source, "pool : Float = 5", &["mixin `A`", "`pool : Int`"]);
}

#[test]
fn one_field_twice() {
    let titled = "mixin Named\n  name : String\nend\nmixin Titled\n  name : String\nend\n";
    let source = format!("{titled}class User\n  include Named\n  include Titled\nend");
    let words = ["`name`", "mixin `Named`", "mixin `Titled`"];
    check_error(&source, "Titled", &words);
    let source = format!("{titled}mixin Both\n  include Named\n  include Titled\nend");
    check_error(&source, "Titled", &words);

    let source = "class Base\n  name : String\nend\nmixin Named\n  name : String\nend\n\
                  class User < Base\n  include Named\nend";
    check_error(source, "Named", &["`name`", "class `Base`"]);

    // The same mixin.
    check_ok(
        "mixin Named\n  name : String = \"\"\nend\nmixin A\n  include Named\nend\n\
         mixin B\n  include Named\nend\nclass User\n  include A\n  include B\nend",
    );
    // A mixin gives another value to the field it has already got.
    check_ok(
        "mixin Named\n  name : String\nend\n\
         mixin A\n  include Named\n  name : String = \"a\"\nend\nclass User\n  include A\nend",
    );
}

// Methods

#[test]
fn another_signature() {
    let source = "mixin Named\n  def hello(to : String) : String\n    to\n  end\nend\n\
                  class User\n  include Named\n  def hello : String\n    \"a\"\n  end\nend";
    let errors = errors(source);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].0.starts_with("def hello : String"), "{errors:?}");
    let need = "mixin `Named`: `def hello(to : String) : String`";
    assert!(errors[0].1.contains(need), "{errors:?}");
}

#[test]
fn another_signature_of_two_mixins() {
    let source = format!(
        "{NAMED}mixin Polite\n  def hello : Int\n    1\n  end\nend\n\
         class User\n  include Named\n  include Polite\nend"
    );
    let words = ["`hello`", "mixin `Named`", "mixin `Polite`"];
    check_error(&source, "Polite", &words);
}

#[test]
fn field_named_like_a_method() {
    let source = format!("{NAMED}class User\n  include Named\n  hello : String = \"a\"\nend");
    check_error(&source, "hello : String = \"a\"", &["mixin `Named`"]);
}

// `private`

const SECRET: &str = "mixin Safe\n  private token : Int = 1\n  private def secret : Int\n    \
                      token\n  end\nend\n";

#[test]
fn private_is_not_visible_in_the_type() {
    for name in ["secret", "token"] {
        let source =
            format!("{SECRET}class User\n  include Safe\n  def f\n    puts {name}\n  end\nend");
        check_error(&source, name, &[name, "mixin `Safe`", "`private`"]);
        let source = format!("{SECRET}class User\n  include Safe\nend\nputs User.new.{name}");
        let errors = errors(&source);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].1.contains("mixin `Safe`"), "{errors:?}");
    }
}

#[test]
fn private_name_is_taken() {
    let words = ["`secret`", "`private`", "mixin `Safe`"];
    let own = "def secret : Int\n    2\n  end";
    let source = format!("{SECRET}class User\n  include Safe\n  {own}\nend");
    check_error(&source, own, &words);
    // In another mixin and in the parent.
    let source = format!(
        "{SECRET}mixin Other\n  {own}\nend\nclass User\n  include Safe\n  include Other\nend"
    );
    check_error(&source, "Other", &words);
    let source = "mixin A\n  private token : Int = 1\nend\nmixin B\n  private token : Int = 1\nend\n\
                  class User\n  include A\n  include B\nend";
    check_error(source, "B", &["`token`", "mixin `A`", "mixin `B`"]);
    let source = format!("{SECRET}class User\n  include Safe\n  token : Int = 2\nend");
    check_error(&source, "token : Int = 2", &["`token`", "mixin `Safe`"]);
}

#[test]
fn mixin_does_not_see_private_of_the_type() {
    let source = "mixin A\n  def f\n    puts size\n  end\nend\n\
                  class User\n  include A\n  private size : Int = 1\nend";
    check_error(source, "size", &["`size`"]);
}

// `abstract def`

#[test]
fn no_abstract_method() {
    let source = format!("{SHAPE}class Room\n  include Shape\nend");
    let words = ["class `Room`", "mixin `Shape`", "`def area : Int`"];
    check_error(&source, "Shape", &words);
    let source = "mixin Shape\n  abstract def area : Int\n  abstract def name(n : Int) : String\nend\n\
                  struct Room\n  include Shape\nend";
    let words = ["`def area : Int`", "`def name(n : Int) : String`"];
    check_error(source, "Shape", &words);
}

#[test]
fn field_instead_of_an_abstract_method() {
    let class = |code: &str| format!("{SHAPE}class Room\n  include Shape\n  {code}\nend");
    check_ok(&class("area : Int = 1"));
    check_ok(&class("lazy area : Int = 1"));
    check_ok(&class("writable area : Int = 1"));
    let words = ["`Float`", "mixin `Shape`", "`def area : Int`"];
    check_error(&class("area : Float = 1"), "Float", &words);
    let missing = ["mixin `Shape`", "`def area : Int`"];
    check_error(&class("private area : Int = 1"), "Shape", &missing);

    let setter = "mixin A\n  abstract def name=(value : String)\n  abstract def to_s : String\n  \
                  abstract def hash : Int\nend\n";
    check_ok(&format!(
        "{setter}class User\n  include A\n  writable name : String\nend"
    ));
    check_ok(&format!(
        "{setter}struct User\n  include A\n  name : String\nend"
    ));
    let source = format!("{setter}class User\n  include A\n  name : String\nend");
    check_error(&source, "A", &["`def name=(value : String)`"]);
}

#[test]
fn abstract_method_from_another_place() {
    let area = "def area : Int\n    1\n  end";
    let sized = format!("{SHAPE}mixin Sized\n  {area}\nend\nclass Base\n  {area}\nend\n");
    for class in [
        "class Room < Base\n  include Shape\nend",
        "class Room\n  include Shape\n  include Sized\nend",
        "class Room\n  include Sized\n  include Shape\nend",
        "mixin Both\n  include Sized\n  include Shape\nend\nclass Room\n  include Both\nend",
        "mixin Both\n  include Shape\n  include Sized\nend\nclass Room\n  include Both\nend",
        "mixin Solid\n  include Shape\nend\nstruct Room\n  include Solid\n  area : Int\nend",
    ] {
        check_ok(&format!("{sized}{class}"));
    }
    let source = format!("{SHAPE}mixin Solid\n  include Shape\nend");
    check_ok(&source);
    check_error(
        &format!("{source}\nclass Room\n  include Solid\nend"),
        "Solid",
        &["mixin `Shape`", "`def area : Int`"],
    );
}

#[test]
fn another_signature_of_an_abstract_method() {
    let class = |code: &str| format!("{SHAPE}class Room\n  include Shape\n  {code}\nend");
    let source = class("def area : Float\n    1.5\n  end");
    check_error(&source, "Float", &["mixin `Shape`", "`def area : Int`"]);
    let code = "private def area : Int\n    1\n  end";
    let source = class(code);
    let errors = errors(&source);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        code.contains(errors[0].0) && errors[0].0 != "Shape",
        "{errors:?}"
    );
    assert!(errors[0].1.contains("mixin `Shape`"), "{errors:?}");

    let source = format!(
        "class Base\n  def area : Float\n    1.5\n  end\nend\n{SHAPE}\
         class Room < Base\n  include Shape\nend"
    );
    check_error(
        &source,
        "Shape",
        &["class `Base`", "mixin `Shape`", "`area`"],
    );
}

// `super`

#[test]
fn nothing_after_the_mixin() {
    let named = format!("mixin Named\n{}\nend\n", hello("super"));
    let source = format!("{named}class User\n  include Named\nend");
    check_error(&source, "super", &["`hello`", "class `User`"]);
    // Alone it is right: another type can have such a method.
    check_ok(&named);
    let source = format!(
        "{named}class Base\n{}\nend\nclass User < Base\n  include Named\nend",
        hello("\"a\"")
    );
    check_ok(&source);
}

#[test]
fn abstract_method_is_not_for_super() {
    let source =
        format!("{SHAPE}class Room\n  include Shape\n  def area : Int\n    super\n  end\nend");
    check_error(&source, "super", &["`area`"]);
}

#[test]
fn no_parent_and_no_mixins() {
    for kind in ["class", "struct"] {
        let source = format!("{kind} User\n{}\nend", hello("super"));
        check_error(&source, "super", &["has no parent"]);
    }
}

// Structs

#[test]
fn mixin_in_a_struct() {
    let source = "mixin A\n  lazy total : Int = 5\nend\nstruct Point\n  include A\nend";
    check_error(source, "A", &["`struct`", "`lazy"]);
    let source = "mixin A\n  with : Int = 5\nend\nstruct Point\n  include A\nend";
    check_error(source, "A", &["`with`"]);
    let source = "mixin A\n  other : Point\nend\nstruct Point\n  include A\nend";
    check_error(source, "A", &["struct `Point` ends up inside itself"]);
    let source = "mixin A\n  x : Int = 0\n  def later : (() -> nil)\n    ->() { x = 5 }\n  end\nend\n\
                  struct Point\n  include A\nend";
    check_error(source, "x", &["`x`", "a copy of the struct"]);
}

// Types

const SQUARES: &str = "mixin Shape\n  abstract def area : Int\nend\n\
                       struct Square\n  include Shape\n  area : Int\nend\n\
                       class Room\n  include Shape\n  area : Int\nend\n\
                       class Hall < Room\nend\n\
                       class Dog\nend\n\
                       struct Point\n  x : Int\nend\n\
                       def show(s : Shape) : Int\n  s.area\nend\n";

#[test]
fn only_a_type_with_the_mixin_fits() {
    for value in [
        "Square.new(area: 1)",
        "Room.new(area: 1)",
        "Hall.new(area: 1)",
    ] {
        check_ok(&format!("{SQUARES}puts show({value})\nx : Shape = {value}"));
        check_ok(&format!("{SQUARES}list : Array(Shape) = [{value}]"));
    }
    for (value, ty) in [
        ("Dog.new", "`Dog`"),
        ("Point.new(x: 1)", "`Point`"),
        ("5", "`Int`"),
        ("nil", "`nil`"),
    ] {
        let source = format!("{SQUARES}puts show({value})");
        check_error(&source, value, &["`Shape`", ty]);
    }
    let source = format!("{SQUARES}def f(s : Shape)\n  puts s.size\nend");
    let errors = errors(&source);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].1.contains("`size`"), "{errors:?}");
}

#[test]
fn object_with_a_mixin_in_a_constant() {
    let source = format!("{SQUARES}module A\n  X : Shape = Room.new(area: 1)\nend");
    let errors = errors(&source);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].1.contains("`Room`"), "{errors:?}");
}

#[test]
fn branches() {
    let case = |ty: &str, branches: &str| {
        format!("{SQUARES}def f(x : {ty}) : Int\n  case x\n{branches}\n  end\nend")
    };
    for (ty, branches) in [
        ("Shape", "  in s : Shape then s.area"),
        ("Square", "  in s : Shape then s.area"),
        ("Room?", "  in s : Shape then s.area\n  in nil then 0"),
        (
            "Shape",
            "  in r : Room then r.area\n  in Square(area: a) then a\n  in s : Shape then 0",
        ),
        (
            "Shape",
            "  in Square(area: 1) then 0\n  in Square(area: a) then a\n  in _ then 0",
        ),
    ] {
        check_ok(&case(ty, branches));
    }
    let source = case(
        "Shape",
        "  in r : Room then r.area\n  in Square(area: a) then a",
    );
    let errors = errors(&source);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].1.contains("_ : Shape"), "{errors:?}");

    for (ty, branch, place) in [
        ("Int", "in s : Shape", "Shape"),
        ("Dog", "in s : Shape", "Shape"),
        ("Shape", "in d : Dog", "Dog"),
        ("Shape", "in Point(x: 1)", "Point"),
    ] {
        let source = case(ty, &format!("  {branch} then 1\n  in _ then 0"));
        check_error(&source, place, &["the branch has", &format!("`{ty}`")]);
    }
    let source = case("Shape", "  in s : Shpae then 1\n  in _ then 0");
    check_error(&source, "Shpae", &["`Shpae`"]);
    let source = case("Shape", "  in Shape then 1\n  in _ then 0");
    check_error(&source, "Shape", &["`in _ : Shape`"]);
    let source = case("Shape", "  in Shape(area: 1) then 1\n  in _ then 0");
    check_error(&source, "Shape", &["`Shape` is a mixin", "`in s : Shape`"]);
}

#[test]
fn comparison() {
    let compare =
        |a: &str, b: &str| format!("{SQUARES}def f(a : {a}, b : {b}) : Bool\n  a == b\nend");
    for (a, b) in [
        ("Square", "Room"),
        ("Shape", "Shape"),
        ("Shape", "Room"),
        ("Square", "Shape"),
        ("Hall", "Room"),
    ] {
        check_ok(&compare(a, b));
        check_ok(&compare(&format!("Array({a})"), &format!("Array({b})")));
    }
    for (a, b) in [("Square", "Point"), ("Shape", "Dog"), ("Shape", "Int")] {
        let errors = errors(&compare(a, b)).len();
        assert_eq!(errors, 1, "{a} {b}");
    }
}

#[test]
fn equality_without_hash() {
    let equal = "def ==(other : Shape) : Bool\n    true\n  end";
    let source = format!("mixin Shape\n  {equal}\nend\nstruct Point\n  include Shape\nend");
    check_error(&source, equal, &["`hash`"]);
}

// `Comparable`

#[test]
fn no_order() {
    let source = "class User\n  include Comparable\nend";
    let words = [
        "class `User`",
        "mixin `Comparable`",
        "`def <=>(other : User) : Int`",
    ];
    check_error(source, "Comparable", &words);
    check_ok("class User\n  include Comparable\n  def <=>(other : User) : Int\n    0\n  end\nend");
}

#[test]
fn comparable_as_a_type() {
    let start = "def max(a : Comparable, b : Comparable) : Comparable\n  a > b ? a : b\nend\n";
    check_ok(&format!("{start}max(1, 2.5)\nmax(\"a\", \"b\")"));
    check_ok(&format!(
        "{start}items : Array(Comparable) = [1, 2]\nitems.sort\nitems.max"
    ));
    for value in ["true", "nil", "[1]", ":a", "(1, 2)"] {
        check_error(&format!("{start}max(1, {value})"), value, &["`Comparable`"]);
    }
    let user = "class User\nend\n";
    check_error(
        &format!("{start}{user}max(1, User.new)"),
        "User.new",
        &["`Comparable`"],
    );
    // Only a number and a string have it, and only this mixin.
    let named = "mixin Named\nend\ndef show(x : Named)\nend\n";
    check_error(&format!("{named}show(1)"), "1", &["`Named`", "`Int`"]);
}

#[test]
fn own_comparable() {
    let own = "mixin Comparable\nend\ndef show(x : Comparable)\nend\n";
    check_error(&format!("{own}show(1)"), "1", &["`Comparable`", "`Int`"]);
    check_ok(&format!(
        "{own}class User\n  include Comparable\nend\nshow(User.new)"
    ));
    // The name is free for anything.
    check_ok("Comparable = 5\nputs Comparable");
    check_ok("class Comparable\nend\nputs Comparable.new");
}

/// The library is taken only by a program that names it.
#[test]
fn library_on_demand() {
    let names = |source: &str| {
        let program = lower(&parse(source).unwrap()).program.unwrap();
        let names = program.classes.iter().map(|class| class.name.to_string());
        names.collect::<Vec<_>>()
    };
    assert_eq!(names("class User\nend"), ["User"]);
    assert_eq!(
        names("class User\nend\ndef f(x : Comparable)\nend"),
        ["User", "Comparable"]
    );
}
