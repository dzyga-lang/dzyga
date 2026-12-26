//! Errors in classes that are seen before the run.

use dzyga_ir::lower;
use dzyga_syntax::{Sources, parse};

/// The code each error points to, its place and its text.
fn errors(source: &str) -> Vec<(usize, &str, String)> {
    let errors = lower(&parse(source).unwrap()).program.err();
    let errors = errors.unwrap_or_else(|| panic!("no errors:\n{source}"));
    errors
        .into_iter()
        .map(|e| (e.span.start, &source[e.span.start..e.span.end], e.message))
        .collect()
}

#[track_caller]
fn check_error(source: &str, place: &str, message: &str) {
    let errors = errors(source);
    let found: Vec<_> = errors.iter().map(|(_, p, m)| (*p, m.as_str())).collect();
    assert_eq!(found, [(place, message)]);
}

#[track_caller]
fn check_ok(source: &str) {
    if let Err(errors) = lower(&parse(source).unwrap()).program {
        panic!("{}", errors[0].render(&Sources::one("test", source)));
    }
}

/// The method `f` in a class with the fields `name`, `items` and `on_change`.
fn method(body: &str) -> String {
    format!(
        "class User
  name : String
  items : Array(Int) = []
  on_change : Int -> nil
  def rename(name : String)
    self.name = name
  end
  def f(&block)
    {body}
  end
end"
    )
}

// Declaration of a class

#[test]
fn class_name_twice() {
    let source = "class User\nend\nclass User\nend";
    let second = source.rfind("User").unwrap();
    let message = "class `User` already exists".to_string();
    assert_eq!(errors(source), [(second, "User", message)]);
}

#[test]
fn class_name_is_taken() {
    let message = "`User` is already a constant, choose another name for the class";
    check_error("User = 5\nclass User\nend", "User", message);
    check_error("class User\nend\nUser = 5", "User", message);
    check_error(
        "class String\nend",
        "String",
        "`String` is a built-in type, choose another name for the class",
    );
}

#[test]
fn class_is_not_a_value() {
    for code in ["x = User", "puts User", "User.x = 1", "User == 1"] {
        check_error(
            &format!("class User\nend\n{code}"),
            "User",
            "`User` is a class, not a value. Create an object like this: `User.new(...)`",
        );
    }
}

// Creating an object

#[test]
fn wrong_new() {
    let class = "class User
  name : String
  private token : String
  private password : String = \"\"
end
";
    let cases = [
        (
            "User.new(token: \"x\")",
            "User.new(token: \"x\")",
            "missing field `name` in the call to `User.new`",
        ),
        (
            "User.new(token: \"x\", nmae: \"Anya\")",
            "\"Anya\"",
            "class `User` has no field `nmae`",
        ),
        (
            "User.new(name: \"a\", token: \"x\", password: \"y\")",
            "\"y\"",
            "field `password` is `private` with a default value, it is not passed to `User.new`",
        ),
        (
            "User.new(name: \"a\", token: \"x\") { 1 }",
            "{ 1 }",
            "`User.new` does not take a block",
        ),
        (
            "User.create",
            "User.create",
            "class `User` has no method `create`",
        ),
    ];
    for (code, place, message) in cases {
        check_error(&format!("{class}{code}"), place, message);
    }
    check_ok(&format!("{class}User.new(name: \"a\", token: \"x\")"));

    check_error(
        "class User\n  name : String\nend\nUser.new(\"Anya\")",
        "\"Anya\"",
        "`User.new` needs the name of a field: `name: value`",
    );
    let twice = "class A\n  x : Int\nend\nA.new(x: 1, x: 2)";
    assert!(
        parse(twice).unwrap_err()[0]
            .message
            .contains("`x` is given twice")
    );
}

// Order of creation

#[test]
fn default_sees_only_fields_above() {
    let below = "field `width` has no value here yet: only fields declared above are visible";
    check_error(
        "class Box\n  height : Int = width * 2\n  width : Int\nend",
        "width",
        below,
    );
    check_error("class Box\n  width : Int = width\nend", "width", below);
    check_error(
        "class A\n  name : String\n  label : String = self.name\nend",
        "self",
        "there is no `self` in the value of a field: the object is not ready yet",
    );
    check_error(
        "class A\n  x : Int = size\n  def size : Int\n    1\n  end\nend",
        "size",
        "method `size` cannot be called in the value of a field: the object is not ready yet",
    );
    check_error(
        "class A\n  f : () -> Int = ->() { x }\n  x : Int = 0\nend",
        "x",
        "field `x` has no value here yet: only fields declared above are visible",
    );
    check_error(
        "y = 1\nclass A\n  x : Int = y\nend",
        "y",
        "unknown name `y`: there is no variable or function called that",
    );
}

// Methods

#[test]
fn method_names() {
    let twice = "class A\n  def rename\n  end\n  def rename\n    1\n  end\nend";
    check_error(
        twice,
        "def rename\n    1\n  end",
        "method `rename` already exists",
    );
    check_error(
        "class A\n  def new\n  end\nend",
        "def new\n  end",
        "a class already has `new`, it is created automatically",
    );
}

#[test]
fn method_does_not_see_file_variables() {
    check_error(
        "x = 1\nclass A\n  def f\n    x\n  end\nend",
        "x",
        "unknown name `x`: there is no variable or function called that",
    );
}

#[test]
fn wrong_call_inside_the_class() {
    let missing = "missing argument `name` in the call to `rename`";
    check_error(&method("rename()"), "rename()", missing);
    check_error(&method("rename"), "rename", missing);
    check_error(&method("self.rename()"), "self.rename()", missing);
    let cases = [
        (
            "self.rename(\"a\", \"b\")",
            "\"b\"",
            "extra argument: `rename` expects arguments: 1",
        ),
        (
            "self.rename(nmae: \"a\", name: \"b\")",
            "\"a\"",
            "`rename` has no parameter `nmae`",
        ),
        (
            "self.rename(\"a\") { 1 }",
            "{ 1 }",
            "`rename` does not take a block",
        ),
        (
            "self.f",
            "self.f",
            "`f` needs a block: `{ ... }` or `do ... end` after the call",
        ),
        (
            "self.run",
            "self.run",
            "class `User` has no field or method `run`",
        ),
        (
            "self.age = 5",
            "self.age",
            "class `User` has no field or setter `age`",
        ),
        (
            "self.name(\"x\")",
            "self.name(\"x\")",
            "`name` is a field, it takes no arguments and no block",
        ),
        (
            "name(\"x\")",
            "name(\"x\")",
            "`name` is a field, it takes no arguments and no block",
        ),
    ];
    for (body, place, message) in cases {
        check_error(&method(body), place, message);
    }
}

// self

#[test]
fn self_outside_a_class() {
    let message = "`self` is only allowed in methods of a class";
    check_error("puts self", "self", message);
    check_error("self.x", "self", message);
    check_error("self.x = 1", "self", message);
    check_error("def f\n  self\nend", "self", message);
}

// A name must exist

#[test]
fn typo_in_a_method() {
    check_error(
        &method("puts nmae"),
        "nmae",
        "unknown name `nmae`: there is no variable or function called that",
    );
}

// Getter and setter

#[test]
fn getter_has_no_parameters() {
    check_error(
        "class A\n  name : String\n  def name(x : Int) : String\n    \"\"\n  end\nend",
        "def name(x : Int) : String\n    \"\"\n  end",
        "`name` is a field, its getter has no parameters",
    );
}

#[test]
fn wrong_setters() {
    let one = "a setter must have one parameter: `def email=(value : Type)`";
    let cases = [
        ("def email=(a : String, b : String)\n  end", None, one),
        ("def email=\n  end", None, one),
        ("def email=(&block)\n  end", None, one),
        (
            "def email=(email : String)\n  end",
            Some("email : String"),
            "`email` is the field itself, choose another name for the setter parameter",
        ),
        (
            "def email=(value : String = \"\")\n  end",
            Some("\"\""),
            "a setter parameter cannot have a default value",
        ),
        (
            "def email=(value : String) : Int\n    1\n  end",
            Some("Int"),
            "a setter has no result type",
        ),
    ];
    for (def, place, message) in cases {
        let source = format!("class A\n  email : String\n  {def}\nend");
        check_error(&source, place.unwrap_or(def), message);
    }
    // There may be no field with this name.
    check_ok("class A\n  def email=(value : String)\n  end\nend");
}

#[test]
fn writable_with_a_setter() {
    let class = |private: &str| {
        format!(
            "class A\n  writable email : String\n  {private}def email=(value : String)\n  end\nend"
        )
    };
    check_error(
        &class(""),
        "writable",
        "field `email` has a public setter, so `writable` is not needed here",
    );
    check_ok(&class("private "));
}

// Lambda and block in a field

#[test]
fn field_with_a_lambda_type() {
    check_error(
        &method("on_change.call(1, 2)"),
        "on_change.call(1, 2)",
        "lambda `on_change` expects arguments: 1, got: 2",
    );
    let message = "by its type the lambda must have parameters: 1, got: 0. Write an unneeded \
                   parameter as `_`";
    for body in ["on_change = ->() { 1 }", "self.on_change = ->() { 1 }"] {
        check_error(&method(body), "->() { 1 }", message);
    }
}

#[test]
fn block_in_a_field() {
    let message = "a block cannot be saved, it can only be called, `try block.call(...)`, or \
                   passed on, `&block`";
    check_error(&method("self.on_change = block"), "block", message);
    check_error(&method("on_change = block"), "block", message);
}

// to_s

#[test]
fn wrong_to_s() {
    let cases = [
        (
            "def to_s\n  end",
            None,
            "`to_s` needs a result type: `def to_s : String`",
        ),
        (
            "def to_s : Int\n    1\n  end",
            Some("Int"),
            "`to_s` returns a string, write `: String`",
        ),
        (
            "def to_s(x : Int) : String\n    \"\"\n  end",
            None,
            "`to_s` has no parameters",
        ),
    ];
    for (def, place, message) in cases {
        let source = format!("class A\n  {def}\nend");
        check_error(&source, place.unwrap_or(def), message);
    }
    check_error(
        "class A\n  private def to_s : String\n    \"\"\n  end\nend",
        "def to_s : String\n    \"\"\n  end",
        "`to_s` is needed for output, it cannot be `private`",
    );
}

#[test]
fn wrong_type_of_the_field_to_s() {
    let message = "`to_s` returns a string, write `to_s : String`";
    for (kind, field, place) in [
        ("class", "to_s : Int", "Int"),
        ("class", "private to_s : Symbol", "Symbol"),
        ("class", "lazy to_s : Int = 5", "Int"),
        ("struct", "to_s : String?", "String?"),
        ("mixin", "to_s : Int", "Int"),
        ("error", "to_s : Int", "Int"),
    ] {
        check_error(&format!("{kind} A\n  {field}\nend"), place, message);
    }
}

// IR

#[test]
fn ir_of_a_class() {
    let source = "class Counter
  count : Int = 0
  def add(by : Int = 1)
    count += by
  end
  def later : (() -> Int)
    ->() { count }
  end
end
c = Counter.new
c.add(by: 2)";
    let ir = lower(&parse(source).unwrap()).program.unwrap().to_string();
    let expected = "
fn <main>()
b0:
  %0 = new Counter
  %1 = call Counter.@count(%0)
  %2 = %0.@count = %1
  %3 = ready %0
  c.4 = %3
  %5 = place c.4
  %6 = 2
  %7 = %5.add(%6) int 0 label by
  %8 = nil
  return %8

fn Counter.@count(self.0)
b0:
  %1 = 0
  return %1

fn Counter.add(self.0, by.1)
b0:
  %2 = self.0.@count
  %3 = by.1
  %4 = %2 + %3
  %5 = self.0.@count = %4
  %6 = nil
  return %6

fn Counter.add.by(self.0)
b0:
  %1 = 1
  return %1

fn Counter.later(self.0)
b0:
  self.0 = cell self.0
  %1 = <lambda1>[self.0]
  return %1

fn <lambda1>[self.0]()
b0:
  %1 = *self.0
  %2 = %1.@count
  return %2
";
    assert_eq!(ir.trim(), expected.trim(), "\n{ir}");
}

// `private` on a separate line

/// The code and the text of each warning.
fn warnings(source: &str) -> Vec<(&str, String)> {
    let lowered = lower(&parse(source).unwrap());
    assert!(lowered.program.is_ok(), "{source}");
    let warnings = lowered.warnings.into_iter();
    warnings
        .map(|w| (&source[w.span.start..w.span.end], w.message))
        .collect()
}

#[test]
fn open_class_method_below_a_private_line() {
    let guest = "def self.guest : Int\n    1\n  end";
    let source =
        format!("class User\n  def self.a\n  end\n  private\n  {guest}\nend\nputs User.guest");
    let message = "a separate `private` line does not make `def self.guest` private. To make it \
                   private, write `private def self.guest`, to keep it public, move it above \
                   `private`";
    assert_eq!(warnings(&source), [(guest, message.to_string())]);
}

#[test]
fn private_class_method_below_a_private_line() {
    let class = "class User
  def self.guest : User
    create
  end
  private
  private def self.create : User
    User.new
  end
end
";
    assert_eq!(warnings(&format!("{class}puts User.guest")), []);
    check_error(
        &format!("{class}User.create"),
        "User.create",
        "`create` is a `private` method of class `User`, it can be called only from the text of \
         this class",
    );
}

#[test]
fn private_line_and_an_heir() {
    check_error(
        "class User\n  private\n  def secret : Int\n    1\n  end\nend
class Admin < User\n  def f : Int\n    secret\n  end\nend",
        "secret",
        "`secret` is a `private` method of class `User`, it is not visible to a subclass",
    );
    let def = "def name : Int\n    2\n  end";
    check_error(
        &format!(
            "class A\n  def name : Int\n    1\n  end\nend\nclass B < A\n  private\n  {def}\nend"
        ),
        def,
        "`name` is a public method of class `A`, `private` is extra here",
    );
}

#[test]
fn methods_that_are_never_private_below_a_private_line() {
    for (def, message) in [
        (
            "def to_s : String\n    \"\"\n  end",
            "`to_s` is needed for output, it cannot be `private`",
        ),
        (
            "def +(other : Money) : Money\n    self\n  end",
            "operator `+` cannot be `private`",
        ),
    ] {
        check_error(
            &format!("class Money\n  private\n  {def}\nend"),
            def,
            message,
        );
    }
}
