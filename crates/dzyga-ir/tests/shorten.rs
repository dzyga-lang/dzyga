//! What stays of the code after `shorten`.

use dzyga_ir::{lower, shorten};
use dzyga_syntax::parse;

/// The text IR of a program from `f` on, after `shorten`.
#[track_caller]
fn check(source: &str, expected: &str) {
    let mut program = lower(&parse(source).unwrap()).checked().unwrap();
    shorten(&mut program);
    let text = program.to_string();
    let start = text.find("fn f(").expect("the function is called `f`");
    let actual = text[start..].trim();
    assert_eq!(actual, expected.trim(), "\n{actual}");
}

#[test]
fn an_operator_reads_variables_themselves() {
    check(
        "def f(a : Int, b : Int) : Int\n  a + b\nend",
        "
fn f(a.0, b.1)
b0:
  %4 = a.0 + b.1
  return %4
",
    );
}

#[test]
fn a_number_from_the_code_becomes_a_part_of_the_operator() {
    check(
        "def f(a : Int) : Int\n  a = a - 1\n  a\nend",
        "
fn f(a.0)
b0:
  a.0 = a.0 - 1
  return a.0
",
    );
}

#[test]
fn a_copy_stays_if_other_code_runs_before_the_operator() {
    check(
        "def f(a : Int) : Int\n  a + [1].map { |n| a = n }.first!\nend",
        "
fn f(a.0)
r0 = bang
b0:
  %1 = a.0
  %2 = 1
  %3 = [%2]
  %4 = %3.map() { <block1> }
  jump b1
b1 in r0:
  %5 = %4.first!()
  %6 = not nil %5
  jump b2
b2:
  %7 = %1 + %6
  return %7

fn <block1>(n.0)
b0:
  %1 = n.0
  %2 = ^1 a.0 = %1
  return %1
",
    );
}

#[test]
fn copies_of_structs_stay() {
    check(
        "struct P\n  x : Int\nend\n\ndef f(a : P) : P\n  a\nend",
        "
fn f(a.0)
b0:
  %1 = a.0
  return %1
",
    );
}
