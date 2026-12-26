use std::fs;

use super::*;

/// All examples, cut after each line.
fn unfinished_examples(check: impl Fn(&str)) {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let mut count = 0;
    for file in fs::read_dir(folder).unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_none_or(|end| end != "dzg") {
            continue;
        }
        let text = fs::read_to_string(path).unwrap();
        for (end, _) in text.match_indices('\n') {
            check(&text[..end]);
            count += 1;
        }
    }
    assert!(count > 1000);
}

fn without_colors(text: &str) -> String {
    let mut parts = text.split("\x1b[");
    let mut result = parts.next().unwrap().to_string();
    for part in parts {
        result += part.split_once('m').unwrap().1;
    }
    result
}

#[test]
fn colors_change_nothing_else() {
    unfinished_examples(|text| assert_eq!(without_colors(&colored(text)), text));
}

#[test]
fn any_text_is_fine() {
    let odd = [
        "\"#{\"#{",
        "\"a#{x.",
        ")]}",
        ".",
        "?.",
        "::",
        "a.",
        "\"\"\"\n#{",
        "€.я",
        "\\",
        "\t.",
        "|",
        "{ |",
    ];
    let check = |text: &str| {
        colored(text);
        depth(text);
        own_names(text);
        at_cursor(text);
        dedented(text, 'd');
    };
    odd.iter().for_each(|text| check(text));
    unfinished_examples(|text| {
        // Tab can be pressed in the middle of a line too.
        let half = text.len() - text.rsplit('\n').next().unwrap().len() / 2;
        check(text);
        check(
            &text[..(0..=half)
                .rev()
                .find(|at| text.is_char_boundary(*at))
                .unwrap()],
        );
    });
}

/// All bodies of the examples are closed at the end.
#[test]
fn whole_examples() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    for file in fs::read_dir(folder).unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_some_and(|end| end == "dzg") {
            let text = fs::read_to_string(&path).unwrap();
            let lines = text.lines().scan(0, |start, line| {
                *start += line.len() + 1;
                Some((*start - line.len() - 1, line))
            });
            assert_eq!(depth(&text), 0, "{}", path.display());
            // `end` stands where the editor puts it.
            for (start, line) in lines.filter(|(_, line)| line.trim() == "end") {
                let before = depth(&text[..start]);
                let indent = line.len() - line.trim_start().len();
                assert_eq!(
                    indent,
                    (before - 1) * 2,
                    "{}: {}",
                    path.display(),
                    &text[..start]
                );
            }
        }
    }
}

#[test]
fn colors() {
    let check = |text: &str, colored_text: &str| {
        let shown = colored(text).replace("\x1b[0m", ">").replace("\x1b[", "<");
        assert_eq!(shown, colored_text);
    };
    check("def f(x = \"ab", "<35mdef> f(x = <32m\"ab>");
    check("X = 1.5 # a", "<33mX> = <36m1.5> <90m# a>");
    check("\"a#{x + 1}b\"", "<32m\"a#{>x<32m >+<32m ><36m1><32m}b\">");
    check("actor A", "<35mactor> <33mA>");
    check("single actor A", "single <35mactor> <33mA>");
    check("supervisor Root", "<35msupervisor> <33mRoot>");
    check("a.class", "a.class");
}

#[test]
fn indent_of_a_new_line() {
    for (text, levels) in [
        ("def f", 1),
        ("class A", 1),
        ("config A", 1),
        ("config A\n  on :test, :production", 2),
        (
            "config A\n  on :test\n    a = 1\n  end\n  on :production",
            2,
        ),
        ("config A\n  on :test\n    a = true\n  end\nend", 0),
        ("config A\n  a : Int = 1\nend\non :test", 0),
        ("on :test", 0),
        ("config = 5", 0),
        ("struct A", 1),
        ("struct A(Int)", 0),
        ("struct A(Int)\n  def f", 2),
        ("struct A(Int)\ndef f", 1),
        ("struct A(T)\n  item : T", 1),
        ("enum A", 1),
        ("module A", 1),
        ("mixin A", 1),
        ("actor A", 1),
        ("single actor A\n  def f", 2),
        ("internal main actor A", 1),
        ("supervisor Root", 1),
        ("supervisor Root\n  child A\nend", 0),
        ("supervisor = 1", 0),
        ("main = 1", 0),
        ("error A", 1),
        ("extend Int", 1),
        ("macro a\n  quote", 2),
        ("if a", 1),
        ("x = if a", 1),
        ("unless a", 1),
        ("x = unless a", 1),
        ("while a", 1),
        ("for a in b", 1),
        ("case a", 1),
        ("begin", 1),
        ("f do |x|", 1),
        ("f {", 1),
        ("f(", 1),
        ("f([", 2),
        ("class A\n  def f\n    if x", 3),
        ("class A\n  abstract def f", 1),
        ("def f\nend", 0),
        ("puts 1 if x", 0),
        ("return if x", 0),
        ("puts 1 unless x", 0),
        ("return unless x", 0),
        ("x.unless", 0),
        ("f(unless: 1)", 0),
        ("x.class", 0),
        ("f(if: 1)", 0),
        ("error = 1", 0),
        ("end end )", 0),
        ("\"def f\" # if", 0),
        ("1 +", 0),
    ] {
        assert_eq!(depth(text), levels, "{text}");
    }
}

#[test]
fn words_one_level_out() {
    for (before, letter, line) in [
        ("def f\n  en", 'd', Some("end")),
        ("def f\n  if x\n    els", 'e', Some("  else")),
        ("def f\n  unless x\n    els", 'e', Some("  else")),
        ("def f\n  if x\n    elsi", 'f', Some("  elsif")),
        ("begin\n  rescu", 'e', Some("rescue")),
        ("begin\n  finall", 'y', Some("finally")),
        ("f(\n  ", ')', Some(")")),
        ("f [\n  ", ']', Some("]")),
        ("f {\n  ", '}', Some("}")),
        // It is already there.
        ("def f\nen", 'd', None),
        ("def f\n  if x\n  en", 'd', None),
        // It is not a word of its own.
        ("def f\n  x en", 'd', None),
        ("def f\n  sen", 'd', None),
        ("x = \"\"\"\n  en", 'd', None),
        ("  en", 'd', Some("end")),
    ] {
        assert_eq!(dedented(before, letter).as_deref(), line, "{before}");
    }
}

#[test]
fn expression_before_a_dot() {
    for (text, expected) in [
        ("a.b", "a"),
        ("f(1, 2).b", "f(1, 2)"),
        ("puts a[1][2].b", "a[1][2]"),
        ("puts [1].b", "[1]"),
        ("a.map { |x| x }.b", "a.map { |x| x }"),
        ("1 + a&.b", ""),
        ("x = A::B.new(1).b", "A::B.new(1)"),
        ("a + \"x\".b", "\"x\""),
        ("f(a.b", "a"),
        ("self.b", "self"),
        ("-a.b", "a"),
        ("end.b", ""),
        (".b", ""),
        (").b", ""),
    ] {
        let found = match at_cursor(text).0 {
            Around::After { receiver, .. } => &text[receiver],
            _ => "",
        };
        assert_eq!(found, expected, "{text}");
    }
}
