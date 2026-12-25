//! `in` branches in `def` and `case`.

mod common;

use common::{check, check_dynamic, check_dynamic_panic, check_panic};

const TYPES: &str = "enum Payment
  pending
  paid(sum : Int)
  failed(reason : String)
end
enum Status
  ok
  error
end
enum Tree
  leaf
  node(left : Tree, right : Tree)
end
struct Point
  x : Int
  y : Int = 0
end
enum Shape
  dot(at : Point)
end
class Animal
  name : String = \"\"
end
class Dog < Animal
end
class Puppy < Dog
end
class User
  def to_s : String
    panic \"own to_s\"
  end
end
";

#[track_caller]
fn shows(code: &str, expected: &str) {
    check(&format!("{TYPES}{code}"), expected);
}

/// In an ordinary file the compiler does not let this run.
#[track_caller]
fn shows_dynamic(code: &str, expected: &str) {
    check_dynamic(&format!("{TYPES}{code}"), expected);
}

/// The same for a program that stops.
#[track_caller]
fn panics(code: &str, place: &str, message: &str) {
    check_dynamic_panic(&format!("{TYPES}{code}"), place, &[message]);
}

#[test]
fn value_is_computed_once() {
    shows(
        "def load : Int\n  puts \"load\"\n  3\nend
case load()\n  in 1 then puts 1\n  in 2 then puts 2\n  in 3 then puts 3\n  in _ then puts 4\nend",
        "load\n3\n",
    );
}

#[test]
fn branches_in_def() {
    for (code, expected) in [
        (
            "class A\n  name : String\n  def greet(times : Int) : String\n    in 0 then \"silent\"\n    in _ then name\n  end\nend
a = A.new(name: \"Anya\")\nputs a.greet(0), a.greet(1)",
            "silent\nAnya\n",
        ),
        (
            "def size(n : Int) : Int\n  in _ then n * 2\nend\nputs size(4)",
            "8\n",
        ),
        (
            "def run(n : Int, &block : Int -> Int) : Int\n  in 0 then 0\n  in x then try block.call(x)\nend
puts run(3) { |v| v + 1 }",
            "4\n",
        ),
        (
            "class A\n  def self.f(n : Int) : Int\n    in 0 then 1\n    in n then n\n  end
  def +(n : Int) : Int\n    in 0 then 1\n    in n then n\n  end
  def v=(n : Int)\n    in 0 then puts \"zero\"\n    in n then puts n\n  end\nend
a = A.new\nputs A.f(0), A.f(5), a + 0, a + 5\na.v = 0\na.v = 5",
            "1\n5\n1\n5\nzero\n5\n",
        ),
        (
            "def f(_ : Int, _ : Int) : Int\n  in 1, 2 then 12\n  in 2, 1 then 21\n  in _, _ then 0\nend\nputs f(1, 2), f(2, 1)",
            "12\n21\n",
        ),
        // A parameter that a lambda sees is in a cell.
        (
            "def f(n : Int) : (() -> Int)\n  in 0 then ->() { n + 1 }\n  in _ then ->() { n }\nend
puts f(0).call, f(5).call",
            "1\n5\n",
        ),
    ] {
        shows(code, expected);
    }
}

#[test]
fn results() {
    for (code, expected) in [
        (
            "s = Status.ok\ntext = case s\n  in :ok then \"green\"\n  in :error then \"red\"\nend\nputs text",
            "green\n",
        ),
        (
            "def rate(n : Int) : Float\n  in _ then 1\nend
def flip(s : Status) : Status\n  in :ok then :error\n  in :error then :ok\nend\nputs rate(5), [flip(:ok)]",
            "1.0\n[error]\n",
        ),
        (
            "def show(n : Int)\n  in _ then 5\nend\nputs show(1) == nil",
            "true\n",
        ),
        (
            "def half(n : Int) : Float\n  in 0 then 1\n  in _ then n / 2.0\nend\nputs half(0), half(3)",
            "1.0\n1.5\n",
        ),
        // The compiler only warns about a branch that never runs.
        (
            "case 7\n  in _ then puts 1\n  in 7 then puts 2\nend",
            "1\n",
        ),
        ("x = case 1\n  in _\nend\nputs x == nil", "true\n"),
        (
            "n = 0\nwhile true\n  n += 1\n  case n\n    in 2 then next\n    in 4 then break\n    in _ then puts n\n  end\nend\nputs \"end\"",
            "1\n3\nend\n",
        ),
        (
            "def f(n : Int) : Int\n  in 0\n    return 7\n  in _\n    [n].each { |v| return v }\n    0\nend\nputs f(0), f(5)",
            "7\n5\n",
        ),
        (
            "puts [1, 2].map { |v|\n  case v\n    in 1 then \"one\"\n    in _ then \"many\"\n  end\n}",
            "[\"one\", \"many\"]\n",
        ),
    ] {
        shows(code, expected);
    }
}

#[test]
fn no_branch() {
    panics(
        "n = 5\ncase n\n  in 0 then \"zero\"\nend",
        "case",
        "no `in` branch matched in `case`: 5",
    );
    panics(
        "def report(s : Status, t : String)\n  in :error, _ then 1\nend\nreport(:ok, \"disk\")",
        "def",
        "no `in` branch matched in `report`: ok, \"disk\"",
    );
    panics(
        "case User.new\n  in _ : User if false then 1\nend",
        "case",
        "no `in` branch matched in `case`: User()",
    );
    panics(
        "a = [1]\nfor _ in 1..1000\n  a = [a]\nend\ncase a\n  in _ if false then 1\nend",
        "case",
        "no `in` branch matched in `case`: `Array`",
    );
}

#[test]
fn names() {
    for (code, expected) in [
        (
            "def f(text : String, n : Int) : String\n  in _, text then \"#{text}\"\nend\nputs f(\"a\", 5)",
            "5\n",
        ),
        (
            "total = 5\ncase 7\n  in total then puts total\nend\nputs total",
            "7\n5\n",
        ),
        (
            "all = [1, 2].map { |v|\n  case v\n    in n then ->() { n }\n  end\n}\nputs all[0].call, all[1].call",
            "1\n2\n",
        ),
        (
            "p = Point.new(x: 1)\ncase p\n  in q then q.x = 5\nend\nputs p.x",
            "1\n",
        ),
        ("case nil\n  in v then puts v == nil\nend", "true\n"),
    ] {
        shows(code, expected);
    }
    // The condition of a branch that did not match changed its own copy.
    shows_dynamic(
        "def spoil(p : Point) : Bool\n  p.x = 5\n  false\nend\np = Point.new(x: 1)\ncase p\n  in q if spoil(q) then 1\n  in Point(x:) then puts x\nend",
        "1\n",
    );
}

#[test]
fn literals() {
    for (code, expected) in [
        (
            "case -1\n  in -1 then puts \"minus\"\n  in 0 then puts \"zero\"\n  in _ then puts \"other\"\nend",
            "minus\n",
        ),
        (
            "case 0.0\n  in -1 then puts \"minus\"\n  in 0 then puts \"zero\"\n  in _ then puts \"other\"\nend",
            "zero\n",
        ),
        (
            "def f(n : Int?) : String\n  in 0 then \"zero\"\n  in _ then \"other\"\nend\nputs f(nil)",
            "other\n",
        ),
        (
            "case false\n  in true then puts 1\n  in false then puts 2\nend",
            "2\n",
        ),
        (
            "def describe(number : Int?) : String\n  in nil then \"not a number\"\n  in 0 then \"zero\"\n  in n then \"number #{n}\"\nend
puts describe(\"abc\".to_i), describe(\"0\".to_i), describe(\"42\".to_i)",
            "not a number\nzero\nnumber 42\n",
        ),
    ] {
        shows(code, expected);
    }
    shows_dynamic(
        "case nil\n  in 0 then puts \"zero\"\n  in \"a\" then 1\n  in true then 1\n  in _ then puts \"other\"\nend",
        "other\n",
    );
    panics(
        "case 5\n  in \"network\" then 1\nend",
        "\"network\"",
        "the `in` branch expects `String`, found `Int`",
    );
}

#[test]
fn variants() {
    for (code, expected) in [
        (
            "for p in [Payment.paid(0), Payment.paid(5), Payment.pending]\n  case p\n    in :paid(0) then puts \"free\"
    in :paid(_) then puts \"paid\"\n    in :pending then puts \"waiting\"\n    in :failed(_) then puts \"failed\"\n  end\nend",
            "free\npaid\nwaiting\n",
        ),
        (
            "mode = :fast\nputs case mode\n  in :slow then 1\n  in :fast then 2\n  in _ then 3\nend",
            "2\n",
        ),
        (
            "def text(s : Status?) : String\n  in :ok then \"yes\"\n  in _ then \"no\"\nend\nputs text(nil), text(:ok)",
            "no\nyes\n",
        ),
    ] {
        shows(code, expected);
    }
    panics(
        "p = Payment.pending\ncase p\n  in :paid then 1\nend",
        ":paid",
        "variant `paid` has data: 1, but the branch has: 0, write `:paid(_)`",
    );
    panics(
        "p = Payment.pending\ncase p\n  in :payed then 1\nend",
        ":payed",
        "`enum Payment` has no variant `payed`",
    );
    panics(
        "n = 5\ncase n\n  in :ok then 1\nend",
        ":ok",
        "the `in` branch expects variant `:ok`, found `Int`",
    );
    panics(
        "s = :paid\ncase s\n  in :paid(v) then v\nend",
        ":paid(v)",
        "`:paid` is a plain symbol here, it has no data, but the branch has data: 1",
    );
}

#[test]
fn structs() {
    for (code, expected) in [
        (
            "case Point.new(x: 0, y: 5)\n  in Point(x: 1) then puts 1\n  in Point(x: 0) then puts 0\n  in _ then puts 2\nend",
            "0\n",
        ),
        (
            "def f(p : Point?) : Int\n  in Point(x: 0) then 1\n  in _ then 2\nend\nputs f(nil)",
            "2\n",
        ),
    ] {
        shows(code, expected);
    }
    shows_dynamic(
        "case nil\n  in Point(x: 0) then puts 1\n  in _ then puts 2\nend",
        "2\n",
    );
    shows(
        "struct Tag\n  name : String\n  def name : String\n    name.strip\n  end\nend
case Tag.new(name: \" a \")\n  in Tag(name: \"a\") then puts \"yes\"\n  in _ then puts \"no\"\nend",
        "yes\n",
    );
    panics(
        "case 5\n  in Point(x: 0) then 1\nend",
        "Point(x: 0)",
        "the `in` branch expects `Point`, found `Int`",
    );
}

#[test]
fn classes() {
    let which =
        "def which(a : Animal?) : String\n  in _ : Dog then \"dog\"\n  in a then \"no\"\nend\n";
    shows(
        &format!("{which}puts which(Dog.new), which(Puppy.new), which(Animal.new), which(nil)"),
        "dog\ndog\nno\nno\n",
    );
    for (value, name) in [("User.new", "User"), ("5", "Int")] {
        panics(
            &format!("case {value}\n  in d : Dog then 1\nend"),
            "d : Dog",
            &format!("the `in` branch expects `Dog`, found `{name}`"),
        );
    }
}

#[test]
fn nested_patterns() {
    shows(
        "case Shape.dot(Point.new(x: 0, y: 5))\n  in :dot(Point(x: 0, y:)) then puts y\n  in _ then puts 0\nend
case Tree.node(:leaf, Tree.node(:leaf, :leaf))
  in :node(:leaf, :leaf) then puts 1\n  in :node(:leaf, :node(_, _)) then puts 2\n  in _ then puts 3\nend",
        "5\n2\n",
    );
}

/// The struct is in a field or an array, not created next to the `case`.
#[test]
fn structs_from_fields_and_arrays() {
    shows(
        "class Home
  at : Point
  def show
    case at
      in Point(x:) then puts x
    end
  end
end
struct Line
  from : Point
  owner : Animal
end
home = Home.new(at: Point.new(x: 1))
home.show
case home.at
  in Point(x: 1) then puts \"field\"
  in _ then puts \"no\"
end
points = [Point.new(x: 2)]
case points[0]
  in Point(x:) then puts x
end
for p in points
  case p
    in q then q.x = 9
  end
end
puts points
case Line.new(from: Point.new(x: 3), owner: Dog.new(name: \"Rex\"))
  in Line(from: Point(x: 3, y:), owner: d : Dog) then puts y, d.name
  in _ then puts \"no\"
end",
        "1\nfield\n2\n[Point(x: 2, y: 0)]\n0\nRex\n",
    );
}

#[test]
fn conditions() {
    let check = "def check : Bool\n  puts \"check\"\n  true\nend\n";
    shows_dynamic(
        &format!(
            "{check}case 5\n  in 0 if check() then puts 1\n  in n if n > 9 then puts 2\n  in _ if check() then puts 3\nend"
        ),
        "check\n3\n",
    );
    for (value, shown) in [(5, "few\n"), (50, "many\n")] {
        shows_dynamic(
            &format!(
                "puts case {value}\n  in n unless n > 9 then \"few\"\n  in _ then \"many\"\nend"
            ),
            shown,
        );
    }
    shows_dynamic(
        "case 5\n  in _ if nil then puts 1\n  in _ if 0 then puts 2\nend",
        "2\n",
    );
    check_panic(
        "case 0\n  in n if 100 / n > 5 then \"few\"\n  in _ then \"many\"\nend",
        "100 / n",
        "ZeroDivisionError: division by zero",
    );
}

// `|`

#[test]
fn several_patterns() {
    let size = "def size(n : Int) : String\n  in 1 | 2 then \"few\"\n  in _ then \"other\"\nend\n";
    shows(
        &format!("{size}puts [1, 2, 3].map {{ |n| size(n) }}"),
        "[\"few\", \"few\", \"other\"]\n",
    );
    shows(
        "for p in [Payment.pending, Payment.paid(5), Payment.failed(\"card\")]\n  case p\n    in :pending | :failed(_) then puts \"no money\"\n    in :paid(_) then puts \"found\"\n  end\nend",
        "no money\nfound\nno money\n",
    );
    shows(
        "case Payment.paid(0)\n  in :paid(0 | 1) then puts 1\n  in _ then puts 0\nend
case Point.new(x: 1, y: 5)\n  in Point(x: 0 | 1) then puts 2\n  in _ then puts 0\nend",
        "1\n2\n",
    );
    shows(
        "for name in [nil, \"\", \"Anya\"]\n  case name\n    in nil | \"\" then puts \"no name\"\n    in _ then puts \"found\"\n  end\nend",
        "no name\nno name\nfound\n",
    );
    shows(
        "class Cat < Animal\nend\nfor a in [Dog.new, Animal.new, Cat.new]\n  case a\n    in _ : Cat | _ : Dog then puts \"yes\"\n    in _ then puts \"no\"\n  end\nend",
        "yes\nno\nyes\n",
    );
    shows(
        "def f(a : Int, b : Int) : Int\n  in 1 | 2, 3 | 4 then 1\n  in _, _ then 0\nend\nputs f(2, 3), f(2, 5), f(5, 3)",
        "1\n0\n0\n",
    );
}

#[test]
fn several_patterns_of_another_type() {
    panics(
        "case 5\n  in 1 | \"a\" then 1\nend",
        "\"a\"",
        "the `in` branch expects `String`, found `Int`",
    );
    shows_dynamic("case 1\n  in 1 | \"a\" then puts 1\nend", "1\n");
}

#[test]
fn condition_after_several_patterns_runs_once() {
    shows_dynamic(
        "def check : Bool\n  puts \"check\"\n  false\nend\ncase 2\n  in 1 | 2 | 2..3 if check() then puts 1\n  in _ then puts 2\nend",
        "check\n2\n",
    );
}

// Ranges

#[test]
fn ranges_in_branches() {
    let has = |value: &str, range: &str| {
        shows(
            &format!("case {value}\n  in {range} then puts \"yes\"\n  in _ then puts \"no\"\nend"),
            "yes\n",
        );
    };
    let misses = |value: &str, range: &str| {
        shows(
            &format!("case {value}\n  in {range} then puts \"yes\"\n  in _ then puts \"no\"\nend"),
            "no\n",
        );
    };
    for (value, range) in [
        ("3", "3..9"),
        ("9", "3..9"),
        ("1000", "10.."),
        ("10", "10..."),
        ("-3", "-5..-1"),
        ("2.5", "1..3"),
        ("9223372036854775807", "0..9223372036854775807"),
        ("-9223372036854775808", "-9223372036854775808..0"),
    ] {
        has(value, range);
    }
    for (value, range) in [
        ("10", "3..9"),
        ("9", "3...9"),
        ("3", "5..1"),
        ("3.5", "1..3"),
    ] {
        misses(value, range);
    }
    shows(
        "def f(n : Int?) : String\n  in 0.. then \"yes\"\n  in _ then \"no\"\nend\nputs f(nil), f(0)",
        "no\nyes\n",
    );
}

#[test]
fn range_and_another_type() {
    for (value, name) in [("\"a\"", "String"), ("1..3", "Range"), (":a", "Symbol")] {
        panics(
            &format!("case {value}\n  in 1..3 then 1\n  in _ then 2\nend"),
            "1..3",
            &format!("the `in` branch expects a number from `1..3`, found `{name}`"),
        );
    }
}

#[test]
fn range_without_a_start_in_a_branch() {
    shows(
        "def water(t : Int) : String\n  in ..0 then \"ice\"\n  in _ then \"water\"\nend
puts water(-7), water(0), water(1)",
        "ice\nice\nwater\n",
    );
    shows(
        "def far(n : Int) : Bool\n  in ..-10 | 10.. then true\n  in _ then false\nend
puts far(-20), far(5), far(20)",
        "true\nfalse\ntrue\n",
    );
    shows(
        "case Payment.paid(0)\n  in :paid(..0) then puts \"yes\"\n  in _ then puts \"no\"\nend",
        "yes\n",
    );
    let small = |value: &str, range: &str| {
        format!("case {value}\n  in {range} then puts 1\n  in _ then puts 2\nend")
    };
    shows(&small("0", "...0"), "2\n");
    shows(&small("-0.5", "...0"), "1\n");
    shows_dynamic(&small("nil", "..5"), "2\n");
    shows_dynamic(&small("nil", "0.."), "2\n");
    panics(
        &small("\"a\"", "..5"),
        "..5",
        "the `in` branch expects a number from `..5`, found `String`",
    );
}
