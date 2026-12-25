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
    assert!(errors.starts_with("a.dzg:13:6: panic: "), "{errors}");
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
  node(left : Tree, right : Tree)
end
puts Tree.leaf"##;
    let itself = "not supported yet: type `Tree`: `enum Tree` contains itself";
    check_errors("enum_itself", source, &[("3:15", itself), ("3:29", itself)]);
    let source = r##"struct Box
  t : List? = nil
  p : (Int, List?) = (1, nil)
end
enum List
  empty
  more(b : Box)
end
puts Box.new"##;
    let itself = "not supported yet: type `Box`: `enum List` contains itself";
    check_errors("enum_through_a_struct", source, &[("7:12", itself)]);
    let source = "enum Chain\n  last\n  link(rest : Chain?)\nend\nputs Chain.last";
    let itself = "not supported yet: type `Chain?`: `enum Chain` contains itself";
    check_errors("enum_through_nil", source, &[("3:15", itself)]);
}

#[test]
fn data_that_is_not_supported() {
    let source = "enum Name\n  none\n  named(name : String)\n  many(all : Array(Int))\nend\n\
                  puts Name.none";
    let expected = [
        ("3:16", "not supported yet: type `String`"),
        ("4:14", "not supported yet: type `Array(Int)`"),
    ];
    check_errors("enum_data", source, &expected);
    let source = "enum Status\n  ok\nend\ns = Status.ok\nputs s.to_s\nputs s.hash";
    let expected = [
        ("5:6", "not supported yet: method `to_s`"),
        ("6:6", "not supported yet: method `hash`"),
    ];
    check_errors("enum_methods", source, &expected);
    let source = r##"struct P
  x : Int
  def to_s : String
    "p"
  end
end
enum E
  a(p : P)
end
e = E.a(P.new(x: 1))
puts e
puts (P.new(x: 1), 2)"##;
    let own = "not supported yet: own `to_s` of struct `P`";
    check_errors("enum_own_to_s", source, &[("11:1", own), ("12:1", own)]);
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
