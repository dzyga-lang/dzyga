//! Errors in structs and operators that are seen before the run.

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

const POINT: &str = "struct Point\n  x : Int\n  y : Int = 2\nend\n";

// Declaration of a struct

#[test]
fn wrong_new() {
    let cases = [
        (
            "Point.new(y: 2)",
            "Point.new(y: 2)",
            "missing field `x` in the call to `Point.new`",
        ),
        (
            "Point.new(x: 1, z: 2)",
            "2",
            "struct `Point` has no field `z`",
        ),
        (
            "Point.zero",
            "Point.zero",
            "struct `Point` has no method `zero`",
        ),
    ];
    for (code, place, message) in cases {
        check_error(&format!("{POINT}{code}"), place, message);
    }
}

#[test]
fn taken_names() {
    for (source, message) in [
        (
            "class Point\nend\nstruct Point\nend",
            "class `Point` already exists",
        ),
        (
            "struct Point\nend\nstruct Point\nend",
            "struct `Point` already exists",
        ),
        (
            "struct Point\nend\nclass Point\nend",
            "struct `Point` already exists",
        ),
    ] {
        let second = source.rfind("Point").unwrap();
        assert_eq!(errors(source), [(second, "Point", message.to_string())]);
    }
    check_error(
        "struct Array\nend",
        "Array",
        "`Array` is a built-in type, choose another name for the struct",
    );
    check_error(
        "Point = 5\nstruct Point\nend",
        "Point",
        "`Point` is already a constant, choose another name for the struct",
    );
    check_error(
        "struct Point\n  def new\n  end\nend",
        "def new\n  end",
        "a struct already has `new`, it is created automatically",
    );
}

#[test]
fn struct_is_not_a_value() {
    check_error(
        &format!("{POINT}x = Point"),
        "Point",
        "`Point` is a struct, not a value. Create a new one like this: `Point.new(...)`",
    );
}

// Fields

#[test]
fn writable_is_not_needed() {
    let message = "`writable` is not needed in a `struct`: the field can be changed anyway";
    check_error("struct A\n  writable x : Int\nend", "writable", message);
    // The setter is not reported a second time.
    check_error(
        "struct A\n  writable x : Int\n  def x=(v : Int)\n  end\nend",
        "writable",
        message,
    );
}

#[test]
fn field_of_a_constant() {
    let message = "constant `ORIGIN` cannot be changed, neither can its fields";
    for code in ["ORIGIN.x = 5", "ORIGIN.x += 5"] {
        let source = format!("{POINT}ORIGIN = Point.new(x: 0)\n{code}");
        check_error(&source, "ORIGIN.x", message);
    }
}

// `self` in a lambda

#[test]
fn write_to_a_field_in_a_lambda() {
    let source = |body: &str| {
        format!("struct A\n  x : Int = 0\n  def f\n    g = ->() {{ {body} }}\n  end\nend")
    };
    let message = "field `x` cannot be changed in a lambda: the lambda sees a copy of the struct";
    for (body, place) in [
        ("x += 1", "x"),
        ("x = 1", "x"),
        ("self.x = 1", "self.x"),
        ("[1].each { |n| x = n }", "x"),
        ("->() { x = 1 }", "x"),
    ] {
        check_error(&source(body), place, message);
    }
    check_ok(&source("x"));
    check_ok("class A\n  x : Int = 0\n  def f\n    g = ->() { x += 1 }\n  end\nend");
}

// with

#[test]
fn wrong_with_of_self() {
    let source = |call: &str| format!("struct A\n  x : Int = 0\n  def f\n    {call}\n  end\nend");
    let cases = [
        ("self.with(z: 5)", "5", "struct `A` has no field `z`"),
        (
            "self.with(5)",
            "5",
            "`with` needs the name of a field: `name: value`",
        ),
        (
            "self.with(x: 5) { 1 }",
            "{ 1 }",
            "`with` does not take a block",
        ),
    ];
    for (call, place, message) in cases {
        check_error(&source(call), place, message);
    }
    check_ok(&source("self.with(x: 5)"));
    check_ok(&source("self.with"));
    let twice = parse(&source("self.with(x: 5, x: 6)")).unwrap_err();
    assert!(twice[0].message.contains("`x` is given twice"));
}

#[test]
fn own_with() {
    check_error(
        "struct A\n  def with : Int\n    1\n  end\nend",
        "def with : Int\n    1\n  end",
        "a struct already has `with`, it is created automatically",
    );
    check_error(
        "struct A\n  with : Int\nend",
        "with : Int",
        "a struct already has `with`, choose another name for the field",
    );
    check_ok("class A\n  def with : Int\n    1\n  end\nend");
}

// A struct inside itself

fn nested(name: &str) -> String {
    format!("struct `{name}` ends up inside itself. Make it a `class` or put it into an array")
}

#[test]
fn struct_inside_itself() {
    check_error("struct Node\n  prev : Node?\nend", "Node?", &nested("Node"));
    check_error("struct Node\n  prev : Node\nend", "Node", &nested("Node"));
    check_error(
        "struct A\n  b : B\nend\nstruct B\n  x : Int\n  a : A\nend",
        "A",
        &nested("A"),
    );
    // A struct outside the circle has nothing to do with it.
    check_error(
        "struct Out\n  a : A\nend\nstruct A\n  a : A\nend",
        "A",
        &nested("A"),
    );
}

#[test]
fn struct_inside_an_array_or_a_class() {
    check_ok("struct Tree\n  children : Array(Tree) = []\nend\nTree.new");
    check_ok("struct A\n  b : B\nend\nclass B\n  a : A?\nend");
    check_ok("struct A\n  f : A -> A\nend");
    check_ok("struct A\n  b : B\n  c : B\nend\nstruct B\n  x : Int\nend");
}

#[test]
fn long_chain_of_structs() {
    let mut source = String::new();
    for i in 0..5_000 {
        source += &format!("struct A{i}\n  prev : A{}\nend\n", i + 1);
    }
    check_ok(&source);
}

// Operators

#[test]
fn operator_twice() {
    let def = "def +(other : A) : A\n    self\n  end";
    let source = format!("struct A\n  {def}\n  {def}\nend");
    let second = source.rfind("def").unwrap();
    let message = "operator `+` already exists".to_string();
    assert_eq!(errors(&source), [(second, def, message)]);
}

#[test]
fn wrong_operators() {
    let one = "operator `+` must have one parameter: `def +(other : Type)`";
    let cases = [
        (
            "def - : A\n    self\n  end",
            None,
            "operator `-` must have one parameter: `def -(other : Type)`",
        ),
        ("def +(a : A, b : A) : A\n    self\n  end", None, one),
        (
            "def [] : Int\n    1\n  end",
            None,
            "`[]` needs at least one parameter",
        ),
        (
            "def []=(value : Int)\n  end",
            None,
            "`[]=` needs at least two parameters: an index and the new value",
        ),
        (
            "def +(a : A = 1) : A\n    self\n  end",
            Some("1"),
            "an operator parameter cannot have a default value",
        ),
        (
            "def +(&block) : A\n    self\n  end",
            Some("&block"),
            "an operator cannot have a block",
        ),
        (
            "def ==(other : A)\n  end",
            None,
            "`==` needs a result type, write `: Bool`",
        ),
        (
            "def ==(other : A) : Int\n    1\n  end",
            Some("Int"),
            "`==` returns `Bool`, write `: Bool`",
        ),
        (
            "def <=>(other : A)\n  end",
            None,
            "`<=>` needs a result type, write `: Int`",
        ),
        (
            "def <=>(other : A) : Bool\n    true\n  end",
            Some("Bool"),
            "`<=>` returns `Int`, write `: Int`",
        ),
        (
            "def +(other : A)\n  end",
            None,
            "`+` needs a result type: `def +(...) : Type`",
        ),
        (
            "def [](i : Int)\n  end",
            None,
            "`[]` needs a result type: `def [](...) : Type`",
        ),
        (
            "def []=(i : Int, value : Int) : Int\n    1\n  end",
            Some("Int"),
            "`[]=` has no result type",
        ),
    ];
    for (def, place, message) in cases {
        for word in ["class", "struct"] {
            let source = format!("{word} A\n  {def}\n  def hash : Int\n    1\n  end\nend");
            check_error(&source, place.unwrap_or(def), message);
        }
    }
    check_error(
        "struct A\n  private def +(other : A) : A\n    self\n  end\nend",
        "def +(other : A) : A\n    self\n  end",
        "operator `+` cannot be `private`",
    );
    check_ok("struct A\n  def <<(n : Int)\n  end\n  def []=(i : Int, value : Int)\n  end\nend");
}

// IR

#[test]
fn ir_of_a_struct() {
    let source = "struct P
  x : Int
  def later : (() -> Int)
    ->() { x }
  end
end
p = P.new(x: 1)
q = p
q.x = 5
[p][0].later";
    let ir = lower(&parse(source).unwrap()).program.unwrap().to_string();
    let expected = "
fn <main>()
b0:
  %0 = 1
  %1 = new P
  %2 = %1.@x = %0
  %3 = ready %1
  p.4 = %3
  %5 = p.4
  q.6 = %5
  %7 = place q.6
  %8 = 5
  %9 = %7.x = %8 int
  %10 = p.4
  %11 = [%10]
  %12 = 0
  %13 = place %11[%12] int 0
  %14 = %13.later()
  %15 = nil
  return %15

fn P.later(self.0)
b0:
  self.0 = cell self.0
  %1 = place *self.0
  %2 = snapshot %1
  %3 = cell %2
  %4 = <lambda1>[%3]
  return %4

fn <lambda1>[self.0]()
b0:
  %1 = place *self.0
  %2 = %1.@x
  return %2
";
    assert_eq!(ir.trim(), expected.trim(), "\n{ir}");
}
