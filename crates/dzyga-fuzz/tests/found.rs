//! What the long runs have found, as small as it gets. What is not fixed yet has `#[ignore]`.
//! After a fix remove it and the line in `src/known.rs`.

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
