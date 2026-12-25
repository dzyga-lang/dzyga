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

// `::` before a name

/// The name is at the top and in `Shop::Http` there is none.
const TWO_HTTP: &str = "module Http
  def get : Int
    1
  end
  class Client
    def self.make : Client
      new
    end
  end
end
class Item
  def self.make : Item
    new
  end
end
module Shop
  module Http
    MAX = 1
  end
  class Item
  end
";

#[track_caller]
fn in_shop(code: &str, place: &str, message: &str) {
    check_last(&format!("{TWO_HTTP}{code}end\n"), place, message);
}

/// An error of types.
#[track_caller]
fn wrong_type(code: &str, place: &str, message: &str) {
    let source = format!("{TWO_HTTP}{code}end\n");
    let errors = lower(&parse(&source).unwrap()).type_errors;
    assert_eq!(errors.len(), 1, "{errors:?}");
    let span = errors[0].span;
    let found = (&source[span.start..span.end], &*errors[0].message);
    assert_eq!(found, (place, message));
}

#[test]
fn no_name_at_the_top() {
    let text = "there is no name `Point` at the top, directly in a file";
    let point = "  class Point\n  end\n";
    let call = format!("{point}  def a\n    ::Point.new\n  end\n");
    in_shop(&call, "::Point", text);
    let ty = format!("{point}  def a(x : ::Point)\n  end\n");
    wrong_type(&ty, "::Point", text);
    let parent = format!("{point}  class B < ::Point\n  end\n");
    in_shop(&parent, "::Point", text);
}

#[test]
fn hint_from_the_top() {
    in_shop(
        "  def a\n    Http.get\n  end\n",
        "Http.get",
        "module `Shop::Http` has no function `get`, maybe you meant `::Http.get`",
    );
    in_shop(
        "  def a\n    Item.make\n  end\n",
        "Item.make",
        "class `Shop::Item` has no method `make`, maybe you meant `::Item.make`",
    );
    let text = "there is no name `Client` in module `Shop::Http`, maybe you meant `::Http::Client`";
    for code in [
        "  def a\n    Http::Client.new\n  end\n",
        "  class B < Http::Client\n  end\n",
    ] {
        in_shop(code, "Http::Client", text);
    }
    wrong_type("  def a(x : Http::Client)\n  end\n", "Http::Client", text);
}

#[test]
fn no_hint_if_the_top_has_none() {
    let post = "module `Shop::Http` has no function `post`";
    in_shop("  def a\n    Http.post\n  end\n", "Http.post", post);
    let url = "there is no name `Url` in module `Shop::Http`";
    in_shop("  def a\n    Http::Url.new\n  end\n", "Http::Url", url);
    // It is written from the top already.
    let text = "module `Http` has no function `post`";
    in_shop("  def a\n    ::Http.post\n  end\n", "::Http.post", text);
}

#[test]
fn builtin_type_from_the_top() {
    let bare = error("Array(Int).new").2;
    assert_eq!(error("::Array(::Int).new").2, bare);
}

#[test]
fn root_path_in_every_place() {
    check_ok(
        "module Http
  error Timeout
  end
  class Client
    host : String = \"a\"
  end
  def get(url : String) : String
    url
  end
  struct Changed
    price : Int
  end
end
module Shop
  module Http
  end
  single actor Prices
    on ::Http::Changed do |event|
      dbg event.price
    end
  end
end
extend ::Http::Client
  def twice : Int
    2
  end
end
supervisor Root
  child ::Shop::Prices
end
factory ::Http::Client do
  host = \"b\"
end
describe ::Http::Client do
  it \"works\" do
    stub ::Http.get(url : String) : String
      \"c\"
    end
    assert ::Http.get(\"a\") == \"c\"
  end
end
",
    );
}
