//! Types of the code that `dzyga lsp` shows.

use dzyga_ir::lower_seeing;
use dzyga_syntax::{Sources, parse_one};

/// All types that were seen for this code, by its number among the same pieces.
fn seen(source: &str, code: &str, number: usize) -> Vec<String> {
    let mut sources = Sources::default();
    sources.add("a.dzg", source);
    let tree = parse_one(source, 0).unwrap();
    let start = source.match_indices(code).nth(number).unwrap().0;
    let lowered = lower_seeing(&[tree], false, &sources);
    let seen = lowered.seen.into_iter();
    let mut types: Vec<String> = seen
        .filter(|(span, _)| (span.start, span.end) == (start, start + code.len()))
        .map(|(_, ty)| ty)
        .collect();
    types.dedup();
    types
}

#[test]
fn variables_calls_and_parameters() {
    let source = "items = [1, 2]\nitems.each { |one| puts one.to_s }\n\
                  def half(a : Int) : Float\n  a.to_f\nend\nputs half(3)\n\
                  for key, value in {\"a\" => 1.5}\n  puts key, value\nend\n";
    for (code, number, want) in [
        ("items", 0, "Array(Int)"),
        ("items", 1, "Array(Int)"),
        ("one", 0, "Int"),
        ("one.to_s", 0, "String"),
        ("half(3)", 0, "Float"),
        ("a.to_f", 0, "Float"),
        ("key", 1, "String"),
        ("value", 1, "Float"),
    ] {
        assert_eq!(seen(source, code, number), [want], "{code}");
    }
}

/// Errors of types and names do not hide the rest.
#[test]
fn a_program_with_errors() {
    let source = "a = [1.5]\nb = nope(1)\nc = 1 + \"a\"\nputs a.size\n";
    assert_eq!(seen(source, "a.size", 0), ["Int"]);
    assert_eq!(seen(source, "a", 0), ["Array(Float)"]);
}

#[test]
fn a_check_for_nil() {
    let source = "name : String? = nil\nif name\n  puts name\nend\nputs name\n";
    assert_eq!(seen(source, "name", 2), ["String"]);
    assert_eq!(seen(source, "name", 3), ["String?"]);
}
