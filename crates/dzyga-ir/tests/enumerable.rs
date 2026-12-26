//! What is checked before the run in types with the mixin `Enumerable` and in calls of its methods.

use dzyga_ir::lower;
use dzyga_syntax::parse;

/// The code each error points to, and its text.
fn errors(source: &str) -> Vec<(&str, String)> {
    let lowered = lower(&parse(source).unwrap_or_else(|e| panic!("{e:?}\n{source}")));
    let errors = lowered.program.err().unwrap_or(lowered.type_errors);
    let errors = errors.into_iter();
    let errors = errors.map(|e| (&source[e.span.start..e.span.end], e.message));
    errors.collect()
}

/// There is exactly one error, it points to `place` and has all these words.
#[track_caller]
fn check_error(source: &str, place: &str, words: &[&str]) {
    let errors = errors(source);
    let [(found, message)] = errors.as_slice() else {
        panic!("{errors:?}\n{source}");
    };
    assert_eq!(*found, place, "{message}\n{source}");
    for word in words {
        assert!(
            message.contains(word),
            "no {word:?} in {message:?}\n{source}"
        );
    }
}

#[track_caller]
fn check_ok(source: &str) {
    assert_eq!(errors(source), [], "{source}");
}

const EACH: &str =
    "  def each(&block : Int -> nil)\n    try [1].each { |n| try block.call(n) }\n  end\n";

/// The class `Bag` with this inside, and `bag`.
fn bag(body: &str, code: &str) -> String {
    format!("class Bag\n  include Enumerable(Int)\n{EACH}{body}end\nbag = Bag.new\n{code}")
}

// `include`

#[test]
fn no_each() {
    check_error(
        "class Bag\n  include Enumerable(Int)\nend",
        "Enumerable",
        &["`Enumerable`", "`def each(&block : Int -> nil)`"],
    );
}

#[test]
fn another_each() {
    for (params, words) in [
        ("", "a block with one parameter"),
        ("(x : Int)", "only a block"),
        ("(x : Int, &block : Int -> nil)", "only a block"),
        ("(&block : (String, Int) -> nil)", "one parameter"),
        ("(&block : () -> nil)", "one parameter"),
        ("(&block : String -> nil)", "does not fit"),
    ] {
        let source =
            format!("class Bag\n  include Enumerable(Int)\n  def each{params}\n  end\nend");
        let found = errors(&source);
        let [(place, message)] = found.as_slice() else {
            panic!("{found:?}\n{source}");
        };
        assert!(place.contains("each") || params.contains(place), "{place}");
        assert!(message.contains(words), "{message}\n{source}");
        assert!(message.contains("each"), "{message}");
    }
}

#[test]
fn private_each() {
    let each = EACH.replace("def each", "private def each");
    let source = format!("class Bag\n  include Enumerable(Int)\n{each}end");
    let found = errors(&source);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.contains("`private`"), "{found:?}");
}

#[test]
fn wrong_types_of_elements() {
    for types in ["", "(Int, Int)"] {
        let source = format!("class Bag\n  include Enumerable{types}\n{EACH}end");
        let found = errors(&source);
        assert_eq!(found.len(), 1, "{found:?}\n{source}");
        assert!(found[0].0.contains("Enumerable"), "{found:?}");
        assert!(found[0].1.contains("one type"), "{found:?}");
    }
    let source = format!("class Bag\n  include Enumerable(Nope)\n{EACH}end");
    check_error(&source, "Nope", &["`Nope`"]);
}

#[test]
fn other_mixins_have_no_types() {
    let found = errors("mixin Cache\nend\nclass Bag\n  include Cache(Int)\nend");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.starts_with("not supported yet"), "{found:?}");
}

#[test]
fn own_enumerable() {
    check_ok("class Enumerable\nend\nputs Enumerable.new.to_s");
    let found = errors("mixin Enumerable\nend\nclass Bag\n  include Enumerable(Int)\nend");
    assert!(found[0].1.starts_with("not supported yet"), "{found:?}");
}

// Own methods

#[test]
fn own_method() {
    check_ok(&bag(
        "  def count(&block : Int -> Bool) : Int\n    5\n  end\n",
        "puts bag.count { |n| true }",
    ));
    for (method, words) in [
        (
            "def count(x : Int) : Int\n    5\n  end",
            "takes no arguments and a block",
        ),
        ("def count : Int\n    5\n  end", "a block"),
        (
            "def count(&block : Int -> Bool) : String\n    \"\"\n  end",
            "gives",
        ),
        (
            "private def count(&block : Int -> Bool) : Int\n    5\n  end",
            "`private`",
        ),
    ] {
        let source = bag(&format!("  {method}\n"), "");
        let found = errors(&source);
        let [(place, message)] = found.as_slice() else {
            panic!("{found:?}\n{source}");
        };
        assert!(place.contains("count"), "{place}");
        assert!(message.contains(words), "{message}");
        assert!(message.contains("`count`"), "{message}");
    }
}

#[test]
fn field_with_the_name_of_a_method() {
    let source = bag("  count : Int = 0\n", "");
    let found = errors(&source);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.contains("`count` is a method of mixin"));
}

// Calls

/// In a dynamic file these are a `panic`.
#[test]
fn wrong_calls() {
    for (call, place, words) in [
        ("bag.group_by", "", ["`group_by`", "needs a block"]),
        (
            "bag.partition { true }",
            "{ true }",
            ["`partition`", "parameters: 1"],
        ),
        ("bag.reduce { |a, b| a }", "", ["`reduce`", "start with"]),
        ("bag.first(\"a\")", "\"a\"", ["`first`", "expected `Int`"]),
        ("bag.first(1, 2)", "", ["`first`", "one argument"]),
        ("bag.map(1) { |n| n }", "", ["`map`", "no arguments"]),
        (
            "bag.flat_map { |n| n }",
            "",
            ["`flat_map` must give an array", "`Int`"],
        ),
        (
            "bag.group_by { |n| [n] }",
            "",
            ["`Array(Int)`", "cannot be a key"],
        ),
        (
            "bag.sort_by { |n| n > 1 }",
            "",
            ["`sort_by`", "the block gives `Bool`"],
        ),
        ("bag.select { |n| n }", "n", ["`Bool`", "`Int`"]),
        ("bag.map! { |n| n }", "", ["`!`", "`map`"]),
        ("bag.nope", "", ["`nope`", "`Bag`"]),
        ("bag.map { |n| n.nope }", "n.nope", ["`Int`", "`nope`"]),
        (
            "x : Array(String) = bag.to_a",
            "bag.to_a",
            ["Array(String)", "Array(Int)"],
        ),
        ("puts 5 + bag.first", "bag.first", ["nil", "Int"]),
        ("[1].flat_map { |n| n }", "", ["`flat_map`", "`Int`"]),
        ("[\"a\"].sum", "", ["`sum`", "`String`"]),
        ("bag.sort_in_place", "", ["`sort_in_place`", "`Bag`"]),
    ] {
        let source = bag("", call);
        let found = errors(&source);
        let [(at, message)] = found.as_slice() else {
            panic!("{call}: {found:?}");
        };
        let place = if place.is_empty() { call } else { place };
        if place != "bag.first" {
            assert_eq!(*at, place, "{message}");
        }
        for word in words {
            assert!(message.contains(word), "{call}: {message}");
        }
    }
}

#[test]
fn order_of_elements() {
    let source = "struct Song
  title : String
end
class Songs
  include Enumerable(Song)
  def each(&block : Song -> nil)
    block.call(Song.new(title: \"a\"))
  end
end
Songs.new.max";
    let source = source.replace("    block.call", "    try block.call");
    check_error(&source, "Songs.new.max", &["`max`", "`<=>`", "`Song`"]);
}

#[test]
fn errors_of_each() {
    let source = "error Broken
end
class Bag
  include Enumerable(Int)
  def each(&block : Int -> nil) raises Broken
    try block.call(1)
    raise Broken.new
  end
end
def all : Array(Int)
  Bag.new.map { |n| n }
end";
    let found = errors(source);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.contains("`map` can raise `Broken`"), "{found:?}");
}

#[test]
fn elements_of_a_mixin_are_dynamic() {
    let size = "def size(items : Enumerable) : Int\n  items.count { |n| true }\nend\n";
    check_ok(&format!("{size}puts size([1]), size(Set[1]), size(1..2)"));
    let source = format!("{size}puts size({{1 => 2}})");
    check_error(&source, "{1 => 2}", &["`Enumerable`", "Hash"]);
}

#[test]
fn borrowed_array() {
    let show = |body: &str, result: &str| {
        format!("def show(items : borrow Array(Array(Int))) : {result}\n  {body}\nend")
    };
    for (body, result) in [
        ("items.reject { |x| true }.size", "Int"),
        ("items.count { |x| x.empty? }", "Int"),
        ("items.sort_by { |x| x.size }.size", "Int"),
        ("items.map { |x| x.size }", "Array(Int)"),
    ] {
        check_ok(&show(body, result));
    }
    let body = "items.each_with_index { |x, i| puts i }";
    let source = show(body, "Array(Array(Int))");
    check_error(&source, body, &["`items` is borrowed"]);
}

#[test]
fn condition_of_a_branch() {
    let case = |condition: &str| {
        format!("x = 1\ncase x\n  in n if {condition}\n    1\n  in _\n    2\nend")
    };
    check_ok(&case("[1, 2].any? { |k| k == n }"));
    check_ok(&case("(1..5).find { |k| k > n } == 2"));
    // A new array can be changed: nobody else sees it.
    check_ok(&case("[1].any? { |k| ([k] << n).size == 2 }"));
    let source = case("[1].all? { |k| k == gets.size }").replace("gets.size", "read");
    let source = format!("def read : Int\n  puts 1\n  1\nend\n{source}");
    let found = errors(&source);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.contains("change nothing"), "{found:?}");
}

#[test]
fn branches_with_the_mixin() {
    let kind = |ty: &str, rest: &str| {
        format!(
            "def kind(x : {ty}) : Int\n  case x\n    in e : Enumerable\n      1\n{rest}  end\nend"
        )
    };
    let bag = bag("", "");
    check_ok(&format!("{bag}\n{}", kind("Bag", "")));
    check_ok(&format!("{bag}\n{}", kind("Bag?", "    in nil\n      2\n")));
    let source = format!("{bag}\n{}", kind("Bag?", ""));
    assert_eq!(errors(&source).len(), 1);
}

/// The functions of the library are not seen in a program.
#[test]
fn functions_of_the_library_are_hidden() {
    for (code, place) in [
        ("puts count([1])", "count([1])"),
        ("reject([1]) { |n| true }", "reject([1]) { |n| true }"),
        ("puts partition", "partition"),
    ] {
        let found = errors(code);
        let [(at, message)] = found.as_slice() else {
            panic!("{code}: {found:?}");
        };
        assert_eq!(*at, place);
        assert!(!message.contains("did you mean"), "{message}");
    }
    check_ok("def count(x : Int) : Int\n  x\nend\nputs count(1)");
}
