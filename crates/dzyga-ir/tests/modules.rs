//! Ошибки в модулях, константах и типах из тел, которые видны до запуска.

use dzyga_ir::lower;
use dzyga_syntax::{Sources, parse};

/// Одна ошибка: место, номер его начала и текст.
fn error(source: &str) -> (usize, &str, String) {
    let tree =
        parse(source).unwrap_or_else(|e| panic!("{}", e[0].render(&Sources::one("test", source))));
    let errors = lower(&tree).program.err();
    let mut errors = errors.unwrap_or_else(|| panic!("ошибок нет:\n{source}"));
    assert_eq!(errors.len(), 1, "{errors:?}\n{source}");
    let e = errors.remove(0);
    (e.span.start, &source[e.span.start..e.span.end], e.message)
}

#[track_caller]
fn check_error(source: &str, place: &str, message: &str) {
    let (_, found, text) = error(source);
    assert_eq!((found, text.as_str()), (place, message), "\n{source}");
}

/// То же, но место должно быть последним таким в программе.
#[track_caller]
fn check_last(source: &str, place: &str, message: &str) {
    check_error(source, place, message);
    assert_eq!(error(source).0, source.rfind(place).unwrap(), "\n{source}");
}

#[track_caller]
fn check_ok(source: &str) {
    if let Err(errors) = lower(&parse(source).unwrap()).program {
        panic!("{}", errors[0].render(&Sources::one("test", source)));
    }
}

const SHOP: &str = "module Shop
  CURRENCY = \"грн\"
  def format(price : Int) : String
    \"#{price}\"
  end
  class Item
  end
  struct Point
    x : Int
  end
  ORIGIN = Point.new(x: 0)
end
";

#[track_caller]
fn shop(code: &str, place: &str, message: &str) {
    check_last(&format!("{SHOP}{code}"), place, message);
}

// Объявление

#[test]
fn names_are_taken() {
    check_last(
        "module Shop\nend\nmodule Shop\nend",
        "Shop",
        "модуль `Shop` уже есть",
    );
    check_last(
        "module Shop\nend\nclass Shop\nend",
        "Shop",
        "модуль `Shop` уже есть",
    );
    check_last(
        "module Shop\nend\nstruct Shop\nend",
        "Shop",
        "модуль `Shop` уже есть",
    );
    check_last(
        "class Shop\nend\nmodule Shop\nend",
        "Shop",
        "класс `Shop` уже есть",
    );
    let constant = "`Shop` это уже константа, назови модуль иначе";
    check_error("module Shop\nend\nShop = 5", "Shop", constant);
    check_error("Shop = 5\nmodule Shop\nend", "Shop", constant);
    check_error(
        "module String\nend",
        "String",
        "`String` это встроенный тип, назови модуль иначе",
    );
}

#[test]
fn names_are_taken_inside_a_body() {
    for outer in ["module Shop", "class Order"] {
        check_last(
            &format!("{outer}\n  class Item\n  end\n  class Item\n  end\nend"),
            "Item",
            "класс `Item` уже есть",
        );
        check_error(
            &format!("{outer}\n  MAX = 5\n  MAX = 6\nend"),
            "MAX = 6",
            "константа `MAX` уже есть, менять её нельзя",
        );
    }
}

#[test]
fn not_a_value() {
    shop(
        "x = Shop",
        "Shop",
        "`Shop` это модуль, а не значение. Функцию вызывают так: `Shop.имя`",
    );
    shop(
        "x = Shop::Item",
        "Shop::Item",
        "`Shop::Item` это класс, а не значение. Объект создают так: `Shop::Item.new(...)`",
    );
}

// Функции модуля

#[test]
fn wrong_calls_of_a_module() {
    shop(
        "Shop.format()",
        "Shop.format()",
        "в вызове `Shop.format` не хватает аргумента `price`",
    );
    shop(
        "Shop.fromat(5)",
        "Shop.fromat(5)",
        "в модуле `Shop` нет функции `fromat`",
    );
    shop("Shop.new", "Shop.new", "в модуле `Shop` нет функции `new`");
    shop("format(5)", "format(5)", "функции `format` нет");
}

#[test]
fn function_twice() {
    let f = "def format\n  end";
    check_last(
        &format!("module Shop\n  {f}\n  {f}\nend"),
        f,
        "функция `format` уже есть",
    );
}

#[test]
fn code_of_a_module_does_not_see() {
    let unknown = |name| format!("`{name}` не знаю: нет ни переменной, ни функции с таким именем");
    for (body, place, message) in [
        ("def f : Int\n    x\n  end", "x", unknown("x")),
        ("MAX = x", "x", unknown("x")),
        (
            "def f\n    self\n  end",
            "self",
            "`self` бывает только в методах класса".into(),
        ),
        (
            "def f\n    super\n  end",
            "super",
            "`super` бывает только в методах класса".into(),
        ),
        (
            "def f : Int\n    LIMTI\n  end",
            "LIMTI",
            "константы `LIMTI` нет".into(),
        ),
    ] {
        check_last(
            &format!("x = 5\nmodule Shop\n  {body}\nend"),
            place,
            &message,
        );
    }
}

// Имена через `::`

#[test]
fn unknown_names_in_a_path() {
    shop(
        "Shop::Itm.new",
        "Shop::Itm",
        "в модуле `Shop` нет имени `Itm`",
    );
    shop(
        "LIMIT = 5\nputs Shop::LIMIT",
        "Shop::LIMIT",
        "в модуле `Shop` нет имени `LIMIT`",
    );
    shop(
        "puts Shop::CURRENCY::X",
        "Shop::CURRENCY::X",
        "`Shop::CURRENCY` это константа, `::` после неё не бывает",
    );
    shop("puts Shp::X", "Shp::X", "ни модуля, ни класса `Shp` нет");
    shop(
        "puts 5::X",
        "5::X",
        "перед `::` может быть только имя модуля или класса",
    );
}

// Константы

#[test]
fn constant_of_a_module_cannot_change() {
    for code in ["Shop::ORIGIN.x = 5", "Shop::ORIGIN.x += 5"] {
        shop(
            code,
            "Shop::ORIGIN.x",
            "константу `Shop::ORIGIN` менять нельзя, её поля тоже",
        );
    }
}

#[test]
fn constant_of_a_class_has_no_object() {
    let none = "объекта в значении константы нет";
    for (value, place, message) in [
        ("name", "name", format!("`name` это поле, а {none}")),
        ("run", "run", format!("`run` это метод объекта, а {none}")),
        (
            "self",
            "self",
            format!("`self` здесь писать нельзя: {none}"),
        ),
        (
            "super",
            "super",
            "`super` в значении константы писать нельзя".into(),
        ),
        (
            "[1].map { |n| return n }",
            "return n",
            "`return` вне функции и лямбды".into(),
        ),
    ] {
        let source = format!(
            "class A < B\n  name : String\n  def run\n  end\n  X = {value}\nend\nclass B\nend"
        );
        check_error(&source, place, &message);
    }
}

// Типы в теле класса

#[test]
fn nested_class_does_not_see_the_outer_one() {
    let order = |body: &str| {
        format!(
            "class Order\n  total : Int\n  def self.free : Int\n    1\n  end\n  class Item\n    def f\n      {body}\n    end\n  end\nend"
        )
    };
    for name in ["total", "free"] {
        let message = format!("`{name}` не знаю: нет ни переменной, ни функции с таким именем");
        check_last(&order(name), name, &message);
    }
}

#[test]
fn ancestors_of_the_outer_class_are_not_searched() {
    check_last(
        "class User
  LIMIT = 1
end
class Admin < User
  class Item
    def f : Int
      LIMIT
    end
  end
end",
        "LIMIT",
        "константы `LIMIT` нет",
    );
}

// Структура внутри самой себя

#[test]
fn struct_inside_itself() {
    let message = "структура `Shop::Node` получается внутри самой себя. Сделай её `class` или \
                   положи в массив";
    for ty in ["Shop::Node?", "Node"] {
        check_last(
            &format!("module Shop\n  struct Node\n    prev : {ty}\n  end\nend"),
            ty,
            message,
        );
    }
    check_ok(
        "module A\n  struct Size\n    x : Int\n  end\nend\nmodule B\n  struct Size\n    inner : A::Size\n  end\nend",
    );
}

// Родитель

#[test]
fn wrong_parent() {
    let http = "module Http\n  URL = 1\n  struct Req\n  end\nend\n";
    for (parent, message) in [
        ("Http::Clint", "в модуле `Http` нет имени `Clint`"),
        ("Http", "`Http` это модуль, наследовать можно только класс"),
        (
            "Http::Req",
            "`Http::Req` это структура, наследовать можно только класс",
        ),
        (
            "Http::URL",
            "`Http::URL` это константа, наследовать можно только класс",
        ),
        ("Htp::Client", "ни модуля, ни класса `Htp` нет"),
    ] {
        // Из-за неверного родителя других ошибок быть не должно.
        let source = format!(
            "{http}class Client < {parent}\n  X = load\n  def f\n    run\n  end\nend\nclass Next < Client::Deep\nend\nputs Client::MAX, Client.guest, Client.new(a: 1)"
        );
        check_error(&source, parent, message);
    }
}

#[test]
fn circles() {
    check_error(
        "class A < A::B\n  class B < A\n  end\nend",
        "A",
        "класс `A` наследует сам себя",
    );
    // `X` нет ни у `A`, ни у `B`, но искать его по кругу бесконечно нельзя.
    check_error(
        "class A < B\nend\nclass B < A\nend\nclass C < A::X\nend",
        "A",
        "класс `A` наследует сам себя",
    );
    check_error(
        "class A < A::B\nend",
        "A::B",
        "класс `A` наследует сам себя",
    );
}

// Типы в сигнатуре

#[test]
fn types_in_a_signature() {
    let source = |item: &str| {
        format!(
            "module Shop
  class Item
  end
  class Base
    def add(item : Item) : Array(Item)
      [item]
    end
    def self.make(item : Item?)
    end
  end
end
class Item
end
class Cart < Shop::Base
  def add(item : {item}) : Array(Shop::Item)
    [item]
  end
  def self.make(item : Shop::Item?)
  end
end"
        )
    };
    check_ok(&source("Shop::Item"));
    let wrong = source("Item");
    let (start, place, message) = error(&wrong);
    assert_eq!(place, "Item");
    assert_eq!(start, wrong.rfind("item : Item)").unwrap() + 7);
    assert_eq!(
        message,
        "тип параметра `item` должен быть как у класса `Shop::Base`: \
         `def add(item : Item) : Array(Item)`"
    );
}
