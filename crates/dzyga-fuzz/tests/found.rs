//! What the long runs have found, as small as it gets. What is not fixed yet has `#[ignore]`.
//! After a fix remove it and the line in `src/known.rs`.

use dzyga_ir::lower;
use dzyga_syntax::{Sources, parse};

/// The first error of the program as a person sees it.
#[track_caller]
fn error(source: &str) -> String {
    let errors = parse(source).unwrap_err();
    errors[0].render(&Sources::one("a.dzg", source))
}

#[test]
fn broken_interpolation_in_a_block() {
    for (source, wrong) in [
        ("puts [1].map { |x| \"#{|}\" }", "|}"),
        ("a do \"#{1 2}\" end", "2}"),
        ("f(1, 2, 3) { \"#{)}\" }", ")}"),
    ] {
        let place = source.find(wrong).unwrap() + 1;
        let error = error(source);
        assert!(error.starts_with(&format!("a.dzg:1:{place}: ")), "{error}");
    }
}

#[test]
fn interpolation_in_a_part_of_a_condition() {
    error("def f(n : Int) : Int\n  n\nend\nputs(true ? \"#{[f 1]}\" : \"b\")");
}

#[test]
fn contract_after_an_error() {
    let add = "def add(n : Int) : Int\n  requires n > 0\n  n\nend\n";
    let logged = "decorator logged\n  around do |call|\n    try call.run\n  end\nend\n";
    let twice = format!("{logged}@logged\ndef f\nend\n@logged\ndef f\nend\n");
    let version = "struct V\n  include Comparable\n  n : Int\n  def <=>(other : V) : Int\n    1\n  end\nend\n";
    for (source, wrong) in [
        (format!("{add}{add}"), Some("function `add` already exists")),
        (twice, Some("function `f` already exists")),
        (format!("class A < Lost\nend\n{add}"), Some("`Lost`")),
        // The library is found only after an error.
        (format!("{version}{add}puts add(1)"), None),
    ] {
        let errors = lower(&parse(&source).unwrap()).program.err();
        let messages: Vec<_> = errors.iter().flatten().map(|e| &*e.message).collect();
        match wrong {
            Some(wrong) => assert!(messages[0].contains(wrong), "{messages:?}\n{source}"),
            None => assert!(messages.is_empty(), "{messages:?}\n{source}"),
        }
    }
}
