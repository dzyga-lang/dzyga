//! Extensions: which methods `extend` adds, who sees them and what is visible inside.

use std::io;

use dzyga_interp::{Env, Stop, run};
use dzyga_ir::{Ty, Types, block_methods, builtin_methods, lower_files};
use dzyga_syntax::{Sources, check_together, parse_one};

/// The errors before the run, each with its code, or the output and why the program stopped.
#[derive(Debug, PartialEq)]
enum End {
    Errors(Vec<(String, String)>),
    Output(String, Option<(String, String)>),
}

/// Runs `main.dzg` together with other files of the project.
#[track_caller]
fn launch(others: &[&str], main: &str) -> End {
    let mut sources = Sources::default();
    for (i, text) in others.iter().enumerate() {
        sources.add(format!("lib{i}.dzg"), *text);
    }
    sources.add("main.dzg", main);
    let trees = sources.files().iter().map(|file| {
        parse_one(&file.text, file.start).unwrap_or_else(|e| panic!("{}", e[0].render(&sources)))
    });
    let trees: Vec<_> = trees.collect();
    let show =
        |error: &dzyga_syntax::Error| (sources.text(error.span).to_string(), error.message.clone());
    if let Err(errors) = check_together(&trees) {
        return End::Errors(errors.iter().map(show).collect());
    }
    let lowered = lower_files(&trees, others.len(), &sources);
    let program = match lowered.program {
        Ok(program) if lowered.type_errors.is_empty() => program,
        Ok(_) => return End::Errors(lowered.type_errors.iter().map(show).collect()),
        Err(errors) => return End::Errors(errors.iter().map(show).collect()),
    };
    let mut out = Vec::new();
    let env = Env {
        sources: &sources,
        settings: &dzyga_interp::Settings::default(),
        args: Vec::new(),
        input: &mut io::empty(),
        out: &mut out,
        errors: &mut io::sink(),
    };
    let stop = run(&program, env).err().map(|stop| match stop {
        Stop::Panic(error) | Stop::Raised(error) => show(&error),
        stop => panic!("{stop:?}"),
    });
    End::Output(String::from_utf8(out).unwrap(), stop)
}

#[track_caller]
fn check_files(others: &[&str], main: &str, expected: &str) {
    let end = launch(others, main);
    assert_eq!(end, End::Output(expected.into(), None), "{main}");
}

#[track_caller]
fn check(source: &str, expected: &str) {
    check_files(&[], source, expected);
}

/// The errors before the run: each points at this code and has these words.
#[track_caller]
fn check_errors(others: &[&str], main: &str, expected: &[(&str, &[&str])]) {
    let End::Errors(errors) = launch(others, main) else {
        panic!("there are no errors: {main}");
    };
    assert_eq!(errors.len(), expected.len(), "{errors:?}\n{main}");
    for ((code, message), (place, words)) in errors.iter().zip(expected) {
        assert_eq!(code, place, "{message}\n{main}");
        for word in *words {
            assert!(message.contains(word), "no {word:?} in {message:?}\n{main}");
        }
    }
}

#[track_caller]
fn check_error(source: &str, code: &str, words: &[&str]) {
    check_errors(&[], source, &[(code, words)]);
}

/// The program is in a dynamic file, and it stops here.
#[track_caller]
fn check_panic(others: &[&str], main: &str, code: &str, words: &[&str]) {
    let end = launch(others, &format!("# dynamic\n{main}"));
    let End::Output(_, Some((place, message))) = end else {
        panic!("no panic: {end:?}\n{main}");
    };
    assert_eq!(place, code, "{message}\n{main}");
    for word in words {
        assert!(message.contains(word), "no {word:?} in {message:?}\n{main}");
    }
}

/// An error in an ordinary file and the same `panic` in a dynamic one.
#[track_caller]
fn check_both(others: &[&str], main: &str, code: &str, words: &[&str]) {
    check_errors(others, main, &[(code, words)]);
    check_panic(others, main, code, words);
}

/// `extend head` with these lines inside.
fn extend(head: &str, lines: &str) -> String {
    format!("extend {head}\n{lines}\nend\n")
}

/// `def head` with one line in the body.
fn def(head: &str, body: &str) -> String {
    format!("def {head}\n{body}\nend\n")
}

/// `extend head` with one method.
fn one(head: &str, method: &str, body: &str) -> String {
    extend(head, &def(method, body))
}

fn double() -> String {
    one("Int", "double : Int", "self * 2")
}

const USER: &str = "class User\n  name : String = \"Anya\"\n  writable theme : String = \"light\"\n  \
                    private token : String = \"secret\"\n  private def closed : Int\n    1\n  end\n\
                    end\nclass Admin < User\nend\n";

const DESCRIBED: &str = "mixin Described\n  abstract def describe : String\n  def hello : String\n    \
                         \"this is #{describe}\"\n  end\nend\n";

fn describe(ty: &str, body: &str) -> String {
    extend(
        ty,
        &format!("include Described\n{}", def("describe : String", body)),
    )
}

// The method

#[test]
fn built_in_types() {
    let double = double();
    check(
        &format!("{double}puts 5.double, 5.double.double, [1, 2].map(&:double)"),
        "10\n20\n[2, 4]\n",
    );
    check_files(
        &[],
        &format!("# dynamic\n{double}puts 5.double, [1, 2].map(&:double), 5.send(:double)"),
        "10\n[2, 4]\n10\n",
    );
    let source = one("Float", "half : Float", "self / 2")
        + &one("Symbol", "text : String", "\"<#{self}>\"")
        + &one(
            "Bool",
            "word : String",
            "if self then \"yes\" else \"no\" end",
        )
        + &one("String", "twice : String", "\"#{self}#{self}\"")
        + &one("Range", "total : Int", "self.reduce(0) { |a, b| a + b }")
        + "puts 5.0.half, :a.text, true.word, \"ab\".twice, (1..4).total";
    check(&source, "2.5\n<a>\nyes\nabab\n10\n");
}

#[test]
fn collections() {
    let second = one("Array", "second : T", "self[1]");
    check(&format!("{second}puts [5, 7].second + 1"), "8\n");
    check(&format!("{second}puts [[1], [2, 3]].second.second"), "3\n");
    check_error(
        &format!("{second}x : String = [5, 7].second"),
        "[5, 7].second",
        &["String", "Int"],
    );
    check_files(
        &[],
        &format!("# dynamic\n{second}puts [5, 7].second"),
        "7\n",
    );
    let flip = "flip : Hash(V, K)\nresult : Hash(V, K) = {}\nself.each { |k, v| result[v] = k }";
    let source = one("Hash", flip, "result") + &one("Set", "items : Array(T)", "self.to_a");
    check(
        &format!("{source}puts({{\"a\" => 1}}.flip, Set[1, 2].items)"),
        "{1 => \"a\"}\n[1, 2]\n",
    );
    // `T` of the array hides a type of the file.
    check(
        &format!("class T\nend\n{second}puts [5, 7].second + 1"),
        "8\n",
    );
    let add = one("Array", "add(item : T) : Array(T)", "self << item\nself");
    check_error(
        &format!("{add}[1].add(\"a\")"),
        "\"a\"",
        &["`T` is `Int` here"],
    );
}

#[test]
fn types_with_parameters() {
    let source = "class Box(T)\n  item : T\n  def get : T\n    item\n  end\nend\n\
                  class IntBox < Box(Int)\nend\n"
        .to_string()
        + &one("Box", "two : Array(T)", "[item, get]");
    check(
        &format!(
            "{source}puts Box(String).new(item: \"a\").two\nputs IntBox.new(item: 3).two[0] + 1"
        ),
        "[\"a\", \"a\"]\n4\n",
    );
}

#[test]
fn heir_of_a_class() {
    let label = one("User", "label : String", "\"<#{name}>\"");
    let call = "puts User.new.label, Admin.new(name: \"Oleh\").label";
    check(&format!("{USER}{label}{call}"), "<Anya>\n<Oleh>\n");
    check_files(
        &[],
        &format!(
            "# dynamic\n{USER}{label}{}",
            call.replace("puts ", "puts try ").replace(", ", ", try ")
        ),
        "<Anya>\n<Oleh>\n",
    );
}

#[test]
fn everything_an_ordinary_method_has() {
    let source = extend(
        "Int",
        &(def("plus(x : Int, y : Int = x + 1) : Int", "self + x + y")
            + &def("big : Int?", "if self > 9 then self else nil end")
            + &def(
                "up(&block : Int -> nil)",
                "for i in 1..self\ntry block.call(i)\nend",
            )),
    );
    let call = "x : Int? = 20\nputs 5.plus(1), 5.plus(1, y: 0), x?.big ?? 0, 5.big ?? 0, 20.big!\n\
                2.up { |i| puts i }\n5.big!";
    for start in ["", "# dynamic\n"] {
        let end = launch(&[], &format!("{start}{source}{call}"));
        let output = "8\n6\n20\n0\n20\n1\n2\n".to_string();
        let End::Output(out, Some((place, message))) = end else {
            panic!("{end:?}");
        };
        assert_eq!((out, &*place), (output, "5.big!"));
        assert!(message.contains("`big!`"), "{message}");
    }
    for (call, words) in [
        ("5.plus", ["plus", "x"]),
        ("5.plus(1, 2, 3)", ["plus", "3"]),
        ("5.plus(1) { |x| x }", ["plus", "block"]),
        ("5.up", ["up", "block"]),
    ] {
        let end = launch(&[], &format!("{source}{call}"));
        assert!(matches!(end, End::Errors(_)), "{call}: {end:?}");
        check_panic(&[], &format!("{source}{call}"), call, &words);
    }
}

#[test]
fn errors_of_a_method() {
    let source = "error Bad\nend\n".to_string()
        + &one(
            "Int",
            "risky : Int raises Bad",
            "raise Bad.new if self > 3\nself",
        );
    check(
        &format!(
            "{source}begin\nputs try 2.risky\nputs try 5.risky\nrescue Bad\nputs \"bad\"\nend"
        ),
        "2\nbad\n",
    );
    check_error(
        &format!("{source}puts 2.risky"),
        "2.risky",
        &["`try`", "Bad"],
    );
}

#[test]
fn through_self() {
    let user = "class User\n  def a : String\n    self.label\n  end\nend\n";
    let label = one("User", "label : String", "\"user\"");
    check(&format!("{user}{label}puts User.new.a"), "user\n");
    check_error(
        &format!("{}{label}", user.replace("self.", "")),
        "label",
        &["`self.label`"],
    );
}

#[test]
fn another_type() {
    let double = double();
    check_both(
        &[],
        &format!("{double}\"a\".double"),
        "\"a\".double",
        &["double", "String"],
    );
}

#[test]
fn private_method() {
    let source = extend(
        "Int",
        &format!(
            "{}private\n{}",
            def("open : Int", "helper + self.helper"),
            def("helper : Int", "self")
        ),
    );
    check(&format!("{source}puts 5.open"), "10\n");
    check_both(
        &[],
        &format!("{source}5.helper"),
        "5.helper",
        &["helper", "private"],
    );
    let respond = format!("# dynamic\n{source}puts 5.respond_to?(:open), 5.respond_to?(:helper)");
    check_files(&[], &respond, "true\nfalse\n");
}

// What is visible inside

#[test]
fn names_inside() {
    let source = extend(
        "User",
        &(def("label : String", "\"<#{name}>\"")
            + &def("twice : String", "f = ->() { \"#{name}#{label}\" }\nf.call")),
    );
    check(
        &format!("{USER}{source}puts User.new.label, User.new.twice"),
        "<Anya>\nAnya<Anya>\n",
    );
    let helper = def("helper(x : Int) : Int", "x + 1") + &one("Int", "up : Int", "helper(self)");
    check(&format!("{helper}puts 5.up"), "6\n");
    check_error(
        &format!("{USER}{}", one("User", "label : String", "name()")),
        "name()",
        &["`name` is a field"],
    );
}

#[test]
fn private_names_of_the_type() {
    for code in ["token", "self.token", "closed", "self.closed"] {
        let source = format!("{USER}{}", one("User", "label", code));
        let name = code.trim_start_matches("self.");
        for start in ["", "# dynamic\n"] {
            check_error(&format!("{start}{source}"), code, &[name, "private"]);
        }
    }
}

#[test]
fn writing_a_field() {
    let dark = one("User", "dark", "self.theme = \"dark\"");
    check(
        &format!("{USER}{dark}user = User.new\nuser.dark\nputs user.theme"),
        "dark\n",
    );
    let rename = one("User", "rename", "self.name = \"x\"");
    check_error(&format!("{USER}{rename}"), "self.name", &["name", "User"]);
    let call = format!("{USER}{rename}(try User.new).rename");
    check_panic(&[], &call, "self.name", &["name", "User"]);
    let bare = one("User", "rename", "theme = \"x\"");
    check_error(&format!("{USER}{bare}"), "theme", &["`self.theme`"]);
}

#[test]
fn a_struct_is_a_copy() {
    let source = "struct Point\n  x : Int\nend\n".to_string() + &one("Point", "move", "self.x = 5");
    check_error(&source, "self.x", &["copy"]);
    let call = format!("{source}p = Point.new(x: 1)\np.move");
    check_panic(&[], &call, "self.x", &["copy"]);
}

#[test]
fn methods_of_a_built_in_type_need_self() {
    check_error(&one("String", "a : Int", "size"), "size", &["`self.size`"]);
    check(
        &(one("String", "a : Int", "self.size") + "puts \"ab\".a"),
        "2\n",
    );
}

// Who sees it

#[test]
fn another_file() {
    let lib = double() + &def("twice(n : Int) : Int", "n.double");
    check_both(&[&lib], "5.double", "5.double", &["double"]);
    check_files(&[&lib], "puts twice(5)", "10\n");
    check(
        "puts 5.double\nextend Int\ndef double : Int\nself * 2\nend\nend",
        "10\n",
    );
}

#[test]
fn every_file_has_its_own() {
    let a = one("Int", "label : String", "\"a#{self}\"") + &def("of_a : String", "5.label");
    let b = one("Int", "label : String", "\"b#{self}\"") + &def("of_b : String", "5.label");
    check_files(&[&a, &b], "puts of_a, of_b", "a5\nb5\n");
    let (a, b) = (format!("# dynamic\n{a}"), format!("# dynamic\n{b}"));
    check_files(&[&a, &b], "# dynamic\nputs of_a, of_b", "a5\nb5\n");
}

#[test]
fn name_and_use() {
    let int = one("Int as TimeUnits", "minutes : Int", "self * 60");
    let float = one("Float as TimeUnits", "minutes : Float", "self * 60.0");
    let time = format!("{int}{float}");
    check_files(
        &[&time],
        "puts 5.minutes, 1.5.minutes\nuse TimeUnits",
        "300\n90.0\n",
    );
    check_files(
        &[&time, "use TimeUnits"],
        "# dynamic\nuse TimeUnits\nputs 5.minutes, 1.5.minutes",
        "300\n90.0\n",
    );
    // `use` of another file does not help this one.
    check_both(
        &[&time, "use TimeUnits"],
        "5.minutes",
        "5.minutes",
        &["minutes", "`use TimeUnits`"],
    );
}

#[test]
fn wrong_use() {
    let time = one("Int as TimeUnits", "minutes : Int", "self * 60");
    check_errors(&[&time], "use TimeUnit", &[("TimeUnit", &["TimeUnit"])]);
    check_errors(
        &[&time],
        "module Shop\nend\nuse Shop",
        &[("Shop", &["Shop", "module"])],
    );
    check_errors(
        &[&time],
        "use TimeUnits\nuse TimeUnits",
        &[("TimeUnits", &["already"])],
    );
    let class = time.replace("TimeUnits", "User");
    check_errors(&[&class], "class User\nend", &[("User", &["User"])]);
}

#[test]
fn wrong_type() {
    let source = format!("module Shop\nend\n{DESCRIBED}error Bad\nend\n");
    for (name, word) in [
        ("Nope", "Nope"),
        ("Shop", "module"),
        ("Described", "mixin"),
        ("Bad", "error"),
        ("Dynamic", "Dynamic"),
    ] {
        check_error(&format!("{source}extend {name}\nend"), name, &[word]);
    }
}

// The method is already there

#[test]
fn built_in_method() {
    let types = Types::default();
    for (name, ty) in [
        ("Int", Ty::Int),
        ("Float", Ty::Float),
        ("Bool", Ty::Bool),
        ("String", Ty::Text),
        ("Symbol", Ty::Symbol),
        ("Range", Ty::Range),
        ("Array", types.array(Ty::Int)),
        ("Hash", types.hash(Ty::Int, Ty::Int)),
        ("Set", types.set(Ty::Int)),
    ] {
        let known = builtin_methods(ty).into_iter().chain(block_methods(ty));
        for method in known.chain(["to_s", "hash"]) {
            let result = if method == "to_s" { "String" } else { "Int" };
            let def = format!("def {method} : {result}\n1\nend");
            let source = format!("extend {name}\n{def}\nend");
            check_error(&source, &def, &[name, method, "already has"]);
        }
    }
}

#[test]
fn own_method_or_field() {
    let source = "class User\n  age : Int = 1\nend\nclass Admin < User\n  level : Int = 1\nend\n\
                  struct Point\n  x : Int\nend\n";
    for (ty, name, owner) in [
        ("User", "age", "User"),
        ("User", "level", "Admin"),
        ("Admin", "age", "User"),
        ("User", "hash", "User"),
        ("Point", "with", "Point"),
    ] {
        let def = format!("def {name} : Int\n1\nend");
        let source = format!("{source}extend {ty}\n{def}\nend");
        check_error(&source, &def, &[name, owner]);
    }
}

#[test]
fn two_extensions() {
    let a = one("Int as A", "minutes : Int", "1");
    let b = one("Int as B", "minutes : Int", "2");
    check_errors(
        &[&a, &b],
        "use A\nuse B",
        &[("B", &["minutes", "`A`", "`B`"])],
    );
    check_files(&[&a, &b], "use B\nputs 5.minutes", "2\n");
    let source = "class Animal\nend\nclass Dog < Animal\nend\n".to_string()
        + &one("Animal", "label : String", "\"a\"")
        + &one("Dog", "label : String", "\"b\"");
    check_error(&source, "label", &["label", "Animal"]);
}

// A mixin

#[test]
fn mixin_for_built_in_types() {
    let lib = format!(
        "{DESCRIBED}{}",
        describe("Bool", "if self then \"yes\" else \"no\" end")
    );
    let main = "puts true.hello, true.describe\nx : Described = false\nputs x.hello\n\
                case x\nin d : Described then puts d.describe\nend\n\
                puts x == false, x == true";
    check_files(
        &[&lib],
        main,
        "this is yes\nyes\nthis is no\nno\ntrue\nfalse\n",
    );
    let main = "# dynamic\nx = true\nputs x.hello, x.describe, x.respond_to?(:hello)\n\
                case x\nin d : Described then puts d.describe\nin _ then puts \"?\"\nend\n\
                case 5\nin d : Described then puts d.describe\nin _ then puts \"?\"\nend";
    check_files(&[&lib], main, "this is yes\nyes\ntrue\nyes\n?\n");
    // A dynamic value comes to an ordinary function.
    let show = def("show(d : Described) : String", "d.hello");
    let main = format!("# dynamic\n{show}x = true\nputs show(x)\nshow(5)");
    let end = launch(
        &[&format!("{lib}{}", show.replace("show", "ask"))],
        "# dynamic\nputs try ask(true)\ntry ask(5)",
    );
    let End::Output(out, Some((_, message))) = end else {
        panic!("{end:?}");
    };
    assert_eq!(out, "this is yes\n");
    assert!(message.contains("Described"), "{message}");
    check_panic(
        &[&lib],
        main.trim_start_matches("# dynamic\n"),
        "d.hello",
        &["hello", "Int"],
    );
}

#[test]
fn mixin_for_own_types() {
    let types = "enum Color\n  red\n  rgb(x : Int)\nend\nstruct Point\n  x : Int\nend\n";
    let source = format!(
        "{DESCRIBED}{USER}{types}{}{}{}{}",
        describe("User", "\"#{name}#{mark}\"").replace(
            "\nend\n\nend",
            "\nend\nprivate\ndef mark : String\n\"!\"\nend\nend"
        ),
        describe("Color", "\"color\""),
        describe("Point", "\"point #{x}\""),
        describe("Array", "\"array\""),
    );
    check(
        &format!(
            "{source}items : Array(Described) = [Admin.new, Color.rgb(1), Point.new(x: 2), [1]]\n\
             puts items.map(&:hello)\n\
             for item in items\n  case item\n  in u : User then puts u.name\n  in Point(x: x) then puts x\n  \
             in _ then puts \"other\"\n  end\nend"
        ),
        "[\"this is Anya!\", \"this is color\", \"this is point 2\", \"this is array\"]\n\
         Anya\nother\n2\nother\n",
    );
    check_error(
        &format!("{source}User.new.mark"),
        "User.new.mark",
        &["mark", "private"],
    );
}

#[test]
fn keys_with_a_mixin() {
    let source = format!("{DESCRIBED}{}", describe("Bool", "\"b\""));
    let hash = "h : Hash(Described, Int) = {true => 1}\nputs h[true]";
    check(&format!("{source}{hash}"), "1\n");
    let array = describe("Array", "\"a\"");
    check_error(
        &format!("{source}{array}h : Hash(Described, Int) = {{}}"),
        "Described",
        &["Array", "key"],
    );
}

#[test]
fn order_of_another_type() {
    let source = "struct Point\n  x : Int\nend\n".to_string()
        + &extend(
            "Point",
            &format!(
                "include Comparable\n{}",
                def("<=>(other : Point) : Int", "x <=> other.x")
            ),
        );
    check_files(
        &[&source],
        "a = Point.new(x: 1)\nb = Point.new(x: 2)\nputs a < b, [b, a].sort",
        "true\n[Point(x: 1), Point(x: 2)]\n",
    );
    let plus = def("+(other : Point) : Point", "self");
    check_error(
        &format!("struct Point\n  x : Int\nend\nextend Point\n{plus}end"),
        plus.trim_end(),
        &["only adds methods"],
    );
    let soon = "not supported yet";
    check_error("extend Int\ninclude Comparable\nend", "Comparable", &[soon]);
    let color = "enum Color\n  red\nend\nextend Color\ninclude Comparable\nend";
    check_error(color, "Comparable", &[soon]);
    let array = "extend Array\ninclude Enumerable(Int)\nend";
    check_error(array, "Enumerable", &[soon]);
}

#[test]
fn missing_method_of_a_mixin() {
    let source = format!("{DESCRIBED}extend Bool\ninclude Described\nend");
    check_error(&source, "Described", &["describe", "Bool"]);
}

#[test]
fn mixins_that_cannot_be_added() {
    for (body, words) in [
        ("at : Int = 1", ["field", "at"]),
        ("private def at : Int\n1\nend", ["private", "at"]),
        ("def hash : Int\n1\nend", ["method", "hash"]),
        (
            "def ==(other : User) : Bool\ntrue\nend\ndef hash : Int\n1\nend",
            ["method", "=="],
        ),
    ] {
        for ty in ["User", "Bool"] {
            let source = format!("{USER}mixin Extra\n{body}\nend\nextend {ty}\ninclude Extra\nend");
            check_error(&source, "Extra", &words);
        }
    }
    let named = "mixin Named\n  def hello : String\n    \"a\"\n  end\nend\n";
    let hello = def("hello : String", "\"b\"");
    let include = "include Named\nend\n";
    for (source, words) in [
        (
            format!("class User\n{hello}end\nextend User\n{include}"),
            ["hello", "User"],
        ),
        (
            format!("class User\nend\nclass Admin < User\n{hello}end\nextend User\n{include}"),
            ["hello", "Admin"],
        ),
        (
            format!("class User\n{include}extend User\n{include}"),
            ["already", "User"],
        ),
        (
            format!("class User\nend\nextend User\n{include}extend User\n{include}"),
            ["already", "User"],
        ),
        (
            format!("extend Bool\n{include}extend Bool\n{include}"),
            ["already", "Bool"],
        ),
    ] {
        check_error(&format!("{named}{source}"), "Named", &words);
    }
    check_error(
        &format!("{named}extend Bool as Texts\n{include}"),
        "Texts",
        &["all files"],
    );
}

#[test]
fn conditions_of_branches() {
    let source = format!("{DESCRIBED}{}", describe("Bool", "puts 1\n\"b\""));
    let case = "case 5\nin x if d.hello == \"\" then puts 1\nin _ then puts 2\nend";
    check_error(
        &format!("{source}{}", def("f(d : Described)", case)),
        "d.hello",
        &["prints"],
    );
}

#[test]
fn methods_of_a_variant() {
    let source = "enum Payment\n  cash\n  paid(sum : Int)\nend\n".to_string()
        + &one(
            "Payment",
            "paid? : Bool",
            "case self\nin :paid(sum) then true\nin :cash then false\nend",
        );
    let call = "puts Payment.paid(1).paid?, Payment.cash.paid?";
    check(&format!("{source}{call}"), "true\nfalse\n");
    check_files(&[], &format!("# dynamic\n{source}{call}"), "true\nfalse\n");
}
