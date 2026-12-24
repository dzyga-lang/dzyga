//! Types of values and type errors. Only compiled programs need them for now.

use dzyga_ir::{Program, lower};
use dzyga_syntax::parse;

/// Type errors: the code each one points at and its text.
fn errors(source: &str) -> Vec<(&str, String)> {
    let lowered = lower(&parse(source).unwrap());
    assert!(lowered.program.is_ok(), "{source}");
    let errors = lowered.type_errors.into_iter().map(|found| {
        let span = found.error.span;
        (&source[span.start..span.end], found.error.message)
    });
    errors.collect()
}

#[track_caller]
fn check_error(source: &str, place: &str, message: &str) {
    assert_eq!(errors(source), [(place, message.to_string())], "{source}");
}

#[track_caller]
fn check_ok(source: &str) {
    assert_eq!(errors(source), [], "{source}");
}

/// Types of variables of the file: `x: Int`.
fn variables(source: &str) -> Vec<String> {
    let program = lower(&parse(source).unwrap()).program.unwrap();
    let vars = &program.functions[Program::MAIN].vars;
    let vars = vars.iter().filter_map(|var| {
        let name = var.name.as_ref()?;
        Some(format!("{name}: {}", var.ty.name()))
    });
    vars.collect()
}

#[test]
fn types_of_operations() {
    let source = "a = 1 + 1.5\nb = 1 == 1.0\nc = 7 / 2\nd = 1 <=> 2.5\ne = true != false\n\
                  f = 1 << 3\ng = -2.5\nh = !b\ni = 2.5.round\nj = c.to_f.abs\nk = [1]";
    let expected = [
        "a: Float",
        "b: Bool",
        "c: Int",
        "d: Int",
        "e: Bool",
        "f: Int",
        "g: Float",
        "h: Bool",
        "i: Int",
        "j: Float",
        "k: Dynamic",
    ];
    assert_eq!(variables(source), expected);
    check_ok(source);
}

#[test]
fn operations_with_wrong_types() {
    for (code, op, left, right) in [
        ("1 + true", "+", "Int", "Bool"),
        ("1 == true", "==", "Int", "Bool"),
        ("true < false", "<", "Bool", "Bool"),
        ("1.5 & 2", "&", "Float", "Int"),
        ("1.5 +% 2", "+%", "Float", "Int"),
        ("1 + \"a\"", "+", "Int", "String"),
    ] {
        let message = format!("`{op}` does not work with `{left}` and `{right}`");
        check_error(&format!("x = {code}"), code, &message);
    }
    check_error("x = ~1.5", "~1.5", "`~` does not work with `Float`");
    check_error("t = true\nx = -t", "-t", "`-` does not work with `Bool`");
}

#[test]
fn methods_that_do_not_exist() {
    for (code, ty, name) in [
        ("7.round", "Int", "round"),
        ("7.to_i", "Int", "to_i"),
        ("1.5.to_f", "Float", "to_f"),
        ("true.abs", "Bool", "abs"),
    ] {
        let message = format!("`{ty}` has no method `{name}`");
        check_error(&format!("x = {code}"), code, &message);
    }
    let message = "method `abs` takes no arguments";
    check_error("x = 5.abs(1)", "5.abs(1)", message);
}

#[test]
fn signature_without_types() {
    let message = "parameter `x` has no type, write it: `x : Int`";
    check_error("def double(x) : Int\n  x * 2\nend\ndouble(1)", "x", message);
    let message = "`+` does not work with `nil` and `Int`";
    let source = "def report(n : Int)\n  puts n\nend\nx = report(1) + 1";
    check_error(source, "report(1) + 1", message);
}

#[test]
fn types_in_a_signature_that_are_not_supported() {
    let source = "def f(name : String) : Int?\n  5\nend\nf(\"a\")";
    let expected = [
        ("String", "not supported yet: type `String`".to_string()),
        ("Int?", "not supported yet: type `Int?`".to_string()),
    ];
    assert_eq!(errors(source), expected);
    let source = "x : Hash(String, Array(Int)) = {}";
    let message = "not supported yet: type `Hash(String, Array(Int))`";
    check_error(source, "Hash(String, Array(Int))", message);
}

#[test]
fn type_of_a_variable_does_not_change() {
    let advice = ", write `.round`, `.floor` or `.to_i`";
    let message = format!("`x` is `Int`, but the new value is `Float`{advice}");
    check_error("x = 1\nx = 2.5", "x = 2.5", &message);
    let message = format!("`count` is `Int`, but the new value is `Float`{advice}");
    check_error("count = 1\ncount += 0.5", "count += 0.5", &message);
    let message = "`x` is `Bool`, but the new value is `Int`";
    check_error("x = true\nwhile x\n  x = 0\nend", "x = 0", message);
    check_ok("x = 1.5\nx += 1");
    check_ok("x : Float = 1.5\nx = 3");
    check_ok("x : Int = 1\nx = 2");
}

#[test]
fn integer_where_a_float_is_needed() {
    let half = "def half(x : Float) : Float\n  x / 2\nend\nn = 3\n";
    let message = "expected `Float`, but this is `Int`, write `.to_f`";
    check_ok(&format!("{half}half(3)\nhalf(-3)\nhalf(n.to_f)"));
    check_error(&format!("{half}half(n)"), "n", message);
    check_error(&format!("{half}half(x: n)"), "n", message);
    check_error("x : Float = 1 + 2", "1 + 2", message);
    let source = "def f(a : Int, b : Float = a * 2) : Float\n  b\nend\nf(1)";
    check_error(source, "a * 2", message);
    let message = "expected `Int`, but this is `Float`, write `.round`, `.floor` or `.to_i`";
    check_error("def f : Int\n  1.5\nend\nf()", "1.5", message);
}

#[test]
fn conditions_are_bool() {
    let not_bool = |ty: &str| format!("a condition must be `Bool`, but this is `{ty}`");
    for (source, place, ty) in [
        ("if 0\nend", "0", "Int"),
        ("while 1.5\nend", "1.5", "Float"),
        ("x = 1 && true", "1", "Int"),
        ("x = true || 2.5", "2.5", "Float"),
        ("x = !5", "5", "Int"),
        ("x = 5 ? 1 : 2", "5", "Int"),
    ] {
        check_error(source, place, &not_bool(ty));
    }
}

#[test]
fn types_of_branches() {
    let source = "ready = true\nx = if ready then 1 else 2.5 end";
    let message = "branches have different types: `Int` and `Float`";
    check_error(source, "if ready then 1 else 2.5 end", message);
    check_ok("x : Float = if true then 1 else 2.5 end");
    let source = "def f(n : Int) : Int\n  if n > 0\n    5\n  end\nend\nf(1)";
    let message = "this can be `nil`: not every branch gives `Int`. Add `else` with a value";
    check_error(source, "if n > 0\n    5\n  end", message);
}

#[test]
fn branch_that_leaves_does_not_change_the_type() {
    let source = "def f(n : Int) : Int\n  x = if n > 0 then n else panic(\"no\") end\n  \
                  y = if n > 1 then n else return 2 end\n  x + y\nend\nz = f(1)";
    check_ok(source);
    assert_eq!(variables(source), ["z: Int"]);
    // The value is after `if`, and `if` itself is only a command.
    check_ok("def f(n : Int) : Int\n  if n > 0\n    puts n\n  end\n  n\nend\nf(1)");
}

#[test]
fn wrong_return() {
    let message = "expected `Int`, but this is `Bool`";
    check_error("def f : Int\n  return true\nend\nf()", "true", message);
}

#[test]
fn several_errors() {
    let found = errors("x = 1 + true\ny : Int = 1.5");
    let places: Vec<&str> = found.iter().map(|(place, _)| *place).collect();
    assert_eq!(places, ["1 + true", "1.5"]);
}

/// The type error knows its function: it does not matter if nobody calls the function.
#[test]
fn error_knows_its_function() {
    let source = "def bad : Int\n  true\nend\nx = 1 + true";
    let lowered = lower(&parse(source).unwrap());
    let program = lowered.program.unwrap();
    let names = lowered.type_errors.iter();
    let names = names.map(|found| &*program.functions[found.func].name);
    assert_eq!(names.collect::<Vec<_>>(), ["<main>", "bad"]);
}

/// Every example still becomes IR, and types do not get in the way of what `run` can do.
#[test]
fn examples_become_ir() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let mut count = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ending| ending != "dzg") || path.ends_with("decorators.dzg")
        {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        let lowered = lower(&parse(&source).unwrap());
        assert!(lowered.program.is_ok(), "{path:?}");
        count += 1;
    }
    assert!(count > 15, "{count}");
}

#[test]
fn type_of_a_constant() {
    let source = "MAX = 5\nmodule Shop\n  RATE : Float = 2\n  ON = MAX > 3\nend\n\
                  a = MAX\nb = Shop::RATE\nc = Shop::ON\nd = MAX * Shop::RATE";
    assert_eq!(
        variables(source),
        ["a: Int", "b: Float", "c: Bool", "d: Float"]
    );
    check_ok(source);
    let message = "expected `Float`, but this is `Int`, write `.to_f`";
    check_error("MAX = 5\nx : Float = MAX", "MAX", message);
    check_error(
        "module A\n  MAX = 5\nend\nx : Float = A::MAX",
        "A::MAX",
        message,
    );
    // The function can stand above the constant.
    let source = "def f : Float\n  MAX\nend\nMAX = 5";
    check_error(source, "MAX", message);
}

#[test]
fn written_type_of_a_constant() {
    let message = "expected `Float`, but this is `Int`, write `.to_f`";
    check_error("n = 1\nRATE : Float = n", "n", message);
    check_error("N = 1\nmodule A\n  RATE : Float = N\nend", "N", message);
    check_error("ON : Bool = 1", "1", "expected `Bool`, but this is `Int`");
    check_ok("RATE : Float = 2\nx : Float = RATE");
    // The written type is used even when the value is wrong.
    check_error("n = 1\nRATE : Float = n\nx : Float = RATE", "n", message);
}
