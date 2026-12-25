//! Constants.

use super::*;

#[test]
fn constants_are_computed_in_their_places() {
    let source = "\
def say(n : Int) : Int
  puts n
  n + 1
end
puts 0
LIMIT = 5
module Shop
  RATE : Float = 2
  NEXT = say(LIMIT)
  ON = NEXT > 3
  module Inner
    DEEP = RATE * 1.5
  end
end
puts Shop::RATE, Shop::NEXT, Shop::ON, Shop::Inner::DEEP
n = LIMIT * 2
TWICE = n + LIMIT
class Box
  SIZE = -TWICE
end
def late(n : Int = LAST) : Int
  n + Shop::NEXT
end
LAST = 100
puts Box::SIZE, late(), late(1)";
    let expected = "0\n5\n2.0\n6\ntrue\n3.0\n-15\n106\n7\n";
    assert_eq!(same("constants", source), done(expected));
}

#[test]
fn constant_without_a_value() {
    let reason = "constant `MAX` has no value yet";
    let read = "def f : Int\n  MAX + 1\nend\n";
    for (i, (source, place)) in [
        (format!("{read}puts 1\nputs f()\nMAX = 5"), "2:3"),
        (
            format!("{read}def g : Int\n  f()\nend\ng()\nMAX = 5"),
            "2:3",
        ),
        (format!("{read}MAX = f()"), "2:3"),
        (
            format!("{read}if true\n  f()\nend\nMAX = 5\nputs f()"),
            "2:3",
        ),
        (
            "def f(n : Int = MAX) : Int\n  n\nend\nf()\nMAX = 5".into(),
            "1:17",
        ),
        // Right in the commands.
        ("puts 1\nputs MAX\nMAX = 5".into(), "2:6"),
        ("x = 1 + MAX\nputs x\nMAX = 5".into(), "1:9"),
        ("x : Bool = MAX\nputs x\nMAX = true".into(), "1:12"),
        ("MAX : Int = MAX".into(), "1:13"),
        (
            "for n in 1..2\n  puts n\n  puts MAX\nend\nMAX = 5".into(),
            "3:8",
        ),
        ("module A\n  B = MAX\nend\nMAX = 5\nputs A::B".into(), "2:7"),
    ]
    .into_iter()
    .enumerate()
    {
        same_panic(&format!("no_constant_{i}"), &source, place, reason);
    }
    let source = "module A\n  ONE = TWO + 1\n  TWO = 2\nend\nputs A::ONE";
    same_panic(
        "no_constant_in_a_module",
        source,
        "2:9",
        "constant `A::TWO` has no value yet",
    );
}

#[test]
fn function_before_and_after_a_constant() {
    let function = "def f(n : Int) : Int\n  n > 0 ? MAX : 0\nend\n";
    let source = format!("{function}puts f(0)\nMAX = 5\nputs f(1), f(0)");
    assert_eq!(same("before_and_after", &source), done("0\n5\n0\n"));
    let source = format!("{function}puts f(0), f(1)\nMAX = 5\nputs f(1)");
    same_panic("before", &source, "2:11", "constant `MAX`");
}

#[test]
fn odd_constants() {
    for (i, source) in [
        "MAX = panic(\"at once\")\nputs MAX",
        "def f : Int\n  MAX\nend\nMAX = panic(\"at once\")\nputs f()",
        "module A\n  B = panic(\"at once\")\nend\nputs A::B",
        "def big : Float\n  1e200\nend\nBIG = big() * big()\nputs 1",
        "def big : Float\n  1e200\nend\nputs 1\nmodule A\n  BIG = 1.0 / (big() * big())\nend",
        "UNUSED = 1\nputs 2",
        "ZERO = 0\nx = 1 / ZERO",
        "RATE = 1.5\nx = 0.0\nfor n in 1..5\n  x += RATE * n\nend\nputs x",
        "SMALL = -0.0\nputs SMALL, -SMALL, \"#{SMALL}\"",
        "ON = true\nputs ON ? 1 : 2, !ON\nputs 3 if ON",
    ]
    .into_iter()
    .enumerate()
    {
        same(&format!("odd_constant_{i}"), source);
    }
}

#[test]
fn constants_in_a_project() {
    let main = b"puts limit(0)\nLIMIT = 5\nputs limit(1)";
    let early = b"puts limit(1)\n\nLIMIT = 5";
    let limit = b"def limit(n : Int) : Int\n  n > 0 ? LIMIT : n\nend";
    let files: &[(&str, &[u8])] = &[
        ("Spinfile", b""),
        ("main.dzg", main),
        ("lib/limit.dzg", limit),
    ];
    let folder = save_project("constants_in_a_project", files);
    assert_eq!(dzyga(&folder, &["build", "main.dzg"]), done(""));
    let compiled = program(&folder, "main");
    assert_eq!(compiled, done("0\n5\n"));
    assert_eq!(compiled, dzyga(&folder, &["run", "main.dzg"]));

    // The function is in another file, so the reason tells where the value appears.
    let files: &[(&str, &[u8])] = &[
        ("Spinfile", b""),
        ("main.dzg", early),
        ("lib/limit.dzg", limit),
    ];
    let folder = save_project("early_constant_in_a_project", files);
    assert_eq!(dzyga(&folder, &["build", "main.dzg"]), done(""));
    let compiled = program(&folder, "main");
    assert_eq!(compiled, dzyga(&folder, &["run", "main.dzg"]));
    let reason =
        "constant `LIMIT` has no value yet: it will get one when execution reaches main.dzg:3";
    assert!(compiled.2.contains(reason), "{}", compiled.2);
}

#[test]
fn constant_of_another_file() {
    let files: &[(&str, &[u8])] = &[
        ("Spinfile", b""),
        ("main.dzg", b"puts Shop::MAX"),
        ("lib/shop.dzg", b"module Shop\n  MAX = 5\nend"),
    ];
    let folder = save_project("constant_of_another_file", files);
    let (code, output, errors) = dzyga(&folder, &["build", "main.dzg"]);
    assert_eq!((code, &*output), (Some(1), ""));
    let expected = "main.dzg:1:6: not supported yet: constant `Shop::MAX`";
    assert!(errors.contains(expected), "{errors}");
}

#[test]
fn name_from_the_top() {
    let source = "\
module Http
  MAX = 5
  def get : Int
    1
  end
end
module Shop
  module Http
    MAX = 6
    def get : Int
      2
    end
  end
  def show
    puts Http.get, ::Http.get, ::Http::MAX
  end
end
Shop.show";
    assert_eq!(same("top_names", source), done("2\n1\n5\n"));
}
