//! Symbols.

use super::*;

#[test]
fn symbol_has_a_colon_only_inside_other_values() {
    let source =
        "a = :ok\nputs :ok, \"#{:ok}\", \"<#{a}>\", [:ok], (a, 1), a == :error, a != :error";
    let output = same_done("symbol_texts", source);
    assert_eq!(output, "ok\nok\n<ok>\n[:ok]\n(:ok, 1)\nfalse\ntrue\n");
}

#[test]
fn symbols_everywhere() {
    let source = r##"def pick(b : Bool) : Symbol
  b ? :ok : :error
end
struct P
  s : Symbol = :none
  m : Symbol? = nil
end
KIND = :big
a = :ok
puts a, :ok, "x #{a} y"
puts [:ok, :error], a == :ok, a != :ok, pick(true) == pick(false)
puts P.new, P.new(s: :x, m: :y), P.new == P.new(m: nil), P.new(m: :y) == P.new(m: :z)
m : Symbol? = nil
puts m, m == nil, m == :ok
m = :ok
puts m, m == :ok, KIND
items : Array(Symbol?) = [nil, :a]
puts items, items[1] == :a
case a
in :error then puts "e"
in :ok then puts "o"
in _ then puts "?"
end"##;
    let output = same_done("symbols_everywhere", source);
    assert!(output.contains("P(s: :x, m: :y)\n"), "{output}");
}

#[test]
fn symbol_in_panic() {
    same_panic(
        "symbol_in_panic",
        "x = :bad\npanic(\"#{x} #{[x]}\")",
        "2:1",
        "bad [:bad]",
    );
}
