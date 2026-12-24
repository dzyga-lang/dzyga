//! `*parts` and `*items`: what is seen before the run.

use dzyga_ir::lower;
use dzyga_syntax::parse;

#[track_caller]
fn check_errors(source: &str, expected: &[(&str, &str)]) {
    let errors = lower(&parse(source).unwrap()).program.err();
    let errors = errors.unwrap_or_else(|| panic!("no errors:\n{source}"));
    let found: Vec<_> = errors
        .iter()
        .map(|e| (&source[e.span.start..e.span.end], e.message.as_str()))
        .collect();
    assert_eq!(found, expected, "{source}");
}

const TYPES: &str = "error NotFound
  id : Int
end
enum Payment
  pending
  paid(sum : Int)
end
class User
  name : String = \"\"
end
struct Point
  x : Int = 0
end
def add(a : Int, b : Int) : Int
  a + b
end
def join(*parts : String, mark : String = \"-\") : String
  \"#{parts}#{mark}\"
end
def f(*a : Int, b : Int)
end
items = [1]
";

#[track_caller]
fn wrong(code: &str, place: &str, message: &str) {
    check_errors(&format!("{TYPES}{code}"), &[(place, message)]);
}

// `*parts`

#[test]
fn required_after_rest() {
    let message = "missing argument `b` in the call to `f`. Pass it by name: `b: ...`";
    wrong("f(1, 2)", "f(1, 2)", message);
    // `*items` does not fill the parameter after `*a` either.
    wrong("f(*items)", "f(*items)", message);
}

#[test]
fn rest_by_name() {
    let message =
        "`*parts` cannot be passed by name, write the values or an array with a star: `*list`";
    wrong("join(parts: [\"a\"])", "parts", message);
}

#[test]
fn rest_in_special_methods() {
    for (def, name, param) in [
        ("def +(*other : Money) : Money", "+", "*other : Money"),
        ("def [](*i : Int) : Int", "[]", "*i : Int"),
        ("def []=(i : Int, *v : Int)", "[]=", "*v : Int"),
        ("def name=(*value : String)", "name=", "*value : String"),
        ("def to_s(*a : Int) : String", "to_s", "*a : Int"),
        ("def hash(*a : Int) : Int", "hash", "*a : Int"),
    ] {
        let source = format!("class Money\n  {def}\n  end\nend");
        let message = format!("`{name}` cannot have a parameter with `*`");
        check_errors(&source, &[(param, &message)]);
    }
}

#[test]
fn other_signature_of_a_child() {
    for (parent, child) in [
        ("*food : String", "food : String"),
        ("food : String", "*food : String"),
        ("a : Int, *food : String", "*a : Int, food : String"),
    ] {
        let method = format!("def feed({child})\n  end");
        let source = format!(
            "class Animal\n  def feed({parent})\n  end\nend\nclass Dog < Animal\n  {method}\nend"
        );
        let message = format!(
            "parameters of `feed` must be the same as in class `Animal`: `def feed({parent})`"
        );
        check_errors(&source, &[(&method, &message)]);
    }
}

// `*items`

#[test]
fn extra_argument_near_a_splat() {
    let extra = "extra argument: `add` expects arguments: 2";
    wrong("add(1, 2, 3, *items)", "3", extra);
    wrong("add(1, *items, 2, 3)", "3", extra);
    wrong("add(*items, c: 1)", "c", "`add` has no parameter `c`");
    wrong("add(5, *items, a: 1)", "1", "argument `a` is given twice");
}

#[test]
fn extra_argument_of_a_lambda_near_a_splat() {
    wrong(
        "g : (Int -> Int) = ->(n) { n }\ng.call(1, 2, *items)",
        "2",
        "extra argument: lambda `g` expects arguments: 1",
    );
}

#[test]
fn no_splat_in_new() {
    for name in ["User", "NotFound", "Point"] {
        let message = format!("`{name}.new` needs the name of a field: `name: value`");
        wrong(&format!("{name}.new(*items)"), "*items", &message);
    }
    wrong(
        "Payment.paid(*items)",
        "*items",
        "a call to `Payment.paid` cannot have `*`, write arguments one by one",
    );
    wrong(
        "Payment.pending(*items)",
        "*items",
        "a call to `Payment.pending` cannot have `*`, write arguments one by one",
    );
}

#[test]
fn no_splat_in_builtin_functions() {
    wrong(
        "panic(*items)",
        "*items",
        "a call to `panic` cannot have `*`, write arguments one by one",
    );
    wrong(
        "loop(*items) { break }",
        "*items",
        "`loop` takes no arguments",
    );
    wrong("puts(*items, to: 1)", "1", "`puts` has no parameter `to`");
}

#[test]
fn no_splat_in_own_with() {
    check_errors(
        "struct P\n  x : Int\n  def f(*a : Int) : P\n    self.with(*a)\n  end\nend",
        &[("*a", "`with` needs the name of a field: `name: value`")],
    );
}

#[test]
fn no_splat_in_super_of_a_setter() {
    check_errors(
        "class A\n  name : String = \"\"\nend\nclass B < A\n  def name=(v : String)\n    super(*[v])\n  end\nend",
        &[("super(*[v])", "`name=` takes one argument: `super(v)`")],
    );
}

/// A call without `*` stays ordinary: the array is built before it.
#[test]
fn call_without_a_splat_is_ordinary() {
    let source = "def f(a : Int, *n : Float)\nend\nf(1, 2)\nf(1, *[2])";
    let text = lower(&parse(source).unwrap()).program.unwrap().to_string();
    assert!(text.contains("= [%1]"), "{text}");
    assert!(text.contains("= call f(%0, %2)"), "{text}");
    assert!(text.contains(", *%"), "{text}");
}
