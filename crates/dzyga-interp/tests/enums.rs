//! Variants of `enum`: creating, a symbol instead of a variant, printing and comparing.

mod common;

use common::{check, check_panic};

const TYPES: &str = "enum Payment
  pending
  paid(sum : Int)
  failed(reason : String)
end
enum Status
  ok
  error
end
enum Limit
  speed(value : Float)
end
enum Tree
  leaf
  node(left : Tree, right : Tree)
end
waiting = Payment.pending
";

#[track_caller]
fn shows(code: &str, expected: &str) {
    check(&format!("{TYPES}{code}"), expected);
}

#[track_caller]
fn panics(code: &str, place: &str, message: &str) {
    check_panic(&format!("{TYPES}{code}"), place, message);
}

#[test]
fn enum_below_and_in_a_module() {
    check("puts Status.ok\nenum Status\n  ok\nend", "ok\n");
    check(
        "module Shop\n  enum Status\n    ok\n  end\n  def one : Status\n    Status.ok\n  end\nend
puts Shop::Status.ok == Shop.one",
        "true\n",
    );
}

#[test]
fn creates_variants() {
    shows("puts Payment.paid(100) == Payment.paid(sum: 100)", "true\n");
    shows("puts Payment.pending()", "pending\n");
    shows("puts Limit.speed(3)", "speed(value: 3.0)\n");
}

// A symbol instead of a variant. In an array a variant is shown without a colon.

#[test]
fn symbols_become_variants() {
    for (code, expected) in [
        (
            "p : Payment = :pending\nputs p == Payment.pending, [p]",
            "true\n[pending]\n",
        ),
        ("p : Status = :ok\np = :error\nputs [p]", "[error]\n"),
        (
            "def same(s : Status) : Status\n  puts [s]\n  s\nend\ndef bad : Status\n  :error\nend
class A\n  s : Status = :ok\nend\nputs [same(:ok), bad, A.new.s]",
            "[ok]\n[ok, error, ok]\n",
        ),
        (
            "a : Status? = :ok\nb : Status? = nil\nputs [a, b]",
            "[ok, nil]\n",
        ),
        (
            "all : Array(Status) = [:ok, :error]\nputs all",
            "[ok, error]\n",
        ),
        (
            "s : Status = if true then :ok else :error end\nputs [s]",
            "[ok]\n",
        ),
        (
            "enum Answer\n  done(status : Status)\nend\nputs Answer.done(:ok)",
            "done(status: ok)\n",
        ),
        ("s = :ok\nputs [s]", "[:ok]\n"),
        (
            "f : Status -> Status = ->(s) { puts [s]\n  :error }\nputs [f.call(:ok)]",
            "[ok]\n[error]\n",
        ),
        (
            "f = ->(s : Status) { puts [s] }\n[f].first?.call(:ok)",
            "[ok]\n",
        ),
        (
            "def f(&b : Status -> Status) : Status\n  try b.call(:ok)\nend\nputs [f { |s| puts [s]\n  :error }]",
            "[ok]\n[error]\n",
        ),
    ] {
        shows(code, expected);
    }
}

const ORDER: &str = "class Order
  writable status : Status = :ok
  def mark(status : Status)
    puts [status]
  end
  def show(all : Array(Status))
    puts all
  end
  def +(s : Status) : Status
    s
  end
  def [](s : Status) : Status
    s
  end
  def []=(s : Status, v : Status)
    puts [s, v]
  end
  def last=(s : Status)
    puts [s]
  end
end
struct Card
  status : Status
end
order = Order.new
";

#[test]
fn symbols_through_a_dot() {
    for (code, expected) in [
        ("order.mark(:ok)", "[ok]\n"),
        ("order.mark(status: :ok)", "[ok]\n"),
        ("s = :ok\norder.mark(s)", "[:ok]\n"),
        ("order.show([:ok])", "[ok]\n"),
        ("puts [order + :ok]", "[ok]\n"),
        ("puts [order[:ok]]", "[ok]\n"),
        ("order[:ok] = :error", "[ok, error]\n"),
        ("order.last = :ok", "[ok]\n"),
        ("order.status = :error\nputs [order.status]", "[error]\n"),
        (
            "puts Card.new(status: :ok).with(status: :error)",
            "Card(status: error)\n",
        ),
    ] {
        shows(&format!("{ORDER}{code}"), expected);
    }
    let missing = "TypeError: `enum Status` has no variant `okk`";
    for code in [
        "order.mark(:okk)",
        "order.status = :okk",
        "order + :okk",
        "[->(s : Status) { s }][0].call(:okk)",
    ] {
        let place = code.split(" = ").next().unwrap();
        panics(&format!("{ORDER}{code}"), place, missing);
    }
}

#[test]
fn shows_variants() {
    shows(
        "puts waiting, Payment.paid(100), \"#{Payment.failed(\"card\")}\", waiting.to_s
puts [waiting, Payment.paid(100)]
class Order\n  payment : Payment\nend\nputs Order.new(payment: :pending)
puts Tree.node(:leaf, Tree.node(:leaf, :leaf))",
        "pending\npaid(sum: 100)\nfailed(reason: \"card\")\npending\n[pending, paid(sum: 100)]
Order(payment: pending)\nnode(left: leaf, right: node(left: leaf, right: leaf))\n",
    );
    check(
        "class A\n  def to_s : String\n    \"own\"\n  end\nend\nenum E\n  a(v : A)\nend\nputs E.a(A.new)",
        "a(v: own)\n",
    );
}

#[test]
fn compares_variants() {
    shows(
        "puts Payment.paid(100) == Payment.paid(100), Payment.paid(100) == Payment.paid(70)
puts waiting == Payment.paid(70), waiting != Payment.paid(70)
puts waiting == :pending, :pending == waiting, [waiting].include?(:pending)
puts waiting == nil, Payment.failed(\"a\") == :pending",
        "true\nfalse\nfalse\ntrue\ntrue\ntrue\ntrue\nfalse\nfalse\n",
    );
    check(
        "class A\n  n : Int\n  def ==(other : A) : Bool\n    n == other.n\n  end\n  def hash : Int\n    n.hash\n  end\nend
enum E\n  a(v : A)\nend\nputs E.a(A.new(n: 1)) == E.a(A.new(n: 1)), E.a(A.new(n: 1)) == E.a(A.new(n: 2))",
        "true\nfalse\n",
    );
    let data = "TypeError: variant `paid` has data, it cannot be compared with a symbol. \
                Check it with the branch `in :paid(_)`";
    for (code, message) in [
        ("Payment.paid(100) == :paid", data),
        ("waiting == :paid", data),
        (
            "waiting == :pendng",
            "TypeError: `enum Payment` has no variant `pendng`",
        ),
        (
            "waiting == Status.ok",
            "TypeError: `==` does not work with `Payment` and `Status`",
        ),
        (
            "waiting == 5",
            "TypeError: `==` does not work with `Payment` and `Int`",
        ),
        (
            "Status.ok < Status.error",
            "TypeError: `<` does not work with `Status` and `Status`",
        ),
    ] {
        panics(code, code, message);
    }
}

#[test]
fn data_is_closed() {
    let payment = "payment = Payment.paid(100)\n";
    for (code, place, message) in [
        (
            "payment.sum",
            "payment.sum",
            "NoMethodError: `Payment` has no method `sum`, get the data of a variant with an `in` branch",
        ),
        (
            "payment.sum = 5",
            "payment.sum",
            "NoMethodError: `Payment` has no field `sum`: it is an `enum`, it cannot be changed",
        ),
        (
            "payment.sum.abs",
            "payment.sum",
            "NoMethodError: `Payment` has no method `sum`, get the data of a variant with an `in` branch",
        ),
    ] {
        panics(&format!("{payment}{code}"), place, message);
    }
}

#[test]
fn structs_are_copied_and_arrays_are_shared() {
    check(
        "struct Point\n  x : Int\nend\nenum Shape\n  dot(at : Point)\n  many(all : Array(Int))\nend
p = Point.new(x: 1)\nshape = Shape.dot(p)
case shape\n  in :dot(q) then q.x = 5\n  in :many(_) then puts 0\nend\np.x = 7\nputs shape
items = [1]\nmany = Shape.many(items)
case many\n  in :many(all) then all << 2\n  in :dot(_) then puts 0\nend\nputs items",
        "dot(at: Point(x: 1))\n[1, 2]\n",
    );
}

#[test]
fn long_chain() {
    let chain = "t : Tree = :leaf\nu : Tree = :leaf\nfor _ in 1..100_000
  t = Tree.node(:leaf, t)\n  u = Tree.node(:leaf, u)\nend\n";
    let deep = "RecursionError: variants nested too deep";
    shows(&format!("{chain}puts 1"), "1\n");
    panics(&format!("{chain}puts t"), "puts t", deep);
    panics(&format!("{chain}t == u"), "t == u", deep);
}

#[test]
fn variants_in_constants() {
    shows("START : Status = :ok\nputs START", "ok\n");
    let owner = "class User\n  name : String\nend\nstruct Card\n  user : User\nend
enum Owner\n  one(user : User)\n  card(card : Card)\nend\nu = User.new(name: \"Anya\")\n";
    for code in [
        "BOSS = Owner.one(u)",
        "BOSS = Owner.card(Card.new(user: u))",
        "BOSS = [Owner.one(u)]",
    ] {
        let message = "TypeError: constant `BOSS` cannot hold an object of class `User`";
        check_panic(&format!("{owner}{code}"), code, message);
    }
    // One variant is in several places, but we visit it once.
    shows(
        "t : Tree = :leaf\nfor _ in 1..100\n  t = Tree.node(t, t)\nend\nBIG = t\nputs 1",
        "1\n",
    );
}
