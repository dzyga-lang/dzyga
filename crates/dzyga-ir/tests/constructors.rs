//! Errors about an own `new`: `def self.new` and `super` in it.

use dzyga_ir::lower;
use dzyga_syntax::{Sources, parse};

/// The code each error points to, and its text.
fn errors(source: &str) -> Vec<(&str, String)> {
    let tree =
        parse(source).unwrap_or_else(|e| panic!("{}", e[0].render(&Sources::one("test", source))));
    let lowered = lower(&tree);
    let errors = lowered.program.err().unwrap_or(lowered.type_errors);
    errors
        .into_iter()
        .map(|e| (&source[e.span.start..e.span.end], e.message))
        .collect()
}

/// The program has one error, it points at `place` and has all these words.
#[track_caller]
fn wrong(source: &str, place: &str, words: &[&str]) {
    let errors = errors(source);
    let [(at, message)] = &errors[..] else {
        panic!("{errors:#?}\n{source}");
    };
    assert_eq!(*at, place, "{message}\n{source}");
    let has = |word: &&str| message.contains(word);
    assert!(words.iter().all(has), "{message}\n{source}");
}

#[track_caller]
fn fine(source: &str) {
    assert_eq!(errors(source), [], "\n{source}");
}

/// `User` with fields `name`, `email`, `private hash` and `private count` and this `new`.
fn user(new: &str) -> String {
    format!(
        "class User
  name : String
  email : String = \"\"
  private hash : String
  private count : Int = 0
  {new}
  def greet
    puts name
  end
end
"
    )
}

/// The same with `def self.new(name : String) : User` and this body.
fn body(lines: &str) -> String {
    let lines = lines.replace('\n', "\n    ");
    user(&format!(
        "def self.new(name : String) : User\n    {lines}\n  end"
    ))
}

const SUPER: &str = "super(name: name, hash: name)";

// Declaration

#[test]
fn result_type() {
    for result in ["", " : String", " : User?", " : Array(User)"] {
        let new = format!("def self.new(name : String){result}\n    {SUPER}\n  end");
        wrong(&user(&new), &new, &["must be `User`", ": User`"]);
    }
    let new = "def self.new : Box(Int)\n    super()\n  end";
    wrong(
        &format!("class Box(T)\n  {new}\nend"),
        new,
        &["must be `Box(T)`"],
    );
    let new = "def self.new : User\n    super(\"Boss\")\n  end";
    let admin = format!("{}class Admin < User\n  {new}\nend", body(SUPER));
    wrong(&admin, new, &["must be `Admin`"]);
}

#[test]
fn no_object_inside() {
    for (line, place) in [
        ("puts hash", "hash"),
        ("puts self", "self"),
        ("greet", "greet"),
    ] {
        for lines in [
            format!("{line}\n{SUPER}"),
            format!("user = {SUPER}\n{line}\nuser"),
        ] {
            wrong(&body(&lines), place, &["no object"]);
        }
    }
}

#[test]
fn not_supported_yet() {
    let logged = "decorator logged\n  around do |call|\n    try call.run\n  end\nend\n";
    for (new, place) in [
        ("private def self.new : User", "private"),
        ("def self.new(*names : String) : User", "*names : String"),
        (
            "def self.new(&block : Int -> nil) : User",
            "&block : Int -> nil",
        ),
    ] {
        let source = user(&format!("{new}\n    super(name: \"\", hash: \"\")\n  end"));
        wrong(&source, place, &["not supported yet"]);
    }
    let new = "def self.new(x : T) : User forall T\n    super(name: \"\", hash: \"\")\n  end";
    wrong(&user(new), new, &["not supported yet"]);
    let new = "def self.new : User\n    super(name: \"\", hash: \"\")\n  end";
    let source = format!("{logged}{}", user(&format!("@logged\n  {new}")));
    wrong(&source, new, &["not supported yet"]);
}

#[test]
fn other_types_have_no_own_new() {
    for (word, title) in [("struct", "a struct"), ("actor", "an actor")] {
        let new = "def self.new : A\n    super()\n  end";
        let errors = errors_of(&format!("{word} A\n  {new}\nend"));
        assert_eq!(errors[0].0, new, "{word}");
        assert!(errors[0].1.starts_with(title), "{errors:?}");
    }
}

fn errors_of(source: &str) -> Vec<(String, String)> {
    let errors = errors(source).into_iter();
    errors.map(|(at, text)| (at.to_string(), text)).collect()
}

// Call

#[test]
fn only_parameters_are_accepted() {
    let user = body(SUPER);
    let call = "User.new(name: \"Anya\", hash: \"x\")";
    wrong(&format!("{user}{call}"), "\"x\"", &["`User.new`", "`hash`"]);
    wrong(&format!("{user}User.new"), "User.new", &["`name`"]);
    let guest = "class User\n  name : String\n  def self.new : User\n    super(name: \"Guest\")\n  end\nend\n";
    let call = "User.new(name: \"Anya\")";
    wrong(&format!("{guest}{call}"), "\"Anya\"", &["`name`"]);
    wrong(&format!("{user}User.new(1)"), "1", &["String", "Int"]);
    fine(&format!(
        "{user}User.new(\"Anya\")\nUser.new(name: \"Anya\")"
    ));
}

#[test]
fn can_raise() {
    let down = "error Down\nend\n";
    let new = "def self.new(id : Int) : User raises Down\n    raise Down.new if id == 0\n    super(name: \"\", hash: \"\")\n  end";
    let user = format!("{down}{}", user(new));
    let call = "User.new(1)";
    fine(&format!("{user}user = {call}"));
    let get = |class: &str| format!("def get : {class}\n  {class}.new(1)\nend");
    wrong(&format!("{user}{}", get("User")), call, &["raises Down"]);
    let admin = format!("{user}class Admin < User\nend\n");
    let call = "Admin.new(1)";
    fine(&format!("{admin}user = {call}"));
    wrong(&format!("{admin}{}", get("Admin")), call, &["raises Down"]);
    let own = "def self.new : Admin\n    super(1)\n  end";
    wrong(
        &format!("{user}class Admin < User\n  {own}\nend"),
        "super(1)",
        &["Down"],
    );
    for call in ["super(1)", "try super(1)"] {
        let own = format!("def self.new : Admin raises Down\n    {call}\n  end");
        fine(&format!("{user}class Admin < User\n  {own}\nend"));
    }
    wrong(
        &format!("{}User.new!(\"a\")", body(SUPER)),
        "User.new!(\"a\")",
        &["!"],
    );
}

// `super`

#[test]
fn fields_of_super() {
    for (line, place, words) in [
        ("super(name: name)", "super(name: name)", &["`hash`"][..]),
        (
            "super(name: name, hash: name, count: 5)",
            "5",
            &["`count`", "`private` with a default value"],
        ),
        ("super(name)", "name", &["the name of a field"]),
        ("super", "super", &["the names of its fields"]),
        ("super(name: name, hash: name, x: 1)", "1", &["`x`"]),
        ("super(name: 1, hash: name)", "1", &["String", "Int"]),
        (
            "super(name: name, hash: name) { 1 }",
            "{ 1 }",
            &["does not take a block"],
        ),
    ] {
        wrong(&body(line), place, words);
    }
}

#[test]
fn super_of_a_subclass() {
    let user = body(SUPER);
    let admin = |line: &str| {
        format!(
            "{user}class Admin < User\n  level : Int\n  def self.new : Admin\n    {line}\n  end\nend"
        )
    };
    fine(&admin("super(\"Boss\", level: 5)"));
    for (line, place, words) in [
        ("super(\"Boss\")", "super(\"Boss\")", "`level`"),
        ("super(level: 5)", "super(level: 5)", "`name`"),
        ("super", "super", "write them"),
        ("super(\"Boss\", level: 5, hash: \"x\")", "\"x\"", "`hash`"),
        ("super(\"Boss\", level: \"5\")", "\"5\"", "Int"),
    ] {
        wrong(&admin(line), place, &[words]);
    }
}

// The body

#[test]
fn one_super() {
    let new = "def self.new : User\n    puts 1\n  end";
    wrong(&user(new), new, &["`super(...)`"]);
    let new = "def self.new : User\n  end";
    wrong(&user(new), new, &["`super(...)`"]);
    let second = "super(name: \"b\", hash: \"\")";
    wrong(
        &body(&format!("user = {SUPER}\n{second}")),
        second,
        &["only one `super`"],
    );
}

#[test]
fn only_right_in_the_body() {
    for lines in [
        "if name == \"\"\n  S\nelse\n  panic \"no\"\nend",
        "case name\nin \"\" then S\nin _ then panic \"no\"\nend",
        "while true\n  S\nend",
        "[1].each { |n| S }",
        "make = ->() { S }\nmake.call",
        "begin\n  S\nend",
        "S if name == \"\"",
        "S rescue nil",
        "S.greet",
        "user = name == \"\" ? S : S2",
        "users = [S]",
        "S\nrescue e : Error\n  panic \"no\"",
        "S\nfinally\n  puts 1",
    ] {
        let lines = lines.replace("S2", "nil").replace('S', SUPER);
        let source = body(&lines);
        let errors = errors_of(&source);
        let is_told =
            |(at, message): &(String, String)| at == SUPER && message.contains("right in the body");
        assert!(errors.iter().any(is_told), "{errors:#?}\n{source}");
    }
    let new = format!(
        "def self.new(name : String) : User\n    requires {SUPER} == name\n    {SUPER}\n  end"
    );
    let errors = errors_of(&user(&new));
    assert_eq!(errors[0].0, SUPER, "{errors:#?}");
}

#[test]
fn gives_its_object() {
    let made = format!("user = {SUPER}\n");
    fine(&body(&format!("{made}user.greet\nuser")));
    fine(&body(&format!("user : User = {SUPER}\nuser")));
    for (lines, place) in [
        (format!("other = Other.user\n{made}other"), "other"),
        (format!("{made}user = Other.user\nuser"), "user"),
        (format!("{made}user ??= Other.user\nuser"), "user"),
        (
            format!("{made}[1].each {{ |n| user = Other.user }}\nuser"),
            "user",
        ),
        (format!("{made}user.greet"), "user.greet"),
        (format!("{SUPER}\nputs 1"), "puts 1"),
    ] {
        let source =
            body(&lines) + "module Other\n  def user : User\n    User.new(\"a\")\n  end\nend\n";
        let errors = errors_of(&source);
        assert_eq!(errors[0].0, place, "{errors:#?}\n{source}");
    }
    let lines = format!("user = Other.user\nuser = {SUPER}\nuser");
    let source =
        body(&lines) + "module Other\n  def user : User\n    User.new(\"a\")\n  end\nend\n";
    wrong(&source, "user", &["a new variable"]);
}

#[test]
fn no_return() {
    let source = body(&format!("return CACHED if name == \"\"\n{SUPER}"));
    let source = format!("{source}CACHED = User.new(\"a\")\n");
    wrong(&source, "return CACHED", &["`return`"]);
    let source = body(&format!("[1].each {{ |n| return CACHED }}\n{SUPER}"));
    let source = format!("{source}CACHED = User.new(\"a\")\n");
    wrong(&source, "return CACHED", &["`return`"]);
    fine(&body(&format!(
        "double = ->(n : Int) {{ return n * 2 }}\nputs double.call(1)\n{SUPER}"
    )));
}

// Subclasses

#[test]
fn new_of_a_subclass() {
    let user = body(SUPER);
    let admin = format!("{user}class Admin < User\n  level : Int\n  private code : Int = 0\nend\n");
    fine(&format!("{admin}Admin.new(\"Anya\", level: 5)"));
    for (call, place, words) in [
        ("Admin.new(\"Anya\")", "", &["`level`", "`Admin.new`"][..]),
        (
            "Admin.new(name: \"Anya\", hash: \"\", level: 5)",
            "\"\"",
            &["`hash`"],
        ),
        ("Admin.new(\"Anya\", 5, level: 1)", "5", &["`Admin.new`"]),
        (
            "Admin.new(\"Anya\", level: 5, code: 1)",
            "1",
            &["`code`", "`private` with a default value"],
        ),
        ("Admin.new(\"Anya\", level: \"5\")", "\"5\"", &["Int"]),
    ] {
        let place = if place.is_empty() { call } else { place };
        wrong(&format!("{admin}{call}"), place, words);
    }
}

#[test]
fn field_with_the_name_of_a_parameter() {
    let user = "class User\n  def self.new(level : String) : User\n    super()\n  end\nend\n";
    wrong(
        &format!("{user}class Admin < User\n  level : Int\nend\nclass Owner < Admin\nend"),
        "Int",
        &["`level`", "`User.new`"],
    );
}

#[test]
fn signature_is_free() {
    let user = body(SUPER);
    fine(&format!(
        "{user}class Admin < User\n  def self.new : Admin\n    super(\"Boss\")\n  end\nend\nAdmin.new"
    ));
}

// Other places

#[test]
fn json() {
    let user = "class User
  include Json
  def self.new : User
    super()
  end
end
class Admin < User
end
puts User.new.to_json
";
    fine(user);
    for (ty, title) in [
        ("User", "`User`"),
        ("Array(User)", "`User`"),
        ("Admin", "`Admin`"),
    ] {
        let source = format!("{user}begin\n  try JSON.parse(\"\", {ty})\nrescue e : Error\nend");
        let errors = errors_of(&source);
        assert_eq!(errors.len(), 1, "{errors:#?}");
        assert_eq!(errors[0].0, title.replace('`', ""), "{errors:#?}");
        assert!(errors[0].1.contains("not supported yet") && errors[0].1.contains(title));
    }
}

#[test]
fn types_in_parentheses() {
    let source = "class Box(T)
  items : Array(T)
  def self.new(first : T) : Box(T)
    super(items: [first])
  end
end
Box(Int).new(1)
";
    fine(source);
    wrong(&format!("{source}Box(Int).new(\"a\")"), "\"a\"", &["Int"]);
}

#[test]
fn it_can_change_nothing() {
    // `requires` must change nothing, and an own `new` of a parent runs setters of a subclass.
    let source = |line: &str| {
        format!(
            "class User
  def self.new : User
    super()
  end
end
class Admin < User
  level : Int = 1
  def level=(value : Int)
    {line}
    level = value
  end
end
def f(n : Int)
  requires Admin.new.level > n
end
f(0)"
        )
    };
    fine(&source("next_level = value + 1"));
    let errors = errors_of(&source("puts value"));
    assert!(errors[0].1.contains("prints"), "{errors:#?}");
}
