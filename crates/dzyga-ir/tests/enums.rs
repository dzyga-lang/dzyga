//! Errors in `enum` and `in` branches that are seen before the run.

use dzyga_ir::lower;
use dzyga_syntax::{Sources, parse};

const TYPES: &str = "enum Payment
  pending
  paid(sum : Int)
end
enum Status
  ok
  error
end
struct Point
  x : Int
  y : Int = 0
  private code : Int = 0
end
class User
  name : String = \"\"
end
struct Order
  status : Status
end
";

/// The code each error points to, and its text.
fn errors(source: &str) -> Vec<(&str, String)> {
    let errors = lower(&parse(source).unwrap()).program.err();
    let errors = errors.unwrap_or_else(|| panic!("no errors:\n{source}"));
    let found = errors.into_iter();
    found
        .map(|e| (&source[e.span.start..e.span.end], e.message))
        .collect()
}

#[track_caller]
fn check_error(source: &str, place: &str, message: &str) {
    let errors = errors(source);
    let found: Vec<_> = errors.iter().map(|(p, m)| (*p, m.as_str())).collect();
    assert_eq!(found, [(place, message)], "{source}");
}

/// Each code after `TYPES` gives exactly one error.
#[track_caller]
fn check_errors(cases: &[(&str, &str, &str)]) {
    for (code, place, message) in cases {
        check_error(&format!("{TYPES}{code}"), place, message);
    }
}

#[track_caller]
fn check_ok(source: &str) {
    let lowered = lower(&parse(source).unwrap());
    if let Err(errors) = lowered.program {
        panic!("{}", errors[0].render(&Sources::one("test", source)));
    }
    assert!(lowered.warnings.is_empty());
}

// Declaration

#[test]
fn taken_names() {
    for (source, place, message) in [
        (
            "enum S\n  ok\nend\nenum S\n  ok\nend",
            "S",
            "`enum` `S` already exists",
        ),
        (
            "enum S\n  ok\nend\nclass S\nend",
            "S",
            "`enum` `S` already exists",
        ),
        (
            "module S\nend\nenum S\n  ok\nend",
            "S",
            "module `S` already exists",
        ),
        (
            "class S\nend\nenum S\n  ok\nend",
            "S",
            "class `S` already exists",
        ),
        (
            "enum S\n  ok\nend\nS = 5",
            "S",
            "`S` is already a constant, choose another name for the `enum`",
        ),
        (
            "S = 5\nenum S\n  ok\nend",
            "S",
            "`S` is already a constant, choose another name for the `enum`",
        ),
        (
            "enum Symbol\n  ok\nend",
            "Symbol",
            "`Symbol` is a built-in type, choose another name for the `enum`",
        ),
        (
            "enum S\n  ok\nend\nclass A < S\nend",
            "S",
            "`S` is an `enum`, only a class can be inherited from",
        ),
    ] {
        check_error(source, place, message);
    }
}

#[test]
fn enum_is_not_a_value() {
    check_errors(&[
        (
            "x = Status",
            "Status",
            "`Status` is an `enum`, not a value. Write a variant like this: `Status.ok`",
        ),
        (
            "x = Status::Ok",
            "Status::Ok",
            "`Status` is an `enum`, it cannot have `::` after it",
        ),
    ]);
}

#[test]
fn wrong_variants() {
    check_errors(&[
        (
            "Payment.payed(100)",
            "Payment.payed(100)",
            "`enum Payment` has no variant `payed`",
        ),
        (
            "Payment.new",
            "Payment.new",
            "`enum Payment` has no variant `new`",
        ),
        (
            "Payment.paid",
            "Payment.paid",
            "missing argument `sum` in the call to `Payment.paid`",
        ),
        (
            "Payment.pending(5)",
            "Payment.pending(5)",
            "variant `pending` has no data, write `Payment.pending`",
        ),
        (
            "Payment.paid(1, 2)",
            "2",
            "extra argument: `Payment.paid` expects arguments: 1",
        ),
        (
            "Payment.paid(1, sum: 2)",
            "2",
            "argument `sum` is given twice",
        ),
        (
            "Payment.paid(1) { 2 }",
            "{ 2 }",
            "`Payment.paid` does not take a block",
        ),
        (
            "Payment.pending { 2 }",
            "{ 2 }",
            "`Payment.pending` does not take a block",
        ),
    ]);
    let unknown = errors("enum P\n  paid(sum : Int)\nend\nP.paid(sun: 1)").remove(0);
    assert_eq!(
        unknown,
        (
            "P.paid(sun: 1)",
            "missing argument `sum` in the call to `P.paid`".into()
        )
    );
}

#[test]
fn wrong_symbols() {
    let missing = "`enum Payment` has no variant `pendng`";
    check_errors(&[
        ("p : Payment = :pendng", ":pendng", missing),
        ("p : Payment = :pending\np = :pendng", ":pendng", missing),
        ("p : Array(Payment?) = [:pendng]", ":pendng", missing),
        ("def f(p : Payment)\nend\nf(:pendng)", ":pendng", missing),
        ("def f : Payment\n  return :pendng\nend", ":pendng", missing),
        ("def f(p : Payment = :pendng)\nend", ":pendng", missing),
        ("class A\n  p : Payment = :pendng\nend", ":pendng", missing),
        (
            "class A\n  p : Payment\nend\nA.new(p: :pendng)",
            ":pendng",
            missing,
        ),
        (
            "f = ->() { 1 }\ng : () -> Payment = ->() { :pendng }",
            ":pendng",
            missing,
        ),
        (
            "p : Payment = :paid",
            ":paid",
            "variant `paid` has data, write `Payment.paid(...)`",
        ),
    ]);
}

#[test]
fn structs_inside_enums() {
    check_ok("struct Node\n  rest : Link\nend\nenum Link\n  stop\n  more(node : Node)\nend");
}

/// The same name in signatures is compared as a type, not as text.
#[test]
fn enum_in_the_signature_of_a_child() {
    check_ok(
        "module Shop\n  enum Status\n    ok\n  end\n  class A\n    def f(s : Status)\n    end\n  end\nend
class B < Shop::A\n  def f(s : Shop::Status)\n  end\nend",
    );
    check_error(
        "enum Status\n  ok\nend\nmodule Shop\n  enum Status\n    ok\n  end
  class A\n    def f(s : Status)\n    end\n  end\nend
class B < Shop::A\n  def f(s : Status)\n  end\nend",
        "Status",
        "the type of parameter `s` must be the same as in class `Shop::A`: `def f(s : Status)`",
    );
}

// Branches

#[test]
fn wrong_variants_in_branches() {
    let missing = "`enum Status` has no variant `okk`";
    let need = "variant `paid` has data: 1, but the branch has: 0, write `:paid(_)`";
    check_errors(&[
        ("def f(s : Status)\n  in :okk then 1\nend", ":okk", missing),
        (
            "def f(s : Status)\n  in :ok | :okk then 1\nend",
            ":okk",
            missing,
        ),
        (
            "def f(s : Status?)\n  case s\n    in :okk then 1\n  end\nend",
            ":okk",
            missing,
        ),
        (
            "class A\n  s : Status\n  def f\n    case s\n      in :okk then 1\n    end\n  end\nend",
            ":okk",
            missing,
        ),
        (
            "class A\n  s : Status\n  def f\n    case self.s\n      in :okk then 1\n    end\n  end\nend",
            ":okk",
            missing,
        ),
        (
            "class A\n  def s : Status\n    :ok\n  end\n  def f\n    case s\n      in :okk then 1\n    end\n  end\nend",
            ":okk",
            missing,
        ),
        (
            "class A\n  def s : Status\n    :ok\n  end\n  def f\n    case self.s\n      in :okk then 1\n    end\n  end\nend",
            ":okk",
            missing,
        ),
        (
            "def f(p : Payment)\n  case p\n    in :paid then 1\n  end\nend",
            ":paid",
            need,
        ),
        (
            "def f(p : Payment)\n  case p\n    in :paid(a, b) then a\n  end\nend",
            ":paid",
            "variant `paid` has data: 1, but the branch has: 2, write `:paid(_)`",
        ),
        (
            "def f(p : Payment)\n  in :pending(a) then a\nend",
            ":pending",
            "variant `pending` has data: 0, but the branch has: 1, write `:pending`",
        ),
        (
            "def f(o : Order)\n  in Order(status: :okk) then 1\nend",
            ":okk",
            missing,
        ),
        (
            "enum Answer\n  done(status : Status)\nend\ndef f(a : Answer)\n  in :done(:okk) then 1\nend",
            ":okk",
            missing,
        ),
        (
            "struct T\n  s : Int\n  def s : Status\n    :ok\n  end\nend\ncase 1\n  in T(s: :okk) then 1\nend",
            ":okk",
            missing,
        ),
    ]);
}

#[test]
fn wrong_structs_in_branches() {
    check_errors(&[
        (
            "case 1\n  in Point(z: 0) then 1\nend",
            "z",
            "struct `Point` has no field `z`",
        ),
        (
            "case 1\n  in Point(z:) then z\nend",
            "z",
            "struct `Point` has no field `z`",
        ),
        (
            "case 1\n  in Point(code: 0) then 1\nend",
            "code",
            "`code` is a `private` field of struct `Point`, it is not visible from outside",
        ),
        (
            "case 1\n  in User(name: \"Anya\") then 1\nend",
            "User",
            "`User` is a class, but only a struct has its fields unpacked in a branch. Write `in u \
             : User`",
        ),
        (
            "case 1\n  in Status(name: 1) then 1\nend",
            "Status",
            "`Status` is an `enum`, but a valid struct name is needed here",
        ),
        (
            "case 1\n  in Pont(x: 1) then 1\nend",
            "Pont",
            "there is no struct `Pont`",
        ),
    ]);
    check_ok(&format!(
        "{TYPES}struct P\n  private x : Int\n  def f(p : P) : Int\n    case p\n      in P(x: a) then a\n    end\n  end\nend"
    ));
}

#[test]
fn wrong_classes_in_branches() {
    check_errors(&[
        (
            "case 1\n  in n : Int then n\nend",
            "Int",
            "`Int` is a built-in type, but a valid class name is needed here",
        ),
        (
            "case 1\n  in p : Point then p\nend",
            "Point",
            "`Point` is a struct, but a valid class name is needed here. Unpack fields of a struct \
             like this: `in Point(field: ...)`",
        ),
        (
            "case 1\n  in s : Status then s\nend",
            "Status",
            "`Status` is an `enum`, but a valid class name is needed here",
        ),
        (
            "case 1\n  in d : Dgo then d\nend",
            "Dgo",
            "there is no class `Dgo`",
        ),
        (
            "case 1\n  in d : Zoo::Dgo then d\nend",
            "Zoo::Dgo",
            "there is no module or class `Zoo`",
        ),
    ]);
}

#[test]
fn name_of_a_parent_field_in_a_branch() {
    for def in ["def f", "def self.f"] {
        for pattern in ["tricks", "Point(x: tricks)", ":a(tricks)", "tricks : Dog"] {
            let source = format!(
                "{TYPES}class Dog\n  tricks : Int = 0\nend\nclass Puppy < Dog\n  {def}(v : Int)\n    \
                 case v\n      in {pattern} then 1\n    end\n  end\nend"
            );
            let message =
                "`tricks` is a field of class `Dog`, choose another name for the variable";
            check_error(&source, "tricks", message);
        }
    }
}

/// The parser accepts such a pattern, so it must be found here in any place.
#[test]
fn constant_in_any_branch() {
    let message =
        "a constant is not allowed in a branch, compare in a condition: `in n if n == LIMIT`";
    for source in [
        "x = 1\ncase x\n  in :paid(LIMIT) then 1\nend",
        "struct Point\n  x : Int\nend\nx = 1\ncase x\n  in Point(x: LIMIT) then 1\nend",
        "x = 1\ncase x\n  in _ then 1\n  in LIMIT then 2\nend",
        "x = 1\ncase x\n  in 1 | LIMIT then 2\nend",
        "def f(x : Int)\n  case x\n    in LIMIT then 2\n  end\nend",
        "l = ->(a : Int) do\n  case a\n    in LIMIT then 2\n  end\nend",
        "test \"a\" do\n  case 1\n    in LIMIT then 2\n  end\nend",
    ] {
        check_error(source, "LIMIT", message);
    }
}

#[test]
fn only_a_name_with_a_capital_letter() {
    let start =
        "MAX = 5\nclass Dog\nend\nstruct Point\n  x : Int\nend\nmodule Http\n  LIMIT = 1\nend\n";
    for (pattern, message) in [
        (
            "MAX",
            "a constant is not allowed in a branch, compare in a condition: `in n if n == MAX`",
        ),
        (
            "Http::LIMIT",
            "a constant is not allowed in a branch, compare in a condition: \
             `in n if n == Http::LIMIT`",
        ),
        (
            "Dog",
            "a class is checked in a branch like this: `in _ : Dog`",
        ),
        (
            "Point",
            "a struct is checked in a branch like this: `in Point(field: ...)`",
        ),
    ] {
        let source = format!("{start}x = 1\ncase x\n  in {pattern} then 1\nend");
        check_error(&source, pattern, message);
    }
}

/// A name in a branch hides the outer one, there is no warning about it.
#[test]
fn name_in_a_branch_hides_the_outer_one_silently() {
    check_ok("total = 5\ncase 7\n  in total then puts total\nend\nputs total");
    check_ok("def f(text : String, n : Int) : Int\n  in _, text then text\nend\nputs f(\"a\", 5)");
}

/// Checks and jumps of branches are seen in the IR: LLVM will be made from it later.
#[test]
fn branches_are_checks_and_jumps() {
    let source = "def f(n : Int) : Int\n  in 0 then 1\n  in x if x then x\nend";
    let program = lower(&parse(source).unwrap()).program.unwrap().to_string();
    let f = program.split("fn f").nth(1).unwrap();
    assert_eq!(
        f,
        "(n.0)
b0:
  %2 = n.0
  %3 = 0
  %4 = %2 is %3
  if %4 then b3 else b2
b1:
  return %1
b2:
  x.6 = %2
  %7 = x.6
  if %7 then b5 else b4
b3:
  %5 = 1
  %1 = %5
  jump b1
b4:
  %9 = no branch for %2
  jump b1
b5:
  %8 = x.6
  %1 = %8
  jump b1
"
    );
}

#[test]
fn too_big_bounds_in_a_branch() {
    for (range, place) in [
        ("0..9223372036854775808", "9223372036854775808"),
        ("9223372036854775808..", "9223372036854775808"),
        ("-9223372036854775809..0", "-9223372036854775809"),
    ] {
        let source = format!("case 1\n  in {range} then 1\nend");
        check_error(&source, place, "the number does not fit in `Int`");
    }
}
