//! Scenarios of the `arrays` spec and of the `for` loop over an array from `execution`.

mod common;
use common::{check, check_dynamic, check_panic, execute};

const EMPTY: &str = "items : Array(Int) = []\n";
const WALKED: &str =
    "ChangedWhileReadError: `<<` changes the size of the array, but it is being iterated";

#[test]
fn new_array() {
    check(
        &format!("{EMPTY}puts([5, 2, 8].size, items.size)"),
        "3\n0\n",
    );
    check(
        "for n in 1..2\n  row : Array(Int) = []\n  row << n\n  puts row\nend",
        "[1]\n[2]\n",
    );
}

#[test]
fn array_is_one_object() {
    check("a = [1, 2]\nb = a\nb << 3\nputs a", "[1, 2, 3]\n");
    check(
        "def add(items : Array(Int))\n  items << 5\nend\na = [1]\nadd(a)\nputs a",
        "[1, 5]\n",
    );
}

#[test]
fn reading_by_index() {
    check("puts [5, 2, 8][0]\nputs [[1, 2]][0][1]", "5\n2\n");
    let items = "items = [5, 2, 8]\n";
    for (code, message) in [
        (
            "items[3]",
            "IndexError: there is no element with index 3, the array size is 3",
        ),
        (
            "items[-1]",
            "IndexError: there is no element with index -1, the array size is 3",
        ),
        (
            "items[\"a\"]",
            "TypeError: the array index is `String`, expected `Int`",
        ),
        ("items[0, 1]", "CallError: an array takes one index, got: 2"),
        ("5[0]", "TypeError: `[]` does not work with `Int`"),
    ] {
        check_panic(&format!("{items}x = {code}"), code, message);
    }
}

#[test]
fn writing_by_index() {
    check("items = [1, 2]\nitems[0] = 5\nputs items", "[5, 2]\n");
    check("items = [1, 2]\nitems[1] *= 5\nputs items", "[1, 10]\n");
    let message = "IndexError: there is no element with index 2, the array size is 2";
    check_panic("items = [1, 2]\nitems[2] = 1", "items[2]", message);
    check_panic("items = [1, 2]\nitems[2] += 1", "items[2]", message);
}

#[test]
fn compound_assignment_computes_the_index_once() {
    let source = "def next_index : Int
  puts \"index\"
  1
end
def list(items : Array(Int)) : Array(Int)
  puts \"list\"
  items
end
items = [1, 2]
list(items)[next_index()] += 1
puts items";
    check(source, "list\nindex\n[1, 3]\n");
}

#[test]
fn adding_an_element() {
    check(&format!("{EMPTY}items << 1 << 2\nputs items"), "[1, 2]\n");
    check_panic(
        "nil << 1",
        "nil << 1",
        "TypeError: `<<` does not work with `nil` and `Int`",
    );
    check("puts 1 << 2", "4\n");
    check_panic(
        "\"a\" << \"b\"",
        "\"a\" << \"b\"",
        "TypeError: `<<` does not work with `String` and `String`",
    );
}

#[test]
fn each_map_and_select() {
    check("puts [1, 2].each { |n| puts n }", "1\n2\n[1, 2]\n");
    check(
        "items = [5, 2, 8, 1]
puts items.map { |n| n * 10 }
puts items.select { |n| n > 1 }
puts items",
        "[50, 20, 80, 10]\n[5, 2, 8]\n[5, 2, 8, 1]\n",
    );
    // "Yes" by the rules of a condition.
    check("puts [1, nil, 0].select { |n| n }", "[1, 0]\n");
    check_dynamic("puts [1, nil, 0, false].select { |n| n }", "[1, 0]\n");
    check(
        &format!("{EMPTY}puts items.map {{ |n| panic \"called\" }}"),
        "[]\n",
    );
}

#[test]
fn array_does_not_grow_while_walked() {
    check_panic(
        "items = [1]\nitems.each { |n| items << n }",
        "items << n",
        WALKED,
    );
    check_panic(
        "items = [1]\nitems.each do |n|\n  items << n\n  break\nend",
        "items << n",
        WALKED,
    );
    check_panic(
        "items = [1]\nx = items.map { |n| items << n }",
        "items << n",
        WALKED,
    );
    check_panic(
        "items = [1]\nx = items.select { |n| items << n }",
        "items << n",
        WALKED,
    );
    check_panic(
        "items = [1]\nfor n in items\n  items << n\nend",
        "items << n",
        WALKED,
    );
    // The inner iteration has ended, the outer one still goes on.
    for inner in ["items.each { |m| m }", "for m in items\n  break\nend"] {
        let source = format!("items = [1]\nitems.each do |n|\n{inner}\nitems << 2\nend");
        check_panic(&source, "items << 2", WALKED);
        let source = format!("items = [1]\nfor n in items\n{inner}\nitems << 2\nend");
        check_panic(&source, "items << 2", WALKED);
    }
}

#[test]
fn elements_change_while_walked() {
    check(
        "items = [1, 2]\nitems.each { |_| items[1] = 5 }\nputs items",
        "[1, 5]\n",
    );
    check(
        "items = [1, 2]\nfor n in items\n  items[1] = 5\n  puts n\nend",
        "1\n5\n",
    );
    check(
        "items = [1, 2]\nother = [0]\nitems.each { |n| other << n }\nputs other",
        "[0, 1, 2]\n",
    );
}

#[test]
fn array_grows_after_the_walk() {
    for walk in [
        "items.each { |n| n }",
        "items.each { |n| break }",
        "items.map { |n| break }",
        "for n in items\n  next\nend",
        "for n in items\n  break\nend",
        // `return` and `break` remove the call that `for` runs in.
        "leave(items)",
        "leave_from_block(items)",
        "pass(items) { |n| break }",
    ] {
        let source = format!(
            "def leave(items : Array(Int))
  for n in items
    return
  end
end
def leave_from_block(items : Array(Int))
  for n in items
    items.each {{ |m| return }}
  end
end
def pass(items : Array(Int), &block : Int -> nil)
  for n in items
    try block.call(n)
  end
end
items = [1, 2]
{walk}
items << 3
puts items"
        );
        check(&source, "[1, 2, 3]\n");
    }
}

#[test]
fn sorting() {
    check(
        "items = [3, 1, 2]\nputs items.sort\nputs items",
        "[1, 2, 3]\n[3, 1, 2]\n",
    );
    check(
        "items = [3, 1, 2]\nputs items.sort_in_place\nputs items",
        "[1, 2, 3]\n[1, 2, 3]\n",
    );
    check("puts [\"β\", \"α\", \"Ω\"].sort", "[\"Ω\", \"α\", \"β\"]\n");
    // Equal ones keep their order.
    check(
        "puts [2, 1.0, 1, 0.5].sort\nputs [2, 1, 1.0].sort",
        "[0.5, 1.0, 1, 2]\n[1, 1.0, 2]\n",
    );
    check(&format!("{EMPTY}puts items.sort"), "[]\n");
}

#[test]
fn sorting_big_integers_with_floats() {
    // All three are equal through `Float`, but the integers are different.
    check(
        "puts [9007199254740993, 9007199254740992.0, 9007199254740992].sort",
        "[9007199254740992.0, 9007199254740992, 9007199254740993]\n",
    );
}

#[test]
fn sorting_what_has_no_order() {
    for (items, types) in [
        ("[1, \"a\"]", "`Int` and `String`"),
        ("[1, 2, nil]", "`Int` and `nil`"),
        ("[true, false]", "`Bool` and `Bool`"),
        ("[[1], [2]]", "`Array` and `Array`"),
    ] {
        for method in ["sort", "sort_in_place"] {
            let code = format!("{items}.{method}");
            check_panic(
                &code,
                &code,
                &format!("TypeError: `<` does not work with {types}"),
            );
        }
    }
}

#[test]
fn sum() {
    check(
        &format!("{EMPTY}puts([1, 2, 3].sum, [1.5, 2.0].sum, items.sum)"),
        "6\n3.5\n0\n",
    );
    check_panic(
        "[\"a\", \"b\"].sum",
        "[\"a\", \"b\"].sum",
        "TypeError: `sum`: `+` does not work with `Int` and `String`",
    );
    assert!(execute("[9223372036854775807, 1].sum").1.is_some());
}

#[test]
fn simple_methods() {
    check(
        &format!("{EMPTY}puts [[5, 2].first, [5, 2].last, items.first, items.last]"),
        "[5, 2, nil, nil]\n",
    );
    check(
        "puts [[1, 2].include?(2), [1, 2].include?(3), [1].include?(1.0)]",
        "[true, false, true]\n",
    );
    check(
        &format!("{EMPTY}puts [items.empty?, [1].empty?]"),
        "[true, false]\n",
    );
}

#[test]
fn wrong_call_of_a_method() {
    for (code, message) in [
        ("[1].map", "CallError: method `map` needs a block"),
        (
            "[1].size { |n| n }",
            "CallError: method `size` does not take a block",
        ),
        (
            "[1].each { puts \"x\" }",
            "CallError: the block for `each` must have one parameter, got: 0",
        ),
        (
            "[1].each { |a, b| puts a }",
            "CallError: the block for `each` must have one parameter, got: 2",
        ),
        (
            "[1].sort_all",
            "NoMethodError: `Array` has no method `sort_all`",
        ),
        (
            "[1].sort_all { 1 }",
            "NoMethodError: `Array` has no method `sort_all`",
        ),
        (
            "5.each { |n| n }",
            "NoMethodError: `Int` has no method `each`",
        ),
        ("[1].size(2)", "CallError: method `size` takes no arguments"),
        (
            "[1].each(2) { |n| n }",
            "CallError: method `each` takes no arguments",
        ),
        (
            "[1].include?",
            "CallError: method `include?` takes one argument",
        ),
    ] {
        check_panic(code, code, message);
    }
}

#[test]
fn comparing_arrays() {
    check(
        "puts([1, 2] == [1, 2], [1] == [1.0], [[1]] == [[1]])",
        "true\ntrue\ntrue\n",
    );
    check(
        "puts([1, 2] == [2, 1], [1] == [1, 2], [1] == nil)",
        "false\nfalse\nfalse\n",
    );
    check("puts([1] != [2])", "true\n");
    check_panic(
        "[1] == [\"a\"]",
        "[1] == [\"a\"]",
        "TypeError: `==` does not work with `Int` and `String`",
    );
    for op in ["<", "<=", ">", ">="] {
        let code = format!("[1] {op} [2]");
        let message = format!("TypeError: `{op}` does not work with `Array` and `Array`");
        check_panic(&code, &code, &message);
    }
}

#[test]
fn array_inside_itself() {
    let message = "RecursionError: arrays nested too deep";
    for code in ["puts a", "a == a", "\"#{a}\"", "a.to_s", "panic a"] {
        check_panic(&format!("a = [1]\na << a\n{code}"), code, message);
    }
}

#[test]
fn many_levels() {
    let source = "a = [1]\nfor _ in 1..200_000\n  a = [a]\nend\nputs \"end\"";
    check_dynamic(source, "end\n");
}

#[test]
fn for_over_an_array() {
    check("for n in [5, 2, 8]\n  puts n\nend", "5\n2\n8\n");
    check(
        "def items : Array(Int)\n  puts \"items\"\n  [1, 2]\nend\nfor n in items\n  puts n\nend",
        "items\n1\n2\n",
    );
    check(
        "n = 10\nfor n in [1, 2]\n  puts n\n  n = 5\nend\nputs n",
        "1\n2\n10\n",
    );
    check(
        "for n in [1, 2, 3]\n  next if n == 1\n  puts n\n  break if n == 2\nend",
        "2\n",
    );
    check_panic(
        "x = 5\nfor n in x\nend",
        "x",
        "TypeError: `for` iterates over a range, an array, `Hash` or `Set`, found `Int`",
    );
}

// Slices

const ITEMS: &str = "items = [5, 2, 8, 1]\n";

#[track_caller]
fn check_slices(items: &str, cases: &[(&str, &str)]) {
    for (code, expected) in cases {
        check(&format!("{items}puts {code}"), &format!("{expected}\n"));
    }
}

#[test]
fn slices() {
    check_slices(
        ITEMS,
        &[
            ("items[2..]", "[8, 1]"),
            ("items[0..2]", "[5, 2, 8]"),
            ("items[0...2]", "[5, 2]"),
            ("items[1..1]", "[2]"),
            ("items[1..].map { |n| n * 10 }", "[20, 80, 10]"),
            ("items[1..][0]", "2"),
        ],
    );
    check(
        &format!("{ITEMS}part = items[0..1]\npart << 9\npart[0] = 7\nputs part\nputs items"),
        "[7, 2, 9]\n[5, 2, 8, 1]\n",
    );
    check(&format!("{ITEMS}part = 1..2\nputs items[part]"), "[2, 8]\n");
    check(
        "items = [5, 2]\nitems.each { |_| puts items[1..] }",
        "[2]\n[2]\n",
    );
    check(
        "def load : Array(Int)\n  puts \"load\"\n  [1, 2, 3]\nend
def from : Int\n  puts \"from\"\n  1\nend
def to : Int\n  puts \"to\"\n  2\nend
puts load()[from()..to()]",
        "load\nfrom\nto\n[2, 3]\n",
    );
}

#[test]
fn slice_copies_structures_but_not_objects() {
    let point = "struct Point\n  x : Int\n  y : Int\nend\n";
    check(
        &format!(
            "{point}points = [Point.new(x: 1, y: 2)]\npart = points[0..]\npart[0].x = 9
puts points[0].x, part[0].x"
        ),
        "1\n9\n",
    );
    check(
        &format!(
            "{point}ALL = [Point.new(x: 1, y: 2)]\npart = ALL[0..]\npart[0].x = 9\nputs ALL, part"
        ),
        "[Point(x: 1, y: 2)]\n[Point(x: 9, y: 2)]\n",
    );
    check(
        "class User\n  writable name : String\nend\nusers = [User.new(name: \"Anya\")]
users[0..][0].name = \"Boris\"\nputs users[0].name",
        "Boris\n",
    );
}

#[test]
fn slice_bounds() {
    check_slices(
        "items = [1, 2, 3]\n",
        &[
            ("items[1..10]", "[2, 3]"),
            ("items[0...10]", "[1, 2, 3]"),
            ("items[1..9223372036854775807]", "[2, 3]"),
            ("items[1...9223372036854775807]", "[2, 3]"),
            ("items[3..]", "[]"),
            ("items[3..10]", "[]"),
            ("items[2..0]", "[]"),
            ("items[1...1]", "[]"),
            ("items[0...0]", "[]"),
        ],
    );
    check_slices(
        "items : Array(Int) = []\n",
        &[("items[0..]", "[]"), ("items[0...5]", "[]")],
    );
}

#[test]
fn slice_outside_of_an_array() {
    for part in ["4..", "5..0", "9223372036854775807.."] {
        let code = format!("[1, 2, 3][{part}]");
        let message = format!(
            "IndexError: slice `{part}` starts after the end of the array, the array size is 3"
        );
        check_panic(&code, &code, &message);
    }
    for (part, advice) in [
        ("-2..", "items.size - 2.."),
        ("0..-1", "0.."),
        ("1..-1", "1.."),
        ("0...-1", "0...items.size - 1"),
        ("0..-2", "0..items.size - 2"),
        ("-3..-2", "items.size - 3..items.size - 2"),
        ("-2..1", "items.size - 2..1"),
        ("9..-1", "9.."),
        (
            "-9223372036854775808..",
            "items.size - 9223372036854775808..",
        ),
    ] {
        let code = format!("[1, 2, 3][{part}]");
        let message = format!(
            "IndexError: slice `{part}` has a negative bound, but there is no counting from the end, \
             the array size is 3. \
             Write `items[{advice}]`"
        );
        check_panic(&code, &code, &message);
    }
}

#[test]
fn range_as_an_index_of_other_types() {
    for (code, ty) in [("Set[1][0..1]", "Set"), ("(1..3)[0..1]", "Range")] {
        check_panic(
            code,
            code,
            &format!("TypeError: `[]` does not work with `{ty}`"),
        );
    }
    check("puts \"abc\"[0..1]", "ab\n");
    let (_, panic) = execute("t = (1, 2)\nt[0..1]");
    let message = panic.unwrap().1;
    assert!(
        message.contains("`[]` does not work with `tuple`"),
        "{message}"
    );
    check("puts({1..3 => \"few\"}[1..3])", "few\n");
    check("part = 1..3\nputs({1..3 => \"few\"}[part])", "few\n");
    for kind in ["class", "struct"] {
        check(
            &format!(
                "{kind} Book\n  pages : Array(Int)\n  def [](part : Range) : Array(Int)
    pages[part]\n  end\nend\nbook = Book.new(pages: [5, 2, 8])\nputs book[1..]"
            ),
            "[2, 8]\n",
        );
    }
}

#[test]
fn wrong_slices() {
    let two = "CallError: an array takes one index, got: 2";
    check_panic("[1, 2][0, 2]", "[1, 2][0, 2]", two);
    check_panic("[1, 2][0..1, 2]", "[1, 2][0..1, 2]", two);
    let source = "items = [1, 2]\nbegin\n  items[0..1] = [7, 8]\nfinally\n  puts items\nend";
    let (out, panic) = execute(source);
    assert_eq!(out, "[1, 2]\n");
    let message = "TypeError: the array index is `Range`, expected `Int`";
    assert_eq!(panic.unwrap().1, message);
}

#[test]
fn slice_without_a_start() {
    check_slices(
        ITEMS,
        &[
            ("items[..1]", "[5, 2]"),
            ("items[...1]", "[5]"),
            ("items[...0]", "[]"),
            ("items[..10]", "[5, 2, 8, 1]"),
            ("items[..9223372036854775807]", "[5, 2, 8, 1]"),
        ],
    );
    check_slices("items : Array(Int) = []\n", &[("items[..3]", "[]")]);
    check(
        "class Book\n  def [](part : Range) : Range\n    part\n  end\nend\nputs Book.new[..2]",
        "..2\n",
    );
    check("puts({..3 => \"few\"}[..3])", "few\n");
    for (part, advice) in [
        ("..-1", "0.."),
        ("..-2", "..items.size - 2"),
        ("...-1", "...items.size - 1"),
    ] {
        let code = format!("[1, 2, 3][{part}]");
        let message = format!(
            "IndexError: slice `{part}` has a negative bound, but there is no counting from the end, \
             the array size is 3. \
             Write `items[{advice}]`"
        );
        check_panic(&format!("x = {code}"), &code, &message);
    }
}

#[test]
fn join() {
    for (code, expected) in [
        (r#"["a", "b"].join(", ")"#, "a, b"),
        (r#"["a", "b"].join"#, "ab"),
        (r#"["a"].join(", ")"#, "a"),
        (r#"items.join(", ")"#, ""),
        (r#"[1, nil, 3].join("-")"#, "1--3"),
        (r#"[2.5, 1.0].join("-")"#, "2.5-1.0"),
        (r#"[:ok, :no].join("-")"#, "ok-no"),
        (r#"[true, false].join("-")"#, "true-false"),
        (r#""a,b,c".split(",").join(",")"#, "a,b,c"),
    ] {
        check(
            &format!("items : Array(String) = []\nputs \"[#{{{code}}}]\""),
            &format!("[{expected}]\n"),
        );
    }
}

#[test]
fn join_calls_own_to_s() {
    check(
        "class User
  name : String
  def to_s : String
    name
  end
end
puts [User.new(name: \"Anya\"), User.new(name: \"Boris\")].join(\", \")
puts [nil, User.new(name: \"Anya\"), nil].join(\"-\")",
        "Anya, Boris\n-Anya-\n",
    );
    check_dynamic(
        r#"puts [1, 2.5, nil, :ok, true].join("-")"#,
        "1-2.5--ok-true\n",
    );
}

#[test]
fn wrong_join() {
    for (code, message) in [
        (
            "[1, [2, 3]].join(\", \")",
            "TypeError: `join`: there is an `Array` inside the array, join it first",
        ),
        (
            "[1, 2].join(5)",
            "TypeError: method `join` expected `String`, got `Int`",
        ),
        (
            "[1, 2].join(\",\", \" \")",
            "CallError: method `join` takes at most one argument",
        ),
        (
            "[1].join { |n| n }",
            "CallError: method `join` does not take a block",
        ),
    ] {
        check_panic(code, code, message);
    }
    let message = execute("[1].join!").1.unwrap().1;
    assert!(
        message.contains("join") && message.contains("changes nothing"),
        "{message}"
    );
}

/// An own `to_s` that prints and adds an element to the array where the object is.
const NOISY: &str = "class Noisy
  items : Array(Dynamic)
  def to_s : String
    puts \"to_s\"
    items << 1
    \"x\"
  end
end
items : Array(Dynamic) = []
items << Noisy.new(items: items)
";

#[test]
fn join_checks_before_the_first_to_s() {
    let source = format!("{NOISY}items << [1]\nputs items.join");
    let (out, panic) = execute(&source);
    assert_eq!(out, "");
    assert!(panic.unwrap().1.contains("`join`"));
}

#[test]
fn array_changes_during_join() {
    check(
        &format!("{NOISY}puts items.join(\",\")\nputs items.size"),
        "to_s\nx\n2\n",
    );
}

#[test]
fn borrowed_array_is_the_same_array() {
    check(
        "def add(items : borrow mut Array(Int))\n  items << 5\nend\n\
         items = [1]\nadd(items)\nputs items",
        "[1, 5]\n",
    );
    check(
        "def show(items : borrow Array(Float))\n  puts items\nend\nshow([1, 2])",
        "[1.0, 2.0]\n",
    );
}
