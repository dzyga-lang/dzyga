//! What is checked before the run in calls of `parallel_map`.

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

/// `parallel_map` with this code in the block. There are `total`, `pages`, `ages` and `point`.
fn block(code: &str) -> String {
    format!(
        "struct Point\n  x : Int\n  def move\n    x += 1\n  end\nend
total = 0\npages = [0]\nages = {{\"a\" => 1}}\npoint = Point.new(x: 0)
[1, 2].parallel_map(limit: 2) do |n|\n  {code}\n  n\nend
puts total, pages, ages, point.x"
    )
}

/// A class with the field `count` and a method with this code in the block.
fn in_method(kind: &str, code: &str) -> String {
    format!(
        "{kind} Box\n  count : Int = 0\n  items : Array(Int) = []\n  def add : Int\n    count += 1\n    \
         count\n  end\n  def run : Array(Int)\n    own = count\n    \
         [1, 2].parallel_map(limit: 2) do |n|\n      {code}\n      n + own\n    end\n  end\nend"
    )
}

// The call

#[test]
fn type_of_the_result() {
    check_error(
        "x : Array(Int) = [1].parallel_map(limit: 2) { |n| \"#{n}\" }",
        "[1].parallel_map(limit: 2) { |n| \"#{n}\" }",
        &["`Array(String)`"],
    );
    check_ok("x : Array(Int?) = [1].parallel_map(limit: 2) { |n| nil }");
}

#[test]
fn hash_has_none() {
    let source = "{1 => 2}.parallel_map(limit: 2) { |k, v| k }";
    check_error(source, source, &["has no method `parallel_map`"]);
}

#[test]
fn no_limit() {
    for args in ["", "(10)", "(size: 10)", "(1, limit: 2)"] {
        let source = format!("[1].parallel_map{args} {{ |n| n }}");
        check_error(&source, &source, &["`parallel_map(limit: 10)"]);
    }
    let source = "args = [1]\n[1].parallel_map(*args) { |n| n }";
    check_error(source, "[1].parallel_map(*args) { |n| n }", &["limit: 10"]);
}

#[test]
fn limit_is_not_a_number() {
    check_error(
        "[1].parallel_map(limit: \"10\") { |n| n }",
        "\"10\"",
        &["`Int`", "`String`"],
    );
}

#[test]
fn no_block() {
    let source = "[1].parallel_map(limit: 10)";
    check_error(source, source, &["`parallel_map` needs a block"]);
}

#[test]
fn own_method_of_the_same_name() {
    let class = |def: &str| {
        format!(
            "class Bag\n  include Enumerable(Int)\n  def each(&block : Int -> nil)\n    \
             try [1].each {{ |n| try block.call(n) }}\n  end\n  {def}\n    [1]\n  end\nend"
        )
    };
    check_ok(&class(
        "def parallel_map(limit : Int, &block : Int -> Int) : Array(Int)",
    ));
    let errors = errors_of(&class("def parallel_map(&block : Int -> Int) : Array(Int)"));
    assert!(
        errors[0].contains("takes one argument and a block"),
        "{errors:?}"
    );
}

fn errors_of(source: &str) -> Vec<String> {
    errors(source).into_iter().map(|(_, text)| text).collect()
}

// Errors in the block

#[test]
fn no_try() {
    let find =
        "error NotFound\nend\ndef find(n : Int) : Int raises NotFound\n  raise NotFound.new\nend\n";
    let call = |name: &str| format!("{find}[1].{name} {{ |n| try find(n) }}");
    let place = |name: &str| format!("[1].{name} {{ |n| try find(n) }}");
    let text = |name: &str| {
        let source = call(name);
        let errors = errors(&source);
        assert_eq!(errors[0].0, place(name));
        errors[0].1.replace("parallel_map", "map")
    };
    assert_eq!(text("map"), text("parallel_map(limit: 1)"));
    check_ok(&format!(
        "{find}[1].parallel_map(limit: 1) {{ |n| find(n) rescue 0 }}"
    ));
    check_ok(&format!(
        "{find}def all : Array(Int) raises NotFound
  try [1].parallel_map(limit: 1) {{ |n| try find(n) }}\nend"
    ));
}

// The block does not change anything outside

#[test]
fn assignment() {
    let words = ["`total`", "Return the value"];
    check_error(&block("total += n"), "total += n", &words);
    check_error(&block("total = n"), "total = n", &words);
    check_error(&block("[1].each { |i| total += i }"), "total += i", &words);
    check_error(
        &block("add = ->(i : Int) { total += i }\n  add.call(n)"),
        "total += i",
        &words,
    );
    check_error(
        &block("add = ->(i : Int) { [i].each { |k| total += k } }\n  add.call(n)"),
        "total += k",
        &words,
    );
    check_error(
        "total = 0\n[1].parallel_map(limit: 1, &->(n : Int) { total += n })\nputs total",
        "total += n",
        &words,
    );
}

#[test]
fn own_fields() {
    for (code, place) in [
        ("count += 1", "count += 1"),
        ("self.count = 1", "self.count"),
    ] {
        check_error(&in_method("class", code), place, &["`count`"]);
    }
    check_error(
        &in_method("class", "items << n"),
        "items << n",
        &["`items`"],
    );
    check_ok(&in_method("class", "add"));
}

#[test]
fn outer_struct() {
    check_error(&block("point.x = 1"), "point.x", &["`point`"]);
    check_error(&block("point.move"), "point.move", &["`point`"]);
}

#[test]
fn outer_collections() {
    check_error(&block("pages << n"), "pages << n", &["`pages`"]);
    check_error(&block("pages[0] = n"), "pages[0]", &["`pages`"]);
    check_error(&block("ages[\"a\"] = 1"), "ages[\"a\"]", &["`ages`"]);
    // It only reads the number.
    check_ok(&block("puts total << 2"));
}

// Leaving the block

#[test]
fn leaving() {
    check_error(&block("break if n == 1"), "break", &["`break`", "`next`"]);
    let source = |code: &str| {
        format!(
            "def f : Int\n  [1].parallel_map(limit: 1) do |n|\n    {code}\n    n\n  end\n  5\nend"
        )
    };
    let words = ["`return`", "`next`"];
    check_error(&source("return 1 if n == 1"), "return 1", &words);
    check_error(&source("[2].each { |i| return i }"), "return i", &words);
}

#[test]
fn allowed() {
    check_ok(&block(
        "own = 0\n  own += n\n  loop { break }\n  [1].each { |i| break }\n  while true\n    break\n  \
         end\n  f = ->(x : Int) { return x }\n  own += f.call(n)\n  mine = [n]\n  mine << 1",
    ));
}

#[test]
fn block_of_the_function_around() {
    let source = |code: &str| {
        format!(
            "def f(&block : Int -> Int) : Array(Int)\n  \
             try [1].parallel_map(limit: 1) {{ |n| {code} }}\nend"
        )
    };
    check_error(&source("try block.call(n)"), "block.call(n)", &["block"]);
    check_error(
        &source("(try [n].map(&block)).size"),
        "[n].map(&block)",
        &["block"],
    );
}

// Actors

#[test]
fn self_of_an_actor() {
    for (code, place) in [
        ("puts count", "count"),
        ("add", "add"),
        ("self.add", "self.add"),
    ] {
        check_error(&in_method("actor", code), place, &["`self`", "variable"]);
    }
    check_ok(&in_method("actor", "puts own"));
}
