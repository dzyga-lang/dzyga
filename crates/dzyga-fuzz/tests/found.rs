//! What the long runs have found and what is not fixed yet, as small as it gets.
//! After a fix remove `#[ignore]` here and the line in `src/known.rs`.

use dzyga_syntax::{Sources, parse};

/// The first error of the program as a person sees it.
#[track_caller]
fn error(source: &str) -> String {
    let errors = parse(source).unwrap_err();
    errors[0].render(&Sources::one("a.dzg", source))
}

#[test]
#[ignore = "the parser panics: `string` does not put the tokens back after an error in `#{}`"]
fn broken_interpolation_in_a_block() {
    for source in [
        "puts [1].map { |x| \"#{|}\" }",
        "a do \"#{1 2}\" end",
        "f(1, 2, 3) { \"#{)}\" }",
    ] {
        let place = source.find("#{").unwrap() + 3;
        assert!(
            error(source).starts_with(&format!("a.dzg:1:{place}")),
            "{source}"
        );
    }
}

#[test]
#[ignore = "the parser panics: `part_at` of `?:` is used inside `#{}`, where tokens are others"]
fn interpolation_in_a_part_of_a_condition() {
    error("def f(n : Int) : Int\n  n\nend\nputs(true ? \"#{[f 1]}\" : \"b\")");
}
