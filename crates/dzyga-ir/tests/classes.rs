//! Ошибки в классах, которые видны до запуска.

use dzyga_ir::lower;
use dzyga_syntax::{Sources, parse};

/// Код, на который указывает каждая ошибка, его место и её текст.
fn errors(source: &str) -> Vec<(usize, &str, String)> {
    let errors = lower(&parse(source).unwrap()).program.err();
    let errors = errors.unwrap_or_else(|| panic!("ошибок нет:\n{source}"));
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

/// Метод `f` в классе с полями `name`, `items` и `on_change`.
fn method(body: &str) -> String {
    format!(
        "class User
  name : String
  items : Array(Int) = []
  on_change : Int -> nil
  def rename(name : String)
    self.name = name
  end
  def f(&block)
    {body}
  end
end"
    )
}

// Объявление класса

#[test]
fn class_name_twice() {
    let source = "class User\nend\nclass User\nend";
    let second = source.rfind("User").unwrap();
    let message = "класс `User` уже есть".to_string();
    assert_eq!(errors(source), [(second, "User", message)]);
}

#[test]
fn class_name_is_taken() {
    let message = "`User` это уже константа, назови класс иначе";
    check_error("User = 5\nclass User\nend", "User", message);
    check_error("class User\nend\nUser = 5", "User", message);
    check_error(
        "class String\nend",
        "String",
        "`String` это встроенный тип, назови класс иначе",
    );
}

#[test]
fn class_is_not_a_value() {
    for code in ["x = User", "puts User", "User.x = 1", "User == 1"] {
        check_error(
            &format!("class User\nend\n{code}"),
            "User",
            "`User` это класс, а не значение. Объект создают так: `User.new(...)`",
        );
    }
}

// Создание объекта

#[test]
fn wrong_new() {
    let class = "class User
  name : String
  private token : String
  private password : String = \"\"
end
";
    let cases = [
        (
            "User.new(token: \"x\")",
            "User.new(token: \"x\")",
            "в вызове `User.new` не хватает поля `name`",
        ),
        (
            "User.new(token: \"x\", nmae: \"Аня\")",
            "\"Аня\"",
            "у класса `User` нет поля `nmae`",
        ),
        (
            "User.new(name: \"a\", token: \"x\", password: \"y\")",
            "\"y\"",
            "поле `password` это `private` со значением по умолчанию, в `User.new` его не передают",
        ),
        (
            "User.new(name: \"a\", token: \"x\") { 1 }",
            "{ 1 }",
            "`User.new` блок не принимает",
        ),
        (
            "User.create",
            "User.create",
            "у класса `User` нет метода `create`",
        ),
    ];
    for (code, place, message) in cases {
        check_error(&format!("{class}{code}"), place, message);
    }
    check_ok(&format!("{class}User.new(name: \"a\", token: \"x\")"));

    check_error(
        "class User\n  name : String\nend\nUser.new(\"Аня\")",
        "\"Аня\"",
        "в `User.new` нужно имя поля: `имя: значение`",
    );
    let twice = "class A\n  x : Int\nend\nA.new(x: 1, x: 2)";
    assert!(
        parse(twice).unwrap_err()[0]
            .message
            .contains("`x` уже есть")
    );
}

// Порядок при создании

#[test]
fn default_sees_only_fields_above() {
    let below = "у поля `width` здесь ещё нет значения: видны только поля, объявленные выше";
    check_error(
        "class Box\n  height : Int = width * 2\n  width : Int\nend",
        "width",
        below,
    );
    check_error("class Box\n  width : Int = width\nend", "width", below);
    check_error(
        "class A\n  name : String\n  label : String = self.name\nend",
        "self",
        "в значении поля `self` нет: объект ещё не готов",
    );
    check_error(
        "class A\n  x : Int = size\n  def size : Int\n    1\n  end\nend",
        "size",
        "метод `size` в значении поля вызвать нельзя: объект ещё не готов",
    );
    check_error(
        "class A\n  f : () -> Int = ->() { x }\n  x : Int = 0\nend",
        "x",
        "у поля `x` здесь ещё нет значения: видны только поля, объявленные выше",
    );
    check_error(
        "y = 1\nclass A\n  x : Int = y\nend",
        "y",
        "`y` не знаю: нет ни переменной, ни функции с таким именем",
    );
}

// Методы

#[test]
fn method_names() {
    let twice = "class A\n  def rename\n  end\n  def rename\n    1\n  end\nend";
    check_error(twice, "def rename\n    1\n  end", "метод `rename` уже есть");
    check_error(
        "class A\n  def new\n  end\nend",
        "def new\n  end",
        "`new` у класса уже есть, он создаётся сам",
    );
}

#[test]
fn method_does_not_see_file_variables() {
    check_error(
        "x = 1\nclass A\n  def f\n    x\n  end\nend",
        "x",
        "`x` не знаю: нет ни переменной, ни функции с таким именем",
    );
}

#[test]
fn wrong_call_inside_the_class() {
    let missing = "в вызове `rename` не хватает аргумента `name`";
    check_error(&method("rename()"), "rename()", missing);
    check_error(&method("rename"), "rename", missing);
    check_error(&method("self.rename()"), "self.rename()", missing);
    let cases = [
        (
            "self.rename(\"a\", \"b\")",
            "\"b\"",
            "лишний аргумент: у `rename` параметров 1",
        ),
        (
            "self.rename(nmae: \"a\", name: \"b\")",
            "\"a\"",
            "у `rename` нет параметра `nmae`",
        ),
        (
            "self.rename(\"a\") { 1 }",
            "{ 1 }",
            "`rename` блок не принимает",
        ),
        (
            "self.f",
            "self.f",
            "`f` нужен блок: `{ ... }` или `do ... end` после вызова",
        ),
        (
            "self.run",
            "self.run",
            "у класса `User` нет поля или метода `run`",
        ),
        (
            "self.age = 5",
            "self.age",
            "у класса `User` нет поля или сеттера `age`",
        ),
        (
            "self.name(\"x\")",
            "self.name(\"x\")",
            "`name` это поле, аргументов и блока у него нет",
        ),
        (
            "name(\"x\")",
            "name(\"x\")",
            "`name` это поле, аргументов и блока у него нет",
        ),
    ];
    for (body, place, message) in cases {
        check_error(&method(body), place, message);
    }
}

// self

#[test]
fn self_outside_a_class() {
    let message = "`self` бывает только в методах класса";
    check_error("puts self", "self", message);
    check_error("self.x", "self", message);
    check_error("self.x = 1", "self", message);
    check_error("def f\n  self\nend", "self", message);
}

// Имя должно существовать

#[test]
fn typo_in_a_method() {
    check_error(
        &method("puts nmae"),
        "nmae",
        "`nmae` не знаю: нет ни переменной, ни функции с таким именем",
    );
}

// Геттер и сеттер

#[test]
fn getter_has_no_parameters() {
    check_error(
        "class A\n  name : String\n  def name(x : Int) : String\n    \"\"\n  end\nend",
        "def name(x : Int) : String\n    \"\"\n  end",
        "`name` это поле, у его геттера нет параметров",
    );
}

#[test]
fn wrong_setters() {
    let one = "у сеттера должен быть один параметр: `def email=(value : Тип)`";
    let cases = [
        ("def email=(a : String, b : String)\n  end", None, one),
        ("def email=\n  end", None, one),
        ("def email=(&block)\n  end", None, one),
        (
            "def email=(email : String)\n  end",
            Some("email : String"),
            "`email` это само поле, назови параметр сеттера иначе",
        ),
        (
            "def email=(value : String = \"\")\n  end",
            Some("\"\""),
            "у параметра сеттера не бывает значения по умолчанию",
        ),
        (
            "def email=(value : String) : Int\n    1\n  end",
            Some("Int"),
            "у сеттера нет типа результата",
        ),
    ];
    for (def, place, message) in cases {
        let source = format!("class A\n  email : String\n  {def}\nend");
        check_error(&source, place.unwrap_or(def), message);
    }
    // Поля с таким именем может не быть.
    check_ok("class A\n  def email=(value : String)\n  end\nend");
}

#[test]
fn writable_with_a_setter() {
    let class = |private: &str| {
        format!(
            "class A\n  writable email : String\n  {private}def email=(value : String)\n  end\nend"
        )
    };
    check_error(
        &class(""),
        "writable",
        "у поля `email` есть открытый сеттер, поэтому `writable` здесь не нужен",
    );
    check_ok(&class("private "));
}

// Лямбда и блок в поле

#[test]
fn field_with_a_lambda_type() {
    check_error(
        &method("on_change.call(1, 2)"),
        "on_change.call(1, 2)",
        "у лямбды `on_change` параметров 1, а аргументов здесь 2",
    );
    let message = "по типу у лямбды должно быть параметров 1, а здесь 0. \
                   Ненужный параметр пиши как `_`";
    for body in ["on_change = ->() { 1 }", "self.on_change = ->() { 1 }"] {
        check_error(&method(body), "->() { 1 }", message);
    }
}

#[test]
fn block_in_a_field() {
    let message = "блок нельзя сохранить, его можно только вызвать, `try block.call(...)`, \
                   или передать дальше, `&block`";
    check_error(&method("self.on_change = block"), "block", message);
    check_error(&method("on_change = block"), "block", message);
}

// to_s

#[test]
fn wrong_to_s() {
    let cases = [
        (
            "def to_s\n  end",
            None,
            "у `to_s` нужен тип результата: `def to_s : String`",
        ),
        (
            "def to_s : Int\n    1\n  end",
            Some("Int"),
            "`to_s` возвращает строку, напиши `: String`",
        ),
        (
            "def to_s(x : Int) : String\n    \"\"\n  end",
            None,
            "у `to_s` нет параметров",
        ),
    ];
    for (def, place, message) in cases {
        let source = format!("class A\n  {def}\nend");
        check_error(&source, place.unwrap_or(def), message);
    }
    check_error(
        "class A\n  private def to_s : String\n    \"\"\n  end\nend",
        "def to_s : String\n    \"\"\n  end",
        "`to_s` нужен для вывода, он не может быть `private`",
    );
}

// IR

#[test]
fn ir_of_a_class() {
    let source = "class Counter
  count : Int = 0
  def add(by : Int = 1)
    count += by
  end
  def later : (() -> Int)
    ->() { count }
  end
end
c = Counter.new
c.add(by: 2)";
    let ir = lower(&parse(source).unwrap()).program.unwrap().to_string();
    let expected = "
fn <main>()
b0:
  %0 = new Counter
  %1 = call Counter.@count(%0)
  %2 = %0.@count = %1
  %3 = ready %0
  c.4 = %3
  %5 = place c.4
  %6 = 2
  %7 = %5.add(%6) int 0 label by
  %8 = nil
  return %8

fn Counter.@count(self.0)
b0:
  %1 = 0
  return %1

fn Counter.add(self.0, by.1)
b0:
  %2 = self.0.@count
  %3 = by.1
  %4 = %2 + %3
  %5 = self.0.@count = %4
  %6 = nil
  return %6

fn Counter.add.by(self.0)
b0:
  %1 = 1
  return %1

fn Counter.later(self.0)
b0:
  self.0 = cell self.0
  %1 = <lambda1>[self.0]
  return %1

fn <lambda1>[self.0]()
b0:
  %1 = *self.0
  %2 = %1.@count
  return %2
";
    assert_eq!(ir.trim(), expected.trim(), "\n{ir}");
}

// `private` отдельной строкой

/// Код и текст каждого предупреждения.
fn warnings(source: &str) -> Vec<(&str, String)> {
    let lowered = lower(&parse(source).unwrap());
    assert!(lowered.program.is_ok(), "{source}");
    let warnings = lowered.warnings.into_iter();
    warnings
        .map(|w| (&source[w.span.start..w.span.end], w.message))
        .collect()
}

#[test]
fn open_class_method_below_a_private_line() {
    let guest = "def self.guest : Int\n    1\n  end";
    let source =
        format!("class User\n  def self.a\n  end\n  private\n  {guest}\nend\nputs User.guest");
    let message = "`private` отдельной строкой не закрывает `def self.guest`, он открыт. Чтобы \
                   закрыть, пиши `private def self.guest`, чтобы оставить открытым, перенеси его \
                   выше `private`";
    assert_eq!(warnings(&source), [(guest, message.to_string())]);
}

#[test]
fn private_class_method_below_a_private_line() {
    let class = "class User
  def self.guest : User
    create
  end
  private
  private def self.create : User
    User.new
  end
end
";
    assert_eq!(warnings(&format!("{class}puts User.guest")), []);
    check_error(
        &format!("{class}User.create"),
        "User.create",
        "`create` это `private` метод класса `User`, вызвать его можно только из текста \
         этого класса",
    );
}

#[test]
fn private_line_and_an_heir() {
    check_error(
        "class User\n  private\n  def secret : Int\n    1\n  end\nend
class Admin < User\n  def f : Int\n    secret\n  end\nend",
        "secret",
        "`secret` это `private` метод класса `User`, наследнику он не виден",
    );
    let def = "def name : Int\n    2\n  end";
    check_error(
        &format!(
            "class A\n  def name : Int\n    1\n  end\nend\nclass B < A\n  private\n  {def}\nend"
        ),
        def,
        "`name` это открытый метод класса `A`, `private` здесь лишний",
    );
}

#[test]
fn methods_that_are_never_private_below_a_private_line() {
    for (def, message) in [
        (
            "def to_s : String\n    \"\"\n  end",
            "`to_s` нужен для вывода, он не может быть `private`",
        ),
        (
            "def +(other : Money) : Money\n    self\n  end",
            "оператор `+` не может быть `private`",
        ),
    ] {
        check_error(
            &format!("class Money\n  private\n  {def}\nend"),
            def,
            message,
        );
    }
}
