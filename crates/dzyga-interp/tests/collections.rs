//! Collections in an ordinary file and in a dynamic one: the same code gives different answers.

mod common;

use common::{check, check_dynamic, check_dynamic_panic, program};
use dzyga_ir::{Program, Ty, lower};
use dzyga_syntax::parse;

const TYPES: &str = "\
enum Status
  ok
  bad
end
struct Point
  x : Int
  y : Int = 0
  def move(n : Int)
    x += n
  end
  def <=>(other : Point) : Int
    x <=> other.x
  end
end
class User
  name : String
end
class Car
  writable prices : Array(Float) = [1.5]
end
class Order
  def show(all : Array(Status))
    puts all
  end
end
";

/// An ordinary file: it must have no type errors.
#[track_caller]
fn ordinary(code: &str, expected: &str) {
    let source = format!("{TYPES}{code}");
    assert_eq!(lower(&parse(&source).unwrap()).type_errors, [], "{code}");
    check(&source, expected);
}

/// An ordinary file does not run, and a dynamic one gives this output.
#[track_caller]
fn only_dynamic(code: &str, expected: &str) {
    let source = format!("{TYPES}{code}");
    let errors = lower(&parse(&source).unwrap()).type_errors;
    assert!(!errors.is_empty(), "{code}");
    check_dynamic(&source, expected);
}

/// The same with a `panic` in the dynamic one.
#[track_caller]
fn stops(code: &str, place: &str, words: &[&str]) {
    check_dynamic_panic(&format!("{TYPES}{code}"), place, words);
}

#[test]
fn numbers_by_the_type_of_an_element() {
    let car = "car = Car.new(prices: [])\ncar.prices << 3\n";
    let code = format!("{car}car.prices[0] = 4\nputs car.prices");
    ordinary(&code, "[4.0]\n");
    let code = format!("{TYPES}{car}puts car.prices");
    check_dynamic(&code, "[3]\n");

    let code = "prices : Array(Float) = [1.5]\nprices <<= 3\nputs prices";
    ordinary(code, "[1.5, 3.0]\n");
    check_dynamic(code, "[1.5, 3]\n");
    let code = "marks : Array(Float?) = [nil]\nmarks[0] ??= 2\nputs marks";
    ordinary(code, "[2.0]\n");
    check_dynamic(code, "[2]\n");
    let code = "prices : Hash(String, Float) = {}\nprices[\"a\"] = 2\nputs prices";
    ordinary(code, "{\"a\" => 2.0}\n");
    check_dynamic(code, "{\"a\" => 2}\n");

    ordinary("p = [1.5]\np << 3\nputs p", "[1.5, 3.0]\n");
    let code = "ready = true\nprices : Array(Float) = []\nprices << -3\n\
                prices << (ready ? 3 : 4)\nputs prices";
    ordinary(code, "[-3.0, 3.0]\n");
    let code = "prices : Array(Float) = []\nprices << 3 << 4\nprices[0] = 5\nputs prices";
    ordinary(code, "[5.0, 4.0]\n");
    let code = "prices : Array(Float) = []\nprices << 1 + 2\nputs prices";
    only_dynamic(code, "[3]\n");
}

#[test]
fn symbols_by_the_type_of_an_element() {
    let code = "Order.new.show([:ok])";
    ordinary(code, "[ok]\n");
    check_dynamic(&format!("{TYPES}{code}"), "[:ok]\n");
    let code = "all : Set(Status) = Set[]\nall << :ok\nputs all, all.include?(:ok)";
    ordinary(code, "Set[ok]\ntrue\n");
}

#[test]
fn sum_of_an_empty_array_of_floats() {
    let code = "x : Array(Float) = []\nputs x.sum";
    ordinary(code, "0.0\n");
    check_dynamic(code, "0\n");
    ordinary("x : Array(Int) = []\nputs x.sum", "0\n");
    ordinary("x : Array(Float) = [1.5, 2]\nputs x.sum", "3.5\n");
    // A method of the sum.
    let code = "x : Array(Float) = []\ny : Set(Float) = Set[]\nz : Array(Float)? = x\n\
                puts x.sum.round, y.sum.abs, z?.sum.round, (4..3).map { |n| 0.75 }.sum.round";
    ordinary(code, "0\n0.0\n0\n0\n");
}

#[test]
fn sum_of_no_floats_with_a_splat() {
    let code = "x : Array(Float) = []\nputs x.sum(*[]), x.sum(*[]).to_s";
    ordinary(code, "0.0\n0.0\n");
    check_dynamic(code, "0\n0\n");
}

#[test]
fn empty_collection_without_a_type() {
    only_dynamic("x = {}\nx[\"a\"] = 1\nputs x", "{\"a\" => 1}\n");
    only_dynamic("x = Set[]\nx << 1\nputs x", "Set[1]\n");
    only_dynamic("x = []\nx << 1\nputs x", "[1]\n");
}

#[test]
fn array_operations_that_need_the_same_type() {
    stops("[1, \"a\"].sort", "[1, \"a\"].sort", &["`Int`", "`String`"]);
    let users = "items = [Status.ok, Status.bad]\nitems.sort";
    stops(users, "items.sort", &["`Status`"]);
    stops("a = [1]\na << a\nputs a", "puts a", &["deep"]);
    let hash = "a = {\"x\" => 1}\na[\"a\"] = a\nputs a";
    stops(hash, "puts a", &["deep"]);
    let tuple = "t = (0, 1)\nfor _ in 1..10_000\n  t = (t, 1)\nend\nputs t";
    stops(tuple, "puts t", &["deep"]);
    for code in ["(1, 2)[0..1]", "Set[1, 2][0..1]", "(1..5)[0..1]"] {
        stops(code, code, &["`[]`"]);
    }
}

#[test]
fn struct_in_a_hash() {
    let points = "points = {\"a\" => Point.new(x: 1)}\n";
    let code = format!("{points}points[\"a\"].x = 5\nputs points");
    only_dynamic(&code, "{\"a\" => Point(x: 5, y: 0)}\n");
    let code = format!("{points}points[\"b\"].x = 5");
    stops(&code, "points[\"b\"].x", &["`x`", "`nil`"]);
    let code = format!(
        "{points}points[\"a\"]?.move(3)\nputs points, points[\"b\"]?.move(3) == nil
p = points[\"a\"]\np.x = 7 if p\nputs points"
    );
    let shown = "{\"a\" => Point(x: 4, y: 0)}\n";
    ordinary(&code, &format!("{shown}true\n{shown}"));
    let code = "POINTS = {\"a\" => Point.new(x: 0)}\nPOINTS[\"a\"].x = 5";
    stops(code, "POINTS[\"a\"].x", &["constant"]);
}

#[test]
fn compound_assignment_by_a_key() {
    let start = "def next_word : String\n  puts \"key\"\n  \"yes\"\nend\ncounts = {\"yes\" => 2}\n";
    let code = format!("{start}counts[next_word()] += 1\nputs counts");
    only_dynamic(&code, "key\n{\"yes\" => 3}\n");
    let code = "counts : Hash(String, Int) = {}\ncounts[\"a\"] += 1";
    stops(code, "counts[\"a\"] += 1", &["`+`", "`nil`"]);
}

#[test]
fn keys() {
    for (code, place, known, shown) in [
        (
            "x = {[1, 2] => \"a\"}",
            "{[1, 2] => \"a\"}",
            "`Array(Int)`",
            "`Array`",
        ),
        ("x = Set[[1]]", "Set[[1]]", "`Array(Int)`", "`Array`"),
        ("x = Set[Set[1]]", "Set[Set[1]]", "`Set(Int)`", "`Set`"),
        (
            "double : Int -> Int = ->(n) { n }\nx = Set[double]",
            "Set[double]",
            "`Int -> Int`",
            "lambda",
        ),
        (
            "x = Set[(1, [2])]",
            "Set[(1, [2])]",
            "`Array(Int)`",
            "`Array`",
        ),
    ] {
        let source = format!("{TYPES}{code}");
        let errors = lower(&parse(&source).unwrap()).type_errors;
        assert!(errors[0].message.contains(known), "{errors:?}");
        stops(code, place, &[shown]);
    }
    let ages = "ages = {\"Anya\" => 30}\n";
    for code in ["ages[5]", "ages.key?(5)", "ages.delete(5)"] {
        stops(&format!("{ages}{code}"), code, &["`String`", "`Int`"]);
    }
    stops(&format!("{ages}ages[5] = 1"), "ages[5]", &["`String`"]);
    for code in ["Set[1, \"a\"]", "{\"a\" => 1, 2 => 3}"] {
        stops(&format!("x = {code}"), code, &["`String`", "`Int`"]);
    }
    let points = "points = {(0, 1) => \"house\"}\n";
    let code = "points[(\"a\", 1)]";
    stops(&format!("{points}{code}"), code, &["`Int`", "`String`"]);
    let code = "points[(0, 1, 2)]";
    stops(&format!("{points}{code}"), code, &["2", "3"]);
    let code = "counts : Hash(String, Int) = {}\nputs counts[5] == nil";
    only_dynamic(code, "true\n");
}

#[test]
fn splat_in_a_collection() {
    let code = "items = [2]\nx : Array(Float) = [1, *items]\nputs x";
    only_dynamic(code, "[1.0, 2]\n");
    only_dynamic("puts [*(1, \"a\")]", "[1, \"a\"]\n");
    ordinary(
        "puts [*(1, 2)], [*1..3], [*Set[5, 6]]",
        "[1, 2]\n[1, 2, 3]\n[5, 6]\n",
    );
    for (value, ty) in [("5", "`Int`"), ("nil", "`nil`"), ("{\"a\" => 1}", "Hash")] {
        stops(&format!("x = [*{value}]"), &format!("*{value}"), &[ty]);
    }
}

#[test]
fn unpacking() {
    stops("a, b = (1, 2, 3)", "a, b = (1, 2, 3)", &["2", "3"]);
    stops(
        "a, b = [1, 2]",
        "a, b = [1, 2]",
        &["Array", "`a, b, *_ = ...`"],
    );
    stops("a, b = nil", "a, b = nil", &["`nil`"]);
    stops("a, (b, c) = (1, 2)", "(b, c)", &["`Int`"]);
    stops("t = (1, 2)\nt[0]", "t[0]", &["`a, b = t`"]);
    stops("t = (1, 2)\nt.size", "t.size", &["`a, b = t`"]);
    stops("t = (1, 2)\nt[0] = 5", "t[0]", &["`[]=`"]);
}

#[test]
fn symbol_from_a_variable() {
    let code = "def mark(status : Status)\n  puts [status]\nend\ns = :ok\nmark(s)";
    only_dynamic(code, "[:ok]\n");
}

/// The check from `kinds.rs`: a test stops if the compiler is wrong about a type.
#[test]
fn value_of_another_type_is_found() {
    let source = "x = [1]\nputs x";
    let run = |program: &Program| {
        let env = dzyga_interp::Env {
            sources: &dzyga_syntax::Sources::one("a.dzg", source),
            settings: &dzyga_interp::Settings::default(),
            args: Vec::new(),
            input: &mut std::io::empty(),
            out: &mut std::io::sink(),
            errors: &mut std::io::sink(),
        };
        dzyga_interp::run(program, env).is_ok()
    };
    let mut spoiled = program(source);
    assert!(run(&spoiled));
    let floats = spoiled.types.array(Ty::Float);
    let vars = &mut spoiled.functions[Program::MAIN].vars;
    let x = vars.iter_mut().find(|var| var.name.is_some()).unwrap();
    x.ty = floats;
    let stop = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&spoiled)));
    let text = stop.unwrap_err().downcast::<String>().unwrap();
    assert!(text.contains("`Array(Float)`"), "{text}");
}
