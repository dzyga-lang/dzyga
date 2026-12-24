//! `Hash`, `Set`, tuples and `hash`: what is seen before the run.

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
    assert_eq!(errors(source), [(place, message.to_string())]);
}

#[track_caller]
fn check_ok(source: &str) {
    if let Err(errors) = lower(&parse(source).unwrap()).program {
        panic!("{}", errors[0].render(&Sources::one("test", source)));
    }
}

// The names `Hash`, `Set` and `Range` are taken

#[test]
fn taken_type_names() {
    for name in ["Hash", "Set", "Range"] {
        for (source, what) in [
            (format!("class {name}\nend"), "the class"),
            (format!("struct {name}\nend"), "the struct"),
            (format!("enum {name}\n  a\nend"), "the `enum`"),
            (format!("module {name}\nend"), "the module"),
            (format!("error {name}\nend"), "the error"),
        ] {
            let message = format!("`{name}` is a built-in type, choose another name for {what}");
            check_error(&source, name, &message);
            check_error(&format!("module Shop\n{source}\nend"), name, &message);
        }
    }
}

#[test]
fn taken_constant_names() {
    for name in ["Hash", "Set", "Range"] {
        let message = format!("`{name}` is a built-in type, choose another name for the constant");
        check_error(&format!("{name} = 5"), name, &message);
        check_error(&format!("module Shop\n  {name} = 5\nend"), name, &message);
    }
}

// Creating a `Hash` and a `Set`

#[test]
fn wrong_creation() {
    let hash = "`Hash` is a built-in type, create it like this: `{\"a\" => 1}`, an empty one: `{}`";
    let set = "`Set` is a built-in type, create it like this: `Set[1, 2]`, an empty one: `Set[]`";
    let range = "`Range` is a built-in type, create it like this: `1..3`, without an end: `1..`";
    for (source, place, message) in [
        ("x = Range.new(1, 3)", "Range", range),
        ("x = Range", "Range", range),
        ("x = Set.new", "Set", set),
        ("x = Set", "Set", set),
        ("x = Set.new([1])", "Set", set),
        ("x = Hash.new", "Hash", hash),
        ("x = Hash[\"a\", 1]", "Hash", hash),
        ("def f\n  puts Hash\nend", "Hash", hash),
    ] {
        check_error(source, place, message);
    }
}

#[test]
fn ir_of_a_walk_over_pairs() {
    let source = "for (x, _), title in {(1, 2) => 3}\n  puts title\nend\ny = Set[1]";
    let program = lower(&parse(source).unwrap()).program.unwrap().to_string();
    for line in [
        "%4 = {%2 => %3}",
        "walk pairs %4",
        "= item %4 ",
        "= value %4 ",
        "check tuple",
        "= Set[%",
    ] {
        assert!(program.contains(line), "no `{line}`:\n{program}");
    }
}

// Unpacking a tuple

#[test]
fn field_of_the_parent_on_the_left() {
    let parent = "class A\n  writable count : Int = 0\nend\n";
    let source = |body: &str| format!("{parent}class B < A\n  {body}\n  end\nend");
    check_error(
        &source("def f(t : (Int, Int))\n    count, sum = t\n    puts count, sum"),
        "count",
        "`count` is a field of class `A`, choose another name for the variable",
    );
    check_error(
        &source("def f(t : (Int, Int))\n    t.map { |(count, _)| 1 }"),
        "count",
        "`count` is a field of class `A`, choose another name for the block parameter",
    );
    check_error(
        &source("def f(t : (Int, Int))\n    for (_, count) in [t]\n    end"),
        "count",
        "`count` is a field of class `A`, choose another name for the variable",
    );
    check_error(
        &source("def f(count : Int)\n    count, sum = (1, 2)"),
        "count",
        "`count` is a parameter here, it cannot be changed. Write the field as `self.count`",
    );
}

#[test]
fn block_on_the_left() {
    check_error(
        "def f(&block : Int -> Int)\n  a, block = (1, 2)\nend",
        "block",
        "block `block` cannot be replaced",
    );
}

#[test]
fn new_name_on_the_right() {
    check_error(
        "a, b = (1, a)",
        "a",
        "there is no variable `a` yet, it will appear after this assignment",
    );
}

#[test]
fn for_with_a_taken_name_in_a_group() {
    let source = "name = 1\nfor (name, (_, age)) in [(1, (2, 3))]\nend";
    let lowered = lower(&parse(source).unwrap());
    assert!(lowered.program.is_ok());
    let warnings: Vec<_> = lowered
        .warnings
        .iter()
        .map(|w| (&source[w.span.start..w.span.end], w.message.as_str()))
        .collect();
    assert_eq!(
        warnings,
        [(
            "for (name, (_, age)) in [(1, (2, 3))]",
            "`name` already exists, in the loop it is another variable, `name` outside will not \
             change"
        )]
    );
}

#[test]
fn for_over_pairs_with_a_taken_name() {
    let source = "age = 10\nfor _, age in {1 => 2}\nend";
    let warnings = lower(&parse(source).unwrap()).warnings;
    let [warning] = &warnings[..] else {
        panic!("one warning expected: {warnings:?}");
    };
    assert_eq!(
        warning.message,
        "`age` already exists, in the loop it is another variable, `age` outside will not change"
    );
}

#[test]
fn ir_of_unpacking() {
    let program = lower(&parse("c = 0\n(a, _), c = ((1, 2), 3)").unwrap()).program;
    assert_eq!(
        program.unwrap().to_string(),
        "fn <main>()
b0:
  %0 = 0
  c.1 = %0
  %2 = 1
  %3 = 2
  %4 = (%2, %3)
  %5 = 3
  %6 = (%4, %5)
  %7 = check tuple %6 2
  %8 = part %6 0
  %9 = check tuple %8 2
  a.10 = part %8 0
  %11 = part %6 1
  c.1 = %11
  %12 = nil
  return %12
"
    );
}

// A struct inside itself

#[test]
fn struct_inside_itself_through_a_tuple() {
    let message = "struct `Node` ends up inside itself. Make it a `class` or put it into an array";
    for ty in ["(Node, Int)?", "(Int, (Node, Node))"] {
        check_error(&format!("struct Node\n  prev : {ty}\nend"), ty, message);
    }
    check_ok("struct Node\n  all : (Array(Node), Int)\nend");
    check_ok("struct A\n  n : Int\nend\nstruct B\n  pair : (A, A)\n  other : (A, Int)\nend");
}

#[test]
fn struct_inside_itself_through_a_hash_or_a_set() {
    check_ok("struct Tree\n  children : Hash(String, Tree) = {}\nend");
    check_ok("struct Tree\n  children : Set(Tree) = Set[]\nend");
    check_ok("struct Tree\n  children : Hash(Tree, (Tree, Int)) = {}\nend");
}

// `hash`

#[test]
fn wrong_hash() {
    for (def, place, message) in [
        (
            "def hash\n  end",
            "def hash\n  end",
            "`hash` needs a result type: `def hash : Int`",
        ),
        (
            "def hash : String\n    \"\"\n  end",
            "String",
            "`hash` returns `Int`, write `: Int`",
        ),
        (
            "def hash(n : Int) : Int\n    n\n  end",
            "def hash(n : Int) : Int\n    n\n  end",
            "`hash` has no parameters",
        ),
        (
            "private def hash : Int\n    1\n  end",
            "def hash : Int\n    1\n  end",
            "keys are looked up by `hash`, it cannot be `private`",
        ),
    ] {
        for word in ["class", "struct"] {
            check_error(&format!("{word} A\n  {def}\nend"), place, message);
        }
    }
    check_ok("class A\n  def hash : Int\n    1\n  end\nend");
}

#[test]
fn arguments_of_hash() {
    let source = |code: &str| format!("class A\n  def f\n    {code}\n  end\nend");
    check_error(
        &source("self.hash(1)"),
        "self.hash(1)",
        "`hash` takes no arguments and no block",
    );
}

const EQUAL: &str = "def ==(other : A) : Bool\n    true\n  end";
const NO_HASH: &str = "`==` needs its own `hash` with it, write `def hash : Int` next to it";

#[test]
fn equality_without_hash() {
    for word in ["class", "struct"] {
        check_error(&format!("{word} A\n  {EQUAL}\nend"), EQUAL, NO_HASH);
    }
    // A field and a method of the class itself do not help.
    for other in ["hash : Int = 1", "def self.hash : Int\n    1\n  end"] {
        check_error(
            &format!("class A\n  {other}\n  {EQUAL}\nend"),
            EQUAL,
            NO_HASH,
        );
    }
}

#[test]
fn equality_without_hash_in_an_heir() {
    let parent = format!("class A\n  {EQUAL}\n  def hash : Int\n    1\n  end\nend\n");
    let own = EQUAL.replace("true", "false");
    check_error(
        &format!("{parent}class Dog < A\n  {own}\nend"),
        &own,
        NO_HASH,
    );
    check_ok(&format!("{parent}class Dog < A\nend"));
    check_ok(&format!(
        "{parent}class Dog < A\n  {own}\n  def hash : Int\n    super\n  end\nend"
    ));
}
