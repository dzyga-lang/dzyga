//! Errors in modules, constants and types from bodies that are seen before the run.

use dzyga_ir::lower;
use dzyga_syntax::{Sources, parse};

/// One error: the place, the number of its start and the text.
fn error(source: &str) -> (usize, &str, String) {
    let tree =
        parse(source).unwrap_or_else(|e| panic!("{}", e[0].render(&Sources::one("test", source))));
    let errors = lower(&tree).program.err();
    let mut errors = errors.unwrap_or_else(|| panic!("no errors:\n{source}"));
    assert_eq!(errors.len(), 1, "{errors:?}\n{source}");
    let e = errors.remove(0);
    (e.span.start, &source[e.span.start..e.span.end], e.message)
}

#[track_caller]
fn check_error(source: &str, place: &str, message: &str) {
    let (_, found, text) = error(source);
    assert_eq!((found, text.as_str()), (place, message), "\n{source}");
}

/// The same, but the place must be the last one like it in the program.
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
  CURRENCY = \"UAH\"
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

// Declaration

#[test]
fn names_are_taken() {
    check_last(
        "module Shop\nend\nmodule Shop\nend",
        "Shop",
        "module `Shop` already exists",
    );
    check_last(
        "module Shop\nend\nclass Shop\nend",
        "Shop",
        "module `Shop` already exists",
    );
    check_last(
        "module Shop\nend\nstruct Shop\nend",
        "Shop",
        "module `Shop` already exists",
    );
    check_last(
        "class Shop\nend\nmodule Shop\nend",
        "Shop",
        "class `Shop` already exists",
    );
    let constant = "`Shop` is already a constant, choose another name for the module";
    check_error("module Shop\nend\nShop = 5", "Shop", constant);
    check_error("Shop = 5\nmodule Shop\nend", "Shop", constant);
    check_error(
        "module String\nend",
        "String",
        "`String` is a built-in type, choose another name for the module",
    );
}

#[test]
fn names_are_taken_inside_a_body() {
    for outer in ["module Shop", "class Order"] {
        check_last(
            &format!("{outer}\n  class Item\n  end\n  class Item\n  end\nend"),
            "Item",
            "class `Item` already exists",
        );
        check_error(
            &format!("{outer}\n  MAX = 5\n  MAX = 6\nend"),
            "MAX = 6",
            "constant `MAX` already exists, it cannot be changed",
        );
    }
}

#[test]
fn not_a_value() {
    shop(
        "x = Shop",
        "Shop",
        "`Shop` is a module, not a value. Call a function like this: `Shop.name`",
    );
    shop(
        "x = Shop::Item",
        "Shop::Item",
        "`Shop::Item` is a class, not a value. Create an object like this: `Shop::Item.new(...)`",
    );
}

// Functions of a module

#[test]
fn wrong_calls_of_a_module() {
    shop(
        "Shop.format()",
        "Shop.format()",
        "missing argument `price` in the call to `Shop.format`",
    );
    shop(
        "Shop.fromat(5)",
        "Shop.fromat(5)",
        "module `Shop` has no function `fromat`",
    );
    shop(
        "Shop.new",
        "Shop.new",
        "module `Shop` has no function `new`",
    );
    shop("format(5)", "format(5)", "there is no function `format`");
}

#[test]
fn function_twice() {
    let f = "def format\n  end";
    check_last(
        &format!("module Shop\n  {f}\n  {f}\nend"),
        f,
        "function `format` already exists",
    );
}

#[test]
fn code_of_a_module_does_not_see() {
    let unknown =
        |name| format!("unknown name `{name}`: there is no variable or function called that");
    for (body, place, message) in [
        ("def f : Int\n    x\n  end", "x", unknown("x")),
        ("MAX = x", "x", unknown("x")),
        (
            "def f\n    self\n  end",
            "self",
            "`self` is only allowed in methods of a class".into(),
        ),
        (
            "def f\n    super\n  end",
            "super",
            "`super` is only allowed in methods of a class".into(),
        ),
        (
            "def f : Int\n    LIMTI\n  end",
            "LIMTI",
            "there is no constant `LIMTI`".into(),
        ),
    ] {
        check_last(
            &format!("x = 5\nmodule Shop\n  {body}\nend"),
            place,
            &message,
        );
    }
}

// Names through `::`

#[test]
fn unknown_names_in_a_path() {
    shop(
        "Shop::Itm.new",
        "Shop::Itm",
        "there is no name `Itm` in module `Shop`",
    );
    shop(
        "LIMIT = 5\nputs Shop::LIMIT",
        "Shop::LIMIT",
        "there is no name `LIMIT` in module `Shop`",
    );
    shop(
        "puts Shop::CURRENCY::X",
        "Shop::CURRENCY::X",
        "`Shop::CURRENCY` is a constant, it cannot have `::` after it",
    );
    shop("puts Shp::X", "Shp::X", "there is no module or class `Shp`");
    shop(
        "puts 5::X",
        "5::X",
        "only the name of a module or a class can stand before `::`",
    );
}

// Constants

#[test]
fn constant_of_a_module_cannot_change() {
    for code in ["Shop::ORIGIN.x = 5", "Shop::ORIGIN.x += 5"] {
        shop(
            code,
            "Shop::ORIGIN.x",
            "constant `Shop::ORIGIN` cannot be changed, neither can its fields",
        );
    }
}

#[test]
fn constant_of_a_class_has_no_object() {
    let none = "there is no object in the value of a constant";
    for (value, place, message) in [
        ("name", "name", format!("`name` is a field, but {none}")),
        (
            "run",
            "run",
            format!("`run` is an object method, but {none}"),
        ),
        (
            "self",
            "self",
            format!("`self` is not allowed here: {none}"),
        ),
        (
            "super",
            "super",
            "`super` is not allowed in the value of a constant".into(),
        ),
        (
            "[1].map { |n| return n }",
            "return n",
            "`return` outside a function or a lambda".into(),
        ),
    ] {
        let source = format!(
            "class A < B\n  name : String\n  def run\n  end\n  X = {value}\nend\nclass B\nend"
        );
        check_error(&source, place, &message);
    }
}

// Types in the body of a class

#[test]
fn nested_class_does_not_see_the_outer_one() {
    let order = |body: &str| {
        format!(
            "class Order\n  total : Int\n  def self.free : Int\n    1\n  end\n  class Item\n    def f\n      {body}\n    end\n  end\nend"
        )
    };
    for name in ["total", "free"] {
        let message =
            format!("unknown name `{name}`: there is no variable or function called that");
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
        "there is no constant `LIMIT`",
    );
}

// A struct inside itself

#[test]
fn struct_inside_itself() {
    let message =
        "struct `Shop::Node` ends up inside itself. Make it a `class` or put it into an array";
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

// Parent

#[test]
fn wrong_parent() {
    let http = "module Http\n  URL = 1\n  struct Req\n  end\nend\n";
    for (parent, message) in [
        ("Http::Clint", "there is no name `Clint` in module `Http`"),
        (
            "Http",
            "`Http` is a module, only a class can be inherited from",
        ),
        (
            "Http::Req",
            "`Http::Req` is a struct, only a class can be inherited from",
        ),
        (
            "Http::URL",
            "`Http::URL` is a constant, only a class can be inherited from",
        ),
        ("Htp::Client", "there is no module or class `Htp`"),
    ] {
        // A wrong parent must not cause other errors.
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
        "class `A` inherits from itself",
    );
    // Neither `A` nor `B` has `X`, but it must not be searched for in a circle forever.
    check_error(
        "class A < B\nend\nclass B < A\nend\nclass C < A::X\nend",
        "A",
        "class `A` inherits from itself",
    );
    check_error(
        "class A < A::B\nend",
        "A::B",
        "class `A` inherits from itself",
    );
}

// Types in a signature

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
        "the type of parameter `item` must be the same as in class `Shop::Base`: `def add(item : \
         Item) : Array(Item)`"
    );
}
