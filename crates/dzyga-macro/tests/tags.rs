//! Macros next to a string: `sql"..."`. `string-macros`.

mod common;

use common::*;

const SHOUT: &str = "macro shout(text)\n  quote\n    \"#{$text}!\"\n  end\nend\n";

const SQL: &str = "class Query\n  parts : Array(String)\n  values : Array(Int)\nend\n\
                   macro sql(text)\n  compile_error \"empty query\" if text.parts[0] == \"\"\n  \
                   dbg text.parts\n  dbg text.values.size\n  \
                   parts = text.parts\n  values = text.values\n  quote\n    \
                   Query.new(parts: $parts, values: $values)\n  end\nend\n";

#[test]
fn call() {
    for (code, output) in [
        ("puts shout\"hi\"", "hi!\n"),
        ("puts shout\"hi\".size", "3\n"),
        ("n = 5\nputs shout\"n is #{n + 1}\"", "n is 6!\n"),
        ("x = shout \"hi\"\nputs x", "hi!\n"),
        ("puts [shout\"a\", shout\"b\"]", "[\"a!\", \"b!\"]\n"),
        ("puts shout\"a #{shout\"b\"}\"", "a b!!\n"),
        (
            "def f : String\n  shout\"x\" if true\nend\nputs f ?? \"\"",
            "x!\n",
        ),
    ] {
        let code = code.replace("def f : String\n", "def f : String?\n");
        check(&format!("{SHOUT}{code}\n"), output);
    }
}

#[test]
fn long_string() {
    let source = "macro html(text)\n  value = text.value\n  quote\n    $value\n  end\nend\n\
                  puts html\"\"\"\n  <p>\n    a\n  </p>\n  \"\"\"\n";
    let plain = "puts \"\"\"\n  <p>\n    a\n  </p>\n  \"\"\"\n";
    let expected = launch(&[("a.dzg", plain)]).output;
    assert!(expected.starts_with("<p>\n  a\n"), "{expected}");
    check(source, &expected);
}

#[test]
fn line_of_a_class() {
    check(
        "macro fields(text)\n  text.value.split.map do |name|\n    quote\n      \
         $(name) : Int = 1\n    end\n  end\nend\n\
         class A\n  fields\"a b\"\nend\nputs A.new(b: 5)\n",
        "A(a: 1, b: 5)\n",
    );
}

#[test]
fn no_such_macro() {
    for source in ["puts\"x\"\n", "macro m(a)\n  nil\nend\nputs\"x\"\n"] {
        check_error(source, "puts", &["no macro `puts`", "`puts \"...\"`"]);
    }
    check_error("class A\n  puts\"x\"\nend\n", "puts", &["no macro `puts`"]);
}

#[test]
fn wrong_parameters() {
    let two = "macro two(a, b)\n  nil\nend\ntwo\"x\"\n";
    check_error(two, "two\"x\"", &["needs argument `b`"]);
    let none = "macro none()\n  nil\nend\nnone\"x\"\n";
    check_error(none, "\"x\"", &["takes 0 arguments, 1 given"]);
    let block = "macro block(a, &body)\n  nil\nend\nblock\"x\"\n";
    check_error(block, "block\"x\"", &["needs a block"]);
}

#[test]
fn parts_and_values() {
    let source = format!(
        "{SQL}id = 7\na = 1\nq = sql\"id = #{{id}} AND x = #{{a + 1}}\"\nputs q.parts, q.values\n"
    );
    let done = launch(&[("a.dzg", &source)]);
    assert_eq!(done.errors, []);
    assert_eq!(done.output, "[\"id = \", \" AND x = \", \"\"]\n[7, 2]\n");
    assert!(
        done.log
            .contains("text.parts = [\"id = \", \" AND x = \", \"\"]")
    );
    assert!(done.log.contains("text.values.size = 2"), "{}", done.log);
}

#[test]
fn parts_of_an_ordinary_string() {
    let source = format!("{SQL}q = sql(\"x\")\nputs q.parts, q.values\n");
    check(&source, "[\"x\"]\n[]\n");
    // Between values that touch there is an empty text.
    let source = format!("{SQL}q = sql(\"x#{{1}}#{{2}}\")\nputs q.parts, q.values\n");
    check(&source, "[\"x\", \"\", \"\"]\n[1, 2]\n");
}

#[test]
fn check_while_building() {
    let source = format!("{SQL}sql\"\"\n");
    check_error(&source, "sql\"\"", &["empty query"]);
}

#[test]
fn value_needs_no_insertions() {
    let source =
        "macro m(text)\n  name = text.value\n  quote\n    $name\n  end\nend\nputs m\"a#{1}\"\n";
    check_error(source, "\"a#{1}\"", &["needs a literal"]);
}

#[test]
fn parts_of_something_else() {
    let source = format!("{SQL}sql(5)\n");
    check_error(&source, "5", &["macro `sql` needs a string"]);
    let source = "macro m(x)\n  dbg x.values\n  nil\nend\nm(:a)\n";
    check_error(source, ":a", &["needs a string"]);
    let source = "macro m(x)\n  part = quote\n    1\n  end\n  dbg part.parts\n  nil\nend\nm(1)\n";
    check_line(source, 5, &["no value"]);
}

#[test]
fn values_are_pieces_of_code() {
    // A value of a string inside a string.
    let source = "macro m(text)\n  inner = text.values[0].values[0]\n  quote\n    $inner * 2\n  end\nend\n\
                  puts m\"a#{\"b#{1 + 2}\"}\"\n";
    check(source, "6\n");
    let source =
        "macro m(text)\n  dbg text.values[0].value\n  nil\nend\nm\"a#{5}\"\nm\"a#{b.c}\"\n";
    check_error(source, "b.c", &["needs a literal"]);
}

#[test]
fn array_of_pieces_in_an_expression() {
    let source = "macro all(text)\n  sums = text.values.map do |x|\n    quote\n      $x + 1\n    end\n  end\n  \
                  quote\n    x = $sums\n    x\n  end\nend\nx = all\"#{1}#{2}\"\nputs x\n";
    check(source, "[2, 3]\n");
}
