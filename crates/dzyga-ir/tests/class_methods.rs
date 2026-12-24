//! Errors in `def self.` that are seen before the run.

use dzyga_ir::lower;
use dzyga_syntax::{Sources, parse};

/// The code each error points to, and its text.
fn errors(source: &str) -> Vec<(&str, String)> {
    let tree =
        parse(source).unwrap_or_else(|e| panic!("{}", e[0].render(&Sources::one("test", source))));
    let errors = lower(&tree).program.err();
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

const USER: &str = "def voice : String
  \"file\"
end
def guest : Int
  1
end
class User
  name : String
  def voice : String
    \"\"
  end
  def self.guest : User
    create(name: \"a\")
  end
  private def self.create(name : String) : User
    new(name: name)
  end
  def label : String
    \"\"
  end
";

/// `USER` with this code at the end of the class and after it.
#[track_caller]
fn user(inside: &str, after: &str, place: &str, message: &str) {
    check_error(&format!("{USER}{inside}\nend\n{after}"), place, message);
}

// Call

#[test]
fn wrong_calls() {
    user(
        "  def self.free(name : String) : User\n    new(name: name)\n  end",
        "User.free",
        "User.free",
        "missing argument `name` in the call to `User.free`",
    );
    user(
        "",
        "User.voice",
        "User.voice",
        "`voice` is an object method of class `User`, call it on an object",
    );
    user(
        "",
        "User.name",
        "User.name",
        "`name` is a field of class `User`, read it from an object",
    );
    user(
        "",
        "User.other",
        "User.other",
        "class `User` has no method `other`",
    );
}

// Names

#[test]
fn wrong_names() {
    for (def, message) in [
        (
            "def self.guest\n  end",
            "class method `guest` already exists",
        ),
        (
            "def self.new : User\n  end",
            "a class already has `new`, it is created automatically",
        ),
        (
            "def self.name=(value : String)\n  end",
            "only an object can have a setter, do not write `self.` before it",
        ),
        (
            "def self.+(other : User) : User\n    other\n  end",
            "only an object can have an operator, do not write `self.` before it",
        ),
    ] {
        user(&format!("  {def}"), "", def, message);
    }
}

// What is visible inside

#[test]
fn no_object_inside() {
    let none = "there is no object in `def self.`";
    for (body, place, message) in [
        (
            "puts name",
            "name",
            format!("`name` is a field, but {none}"),
        ),
        (
            "name(1)",
            "name(1)",
            format!("`name` is a field, but {none}"),
        ),
        (
            "voice",
            "voice",
            format!("`voice` is an object method, but {none}"),
        ),
        (
            "self",
            "self",
            format!("`self` is not allowed here: {none}"),
        ),
        (
            "self.create(\"a\")",
            "self",
            format!("`self` is not allowed here: {none}"),
        ),
        (
            "name = \"a\"",
            "name",
            format!("`name` is a field, but {none}. Choose another name for the variable"),
        ),
        (
            "->() { name }",
            "name",
            format!("`name` is a field, but {none}"),
        ),
    ] {
        user(
            &format!("  def self.f\n    {body}\n  end"),
            "",
            place,
            &message,
        );
    }
}

#[test]
fn names_of_parent_fields_inside() {
    let admin = |def: &str| format!("class Admin < User\n  {def}\n  end\nend");
    user(
        "",
        &admin("def self.f\n    name = \"a\""),
        "name",
        "`name` is a field, but there is no object in `def self.`. Choose another name for the \
         variable",
    );
    user(
        "",
        &admin("def self.f(name : String)\n    name = \"a\""),
        "name",
        "`name` is a parameter here, it cannot be changed. Create a variable with another name",
    );
}

#[test]
fn bare_name_in_a_method() {
    // The file has a `guest` function too, but it is not taken silently.
    let message = "`guest` is a class method, write `User.guest`";
    for body in ["guest", "guest()", "self.guest"] {
        user(&format!("  def f\n    {body}\n  end"), "", body, message);
    }
    user("  other : User = guest", "", "guest", message);
    check_error(
        "class A\n  def self.next_code : Int\n    1\n  end\n  def f\n    next_code\n  end\nend",
        "next_code",
        "`next_code` is a class method, write `A.next_code`",
    );
}

// `private`

#[test]
fn private_def_self() {
    let message = "`create` is a `private` method of class `User`, it can be called only from the \
                   text of this class";
    let call = "User.create(\"a\")";
    user("", call, call, message);
    user(
        "",
        &format!("class Admin < User\n  def self.f\n    {call}\n  end\nend"),
        call,
        message,
    );
    user(
        &format!("  class Item\n    def f\n      {call}\n    end\n  end"),
        "",
        call,
        message,
    );
    for body in ["create", "create(\"a\")"] {
        user(
            "",
            &format!("class Admin < User\n  def self.f\n    {body}\n  end\nend"),
            body,
            "`create` is a `private` method of class `User`, it is not visible to a subclass",
        );
    }
}

// An own `def self.` instead of the parent one

#[test]
fn wrong_override() {
    let need = "must be the same as in class `User`: `def self.guest : User`";
    for (def, place, message) in [
        (
            "def self.guest : Admin\n    new(name: \"a\")\n  end",
            "Admin",
            format!("the result type of `guest` {need}"),
        ),
        (
            "def self.guest(name : String) : User\n    new(name: name)\n  end",
            "",
            "parameters of `guest` must be the same as in class `User`: `def self.guest : User`"
                .into(),
        ),
        (
            "def self.create : User\n    guest\n  end",
            "",
            "`create` is a `private` method of class `User`, choose another name for the method"
                .into(),
        ),
    ] {
        let place = if place.is_empty() { def } else { place };
        let class = format!("class Admin < User\n  {def}\nend");
        user("", &class, place, &message);
    }
    let def = "def self.guest : User\n    new(name: \"a\")\n  end";
    user(
        "",
        &format!("class Admin < User\n  private {def}\nend"),
        def,
        "`guest` is a public method of class `User`, `private` is extra here",
    );
}

#[test]
fn methods_of_the_object_are_checked_separately() {
    check_ok(&format!(
        "{USER}  def self.title : String\n    \"\"\n  end\nend
class Admin < User
  def title(short : Bool) : String
    \"\"
  end
  def self.label(n : Int) : Int
    n
  end
end"
    ));
}

// `super`

#[test]
fn wrong_super() {
    let admin = |name: &str| {
        format!("class Admin < User\n  def self.{name} : String\n    super\n  end\nend")
    };
    for name in ["label", "to_s", "name"] {
        let message = format!("class `User` and its ancestors have no method `self.{name}`");
        user("", &admin(name), "super", &message);
    }
    for (word, title) in [("class", "class"), ("struct", "struct")] {
        check_error(
            &format!("{word} A\n  def self.f\n    super\n  end\nend"),
            "super",
            &format!("{title} `A` has no parent, there is nothing for `super` to call"),
        );
    }
}
