//! What types of blocks, lambdas and `let` change at run time: numbers from the code become
//! `Float`, and a result nobody can see becomes `nil`.

mod common;

use common::{check, check_dynamic};
use dzyga_ir::lower;
use dzyga_syntax::parse;

/// The output of an ordinary file: there are no type errors in it.
#[track_caller]
fn shows(source: &str, expected: &str) {
    let errors = lower(&parse(source).unwrap()).type_errors;
    assert_eq!(errors, [], "{source}");
    check(source, expected);
}

const DOUBLE: &str = "\
class Box
  handler : Int -> nil
end
def pass(f : Int -> nil) : (Int -> nil)
  f
end
double : Int -> Int = ->(x) { x * 2 }
handlers : Array(Int -> nil) = [double]
";

#[test]
fn number_becomes_float() {
    shows(
        "class Calc\n  def run(&block : Int -> Float) : Float\n    try block.call(0)\n  end\nend\n\
         calc = Calc.new\nputs calc.run { |_| 1 }\nputs calc.run { |_| next 2 }",
        "1.0\n2.0\n",
    );
    shows(
        "def f(&block : Float -> Float) : Float\n  try block.call(3)\nend\nputs f { |x| x / 2 }",
        "1.5\n",
    );
    shows(
        "f : Int -> Float = ->(x) do\n  return 1 if x > 5\n  0\nend\nputs f.call(9), f.call(1)",
        "1.0\n0.0\n",
    );
    shows(
        "rows : Array(Float) = [1, 2].map { |n| 0 }\nputs rows",
        "[0.0, 0.0]\n",
    );
    shows(
        "prices = [1.5]\nprices.each do |x|\n  x = 2\n  puts x\nend",
        "2.0\n",
    );
}

#[test]
fn result_nobody_can_see() {
    for code in [
        "handlers[0].call(1)",
        "Box.new(handler: double).handler.call(1)",
        "pass(double).call(1)",
    ] {
        shows(&format!("{DOUBLE}puts {code} ?? \"none\""), "none\n");
    }
    shows(
        &format!("{DOUBLE}puts [1, 2].map(&handlers[0])"),
        "[nil, nil]\n",
    );
    shows(
        &format!("{DOUBLE}puts [1, 2].map(&pass(double))"),
        "[nil, nil]\n",
    );
    // In a dynamic file the type of a variable without a written one may be wrong.
    check_dynamic(
        "f = ->(x : Int) { puts x }\nf = ->(x : Int) { 5 }\nputs f.call(1)",
        "5\n",
    );
}

#[test]
fn value_of_break() {
    shows(
        "found = (1..).each { |n| break n if n * n > 50 }\nputs found + 1",
        "9\n",
    );
    shows(
        "def f(items : Array(Int)) : Array(Int)\n  items.each { |n| break [] if n > 1 }\nend\n\
         puts f([1]), f([1, 2]), f([])",
        "[1]\n[]\n[]\n",
    );
    shows(
        "x = [1, 2].map { |n| break if n > 1 }\nputs x == nil\nputs [1].map { |n| break } == nil",
        "true\ntrue\n",
    );
    shows(
        "def f : Int\n  n = 0\n  loop do\n    n += 1\n    return n if n > 5\n  end\nend\nputs f",
        "6\n",
    );
    // An empty array gives itself even if the block always stops the call.
    check_dynamic(
        "items : Array(Int) = []\nputs items.each { |n| break n }",
        "[]\n",
    );
}

#[test]
fn text_through_an_ampersand() {
    shows("puts [\"1\", \"20\"].map(&:to_i!).sum", "21\n");
    shows(
        "half = ->(x : Float) { x / 2 }\nrows : Array(Float) = []\nputs rows.map(&half).sum",
        "0.0\n",
    );
    shows("puts [1, 2].select(&->(n) { n > 1 })", "[2]\n");
}
