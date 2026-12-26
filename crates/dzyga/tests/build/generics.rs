//! `forall` and types with parameters.

use super::*;

const POINT: &str = "\
struct Point
  x : Int
  y : Int = 0
  def move(by : Int)
    x += by
  end
end
";

const BOX: &str = "\
struct Box(T)
  value : T
  def get : T
    value
  end
  def put(other : T)
    value = other
  end
end
";

/// A struct where `==` prints.
const LOUD: &str = "\
struct Loud
  n : Int
  def ==(other : Loud) : Bool
    puts \"loud\"
    n == other.n
  end
  def hash : Int
    n
  end
end
";

#[test]
fn everything_together() {
    let source = format!(
        "{POINT}{BOX}{}",
        "\
decorator loud
  around do |call|
    puts \"before\"
    call.run
  end
end
struct Pair(A, B)
  left : A
  right : B
  def self.of(left : A, right : B) : Pair(A, B)
    Pair(A, B).new(left: left, right: right)
  end
  def swap : Pair(B, A)
    Pair(B, A).new(left: right, right: left)
  end
  def with_left(other : C) : Pair(C, B) forall C
    Pair(C, B).new(left: other, right: right)
  end
  def +(other : Pair(A, B)) : Pair(A, B)
    Pair(A, B).new(left: left, right: other.right)
  end
end
extend Box
  def twice(times : Int = 2) : Int
    times * 2
  end
end
def first_of(a : T, b : T = a) : T forall T
  requires a == a
  ensures result == a
  a
end
@loud
def id(x : T) : T forall T
  x
end
p = Point.new(x: 1)
puts first_of(3), first_of(1.5, 2.5), first_of(true), first_of(p)
puts id(3), id(1.5), id(false), id(p)
pair = Pair(Int, Float).of(1, 2.5)
puts pair, pair.swap, pair.swap.left, pair + Pair(Int, Float).of(7, 8.5)
puts pair.with_left(true), pair.with_left(p), pair.with_left(3)
puts pair == pair, pair.swap == pair.swap
box = Box(Bool).new(value: true)
box.put(false)
puts box.get, box.twice, box.twice(5)
nested = Box(Box(Int)).new(value: Box(Int).new(value: 4))
puts nested, nested.get.get
"
    );
    let output = same_done("generics_all", &source);
    assert!(output.starts_with("3\n1.5\ntrue\nPoint(x: 1, y: 0)\nbefore\n"));
}

#[test]
fn one_function_for_a_set_of_types() {
    let source = "def first_of(a : T, b : T) : T forall T\n  puts b\n  a\nend\n\
                  puts first_of(3, 5), first_of(4, 6), first_of(1.5, 2.5)\n";
    let folder = save("generics_two", source);
    // `sed` keeps a copy of the code for the test.
    let copy = folder.with_extension("ll");
    let sed = format!("w {}", copy.display());
    assert_eq!(changed(&folder, &sed, ""), done(""));
    let code = fs::read_to_string(copy).unwrap();
    let made = code.lines().filter(|line| line.starts_with("define "));
    let with_two = |kind: &str| {
        let params = format!("{kind} %");
        let lines = made
            .clone()
            .filter(|line| line.matches(&params).count() == 2);
        lines.count()
    };
    assert_eq!((with_two("i64"), with_two("double")), (1, 1), "{code}");
}

#[test]
fn generic_without_calls() {
    let source = format!(
        "{BOX}{}",
        "def f(x : T) : String forall T\n  all = {1 => 2}\n  \"a\"\nend\n\
         struct Named(T)\n  name : String\n  value : T\n  def show : String\n    name\n  end\nend\n\
         puts 1\n"
    );
    assert_eq!(same("generics_unused", &source), done("1\n"));
}

#[test]
fn numbers_follow_the_type() {
    let source = format!(
        "{BOX}def pick(a : T, b : T) : T forall T\n  b\nend\n\
         puts pick(1.5, 2), pick(2, 1.5), Box(Float).new(value: 1)\n"
    );
    let output = same_done("generics_literals", &source);
    assert_eq!(output, "2.0\n1.5\nBox(value: 1.0)\n");
}

#[test]
fn copies_and_places() {
    let source = format!(
        "{POINT}{BOX}{}",
        "def moved(x : T, y : T) : T forall T\n  z = x\n  z = y\n  z\nend\n\
         a = Box(Point).new(value: Point.new(x: 1))\n\
         b = a\n\
         b.put(Point.new(x: 5))\n\
         b.value.move(1)\n\
         puts a, b\n\
         p = Point.new(x: 7)\n\
         q = moved(p, a.value)\n\
         q.move(10)\n\
         puts p, q, a\n"
    );
    let output = same_done("generics_places", &source);
    assert!(output.starts_with("Box(value: Point(x: 1, y: 0))\nBox(value: Point(x: 6, y: 0))\n"));
}

#[test]
fn comparison() {
    let source = format!(
        "{POINT}{LOUD}{BOX}{}",
        "def same(a : T, b : T) : Bool forall T\n  a == b\nend\n\
         def differ(a : T, b : T) : Bool forall T\n  a != b\nend\n\
         \
         puts same(1.5, 1.5), same(1.5, 2.5), differ(1, 2)\n\
         puts same(Point.new(x: 1), Point.new(x: 1)), differ(Point.new(x: 1), Point.new(x: 2))\n\
         one = Loud.new(n: 1)\n\
         puts same(one, one), differ(one, Loud.new(n: 2))\n\
         puts same(Box(Loud).new(value: one), Box(Loud).new(value: one))\n"
    );
    let output = same_done("generics_equal", &source);
    assert_eq!(
        output,
        "true\nfalse\ntrue\ntrue\ntrue\nloud\nloud\ntrue\ntrue\nloud\ntrue\n"
    );
}

#[test]
fn arrays() {
    let source = format!(
        "{POINT}{}",
        "def last_of(items : borrow Array(T), start : T) : T forall T\n  found = start\n  i = 0\n  \
         while i < items.size\n    found = items[i]\n    i += 1\n  end\n  found\nend\n\
         def fill(items : borrow mut Array(T), x : T) forall T\n  items[0] = x\n  items << x\nend\n\
         a = [1, 2]\nb = [1.5]\nc = [Point.new(x: 1), Point.new(x: 2)]\n\
         fill(a, 9)\nfill(b, 2)\nfill(c, Point.new(x: 3))\n\
         puts last_of(a, 0), last_of(b, 0.5), last_of(c, Point.new(x: 0))\n\
         puts a, b, c, a.size, c.size\n"
    );
    let output = same_done("generics_arrays", &source);
    assert!(
        output.starts_with("9\n2.0\nPoint(x: 3, y: 0)\n"),
        "{output}"
    );
}

#[test]
fn nil() {
    let source = "\
struct Pair(A, B)
  left : A
  right : B?
  def has : Bool
    right != nil
  end
  def fill(other : B)
    right ??= other
  end
  def clear
    right = nil
  end
end
struct Unused
  p : Pair(Int, Float)
  q : Pair(Bool, Bool)?
end
struct Point
  x : Int
  y : Int? = nil
  def move(by : Int)
    x += by
  end
end
struct Holder(T)
  at : T? = nil
  def go(x : T)
    at ??= x
  end
end
def none(x : T) : T? forall T
  nil
end
def some(x : T) : T? forall T
  x
end
def or(x : T?, y : T) : T forall T
  x ?? y
end
def same(a : T, b : T) : Bool forall T
  a == b
end
def last_of(items : borrow Array(T)) : T? forall T
  return nil if items.size == 0
  items[items.size - 1]
end
puts none(1), some(1), some(1.5), some(Point.new(x: 1)), none(Point.new(x: 2))
puts or(some(3), 4), or(none(3), 4), or(nil, 2.5)
a : Pair(Int, Int) = Pair(Int, Int).new(left: 1, right: nil)
puts a, a.has
a.fill(5)
a.fill(6)
puts a, a.has
b = Pair(Point, Point).new(left: Point.new(x: 1), right: Point.new(x: 2, y: 3))
b.right?.move(5)
puts b, b == b, same(b, b), b == Pair(Point, Point).new(left: b.left, right: nil)
b.clear
puts b
c : Pair(Int, Int)? = a
puts c, c?.has, c?.left
c?.fill(9)
c?.clear
puts c
c = nil
puts c?.left, c
h = Holder(Point).new
h.go(Point.new(x: 3))
h.at?.move(3)
puts h
k = Holder(Int?).new
k.go(3)
k.go(nil)
puts k
x : Int? = 4
puts same(x, nil), same(x, x), some(x), some(none(1))
i = [1, 2]
e : Array(Int?) = [1, nil]
puts last_of(i), last_of(e), last_of([Point.new(x: 1)]), last_of([a])
puts or(none(1.5), 2)
";
    let output = same_done("generics_nil", source);
    assert!(
        output.starts_with("\n1\n1.5\nPoint(x: 1, y: nil)\n\n3\n4\n2.5\n"),
        "{output}"
    );
    let source = format!("{source}puts some(3) ?? 0, none(1) ?? panic(\"nothing\")\n");
    same_panic("generics_nil_panic", &source, "80:31", "nothing");
}

#[test]
fn panics() {
    let common = "\
def checked(x : T, n : Int) : T forall T
  requires n > 0
  ensures n < 10
  x
end
def at(items : borrow Array(T), i : Int) : T forall T
  items[i]
end
def fail(x : T) : T forall T
  panic \"bad #{x}\"
end
";
    for (i, code) in [
        "checked(1.5, 0)",
        "checked(true, 10)",
        "at([1.5], 3)",
        "fail(2.5)",
        "fail(true)",
    ]
    .iter()
    .enumerate()
    {
        let (code, _, errors) = same(
            &format!("generics_panic_{i}"),
            &format!("{common}puts {code}"),
        );
        assert_eq!(code, Some(1));
        assert!(errors.contains("Error: "), "{errors}");
    }
}

#[test]
fn depth_of_calls() {
    let common = "\
struct Box(T)
  value : T
  def get : T
    value
  end
  def pick(other : U, last : U = other) : U forall U
    last
  end
end
def id(x : T) : T forall T
  x
end
def down(n : Int, x : T) : T forall T
  return down(n - 1, x) if n > 0
";
    let endless = "def f(x : T) : T forall T\n  y = f(x)\n  y\nend\nputs f(1.5)\n";
    let (code, _, errors) = same("generics_endless", endless);
    assert_eq!(code, Some(1), "{errors}");
    for (i, last) in [
        "id(x)",
        "Box(T).new(value: x).get",
        "Box(T).new(value: x).pick(x)",
    ]
    .iter()
    .enumerate()
    {
        for n in 9995..=9999 {
            let source = format!("{common}  {last}\nend\nputs down({n}, 1.5)\n");
            same(&format!("generics_depth_{i}_{n}"), &source);
        }
    }
}

#[test]
fn other_types() {
    let source = "def id(x : T) : T forall T\n  x\nend\n\
                  struct Pair(A, B)\n  left : A\n  right : B\nend\n\
                  puts id(\"a\")\nputs id({1 => 2})\np = Pair(Hash(Int, Int), Int).new(left: {1 => 2}, right: 1)\n";
    check_errors(
        "generics_types",
        source,
        &[
            ("9:6", "not supported yet: `T` is `Hash(Int, Int)` here"),
            ("9:9", "not supported yet: a hash"),
            ("10:5", "not supported yet: `A` is `Hash(Int, Int)` here"),
            ("10:41", "not supported yet: a hash"),
        ],
    );
    let source = "def inner(x : T) : T forall T\n  x\nend\n\
                  def outer(x : T) : T forall T\n  inner(x)\nend\nouter({1 => 2})\n";
    check_errors(
        "generics_types_through",
        source,
        &[
            ("7:1", "not supported yet: `T` is `Hash(Int, Int)` here"),
            ("7:7", "not supported yet: a hash"),
        ],
    );
    let source = "def f(x : T) : T forall T\n  {1 => 2}\n  x\nend\nputs f(1), f(1.5)\n";
    check_errors("generics_inside", source, &[("2:3", "not supported yet: ")]);
}

#[test]
fn growing_type() {
    let source = format!(
        "{BOX}def f(x : T, n : Int) forall T\n  f(Box(T).new(value: x), n - 1) if n > 0\nend\nf(1, 3)\n"
    );
    let text = "calls itself with a bigger type each time, its code never ends";
    check_errors(
        "generics_growing",
        &source,
        &[("11:3", &format!("`f` {text}"))],
    );
    let source = "struct Box(T)\n  value : T\n  def deep(n : Int)\n    \
                  Box(Box(T)).new(value: self).deep(n - 1) if n > 0\n  end\nend\n\
                  Box(Int).new(value: 1).deep(3)\n";
    let folder = save("generics_growing_method", source);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1), "{errors}");
    assert!(
        errors.starts_with("a.dzg:4:5: not supported yet: "),
        "{errors}"
    );
    assert!(errors.contains(&format!("deep` {text}")), "{errors}");
    assert_eq!(files(&folder), ["a.dzg"]);
}

#[test]
fn not_supported_yet() {
    for (name, source, place) in [
        (
            "class",
            "class Stack(T)\n  items : Array(T) = []\nend\nStack(Int).new",
            "4:1",
        ),
        (
            "block",
            "def f(x : T, &block : T -> T) : T forall T\n  block.call(x)\nend\nputs f({1 => 2}) { |x| x }",
            "4:8",
        ),
        (
            "extend_array",
            "extend Array\n  def second : T\n    self[1]\n  end\nend\nputs [1, 2].second",
            "6:6",
        ),
    ] {
        let folder = save(&format!("generics_no_{name}"), source);
        let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
        assert_eq!(code, Some(1), "{name}\n{errors}");
        let start = format!("a.dzg:{place}: not supported yet: ");
        assert!(errors.contains(&start), "{name}\n{errors}");
    }
}

/// Scenario "Сборка `Type(T)`"
#[test]
fn type_as_an_argument() {
    let source = "def pick(type : Type(T), a : T) : T forall T\n  a\nend\nputs pick(Int, 5)\n";
    let expected = [("4:11", "not supported yet: a type as an argument")];
    check_errors("type_as_an_argument", source, &expected);
}
