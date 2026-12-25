//! Types of arrays, `Hash`, `Set` and tuples.

use dzyga_ir::lower;
use dzyga_syntax::parse;

const CLASSES: &str = "\
class User
  name : String
end
class Admin < User
end
class Animal
end
class Dog < Animal
end
class Cat < Animal
end
struct Point
  x : Int = 0
  def move(n : Int)
    x += n
  end
end
";

const START: &str = "\
ages : Hash(String, Int) = {}
items : Array(Int) = [2]
";

/// Type errors: the code each one points at and its text.
fn errors(source: &str) -> Vec<(String, String)> {
    let lowered = lower(&parse(source).unwrap_or_else(|e| panic!("{source}: {e:?}")));
    if let Err(e) = lowered.program {
        panic!("{source}: {e:?}");
    }
    let errors = lowered.type_errors.into_iter();
    let errors = errors.map(|e| (source[e.span.start..e.span.end].to_string(), e.message));
    errors.collect()
}

/// The code has the only error, it points at `place`, and its text has all the `words`.
#[track_caller]
fn wrong(code: &str, place: &str, words: &[&str]) {
    let found = errors(&format!("{CLASSES}{START}{code}"));
    let [(at, message)] = &found[..] else {
        panic!("{code}: {found:?}");
    };
    assert_eq!(at, place, "{code}: {message}");
    for word in words {
        assert!(message.contains(word), "{code}: {message}");
    }
}

#[track_caller]
fn right(code: &str) {
    assert_eq!(errors(&format!("{CLASSES}{START}{code}")), [], "{code}");
}

// Types of collections

#[test]
fn empty_collections() {
    wrong("x = {}", "{}", &["`x : Hash(String, Int) = {}`"]);
    wrong("x = Set[]", "Set[]", &["`x : Set(Int) = Set[]`"]);
    wrong("x = []", "[]", &["`items : Array(Int) = []`"]);
    right("rest : Array(Int)? = nil\nputs items == [], rest ?? [], [] == items\nputs(*[])");
    right("x : Set(Int) = Set[]\ny : Hash(String, Int) = {}\nx = Set[]\ny = {}\nputs x == Set[]");
    wrong("x = [nil]", "nil", &["write it", "Array("]);
    wrong("x = Set[nil]", "nil", &["write it", "Set("]);
    wrong("x = {\"a\" => nil}", "nil", &["write it", "Hash("]);
    right("x : Array(Int?) = [nil]");
}

#[test]
fn splat_inside_a_collection() {
    wrong(
        "x : Array(Float) = [1, *items]",
        "items",
        &["`Float`", "`Int`"],
    );
    right("y = [1, *items]\nz : Int = y[0]");
    wrong("y = [\"a\", *items]", "items", &["`String`", "`Int`"]);
    right("y = Set[1, *items]\nz : Set(Int) = y");
}

#[test]
fn elements_of_different_types() {
    wrong("x = [Dog.new, Cat.new]", "Cat.new", &["`Dog`", "`Cat`"]);
    wrong(
        "x = {\"a\" => 1, \"b\" => \"c\"}",
        "\"c\"",
        &["`Int`", "`String`"],
    );
    wrong("x = {\"a\" => 1, 2 => 1}", "2", &["`String`", "`Int`"]);
    wrong("x = [1, \"a\"]", "\"a\"", &["`Int`", "`String`"]);
    wrong("x = Set[1, \"a\"]", "\"a\"", &["`Int`", "`String`"]);
    right("x : Array(Animal) = [Dog.new, Cat.new]");
    // One of the types is the common one, as in branches of `if`.
    right("x = [Animal.new, Cat.new]\ny : Animal = x[0]");
}

#[test]
fn collection_fits_only_the_same_type() {
    let walk = "def walk(pets : Array(Animal))\n  puts pets.size\nend\ndogs = [Dog.new]\n";
    let names = ["`Array(Animal)`", "`Array(Dog)`"];
    wrong(&format!("{walk}walk(dogs)"), "dogs", &names);
    right(&format!("{walk}walk([Dog.new])"));
    wrong(
        "x : Hash(String, Float) = ages",
        "ages",
        &["`Hash(String, Float)`", "`Hash(String, Int)`"],
    );
    wrong(
        "s = Set[1]\nx : Set(Float) = s",
        "s",
        &["`Set(Float)`", "`Set(Int)`"],
    );
}

#[test]
fn nil_among_elements() {
    wrong("x = [1, nil]\ny : Int = x[0]", "x[0]", &["`Int`", "`Int?`"]);
    right("x = [nil, 1]\ny : Int? = x[0]");
}

#[test]
fn tuples_fit_part_by_part() {
    right("def f : (User, Int)\n  (Admin.new(name: \"Anya\"), 1)\nend");
    right("a = (Admin.new(name: \"Anya\"), 1)\nb : (User, Int?) = a");
    wrong(
        "def f : (Int, Int)\n  (1, 2, 3)\nend",
        "(1, 2, 3)",
        &["`(Int, Int)`", "`(Int, Int, Int)`"],
    );
    wrong("x : (Int, String) = (1, 2)", "2", &["`String`", "`Int`"]);
}

#[test]
fn array_inside_itself() {
    wrong("a = [1]\na << a", "a", &["`Int`", "`Array(Int)`"]);
}

// Index of a string

#[test]
fn index_and_slice_of_a_string() {
    let text = "text = \"abc\"\n";
    wrong(
        &format!("{text}x : Int = text[0]"),
        "text[0]",
        &["`Int`", "`String`"],
    );
    right(&format!("{text}y : String = text[0..1]"));
    wrong(
        &format!("{text}text[0] = \"b\""),
        "text[0]",
        &["`[]=`", "`String`"],
    );
}

// Elements

#[test]
fn key_of_another_type() {
    for (code, place) in [
        ("ages[5]", "5"),
        ("ages[5] = 1", "5"),
        ("ages.key?(5)", "5"),
        ("ages.delete(5)", "5"),
    ] {
        wrong(code, place, &["`String`", "`Int`"]);
    }
}

#[test]
fn key_is_looked_for_through_equality() {
    let marks = "marks : Hash(Float, String) = {}\nn = 1\n";
    right(&format!("{marks}puts marks[n], marks[nil]"));
    right(&format!("{marks}marks[1] = \"b\""));
    wrong(&format!("{marks}marks[n] = \"b\""), "n", &["`.to_f`"]);
}

#[test]
fn value_of_a_hash_can_be_nil() {
    wrong("ages[\"a\"] += 1", "ages[\"a\"] += 1", &["`Int?`", "`??`"]);
    right("ages[\"a\"] = (ages[\"a\"] ?? 0) + 1");
    right("x : Int = ages.delete(\"a\") ?? 0");
}

#[test]
fn struct_in_a_hash() {
    let points = "points : Hash(String, Point) = {}\n";
    wrong(
        &format!("{points}points[\"a\"].x = 5"),
        "points[\"a\"]",
        &["`Point?`"],
    );
    right(&format!("{points}points[\"a\"]?.move(3)"));
}

#[test]
fn slices() {
    right("x : Array(Int) = items[0..1]");
    for code in ["(1, 2)[0]", "(1, 2)[0..1]"] {
        wrong(code, code, &["`(Int, Int)`", "`a, b = t`"]);
    }
    wrong("Set[1][0]", "Set[1][0]", &["`Set(Int)`"]);
    wrong("(1..2)[0]", "(1..2)[0]", &["`Range`"]);
}

// Methods

#[test]
fn methods_of_collections() {
    wrong(
        "[1].sise",
        "[1].sise",
        &["`sise`", "`Array(Int)`", "`size`"],
    );
    wrong("[1].size(1)", "[1].size(1)", &["`size`"]);
    wrong("ages << 1", "ages << 1", &["`<<`", "`Hash(String, Int)`"]);
}

#[test]
fn sort_and_sum() {
    wrong("[true].sort", "[true].sort", &["`sort`", "`Bool`"]);
    wrong("[\"a\"].sum", "[\"a\"].sum", &["`sum`", "`String`"]);
    let users = "users = [User.new(name: \"Anya\")]\n";
    wrong(
        &format!("{users}users.sort"),
        "users.sort",
        &["`sort`", "`User`"],
    );
    let missing = ["`max`", "`<=>`", "`User`"];
    wrong(&format!("{users}users.max"), "users.max", &missing);
    wrong("[1].min(1)", "[1].min(1)", &["`min`"]);
    wrong("x : Int = [1].max", "[1].max", &["`Int?`"]);
    right("x : Int? = [1].max\ny : Int = [1].min!\nputs [\"a\"].max ?? \"\"");
    // The elements must fit the parameter of their `<=>`.
    let cent = "class Money\n  n : Int\n  def <=>(other : CLASS) : Int\n    1\n  end\nend\n\
                class Cent < Money\nend\ncents = [Cent.new(n: 1)]\n";
    for (class, code) in [
        ("Money", "x : Array(Cent) = cents.sort"),
        ("Money", "x : Cent? = cents.min"),
    ] {
        right(&format!("{}{code}", cent.replace("CLASS", class)));
    }
    let other = cent.replace("CLASS", "User");
    wrong(
        &format!("{other}cents.sort"),
        "cents.sort",
        &["`sort`", "`<=>`", "`Cent`"],
    );
    right("x : Int = [1].sum\ny : Float = [1.5].sum\nz : Array(String) = [\"a\"].sort");
}

#[test]
fn search() {
    wrong("[1].include?(\"a\")", "\"a\"", &["`Int`", "`String`"]);
    right("puts [1].include?(1.0), Set[1].include?(1.0)");
}

#[test]
fn first_element() {
    wrong("[1].first + 1", "[1].first", &["`Int?`"]);
    right("x : Int = [1].first! + 1");
}

#[test]
fn equality_of_collections() {
    right("puts [1] == [1.0], (1, nil) == (1, 5), Set[1] == Set[1.5]");
    wrong(
        "[1] == [\"a\"]",
        "[1] == [\"a\"]",
        &["`Array(Int)`", "`Array(String)`"],
    );
}

// Keys

#[test]
fn array_is_not_a_key() {
    for code in [
        "x = {[1, 2] => \"a\"}",
        "x = Set[([1], 2)]",
        "x : Hash(Array(Int), Int) = {}",
    ] {
        let found = errors(code);
        assert_eq!(found.len(), 1, "{code}: {found:?}");
        assert!(found[0].1.contains("`Array(Int)`"), "{code}: {found:?}");
    }
}

#[test]
fn struct_with_its_own_hash_is_a_key() {
    let list = "struct List\n  items : Array(Int)\n";
    let own = "  def hash : Int\n    1\n  end\n";
    let code = "end\nx = {List.new(items: [1]) => 1}";
    right(&format!("{list}{own}{code}"));
    wrong(
        &format!("{list}{code}"),
        "List.new(items: [1])",
        &["`List`", "`items`", "`Array(Int)`"],
    );
    right("x = Set[User.new(name: \"Anya\")]");
}

#[test]
fn variant_with_an_array_is_not_a_key() {
    let pick = "enum Pick\n  many(ids : Array(Int))\nend\nx : Set(Pick) = Set[]";
    wrong(pick, "Pick", &["`many`", "`Array(Int)`"]);
}

// Unpacking and `*`

#[test]
fn number_of_parts() {
    let stats = "def stats(items : Array(Int)) : (Int, Int)\n  (1, 2)\nend\n";
    wrong(
        &format!("{stats}a, b, c = stats(items)"),
        "stats(items)",
        &["2", "3"],
    );
    wrong("a, b = [1, 2]", "[1, 2]", &["`a, b, *_ = ...`"]);
    wrong("a, b = 5", "5", &["`Int`"]);
}

#[test]
fn types_of_parts() {
    wrong(
        "name, age = (\"Anya\", 30)\nage + name",
        "age + name",
        &["`Int`", "`String`"],
    );
    wrong("a, *rest = (1, \"x\", 2)", "*rest", &["`String`", "`Int`"]);
    right("a, *rest = (\"a\", 1, 2)\nx : Array(Int) = rest\ny : String = a");
    right("a, *rest = items\nx : Array(Int) = rest\ny : Int = a");
}

#[test]
fn splat_in_a_call() {
    let pair = "pair = (2, 3)\n";
    let two = "def add(a : Int, b : Int) : Int\n  a + b\nend\n";
    let three = "def add(a : Int, b : Int, c : Int) : Int\n  a + b + c\nend\n";
    right(&format!("{two}{pair}add(*pair)"));
    let found = errors(&format!("{three}{pair}add(*pair)"));
    assert_eq!(found.len(), 1, "{found:?}");
    let log = "def log(*parts : String)\n  puts parts\nend\n";
    wrong(
        &format!("{log}log(*[1, 2])"),
        "*[1, 2]",
        &["`String`", "`Int`"],
    );
    right(&format!("{log}log(*[\"a\"], \"b\")"));
}

// `for`

#[test]
fn names_in_a_loop() {
    let body = |code: &str| format!("for name, age in ages\n  puts {code}\nend");
    wrong(&body("name + 1"), "name + 1", &["`String`", "`Int`"]);
    right(&body("age + 1"));
    right("for x in items\n  y : Int = x\nend\nfor x in Set[1.5]\n  y : Float = x\nend");
}

#[test]
fn unpacking_in_a_loop() {
    let pairs = "pairs = [(\"Anya\", 30)]\n";
    wrong(
        &format!("{pairs}for (name, _) in pairs\n  puts name + 1\nend"),
        "name + 1",
        &["`String`", "`Int`"],
    );
    let found = errors(&format!("{pairs}for (a, b, c) in pairs\n  puts a\nend"));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.contains('3'), "{found:?}");
}

#[test]
fn number_of_names_in_a_loop() {
    wrong(
        "for x in ages\n  puts x\nend",
        "ages",
        &["`for key, value in"],
    );
    let found = errors("for a, b in [1]\n  puts a\nend");
    assert_eq!(found.len(), 1, "{found:?}");
    wrong("for x in 5\n  puts x\nend", "5", &["`Int`"]);
}

// Constants

#[test]
fn object_in_a_constant() {
    let object = "User.new(name: \"Anya\")";
    for code in [
        "A = (User.new(name: \"Anya\"), 1)",
        "A = [User.new(name: \"Anya\")]",
        "A = {1 => User.new(name: \"Anya\")}",
        "A = Set[User.new(name: \"Anya\")]",
        "A = [(1, [User.new(name: \"Anya\")])]",
    ] {
        wrong(code, object, &["`User`"]);
    }
    right("C : Array(User) = []");
    right("D = [(1, \"a\"), (2, \"b\")]\nE = [1, *D.map { |d| 2 }]");
    // Known only when the program runs
    right("list = [User.new(name: \"Anya\")]\nF = list");
}
