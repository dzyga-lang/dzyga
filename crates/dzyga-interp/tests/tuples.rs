mod common;

use common::{check, check_dynamic, check_panic, execute};

const STATS: &str = "def stats(items : Array(Int)) : (Int, Int)
  (items.size, items.sum)
end
";

const PAIRS: &str = "pairs = [(\"Anya\", 30), (\"Boris\", 25)]\n";

const POINT: &str = "struct Point
  x : Int
  y : Int
end
";

const DEEP: &str = "RecursionError: tuples nested too deep";

// Creation, output, comparison

#[test]
fn result_of_a_function() {
    check(&format!("{STATS}puts stats([1, 2, 3])"), "(3, 6)\n");
}

#[test]
fn plain_parentheses() {
    check("puts (5)\nputs((5))", "5\n5\n");
}

#[test]
fn argument_after_a_space() {
    check("puts (1, 2)\nputs((3, 4))", "(1, 2)\n(3, 4)\n");
}

#[test]
fn parts_are_computed_from_left_to_right() {
    check(
        "def show(n : Int) : Int\n  puts n\n  n\nend\nputs((show(1), show(2)))",
        "1\n2\n(1, 2)\n",
    );
}

#[test]
fn output() {
    check(
        "puts((\"a\", nil, :ok))\nputs [(1, 2)]\nputs \"#{(1, \"a\")}\"\nputs (1, (2.0, [3])).to_s",
        "(\"a\", nil, :ok)\n[(1, 2)]\n(1, \"a\")\n(1, (2.0, [3]))\n",
    );
}

#[test]
fn own_to_s_inside() {
    check(
        "class A\n  def to_s : String\n    \"own\"\n  end\nend\nputs((A.new, 1))",
        "(own, 1)\n",
    );
}

#[test]
fn equality() {
    check(
        "puts (1, \"a\") == (1, \"a\"), (1, 2) == (2, 1), (1, 2) == nil, (1, 2) != (1, 3)
puts [(1, 2)].include?((1.0, 2)), (1, nil) == (1, 5)",
        "true\nfalse\nfalse\ntrue\ntrue\nfalse\n",
    );
}

#[test]
fn equality_of_other_types() {
    check_panic(
        "(1, 2) == (1, 2, 3)",
        "(1, 2) == (1, 2, 3)",
        "TypeError: `==` does not work: the tuple on the left has parts: 2, on the right: 3",
    );
    check_panic(
        "(1, 2) == 5",
        "(1, 2) == 5",
        "TypeError: `==` does not work with `tuple` and `Int`",
    );
}

#[test]
fn own_equality_inside() {
    let user = "class User
  id : Int
  def ==(other : User) : Bool
    id == other.id
  end
  def hash : Int
    id.hash
  end
end
a = User.new(id: 1)
b = User.new(id: 1)
c = User.new(id: 2)
";
    check(
        &format!("{user}puts (a, 1) == (b, 1), (a, 1) == (c, 1), (a, 1) == (b, 2)"),
        "true\nfalse\nfalse\n",
    );
}

#[test]
fn no_order() {
    check_panic(
        "(1, 2) < (1, 3)",
        "(1, 2) < (1, 3)",
        "TypeError: `<` does not work with `tuple` and `tuple`",
    );
}

// Unpacking in an assignment

#[test]
fn new_variables() {
    check(
        &format!("{STATS}count, sum = stats([4, 5])\nputs \"#{{count}} #{{sum}}\""),
        "2 9\n",
    );
}

#[test]
fn known_variable() {
    check("sum = 0\nif true\n  _, sum = (1, 7)\nend\nputs sum", "7\n");
    check(
        "def f(n : Int) : Int\n  n, _ = (n + 1, 0)\n  n\nend\nputs f(1)",
        "2\n",
    );
}

#[test]
fn nested_groups() {
    check("(a, b), c = ((1, 2), 3)\nputs a + b + c", "6\n");
    check(
        "a, (_, (b, c)) = (1, (2, (3, 4)))\nputs [a, b, c]",
        "[1, 3, 4]\n",
    );
}

#[test]
fn unpacking_in_the_last_line() {
    check(
        "def f : (Int, Int)\n  a, b = (1, 2)\nend\nputs f",
        "(1, 2)\n",
    );
}

#[test]
fn swap() {
    check("a = 1\nb = 2\na, b = (b, a)\nputs [a, b]", "[2, 1]\n");
}

#[test]
fn right_side_is_computed_once() {
    check(
        "def make : (Int, (Int, Int))\n  puts \"once\"\n  (1, (2, 3))\nend
a, (b, c) = make\nputs a + b + c",
        "once\n6\n",
    );
}

#[test]
fn variable_captured_by_a_lambda() {
    // An old variable and a new one: the lambda sees the new values of both.
    check(
        "a = 0
show_a = ->() { puts a }
a, b = (1, 2)
show_a.call
change = ->() { a, b = (a + 10, b + 10) }
change.call
puts [a, b]",
        "1\n[11, 12]\n",
    );
}

#[test]
fn variable_outside_a_block() {
    check(
        "last = 0\nseen = 0\n[1, 2].each { |n| last, seen = (n, seen + 1) }\nputs [last, seen]",
        "[2, 2]\n",
    );
}

#[test]
fn number_and_symbol_by_the_written_type() {
    let status = "enum Status\n  ok\n  failed\nend\n";
    check(
        &format!("{status}def f : (Float, Int, Status)\n  (1, 2, :ok)\nend\nputs f"),
        "(1.0, 2, ok)\n",
    );
    check("x : Float = 0\nx, y = (1, 2)\nputs x, y", "1.0\n2\n");
    check(
        "x : Float = 0\ny, (_, x) = (1, (2, 3))\nputs x, y",
        "3.0\n1\n",
    );
    check(
        "x : Array((Int, Float))? = [(1, 2)]\nputs x",
        "[(1, 2.0)]\n",
    );
    check(
        "x : (Array(Float), (Float, Int)?) = ([1], (2, 3))\nputs x",
        "([1.0], (2.0, 3))\n",
    );
}

// Unpacking in block parameters

#[test]
fn block_with_groups() {
    check(
        &format!("{PAIRS}pairs.each {{ |(name, age)| puts \"#{{name}}: #{{age}}\" }}"),
        "Anya: 30\nBoris: 25\n",
    );
    check("[((1, 2), 3)].each { |((a, b), _)| puts a + b }", "3\n");
    check(
        "def apply(&block : ((Int, Int)) -> Int) : Int\n  try block.call((1, 2))\nend
puts apply { |(a, b)| a + b }",
        "3\n",
    );
    check(
        "def apply(&block : ((Int, Int), Int) -> Int) : Int\n  try block.call((1, 2), 3)\nend
puts apply { |(a, b), c| a * 100 + b * 10 + c }",
        "123\n",
    );
}

#[test]
fn group_captured_by_a_lambda() {
    check(
        "fs = [(1, 2), (3, 4)].map { |(a, b)| ->() { a * b } }\nfs.each { |f| puts f.call }",
        "2\n12\n",
    );
}

#[test]
fn block_without_parentheses() {
    let each = "CallError: the block for `each` must have one parameter, got: 2";
    for (code, hint) in [
        (
            "[(\"Anya\", 30)].each { |name, age| puts name }",
            ". Unpack a tuple in parentheses: `|(name, age)|`",
        ),
        (
            "[((1, 2), 3)].each { |(a, _), c| puts a }",
            ". Unpack a tuple in parentheses: `|((a, _), c)|`",
        ),
        ("[5].each { |a, b| puts a }", ""),
        ("[(1, 2, 3)].each { |a, b| puts a }", ""),
    ] {
        check_panic(code, code, &format!("{each}{hint}"));
    }
    check_panic(
        "def f(&block)\n  try block.call((1, 2))\nend\nf { |a, b| puts a }",
        "block.call((1, 2))",
        "CallError: the block expects arguments: 2, got: 1. \
         Unpack a tuple in parentheses: `|(a, b)|`",
    );
}

// Unpacking in `for`

#[test]
fn for_with_groups() {
    check(
        &format!("{PAIRS}for (name, _) in pairs\n  puts name\nend"),
        "Anya\nBoris\n",
    );
    check(
        "for ((a, b), c) in [((1, 2), 3)]\n  puts a + b + c\nend",
        "6\n",
    );
}

#[test]
fn for_keeps_the_taken_name() {
    check(
        &format!("{PAIRS}name = \"Gleb\"\nfor (name, _) in pairs\nend\nputs name"),
        "Gleb\n",
    );
}

#[test]
fn for_with_two_names() {
    check_panic(
        &format!("{PAIRS}for name, age in pairs\n  puts name\nend"),
        "pairs",
        "TypeError: an array gives one element at a time, unpack a tuple in parentheses: `for (name, age) in`",
    );
    check_panic(
        "for (a, _), b in [1]\nend",
        "[1]",
        "TypeError: an array gives one element at a time, unpack a tuple in parentheses: `for ((a, _), b) in`",
    );
    check_panic(
        "for a, b in 1..3\n  puts a\nend",
        "1..3",
        "TypeError: a range gives one number at a time, the second name in `for` is extra",
    );
}

#[test]
fn for_over_a_tuple() {
    for slots in ["n", "a, b"] {
        check_panic(
            &format!("for {slots} in (1, 2)\nend"),
            "(1, 2)",
            "TypeError: `for` iterates over a range, an array, `Hash` or `Set`, found `tuple`",
        );
    }
}

// Nothing to unpack and what a tuple does not have

#[test]
fn nothing_to_unpack() {
    let need = |count, given| format!("TypeError: expected a tuple with parts: {count}, {given}");
    for (code, place, message) in [
        ("a, b = (1, 2, 3)", "a, b = (1, 2, 3)", need(2, "got: 3")),
        ("a, b, c = (1, 2)", "a, b, c = (1, 2)", need(3, "got: 2")),
        (
            "a, b = [1, 2]",
            "a, b = [1, 2]",
            need(
                2,
                "found `Array`. Unpack an array with `*`: `a, b, *_ = ...`",
            ),
        ),
        (
            "a, (b, c) = (1, [2, 3])",
            "(b, c)",
            need(2, "found `Array`"),
        ),
        ("a, b = nil", "a, b = nil", need(2, "found `nil`")),
        (
            "[5].each { |(a, b)| puts a }",
            "(a, b)",
            need(2, "found `Int`"),
        ),
        ("for (a, b) in [5]\nend", "(a, b)", need(2, "found `Int`")),
        ("a, (b, c) = (1, 2)", "(b, c)", need(2, "found `Int`")),
    ] {
        check_panic(code, place, &message);
    }
}

#[test]
fn no_index_and_no_methods() {
    let hint = ", get the parts of a tuple like this: `a, b = t`";
    for (code, message) in [
        ("t[0]", "TypeError: `[]` does not work with `tuple`"),
        ("t[0] = 5", "TypeError: `[]=` does not work with `tuple`"),
        ("t.size", "NoMethodError: `tuple` has no method `size`"),
        (
            "t.each { |n| puts n }",
            "NoMethodError: `tuple` has no method `each`",
        ),
    ] {
        let source = format!("t = (1, 2)\n{code}");
        let (_, text) = execute(&source).1.unwrap();
        assert_eq!(text, format!("{message}{hint}"), "{code}");
    }
}

// Structs

#[test]
fn struct_is_copied() {
    check(
        &format!(
            "{POINT}p = Point.new(x: 1, y: 2)\nt = (p, 5)\np.x = 7\nq, _ = t\nq.x = 9\nputs t, q"
        ),
        "(Point(x: 1, y: 2), 5)\nPoint(x: 9, y: 2)\n",
    );
    check(
        &format!(
            "{POINT}items = [(Point.new(x: 1, y: 2), 5)]
items.each {{ |(p, _)| p.x = 7 }}
for (p, _) in items
  p.x = 8
end
puts items"
        ),
        "[(Point(x: 1, y: 2), 5)]\n",
    );
}

#[test]
fn array_and_object_stay_the_same() {
    check(
        "items = [1]\nt = (items, 5)\nitems << 2\nputs t",
        "([1, 2], 5)\n",
    );
    check(
        "class A\n  writable n : Int\nend\na = A.new(n: 1)\nb, _ = (a, 1)\nb.n = 5\nputs a.n",
        "5\n",
    );
}

#[test]
fn object_does_not_get_into_a_constant() {
    let user = "class User\nend\n";
    check_panic(
        &format!("{user}USERS = (1, (User.new, 1))"),
        "USERS = (1, (User.new, 1))",
        "TypeError: constant `USERS` cannot hold an object of class `User`",
    );
    check(
        "PAIR = (1, [2])\na, _ = PAIR\nputs a, PAIR",
        "1\n(1, [2])\n",
    );
}

// Deep nesting

/// A tuple with this many levels nested in it.
fn chain(levels: usize) -> String {
    format!("t = (0, 1)\ni = 0\nwhile i < {levels}\n  t = (t, 1)\n  i += 1\nend\n")
}

#[test]
fn long_chain_is_released() {
    check_dynamic(&format!("{}puts \"done\"", chain(1_000_000)), "done\n");
}

#[test]
fn long_chain_in_a_lambda_is_released() {
    check_dynamic(
        &format!("{}f = ->() {{ t }}\nputs \"done\"", chain(1_000_000)),
        "done\n",
    );
}

#[test]
fn deep_tuple() {
    for code in ["puts t", "t == t", "t.hash"] {
        check_panic(&format!("{}{code}", chain(10_000)), code, DEEP);
    }
}

#[test]
fn long_chain_of_structs_in_tuples() {
    let source = "struct Box\n  value : Int\nend\nb = Box.new(value: 0)\ni = 0
while i < 1_000_000\n  b = Box.new(value: (b, 1))\n  i += 1\nend\nputs \"done\"\n";
    let source = format!("{source}puts b");
    let (out, panic) = execute(&source);
    let (_, message) = panic.unwrap();
    assert_eq!(out, "done\n");
    assert!(message.contains("nested too deep"), "{message}");
}

// Unpacking with `*`

#[test]
fn rest_of_an_array() {
    for (code, expected) in [
        ("a, *b = [1, 2, 3]\nputs a, b", "1\n[2, 3]"),
        ("*a, b = [1, 2, 3]\nputs a, b", "[1, 2]\n3"),
        ("a, *b, c = [1, 2, 3, 4]\nputs a, b, c", "1\n[2, 3]\n4"),
        ("*a, b, c = [1, 2, 3, 4]\nputs a, b, c", "[1, 2]\n3\n4"),
        ("a, *_, c = [1, 2, 3, 4]\nputs a, c", "1\n4"),
        ("a, *b = [1]\nputs a, b", "1\n[]"),
        ("a, *b = (1, \"b\", \"c\")\nputs a, b", "1\n[\"b\", \"c\"]"),
        ("a, b, *c = (1, 2)\nputs a, b", "1\n2"),
        (
            "(a, b), *c = [(1, 2), (3, 4)]\nputs a, b, c",
            "1\n2\n[(3, 4)]",
        ),
        (
            "*c, (a, b) = [(3, 4), (1, 2)]\nputs a, b, c",
            "1\n2\n[(3, 4)]",
        ),
        ("items = [1, 2]\na, *items = items\nputs a, items", "1\n[2]"),
    ] {
        check(code, &format!("{expected}\n"));
    }
    // Elements of different types, and a variable that changes its type
    for (code, expected) in [
        ("a, *b = (1, \"b\", 3)\nputs [a, b]", "[1, [\"b\", 3]]"),
        ("a, b, *c = (1, 2)\nputs [a, b, c]", "[1, 2, []]"),
        ("(a, b), *c = [(1, 2), 3]\nputs [a, b, c]", "[1, 2, [3]]"),
        ("*c, (a, b) = [3, (1, 2)]\nputs [a, b, c]", "[1, 2, [3]]"),
        (
            "items = [1, 2]\nitems, *b = items\nputs [items, b]",
            "[1, [2]]",
        ),
    ] {
        check_dynamic(code, &format!("{expected}\n"));
    }
    check(
        "def f : Array(Int)\n  a, *b = [1, 2]\nend\nputs f",
        "[1, 2]\n",
    );
}

#[test]
fn rest_is_a_new_array() {
    check(
        "items = [1, 2]\na, *rest = items\nrest << 9\nputs items",
        "[1, 2]\n",
    );
    check(
        "rest = [7]\nold = rest\na, *rest = [1, 2]\nputs rest, old",
        "[2]\n[7]\n",
    );
    check(
        &format!(
            "{POINT}
items = [Point.new(x: 1, y: 1), Point.new(x: 2, y: 2)]
a, *rest = items
a.x = 7
rest[0].x = 8
puts items.map {{ |p| p.x }}"
        ),
        "[1, 2]\n",
    );
}

#[test]
fn rest_outside_a_block_and_a_lambda() {
    check(
        "rest = [7]
show = ->() { rest }
[1, 2].each { |n| a, *rest = [n, n * 10] }
puts show.call, rest
change = ->(v : Int) { *rest, last = [v, v, 0] }
puts change.call(5), show.call, rest",
        "[20]\n[20]\n[5, 5, 0]\n[5, 5]\n[5, 5]\n",
    );
    // The lambda captures a new variable too.
    check(
        "a, *rest = [1, 2]\nshow = ->() { rest }\na, *rest = [3, 4]\nputs show.call",
        "[4]\n",
    );
}

#[test]
fn rest_and_the_written_type() {
    check(
        "a : Float = 0\nc : Float = 0\na, *b, c = (1, 2, 3)\nputs a, b, c",
        "1.0\n[2]\n3.0\n",
    );
    // Array elements are not converted, the same as in `f(*items)`.
    check_dynamic(
        "rest : Array(Float) = []\na, *rest = [1, 2]\nputs rest",
        "[2]\n",
    );
}

#[test]
fn nothing_for_the_rest() {
    let few = |need, what, given| {
        format!(
            "TypeError: the left side of `=` needs at least this many values: {need}, the {what} has: {given}"
        )
    };
    check_panic(
        "a, b, *rest = [1]",
        "a, b, *rest = [1]",
        &few(2, "array", 1),
    );
    check_panic("a, *rest = [*[]]", "a, *rest = [*[]]", &few(1, "array", 0));
    check_panic(
        "a, *m, b, c = (1, 2)",
        "a, *m, b, c = (1, 2)",
        &few(3, "tuple", 2),
    );
    for (value, name) in [
        ("nil", "nil"),
        ("5", "Int"),
        ("Set[1]", "Set"),
        ("1..3", "Range"),
        ("{1 => 2}", "Hash"),
    ] {
        let code = format!("a, *rest = {value}");
        let message = format!(
            "TypeError: expected an array or a tuple to unpack with `*` on the left of `=`, found `{name}`"
        );
        check_panic(&code, &code, &message);
    }
}
