//! Ошибки в `enum` и ветках `in`, которые видны до запуска.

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

/// Код, на который указывает каждая ошибка, и её текст.
fn errors(source: &str) -> Vec<(&str, String)> {
    let errors = lower(&parse(source).unwrap()).program.err();
    let errors = errors.unwrap_or_else(|| panic!("ошибок нет:\n{source}"));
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

/// Каждый код после `TYPES` даёт ровно одну ошибку.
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

// Объявление

#[test]
fn taken_names() {
    for (source, place, message) in [
        (
            "enum S\n  ok\nend\nenum S\n  ok\nend",
            "S",
            "`enum` `S` уже есть",
        ),
        (
            "enum S\n  ok\nend\nclass S\nend",
            "S",
            "`enum` `S` уже есть",
        ),
        (
            "module S\nend\nenum S\n  ok\nend",
            "S",
            "модуль `S` уже есть",
        ),
        ("class S\nend\nenum S\n  ok\nend", "S", "класс `S` уже есть"),
        (
            "enum S\n  ok\nend\nS = 5",
            "S",
            "`S` это уже константа, назови `enum` иначе",
        ),
        (
            "S = 5\nenum S\n  ok\nend",
            "S",
            "`S` это уже константа, назови `enum` иначе",
        ),
        (
            "enum Symbol\n  ok\nend",
            "Symbol",
            "`Symbol` это встроенный тип, назови `enum` иначе",
        ),
        (
            "enum S\n  ok\nend\nclass A < S\nend",
            "S",
            "`S` это `enum`, наследовать можно только класс",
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
            "`Status` это `enum`, а не значение. Вариант пишут так: `Status.ok`",
        ),
        (
            "x = Status::Ok",
            "Status::Ok",
            "`Status` это `enum`, `::` после него не бывает",
        ),
    ]);
}

#[test]
fn wrong_variants() {
    check_errors(&[
        (
            "Payment.payed(100)",
            "Payment.payed(100)",
            "в `enum Payment` нет варианта `payed`",
        ),
        (
            "Payment.new",
            "Payment.new",
            "в `enum Payment` нет варианта `new`",
        ),
        (
            "Payment.paid",
            "Payment.paid",
            "в вызове `Payment.paid` не хватает аргумента `sum`",
        ),
        (
            "Payment.pending(5)",
            "Payment.pending(5)",
            "у варианта `pending` нет данных, пиши `Payment.pending`",
        ),
        (
            "Payment.paid(1, 2)",
            "2",
            "лишний аргумент: у `Payment.paid` параметров 1",
        ),
        ("Payment.paid(1, sum: 2)", "2", "аргумент `sum` уже есть"),
        (
            "Payment.paid(1) { 2 }",
            "{ 2 }",
            "`Payment.paid` блок не принимает",
        ),
        (
            "Payment.pending { 2 }",
            "{ 2 }",
            "`Payment.pending` блок не принимает",
        ),
    ]);
    let unknown = errors("enum P\n  paid(sum : Int)\nend\nP.paid(sun: 1)").remove(0);
    assert_eq!(
        unknown,
        (
            "P.paid(sun: 1)",
            "в вызове `P.paid` не хватает аргумента `sum`".into()
        )
    );
}

#[test]
fn wrong_symbols() {
    let missing = "в `enum Payment` нет варианта `pendng`";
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
            "у варианта `paid` есть данные, пиши `Payment.paid(...)`",
        ),
    ]);
}

#[test]
fn structs_inside_enums() {
    check_ok("struct Node\n  rest : Link\nend\nenum Link\n  stop\n  more(node : Node)\nend");
}

/// Одно имя в сигнатурах сравниваем как тип, а не как текст.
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
        "тип параметра `s` должен быть как у класса `Shop::A`: `def f(s : Status)`",
    );
}

// Ветки

#[test]
fn wrong_variants_in_branches() {
    let missing = "в `enum Status` нет варианта `okk`";
    let need = "у варианта `paid` данных 1, а в ветке их 0, пиши `:paid(_)`";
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
            "def f(p : Payment)\n  case p\n    in :paid then 1\n  end\nend",
            ":paid",
            need,
        ),
        (
            "def f(p : Payment)\n  case p\n    in :paid(a, b) then a\n  end\nend",
            ":paid",
            "у варианта `paid` данных 1, а в ветке их 2, пиши `:paid(_)`",
        ),
        (
            "def f(p : Payment)\n  in :pending(a) then a\nend",
            ":pending",
            "у варианта `pending` данных 0, а в ветке их 1, пиши `:pending`",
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
            "у структуры `Point` нет поля `z`",
        ),
        (
            "case 1\n  in Point(z:) then z\nend",
            "z",
            "у структуры `Point` нет поля `z`",
        ),
        (
            "case 1\n  in Point(code: 0) then 1\nend",
            "code",
            "`code` это `private` поле структуры `Point`, снаружи его не видно",
        ),
        (
            "case 1\n  in User(name: \"Аня\") then 1\nend",
            "User",
            "`User` это класс, а поля в ветке разбирают только у структуры. Пиши `in u : User`",
        ),
        (
            "case 1\n  in Status(name: 1) then 1\nend",
            "Status",
            "`Status` это `enum`, а здесь нужно имя структуры",
        ),
        (
            "case 1\n  in Pont(x: 1) then 1\nend",
            "Pont",
            "структуры `Pont` нет",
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
            "`Int` это встроенный тип, а здесь нужно имя класса",
        ),
        (
            "case 1\n  in p : Point then p\nend",
            "Point",
            "`Point` это структура, а здесь нужно имя класса. Поля структуры разбирают так: \
             `in Point(поле: ...)`",
        ),
        (
            "case 1\n  in s : Status then s\nend",
            "Status",
            "`Status` это `enum`, а здесь нужно имя класса",
        ),
        (
            "case 1\n  in d : Dgo then d\nend",
            "Dgo",
            "класса `Dgo` нет",
        ),
        (
            "case 1\n  in d : Zoo::Dgo then d\nend",
            "Zoo::Dgo",
            "ни модуля, ни класса `Zoo` нет",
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
            let message = "`tricks` это поле класса `Dog`, назови переменную иначе";
            check_error(&source, "tricks", message);
        }
    }
}

/// Имя в ветке закрывает внешнее, об этом не предупреждаем.
#[test]
fn name_in_a_branch_hides_the_outer_one_silently() {
    check_ok("total = 5\ncase 7\n  in total then puts total\nend\nputs total");
    check_ok("def f(text : String, n : Int) : Int\n  in _, text then text\nend\nputs f(\"a\", 5)");
}

/// Проверки и переходы веток видны в IR: из него потом получится LLVM.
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
        check_error(&source, place, "число не помещается в `Int`");
    }
}
