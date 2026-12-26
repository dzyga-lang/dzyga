//! A method of an heir with a more precise result, seen before the run.

use dzyga_ir::lower;
use dzyga_syntax::{Sources, parse};

/// `Dog` and `Cat` are animals, and only `Dog` has `bark`.
const ANIMALS: &str = "class Animal
end
class Dog < Animal
  def bark : String
    \"woof\"
  end
end
class Cat < Animal
end
";

/// The code each error points to, and its text.
fn errors(source: &str) -> Vec<(&str, String)> {
    let lowered = lower(&parse(source).unwrap_or_else(|e| panic!("{e:?}\n{source}")));
    let errors = lowered.program.err().unwrap_or(lowered.type_errors);
    let errors = errors.into_iter();
    let errors = errors.map(|e| (&source[e.span.start..e.span.end], e.message));
    errors.collect()
}

/// `source` goes after the animals. There is exactly one error, it points to `place` and has all
/// these words.
#[track_caller]
fn check_error(source: &str, place: &str, words: &[&str]) {
    let source = format!("{ANIMALS}{source}");
    let errors = errors(&source);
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
    let source = format!("{ANIMALS}{source}");
    let lowered = lower(&parse(&source).unwrap_or_else(|e| panic!("{e:?}\n{source}")));
    let errors = lowered.program.err().unwrap_or_default();
    if let Some(error) = errors.iter().chain(&lowered.type_errors).next() {
        panic!("{}", error.render(&Sources::one("test", &source)));
    }
}

/// `class Home` with a method of this type and its heir `Next` with a more precise one.
fn pair(above: &str, own: &str) -> String {
    format!(
        "error Stop\nend\nclass Home\n  def f : {above} raises Stop\n    raise Stop.new\n  end\nend\n\
         class Next < Home\n  def f : {own} raises Stop\n    raise Stop.new\n  end\nend\n"
    )
}

/// `def make` with this result.
fn make(ty: &str) -> String {
    format!("  def make : {ty}\n    {ty}.new\n  end\n")
}

#[test]
fn what_fits() {
    let mixin = "mixin Shape
end
class Square
  include Shape
end
struct Point
  include Shape
  x : Int = 1
end
mixin Deep
  include Shape
end
class Room
  include Deep
end
class Hall < Room
end
enum Color
  red
end
error Wide
end
error Thin < Wide
end
";
    for (above, own) in [
        ("Animal", "Dog"),
        ("Animal?", "Animal"),
        ("Animal?", "Dog"),
        ("Animal?", "Dog?"),
        ("Animal?", "nil"),
        ("Int?", "Int"),
        ("Shape", "Square"),
        ("Shape", "Point"),
        ("Shape", "Deep"),
        ("Shape", "Hall"),
        ("Shape?", "Hall"),
        ("(Animal, Int?)", "(Dog, Int)"),
        ("(Animal, Int?)?", "(Dog, nil)"),
        ("Dynamic", "Int"),
        ("Dynamic", "Array(Dog)"),
        ("Color?", "Color"),
        ("Wide", "Thin"),
        ("Error", "Thin"),
        ("(() -> nil)", "(() -> Int)"),
        ("(() -> Int raises Wide)", "(() -> Int)"),
        ("(() -> Int raises Wide)", "(() -> Int raises Thin)"),
        ("Comparable", "Int"),
    ] {
        check_ok(&format!("{mixin}{}", pair(above, own)));
    }
}

#[test]
fn type_declared_below() {
    check_ok(
        "class Home\n  def shape : Shape\n    Square.new\n  end\nend\n\
         class Next < Home\n  def shape : Small\n    Small.new\n  end\nend\n\
         class Small < Square\nend\nclass Square\n  include Deep\nend\n\
         mixin Deep\n  include Shape\nend\nmixin Shape\nend",
    );
}

#[test]
fn what_does_not_fit() {
    let same = "types in parentheses must be the same";
    for (above, own, why) in [
        ("Animal", "Animal?", ""),
        ("Animal", "String", ""),
        ("Dog", "Animal", ""),
        ("Dog", "Cat", ""),
        ("Int", "Dynamic", ""),
        ("Array(Int)", "Array(Dynamic)", same),
        ("nil", "Int", ""),
        ("Float", "Int", "`Int` does not become `Float` here"),
        ("Float?", "Int", "`Int` does not become `Float` here"),
        (
            "(Animal, Float)",
            "(Dog, Int)",
            "`Int` does not become `Float` here",
        ),
        (
            "Array(Animal)",
            "Array(Dog)",
            "`Array(Dog)` does not fit `Array(Animal)`: types in parentheses must be the same",
        ),
        ("Hash(Int, Animal)", "Hash(Int, Dog)", same),
        ("Set(Float)", "Set(Int)", same),
        ("(() -> Animal)", "(() -> Dog)", ""),
        ("(() -> Int)", "(() -> Int raises Error)", ""),
    ] {
        let place = own
            .strip_prefix("(()")
            .map_or(own, |_| &own[1..own.len() - 1]);
        check_error(
            &pair(above, own),
            place,
            &[
                "the result type of `f` must be `",
                "or more precise, as in class `Home`: `def f : ",
                why,
            ],
        );
    }
}

#[test]
fn whole_text_of_the_error() {
    let errors = errors(
        "class Animal\n  def copy : Animal\n    self\n  end\nend\nclass Dog < Animal\n  def copy : \
         Animal?\n    nil\n  end\nend",
    );
    let message = "the result type of `copy` must be `Animal` or more precise, as in class \
                   `Animal`: `def copy : Animal`";
    assert_eq!(errors, [("Animal?", message.to_string())]);
}

#[test]
fn step_back() {
    check_error(
        &format!(
            "class A\n{}end\nclass B < A\n{}end\nclass C < B\n{}end",
            make("Animal"),
            make("Dog"),
            make("Animal")
        ),
        "Animal",
        &["`Dog` or more precise, as in class `B`: `def make : Dog`"],
    );
}

#[test]
fn no_type_in_the_parent() {
    let source = |def: &str| {
        format!("class Home\n  def go\n  end\nend\nclass Next < Home\n  {def}\n  end\nend")
    };
    check_error(
        &source("def go : Int\n    1"),
        "Int",
        &["the result type of `go` must be the same as in class `Home`: `def go`"],
    );
    check_ok(&source("def go"));
}

#[test]
fn no_type_in_the_heir() {
    let source = "class Home\n  def go : Int\n    1\n  end\nend\nclass Next < Home\n  def go\n  \
                  end\nend";
    let message = "the result type of `go` must be `Int` or more precise, as in class `Home`: \
                   `def go : Int`";
    check_error(source, "def go\n  end", &[message]);
}

#[test]
fn type_that_does_not_exist() {
    let source = format!("{ANIMALS}{}", pair("Animal", "Dgo"));
    let errors = errors(&source);
    assert_eq!(errors.len(), 1, "{errors:?}");
}

#[test]
fn wrong_parent_is_one_error() {
    check_error(
        &format!("class Lost < Nowhere\nend\n{}", pair("Animal", "Lost")),
        "Nowhere",
        &[],
    );
}

#[test]
fn class_with_a_parameter() {
    let source = |def: &str| {
        format!(
            "class Box(T)\n  item : T\n  def twin : Box(T)\n    self\n  end\n  def first : T?\n    \
             item\n  end\nend\nclass DogBox < Box(Dog)\n  def {def}\n  end\nend"
        )
    };
    check_ok(&source("twin : DogBox\n    self"));
    check_ok(&source("twin : Box(Dog)\n    self"));
    check_ok(&source("first : Dog\n    item"));
    check_error(
        &source("first : Cat\n    Cat.new"),
        "Cat",
        &["`T?` or more precise", "Here `T` is `Dog`"],
    );
    check_error(
        &source("twin : Box(Animal)\n    Box(Animal).new(item: item)"),
        "Box(Animal)",
        &["`Box(Animal)` does not fit `Box(Dog)`: types in parentheses must be the same"],
    );
}

#[test]
fn method_with_forall() {
    let source = |own: &str| {
        format!(
            "class Home\n  def pick(x : T) : T? forall T\n    x\n  end\n  def make(a : A, b : B) : \
             (A?, B?) forall A, B\n    (a, b)\n  end\nend\nclass Next < Home\n  def {own}\n  \
             end\nend"
        )
    };
    check_ok(&source("pick(x : T) : T forall T\n    x"));
    check_ok(&source(
        "make(a : A, b : B) : (A, B) forall B, A\n    (a, b)",
    ));
    check_error(
        &source("pick(x : T) : Int forall T\n    1"),
        "Int",
        &["`T?` or more precise"],
    );
    check_error(
        &source("make(a : A, b : B) : (B, A) forall A, B\n    (b, a)"),
        "(B, A)",
        &["`(A?, B?)` or more precise"],
    );
}

#[test]
fn operator() {
    let source = |code: &str| {
        format!(
            "class Vec\n  x : Int = 0\n  def +(other : Vec) : Vec\n    self\n  end\nend\n\
             class Vec3 < Vec\n  z : Int = 5\n  def +(other : Vec) : Vec3\n    self\n  end\nend\n\
             v = Vec3.new\n{code}"
        )
    };
    check_ok(&source("puts (v + v).z"));
    check_error(
        &source("w : Vec = v\nputs (w + v).z"),
        "(w + v).z",
        &["`Vec` has no method `z`"],
    );
}

// The type of a call

/// `Animal` and `Dog` with their own `copy`.
fn copies(dog: &str, code: &str) -> String {
    format!(
        "class Beast\n  def copy : Beast\n    Beast.new\n  end\n  def twice : Beast\n    \
         copy.copy\n  end\nend\nclass Wolf < Beast\n  def copy : Wolf\n    {dog}\n  end\n  def \
         howl : String\n    \"oo\"\n  end\nend\n{code}"
    )
}

#[test]
fn type_by_the_left_side() {
    check_ok(&copies("Wolf.new", "puts Wolf.new.copy.howl"));
    let through = "pet : Beast = Wolf.new\n";
    check_ok(&copies("Wolf.new", &format!("{through}puts pet.copy")));
    let code = format!("{through}puts pet.copy.howl");
    check_error(
        &copies("Wolf.new", &code),
        "pet.copy.howl",
        &["`howl`", "`Wolf`"],
    );
    let code = "puts Wolf.new.twice.howl";
    check_error(
        &copies("Wolf.new", code),
        "Wolf.new.twice.howl",
        &["`howl`"],
    );
}

#[test]
fn super_has_the_type_of_the_parent() {
    check_error(&copies("super", ""), "super", &["`Wolf`", "`Beast`"]);
    check_ok(&copies(
        "case super\n    in w : Wolf then w\n    in _ then Wolf.new\n    end",
        "",
    ));
}

#[test]
fn method_of_the_class_itself() {
    let source = |code: &str| {
        format!(
            "class User\n  def self.guest : User\n    new\n  end\nend\nclass Admin < User\n  \
             level : Int = 1\n  def self.guest : Admin\n    new\n  end\nend\n{code}"
        )
    };
    check_ok(&source("puts Admin.guest.level"));
    check_error(
        &source("puts User.guest.level"),
        "User.guest.level",
        &["`level`"],
    );
}

// Fields

#[test]
fn getter() {
    let source = |def: &str| {
        format!(
            "class Home\n  writable pet : Animal = Dog.new\nend\nclass Kennel < Home\n  dog : Dog \
             = Dog.new\n  {def}\nend\nkennel = Kennel.new\n"
        )
    };
    let getter = "def pet : Dog\n    dog\n  end";
    check_ok(&format!(
        "{}puts kennel.pet.bark\nkennel.pet = Animal.new",
        source(getter)
    ));
    check_ok(&source(&format!(
        "{getter}\n  def speak : String\n    self.pet.bark\n  end"
    )));
    check_error(
        &source(&format!(
            "{getter}\n  def speak : String\n    self.pet.bark\n    pet.bark\n  end"
        )),
        "pet.bark",
        &["`bark`"],
    );
    let setter = "def pet=(value : Dog)\n    dog = value\n  end";
    check_error(
        &source(setter),
        setter,
        &["`Animal`", "`Dog`", "its setter must have the same type"],
    );
    let wrong = "def pet : String\n    \"\"\n  end";
    check_error(
        &source(wrong),
        wrong,
        &[
            "field `pet` of class `Home` is `Animal`",
            "its getter must have the same or a more precise type, but here is `String`",
        ],
    );
}

#[test]
fn getter_with_a_reason() {
    let def = "def size : Int\n    1\n  end";
    let source = format!("class Home\n  size : Float = 1.0\nend\nclass Next < Home\n  {def}\nend");
    check_error(&source, def, &["`Int` does not become `Float` here"]);
}

#[test]
fn repeated_field() {
    let source = |field: &str| {
        format!("class Owner\n  pet : Animal\nend\nclass DogOwner < Owner\n  {field}\nend\n")
    };
    let message = "field `pet` is already declared in `Owner` as `Animal`, its type cannot \
                   change: methods of `Owner` can write any `Animal` into it. To give every class \
                   its own type, put `abstract def pet : Animal` in a mixin";
    check_error(&source("pet : Dog"), "pet : Dog", &[message]);
    check_error(
        &source("pet : Dog = Dog.new"),
        "pet : Dog = Dog.new",
        &[message],
    );
    let other = "the type and the modifier must be the same";
    check_error(&source("pet : String"), "pet : String", &[other]);
    check_error(&source("writable pet : Dog"), "pet : Dog", &[other]);
}

// Mixins

#[test]
fn order_of_mixins() {
    let source = |includes: [&str; 2], code: &str| {
        let [one, two] = includes;
        format!(
            "mixin A\n{}end\nmixin B\n{}end\nclass Home\n  include {one}\n  include \
             {two}\nend\n{code}",
            make("Animal"),
            make("Dog")
        )
    };
    check_ok(&source(["A", "B"], "puts Home.new.make.bark"));
    check_error(
        &source(["B", "A"], ""),
        "A",
        &["mixin `A` cannot be included here", "`Dog`", "mixin `B`"],
    );
}

#[test]
fn mixin_over_the_parent() {
    check_ok(&format!(
        "class Base\n{}end\nmixin M\n{}end\nclass Home < Base\n  include M\nend\nputs \
         Home.new.make.bark",
        make("Animal"),
        make("Dog")
    ));
}

#[test]
fn mixin_over_a_parent_with_a_parameter() {
    let source = |ty: &str| {
        format!(
            "class Box(T)\n  item : T\n  def first : T?\n    item\n  end\nend\nmixin M\n  def \
             first : {ty}\n    {ty}.new\n  end\nend\nclass Home < Box(Dog)\n  include M\nend"
        )
    };
    check_ok(&source("Dog"));
    check_error(&source("Cat"), "M", &["Here `T` is `Dog`"]);
}

#[test]
fn super_in_a_mixin() {
    let source = |body: &str| {
        format!(
            "mixin Loud\n  def make : Dog\n    {body}\n  end\nend\nclass One\n{}end\nclass \
             Two\n{}end\nclass Good < One\n  include Loud\nend\nclass Bad < Two\n  include \
             Loud\nend",
            make("Dog"),
            make("Animal")
        )
    };
    let place = |source: &str| {
        let source = format!("{ANIMALS}{source}");
        let error = &lower(&parse(&source).unwrap()).type_errors[0];
        source[..error.span.start].ends_with("class Bad < Two\n  include ")
    };
    for body in ["super", "dog = super\n    puts dog.bark\n    dog"] {
        let source = source(body);
        let words = [
            "mixin `Loud` cannot be included here",
            "`make`",
            "`Dog`",
            "`Animal`",
        ];
        check_error(&source, "Loud", &words);
        assert!(place(&source), "{source}");
    }
    check_ok(&source("puts super\n    Dog.new"));
}

#[test]
fn super_in_a_getter_of_a_mixin() {
    check_error(
        "mixin Loud\n  def pet : Dog\n    super\n  end\nend\nclass Home\n  pet : Animal = \
         Dog.new\nend\nclass Next < Home\n  include Loud\nend",
        "Loud",
        &["field `pet` of class `Home` with type `Animal`"],
    );
}

#[test]
fn abstract_method() {
    let source = |kind: &str, body: &str| {
        format!(
            "mixin Shape\n  abstract def twin : Shape\n  def pair : (Shape, Shape)\n    {body}\n  \
             end\nend\n{kind} Square\n  include Shape\n  side : Int = 1\n  def twin : Square\n    \
             self\n  end\nend\n{kind} Round\n  include Shape\n  def twin : Shape\n    Square.new\n  \
             end\nend\nputs Square.new.twin.side"
        )
    };
    for kind in ["class", "struct"] {
        check_ok(&source(kind, "(self, twin)"));
        // The variable has the type from the mixin, whatever type has the mixin.
        check_ok(&source(
            kind,
            "one = twin\n    one = Square.new\n    two = self.twin\n    two = Square.new\n    (one, \
             two)",
        ));
    }
}

#[test]
fn method_above_a_mixin_with_a_more_precise_type() {
    // `make` of the parent is ready, but the text of the mixin knows only about `Animal`.
    check_ok(&format!(
        "class Base\n{}end\nmixin M\n  abstract def make : Animal\n  def swap : Animal\n    one = \
         make\n    one = Cat.new\n    one\n  end\nend\nclass Home < Base\n  include M\nend\nputs \
         Home.new.make.bark",
        make("Dog")
    ));
    check_ok(
        "class Base\n  pet : Dog = Dog.new\nend\nmixin M\n  abstract def pet : Animal\n  def swap \
         : Animal\n    one = pet\n    one = Cat.new\n    two = self.pet\n    two = Cat.new\n    \
         one\n  end\nend\nclass Home < Base\n  include M\nend\nputs Home.new.pet.bark",
    );
}

#[test]
fn field_for_an_abstract_method() {
    let source = |needs: &str, field: &str| {
        format!("mixin HasPet\n  {needs}\nend\nclass DogOwner\n  include HasPet\n  {field}\nend\n")
    };
    let getter = "abstract def pet : Animal";
    for field in [
        "pet : Dog",
        "pet : Dog = Dog.new",
        "lazy pet : Dog = Dog.new",
    ] {
        check_ok(&source(getter, field));
    }
    check_ok(&format!(
        "{}puts DogOwner.new(pet: Dog.new).pet.bark",
        source(getter, "pet : Dog")
    ));
    check_error(
        &source(getter, "pet : Animal?"),
        "Animal?",
        &["mixin `HasPet`"],
    );
    check_error(
        &source("abstract def pet=(value : Animal)", "writable pet : Dog"),
        "Dog",
        &["field `pet` is `Dog`, but mixin `HasPet` needs `def pet=(value : Animal)`"],
    );
}

#[test]
fn two_abstract_methods() {
    let source = |includes: [&str; 2], ty: &str| {
        let [one, two] = includes;
        format!(
            "mixin A\n  abstract def make : Animal\nend\nmixin B\n  abstract def make : \
             Dog\nend\nclass Home\n  include {one}\n  include {two}\n{}end",
            make(ty)
        )
    };
    for includes in [["A", "B"], ["B", "A"]] {
        check_ok(&source(includes, "Dog"));
        check_error(
            &source(includes, "Animal"),
            "Animal",
            &["mixin `B`", "`Dog`"],
        );
    }
}

#[test]
fn abstract_methods_in_a_chain_of_mixins() {
    for includes in ["  include A\n  include B\n", "  include B\n  include A\n"] {
        check_ok(&format!(
            "mixin A\n  abstract def make : Animal\nend\nmixin B\n  abstract def make : \
             Dog\nend\nmixin Both\n{includes}end\nclass Home\n  include Both\n{}end",
            make("Dog")
        ));
    }
}

#[test]
fn method_of_the_parent_is_more_precise() {
    check_ok(&format!(
        "class Base\n{}end\nmixin M\n  abstract def make : Animal\nend\nclass Home < Base\n  \
         include M\nend\nputs Home.new.make.bark",
        make("Dog")
    ));
}

#[test]
fn method_of_the_parent_fits_only_after_a_change() {
    let source = |own: &str| {
        format!(
            "mixin Copyable\n  abstract def copy : Copyable\nend\nclass Base\n  def copy : \
             Base\n    Base.new\n  end\nend\nclass User < Base\n  include Copyable\n{own}end"
        )
    };
    check_ok(&source("  def copy : User\n    User.new\n  end\n"));
    check_error(
        &source(""),
        "Copyable",
        &["`copy` of class `Base` does not fit"],
    );
}
