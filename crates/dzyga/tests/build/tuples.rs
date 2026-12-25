//! Tuples and unpacking.

use super::*;

#[test]
fn unpacking() {
    let source = "a = 1\nb = 2\na, b = (b, a)\nputs a, b\nnested = ((3, 4), 5)\n\
                  (x, y), _ = nested\nputs x, y\npairs = [(1, 2), (3, 4)]\n\
                  for (i, j) in pairs\n  puts i * j\nend\n*_, last = (7, 8, 9)\nputs last";
    let output = same_done("unpacking", source);
    assert_eq!(output, "2\n1\n3\n4\n2\n12\n9\n");
}

/// The own `==` tells in which order the parts are compared.
#[test]
fn comparing_and_printing() {
    let source = r##"struct P
  x : Int
  def ==(other : P) : Bool
    puts "eq #{x} #{other.x}"
    x % 10 == other.x % 10
  end
  def hash : Int
    x % 10
  end
end
def two(n : Int) : (Int, Float)
  (n, n.to_f / 2.0)
end
def show(p : (Int, Int?))
  a, b = p
  puts p, a, b, b ?? 100
end
a, b = two(5)
puts a, b, two(7)
a = 1
c = 2
a, c = (c, a)
puts a, c
t = (1, 2.5, :ok, nil)
puts t, t == (1, 2.5, :ok, nil), t == (1, 2.5, :no, nil)
show((1, 2))
show((1, nil))
n = ((1, 2), (3, 4))
(x, y), _ = n
puts x, y, n
pairs = [(1, 2), (3, 4)]
for (i, j) in pairs
  puts i * j
end
puts pairs
p = (P.new(x: 1), P.new(x: 2))
q = (P.new(x: 11), P.new(x: 3))
puts p == q, p != q, p
puts (1, 2) == (1.0, 2.0)
puts (1, nil) == (1, 2), (1, nil) == (1, nil)
opt : (Int, Int)? = nil
puts opt, opt == nil
opt = (5, 6)
puts opt, opt == (5, 6)
s = P.new(x: 5)
u = (s, 1)
s.x
v, w = u
puts v, w"##;
    let output = same_done("tuples", source);
    assert!(
        output.contains("\n(1, 2.5, :ok, nil)\ntrue\nfalse\n"),
        "{output}"
    );
    assert!(
        output.contains("eq 1 11\neq 2 3\neq 1 11\neq 2 3\nfalse\ntrue\n"),
        "{output}"
    );
}

#[test]
fn parts_that_can_be_nil() {
    let source = r##"def f(x : (Int?, Bool?)) : Int
  a, b = x
  c = a ?? 0
  b == nil ? c : c + 1
end
puts f((nil, nil)), f((1, true)), f((1, nil))
z : (Int?, (Int, Float?))? = (1, (2, nil))
puts z
z = nil
puts z
z = (nil, (2, 3.0))
puts z, z == (nil, (2, 3.0)), z == (nil, (2, nil)), z == nil
q = z ?? (1, (2, 4.0))
puts q
k : (Float, Float) = (1, 2)
puts k
puts (1, 2.0) == (1.0, 2), (0.0, 1) == (-0.0, 1)
puts (9007199254740993, 1) == (9007199254740992.0, 1), 9007199254740993 == 9007199254740992.0
w = if true then (1, nil) else (1, 2) end
puts w"##;
    same_done("tuple_nil", source);
    let source = "def show(pair : (Int, Int?))\n  a, b = pair\n  puts pair, b ?? 100\nend\n\
                  show((1, 2))\nshow((1, nil))";
    let output = same_done("tuple_wider", source);
    assert_eq!(output, "(1, 2)\n2\n(1, nil)\n100\n");
}

/// Operators of a struct that take a tuple, a range or a symbol, and arrays of them.
#[test]
fn operators_and_arrays() {
    let source = r##"struct V
  x : Int
  def +(o : (Int, Int)) : (V, Int)
    a, b = o
    (V.new(x: x + a), b)
  end
  def [](r : Range) : Int
    r.size + x
  end
  def []=(s : Symbol, v : (Int, Int))
    a, b = v
    puts s
    x = a + b
  end
  def <<(e : Symbol) : V
    puts e
    self
  end
end
v = V.new(x: 1)
puts v + (1, 2), v[1..5]
v[:k] = (5, 6)
puts v
v << :z
puts v
es : Array((Int, Symbol?)) = []
es << (1, nil)
es << (2, :a)
es[0] = (3, :b)
puts es, es[0] == (3, :b), es.size
rr : Array(Range) = []
rr << (1..2)
puts rr
puts "#{(1, 2)} #{1..2} #{es[0]}""##;
    same_done("tuple_operators", source);
}

#[test]
fn part_that_panics() {
    let source = r##"def g(n : Int) : (Int, Int)
  return (panic("a"), 1) if n > 5
  (n, n)
end
puts g(1)
a, b = g(7)"##;
    same_panic("tuple_panic", source, "2:11", "a");
    let source = r##"x = panic("a")
a, b = x
for i in x
  puts i
end
r = 1..x
puts r, a, (x, 2)"##;
    same_panic("tuple_after_a_panic", source, "1:5", "a");
}

#[test]
fn tuples_that_are_not_supported() {
    let source = "def f(pair : (Int, String))\nend\nputs (1, \"a\")\nitems = [1]\n\
                  pair = (items, 1)\nf((1, \"b\"))";
    let expected = [
        ("1:14", "not supported yet: type `(Int, String)`"),
        ("3:10", "not supported yet: a string in a tuple"),
        ("5:9", "not supported yet: an array in a tuple"),
        ("6:7", "not supported yet: a string in a tuple"),
    ];
    check_errors("tuple_types", source, &expected);
    let source = "a, *rest = (1, 2)\nputs (1, 2).hash\nputs (1, 2).to_s";
    let expected = [
        ("1:4", "not supported yet: unpacking with `*`"),
        ("2:6", "not supported yet: method `hash`"),
        ("3:6", "not supported yet: method `to_s`"),
    ];
    check_errors("tuple_methods", source, &expected);
}
