//! `case` and `in` branches.

use super::*;

#[test]
fn kinds_of_patterns() {
    let source = r##"struct Point
  x : Int
end
enum Status
  ok
  error
end
enum Payment
  pending
  paid(sum : Int)
  failed(code : Int, at : Point, why : Symbol?)
end
struct Order
  status : Payment
  s : Status = :ok
end
def report(s : Status) : Int
  in :ok then 1
  in :error then 2
end
def f(p : Payment) : Int
  case p
  in :pending then 0
  in :paid(0) then -1
  in :paid(1..9) then 5
  in :paid(n) if n > 100 then n * 2
  in :paid(n) then n
  in :failed(c, Point(x: 7), _) then c
  in :failed(c, pt, nil)
    pt.x += 1
    c + pt.x
  in :failed(_, _, w)
    puts w
    -5
  end
end
puts report(:ok), report(Status.error)
all = [Payment.pending, Payment.paid(0), Payment.paid(5), Payment.paid(50), Payment.paid(500), Payment.failed(3, Point.new(x: 7), nil), Payment.failed(3, Point.new(x: 8), nil), Payment.failed(3, Point.new(x: 8), :bad)]
for p in all
  puts p, f(p), p == Payment.paid(5), p == :pending
end
puts all
puts Order.new(status: Payment.paid(100))
puts Order.new(status: Payment.paid(100)) == Order.new(status: Payment.paid(100), s: :error)
st : Status? = nil
puts st, st == :ok, st == nil
st = report(:ok) == 1 ? Status.ok : nil
puts st, st == :ok
case st
in nil then puts "nil"
in :ok then puts "ok!"
in :error then puts "err"
end"##;
    same_done("patterns_of_variants", source);
    let source = r##"struct P
  x : Int
  y : Float
end
def f(p : P?) : Int
  case p
  in nil then 0
  in P(x: 1, y: y) if y > 2.0 then 1
  in P(x: 2 | 3 | 4) then 2
  in P(y: 1..2) then 3
  in q then q.x
  end
end
puts f(nil), f(P.new(x: 1, y: 2.5)), f(P.new(x: 1, y: 2.0)), f(P.new(x: 3, y: 0.0)), f(P.new(x: 9, y: 9.0))
def b(x : Bool, n : Int?) : Int
  in true, nil then 1
  in false, nil then 2
  in true, 1 | 2 then 3
  in _, k then k * 10
end
puts b(true, nil), b(false, nil), b(true, 2), b(false, 2), b(true, 5)
def val : Int
  puts "once"
  7
end
z = case val()
  in 1 then 1.5
  in 3.. then 2.5
  in _ then 0.0
end
puts z
def tupc(t : Int?) : Symbol?
  case t
  in nil then nil
  in n if n < 0 then :neg
  in 0 then :zero
  in _ then :pos
  end
end
puts tupc(nil), tupc(-1), tupc(0), tupc(3)
puts "#{tupc(3)}!", tupc(3) == :pos ? 1 : 2"##;
    let output = same_done("patterns", source);
    assert!(
        output.starts_with("0\n1\n3\n2\n9\n1\n2\n3\n20\n50\nonce\n2.5\n"),
        "{output}"
    );
}

#[test]
fn int_and_float() {
    let source = "def one(x : Float) : Bool
  in 1 then true
  in _ then false
end
def big(x : Int) : Symbol
  in ..9007199254740992 then :below
  in _ then :above
end
def inside(x : Float) : Bool
  in 1...9007199254740993 then true
  in _ then false
end
puts one(1.0), one(1.5), big(9007199254740993), big(9007199254740994), big(3)
puts inside(9007199254740992.0), inside(9007199254740994.0), inside(0.9), inside(1.0)";
    same_done("int_and_float", source);
}

#[test]
fn nil_in_case() {
    let source = "enum Status
  ok
  bad(code : Int?)
end
def f(n : Int?) : Int
  case n
  in 1..5 then 1
  in nil then 0
  in x then x + 1
  end
end
def g(s : Status?) : Symbol
  case s
  in :bad(nil) then :empty
  in :bad(3) then :three
  in nil then :nothing
  in :ok then :ok
  in _ then :other
  end
end
puts f(nil), f(3), f(7)
puts g(nil), g(:ok), g(Status.bad(nil)), g(Status.bad(3)), g(Status.bad(4))
def h(n : Int?) : Int
  case n
  in x if x == nil then -1
  in x then x ?? 5
  end
end
puts h(nil), h(8)";
    let output = same_done("nil_in_case", source);
    let expected = "0\n1\n8\nnothing\nok\nempty\nthree\nother\n-1\n8\n";
    assert_eq!(output, expected);
}

/// After `in nil` nothing is left, but the check itself still sees `nil`.
#[test]
fn value_that_is_only_nil() {
    let source = r##"def f
end
case f()
in nil then puts 2
end
case f()
in x then puts x
end
case nil
in nil then puts "n"
end
t = (f(), 1)
puts t"##;
    assert_eq!(same_done("only_nil", source), "2\n\nn\n(nil, 1)\n");
}

#[test]
fn branches_in_def() {
    let source = "def ack(m : Int, n : Int) : Int
  in 0, _ then n + 1
  in _, 0 then ack(m - 1, 1)
  in _, _ then ack(m - 1, ack(m, n - 1))
end
def fib(n : Int) : Int
  in 0 | 1 then n
  in x if x < 0 then panic(\"negative #{x}\")
  in _ then fib(n - 1) + fib(n - 2)
end
puts ack(2, 3), fib(15)
puts fib(-4)";
    let (code, output, errors) = same("branches_in_def", source);
    assert_eq!((code, &*output), (Some(1), "9\n610\n"));
    assert!(
        errors.starts_with("a.dzg:8:22: PanicError: negative -4"),
        "{errors}"
    );
}

#[test]
fn value_is_computed_once() {
    let source = "def roll : Int\n  puts \"roll\"\n  3\nend\ncase roll()\nin 1 then puts 1\n\
                  in 2 then puts 2\nin 3 then puts 3\nin _ then puts 4\nend";
    assert_eq!(same_done("value_once", source), "roll\n3\n");
}

#[test]
fn case_in_a_loop() {
    let source = r##"enum S
  on(n : Int)
  off
end
s = S.on(3)
while s != :off
  s = case s
    in :on(0) then S.off
    in :on(n) then S.on(n - 1)
    in :off then S.off
  end
  puts s
end
r = 1..2
for i in 1..2
  r = r.size..5
  for j in r
    puts j
  end
end
x : S = :off
x = S.on(1) if x == S.off
puts x
y = x == :off ? 1..2 : 3..4
puts y"##;
    same_done("case_in_a_loop", source);
}

#[test]
fn value_that_never_appears() {
    let source = r##"x = panic("a")
case x
in 1 then puts 1
in :a then puts 3
in _ then puts 2
end"##;
    same_panic("case_after_a_panic", source, "1:5", "a");
    let source = r##"enum E
  a(x : Int)
end
def g(n : Int) : E
  E.a(panic("a"))
end
case g(1)
in :a(x) then puts x
end"##;
    same_panic("variant_after_a_panic", source, "5:7", "a");
}
