//! Errors in inheritance that are seen before the run, and the IR of calls.

use dzyga_ir::lower;
use dzyga_syntax::{Sources, parse};

/// The code each error points to, and its text.
fn errors(source: &str) -> Vec<(&str, String)> {
    let errors = lower(&parse(source).unwrap()).program.err();
    let errors = errors.unwrap_or_else(|| panic!("no errors:\n{source}"));
    errors
        .into_iter()
        .map(|e| (&source[e.span.start..e.span.end], e.message))
        .collect()
}

#[track_caller]
fn check_error(source: &str, place: &str, message: &str) {
    assert_eq!(errors(source), [(place, message.to_string())], "\n{source}");
}

#[track_caller]
fn check_ok(source: &str) {
    if let Err(errors) = lower(&parse(source).unwrap()).program {
        panic!("{}", errors[0].render(&Sources::one("test", source)));
    }
}

/// The class `Dog` with this code and its ancestors.
fn dog(code: &str) -> String {
    format!(
        "class Animal
  name : String = \"?\"
  legs : Int = 4
  writable age : Int = 0
  private token : String = \"\"
  def voice : String
    \"...\"
  end
  def feed(food : String, times : Int = 1) : Int
    times
  end
  def each(&block : Int -> nil)
    block.call(1)
  end
  private def secret : Int
    1
  end
end
class Dog < Animal
  {code}
end"
    )
}

// Parent of a class

#[test]
fn unknown_parent() {
    let message = "there is no class `Animl`";
    check_error("class Dog < Animl\nend", "Animl", message);
    // Names from an unknown parent and fields in `new` give no new errors.
    let source = "class Dog < Animl
  def f : String
    voice
    self.name = \"x\"
    super
  end
end
class Puppy < Dog
  def g
    legs
  end
end
puts Dog.new(name: \"x\"), Puppy.new(age: 1)";
    check_error(source, "Animl", message);
}

#[test]
fn circle_of_parents() {
    let message = "class `A` inherits from itself";
    check_error("class A < A\nend", "A", message);
    let source = "class A < B\nend\nclass B < A\nend\nclass C < B\n  def f\n    x\n  end\nend";
    check_error(source, "A", message);
    let found = lower(&parse(source).unwrap()).program.unwrap_err();
    assert_eq!(found[0].span.start, source.find("B < A").unwrap() + 4);
    check_error(
        "class D < A\nend\nclass A < B\nend\nclass B < A\nend",
        "A",
        message,
    );
}

#[test]
fn parent_is_not_a_class() {
    check_error(
        "struct Point\nend\nclass Pixel < Point\nend",
        "Point",
        "`Point` is a struct, only a class can be inherited from",
    );
    check_error(
        "class Name < String\nend",
        "String",
        "`String` is a built-in type, only a class can be inherited from",
    );
}

// Creating a subclass

#[test]
fn wrong_new() {
    let classes = "class User
  name : String
  private token : String = \"\"
end
class Admin < User
  level : Int = 0
end
";
    check_error(
        &format!("{classes}Admin.new(level: 3)"),
        "Admin.new(level: 3)",
        "missing field `name` in the call to `Admin.new`",
    );
    check_error(
        &format!("{classes}Admin.new(name: \"a\", token: \"x\")"),
        "\"x\"",
        "field `token` is `private` with a default value, it is not passed to `Admin.new`",
    );
}

// A parent field with another value

#[test]
fn wrong_repeated_field() {
    let shape = |ty: &str| {
        format!(
            "class `Animal` already has field `{}`, the type and the modifier must be the same: \
             `{ty}`",
            ty.trim_start_matches("writable ")
                .split(' ')
                .next()
                .unwrap()
        )
    };
    check_error(
        &dog("legs : Float = 2"),
        "legs : Float = 2",
        &shape("legs : Int"),
    );
    check_error(
        &dog("writable legs : Int = 2"),
        "legs : Int = 2",
        &shape("legs : Int"),
    );
    check_error(
        &dog("age : Int = 2"),
        "age : Int = 2",
        &shape("writable age : Int"),
    );
    check_error(
        &dog("legs : Int"),
        "legs : Int",
        "class `Animal` already has field `legs`. Repeat it only to give another value: `legs : \
         Int = ...`",
    );
}

#[test]
fn own_field_in_a_repeated_one() {
    check_error(
        &dog("wings : Int = 2\n  legs : Int = wings"),
        "wings",
        "field `wings` has no value here yet: parent field `legs` gets its value earlier",
    );
    check_ok(&dog("wings : Int = legs * 2 + age"));
}

// Names taken by the parent

#[test]
fn private_names_are_taken() {
    let method =
        "`secret` is a `private` method of class `Animal`, choose another name for the method";
    let def = "def secret : Int\n    2\n  end";
    check_error(&dog(def), def, method);
    check_error(
        &dog("secret : Int = 1"),
        "secret : Int = 1",
        "`secret` is a `private` method of class `Animal`, choose another name for the field",
    );

    check_error(
        &dog("token : String = \"\""),
        "token : String = \"\"",
        "`token` is a `private` field of class `Animal`, choose another name for the field",
    );
    for def in [
        "def token : String\n    \"\"\n  end",
        "def token=(value : String)\n  end",
    ] {
        let message =
            "`token` is a `private` field of class `Animal`, choose another name for the method";
        check_error(&dog(def), def, message);
    }
}

/// Only the getter is public, so a setter and a field with this name are not allowed.
#[test]
fn public_getter_of_a_private_field() {
    let source = |code: &str| {
        format!(
            "class A
  private name : String = \"\"
  def name : String
    name
  end
end
class B < A
  {code}
end"
        )
    };
    let getter = "def name : String\n    super\n  end";
    check_ok(&source(getter));
    check_error(
        &source(&format!("private {getter}")),
        getter,
        "`name` is a public method of class `A`, `private` is extra here",
    );
    let setter = "def name=(value : String)\n  end";
    let message = "`name` is a `private` field of class `A`, choose another name for the method";
    check_error(&source(setter), setter, message);
    let field = "name : String = \"\"";
    let message = "`name` is a `private` field of class `A`, choose another name for the field";
    check_error(&source(field), field, message);
}

#[test]
fn private_setter_takes_its_name() {
    let source = |code: &str| {
        format!(
            "class A
  open : Int = 0
  private def open=(value : Int)
  end
  private def alone=(value : Int)
  end
end
class B < A
  {code}
end"
        )
    };
    let def = "def open=(value : Int)\n  end";
    let message = "`open=` is a `private` method of class `A`, choose another name for the method";
    check_error(&source(def), def, message);
    // A getter for a public field and a repeated field do not depend on the setter.
    check_ok(&source("def open : Int\n    1\n  end"));
    check_ok(&source("open : Int = 1"));
    let message = "`alone=` is a `private` method of class `A`, choose another name for the field";
    check_error(&source("alone : Int = 1"), "alone : Int = 1", message);
    check_error(
        &source("def f\n    self.open = 5\n  end"),
        "self.open",
        "`open=` is a `private` method of class `A`, it is not visible to a subclass",
    );
}

#[test]
fn field_with_the_name_of_a_method() {
    check_error(
        &dog("voice : String = \"\""),
        "voice : String = \"\"",
        "`voice` is a method of class `Animal`, choose another name for the field",
    );
}

#[test]
fn name_of_a_far_ancestor() {
    let def = "def secret : Int\n    2\n  end";
    let source = format!("{}\nclass Puppy < Dog\n  {def}\nend", dog(""));
    let message =
        "`secret` is a `private` method of class `Animal`, choose another name for the method";
    check_error(&source, def, message);
}

// Parent fields in a subclass

/// The body of the method `f` of `Puppy`, a subclass of `Dog` with the field `tricks`.
fn puppy(body: &str) -> String {
    format!(
        "{}\nclass Puppy < Dog\n  def f(items : Array(Int))\n    {body}\n  end\nend",
        dog("tricks : Int = 0")
    )
}

#[test]
fn write_to_a_field_of_the_parent() {
    let message = "`tricks` is a field of class `Dog`, in a subclass write it as `self.tricks`";
    for body in [
        "tricks = 5",
        "tricks += 1",
        "tricks = 5\n    puts tricks\n    tricks = 6",
        "items.each { |n| tricks = n }",
        "if true\n      tricks = 5\n    end\n    puts tricks",
    ] {
        check_error(&puppy(body), "tricks", message);
    }
    check_ok(&puppy("self.tricks = 5\n    self.tricks += tricks"));
}

#[test]
fn name_of_a_field_of_the_parent_is_taken() {
    for (body, what) in [
        ("tricks : Int = 0", "the variable"),
        (
            "for tricks in 1..3\n      tricks = 5\n    end",
            "the variable",
        ),
        ("items.each { |tricks| puts tricks }", "the block parameter"),
        ("f = ->(tricks : Int) { tricks }", "the lambda parameter"),
    ] {
        let message = format!("`tricks` is a field of class `Dog`, choose another name for {what}");
        check_error(&puppy(body), "tricks", &message);
    }
}

#[test]
fn write_to_a_parameter() {
    let message =
        "`tricks` is a parameter here, it cannot be changed. Write the field as `self.tricks`";
    for body in ["tricks = 5", "tricks += 5", "->() { tricks = 5 }"] {
        let source = puppy(body).replace("items : Array(Int)", "tricks : Int");
        check_error(&source, "tricks", message);
    }
}

// `private` and a subclass

#[test]
fn private_names_in_an_heir() {
    let field = "`token` is a `private` field of class `Animal`, it is not visible to a subclass";
    let method =
        "`secret` is a `private` method of class `Animal`, it is not visible to a subclass";
    for (body, place, message) in [
        ("puts token", "token", field),
        ("puts self.token", "self.token", field),
        ("self.token = \"x\"", "self.token", field),
        ("self.token.size", "self.token", field),
        ("secret", "secret", method),
        ("secret()", "secret()", method),
        ("self.secret", "self.secret", method),
        ("->() { self.secret }", "self.secret", method),
    ] {
        check_error(&puppy(body), place, message);
    }
    check_ok(&puppy("token = 5\n    puts token"));
    // A file function with this name is visible as usual.
    check_ok(&format!(
        "def secret : Int\n  5\nend\n{}",
        puppy("puts secret")
    ));
}

#[test]
fn wrong_call_of_a_method_of_the_parent() {
    let message = "missing argument `food` in the call to `feed`";
    for call in ["feed()", "self.feed()"] {
        check_error(&puppy(call), call, message);
    }
}

// Signature of an overridden method

#[test]
fn wrong_parameters() {
    let message = "parameters of `feed` must be the same as in class `Animal`: `def feed(food : \
                   String, times : Int = ...) : Int`";
    for params in [
        "food : String",
        "meal : String, times : Int = 1",
        "food : String, times : Int",
        "times : Int = 1, food : String = \"\"",
        "food : String, times : Int = 1, &block : Int -> nil",
    ] {
        let def = format!("def feed({params}) : Int\n    1\n  end");
        check_error(&dog(&def), &def, message);
    }
    check_ok(&dog(
        "def feed(\n    food : String,\n    times : Int = 5\n  ) : Int\n    1\n  end",
    ));
}

#[test]
fn override_without_a_block() {
    check_error(
        &dog("def each\n  end"),
        "def each\n  end",
        "parameters of `each` must be the same as in class `Animal`: `def each(&block : Int -> \
         nil)`",
    );
    check_ok(&dog("def each(&block:Int->nil)\n  end"));
}

#[test]
fn wrong_types() {
    let feed = "the same as in class `Animal`: `def feed(food : String, times : Int = ...) : Int`";
    check_error(
        &dog("def feed(food : Symbol, times : Int = 1) : Int\n    1\n  end"),
        "Symbol",
        &format!("the type of parameter `food` must be {feed}"),
    );
    check_error(
        &dog("def feed(food, times : Int = 1) : Int\n    1\n  end"),
        "food",
        &format!("the type of parameter `food` must be {feed}"),
    );
    check_error(
        &dog("def each(&block : Int -> Int)\n  end"),
        "Int -> Int",
        "the type of parameter `block` must be the same as in class `Animal`: `def each(&block : \
         Int -> nil)`",
    );
}

#[test]
fn wrong_result() {
    let source = |def: &str| {
        format!(
            "class Animal\n  def copy : Animal\n    self\n  end\nend\nclass Dog < Animal\n  {def}\nend"
        )
    };
    let message = "the result type of `copy` must be `Animal` or more precise, as in class \
                   `Animal`: `def copy : Animal`";
    check_error(
        &source("def copy : String\n    \"\"\n  end"),
        "String",
        message,
    );
    check_error(&source("def copy\n  end"), "def copy\n  end", message);
}

#[test]
fn types_in_a_message() {
    let ty = "(Int, String), g : (Array(Int) -> nil)?, h : () -> Int) : ((Int, Int) -> Bool)";
    let source =
        format!("class A\n  def f(a : {ty}\n    1\n  end\nend\nclass B < A\n  def f\n  end\nend");
    let message = format!("parameters of `f` must be the same as in class `A`: `def f(a : {ty}`");
    check_error(&source, "def f\n  end", &message);
}

#[test]
fn wrong_type_in_an_operator() {
    check_error(
        "class Animal
  def ==(other : Animal) : Bool
    true
  end
  def hash : Int
    1
  end
end
class Dog < Animal
  def ==(other : Dog) : Bool
    true
  end
  def hash : Int
    1
  end
end",
        "Dog",
        "the type of parameter `other` must be the same as in class `Animal`: `def ==(other : \
         Animal) : Bool`",
    );
}

#[test]
fn public_method_cannot_become_private() {
    let def = "def voice : String\n    \"\"\n  end";
    check_error(
        &dog(&format!("private {def}")),
        def,
        "`voice` is a public method of class `Animal`, `private` is extra here",
    );
}

/// A wrong `to_s` or operator is reported once, without a check against the parent.
#[test]
fn one_error_for_one_method() {
    check_error(
        "class A\n  def to_s : String\n    \"\"\n  end\nend\nclass B < A\n  def to_s\n  end\nend",
        "def to_s\n  end",
        "`to_s` needs a result type: `def to_s : String`",
    );
    let source = dog("def voice : String\n    \"\"\n  end\n  def voice : Int\n    1\n  end");
    check_error(
        &source,
        "def voice : Int\n    1\n  end",
        "method `voice` already exists",
    );
}

// Getter and setter for a parent field

#[test]
fn wrong_getters_and_setters() {
    let getter = "def name : String\n    \"\"\n  end";
    check_error(
        &dog(&format!("private {getter}")),
        getter,
        "`name` is a public field of class `Animal`, its getter cannot be `private`",
    );
    let setter = "def age=(value : Int)\n  end";
    check_error(
        &dog(&format!("private {setter}")),
        setter,
        "`age` is a public field of class `Animal`, its setter cannot be `private`",
    );
    let setter = "def name=(value : String)\n  end";
    check_error(
        &dog(&format!("private {setter}")),
        setter,
        "`name` is a public field of class `Animal`, its setter cannot be `private`",
    );
    let getter = "def name(x : Int) : String\n    \"\"\n  end";
    check_error(
        &dog(getter),
        getter,
        "`name` is a field, its getter has no parameters",
    );
    check_error(
        &dog("def name=(name : String)\n  end"),
        "name : String",
        "`name` is the field itself, choose another name for the setter parameter",
    );
}

#[test]
fn private_setter_instead_of_a_public_one() {
    let def = "def x=(value : Int)\n  end";
    check_error(
        &format!("class A\n  x : Int = 0\n  {def}\nend\nclass B < A\n  private {def}\nend"),
        def,
        "`x=` is a public method of class `A`, `private` is extra here",
    );
}

#[test]
fn setter_to_a_writable_field() {
    check_ok(&dog("def age=(value : Int)\n  end"));
    check_ok(&dog(
        "writable age : Int = 1\n  def age=(value : Int)\n  end",
    ));
}

// `super`

#[test]
fn wrong_arguments_of_super() {
    let rename = |body: &str| {
        format!(
            "class A
  def rename(name : String)
  end
end
class B < A
  def rename(name : String)
    {body}
  end
end"
        )
    };
    check_error(
        &rename("super()"),
        "super()",
        "missing argument `name` in the call to `rename`",
    );
    check_error(
        &rename("super(name, 2)"),
        "2",
        "extra argument: `rename` expects arguments: 1",
    );
    check_error(
        &dog("def each(&block : Int -> nil)\n    super()\n  end"),
        "super()",
        "`each` needs a block: `{ ... }` or `do ... end` after the call",
    );
}

#[test]
fn block_of_the_method_in_a_lambda() {
    let message = "`super` without parentheses passes the method's block to the parent, but it \
                   cannot be passed into a lambda: the lambda may outlive the block";
    for body in ["->() { super }", "->() { [1].each { |_| super } }"] {
        let def = format!("def each(&block : Int -> nil)\n    {body}\n  end");
        check_error(&dog(&def), "super", message);
    }
}

#[test]
fn super_outside_of_a_method() {
    let outside = "`super` is only allowed in methods of a class";
    check_error("super", "super", outside);
    check_error("def f(x : Int)\n  super(x)\nend", "super(x)", outside);
    check_error("def f(x : Int)\n  ->() { super }\nend", "super", outside);
    let field = "`super` is not allowed in the value of a field";
    check_error(&dog("a : Int = super"), "super", field);
    check_error(&dog("a : () -> Int = ->() { super }"), "super", field);
    let param = "`super` is not allowed in the default value of a parameter";
    for value in ["super", "->() { super }"] {
        let def = format!("def g(b : Int, a : Int = {value})\n  end");
        check_error(&dog(&def), "super", param);
    }
}

#[test]
fn super_without_a_parent() {
    let def = "def f(x : Int)\n    super\n  end";
    check_error(
        &format!("class A\n  {def}\nend"),
        "super",
        "class `A` has no parent, there is nothing for `super` to call",
    );
    check_error(
        &format!("struct A\n  {def}\nend"),
        "super",
        "struct `A` has no parent, there is nothing for `super` to call",
    );
}

#[test]
fn super_without_a_method() {
    check_error(
        &dog("def run\n    super\n  end"),
        "super",
        "class `Animal` and its ancestors have no method `run`",
    );
}

#[test]
fn wrong_arguments_of_the_usual_method() {
    check_error(
        &dog("def to_s : String\n    super(1)\n  end"),
        "super(1)",
        "`to_s` takes no arguments and no block",
    );
    check_error(
        &dog("def name : String\n    super() { 1 }\n  end"),
        "super() { 1 }",
        "`name` takes no arguments and no block",
    );
    let one = |name: &str| format!("`{name}` takes one argument: `super(value)`");
    for call in ["super()", "super(1, 2)", "super(x: 1)"] {
        let def = format!("def age=(value : Int)\n    {call}\n  end");
        check_error(&dog(&def), call, &one("age="));
        let def = format!(
            "def ==(value : Dog) : Bool\n    {call}\n  end\n  def hash : Int\n    1\n  end"
        );
        check_error(&dog(&def), call, &one("=="));
    }
    check_ok(&dog(
        "def age=(value : Int)\n    super(value: value + 1)\n  end",
    ));
}

// IR

#[test]
fn ir_of_calls_in_the_parent() {
    let source = "class A
  x : Int = 0
  y : Int = 0
  def plain : Int
    1
  end
  def own(n : Int = 1) : Int
    n
  end
  def f
    plain
    own(n: 2)
    self.x
    self.y
    self.x = 1
    self.y = 2
  end
end
class B < A
  def own(n : Int = 5) : Int
    super
  end
  def y : Int
    super
  end
  def y=(value : Int)
    super(value)
  end
end";
    let ir = lower(&parse(source).unwrap()).program.unwrap().to_string();
    let function = |name: &str| {
        let mut functions = ir.split("\n\n");
        let found = functions.find(|f| f.starts_with(&format!("fn {name}(")));
        found.unwrap_or_else(|| panic!("no {name}\n{ir}")).trim()
    };
    // The call of `plain` and the read and write of `x` stay direct: `B` does not have them.
    let expected = "
fn A.f(self.0)
b0:
  %1 = call A.plain(self.0)
  %2 = 2
  %3 = self.0.own(%2) label n
  %4 = self.0.@x
  %5 = self.0.y()
  %6 = 1
  %7 = self.0.@x = %6
  %8 = 2
  %9 = self.0.y = %8
  %10 = nil
  return %10";
    assert_eq!(function("A.f"), expected.trim());
    let expected = "
fn B.own(self.0, n.1)
b0:
  %2 = n.1
  %3 = call A.own(self.0, %2)
  return %3";
    assert_eq!(function("B.own"), expected.trim());
    let expected = "
fn B.y(self.0)
b0:
  %1 = self.0.@y
  return %1";
    assert_eq!(function("B.y"), expected.trim());
    let expected = "
fn B.y=(self.0, value.1)
b0:
  %2 = value.1
  %3 = self.0.@y = %2
  %4 = nil
  return %4";
    assert_eq!(function("B.y="), expected.trim());
}

#[test]
fn borrow_is_a_part_of_the_type() {
    let classes = |parent: &str, child: &str| {
        format!(
            "class A\n  def f(items : {parent})\n  end\nend\n\
             class B < A\n  def f(items : {child})\n  end\nend"
        )
    };
    let kinds = ["Array(Int)", "borrow Array(Int)", "borrow mut Array(Int)"];
    for parent in kinds {
        for child in kinds {
            let source = classes(parent, child);
            if parent == child {
                check_ok(&source);
                continue;
            }
            let message = format!(
                "the type of parameter `items` must be the same as in class `A`: \
                 `def f(items : {parent})`"
            );
            check_error(&source, "Array(Int)", &message);
        }
    }
}
