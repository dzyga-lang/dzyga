//! Comments above declarations and code in them.

use dzyga_syntax::Sources;
use dzyga_syntax::docs::{Comment, CommentPart, declarations, example_code};
use dzyga_syntax::parse_one;

/// The names of declarations with a comment and what is in it: `+` stands before an example.
#[track_caller]
fn check(source: &str, expected: &[(&str, &[&str])]) {
    let sources = Sources::one("a.dzg", source);
    let tree = parse_one(source, 0).unwrap_or_else(|errors| panic!("{source}\n{errors:?}"));
    let mut found = Vec::new();
    for declared in declarations(&tree.body) {
        let Some(comment) = Comment::above(&sources, declared.start) else {
            continue;
        };
        let parts = comment.parts().into_iter().map(|part| {
            let (mark, lines) = match part {
                CommentPart::Text(lines) => ("", lines),
                CommentPart::Code(lines) => ("+", lines),
            };
            for line in &lines {
                assert!(source[line.start..].starts_with(&line.text), "{source}");
            }
            let lines: Vec<&str> = lines.iter().map(|line| &*line.text).collect();
            format!("{mark}{}", lines.join("\n"))
        });
        found.push((declared.name, parts.collect::<Vec<_>>()));
    }
    let found: Vec<(&str, Vec<&str>)> = found
        .iter()
        .map(|(name, parts)| (&**name, parts.iter().map(|part| &**part).collect()))
        .collect();
    let expected: Vec<(&str, Vec<&str>)> = expected
        .iter()
        .map(|(name, parts)| (*name, parts.to_vec()))
        .collect();
    assert_eq!(found, expected, "{source}");
}

/// The comment of a function, without `#`.
#[track_caller]
fn check_parts(comment: &str, expected: &[&str]) {
    let lines: String = comment.lines().map(|line| format!("#{line}\n")).collect();
    check(&format!("{lines}def f\nend\n"), &[("f", expected)]);
}

#[test]
fn everything_that_is_declared() {
    let source = "# 1\nmodule Bank\n  # 2\n  LIMIT = 5\n  # 3\n  def pay\n  end\n  # 4\n  \
                  class Account\n    # 5\n    A = 5\n    # 6\n    def self.open\n    end\n    # 7\n    \
                  private def pin\n    end\n    # 8\n    struct Inner\n    end\n    # 9\n    \
                  def a=(x : Int)\n    end\n  end\n  # 10\n  enum Kind\n    a\n  end\n  # 11\n  \
                  error Lost\n  end\nend\n# 12\nmixin Named\n  # 13\n  abstract def name : String\n\
                  end\n# 14\nmacro m\nend\n# 15\ndecorator d\n  around do |c|\n    try c.run\n  \
                  end\nend\n# no\nextend Int\n  # 16\n  def twice\n  end\nend\n";
    let names = [
        "Bank",
        "Bank::LIMIT",
        "Bank.pay",
        "Bank::Account",
        "Bank::Account::A",
        "Bank::Account.open",
        "Bank::Account.pin",
        "Bank::Account::Inner",
        "Bank::Account.a=",
        "Bank::Kind",
        "Bank::Lost",
        "Named",
        "Named.name",
        "m",
        "d",
        "Int.twice",
    ];
    let numbers: Vec<String> = (1..=names.len()).map(|number| number.to_string()).collect();
    let numbers: Vec<[&str; 1]> = numbers.iter().map(|number| [&**number]).collect();
    let expected = names.iter().zip(&numbers);
    let expected: Vec<(&str, &[&str])> = expected.map(|(name, text)| (*name, &text[..])).collect();
    check(source, &expected);
}

#[test]
fn which_comment_it_is() {
    check("# a\n\ndef f\nend\n", &[]);
    check("x = 5 # a\ndef f\nend\n", &[]);
    check("def f\nend\n", &[]);
    check("# dynamic\ndef f\nend\n", &[]);
    check(
        "#!/bin/dzyga\n# dynamic\n# a\ndef f\nend\n",
        &[("f", &["a"])],
    );
    check(
        "# a\n#b\r\n#\r\n  # c\r\ndef f\r\nend\r\n",
        &[("f", &["a\nb\n\nc"])],
    );
    check(
        "decorator d\n  around do |c|\n    try c.run\n  end\nend\n# a\n@d\n@d\ndef f\nend\n",
        &[("f", &["a"])],
    );
    let in_quote = "macro m\n  quote\n    # a\n    def f\n    end\n  end\nend\n";
    check(in_quote, &[]);
}

#[test]
fn code_in_a_comment() {
    check_parts(
        " a\n\n   b\n     c\n\n   d\n e",
        &["a", "+  b\n    c\n\n  d", "e"],
    );
    check_parts("   a\n Or:\n\n   b", &["+  a", "Or:", "+  b"]);
    check_parts(" - one\n   two\n\n x", &["- one\n  two\n\nx"]);
    check_parts(
        " a\n\n ```\n   b\n\n   c\n ```\n   d\n\n   e",
        &["a\n\n```\n  b\n\n  c\n```\n  d", "+  e"],
    );
    check_parts("\n  a\n\n", &[" a"]);
    check_parts("\n\n", &[]);
}

#[test]
fn places_in_an_example() {
    let source =
        "class A\n  # a\n  #\n  #   x = [\n  #\n  #     1 # one\n  #   ]\n  def f\n  end\nend\n";
    let sources = Sources::one("a.dzg", source);
    let place = source.find("def").unwrap();
    let parts = Comment::above(&sources, place).unwrap().parts();
    let CommentPart::Code(lines) = &parts[1] else {
        panic!("it is code: {parts:?}");
    };
    let (code, start) = example_code(&sources, lines);
    assert_eq!(code, "x = [\n   \n        1 # one\n      ]");
    assert_eq!(start, source.find("x = ").unwrap());
    assert_eq!(source[start..].find('1'), code.find('1'));
}
