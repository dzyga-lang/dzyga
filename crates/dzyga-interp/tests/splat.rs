//! `*parts` in `def` and `*items` in a call.

mod common;

use common::{check, check_dynamic, check_panic, execute};

const TYPES: &str = "enum Status
  ok
  error
end
struct Point
  x : Int
end
def count(*parts : String) : Int
  parts.size
end
def show(*parts)
  puts \"#{parts}\"
end
def add(a : Int, b : Int) : Int
  a + b
end
def join(*parts : String, mark : String = \"-\") : String
  \"#{parts}#{mark}\"
end
def each_name(*names : String, &block : String -> nil)
  try names.each { |name| try block.call(name) }
end
class Calc
  def add(a : Int, b : Int) : Int
    a + b
  end
  def count(*parts) : Int
    parts.size
  end
  def floats(*n : Float) : Array(Float)
    n
  end
  def f(*a : Int, b : Int)
  end
  def join(*parts : String, mark : String = \"-\") : String
    \"#{parts}#{mark}\"
  end
end
calc = Calc.new
";

#[track_caller]
fn shows(code: &str, expected: &str) {
    check(&format!("{TYPES}{code}"), expected);
}

#[track_caller]
fn panics(code: &str, place: &str, message: &str) {
    check_panic(&format!("{TYPES}{code}"), place, message);
}

// `*parts`

#[test]
fn any_number_of_arguments() {
    shows(
        "puts count, count(), count(\"a\"), count(\"a\", \"b\")",
        "0\n0\n1\n2\n",
    );
}

#[test]
fn ordinary_parameters_go_first() {
    shows(
        "def f(a : Int, b : Int = 1, *rest : Int)\n  puts [a, b], rest\nend
f(5)\nf(5, 6)\nf(5, 6, 7, 8)",
        "[5, 1]\n[]\n[5, 6]\n[]\n[5, 6]\n[7, 8]\n",
    );
}

#[test]
fn methods_and_modules() {
    shows(
        "class A
  def f(*parts : String)\n    puts parts\n  end
  def self.g(*parts : String)\n    puts parts\n  end
  def h\n    f(\"a\", \"b\")\n    self.f(\"a\", \"b\")\n  end
end
module M\n  def f(*parts : String)\n    puts parts\n  end\nend
A.new.f(\"a\", \"b\")\nA.g(\"a\", \"b\")\nM.f(\"a\", \"b\")\nA.new.h",
        &"[\"a\", \"b\"]\n".repeat(5),
    );
}

#[test]
fn numbers_and_symbols_follow_the_type() {
    shows(
        "def f(*n : Float)\n  puts n\nend\ndef g(*s : Status)\n  puts s[0] == Status.ok, s\nend
def h(*n : Array(Float))\n  puts n\nend
f(1, 2.5)\ng(:ok, :error)\nh([1], [2])
puts calc.floats(1, 2)",
        "[1.0, 2.5]\ntrue\n[ok, error]\n[[1.0], [2.0]]\n[1.0, 2.0]\n",
    );
}

#[test]
fn structs_are_copied() {
    shows(
        "def move(*points : Point)\n  points[0].x = 5\n  puts points[0].x\nend
p = Point.new(x: 1)\nlist = [p]\nmove(p)\nmove(*list)\nputs p.x, list[0].x
def one(p : Point)\n  p.x = 7\nend\none(*list)\nputs list[0].x",
        "5\n5\n1\n1\n1\n",
    );
}

#[test]
fn rest_with_a_block() {
    shows(
        "each_name(\"a\", \"b\") { |name| puts name }\neach_name { |name| puts name }",
        "a\nb\n",
    );
}

#[test]
fn rest_in_branches() {
    shows(
        "def f(n : Int, *rest : Int) : Int\n  in 0, _ then 0\n  in _, items then items.size\nend
puts f(0, 1), f(1, 2, 3)",
        "0\n2\n",
    );
}

#[test]
fn parameters_after_rest_go_by_name() {
    shows(
        "puts join(\"a\", \"b\"), join(\"a\", mark: \"+\")
puts calc.join(\"a\", \"b\"), calc.join(\"a\", mark: \"+\")
def last(*n : Int, size : Int = n.size) : Int\n  size\nend\nputs last(1, 2)",
        "[\"a\", \"b\"]-\n[\"a\"]+\n[\"a\", \"b\"]-\n[\"a\"]+\n2\n",
    );
}

#[test]
fn wrong_parameters_after_rest_of_an_object() {
    panics(
        "calc.f(1, 2)",
        "calc.f(1, 2)",
        "CallError: missing argument `b` in the call to `f` of class `Calc`. Pass it by name: `b: ...`",
    );
    panics(
        "calc.f(a: [1], b: 2)",
        "calc.f(a: [1], b: 2)",
        "CallError: in the call to `f` of class `Calc`: `*a` cannot be passed by name, write the values or \
         an array with a star: `*list`",
    );
}

#[test]
fn rest_in_a_lambda_and_a_block() {
    shows(
        "def f(*n : Int) : Int\n  g = ->() { n.size }\n  [1].each { |_| n << 9 }\n  g.call()\nend
puts f(1, 2)",
        "3\n",
    );
}

// `*items`

#[test]
fn splat_goes_to_rest() {
    let list = "[\"a\", \"b\", \"c\", \"d\", \"b\", \"c\"]\n";
    shows(
        "items = [\"b\", \"c\"]\nshow(\"a\", *items, \"d\", *items)\nshow \"a\", *items, \"d\", *items
puts calc.count(\"a\", *items, \"d\", *items)",
        &format!("{list}{list}6\n"),
    );
}

#[test]
fn splat_goes_to_ordinary_parameters() {
    shows(
        "pair = (2, 3)\nputs add(*pair), add(*[2, 3]), add(2, *[3]), add(*[2], 3), add(*[2], b: 3)
puts calc.add(*pair), calc.add(*[2, 3]), calc.add(2, *[3]), calc.add(*[2], b: 3)",
        &"5\n".repeat(9),
    );
}

#[test]
fn splat_and_default_values() {
    shows(
        "def f(a : Int, b : Int = 10) : Int\n  a + b\nend\nputs f(*[1]), f(*[1, 2])
class A\n  def f(a : Int, b : Int = a * 2) : Int\n    a + b\n  end\nend
puts A.new.f(*[1]), A.new.f(*[1, 5])",
        "11\n3\n3\n6\n",
    );
}

#[test]
fn splat_of_other_collections() {
    shows(
        "show(*(1..3))\nshow(*(1...3))\nshow(*(5..1))\nshow(*Set[5, 6])\nshow(*(1, \"a\"))
items : Array(String) = []\nputs count(*items), calc.count(*items)",
        "[1, 2, 3]\n[1, 2]\n[]\n[5, 6]\n[1, \"a\"]\n0\n0\n",
    );
}

#[test]
fn source_does_not_change() {
    shows(
        "def f(*rest : Int)\n  rest << 9\nend\nitems = [1]\nf(*items)\nputs items",
        "[1]\n",
    );
}

#[test]
fn puts_with_a_splat() {
    shows(
        "puts(*[1, 2])\nputs(*[])\nputs()\nputs(0, *[1], *[], 2)\nputs 0, *[1]
class A\n  def to_s : String\n    \"own\"\n  end\nend\nputs(*[A.new, nil, [\"a\"]])",
        "1\n2\n\n\n0\n1\n2\n0\n1\nown\n\n[\"a\"]\n",
    );
}

#[test]
fn splat_in_a_lambda_and_a_block() {
    shows(
        "f = ->(a : Int, b : Int) { a + b }\nputs f.call(*[1, 2]), f.call(1, *[2])
def pass(pair : (Int, Int), &block : (Int, Int) -> Int) : Int\n  try block.call(*pair)\nend
puts pass((3, 4)) { |a, b| a * b }, pass((3, 4), &f)
def half(&block : (Float, Float) -> Float) : Float\n  try block.call(*[1.5], 1)\nend
puts half { |a, b| b }, half(&->(a, b) { b })",
        "3\n3\n12\n7\n1.0\n1.0\n",
    );
}

#[test]
fn splat_with_a_name_a_block_and_a_bang() {
    shows(
        "items = [\"a\", \"b\"]\nputs join(*items, mark: \"+\"), calc.join(*items, mark: \"+\")
each_name(*items) { |name| puts name }\neach_name(*items, &->(name) { puts name })
def find(*ids : Int) : Int?\n  ids.first\nend
puts find!(*[7])",
        "[\"a\", \"b\"]+\n[\"a\", \"b\"]+\na\nb\na\nb\n7\n",
    );
    panics(
        "def find(*ids : Int) : Int?\n  ids.first\nend\nfind!(*[])",
        "find!(*[])",
        "PanicError: `find!` got `nil` instead of a value",
    );
    panics(
        "error Lost\nend\ndef find(*ids : Int) : Int raises Lost\n  raise Lost\nend\nfind!(*[1])",
        "find!(*[1])",
        "PanicError: Lost",
    );
}

#[test]
fn errors_from_a_call_with_a_splat() {
    shows(
        "error Lost\nend\ndef find(*ids : Int) : Int raises Lost\n  raise Lost\nend
n = try find(*[1]) rescue 5\nputs n\neach_name(*[\"a\", \"b\"]) { |name|\n  puts name\n  break\n}",
        "5\na\n",
    );
}

#[test]
fn arguments_go_left_to_right() {
    shows(
        "def say(n) : Array(Int)\n  puts n\n  n\nend\nshow(say(1), *say([2]), say(3), *say([4]))
items = [1]\ndef grow(items : Array(Int)) : Int\n  items << 2\n  0\nend\nshow(*items, grow(items), *items)",
        "1\n[2]\n3\n[4]\n[1, 2, 3, 4]\n[1, 0, 1, 2]\n",
    );
}

#[test]
fn only_written_numbers_follow_the_type() {
    shows(
        "def f(*n : Float)\n  puts n\nend\ndef g(a : Float, b : Float)\n  puts [a, b]\nend
items = [2]\nf(1, *items, 3)\nputs calc.floats(1, *items, 3)\ng(*items, 3)
def s(*s : Status)\n  puts s[1] == Status.ok\nend\ns(*[1], :ok)",
        "[1.0, 2, 3.0]\n[1.0, 2, 3.0]\n[2, 3.0]\ntrue\n",
    );
}

#[test]
fn splat_in_methods_and_modules() {
    shows(
        "class A
  def f(*n : Int)\n    puts n\n  end
  def self.g(*n : Int)\n    puts n\n  end
  def h(items)\n    f(*items)\n    self.f(0, *items)\n    A.g(*items)\n  end
end
class B < A\n  def f(*n : Int)\n    puts \"B#{n}\"\n  end\nend
module M\n  def f(a : Int, *n : Int)\n    puts n\n  end\nend
A.new.h([1, 2])\nB.new.h([1, 2])\nM.f(*[1, 2])",
        "[1, 2]\n[0, 1, 2]\n[1, 2]\nB[1, 2]\nB[0, 1, 2]\n[1, 2]\n[2]\n",
    );
}

#[test]
fn splat_inside_blocks_and_lambdas() {
    shows(
        "items = [1, 2]\n[0].each { |n| show(n, *items) }\nf = ->() { show(*items) }\nitems = [3]\nf.call()",
        "[0, 1, 2]\n[3]\n",
    );
}

#[test]
fn splat_in_builtin_methods() {
    shows(
        "items = [1, 2]\nputs items.include?(*[2]), items.size(*[])\nmissing = nil\nputs missing?.f(*items)",
        "true\n2\n\n",
    );
}

// Wrong `*items`

#[test]
fn wrong_number_of_arguments() {
    for (call, message) in [
        (
            "add(*[1])",
            "CallError: missing argument `b` in the call to `add`",
        ),
        (
            "add(*[1, 2, 3])",
            "CallError: extra argument: `add` expects arguments: 2, got: 3",
        ),
        (
            "add(*[1, 2], b: 5)",
            "CallError: argument `b` is given twice in the call to `add`",
        ),
        (
            "calc.add(*[1])",
            "CallError: missing argument `b` in the call to `add` of class `Calc`",
        ),
        (
            "calc.add(*[1, 2, 3])",
            "CallError: extra argument: `add` of class `Calc` expects arguments: 2, got: 3",
        ),
        (
            "calc.add(*[1, 2], b: 5)",
            "CallError: argument `b` is given twice in the call to `add` of class `Calc`",
        ),
        (
            "->(a, b) { a }.call(*[1])",
            "CallError: the lambda expects arguments: 2, got: 1",
        ),
    ] {
        panics(call, call, message);
    }
}

#[test]
fn not_a_collection() {
    for (value, ty) in [
        ("5", "Int"),
        ("nil", "nil"),
        ("{\"a\" => 1}", "Hash"),
        ("\"a\"", "String"),
    ] {
        for name in ["count", "calc.count", "puts"] {
            panics(
                &format!("{name}(*{value})"),
                &format!("*{value}"),
                &format!(
                    "TypeError: expected an array, `Set`, a range or a tuple after `*`, found `{ty}`"
                ),
            );
        }
    }
}

#[test]
fn range_without_an_end() {
    panics(
        "count(*(1..))",
        "*(1..)",
        "CallError: range `1..` has no end, it cannot be spread with `*`",
    );
}

#[test]
fn no_splat_in_with() {
    panics(
        "p = Point.new(x: 1)\nitems = [2]\np.with(*items)",
        "*items",
        "CallError: `with` cannot have `*`, write the fields: `name: value`",
    );
    shows(
        "class A\n  def with(*n : Int)\n    puts n\n  end\nend\nA.new.with(*[1])",
        "[1]\n",
    );
}

// Subclass and `super`

const ANIMAL: &str = "class Animal
  def feed(a : Int, *rest : Int, k : Int = 0)
    puts a, rest, k
    rest << 100
  end
  def self.make(*n : Int)
    puts n
  end
end
";

#[test]
fn super_passes_elements() {
    shows(
        &format!(
            "{ANIMAL}class Dog < Animal
  def feed(a : Int, *rest : Int, k : Int = 0)
    rest << 7\n    super\n    puts rest\n    f = ->() {{ super }}\n    f.call()
  end
  def self.make(*n : Int)\n    super\n  end
end
Dog.new.feed(1, 2, k: 5)\nDog.make(3, 4)"
        ),
        "1\n[2, 7]\n5\n[2, 7]\n1\n[2, 7]\n5\n[3, 4]\n",
    );
}

#[test]
fn super_with_a_splat() {
    shows(
        &format!(
            "{ANIMAL}class Dog < Animal
  def feed(a : Int, *rest : Int, k : Int = 0)\n    super(1, *rest)\n    super(*rest, k: 3)\n  end
end
Dog.new.feed(5, 6, 7)"
        ),
        "1\n[6, 7]\n0\n6\n[7]\n3\n",
    );
}

// Limits

#[test]
fn many_elements() {
    shows(
        "items = (1..300000).to_a\nputs calc.count(*items), count(*items, *items)\nadd(*[1, 2])
def size(*n : Int) : Int\n  n.size\nend\nputs size(*(1..300000))",
        "300000\n600000\n300000\n",
    );
    panics(
        "add(*(1..300000))",
        "add(*(1..300000))",
        "CallError: extra argument: `add` expects arguments: 2, got: 300000",
    );
    panics(
        "count(*(1..9000000000000000000))",
        "*(1..9000000000000000000)",
        "CallError: too many arguments: 9000000000000000000, a call with `*` can have at most 10000000",
    );
}

#[test]
fn deep_recursion_is_a_panic() {
    for code in [
        "def f(*n : Int)\n  f(*n)\nend\nf(1)",
        "def f(*n)\n  f(n)\nend\nf(1)",
        "class A\n  def f(*n : Int)\n    self.f(*n)\n  end\nend\nA.new.f(1)",
    ] {
        let source = format!("{TYPES}{code}");
        let (_, message) = execute(&source).1.unwrap();
        assert_eq!(message, "RecursionError: recursion is too deep", "{code}");
    }
}

// `*items` in `[ ]` and `Set[ ]`

#[test]
fn splat_in_an_array() {
    let start = "a = [1, 2]\nb = [3]\nnone : Array(Int) = []\n";
    for (code, expected) in [
        ("[*a, *b]", "[1, 2, 3]"),
        ("[0, *a, 9]", "[0, 1, 2, 9]"),
        ("[*b, *b]", "[3, 3]"),
        ("[*1..3]", "[1, 2, 3]"),
        ("[*Set[5, 6]]", "[5, 6]"),
        ("[*(1, 2)]", "[1, 2]"),
        ("[*none]", "[]"),
        ("[1, *none]", "[1]"),
        ("[*none, *none]", "[]"),
        ("Set[*[1, 2, 2], 3]", "Set[1, 2, 3]"),
        ("Set[*none]", "Set[]"),
        ("[*[*a, 5], *[*b]]", "[1, 2, 5, 3]"),
    ] {
        check(&format!("{start}puts({code})"), &format!("{expected}\n"));
    }
    // Elements of different types
    check_dynamic("puts [*(1, \"a\"), [*[3]]]", "[1, \"a\", [3]]\n");
    // Only the arguments of a call have the limit of ten million.
    check("items = [*1..10_000_001]\nputs [*items].size", "10000001\n");
}

#[test]
fn splat_in_an_array_copies() {
    check("a = [1]\nb = [*a]\nb << 2\nputs a, b", "[1]\n[1, 2]\n");
    check(
        "struct Point
  x : Int
  y : Int
end
points = [Point.new(x: 1, y: 2)]
copy = [*points]
more = [*points, *copy]
copy[0].x = 9
puts points[0].x, copy[0].x, more.map { |p| p.x }",
        "1\n9\n[1, 1]\n",
    );
    check("x : Array(Float) = [1, *[2.0]]\nputs x", "[1.0, 2.0]\n");
}

#[test]
fn collection_changes_while_the_array_is_built() {
    check(
        "a = [1]
grow = ->() {
  a << 2
  7
}
puts [*a, grow.call, *a]",
        "[1, 7, 1, 2]\n",
    );
    check(
        "items = [1]\nputs [*items, *(items << 7)], [*(items << 5), *items]",
        "[1, 1, 7]\n[1, 7, 5, 1, 7, 5]\n",
    );
    check_dynamic(
        "items = [1]\nputs [*items, items << 1]\nputs [items << 5, *items]",
        "[1, [1, 1]]\n[[1, 1, 5], 1, 1, 5]\n",
    );
    check(
        "items = [1]\nfor n in items\n  items = [*items, n + 1]\nend\nputs items",
        "[1, 2]\n",
    );
}

#[test]
fn wrong_splat_in_an_array() {
    let need = |name| {
        format!("TypeError: expected an array, `Set`, a range or a tuple after `*`, found `{name}`")
    };
    check_panic("x = [*5]", "*5", &need("Int"));
    check_panic("x = [1, *nil]", "*nil", &need("nil"));
    check_panic("x = [*{\"a\" => 1}]", "*{\"a\" => 1}", &need("Hash"));
    check_panic("x = Set[*{\"a\" => 1}]", "*{\"a\" => 1}", &need("Hash"));
    check_panic(
        "x = [*(1..)]",
        "*(1..)",
        "CallError: range `1..` has no end, it cannot be spread with `*`",
    );
    check_panic(
        "x = [*(..5)]",
        "*(..5)",
        "CallError: range `..5` has no start, it cannot be spread with `*`",
    );
    check_panic(
        "x = [*(1..9223372036854775807)]",
        "*(1..9223372036854775807)",
        "not enough memory for an array, its size is 9223372036854775807",
    );
    check_panic(
        "x = [*(1..100000001)]",
        "*(1..100000001)",
        "not enough memory for an array, its size is 100000001",
    );
}
