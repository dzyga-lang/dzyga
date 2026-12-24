//! Errors before the run from the specs `nil` and `bang-calls`. Comments have scenario names.

use dzyga_ir::{Bang, Program, lower};
use dzyga_syntax::parse;

/// Errors: the code each one points to, and its text.
fn errors(source: &str) -> Vec<(&str, String)> {
    let errors = lower(&parse(source).unwrap()).program.err();
    let errors = errors.unwrap_or_else(|| panic!("no errors:\n{source}"));
    let errors = errors.into_iter();
    let errors = errors.map(|e| (&source[e.span.start..e.span.end], e.message));
    errors.collect()
}

#[track_caller]
fn check_error(source: &str, place: &str, message: &str) {
    assert_eq!(errors(source), [(place, message.to_string())]);
}

fn program(source: &str) -> Program {
    lower(&parse(source).unwrap()).program.unwrap()
}

fn useless(name: &str) -> String {
    format!("`!` after `{name}` changes nothing: the type there is not `T?`. Write `{name}`")
}

// The `nil` spec

const TYPES: &str = "class User
  name : String
end
enum Status
  ok
end
module Shop
  def format(n : Int) : String
    \"\"
  end
end
";

// Name of a type or a module.
#[test]
fn safe_dot_after_a_type() {
    for (code, what, right) in [
        ("User?.new(name: \"Anya\")", "`User` is a type", "User.new"),
        ("Status?.ok", "`Status` is a type", "Status.ok"),
        ("Shop?.format(5)", "`Shop` is a module", "Shop.format"),
    ] {
        check_error(
            &format!("{TYPES}{code}"),
            code,
            &format!("{what}, it cannot be `nil`. Write it with a dot: `{right}`"),
        );
    }
}

// Block.
#[test]
fn safe_dot_after_a_block() {
    check_error(
        "def f(&block : Int -> Int)\n  try block?.call(1)\nend",
        "block?.call(1)",
        "a block always exists, write it with a dot: `block.call(...)`",
    );
}

#[test]
fn unknown_symbol_near_coalesce() {
    let message = "`enum Status` has no variant `okk`";
    // Typo in a symbol (`??`).
    check_error(
        &format!("{TYPES}status : Status? = nil\nputs status ?? :okk"),
        ":okk",
        message,
    );
    // Typo in a symbol (`??=`).
    check_error(
        &format!("{TYPES}status : Status? = nil\nstatus ??= :okk"),
        ":okk",
        message,
    );
}

// There is no variable.
#[test]
fn assign_without_a_variable() {
    check_error(
        "count ??= 1",
        "count",
        "there is no variable `count` yet, first write `count = ...`",
    );
}

#[test]
fn assign_to_a_wrong_field() {
    // A parent field by its bare name.
    check_error(
        "class User\n  city : String? = nil\nend\nclass Admin < User\n  def f\n    city ??= \"Kyiv\"\n  end\nend",
        "city",
        "`city` is a field of class `User`, in a subclass write it as `self.city`",
    );
    // A struct field in a lambda.
    for (code, place) in [("x", "x"), ("self.x", "self.x")] {
        check_error(
            &format!(
                "struct Point\n  x : Int?\n  def f : (() -> Int)\n    ->() {{ {code} ??= 1 }}\n  end\nend"
            ),
            place,
            "field `x` cannot be changed in a lambda: the lambda sees a copy of the struct",
        );
    }
    // A field of a constant.
    check_error(
        "struct Point\n  x : Int?\nend\nORIGIN = Point.new(x: nil)\nORIGIN.x ??= 5",
        "ORIGIN.x",
        "constant `ORIGIN` cannot be changed, neither can its fields",
    );
}

#[test]
fn code_of_a_chain() {
    let ir = program("a = nil\nb = a?.c.d ?? 1").to_string();
    let expected = r#"
fn <main>()
b0:
  %0 = nil
  a.1 = %0
  %3 = place a.1
  %2 = nil
  %4 = nil
  %5 = %3 is %4
  if %5 then b1 else b2
b1:
  %8 = %2
  %9 = nil
  %10 = %8 is %9
  if %10 then b3 else b4
b2:
  %6 = place %3.c
  %7 = %6.d()
  %2 = %7
  jump b1
b3:
  %11 = 1
  %8 = %11
  jump b4
b4:
  b.12 = %8
  %13 = nil
  return %13
"#;
    assert_eq!(ir.trim(), expected.trim(), "\n{ir}");
}

// The `bang-calls` spec

#[test]
fn what_bang_does_is_known_for_methods_and_fields() {
    let program = program(
        "class A
  name : String
  city : String?
  def find : Int?
    nil
  end
  def size : Int
    1
  end
  def show
  end
  def load : Int? raises NotFound
    nil
  end
end",
    );
    let class = &program.classes[0];
    let methods = class.methods.iter().map(|m| (&*m.name, m.bang));
    let expected = [
        ("find", Bang::Optional),
        ("size", Bang::Useless),
        ("show", Bang::Useless),
        ("load", Bang::Raises { optional: true }),
    ];
    assert_eq!(methods.collect::<Vec<_>>(), expected);
    let fields = class.fields.iter().map(|f| (&*f.name, f.bang));
    let expected = [("name", Bang::Useless), ("city", Bang::Optional)];
    assert_eq!(fields.collect::<Vec<_>>(), expected);
}

#[test]
fn code_of_a_call_with_bang() {
    let ir = program("x = [1]\nputs x.first!").to_string();
    assert!(ir.contains("%4 = %3.first!()\n  %5 = not nil %4\n"), "{ir}");
}

// `!` that changes nothing

#[test]
fn useless_bang() {
    // Function.
    let functions = "def add(a : Int) : Int\n  a\nend\ndef show(a : Int)\nend\n";
    for (code, name) in [("add!(1)", "add"), ("show!(1)", "show")] {
        check_error(&format!("{functions}{code}"), code, &useless(name));
    }
    // `def self.` and a module function.
    let types =
        format!("{TYPES}class Admin\n  def self.guest : Admin\n    Admin.new\n  end\nend\n");
    for (code, name) in [
        ("Admin.guest!", "guest"),
        ("Shop.format!(5)", "format"),
        // Creation and a variant.
        ("User.new!(name: \"Anya\")", "new"),
        ("Status.ok!", "ok"),
    ] {
        check_error(&format!("{types}{code}"), code, &useless(name));
    }
    check_error(
        "enum Payment\n  paid(sum : Int)\nend\nPayment.paid!(100)",
        "Payment.paid!(100)",
        &useless("paid"),
    );
    // Built-in function.
    for (code, name) in [
        ("puts! 5", "puts"),
        ("puts!", "puts"),
        ("panic!(\"a\")", "panic"),
        ("loop! { break }", "loop"),
    ] {
        check_error(code, code, &useless(name));
    }
}

// Own method and field.
#[test]
fn useless_bang_inside_a_class() {
    for (code, name) in [
        ("name!", "name"),
        ("self.name!", "name"),
        ("size!", "size"),
        ("self.size!", "size"),
        ("self.to_s!", "to_s"),
        ("self!", "self"),
    ] {
        let source = format!(
            "class A\n  name : String\n  def size : Int\n    1\n  end\n  def f\n    {code}\n  end\nend"
        );
        check_error(&source, code, &useless(name));
    }
}

// `super`.
#[test]
fn bang_after_super() {
    for code in ["super!", "super!(1)"] {
        let source = format!(
            "class A\n  def f(n : Int) : Int?\n    1\n  end\nend\nclass B < A\n  def f(n : Int) : Int?\n    {code}\n  end\nend"
        );
        check_error(
            &source,
            code,
            "`super` cannot have `!`, write `super ?? panic(\"...\")`",
        );
    }
}

// `!` after a variable, a lambda and a block

#[test]
fn bang_after_a_variable() {
    let message = "`!` is only allowed in a call, write `x ?? panic(\"...\")`";
    // Variable.
    check_error("x : Int? = 5\nputs x!", "x!", message);
    check_error("def f(x : Int?)\n  puts x!\nend", "x!", message);
    check_error("x : Int? = 5\nf = ->() { x! }", "x!", message);
    check_error("x : Int? = 5\n[1].each { |n| x! }", "x!", message);
    check_error(
        "def f(&block : Int -> Int)\n  block!\nend",
        "block!",
        "`!` is only allowed in a call, write `block.call(...) ?? panic(\"...\")`",
    );
}

#[test]
fn bang_after_call() {
    let message = |call: &str| format!("`call` cannot have `!`, write `{call} ?? panic(\"...\")`");
    // The lambda type is written.
    check_error(
        "def f(change : Int -> Int?)\n  change.call!(1)\nend",
        "change.call!(1)",
        &message("change.call(...)"),
    );
    check_error(
        "def f(change : (Int -> Int?)?)\n  change?.call!(1)\nend",
        "change?.call!(1)",
        &message("change?.call(...)"),
    );
    check_error(
        "class A\n  change : (Int -> Int?)\n  def f\n    change.call!(1)\n  end\nend",
        "change.call!(1)",
        &message("change.call(...)"),
    );
    // Block.
    check_error(
        "def f(&block : Int -> Int?)\n  try block.call!(1)\nend",
        "block.call!(1)",
        &message("block.call(...)"),
    );
}

/// Arguments and a lambda after `&` are computed before the region of the call, a default value
/// inside it.
#[test]
fn region_of_a_call_with_bang() {
    let ir = program(
        "def find(id : Int, step : Int = 1, &block : Int -> Int) : Int raises NotFound
  id
end
find!(5, &->(n : Int) { n })",
    )
    .to_string();
    let main = &ir[..ir.find("\n\n").unwrap()];
    let expected = "fn <main>()
r0 = bang
r1 = bang
b0:
  %0 = 5
  jump b1
b1 in r0:
  %1 = call find.step(%0)
  jump b2
b2:
  %2 = <lambda1>[]
  jump b3
b3 in r1:
  %3 = call find(%0, %1) &%2
  jump b4
b4:
  %4 = nil
  return %4";
    assert_eq!(main, expected, "\n{ir}");
}

// Wrong call with `!`

#[test]
fn wrong_call_with_bang() {
    // There is no function.
    check_error("fnd!(1)", "fnd!(1)", "there is no function `fnd`");
    check_error(
        "fnd!",
        "fnd!",
        "unknown name `fnd`: there is no variable or function called that",
    );
    // An argument is missing.
    let find = "def find(id : Int) : Int?\n  nil\nend\n";
    check_error(
        &format!("{find}find!"),
        "find!",
        "missing argument `id` in the call to `find`",
    );
    check_error(
        &format!("{find}find!(1) {{ 2 }}"),
        "{ 2 }",
        "`find` does not take a block",
    );
    check_error(
        &format!("{TYPES}Shop.frmat!(1)"),
        "Shop.frmat!(1)",
        "module `Shop` has no function `frmat`",
    );
    check_error(
        &format!("{TYPES}User.gest!"),
        "User.gest!",
        "class `User` has no method `gest`",
    );
}
