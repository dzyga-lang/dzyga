//! `enum`: its values, their texts, comparing and copies.

use super::*;

const PAYMENT: &str = "enum Payment\n  pending\n  paid(sum : Int)\nend\n";

#[test]
fn variant_texts() {
    let source = format!(
        "{PAYMENT}struct Order\n  status : Payment\nend\npaid = Payment.paid(100)\n\
         puts Payment.pending, paid, Order.new(status: paid), [Payment.pending, paid]"
    );
    let output = same_done("variant_texts", &source);
    let expected =
        "pending\npaid(sum: 100)\nOrder(status: paid(sum: 100))\n[pending, paid(sum: 100)]\n";
    assert_eq!(output, expected);
}

#[test]
fn comparing_variants() {
    let source = format!(
        "{PAYMENT}a = Payment.paid(1)\nputs a == Payment.paid(1), a == Payment.paid(2), \
         a != Payment.pending, a == :pending, Payment.pending == :pending, :pending != a"
    );
    let output = same_done("comparing_variants", &source);
    assert_eq!(output, "true\nfalse\ntrue\nfalse\ntrue\ntrue\n");
}

#[test]
fn struct_in_a_variant_is_a_copy() {
    let source = r##"struct P
  x : Int
  def bump
    x += 1
  end
end
enum E
  a(p : P)
  b
end
p = P.new(x: 1)
e = E.a(p)
p.bump()
puts e, p
case e
in :a(q)
  q.bump()
  puts q
in :b then puts "b"
end
puts e
t = (p, 1)
p.bump()
u, v = t
u.bump()
puts t, u, p
C = (1..3, :a, E.b)
puts C
def rd : (Range, Symbol, E)
  C
end
puts rd(), rd() == C"##;
    let output = same_done("variant_copy", source);
    assert!(
        output.starts_with("a(p: P(x: 1))\nP(x: 2)\nP(x: 2)\na(p: P(x: 1))\n"),
        "{output}"
    );
}

#[test]
fn symbol_becomes_a_variant() {
    let source = "enum Status
  ok
  error
end
struct Job
  status : Status = :error
  last : Status? = nil
end
def show(s : Status, last : Status? = :ok) : Status
  puts s, last
  :ok
end
puts show(:ok), show(:error, nil)
job = Job.new(status: :ok, last: :error)
puts job, Job.new, job.with(status: :error)
job.status = :error
now : Status? = :ok
later : Status = :error
puts job, now, later
now = nil
puts now == :ok, later == :error
all : Array(Status) = [:ok, :error]
puts all, show(all[1])";
    let output = same_done("symbol_to_variant", source);
    assert!(
        output.contains("Job(status: ok, last: error)\n"),
        "{output}"
    );
}

#[test]
fn values_by_default() {
    let source = r##"enum S
  a
  b
end
struct P
  s : S = :a
  t : (Int, Int?) = (1, 2)
  r : Range = 1..2
  def set(s : S = :b, u : (Int, Int?) = (3, 4), q : S? = :a) : P
    self.with(s: s, t: u)
  end
  def ==(o : P) : Bool
    s == o.s
  end
  def hash : Int
    1
  end
end
def h(s : S = :b, t : (Float, Int?) = (1.0, 2), q : S? = :a, y : Symbol = :z) : S?
  puts s, t, q, y
  s == q ? nil : s
end
puts h(), h(:a), h(:a, (2.5, nil), nil, :k)
p = P.new
puts p.set, p.set(:a), p.set(:a, (1, nil)), p == p.set, p == p.set(:a)
p.s = :b
puts p.s, p.s == :b, p
p.t = (7, 8)
x, y = p.t
puts x, y, p.r.size
puts (p, 1) == (p.set, 1), (p, 1) == (p.set(:a), 1)"##;
    same_done("variant_defaults", source);
}

/// Values of more than 16 numbers go to functions through a pointer.
#[test]
fn big_variants() {
    let source = r##"struct W
  a : Int = 1
  b : Int = 2
  c : Int = 3
  d : Int = 4
  e : (Int, Int, Int, Int, Int) = (1, 2, 3, 4, 5)
end
enum E
  no
  one(w : W, v : W)
  two(w : W, f : Float?)
end
def make(n : Int) : E
  in 0 then E.no
  in 1 then E.one(W.new, W.new(a: n))
  in _ then E.two(W.new(b: n), nil)
end
def twice(e : E, k : Int = 2) : (E, E?, Int)
  requires e != :no || k > 0
  ensures result != (e, e, 9)
  ensures old(e) == e
  (e, k > 2 ? e : nil, k)
end
D : E = E.two(W.new, 1.5)
puts D
for i in 0..2
  puts twice(make(i)), twice(make(i), 3)
end
es = [E.no]
for i in 0..20
  es << make(i % 3)
end
puts es.size, es[4], es[5] == es[4]
es[4] = E.no
puts es[4]
case (1, make(1))
in x then puts x
end
def deep(n : Int, e : E) : Int
  case e
  in :one(w, _) then n == 0 ? w.b : deep(n - 1, e)
  in _ then 0
  end
end
puts deep(2000, make(1)), deep(5, :no)"##;
    same_done("big_variants", source);
}

#[test]
fn contracts_with_variants() {
    let source = r##"enum S
  a(n : Int)
  b
end
def f(s : S, t : (Int, Int), k : Symbol) : (S, Int)
  requires s != :b
  requires (1..5).include?(k == :z ? 1 : 9)
  ensures result == (old(s), 3)
  ensures old(t) == t
  (s, 3)
end
puts f(S.a(1), (1, 2), :z)
puts f(S.a(1), (1, 2), :y)"##;
    let (code, output, errors) = same("variant_contracts", source);
    assert_eq!((code, &*output), (Some(1), "(a(n: 1), 3)\n"));
    assert!(
        errors.starts_with("a.dzg:13:6: RequiresError: "),
        "{errors}"
    );
}

#[test]
fn methods_from_extend() {
    let source = r##"enum Status
  ok
  bad
end
extend Status
  def good? : Bool
    self == :ok
  end
end
extend Range
  def twice : Int
    self.size * 2
  end
end
puts Status.ok.good?, Status.bad.good?
puts (1..3).twice"##;
    assert_eq!(same_done("variant_extend", source), "true\nfalse\n6\n");
}

#[test]
fn enum_that_nobody_uses() {
    let source = r##"enum Tree
  leaf
  node(left : Tree, right : Tree)
end
enum N
  named(name : String)
end
puts 1"##;
    assert_eq!(same_done("unused_enum", source), "1\n");
}

#[test]
fn enum_inside_itself() {
    let source = r##"enum Tree
  leaf
  node(left : Tree, right : Tree, v : Int)
end
def make(n : Int) : Tree
  if n == 0 then Tree.leaf else Tree.node(make(n - 1), make(n - 1), n) end
end
def sum(t : Tree) : Int
  case t
  in :leaf then 0
  in :node(left, right, v) then sum(left) + sum(right) + v
  end
end
t = make(4)
puts sum(t), make(2)
puts make(3) == make(3), make(3) == make(2), t != t
puts [make(1), make(0)]
i = 0
while i < 50
  t = Tree.node(t, make(1), i)
  i += 1
end
puts sum(t)"##;
    same_with_gc("enum_itself", source);
}

/// Through `T?`, a structure, a tuple, a class and with a type in brackets.
#[test]
fn enum_inside_itself_through_other_types() {
    let source = r##"enum List(T)
  empty
  more(value : T, rest : List(T)?)
  two(a : T)
end
l = List(String).more("a", List(String).more("b", nil))
puts l, l == List(String).more("a", List(String).more("b", nil))"##;
    same_with_gc("enum_through_nil", source);
    let source = r##"struct B
  t : Expr? = nil
  n : Int = 0
  private items : Array(Expr) = []
  def add(e : Expr)
    items << e
  end
end
enum Expr
  num(n : Int)
  neg(b : B)
  pair(p : (Expr, Int))
end
b = B.new(t: Expr.num(5))
e = Expr.neg(b)
b.add(e)
puts b, e, Expr.pair((e, 1)), Expr.neg(B.new) == Expr.neg(B.new)"##;
    same_with_gc("enum_through_a_struct", source);
    // The array inside has the same value again, so there is no end.
    let (code, _, errors) = same("enum_ring", &format!("{source}\nputs e == Expr.neg(b)"));
    assert_eq!(code, Some(1));
    assert!(
        errors.contains("RecursionError: variants nested too deep"),
        "{errors}"
    );
    let source = r##"class Node
  name : String
  sub : Expr
end
enum Expr
  end_
  of(n : Node)
  both(a : Expr, b : Expr)
end
n = Node.new(name: "q", sub: Expr.end_)
puts n, Expr.both(Expr.of(n), Expr.of(n)), Expr.of(n) == Expr.of(n)"##;
    same_with_gc("enum_through_a_class", source);
}

#[test]
fn variants_nested_too_deep() {
    let source = r##"enum List
  last
  more(n : Int, rest : List)
end
def make(count : Int) : List
  list = List.last
  for i in 0...count
    list = List.more(i, list)
  end
  list
end
a = make(DEPTH)
b = make(DEPTH)
"##;
    for depth in 498..=501 {
        for (i, action) in ["puts a", "puts a == b", "puts \"#{a}\".size"]
            .into_iter()
            .enumerate()
        {
            let source = source.replace("DEPTH", &depth.to_string()) + action;
            same(&format!("enum_depth{i}_{depth}"), &source);
        }
    }
}

/// A long chain does not take the stack when the GC looks at it, and the memory of old ones is used
/// again.
#[test]
fn long_chain_of_variants() {
    let source = r##"enum List
  last
  more(n : Int, rest : List)
end
list = List.last
for i in 0...1_000_000
  list = List.more(i, list)
end
text = ""
for k in 0...300_000
  text = "text #{k}"
end
size = 0
at = list
going = true
while going
  case at
  in :more(n, rest)
    size += 1
    at = rest
  in :last then going = false
  end
end
puts size, text"##;
    let folder = save("variant_chain", source);
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""));
    assert_eq!(program(&folder, "a"), done("1000000\ntext 299999\n"));
}

#[test]
fn data_that_is_not_supported() {
    let source = "enum Name\n  none\n  named(name : Hash(Int, Int))\n  many(all : Array(Hash(Int, Int)))\nend\n\
                  puts Name.none";
    let expected = [
        ("3:16", "not supported yet: type `Hash(Int, Int)`"),
        ("4:14", "not supported yet: type `Array(Hash(Int, Int))`"),
    ];
    check_errors("enum_data", source, &expected);
    let source = "enum Status\n  ok\nend\ns = Status.ok\nputs s.hash";
    let expected = [("5:6", "not supported yet: method `hash`")];
    check_errors("enum_methods", source, &expected);
}

/// 60 levels, each one holds the previous one twice.
#[test]
fn enum_that_is_too_big() {
    let mut source = "enum E0\n  a(x : Int)\nend\n".to_string();
    for i in 1..60 {
        let before = i - 1;
        writeln!(
            source,
            "enum E{i}\n  no\n  a(x : E{before}, y : E{before})\nend"
        )
        .unwrap();
    }
    source += "e = E59.no";
    let folder = save("huge_enum", &source);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1));
    let expected = "not supported yet: enum `E59` is bigger than 16 MB";
    assert!(errors.contains(expected), "{errors}");
}

#[test]
fn enums_that_are_too_deep() {
    let deep = |count: usize| {
        let mut source = "enum E0\n  a(x : Int)\nend\n".to_string();
        for i in 1..count {
            writeln!(source, "enum E{i}\n  no\n  a(x : E{})\nend", i - 1).unwrap();
        }
        writeln!(source, "e = E{}.no\nputs e, e == e", count - 1).unwrap();
        source
    };
    assert_eq!(same_done("deep_enum", &deep(500)), "no\ntrue\n");
    let folder = save("too_deep_enum", &deep(501));
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1));
    assert!(
        errors.contains("variants are nested deeper than 500"),
        "{errors}"
    );
}

/// Big values are counted in the frame of a function that calls itself.
#[test]
fn big_variants_in_recursion() {
    let source = r##"struct A
  a : (Int, Int, Int, Int, Int, Int, Int, Int) = (1, 2, 3, 4, 5, 6, 7, 8)
  b : (Int, Int, Int, Int, Int, Int, Int, Int) = (1, 2, 3, 4, 5, 6, 7, 8)
end
enum E
  no
  yes(a : A, b : A, c : A, d : A)
end
def go(n : Int, e : E) : Int
  other = E.yes(A.new, A.new, A.new, A.new)
  x = (other, e, other)
  return 0 if n == 0
  y, _, z = x
  1 + go(n - 1, y == z ? y : e)
end
puts go(9990, :no)"##;
    assert_eq!(same_done("variant_recursion", source), "9990\n");
    let mut source = "enum E0\n  a(x : (Int, Int, Int, Int))\nend\n".to_string();
    for i in 1..11 {
        let before = i - 1;
        writeln!(
            source,
            "enum E{i}\n  no\n  a(x : E{before}, y : E{before})\nend"
        )
        .unwrap();
    }
    source += "def go(n : Int) : Int\n  e = E10.no\n  n == 0 || e != :no ? 0 : go(n - 1)\nend\nputs go(3)";
    let folder = save("variant_recursion_limit", &source);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1));
    assert!(
        errors.contains("not supported yet") && errors.contains("48 KB"),
        "{errors}"
    );
}

#[test]
fn enum_with_types_in_parentheses() {
    let source = r##"struct P
  x : Int
  def ==(o : P) : Bool
    puts "own"
    x == o.x
  end
  def hash : Int
    x
  end
end
enum Option(T)
  none
  some(value : T)
end
enum Outcome(T, E)
  ok(value : T)
  err(error : E, at : (Int, T?))
end
struct Pair(A, B)
  a : A
  b : B
  def swap : Pair(B, A)
    Pair(B, A).new(a: b, b: a)
  end
  def tuple : (A, B)
    (a, b)
  end
end
def find(items : borrow Array(T), wanted : T) : Option(T) forall T
  for item in items
    return Option(T).some(item) if item == wanted
  end
  Option(T).none
end
def get(o : Option(T), other : T) : T forall T
  in :some(v), _ then v
  in :none, d then d
end
def both(a : T, b : U) : (T, U) forall T, U
  (a, b)
end
def flip(p : (T, U)) : (U, T) forall T, U
  a, b = p
  (b, a)
end
def same(a : T, b : T) : Bool forall T
  a == b
end
o = find([1, 2, 3], 2)
puts o, get(o, 9), find([1.5], 2.0), get(find([1.5], 2.0), 7.5)
puts get(find([:a, :b], :b), :c), find([P.new(x: 1)], P.new(x: 1))
r : Outcome(Int, Symbol) = Outcome(Int, Symbol).ok(5)
puts r, r == Outcome(Int, Symbol).ok(5)
r = Outcome(Int, Symbol).err(:bad, (1, nil))
puts r
case r
in :ok(v) then puts v
in :err(e, at)
  a, b = at
  puts e, a, b
end
puts both(1, :x), flip(both(1, (2.5, nil))), same((1, P.new(x: 1)), (1, P.new(x: 2)))
puts Pair(Int, Symbol).new(a: 1, b: :z).swap, Pair(Int, Range).new(a: 1, b: 1..2).tuple
n : Option(Int) = :none
puts n, n == :none, same(o, n), same(1..2, 1..2)
m : Option(Option(Int))? = nil
puts m
m = Option(Option(Int)).some(o)
puts m
q = Option(Pair(Int, Option(Float))).some(Pair(Int, Option(Float)).new(a: 1, b: :none))
puts q, q == Option(Pair(Int, Option(Float))).none, get(q, Pair(Int, Option(Float)).new(a: 2, b: :none))
puts [o, n], get(n, 5)"##;
    let output = same_done("generic_enum", source);
    assert!(
        output.starts_with("some(value: 2)\n2\nnone\n7.5\nown\nb\n"),
        "{output}"
    );
    let source = r##"struct Box(T)
  v : (T, T?)
  s : Symbol = :k
  def first : T
    a, _ = v
    a
  end
  def last : T
    a, b = v
    b ?? a
  end
end
enum Shape(T)
  dot
  box(b : Box(T), r : Range)
end
def kind(s : Shape(T)) : Symbol forall T
  in :dot then :dot
  in :box(Box(s: :k), r) if r.size == 2 then :two
  in _ then :box
end
b = Box(Int).new(v: (1, nil))
c = Box((Int, Symbol)).new(v: ((1, :a), (2, :b)), s: :z)
puts b, b.first, b.last, c, c.first, c.last
s = Shape(Int).box(b, 1..2)
puts s, kind(s), kind(Shape(Int).box(b, 1..9)), kind(Shape(Float).dot), kind(Shape((Int, Symbol)).box(c, 1..2))
def pick(items : borrow Array((T, U)), n : Int) : U forall T, U
  _, b = items[n]
  b
end
puts pick([(1, :x), (2, :y)], 1), pick([(1, 2..3)], 0)"##;
    same_done("generic_enum_nested", source);
    let source = r##"enum Option(T)
  none
  some(value : T)
end
extend Option
  def some? : Bool
    self != :none
  end
  def or(other : T) : T
    case self
    in :some(v) then v
    in :none then other
    end
  end
end
o = Option(Int).some(4)
puts o.some?, o.or(5), Option(Float).none.or(2.5)"##;
    assert_eq!(same_done("generic_enum_extend", source), "true\n4\n2.5\n");
}

#[test]
fn generic_enum_that_is_not_supported() {
    let source = r##"enum Option(T)
  none
  some(value : T)
end
a = Option(String).some("x")
b = Option(Hash(Int, Int)).none
def f(o : Option(Hash(Int, Int))?)
end
f(nil)"##;
    let expected = [
        ("6:5", "not supported yet: `T` is `Hash(Int, Int)` here"),
        ("7:11", "not supported yet: type `Option(Hash(Int, Int))?`"),
    ];
    check_errors("generic_enum_types", source, &expected);
    // The type inside has no end.
    let source = r##"enum Tree(T)
  leaf
  node(value : T, rest : Tree((T, T)))
end
c = Tree(Int).leaf
puts c"##;
    let expected = [("3:26", "not supported yet: type `Tree((T, T))`")];
    check_errors("generic_enum_grows", source, &expected);
    let source = source.replace("Tree((T, T))", "Array(Tree((T, T)))");
    let expected = [("3:26", "not supported yet: type `Array(Tree((T, T)))`")];
    check_errors("generic_enum_grows_in_array", &source, &expected);
}
