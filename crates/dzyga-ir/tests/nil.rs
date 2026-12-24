//! Ошибки до запуска из спек `nil` и `bang-calls`. В комментариях имена сценариев.

use dzyga_ir::{Bang, Program, lower};
use dzyga_syntax::parse;

/// Ошибки: код, на который указывает каждая, и её текст.
fn errors(source: &str) -> Vec<(&str, String)> {
    let errors = lower(&parse(source).unwrap()).program.err();
    let errors = errors.unwrap_or_else(|| panic!("ошибок нет:\n{source}"));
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
    format!("`!` после `{name}` ничего не меняет: тип там не `T?`. Пиши `{name}`")
}

// Спека `nil`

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

// Имя типа или модуля.
#[test]
fn safe_dot_after_a_type() {
    for (code, what, right) in [
        ("User?.new(name: \"Аня\")", "`User` это тип", "User.new"),
        ("Status?.ok", "`Status` это тип", "Status.ok"),
        ("Shop?.format(5)", "`Shop` это модуль", "Shop.format"),
    ] {
        check_error(
            &format!("{TYPES}{code}"),
            code,
            &format!("{what}, `nil` там не бывает. Пиши через точку: `{right}`"),
        );
    }
}

// Блок.
#[test]
fn safe_dot_after_a_block() {
    check_error(
        "def f(&block : Int -> Int)\n  try block?.call(1)\nend",
        "block?.call(1)",
        "блок есть всегда, пиши через точку: `block.call(...)`",
    );
}

#[test]
fn unknown_symbol_near_coalesce() {
    let message = "в `enum Status` нет варианта `okk`";
    // Опечатка в символе (`??`).
    check_error(
        &format!("{TYPES}status : Status? = nil\nputs status ?? :okk"),
        ":okk",
        message,
    );
    // Опечатка в символе (`??=`).
    check_error(
        &format!("{TYPES}status : Status? = nil\nstatus ??= :okk"),
        ":okk",
        message,
    );
}

// Переменной нет.
#[test]
fn assign_without_a_variable() {
    check_error(
        "count ??= 1",
        "count",
        "переменной `count` ещё нет, сначала напиши `count = ...`",
    );
}

#[test]
fn assign_to_a_wrong_field() {
    // Поле родителя голым именем.
    check_error(
        "class User\n  city : String? = nil\nend\nclass Admin < User\n  def f\n    city ??= \"Киев\"\n  end\nend",
        "city",
        "`city` это поле класса `User`, в наследнике его пишут через `self.city`",
    );
    // Поле структуры в лямбде.
    for (code, place) in [("x", "x"), ("self.x", "self.x")] {
        check_error(
            &format!(
                "struct Point\n  x : Int?\n  def f : (() -> Int)\n    ->() {{ {code} ??= 1 }}\n  end\nend"
            ),
            place,
            "поле `x` в лямбде менять нельзя: лямбда видит копию структуры",
        );
    }
    // Поле константы.
    check_error(
        "struct Point\n  x : Int?\nend\nORIGIN = Point.new(x: nil)\nORIGIN.x ??= 5",
        "ORIGIN.x",
        "константу `ORIGIN` менять нельзя, её поля тоже",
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

// Спека `bang-calls`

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

// `!`, который ничего не меняет

#[test]
fn useless_bang() {
    // Функция.
    let functions = "def add(a : Int) : Int\n  a\nend\ndef show(a : Int)\nend\n";
    for (code, name) in [("add!(1)", "add"), ("show!(1)", "show")] {
        check_error(&format!("{functions}{code}"), code, &useless(name));
    }
    // `def self.` и функция модуля.
    let types =
        format!("{TYPES}class Admin\n  def self.guest : Admin\n    Admin.new\n  end\nend\n");
    for (code, name) in [
        ("Admin.guest!", "guest"),
        ("Shop.format!(5)", "format"),
        // Создание и вариант.
        ("User.new!(name: \"Аня\")", "new"),
        ("Status.ok!", "ok"),
    ] {
        check_error(&format!("{types}{code}"), code, &useless(name));
    }
    check_error(
        "enum Payment\n  paid(sum : Int)\nend\nPayment.paid!(100)",
        "Payment.paid!(100)",
        &useless("paid"),
    );
    // Встроенная функция.
    for (code, name) in [
        ("puts! 5", "puts"),
        ("puts!", "puts"),
        ("panic!(\"a\")", "panic"),
        ("loop! { break }", "loop"),
    ] {
        check_error(code, code, &useless(name));
    }
}

// Свой метод и поле.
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
            "у `super` не бывает `!`, пиши `super ?? panic(\"...\")`",
        );
    }
}

// `!` у переменной, лямбды и блока

#[test]
fn bang_after_a_variable() {
    let message = "`!` бывает только у вызова, пиши `x ?? panic(\"...\")`";
    // Переменная.
    check_error("x : Int? = 5\nputs x!", "x!", message);
    check_error("def f(x : Int?)\n  puts x!\nend", "x!", message);
    check_error("x : Int? = 5\nf = ->() { x! }", "x!", message);
    check_error("x : Int? = 5\n[1].each { |n| x! }", "x!", message);
    check_error(
        "def f(&block : Int -> Int)\n  block!\nend",
        "block!",
        "`!` бывает только у вызова, пиши `block.call(...) ?? panic(\"...\")`",
    );
}

#[test]
fn bang_after_call() {
    let message = |call: &str| format!("у `call` не бывает `!`, пиши `{call} ?? panic(\"...\")`");
    // Тип лямбды написан.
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
    // Блок.
    check_error(
        "def f(&block : Int -> Int?)\n  try block.call!(1)\nend",
        "block.call!(1)",
        &message("block.call(...)"),
    );
}

/// Аргументы и лямбда после `&` вычисляются до области вызова, значение по умолчанию внутри.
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

// Неверный вызов с `!`

#[test]
fn wrong_call_with_bang() {
    // Нет функции.
    check_error("fnd!(1)", "fnd!(1)", "функции `fnd` нет");
    check_error(
        "fnd!",
        "fnd!",
        "`fnd` не знаю: нет ни переменной, ни функции с таким именем",
    );
    // Не хватает аргумента.
    let find = "def find(id : Int) : Int?\n  nil\nend\n";
    check_error(
        &format!("{find}find!"),
        "find!",
        "в вызове `find` не хватает аргумента `id`",
    );
    check_error(
        &format!("{find}find!(1) {{ 2 }}"),
        "{ 2 }",
        "`find` блок не принимает",
    );
    check_error(
        &format!("{TYPES}Shop.frmat!(1)"),
        "Shop.frmat!(1)",
        "в модуле `Shop` нет функции `frmat`",
    );
    check_error(
        &format!("{TYPES}User.gest!"),
        "User.gest!",
        "у класса `User` нет метода `gest`",
    );
}
