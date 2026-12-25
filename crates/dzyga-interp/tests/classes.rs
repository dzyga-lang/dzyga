mod common;

use common::{check, check_dynamic, check_panic, execute};

const COUNTER: &str = "class Counter
  name : String = \"\"
  count : Int = 0
  def increment(by : Int = 1)
    count += by
  end
  def add : Counter
    count += 1
    self
  end
  def later : (() -> Int)
    ->() { count += 1 }
  end
end
";

fn counter(code: &str) -> String {
    format!("{COUNTER}{code}")
}

// Declaring a class

#[test]
fn class_below() {
    check(
        "puts User.new(name: \"Anya\").name\nclass User\n  name : String\nend",
        "Anya\n",
    );
}

// Creating an object

#[test]
fn new_with_defaults() {
    check(
        &counter("c = Counter.new(name: \"Clicks\")\nputs c.name, c.count"),
        "Clicks\n0\n",
    );
    check("class Empty\nend\nputs Empty.new", "Empty()\n");
    check(
        "class A\n  private token : String\n  def show : String\n    token\n  end\nend
puts A.new(token: \"x\").show",
        "x\n",
    );
}

// The order of creation

#[test]
fn own_array_in_each_object() {
    check(
        "class A\n  items : Array(Int) = []\nend
a = A.new\nb = A.new\na.items << 1\nputs a.items, b.items",
        "[1]\n[]\n",
    );
}

#[test]
fn default_uses_a_field_above() {
    check(
        "class Box\n  width : Int\n  height : Int = width * 2\nend\nputs Box.new(width: 3).height",
        "6\n",
    );
    check(
        "class A\n  x : Int\n  f : () -> Int = ->() { x += 1 }\nend
a = A.new(x: 1)\na.f.call\nputs a.x",
        "2\n",
    );
}

#[test]
fn order_of_new() {
    check(
        "def show(text : String) : String
  puts text
  text
end
class A
  a : String
  b : String = show(\"b\")
  c : String
end
A.new(c: show(\"c\"), a: show(\"a\"))",
        "c\na\nb\n",
    );
}

// Methods

#[test]
fn arguments_of_a_method() {
    check(
        &counter("c = Counter.new\nc.increment\nc.increment(by: 4)\nputs c.count"),
        "5\n",
    );
    check(
        "class A
  x : Int
  def f(a : Int, b : Int = a + x, c : Int = b * 2) : Array(Int)
    [a, b, c]
  end
end
a = A.new(x: 10)
puts a.f(1), a.f(1, 2), a.f(c: 5, a: 3), a.f(1, c: 0)",
        "[1, 11, 22]\n[1, 2, 4]\n[3, 13, 5]\n[1, 11, 0]\n",
    );
}

const LIST: &str = "class List
  items : Array(Int)
  def each(&block : Int -> nil)
    try items.each { |n| try block.call(n) }
  end
  def walk(from : Int = 0, to : Int = from + 5, &block : Int -> nil) : String
    for n in from..to
      try block.call(n)
    end
    \"end\"
  end
end
list = List.new(items: [5, 6])
";

#[test]
fn method_with_a_block() {
    check(&format!("{LIST}list.each {{ |n| puts n }}"), "5\n6\n");
    check(
        &format!("{LIST}double = ->(n : Int) {{ puts n * 2 }}\nlist.each(&double)"),
        "10\n12\n",
    );
}

#[test]
fn break_in_a_block_of_a_method() {
    check(
        &format!("{LIST}x = list.each {{ |n| break 7 }}\nputs x"),
        "7\n",
    );
    // Default values are computed before the method body, and the block is the same.
    check_dynamic(
        &format!("{LIST}x = list.walk {{ |n| break n if n == 3 }}\nputs x"),
        "3\n",
    );
    check(
        &format!(
            "{LIST}def find : Int
  list = List.new(items: [])
  list.walk {{ |n| return n * 10 if n == 2 }}
  0
end
puts find, list.walk(4) {{ |n| puts n if n > 8 }}"
        ),
        "9\n20\nend\n",
    );
}

#[test]
fn method_named_like_a_builtin() {
    check(
        "class Door
  def exit : String
    \"door\"
  end
  def go : String
    exit
  end
  def call(x : Int) : Int
    x + 1
  end
  def puts(x : Int) : Int
    x
  end
  def twice : Int
    puts(5) + call(1) + self.call(1)
  end
end
door = Door.new
puts door.exit, door.go, door.call(1), door.twice",
        "door\ndoor\n2\n9\n",
    );
}

#[test]
fn method_sees_constants_and_functions() {
    check(
        "MAX = 5
def answer : Int
  42
end
def title : String
  \"file\"
end
class A
  def title : String
    \"class\"
  end
  def show : Array(Int)
    [MAX, answer]
  end
  def own : String
    title
  end
end
puts A.new.show, A.new.own, title",
        "[5, 42]\nclass\nfile\n",
    );
}

// A wrong method call

#[test]
fn wrong_call_of_a_method() {
    let class = "class User
  name : String = \"\"
  def rename(name : String)
    self.name = name
  end
  def increment(by : Int = 1)
  end
  def each(&block : Int -> nil)
    try block.call(1)
  end
  def any(&block)
  end
end
user = User.new
";
    let cases = [
        ("user.run", "NoMethodError: `User` has no method `run`"),
        (
            "user.increment(step: 4)",
            "CallError: `increment` of class `User` has no parameter `step`",
        ),
        (
            "user.increment(1, by: 4)",
            "CallError: argument `by` is given twice in the call to `increment` of class `User`",
        ),
        (
            "user.increment(1, 2)",
            "CallError: extra argument: `increment` of class `User` expects arguments: 1, got: 2",
        ),
        (
            "user.rename",
            "CallError: missing argument `name` in the call to `rename` of class `User`",
        ),
        ("user.each", "CallError: method `User.each` needs a block"),
        ("user.any", "CallError: method `User.any` needs a block"),
        (
            "user.increment { 1 }",
            "CallError: method `User.increment` does not take a block",
        ),
        (
            "user.each { |a, b| puts a }",
            "CallError: the block for `User.each` must have one parameter, got: 2",
        ),
        (
            "user.to_s(1)",
            "CallError: method `to_s` takes no arguments",
        ),
    ];
    for (code, message) in cases {
        check_panic(&format!("{class}{code}"), code, message);
    }
}

// self

#[test]
fn chain_of_self() {
    check(
        &counter("c = Counter.new\nputs c.add.add == c\nputs c.count"),
        "true\n2\n",
    );
}

#[test]
fn lambda_lives_longer_than_the_method() {
    check(
        &counter("c = Counter.new\nf = c.later\nf.call\nf.call\nputs c.count"),
        "2\n",
    );
}

#[test]
fn self_in_blocks_and_lambdas() {
    check(
        "class A
  x : Int = 0
  def one : Int
    1
  end
  def f : Int
    [1, 2].each { |n| [n].each { |m| self.x += m + one } }
    g = ->() do
      [10].each { |n| x += n + self.one }
      ->() { self }
    end
    g.call.call.x
  end
end
puts A.new.f",
        "16\n",
    );
}

// private methods

const SECRET: &str = "class User
  private def secret : Int
    5
  end
  def both(other : User) : Int
    secret + other.secret
  end
  def in_block(other : User) : Int
    sum = 0
    [1, 2].each { |n| sum += secret + other.secret }
    f = ->() { other.secret }
    sum + f.call
  end
end
user = User.new
";

#[test]
fn private_methods() {
    check(&format!("{SECRET}puts user.both(User.new)"), "10\n");
    check(&format!("{SECRET}puts user.in_block(User.new)"), "25\n");
    let message = "NoMethodError: `secret` is a `private` method of class `User`, it cannot be called from outside";
    check_panic(&format!("{SECRET}user.secret"), "user.secret", message);
    check_panic(
        &format!(
            "{SECRET}class Spy\n  def look(user : User) : Int\n    user.secret\n  end\nend
Spy.new.look(user)"
        ),
        "user.secret",
        message,
    );
}

// An object is passed by reference

#[test]
fn object_is_not_copied() {
    check(
        &counter(
            "clicks = Counter.new\nsame = clicks\nsame.increment\n[clicks].first?.increment\nputs clicks.count",
        ),
        "2\n",
    );
    check(
        "class A\n  writable x : Int = 0\nend
def change(a : A)\n  a.x = 5\nend
a = A.new\nchange(a)\nputs a.x",
        "5\n",
    );
}

// Objects in constants

#[test]
fn object_in_a_constant() {
    let user = "class User\n  name : String\nend\n";
    let message =
        |name: &str| format!("TypeError: constant `{name}` cannot hold an object of class `User`");
    for (name, value) in [
        ("ADMIN", "User.new(name: \"Anya\")"),
        ("USERS", "[User.new(name: \"Anya\")]"),
        ("DEEP", "[1, [User.new(name: \"Anya\")]]"),
    ] {
        let code = format!("{name} = {value}");
        check_panic(&format!("{user}{code}"), &code, &message(name));
    }
    // An array inside itself does not hang the check.
    check("a = [1]\na << a\nA = a\nputs A.size", "2\n");
}

#[test]
fn object_in_a_collection_in_a_constant() {
    let types = "class User
end
struct Card
  owner : User
end
enum Owners
  all(users : Hash(String, User))
end
user = User.new
";
    for value in [
        "{\"a\" => user}",
        "{user => 1}",
        "Set[user]",
        "(user, 1)",
        "{(user, 1) => 2}",
        "{\"a\" => {\"b\" => user}}",
        "{\"a\" => Set[user]}",
        "[{\"a\" => [user]}]",
        "([{1 => user}], 2)",
        "Set[Card.new(owner: user)]",
        "{\"a\" => Card.new(owner: user)}",
        "Owners.all({\"a\" => user})",
    ] {
        let code = format!("USERS = {value}");
        check_panic(
            &format!("{types}{code}"),
            &code,
            "TypeError: constant `USERS` cannot hold an object of class `User`",
        );
    }
}

#[test]
fn collection_without_objects_in_a_constant() {
    check(
        "AGES = {\"Anya\" => 30}\nputs AGES[\"Anya\"] ?? 0
IDS = Set[(1, \"a\"), (2, \"b\")]\nputs IDS",
        "30\nSet[(1, \"a\"), (2, \"b\")]\n",
    );
    // `Hash` inside itself does not hang the check.
    check_dynamic("a = {1 => 1}\na[2] = a\nA = a\nputs A.size", "2\n");
}

// Types in a method signature

const CALC: &str = "class Calc
  def half(x : Float) : Float
    x / 2
  end
  def first(items : Array(Float)) : Float
    items.first!
  end
  def own_first : Float
    self.first([1, 2])
  end
  def own_half : Float
    half(3)
  end
  def run(&block : Int -> Float) : Float
    try block.call(0)
  end
  def apply(change : Int -> Int) : Int
    change.call(1)
  end
  def whole : Float
    3
  end
end
calc = Calc.new
";

#[test]
fn types_of_a_method() {
    for (code, expected) in [
        ("calc.half(3)", "1.5"),
        ("calc.half(x: -3)", "-1.5"),
        ("calc.first([1, 2])", "1.0"),
        ("calc.run { |_| 1 }", "1.0"),
        ("calc.own_first", "1.0"),
        ("calc.own_half", "1.5"),
        ("calc.whole", "3.0"),
    ] {
        check(&format!("{CALC}puts {code}"), &format!("{expected}\n"));
    }
    check_dynamic(&format!("{CALC}n = 3\nputs calc.half(n)"), "1\n");
    check_panic(
        &format!("{CALC}calc.apply(->(a, b) {{ a }})"),
        "change.call(1)",
        "CallError: the lambda expects arguments: 2, got: 1",
    );
}

// Recursion

#[test]
fn endless_recursion() {
    let deep = "RecursionError: recursion is too deep";
    let to_s = "class A\n  def to_s : String\n    \"#{self}\"\n  end\nend\n";
    check_panic(&format!("{to_s}puts A.new"), "\"#{self}\"", deep);
    check_panic(
        "class A\n  email : String = \"\"\n  def email : String\n    self.email\n  end\nend\nA.new.email",
        "self.email",
        deep,
    );
    check_panic(
        "class A\n  def x=(v : Int)\n    self.x = v\n  end\nend\nA.new.x = 1",
        "self.x",
        deep,
    );
    check_panic(
        "class A\n  def f(other : A)\n    other.f(self)\n  end\nend\nA.new.f(A.new)",
        "other.f(self)",
        deep,
    );
    check_panic("class A\n  a : A = A.new\nend\nA.new", "A.new", deep);
}

#[test]
fn mixed_chain_is_released() {
    check(
        "class Node
  writable prev : Node? = nil
  def wrap : (() -> Node)
    ->() { self }
  end
end
node = Node.new
for i in 1..100_000
  n = Node.new
  f = node.wrap
  n.prev = [f, [node]]
  node = n
end
node = nil
puts \"end\"",
        "end\n",
    );
}

// Equality

#[test]
fn equality_of_objects() {
    let user = "class User\n  name : String\nend\nclass Order\nend
a = User.new(name: \"Anya\")\nb = User.new(name: \"Anya\")\nc = a\n";
    check(
        &format!("{user}puts(a == c, a == b, a != b, [a].include?(c), a == nil)"),
        "true\nfalse\ntrue\ntrue\nfalse\n",
    );
    check_panic(
        &format!("{user}a == Order.new"),
        "a == Order.new",
        "TypeError: `==` does not work with `User` and `Order`",
    );
}

// Printing an object

#[test]
fn text_of_an_object() {
    check(
        "class User
  name : String
  age : Int?
  private token : String
  def name : String
    \"getter\"
  end
end
puts User.new(name: \"Anya\", age: nil, token: \"x\")",
        "User(name: \"Anya\", age: nil)\n",
    );
    check(
        "class User\n  name : String\nend\nclass Order\n  owner : User\nend
order = Order.new(owner: User.new(name: \"Anya\"))
puts order, \"#{order}\", order.to_s, [order]",
        &(("Order(owner: User(name: \"Anya\"))\n").repeat(3)
            + "[Order(owner: User(name: \"Anya\"))]\n"),
    );
}

const CLICKS: &str = "class Counter
  name : String
  count : Int
  def to_s : String
    \"#{name}: #{count}\"
  end
  def show : String
    \"#{self}|#{to_s}|#{self.to_s}\"
  end
end
c = Counter.new(name: \"Clicks\", count: 5)
";

#[test]
fn own_to_s() {
    check(
        &format!("{CLICKS}puts c, \"#{{c}}\", c.to_s, [c], [[c, nil], [nil]]"),
        "Clicks: 5\nClicks: 5\nClicks: 5\n[Clicks: 5]\n[[Clicks: 5, nil], [nil]]\n",
    );
    check(
        &format!("{CLICKS}puts c.show"),
        "Clicks: 5|Clicks: 5|Clicks: 5\n",
    );
    check_panic(
        &format!("{CLICKS}panic c"),
        "panic c",
        "PanicError: Clicks: 5",
    );
    check(
        &format!("{CLICKS}class Box\n  item : Counter\nend\nputs Box.new(item: c)"),
        "Box(item: Clicks: 5)\n",
    );
}

#[test]
fn to_s_without_a_method() {
    check(
        "class A\n  x : Int = 1\n  def show : String\n    self.to_s\n  end\nend\nputs A.new.show",
        "A(x: 1)\n",
    );
}

#[test]
fn to_s_changes_what_is_printed() {
    check(
        "class A
  items : Array(A) = []
  def to_s : String
    items << self
    \"A#{items.size}\"
  end
end
a = A.new
a.items << a
puts a.items
puts a.items.size",
        "[A2]\n2\n",
    );
}

#[test]
fn to_s_returns_not_a_string() {
    let class = "class A\n  def to_s : String\n    5\n  end\nend\n";
    let message = "TypeError: `to_s` of class `A` returned `Int`, expected `String`";
    for code in ["puts A.new", "puts [A.new]", "A.new.to_s"] {
        check_panic(&format!("{class}{code}"), code, message);
    }
}

#[test]
fn puts_prints_before_the_next_text() {
    let source = "class A\n  def to_s : String\n    panic \"no\"\n  end\nend\nputs 1, A.new";
    let (out, panic) = execute(source);
    assert_eq!(out, "1\n");
    assert_eq!(panic, Some(("panic \"no\"", "PanicError: no".to_string())));
}

#[test]
fn objects_that_hold_each_other() {
    let user = "class User\n  writable friend : User? = nil\nend
a = User.new\nb = User.new\na.friend = b\nb.friend = a\n";
    check(
        &format!("{user}puts a"),
        "User(friend: User(friend: User(...)))\n",
    );
    check_dynamic(
        &format!("{user}a.friend = [a]\nputs a"),
        "User(friend: [User(...)])\n",
    );
    check(
        "class User\n  name : String\nend\na = User.new(name: \"Anya\")\nputs [a, a]",
        "[User(name: \"Anya\"), User(name: \"Anya\")]\n",
    );
}

const PAIR: &str = "class A
  name : String = \"a\"
  writable b : B? = nil
  writable all : Array(B) = []
end
class B
  writable a : A? = nil
  def to_s : String
    \"B<#{a}>\"
  end
end
a = A.new
b = B.new
a.b = b
b.a = a
";

#[test]
fn circle_through_own_to_s() {
    let inner = "B<A(...)>";
    let shown = format!("A(name: \"a\", b: {inner}, all: [])");
    check(&format!("{PAIR}puts a"), &format!("{shown}\n"));
    // The marks are gone after the first time.
    check(
        &format!("{PAIR}puts a\nputs [a]\nputs \"#{{a}}\""),
        &format!("{shown}\n[{shown}]\n{shown}\n"),
    );
    check(&format!("{PAIR}puts b"), &format!("B<{}>\n", shown));
    // One object in several places.
    check(
        &format!("{PAIR}a.all = [b, b]\nputs a"),
        &format!("A(name: \"a\", b: {inner}, all: [{inner}, {inner}])\n"),
    );
}

#[test]
fn circle_through_super_to_s() {
    check(
        "class P\n  writable b : B? = nil\nend\nclass A < P\n  def to_s : String\n    \"<#{super}>\"\n  end\nend
class B\n  writable a : A? = nil\n  def to_s : String\n    \"B#{a}\"\n  end\nend
a = A.new\nb = B.new\na.b = b\nb.a = a\nputs a",
        "<A(b: B<A(...)>)>\n",
    );
}

#[test]
fn error_in_to_s_inside_a_circle() {
    // The object is shown in full again after the error.
    check(
        "error Bad\nend
class A\n  writable b : B? = nil\nend
class B\n  writable ok : Bool = false\n  def to_s : String\n    raise Bad.new if !ok\n    \"B\"\n  end\nend
a = A.new\nb = B.new\na.b = b
begin\n  puts a\nrescue Bad\n  puts \"failed\"\nend
b.ok = true\nputs a",
        "failed\nA(b: B)\n",
    );
}

#[test]
fn too_long_chain_is_not_printed() {
    let chain = "class Node\n  prev : Node?\nend
node = Node.new(prev: nil)\nfor _ in 1..1000\n  node = Node.new(prev: node)\nend\n";
    check_panic(
        &format!("{chain}puts node"),
        "puts node",
        "RecursionError: objects nested too deep",
    );
}

// `private` on a separate line

#[test]
fn private_line() {
    let user = "class User
  name : String = \"Anya\"
  def show : String
    \"#{name} #{secret} #{token} #{count}\"
  end
  private
  token : String
  count : Int = 0
  def secret : Int
    5
  end
end
user = User.new(token: \"x\")
";
    check(
        &format!("{user}puts user.show, user.name"),
        "Anya 5 x 0\nAnya\n",
    );
    for (code, message) in [
        ("user.secret", "`secret` is a `private` method"),
        ("user.count", "`count` is a `private` field"),
        ("user.token", "`token` is a `private` field"),
    ] {
        let source = format!("{user}puts {code}");
        let (_, stop) = execute(&source);
        let (place, text) = stop.unwrap();
        assert_eq!(place, code);
        assert!(
            text.starts_with(&format!("NoMethodError: {message}")),
            "{text}"
        );
    }
}

#[test]
fn private_line_in_a_struct() {
    let point = "struct Point
  x : Int
  def sum : Int
    x + code
  end
  private
  code : Int = 1
end
p = Point.new(x: 2)
";
    check(&format!("{point}puts p.sum"), "3\n");
    let source = format!("{point}puts p.code");
    let (place, text) = execute(&source).1.unwrap();
    assert_eq!(place, "p.code");
    assert!(text.contains("`code` is a `private` field"), "{text}");
}

#[test]
fn private_line_does_not_touch_the_rest() {
    check(
        "class Order
  def total : Int
    MAX
  end
  private
  MAX = 5
  class Item
    price : Int = 3
  end
  def self.guest : Int
    7
  end
end
puts Order::MAX, Order::Item.new.price, Order.guest, Order.new.total",
        "5\n3\n7\n5\n",
    );
}
