//! Programs with types in parentheses and `forall`.

mod common;

use common::{check, check_dynamic};
use dzyga_ir::lower;
use dzyga_syntax::parse;

/// The program has no errors of types, so it runs as it is.
#[track_caller]
fn typed(source: &str, expected: &str) {
    let lowered = lower(&parse(source).unwrap());
    assert_eq!(lowered.type_errors, [], "{source}");
    common::check(source, expected);
}

#[test]
fn an_integer_becomes_a_float_in_a_class_with_types() {
    typed(
        "class Stack(T)
  items : Array(T) = []
  def push(item : T)
    items << item
  end
  def top : T?
    items.last
  end
end
prices = Stack(Float).new
prices.push(1)
puts prices.top!",
        "1.0\n",
    );
}

#[test]
fn an_object_does_not_show_its_types() {
    typed(
        "class Box(T)\n  value : T\nend\nputs Box(Int).new(value: 1)",
        "Box(value: 1)\n",
    );
}

#[test]
fn a_dynamic_file_needs_no_types() {
    check_dynamic(
        "class Stack(T)
  items : Array(T) = []
end
a = Stack.new
a.items << \"a\"
b = Stack(Int).new
b.items << \"a\"
puts a, b",
        "Stack(items: [\"a\"])\nStack(items: [\"a\"])\n",
    );
}

#[test]
fn operators_and_methods_of_a_class() {
    typed(
        r##"class Stack(T)
  private items : Array(T) = []
  def push(item : T) : Stack(T)
    items << item
    self
  end
  def top : T?
    items.last
  end
  def each(&block : T -> nil)
    try items.each { |item| try block.call(item) }
  end
  def ==(other : Stack(T)) : Bool
    top == other.top
  end
  def hash : Int
    1
  end
  def twice(x : T, n : Int) : Array(T)
    [x, x]
  end
  def +(other : Stack(T)) : Stack(T)
    result = Stack(T).new
    each { |x| result.push(x) }
    other.each { |x| result.push(x) }
    result
  end
  def [](i : Int) : T?
    items[i]
  end
  def []=(i : Int, x : T)
    items[i] = x
  end
end
class Loud(T) < Stack(T)
  lazy size : Int = 3
  def push(item : T) : Stack(T)
    puts "push #{item}"
    super
  end
end
struct Range2(T)
  from : T
  to : T
end
prices = Stack(Float).new
prices.push(1).push(2)
puts prices.top!
prices[0] = 5
puts prices[0]
loud = Loud(Float).new
loud.push(3)
puts loud.top
puts (prices + loud).top
puts prices == loud
puts prices
r = Range2(Float).new(from: 1, to: 2)
r.from = 7
puts r
r2 = r.with(to: 9)
puts r2
puts [r, r2]
loud.each { |x| puts x + 1 }
def first(*items : T) : T? forall T
  items.first
end
puts first(1, 2.5)
puts first(*[1, 2]) ?? 0
def swap(pair : (A, B)) : (B, A) forall A, B
  a, b = pair
  (b, a)
end
puts swap((1, "a"))
def group(items : Array(T), &key : T -> K) : Hash(K, Array(T)) forall T, K
  result : Hash(K, Array(T)) = {}
  try items.each do |item|
    k = try key.call(item)
    list = result[k] ?? []
    list << item
    result[k] = list
  end
  result
end
puts group([1, 2, 3]) { |n| n % 2 }
def maybe(x : T?, other : T) : T forall T
  x ?? other
end
puts maybe(nil, 3)
puts maybe(2.5, 3)
def compose(f : A -> B, g : B -> C) : (A -> C) forall A, B, C
  ->(x : A) { g.call(f.call(x)) }
end
h = compose(->(x : Int) { x + 1 }, ->(x : Int) { "n#{x}" })
puts h.call(1)
"##,
        r##"2.0
5.0
push 3.0
3.0
3.0
false
Stack()
Range2(from: 7.0, to: 2.0)
Range2(from: 7.0, to: 9.0)
[Range2(from: 7.0, to: 2.0), Range2(from: 7.0, to: 9.0)]
4.0
1.0
1
("a", 1)
{1 => [1, 3], 0 => [2]}
3
2.5
n2
"##,
    );
}

#[test]
fn enums_lists_and_modules() {
    typed(
        r##"enum Result(T, E)
  ok(value : T)
  bad(error : E)
  empty
end
def div(a : Int, b : Int) : Result(Int, String)
  return :empty if a == 0
  return Result(Int, String).bad("zero") if b == 0
  Result(Int, String).ok(a / b)
end
def map(r : Result(T, E), &f : T -> U) : Result(U, E) forall T, U, E
  case r
  in :ok(value) then Result(U, E).ok(try f.call(value))
  in :bad(error) then Result(U, E).bad(error)
  in :empty then Result(U, E).empty
  end
end
puts div(4, 2)
puts map(div(4, 2)) { |n| n * 1.5 }
puts map(div(4, 0)) { |n| n * 1.5 }
puts div(0, 1) == :empty
x : Result(Float, String) = :empty
puts x
class Node(T)
  value : T
  writable more : Node(T)?
  def length : Int
    1 + (more?.length ?? 0)
  end
end
class List(T)
  private head : Node(T)? = nil
  def add(x : T)
    head = Node(T).new(value: x, more: head)
  end
  def map(&block : T -> U) : List(U) forall U
    result = List(U).new
    node = head
    while node != nil
      result.add(try block.call(node.value))
      node = node.more
    end
    result
  end
  def reduce(start : A, &block : (A, T) -> A) : A forall A
    acc = start
    node = head
    while node != nil
      acc = try block.call(acc, node.value)
      node = node.more
    end
    acc
  end
  def self.of(*items : T) : List(T)
    list = List(T).new
    items.each { |x| list.add(x) }
    list
  end
end
l = List(Int).of(1, 2, 3)
puts l.reduce(0) { |a, b| a + b }
puts l.reduce("") { |a, b| "#{a}#{b}" }
puts l.map { |v| v * 0.5 }.reduce(0.0) { |a, b| a + b }
puts l.map { |v| v.to_s }.map { |s| s.size }.reduce(1) { |a, b| a + b }
class Cache(K, V)
  private data : Hash(K, V) = {}
  def fetch(key : K, &make : () -> V) : V
    known = data[key]
    return known if known != nil
    value = try make.call
    data[key] = value
    value
  end
end
c = Cache(String, Float).new
puts c.fetch("a") { 3 }
puts c.fetch("a") { 4 }
def id(x : T) : T forall T
  x
end
puts id(id(3)) + 1
puts id([1, 2]).size
puts id(nil) ?? 1
puts id(:ok)
f = ->(z : Int) { id(z) + 1 }
puts f.call(2)
CONST : Result(Int, Int) = Result(Int, Int).ok(4)
puts CONST
module Shop
  class Shelf(T)
    items : Array(T) = []
  end
  def make(x : T) : Shelf(T) forall T
    Shelf(T).new(items: [x])
  end
end
puts Shop.make(1).items.size
s : Shop::Shelf(Int) = Shop::Shelf(Int).new
puts s
"##,
        r##"ok(value: 2)
ok(value: 3.0)
bad(error: "zero")
true
empty
6
321
3.0
4
3.0
3.0
4
2
1
ok
3
ok(value: 4)
1
Shop::Shelf(items: [])
"##,
    );
}

#[test]
fn trees_blocks_and_errors() {
    typed(
        r##"class Animal
end
class Dog < Animal
end
class Tree(K, V)
  private left : Tree(K, V)? = nil
  private right : Tree(K, V)? = nil
  key : K
  value : V
  def insert(k : K, v : V, &less : (K, K) -> Bool)
    if try less.call(k, key)
      node = left
      if node != nil
        try node.insert(k, v, &less)
      else
        left = Tree(K, V).new(key: k, value: v)
      end
    else
      other = right
      if other != nil
        try other.insert(k, v, &less)
      else
        right = Tree(K, V).new(key: k, value: v)
      end
    end
  end
  def each(&block : (K, V) -> nil)
    try left?.each(&block)
    try block.call(key, value)
    try right?.each(&block)
  end
end
t = Tree(Int, String).new(key: 5, value: "five")
t.insert(3, "three") { |a, b| a < b }
t.insert(8, "eight") { |a, b| a < b }
t.each { |k, v| puts "#{k} #{v}" }
def zip(a : Array(A), b : Array(B)) : Array((A, B)) forall A, B
  result : Array((A, B)) = []
  for i in 0...a.size
    x = a[i]
    break if x == nil
    y = b[i]
    break if y == nil
    result << (x, y)
  end
  result
end
puts zip([1, 2], ["a", "b"])
def count(items : Array(T)) : Hash(T, Int) forall T
  h : Hash(T, Int) = {}
  items.each { |x| h[x] = (h[x] ?? 0) + 1 }
  h
end
puts count(["a", "b", "a"])
def pack(x : T) : (T, T) forall T
  (x, x)
end
a, b = pack(2)
puts a + b
error Bad
  value : Int
end
def attempt(&f : () -> T) : T? forall T
  try f.call
rescue Error
  nil
end
puts attempt { 3 } ?? 0
def risky(n : Int) : Int raises Bad
  raise Bad.new(value: n) if n > 1
  n
end
puts try attempt { try risky(5) } ?? 7
"##,
        r##"3 three
5 five
8 eight
[(1, "a"), (2, "b")]
{"a" => 2, "b" => 1}
4
3
7
"##,
    );
}

#[test]
fn integers_become_floats_everywhere() {
    typed(
        r##"enum Option(T)
  none
  some(value : T)
end
class Stack(T)
  items : Array(T) = []
  def push(item : T) : Stack(T)
    items << item
    self
  end
  def all(*more : T) : Int
    more.each { |x| items << x }
    items.size
  end
  def fill(x : T, y : T = x)
    items << x << y
  end
end
class Prices < Stack(Float)
  def one
    push(1)
    items << 2
    self.push(3)
  end
  def push(item : Float) : Stack(Float)
    super(4)
    super
  end
end
class Box(T)
  writable value : T
  writable other : T? = nil
  def set=(x : T)
    value = x
  end
end
puts Option(Float).some(1)
o : Option(Float) = Option(Float).some(1)
puts o
def show(o : Option(Float))
  puts o
end
show(Option(Float).some(2))
p = Prices.new
p.one
puts p
s = Stack(Float).new
puts s.all(1, 2)
puts s.all(*[1.5])
s.fill(3)
s.fill(3, y: 4)
puts s
s.items << 9
s.items[0] = 8
puts s.items
b = Box(Float).new(value: 1)
b.value += 1
b.other ??= 1
puts b
b.other = 5
b.set = 6
puts b
def id(x : T) : T forall T
  x
end
x : Float = id(1.0)
puts x
def wrap(x : T) : Array(T) forall T
  [x]
end
z : Array(Float) = wrap(1.0)
puts z
def both(a : T, b : T?) : Array(T?) forall T
  [a, b]
end
puts both(1, 2.5)
puts both(1.5, nil)
class Fn(T)
  f : (T) -> T
  def call_it(x : T) : T
    f.call(x)
  end
end
g = Fn(Float).new(f: ->(v) { v + 1 })
puts g.call_it(3)
puts g.f.call(4)
n = Stack(Stack(Float)).new
n.push(Stack(Float).new(items: [1, 2]))
puts n
h = Stack(Hash(String, Float)).new
h.push({"a" => 1})
puts h
k = Stack((Int, Float)).new
k.push((1, 2))
puts k
q = Stack(Float?).new
q.push(1).push(nil)
puts q
w : Float = Stack(Float).new.items.last ?? 1
puts w
"##,
        r##"some(value: 1.0)
some(value: 1.0)
some(value: 2.0)
Prices(items: [4.0, 1.0, 2.0, 4.0, 3.0])
2
3
Stack(items: [1.0, 2.0, 1.5, 3.0, 3.0, 3.0, 4.0])
[8.0, 2.0, 1.5, 3.0, 3.0, 3.0, 4.0, 9.0]
Box(value: 2.0, other: 1.0)
Box(value: 6.0, other: 5.0)
1.0
[1.0]
[1.0, 2.5]
[1.5, nil]
4.0
5.0
Stack(items: [Stack(items: [1.0, 2.0])])
Stack(items: [{"a" => 1.0}])
Stack(items: [(1, 2.0)])
Stack(items: [1.0, nil])
1.0
"##,
    );
}

/// Every next type is bigger than the one before, and it never ends.
#[test]
fn a_type_that_grows_does_not_hang() {
    typed(
        "class Node(T)
  value : T
  seen : Set(T) = Set[]
  counts : Hash(T, Int) = {}
  more : Node((T, T))? = nil
  def grow : Node((T, T))
    Node((T, T)).new(value: (value, value))
  end
end
n = Node(Int).new(value: 1)
puts n
puts n == n
puts n.grow.grow.value",
        "Node(value: 1, seen: Set[], counts: {}, more: nil)\ntrue\n((1, 1), (1, 1))\n",
    );
    typed(
        "def f(x : T, n : Int) : Int forall T
  s : Set(T) = Set[x]
  return s.size if n == 0
  f((x, x), n - 1)
end
puts f(1, 3)",
        "1\n",
    );
    typed(
        "enum E(T)
  one(value : T)
  more(value : E((T, T)))
end
def f(e : E(Int)) : Int
  in :one(v)         then v
  in :more(:one(_))  then 2
  in :more(:more(_)) then 3
end
puts f(E(Int).one(4))",
        "4\n",
    );
}

/// The value by default is computed with the same `T` as the call.
#[test]
fn types_in_values_by_default() {
    let source = "struct Box(T)
  v : T
  def self.make(x : T, z : Box(T) = Box(T).new(v: x)) : T
    z.v
  end
end
def dflt(x : T, z : Box(T) = Box(T).new(v: x)) : T forall T
  z.v
end
def two(x : T, a : Array(T) = [x], b : Array(T) = a) : Array(T) forall T
  b
end
puts dflt(1), Box(Int).make(2), two(1.5), dflt(\"a\")
";
    check(source, "1\n2\n[1.5]\na\n");
}

/// Only the place tells what `T` is, and there is a contract.
#[test]
fn type_from_the_place_with_a_contract() {
    let source = "def none(n : Int) : Array(T) forall T
  requires n >= 0
  ensures result.size == 0
  []
end
x : Array(Float) = none(1)
x << 2
puts x
";
    check(source, "[2.0]\n");
}
