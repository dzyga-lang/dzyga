//! Ветки `in` в `def` и `case`.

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
    panic \"свой to_s\"
  end
end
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
fn value_is_computed_once() {
    shows(
        "def load : Int\n  puts \"load\"\n  3\nend
case load()\n  in 1 then puts 1\n  in 2 then puts 2\n  in 3 then puts 3\nend",
        "load\n3\n",
    );
}

#[test]
fn branches_in_def() {
    for (code, expected) in [
        (
            "class A\n  name : String\n  def greet(times : Int) : String\n    in 0 then \"молчу\"\n    in _ then name\n  end\nend
a = A.new(name: \"Аня\")\nputs a.greet(0), a.greet(1)",
            "молчу\nАня\n",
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
  def v=(n : Int)\n    in 0 then puts \"ноль\"\n    in n then puts n\n  end\nend
a = A.new\nputs A.f(0), A.f(5), a + 0, a + 5\na.v = 0\na.v = 5",
            "1\n5\n1\n5\nноль\n5\n",
        ),
        (
            "def f(_ : Int, _ : Int) : Int\n  in 1, 2 then 12\n  in 2, 1 then 21\nend\nputs f(1, 2), f(2, 1)",
            "12\n21\n",
        ),
        // Параметр, который видит лямбда, лежит в ячейке.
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
            "s = Status.ok\ntext = case s\n  in :ok then \"зелёный\"\n  in :error then \"красный\"\nend\nputs text",
            "зелёный\n",
        ),
        (
            "def rate(n : Int) : Float\n  in _ then 1\nend
def flip(s : Status) : Status\n  in :ok then :error\nend\nputs rate(5), [flip(:ok)]",
            "1.0\n[error]\n",
        ),
        (
            "def show(n : Int)\n  in _ then 5\nend\nputs [show(1)]",
            "[nil]\n",
        ),
        ("puts [case 1\n  in 1\nend]", "[nil]\n"),
        (
            "n = 0\nwhile true\n  n += 1\n  case n\n    in 2 then next\n    in 4 then break\n    in _ then puts n\n  end\nend\nputs \"конец\"",
            "1\n3\nконец\n",
        ),
        (
            "def f(n : Int) : Int\n  in 0\n    return 7\n  in _\n    [n].each { |v| return v }\n    0\nend\nputs f(0), f(5)",
            "7\n5\n",
        ),
        (
            "puts [1, 2].map { |v|\n  case v\n    in 1 then \"один\"\n    in _ then \"много\"\n  end\n}",
            "[\"один\", \"много\"]\n",
        ),
    ] {
        shows(code, expected);
    }
}

#[test]
fn no_branch() {
    panics(
        "n = 5\ncase n\n  in 0 then \"ноль\"\nend",
        "case",
        "в `case` ни одна ветка `in` не подошла: 5",
    );
    panics(
        "def report(s : Status, t : String)\n  in :error, _ then 1\nend\nreport(:ok, \"диск\")",
        "def",
        "в `report` ни одна ветка `in` не подошла: ok, \"диск\"",
    );
    panics(
        "case User.new\n  in _ : User if false then 1\nend",
        "case",
        "в `case` ни одна ветка `in` не подошла: User()",
    );
    panics(
        "a = [1]\nfor _ in 1..1000\n  a = [a]\nend\ncase a\n  in _ if false then 1\nend",
        "case",
        "в `case` ни одна ветка `in` не подошла: `Array`",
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
        // Условие ветки, которая не подошла, меняло свою копию.
        (
            "def spoil(p : Point) : Bool\n  p.x = 5\n  false\nend\np = Point.new(x: 1)\ncase p\n  in q if spoil(q) then 1\n  in Point(x:) then puts x\nend",
            "1\n",
        ),
        ("case nil\n  in v then puts [v]\nend", "[nil]\n"),
    ] {
        shows(code, expected);
    }
}

#[test]
fn literals() {
    for (code, expected) in [
        (
            "puts [-1, 0.0].map { |v|\n  case v\n    in -1 then \"минус\"\n    in 0 then \"ноль\"\n  end\n}",
            "[\"минус\", \"ноль\"]\n",
        ),
        (
            "case nil\n  in 0 then puts \"ноль\"\n  in \"a\" then 1\n  in true then 1\n  in _ then puts \"другое\"\nend",
            "другое\n",
        ),
        (
            "case false\n  in true then puts 1\n  in false then puts 2\nend",
            "2\n",
        ),
        (
            "def describe(number : Int?) : String\n  in nil then \"не число\"\n  in 0 then \"ноль\"\n  in n then \"число #{n}\"\nend
puts describe(\"abc\".to_i), describe(\"0\".to_i), describe(\"42\".to_i)",
            "не число\nноль\nчисло 42\n",
        ),
    ] {
        shows(code, expected);
    }
    panics(
        "case 5\n  in \"сеть\" then 1\nend",
        "\"сеть\"",
        "ветка `in` ждёт `String`, а здесь `Int`",
    );
}

#[test]
fn variants() {
    for (code, expected) in [
        (
            "for p in [Payment.paid(0), Payment.paid(5), Payment.pending]\n  case p\n    in :paid(0) then puts \"даром\"
    in :paid(_) then puts \"платно\"\n    in :pending then puts \"ждём\"\n  end\nend",
            "даром\nплатно\nждём\n",
        ),
        (
            "mode = :fast\nputs case mode\n  in :slow then 1\n  in :fast then 2\nend",
            "2\n",
        ),
        (
            "def text(s : Status?) : String\n  in :ok then \"да\"\n  in _ then \"нет\"\nend\nputs text(nil), text(:ok)",
            "нет\nда\n",
        ),
    ] {
        shows(code, expected);
    }
    panics(
        "p = Payment.pending\ncase p\n  in :paid then 1\nend",
        ":paid",
        "у варианта `paid` данных 1, а в ветке их 0, пиши `:paid(_)`",
    );
    panics(
        "p = Payment.pending\ncase p\n  in :payed then 1\nend",
        ":payed",
        "в `enum Payment` нет варианта `payed`",
    );
    panics(
        "n = 5\ncase n\n  in :ok then 1\nend",
        ":ok",
        "ветка `in` ждёт вариант `:ok`, а здесь `Int`",
    );
    panics(
        "s = :paid\ncase s\n  in :paid(v) then v\nend",
        ":paid(v)",
        "`:paid` здесь обычный символ, данных у него нет, а в ветке их 1",
    );
}

#[test]
fn structs() {
    for (code, expected) in [
        (
            "case Point.new(x: 0, y: 5)\n  in Point(x: 1) then puts 1\n  in Point(x: 0) then puts 0\nend",
            "0\n",
        ),
        (
            "case nil\n  in Point(x: 0) then puts 1\n  in _ then puts 2\nend",
            "2\n",
        ),
    ] {
        shows(code, expected);
    }
    shows(
        "struct Tag\n  name : String\n  def name : String\n    name.strip\n  end\nend
case Tag.new(name: \" a \")\n  in Tag(name: \"a\") then puts \"да\"\nend",
        "да\n",
    );
    panics(
        "case 5\n  in Point(x: 0) then 1\nend",
        "Point(x: 0)",
        "ветка `in` ждёт `Point`, а здесь `Int`",
    );
}

#[test]
fn classes() {
    let which =
        "def which(a : Animal?) : String\n  in _ : Dog then \"пёс\"\n  in a then \"нет\"\nend\n";
    shows(
        &format!("{which}puts which(Dog.new), which(Puppy.new), which(Animal.new), which(nil)"),
        "пёс\nпёс\nнет\nнет\n",
    );
    for (value, name) in [("User.new", "User"), ("5", "Int")] {
        panics(
            &format!("case {value}\n  in d : Dog then 1\nend"),
            "d : Dog",
            &format!("ветка `in` ждёт `Dog`, а здесь `{name}`"),
        );
    }
}

#[test]
fn nested_patterns() {
    shows(
        "case Shape.dot(Point.new(x: 0, y: 5))\n  in :dot(Point(x: 0, y:)) then puts y\nend
case Tree.node(:leaf, Tree.node(:leaf, :leaf))
  in :node(:leaf, :leaf) then puts 1\n  in :node(:leaf, :node(_, _)) then puts 2\nend",
        "5\n2\n",
    );
}

/// Структура лежит в поле или массиве, а не создана рядом с `case`.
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
  in Point(x: 1) then puts \"поле\"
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
case Line.new(from: Point.new(x: 3), owner: Dog.new(name: \"Рекс\"))
  in Line(from: Point(x: 3, y:), owner: d : Dog) then puts y, d.name
end",
        "1\nполе\n2\n[Point(x: 2, y: 0)]\n0\nРекс\n",
    );
}

#[test]
fn conditions() {
    let check = "def check : Bool\n  puts \"check\"\n  true\nend\n";
    shows(
        &format!(
            "{check}case 5\n  in 0 if check() then puts 1\n  in n if n > 9 then puts 2\n  in _ if check() then puts 3\nend"
        ),
        "check\n3\n",
    );
    shows(
        "case 5\n  in _ if nil then puts 1\n  in _ if 0 then puts 2\nend",
        "2\n",
    );
    panics(
        "case 0\n  in n if 100 / n > 5 then \"мало\"\n  in _ then 1\nend",
        "100 / n",
        "деление на ноль",
    );
}

// `|`

#[test]
fn several_patterns() {
    let size =
        "def size(n : Int) : String\n  in 1 | 2 then \"мало\"\n  in _ then \"другое\"\nend\n";
    shows(
        &format!("{size}puts [1, 2, 3].map {{ |n| size(n) }}"),
        "[\"мало\", \"мало\", \"другое\"]\n",
    );
    shows(
        "for p in [Payment.pending, Payment.paid(5), Payment.failed(\"карта\")]\n  case p\n    in :pending | :failed(_) then puts \"нет денег\"\n    in :paid(_) then puts \"есть\"\n  end\nend",
        "нет денег\nесть\nнет денег\n",
    );
    shows(
        "case Payment.paid(0)\n  in :paid(0 | 1) then puts 1\nend
case Point.new(x: 1, y: 5)\n  in Point(x: 0 | 1) then puts 2\nend",
        "1\n2\n",
    );
    shows(
        "for name in [nil, \"\", \"Аня\"]\n  case name\n    in nil | \"\" then puts \"нет имени\"\n    in _ then puts \"есть\"\n  end\nend",
        "нет имени\nнет имени\nесть\n",
    );
    shows(
        "class Cat < Animal\nend\nfor a in [Dog.new, Animal.new, Cat.new]\n  case a\n    in _ : Cat | _ : Dog then puts \"да\"\n    in _ then puts \"нет\"\n  end\nend",
        "да\nнет\nда\n",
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
        "ветка `in` ждёт `String`, а здесь `Int`",
    );
    shows("case 1\n  in 1 | \"a\" then puts 1\nend", "1\n");
}

#[test]
fn condition_after_several_patterns_runs_once() {
    shows(
        "def check : Bool\n  puts \"check\"\n  false\nend\ncase 2\n  in 1 | 2 | 2..3 if check() then puts 1\n  in _ then puts 2\nend",
        "check\n2\n",
    );
}

// Диапазоны

#[test]
fn ranges_in_branches() {
    let has = |value: &str, range: &str| {
        shows(
            &format!("case {value}\n  in {range} then puts \"да\"\n  in _ then puts \"нет\"\nend"),
            "да\n",
        );
    };
    let misses = |value: &str, range: &str| {
        shows(
            &format!("case {value}\n  in {range} then puts \"да\"\n  in _ then puts \"нет\"\nend"),
            "нет\n",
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
        ("nil", "0.."),
        ("3.5", "1..3"),
    ] {
        misses(value, range);
    }
    shows(
        "def f(n : Int?) : String\n  in 0.. then \"да\"\n  in _ then \"нет\"\nend\nputs f(nil), f(0)",
        "нет\nда\n",
    );
}

#[test]
fn range_and_another_type() {
    for (value, name) in [("\"a\"", "String"), ("1..3", "Range"), (":a", "Symbol")] {
        panics(
            &format!("case {value}\n  in 1..3 then 1\n  in _ then 2\nend"),
            "1..3",
            &format!("ветка `in` ждёт число из `1..3`, а здесь `{name}`"),
        );
    }
}

#[test]
fn range_without_a_start_in_a_branch() {
    shows(
        "def water(t : Int) : String\n  in ..0 then \"лёд\"\n  in _ then \"вода\"\nend
puts water(-7), water(0), water(1)",
        "лёд\nлёд\nвода\n",
    );
    shows(
        "def far(n : Int) : Bool\n  in ..-10 | 10.. then true\n  in _ then false\nend
puts far(-20), far(5), far(20)",
        "true\nfalse\ntrue\n",
    );
    shows(
        "case Payment.paid(0)\n  in :paid(..0) then puts \"да\"\nend",
        "да\n",
    );
    let small = |value: &str, range: &str| {
        format!("case {value}\n  in {range} then puts 1\n  in _ then puts 2\nend")
    };
    shows(&small("0", "...0"), "2\n");
    shows(&small("-0.5", "...0"), "1\n");
    shows(&small("nil", "..5"), "2\n");
    panics(
        &small("\"a\"", "..5"),
        "..5",
        "ветка `in` ждёт число из `..5`, а здесь `String`",
    );
}
