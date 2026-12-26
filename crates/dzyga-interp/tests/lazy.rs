mod common;

use common::{check, check_dynamic, check_panic, execute};

/// `total` is 60 and says when it is being computed.
const ORDER: &str = "class Order
  prices : Array(Int) = [10, 20, 30]
  lazy total : Int = sum
  def sum : Int
    puts \"counting\"
    prices.sum
  end
  def inside : Int
    total + self.total
  end
  def set
    total = 5
  end
  def add
    total += 1
  end
  def push(price : Int)
    prices << price
  end
end
order = Order.new
";

#[track_caller]
fn check_order(code: &str, expected: &str) {
    check(&format!("{ORDER}{code}"), expected);
}

// When `lazy` is computed

#[test]
fn computed_once() {
    // Two reads
    check_order("puts order.total\nputs order.total", "counting\n60\n60\n");
    // A read inside the class
    check_order("puts order.inside\nputs order.total", "counting\n120\n60\n");
    // A read in the middle of an expression does not repeat what has already run.
    check_order(
        "def one : Int\n  puts \"one\"\n  1\nend\nputs one + order.total + one",
        "one\ncounting\none\n62\n",
    );
    // The data has changed
    check_order(
        "puts order.total\norder.push(5)\nputs order.total",
        "counting\n60\n60\n",
    );
}

#[test]
fn not_read() {
    check(
        "class A\n  name : String = \"a\"\n  lazy total : Int = 1 / 0\nend\nputs A.new.name",
        "a\n",
    );
}

#[test]
fn remembers_nil_and_false() {
    check(
        "class A
  lazy city : String? = say(\"city\", nil)
  lazy ready : Bool = say(\"ready\", false)
end
def say(text : String, value : Bool?) : Bool?
  puts text
  value
end
a = A.new
p = [a.city, a.city, a.ready, a.ready]
puts p",
        "city\nready\n[nil, nil, false, false]\n",
    );
}

#[test]
fn every_object_has_its_own() {
    check(
        "class A\n  lazy items : Array(Int) = []\nend
a = A.new
b = A.new
a.items << 1
puts a.items, b.items",
        "[1]\n[]\n",
    );
}

#[test]
fn method_name_and_bang() {
    let class = "class Order
  n : Int
  lazy total : Int = n * 2
  lazy city : String? = nil
end
orders = [Order.new(n: 1), Order.new(n: 2)]
";
    check(&format!("{class}puts orders.map(&:total)"), "[2, 4]\n");
    let bag = "class Bag\n  lazy items : Array(Int) = []\nend\nbag = Bag.new\nbag.items.first!";
    check_panic(
        bag,
        "bag.items.first!",
        "EmptyError: `first!` needs at least one element, and there are none",
    );
    check_panic(
        &format!("{class}orders[0].city!"),
        "orders[0].city!",
        "NoMethodError: `Order` has no method `city!`, `!` does not come by itself: write \
         `city ?? panic(\"...\")`, and an error from `raises` goes further without it",
    );
}

#[test]
fn read_with_empty_splat_and_safe_dot() {
    check_order("puts order?.total", "counting\n60\n");
    check_dynamic(&format!("{ORDER}puts order.total(*[])"), "counting\n60\n");
}

// What is visible in the expression of a `lazy`

#[test]
fn fields_and_methods_below() {
    check(
        "class A
  lazy label : String = \"#{self.title}: #{size}\"
  size : Int
  def title : String
    \"size\"
  end
end
puts A.new(size: 3).label",
        "size: 3\n",
    );
}

#[test]
fn another_lazy() {
    check(
        "class A
  lazy tax : Int = say(\"tax\", total / 5)
  lazy total : Int = say(\"sum\", 60)
  def say(text : String, n : Int) : Int
    puts text
    n
  end
end
a = A.new
puts a.tax, a.total, a.tax",
        "sum\ntax\n12\n60\n12\n",
    );
}

#[test]
fn written_type() {
    check(
        "enum Status
  ok
  bad
end
class A
  lazy rate : Float = 2
  lazy status : Status = :ok
end
a = A.new
puts a.rate, a.status == Status.ok, a.status",
        "2.0\ntrue\nok\n",
    );
}

#[test]
fn blocks_and_lambdas_in_the_value() {
    check(
        "class A
  prices : Array(Int) = [1, 2, 3]
  lazy big : Int = prices.select { |n| n >= limit }.map { |n| n * limit }.sum
  lazy limit : Int = 2
  lazy first : Int? = (1..).each { |n| break n if n > 1 }
  lazy later : () -> Int = ->() { big }
end
a = A.new
puts a.later.call, a.big, a.first",
        "10\n10\n2\n",
    );
}

// `lazy` on creation

#[test]
fn setter_during_new() {
    let class = |fields: &str| {
        format!(
            "class A
  {fields}
  lazy label : String = \"#{{name}}\"
  def email=(value : String)
    email = \"#{{label}} #{{value}}\"
  end
end
a = A.new(name: \"Anya\", email: \"x\")
puts a.email"
        )
    };
    check_panic(
        &class("email : String\n  name : String"),
        "name",
        "NoValueError: field `name` of class `A` has no value yet",
    );
    check(&class("name : String\n  email : String"), "Anya x\n");
}

// Writing to a `lazy`

#[test]
fn write_from_outside() {
    let message = "NoMethodError: field `total` of class `Order` cannot be changed from outside: it is `lazy`";
    let source = format!("{ORDER}order.total = 5");
    assert_eq!(
        execute(&source),
        (String::new(), Some(("order.total", message.to_string())))
    );
    check_panic(&format!("{ORDER}order.total += 5"), "order.total", message);
}

#[test]
fn write_before_reading() {
    check_order("order.set\nputs order.total", "5\n");
    check(
        "class A
  lazy total : Int = 1 / 0
  def copy(other : A)
    other.total = 7
  end
end
a = A.new
A.new.copy(a)
puts a.total",
        "7\n",
    );
}

#[test]
fn compound_write() {
    check_order("order.add\nputs order.total", "counting\n61\n");
    // With `??=` the computed value stays.
    check(
        "class A
  lazy a : Int? = nil
  lazy b : Int? = 1
  def f
    a ??= 5
    self.b ??= 5
  end
end
x = A.new
x.f
puts x.a, x.b",
        "5\n1\n",
    );
}

#[test]
fn structure_in_a_lazy_field() {
    let source = "struct Point
  x : Int
  y : Int
end
class Order
  lazy position : Point = Point.new(x: 1, y: 2)
  def move
    position.x = 5
  end
end
class Gift < Order
  def shift
    self.position.x = 6
  end
end
order = Order.new
order.move
puts order.position
gift = Gift.new
gift.shift
puts gift.position
order.position.x = 7";
    let message = "ReadOnlyError: field `x` of struct `Point` cannot be changed: the struct is in field \
                   `position` of class `Order`, and the field is `lazy`";
    assert_eq!(
        execute(source),
        (
            "Point(x: 5, y: 2)\nPoint(x: 6, y: 2)\n".into(),
            Some(("order.position.x", message.into()))
        )
    );
}

// «`private lazy`»

#[test]
fn private_lazy() {
    for class in [
        "class Order\n  private lazy total : Int = 1 / 0\nend\n",
        "class Order\n  private\n  lazy total : Int = 1 / 0\nend\n",
    ] {
        check_panic(
            &format!("{class}Order.new.total"),
            "Order.new.total",
            "NoMethodError: `total` is a `private` field of class `Order`, it is not visible from outside",
        );
    }
    check(
        "class Order
  def show : Int
    total
  end
  private
  lazy total : Int = 5
end
puts Order.new.show",
        "5\n",
    );
}

// A getter for a `lazy`

#[test]
fn getter() {
    check(
        "class Order
  lazy total : Int = 5
  def total : Int
    total * 2
  end
end
order = Order.new
puts order.total, order.total",
        "10\n10\n",
    );
    check(
        "class Order
  lazy total : Int = 5
end
class Gift < Order
  def total : Int
    super + 1
  end
end
puts Gift.new.total, Order.new.total",
        "6\n5\n",
    );
}

// `lazy` and a subclass

#[test]
fn field_of_the_parent() {
    let gift = "class Gift < Order\nend\nputs Gift.new(prices: [1, 2]).total";
    check_order(gift, "counting\n3\n");
}

#[test]
fn another_value_in_an_heir() {
    check(
        "class Order
  lazy total : Int = 1 / 0
  def show : Int
    total
  end
  def show_self : Int
    self.total
  end
end
class Gift < Order
  lazy total : Int = 0
end
class Big < Gift
end
puts Gift.new.show, Gift.new.show_self, Gift.new.total, Big.new.show",
        "0\n0\n0\n0\n",
    );
}

#[test]
fn write_from_an_heir() {
    check_order(
        "class Gift < Order\n  def f
    self.total = 5
  end\nend\ngift = Gift.new\ngift.f\nputs gift.total",
        "5\n",
    );
}

// The expression calls itself

#[test]
fn reads_itself() {
    let message = |name: &str| {
        format!(
            "NoValueError: field `{name}` of class `Order` is still being computed, but its expression reads the \
             same field again"
        )
    };
    check_panic(
        "class Order\n  lazy total : Int = total + 1\nend\nOrder.new.total",
        "total",
        &message("total"),
    );
    let circle = "class Order\n  lazy a : Int = b\n  lazy b : Int = a\nend\nOrder.new.a";
    check_panic(circle, "a", &message("a"));
}

/// What is written during the computation can be read, but the result of the expression stays.
#[test]
fn written_while_computing() {
    check(
        "class Order
  lazy total : Int = begin
    total = 5
    puts total
    total + 1
  end
end
order = Order.new
puts order.total, order.total",
        "5\n6\n6\n",
    );
}

const NODE: &str = "class Node
  tail : Node?
  lazy depth : Int = (tail?.depth ?? 0) + 1
end
";

#[test]
fn same_field_of_another_object() {
    check(
        &format!(
            "{NODE}node = Node.new(tail: Node.new(tail: Node.new(tail: nil)))\nputs node.depth"
        ),
        "3\n",
    );
}

// Interrupted computation

const FIND: &str = "error NotFound
  id : Int
  message : String = \"no #{id}\"
end
def find(id : Int) : String raises NotFound
  raise NotFound.new(id: id)
end
";

#[test]
fn error_from_the_value() {
    let source = format!(
        "{FIND}class A
  lazy user : String = find(7)
end
begin
  A.new.user
rescue NotFound
  puts \"caught\"
finally
  puts \"end\"
end"
    );
    let message = "PanicError: `lazy` field `user` of class `A` raised error `NotFound: no 7`. \
                   Catch it in the expression itself or make the field a method";
    let place = "raise NotFound.new(id: id)";
    assert_eq!(
        execute(&source),
        ("end\n".into(), Some((place, message.into())))
    );
    // `rescue Error` outside gets it with the new name.
    let source = format!(
        "{FIND}class A
  lazy user : String = find(7)
end
puts (A.new.user rescue \"guest\")"
    );
    assert_eq!(execute(&source), ("guest\n".into(), None));
}

#[test]
fn error_caught_inside() {
    check(
        &format!(
            "{FIND}class A
  lazy user : String = find(7) rescue \"guest\"
end
a = A.new
puts a.user, a.user"
        ),
        "guest\nguest\n",
    );
}

#[test]
fn read_again_in_finally() {
    let class = "class Order
  tries : Array(Int) = []
  lazy total : Int = count
  def count : Int
    tries << 1
    panic(\"first\") if tries.size == 1
    5
  end
end
order = Order.new
";
    let source = format!("{class}begin\n  order.total\nfinally\n  puts order.total\nend");
    let (out, panic) = execute(&source);
    assert_eq!(out, "5\n");
    assert_eq!(panic.unwrap().1, "PanicError: first");
}

/// An error also clears the "being computed" state, and `finally` inside the expression runs.
#[test]
fn read_again_after_an_error() {
    let source = format!(
        "{FIND}class Order
  tries : Array(Int) = []
  lazy total : String = begin
    tries << 1
    if tries.size == 1
      find(1)
    else
      \"second\"
    end
  finally
    puts \"inside\"
  end
end
order = Order.new
begin
  order.total
finally
  puts order.total
end"
    );
    let (out, panic) = execute(&source);
    assert_eq!(out, "inside\ninside\nsecond\n");
    assert!(panic.unwrap().1.contains("NotFound"));
}

/// When the call of the expression did not fit on the stack, the field stays empty too.
#[test]
fn too_deep_read_leaves_the_field_empty() {
    let source = format!(
        "{NODE}node = Node.new(tail: nil)
last = node
for _ in 1..20_000
  node = Node.new(tail: node)
end
begin
  node.depth
finally
  puts last.depth
  middle = node
  for _ in 1..15_000
    middle = middle.tail ?? node
  end
  puts middle.depth
end"
    );
    let (out, panic) = execute(&source);
    assert_eq!(out, "1\n5001\n");
    assert_eq!(panic.unwrap().1, "RecursionError: recursion is too deep");
}

// A `lazy` field in the output of an object

#[test]
fn text_of_an_object() {
    check(
        "class Order
  price : Int
  lazy total : Int = price * 2
end
order = Order.new(price: 5)
puts order, order
order.total
puts order, [order]",
        "Order(price: 5)\nOrder(price: 5)\nOrder(price: 5, total: 10)\n[Order(price: 5, total: 10)]\n",
    );
    // The first field is not computed yet: there is no extra comma.
    check(
        "class A\n  lazy a : Int = 1\n  b : Int = 2\nend\nputs A.new",
        "A(b: 2)\n",
    );
    // Output during the computation.
    check(
        "class A\n  lazy a : String = \"<#{self}>\"\nend\nputs A.new.a",
        "<A()>\n",
    );
}

// Comparison and keys with `lazy`

#[test]
fn key_and_equality() {
    check_order(
        "set = Set[order]
puts order == order, order == Order.new, set.include?(order)
puts order.total
puts set.include?(order), order == order",
        "true\nfalse\ntrue\ncounting\n60\ntrue\ntrue\n",
    );
}

#[test]
fn written_before_a_panic() {
    let source = "class A
  tries : Array(Int) = []
  lazy v : Int = count
  def count : Int
    tries << 1
    v = 7
    panic(\"first\")
  end
end
a = A.new
begin
  a.v
finally
  puts a.v, a.tries.size
end";
    let (out, panic) = execute(source);
    assert_eq!(out, "7\n1\n");
    assert_eq!(panic.unwrap().1, "PanicError: first");
}
