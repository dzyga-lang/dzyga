//! `requires`, `ensures` and `invariant`.

use super::*;

/// Functions and a struct with contracts, each one prints when its body runs.
const COMMON: &str = "\
def half(n : Int) : Int
  requires n > 0
  requires n % 2 == 0
  ensures result * 2 == n
  puts \"half\"
  n / 2
end
decorator loud
  around do |call|
    puts \"before\"
    try call.run
  end
end
@loud
def third(n : Int) : Int
  requires n % 3 == 0
  puts \"third\"
  n / 3
end
struct Point
  x : Int
  y : Int = 0
  def self.on(x : Int) : Point
    requires x >= 0
    Point.new(x: x)
  end
  def move(by : Int)
    requires by != 0
    ensures x == old(x) + by
    puts \"move\"
    x += by
  end
  def +(other : Point) : Point
    requires other.x < 100
    ensures result.x == x + other.x
    Point.new(x: x + other.x, y: y + other.y)
  end
  def ==(other : Point) : Bool
    requires other.x != 13
    x == other.x
  end
  def hash : Int
    x
  end
  def [](i : Int) : Int
    requires i == 0 || i == 1
    i == 0 ? x : y
  end
  def <=>(other : Point) : Int
    requires y == other.y
    x <=> other.x
  end
end
struct Line
  k : Int = 1
  from : Point
  to : Point
end
extend Int
  def tens : Int
    requires self % 10 == 0
    self / 10
  end
end
p = Point.on(1)
";

#[test]
fn fine_contracts() {
    let source = format!(
        "{COMMON}puts half(4), third(9), 30.tens\np.move(3)\nputs p + Point.on(5), p == p, p[1], \
         p < Point.on(9)\nputs Line.new(from: p, to: p) == Line.new(from: p, to: p)"
    );
    let output = same_done("contracts_fine", &source);
    let expected = "half\nbefore\nthird\n2\n3\n3\nmove\nPoint(x: 9, y: 0)\ntrue\n0\ntrue\ntrue\n";
    assert_eq!(output, expected);
    let plan = "def half(n : Int) : Int\n  requires n > 0\n  ensures result * 2 <= n\n\n  n / 2\nend\n\n\
                puts half(5)";
    assert_eq!(same_done("contracts_plan", plan), "2\n");
}

/// The body does not run, and the place is the call.
#[test]
fn broken_requires() {
    let line = "Line.new(from: p, to: ";
    for (i, (code, column, name, text)) in [
        ("half(3)", 1, "half", "n % 2 == 0"),
        ("puts 1 + half(-2)", 10, "half", "n > 0"),
        ("third(4)", 1, "third", "n % 3 == 0"),
        ("p.move(0)", 1, "Point.move", "by != 0"),
        ("Point.on(-1)", 1, "Point.on", "x >= 0"),
        ("puts p + Point.new(x: 100)", 6, "Point.+", "other.x < 100"),
        ("puts p == Point.new(x: 13)", 6, "Point.==", "other.x != 13"),
        ("puts p != Point.new(x: 13)", 6, "Point.==", "other.x != 13"),
        (
            &format!("puts {line}p) == {line}Point.new(x: 13))"),
            6,
            "Point.==",
            "other.x != 13",
        ),
        ("puts p[2]", 6, "Point.[]", "i == 0 || i == 1"),
        ("puts p < p.with(y: 1)", 6, "Point.<=>", "y == other.y"),
        ("puts 7.tens", 6, "Int.tens", "self % 10 == 0"),
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!("{COMMON}puts \"start\"\n{code}\n");
        let place = format!("{}:{column}", COMMON.lines().count() + 2);
        let reason = format!("contract of `{name}` is broken: `requires {text}`");
        let name = format!("contracts_requires_{i}");
        same_panic(&name, &source, &place, &reason);
        assert_eq!(same(&name, &source).1, "start\n", "{code}");
    }
}

#[test]
fn broken_requires_inside_other_code() {
    let check = "def check(n : Int) : Bool\n  requires n > 0\n  n > 5\nend\n";
    for (i, (code, place)) in [
        ("def f(n : Int)\n  requires check(n)\nend\nf(0)", "6:12"),
        (
            "def f(n : Int) : Int\n  ensures check(result)\n  n\nend\nputs f(0)",
            "6:11",
        ),
        (
            "def f(n : Int, big : Bool = check(n))\n  requires n >= 0\n  puts big\nend\nf(0)",
            "5:29",
        ),
        (
            "struct P\n  n : Int\n  big : Bool = check(0)\nend\nputs P.new(n: 0)",
            "7:16",
        ),
        ("BIG = check(0)", "5:7"),
    ]
    .into_iter()
    .enumerate()
    {
        let reason = "contract of `check` is broken: `requires n > 0`";
        let source = format!("{check}{code}");
        same_panic(&format!("contracts_inside_{i}"), &source, place, reason);
    }
}

#[test]
fn broken_ensures() {
    let add = "def add(n : Int) : Int\n  ensures result > n\n  puts \"add\"\n";
    for (i, body) in [
        "n",
        "for i in 0..5\n    return i if i == n\n  end\n  n + 1",
        "while true\n    return n - 1 if n > 0\n  end\n  7",
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!("{add}  {body}\nend\nputs \"start\"\nputs add(3)");
        let name = format!("contracts_ensures_{i}");
        let reason = "contract of `add` is broken: `ensures result > n`";
        same_panic(&name, &source, "2:3", reason);
        assert_eq!(same(&name, &source).1, "start\nadd\n");
    }
    // The first broken one stops the program.
    let source = "def f(n : Int)\n  ensures n < 9\n  ensures n < 5\n  ensures n < 3\nend\nf(7)";
    same_panic("contracts_first", source, "3:3", "contract of `f`");
}

#[test]
fn values_in_ensures() {
    let output = same_done(
        "contracts_values",
        &format!(
            "{}struct P\n  x : Int\n  y : Float = 0.5\n  def move(by : Int) : P\n    \
             ensures x == old(x) + by\n    ensures old(self).x == x - by\n    ensures result == self\n    \
             x += by\n    self\n  end\nend\n\
             def after(n : Int) : Int\n  ensures result == n + 1\n  n += 1\n  n\nend\n\
             def positive(n : Float) : Bool\n  ensures result == (old(n) > 0)\n  n > 0\nend\n\
             def grow(w : Wide) : Wide\n  ensures result.a0 == old(w).a0 + 1\n  \
             ensures w.a0 == old(w.a0)\n  w.bump\n  w\nend\n\
             def put(items : borrow mut Array(Int), n : Int)\n  requires n > items.size\n  \
             ensures items.size == old(items.size) + 1\n  ensures items[old(items.size)] == n\n  \
             items << n\nend\n\
             p = P.new(x: 1)\nputs p.move(2), p, after(4), positive(0.5), positive(-1.0)\n\
             w = Wide.new\nputs grow(w).a0, w.a0\nitems = [1]\nput(items, 5)\nput(items, 6)\nputs items",
            wide(40)
        ),
    );
    let point = "P(x: 3, y: 0.5)\n";
    let expected = format!("{point}{point}5\ntrue\nfalse\n1\n0\n[1, 5, 6]\n");
    assert_eq!(output, expected);

    let wrong = "struct Account\n  balance : Int\n  def withdraw(sum : Int)\n    \
                 ensures balance == old(balance) - sum\n    balance -= sum + 1\n  end\nend\n\
                 a = Account.new(balance: 5)\na.withdraw(2)";
    let reason =
        "contract of `Account.withdraw` is broken: `ensures balance == old(balance) - sum`";
    same_panic("contracts_wrong_sum", wrong, "4:5", reason);
}

#[test]
fn old_is_always_computed() {
    let source = "def f(n : Int) : Int\n  requires n >= 0\n  ensures n == 0 || result == old(10 / n)\n  \
                  puts \"body\"\n  10\nend\nputs f(1)\nf(0)";
    same_panic("contracts_old", source, "3:35", "division by zero");
    assert_eq!(same("contracts_old", source).1, "body\n10\n");
}

#[test]
fn panic_in_a_condition() {
    let source = "def f(n : Int)\n  requires 10 / n > 1\nend\nf(5)\nf(0)";
    same_panic("contracts_zero", source, "2:12", "division by zero");
    let source = format!(
        "{HIDE}def f(n : Float) : Float\n  requires n * 2 > 0\n  ensures result * result > 0\n  \
         n * n\nend\nputs f(num(3.0))\nputs f(num(1e100))"
    );
    same_panic("contracts_float", &source, "9:11", "`Float` overflow");
}

#[test]
fn depth_of_contracts() {
    let endless = "def f(n : Int) : Int\n  requires n > 0\n  ensures result > 0\n  f(n + 1) + 1\nend\n\
                   puts f(1)";
    let (code, _, errors) = same("contracts_endless", endless);
    assert_eq!(code, Some(1));
    assert!(errors.contains("recursion is too deep"), "{errors}");

    let common = "def f(n : Int) : Int\n  requires n > 0\n  n\nend\nstruct P\n  x : Int\n  \
                  def move(by : Int = 1) : Int\n    ensures x == old(x) + by\n    x += by\n    x\n  end\n\
                  end\n";
    std::thread::scope(|scope| {
        for (i, call) in ["f(1)", "p.move(2)", "p.move"].into_iter().enumerate() {
            scope.spawn(move || {
                let mut codes = Vec::new();
                for depth in 9994..=9999 {
                    let source = format!(
                        "{common}def down(n : Int) : Int\n  p = P.new(x: 1)\n  n == 0 ? {call} : \
                         down(n - 1)\nend\nputs down({depth})"
                    );
                    codes.push(same(&format!("contracts_depth_{i}"), &source).0);
                }
                assert_eq!((codes[0], codes[5]), (Some(0), Some(1)), "{call}");
            });
        }
    });
}

#[test]
fn condition_of_several_lines() {
    let source = "def f(n : Int)\n  requires n > 0 &&\n    n < 10\nend\nf(20)";
    let reason = "contract of `f` is broken: `requires n > 0 && ...`";
    same_panic("contracts_lines", source, "5:1", reason);
}

#[test]
fn conditions_that_are_not_supported() {
    let soon = "not supported yet";
    let fails = "error Bad\nend\ndef fails(n : Int) : Bool raises Bad\n  n > 0\nend\n";
    let handling = format!("{soon}: handling errors here");
    for (i, (code, place)) in [
        ("requires fails(n) rescue false", "7:12"),
        ("requires n > 0\n  requires fails!(n)", "8:12"),
        ("ensures fails!(old(n))", "7:11"),
        ("ensures old(fails!(n)) && n > 0", "7:15"),
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!("{fails}def f(n : Int)\n  {code}\nend\nf(1)");
        let name = format!("contracts_errors_{i}");
        check_errors(&name, &source, &[(place, &handling)]);
    }
    for (i, (code, place)) in [
        ("requires (n > 0 ? \"a\" : \"b\") == \"a\"", "2:21"),
        ("requires n > 0 && [\"a\"].size > 0", "2:22"),
        ("ensures old(\"a\") == \"a\"", "2:11"),
    ]
    .into_iter()
    .enumerate()
    {
        let folder = save(
            &format!("contracts_soon_{i}"),
            &format!("def f(n : Int)\n  {code}\nend\nf(1)"),
        );
        let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
        assert_eq!(code, Some(1));
        let expected = format!("a.dzg:{place}: {soon}");
        assert!(errors.contains(&expected), "{errors}");
    }
    let source = "def f(n : Int)\n  requires [n].map { |i| \"a\" }.size > 0\nend\nputs 1";
    assert_eq!(same_done("contracts_unused", source), "1\n");
}

#[test]
fn invariant_waits_for_classes() {
    let class = "class Account\n  balance : Int = 0\n  invariant balance >= 0\n  \
                 def self.half(n : Int) : Int\n    requires n > 0\n    n / 2\n  end\nend\n";
    let source = format!("{class}puts Account.half(4)");
    assert_eq!(same_done("contracts_class", &source), "2\n");
    let expected = [("9:1", "not supported yet: an object of `Account`")];
    check_errors(
        "contracts_object",
        &format!("{class}Account.new"),
        &expected,
    );
}
