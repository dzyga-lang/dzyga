//! Errors before the run from the specs `nil` and `bang-calls`. Comments have scenario names.

use dzyga_ir::{Program, lower};
use dzyga_syntax::parse;

/// Errors: the code each one points to, and its text.
fn errors(source: &str) -> Vec<(&str, String)> {
    let lowered = lower(&parse(source).unwrap());
    let errors = lowered.program.err().unwrap_or(lowered.type_errors);
    assert!(!errors.is_empty(), "no errors:\n{source}");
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

/// The end of an error about an unknown name with `!`.
fn hint(name: &str) -> String {
    format!(
        ", `!` does not come by itself: write `{name} ?? panic(\"...\")`, and an error from \
         `raises` goes further without it"
    )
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
        "def f(&block : Int -> Int)\n  block?.call(1)\nend",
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

// The `bang-calls` spec: `find!` does not come from `find` by itself

const NO_NAME: &str = "there is no variable or function called that";

// Function and method.
#[test]
fn function_and_method() {
    let find = "def find(id : Int) : Int?\n  nil\nend\n";
    for call in ["find!(1)", "find! 1", "find!(1) { 2 }"] {
        let message = format!("there is no function `find!`{}", hint("find"));
        check_error(&format!("{find}{call}"), call, &message);
    }
    check_error(
        &format!("{find}find!"),
        "find!",
        &format!("unknown name `find!`: {NO_NAME}{}", hint("find")),
    );
    check_error(
        "class Repo\n  def load : Int?\n    1\n  end\nend\nrepo = Repo.new\nrepo.load!",
        "repo.load!",
        &format!("`Repo` has no method `load!`{}", hint("load")),
    );
    check_error(
        &format!("{TYPES}Shop.format!(5)"),
        "Shop.format!(5)",
        &format!("module `Shop` has no function `format!`{}", hint("format")),
    );
    check_error(
        "class A\n  def self.guest : Int\n    1\n  end\nend\nA.guest!",
        "A.guest!",
        &format!("class `A` has no method `guest!`{}", hint("guest")),
    );
}

// Field.
#[test]
fn field() {
    for (code, message) in [
        ("city!", format!("unknown name `city!`: {NO_NAME}")),
        (
            "self.city!",
            "class `User` has no field or method `city!`".into(),
        ),
    ] {
        let source = format!("class User\n  city : String?\n  def f\n    {code}\n  end\nend");
        check_error(&source, code, &format!("{message}{}", hint("city")));
    }
    check_error(
        "class User\n  city : String?\nend\nuser = User.new(city: nil)\nuser.city!",
        "user.city!",
        &format!("`User` has no method `city!`{}", hint("city")),
    );
}

// Variable.
#[test]
fn variable() {
    let message = format!("unknown name `x!`: {NO_NAME}{}", hint("x"));
    check_error("x : Int? = 5\nputs x!", "x!", &message);
    check_error("def f(x : Int?)\n  puts x!\nend", "x!", &message);
    check_error("x : Int? = 5\nf = ->() { x! }", "x!", &message);
    check_error("x : Int? = 5\n[1].each { |n| x! }", "x!", &message);
}

// Lambda and block.
#[test]
fn lambda_and_block() {
    check_error(
        "def f(change : Int -> Int?)\n  change.call!(1)\nend",
        "change.call!(1)",
        &format!("`Int -> Int?` has no method `call!`{}", hint("call")),
    );
    check_error(
        "def f(&block : Int -> Int?)\n  block.call!(1)\nend",
        "block.call!(1)",
        &format!("a block has no method `call!`{}", hint("call")),
    );
    let job = "class Job\n  load : (() -> Int?)\nend\njob = Job.new(load: ->() { nil })\n";
    check_error(
        &format!("{job}puts job.load.call!"),
        "job.load.call!",
        &format!("`() -> Int?` has no method `call!`{}", hint("call")),
    );
}

// Creation, a variant and `super`.
#[test]
fn creation_variant_and_super() {
    check_error(
        &format!("{TYPES}User.new!(name: \"Anya\")"),
        "User.new!(name: \"Anya\")",
        &format!("class `User` has no method `new!`{}", hint("new")),
    );
    check_error(
        "enum Payment\n  paid(sum : Int)\nend\nPayment.paid!(100)",
        "Payment.paid!(100)",
        &format!("`enum Payment` has no variant `paid!`{}", hint("paid")),
    );
    for (code, message) in [
        ("super!", format!("unknown name `super!`: {NO_NAME}")),
        ("super!(1)", "there is no function `super!`".into()),
    ] {
        let source = format!(
            "class A\n  def f(n : Int) : Int?\n    1\n  end\nend\nclass B < A\n  def f(n : Int) : Int?\n    {code}\n  end\nend"
        );
        check_error(&source, code, &format!("{message}{}", hint("super")));
    }
}

// Built-in function.
#[test]
fn builtin_function() {
    for (code, name) in [("puts! 5", "puts"), ("panic!(\"a\")", "panic")] {
        let message = format!("there is no function `{name}!`{}", hint(name));
        check_error(code, code, &message);
    }
    check_error(
        "gets!",
        "gets!",
        &format!("unknown name `gets!`: {NO_NAME}{}", hint("gets")),
    );
    check_error(
        "JSON.parse!(\"1\", Int)",
        "JSON.parse!(\"1\", Int)",
        "`JSON` has no method `parse!`, there is `JSON.parse`",
    );
}

// There is nothing like it.
#[test]
fn nothing_like_it() {
    check_error(
        "fnd!(1)",
        "fnd!(1)",
        &format!("there is no function `fnd!`{}", hint("fnd")),
    );
}

// `raises`.
#[test]
fn raises_of_a_name_with_bang() {
    let errors_of = |name: &str| {
        let source = format!(
            "error NotFound\nend\ndef {name}(id : Int) : Int raises NotFound\n  raise NotFound.new\nend\n\
             def show\n  puts {name}(1)\nend"
        );
        let errors = errors(&source).into_iter();
        let errors = errors.map(|(place, text)| (place.to_string(), text));
        errors.collect::<Vec<_>>()
    };
    let plain = errors_of("find").into_iter();
    let plain = plain.map(|(place, text)| {
        (
            place.replace("find", "find!"),
            text.replace("find", "find!"),
        )
    });
    assert_eq!(errors_of("find!"), plain.collect::<Vec<_>>());
}

// Type.
#[test]
fn type_of_library_methods() {
    program("puts [1].first! + 1, [1].last! + 1, [1].max! + 1, (1..2).min! + 1");
    program("puts \"5\".to_i! + 1, \"5\".to_f! + 1.0");
}

/// `new!` and `spawn!` can only be ordinary names.
#[test]
fn own_methods_of_a_class_with_bang() {
    program("class A\n  def self.new! : A\n    A.new\n  end\nend\nputs A.new! == A.new");
}
