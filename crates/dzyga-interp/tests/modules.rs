//! Modules, constants and types in a class body, name lookup.

mod common;

use common::{check, check_dynamic, check_panic, execute};

const SHOP: &str = "module Shop
  CURRENCY = \"UAH\"
  def format(price : Int, unit : String = \"UAH\") : String
    \"#{price} #{unit}\"
  end
  def twice(&block : Int -> nil)
    try block.call(1)
    try block.call(1)
  end
  module Cart
    def size : Int
      3
    end
  end
  class Item
    price : Int
  end
  struct Size
    x : Int
  end
end
";

#[track_caller]
fn shop(code: &str, expected: &str) {
    check(&format!("{SHOP}{code}"), expected);
}

// A module and its functions

#[test]
fn module_below() {
    check(&format!("puts Shop.format(50)\n{SHOP}"), "50 UAH\n");
}

#[test]
fn module_inside_a_module() {
    shop("puts Shop::Cart.size", "3\n");
}

#[test]
fn functions_of_a_module() {
    shop(
        "puts Shop.format(5), Shop.format(5, unit: \"$\")",
        "5 UAH\n5 $\n",
    );
    shop("Shop.twice { |n| puts n }", "1\n1\n");
}

#[test]
fn one_name_in_different_modules() {
    check(
        "def format : Int
  1
end
module Shop
  def format : Int
    2
  end
end
module Bank
  def format : Int
    3
  end
end
puts format, Shop.format, Bank.format",
        "1\n2\n3\n",
    );
}

#[test]
fn name_of_a_builtin_function() {
    check(
        "module Log
  def puts(text : String)
    panic text
  end
end
puts \"b\"",
        "b\n",
    );
    let log = "module Log
  def puts(text : String) : String
    \"log #{text}\"
  end
  def twice : String
    first = puts(\"a\")
    second = puts(\"b\")
    \"#{first} #{second}\"
  end
end
";
    check(
        &format!("{log}puts Log.puts(\"a\"), Log.twice"),
        "log a\nlog a log b\n",
    );
}

// Names through `::`

#[test]
fn constant_and_class() {
    shop(
        "puts Shop::CURRENCY.downcase, Shop::Item.new(price: 5).price",
        "uah\n5\n",
    );
}

#[test]
fn full_name_in_text() {
    shop("puts Shop::Item.new(price: 5)", "Shop::Item(price: 5)\n");
    check_panic(
        &format!("{SHOP}Shop::Item.new(price: 5).run"),
        "Shop::Item.new(price: 5).run",
        "NoMethodError: `Shop::Item` has no method `run`",
    );
}

#[test]
fn struct_in_a_module() {
    shop(
        "a = Shop::Size.new(x: 1)\nb = a\nb.x = 5\nputs a.x, b.x",
        "1\n5\n",
    );
}

// Constants in a body

#[test]
fn constant_of_a_class() {
    check(
        "class User
  MAX_NAME = 50
  def limit : Int
    MAX_NAME
  end
end
puts User::MAX_NAME, User.new.limit",
        "50\n50\n",
    );
}

#[test]
fn constants_in_file_order() {
    check(
        "def load(n : Int) : Int
  puts \"load #{n}\"
  n
end
puts \"a\"
module Shop
  A = load(1)
  class Item
    B = load(2)
    struct Size
      C = load(3)
    end
    D = load(4)
  end
  E = load(5)
end
puts \"b\"
puts Shop::A, Shop::Item::B, Shop::Item::Size::C, Shop::Item::D, Shop::E",
        "a\nload 1\nload 2\nload 3\nload 4\nload 5\nb\n1\n2\n3\n4\n5\n",
    );
}

#[test]
fn constant_from_the_one_above() {
    check(
        "module Shop\n  PRICE = 10\n  TOTAL = PRICE * 2\nend\nputs Shop::TOTAL",
        "20\n",
    );
}

#[test]
fn constant_is_read_too_early() {
    check_panic(
        &format!("puts Shop::CURRENCY\n{SHOP}"),
        "Shop::CURRENCY",
        "NoValueError: constant `Shop::CURRENCY` has no value yet",
    );
}

#[test]
fn integer_in_a_float_constant() {
    check(
        "module Shop\n  RATE : Float = 2\nend\nputs Shop::RATE",
        "2.0\n",
    );
}

#[test]
fn object_in_a_constant() {
    check_panic(
        "class User\n  name : String\nend\nmodule Shop\n  ADMIN = User.new(name: \"Anya\")\nend",
        "ADMIN = User.new(name: \"Anya\")",
        "TypeError: constant `Shop::ADMIN` cannot hold an object of class `User`",
    );
}

#[test]
fn names_in_a_constant() {
    check(
        "module Shop\n  def base : Int\n    5\n  end\n  MAX = base * 2\nend\nputs Shop::MAX",
        "10\n",
    );
    check(
        "struct Point\n  x : Int\n  y : Int\n  ORIGIN = new(x: 0, y: 0)\nend\nputs Point::ORIGIN",
        "Point(x: 0, y: 0)\n",
    );
    check(
        "class A\n  def self.base : Int\n    4\n  end\n  MAX = base + 1\n  F = ->(n : Int) { n + base }\nend\nputs A::MAX, A::F.call(1)",
        "5\n5\n",
    );
}

#[test]
fn struct_in_a_constant_cannot_change() {
    let (_, panic) = execute(
        "struct Point\n  items : Array(Int)\n  x : Int\n  def move\n    x += 1\n  end\nend\nmodule Shop\n  P = Point.new(items: [1], x: 1)\nend\nputs Shop::P.items.size\nShop::P.move",
    );
    assert!(panic.unwrap().1.contains("`Shop::P`"));
}

#[test]
fn one_constant_name_in_the_file_and_in_a_module() {
    check(
        "MAX = 5\nmodule Shop\n  MAX = 6\nend\nputs MAX, Shop::MAX",
        "5\n6\n",
    );
}

// Types in a class body

const ORDER: &str = "class Order
  private code : Int = 7
  class Item
    price : Int
    private code : Int = 8
    def outer(order : Order) : Int
      order.code
    end
  end
  def item : Item
    Item.new(price: 5)
  end
  def inner(item : Item) : Int
    item.code
  end
end
";

#[test]
fn nested_class() {
    check(
        &format!("{ORDER}puts Order.new.item, Order::Item.new(price: 5)"),
        "Order::Item(price: 5)\nOrder::Item(price: 5)\n",
    );
}

#[test]
fn private_between_nested_classes() {
    check_panic(
        &format!("{ORDER}Order::Item.new(price: 1).outer(Order.new)"),
        "order.code",
        "NoMethodError: `code` is a `private` field of class `Order`, it is not visible from outside",
    );
    check_panic(
        &format!("{ORDER}Order.new.inner(Order::Item.new(price: 1))"),
        "item.code",
        "NoMethodError: `code` is a `private` field of class `Order::Item`, it is not visible from outside",
    );
}

#[test]
fn one_class_name_in_different_bodies() {
    check(
        "class Item\nend
module Shop
  class Item
  end
end
class Order
  class Item
  end
end
puts Item.new, Shop::Item.new, Order::Item.new",
        "Item()\nShop::Item()\nOrder::Item()\n",
    );
}

// Lookup of constants and types

#[test]
fn names_around_a_class() {
    check(
        "class Item
end
module Shop
  CURRENCY = \"UAH\"
  class Item
    price : Int
    def currency : String
      CURRENCY
    end
  end
  class Cart
    def item : Item
      Item.new(price: 5)
    end
  end
end
puts Shop::Cart.new.item, Shop::Item.new(price: 1).currency",
        "Shop::Item(price: 5)\nUAH\n",
    );
}

#[test]
fn nearest_name() {
    check(
        "LIMIT = 1
def limit : Int
  LIMIT
end
module Shop
  LIMIT = 2
  def limit : Int
    LIMIT
  end
end
puts Shop.limit, limit",
        "2\n1\n",
    );
}

#[test]
fn ancestor_before_a_module() {
    check(
        "class Base
  LIMIT = 1
end
module Shop
  LIMIT = 2
  class Item < Base
    def limit : Int
      LIMIT
    end
  end
end
puts Shop::Item.new.limit",
        "1\n",
    );
}

// Lookup of functions

#[test]
fn functions_around() {
    check(
        "def format(n : Int) : String
  \"file\"
end
def answer : Int
  42
end
module Shop
  def format(n : Int) : String
    \"shop #{n}\"
  end
  def label : String
    format(5)
  end
  def ask : Int
    answer
  end
  module Deep
    def label : String
      format(6)
    end
  end
  class Item
    price : Int
    def both : String
      \"#{format(price)} #{Shop.format(price)}\"
    end
  end
  class Own
    def format(n : Int) : String
      \"own\"
    end
    def label : String
      format(5)
    end
  end
end
puts Shop.label, Shop.ask, Shop::Deep.label, Shop::Item.new(price: 1).both, Shop::Own.new.label",
        "shop 5\n42\nshop 6\nshop 1 shop 1\nown\n",
    );
}

// Constants and types of the parent

#[test]
fn constants_of_the_parent() {
    check(
        "class User
  MAX_NAME = 50
  class Card
  end
end
class Admin < User
  def max : Int
    MAX_NAME
  end
end
puts Admin.new.max, Admin::MAX_NAME, Admin::Card.new",
        "50\n50\nUser::Card()\n",
    );
    check(
        "class User
  MAX_NAME = 50
  def limit : Int
    MAX_NAME
  end
end
class Admin < User
  MAX_NAME = 80
end
puts Admin::MAX_NAME, User::MAX_NAME, Admin.new.limit",
        "80\n50\n50\n",
    );
}

// The parent

#[test]
fn parent_from_a_module() {
    check(
        "class Client < Http::Client\nend\nmodule Http\n  class Client\n    url : String\n  end\nend\nputs Client.new(url: \"a\")",
        "Client(url: \"a\")\n",
    );
}

#[test]
fn parent_next_to_the_class() {
    check(
        "class Base
  def name : String
    \"file\"
  end
end
module Shop
  class Item < Base
  end
  class Base
    def name : String
      \"shop\"
    end
  end
end
puts Shop::Item.new.name",
        "shop\n",
    );
}

#[test]
fn parent_from_an_ancestor_of_another_class() {
    check(
        "class Gold < Admin::Card
end
class Admin < User
end
class User
  class Card
    def name : String
      \"card\"
    end
  end
end
puts Gold.new.name",
        "card\n",
    );
}

#[test]
fn parent_inside_the_class_itself() {
    check(
        "class A < A::B\n  class B\n    x : Int = 1\n  end\nend\nputs A.new",
        "A(x: 1)\n",
    );
}

#[test]
fn long_chain_through_paths() {
    let mut source = "class C0\n  class X\n    x : Int = 1\n  end\nend\n".to_string();
    for i in 1..1000 {
        source += &format!("class C{i} < C{}\nend\n", i - 1);
    }
    check(
        &format!("class First < C999::X\nend\n{source}puts First.new"),
        "First(x: 1)\n",
    );
}

// `::` before a name

const TWO_HTTP: &str = "module Http
  MAX = 5
  error Timeout
  end
  error Refused
  end
  class Client
    host : String
  end
  struct Point
    x : Int
  end
  mixin Named
    def name : String
      \"top\"
    end
  end
  def get : Int
    1
  end
end
LIMIT = 1
class Item
  def to_s : String
    \"top item\"
  end
end
";

const SHOP_HTTP: &str = "module Shop
  LIMIT = 2
  class Item
  end
  module Http
    MAX = 6
    error Timeout
    end
    class Client
    end
    def get : Int
      2
    end
  end
";

#[track_caller]
fn two_http(code: &str, expected: &str) {
    let source = format!("{TWO_HTTP}{SHOP_HTTP}{code}");
    check(&source, expected);
    check_dynamic(&source, expected);
}

#[test]
fn own_module_hides_the_name() {
    let code = "  def show
    puts Http.get, ::Http.get, ::Http::MAX
  end
end
Shop.show
";
    two_http(code, "2\n1\n5\n");
}

#[test]
fn constant_class_and_type_from_the_top() {
    let code = "  def make : ::Item
    puts ::LIMIT
    ::Item.new
  end
end
puts Shop.make
";
    two_http(code, "1\ntop item\n");
}

#[test]
fn parents_are_not_looked_at() {
    let source = "LIMIT = 1
class Base
  LIMIT = 2
end
class Item < Base
  def show
    puts LIMIT, ::LIMIT
  end
end
Item.new.show
";
    check(source, "2\n1\n");
}

#[test]
fn parents_and_mixins_from_the_top() {
    let code = "  class Mine < ::Http::Client
    include ::Http::Named
  end
  error Slow < ::Http::Timeout
  end
  def ask
    raise Slow.new
  rescue e : ::Http::Timeout, ::Http::Refused
    puts \"slow\"
  end
  def ask_again
    raise ::Http::Timeout.new
  rescue ::Http::Timeout
    puts \"timeout\"
  end
end
mine = Shop::Mine.new(host: \"h\")
puts mine.host, mine.name
Shop.ask
Shop.ask_again
";
    two_http(code, "h\ntop\nslow\ntimeout\n");
}

#[test]
fn branches_from_the_top() {
    let code = "  def show(value : ::Http::Client?, point : ::Http::Point)
    case value
    in c : ::Http::Client then puts c.host
    in nil then puts \"none\"
    end
    case point
    in ::Http::Point(x:) then puts x
    end
  end
end
Shop.show(Http::Client.new(host: \"h\"), Http::Point.new(x: 3))
";
    two_http(code, "h\n3\n");
}

#[test]
fn builtin_names_from_the_top() {
    let source = "module Shop
  module Log
    def info(text : String)
      puts \"own #{text}\"
    end
  end
  def show raises JsonError
    Log.info(\"b\")
    ::Log.info(\"a\")
    puts try ::JSON.parse(\"1\", ::Int)
  end
end
try Shop.show
";
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    let stop = common::launch_in(source, &[], &mut std::io::empty(), &mut out, &mut errors);
    assert!(stop.is_none(), "{stop:?}");
    let text = |bytes| String::from_utf8(bytes).unwrap();
    let (out, errors) = (text(out), text(errors));
    assert!(out.contains("own b\n") && out.ends_with("1\n"), "{out}");
    assert!(
        format!("{out}{errors}").contains("[info] a"),
        "{out}{errors}"
    );
}
