//! Methods of arrays and ranges, with a block and without it.

use super::*;

/// Calls every method on this collection.
fn all_methods(items: &str, number: &str) -> String {
    format!(
        "items = {items}\nputs items.each {{ |x| puts x }}\nputs items.map {{ |x| {number} }}\n\
         puts items.select {{ |x| {number} > 1 }}, items.reject {{ |x| {number} > 1 }}\n\
         puts items.find {{ |x| {number} > 1 }}, items.any? {{ |x| {number} > 1 }}\n\
         puts items.all? {{ |x| {number} > 1 }}, items.none? {{ |x| {number} > 1 }}\n\
         puts items.count {{ |x| {number} > 1 }}, items.first, items.first(2), items.first(0)\n\
         puts items.to_a, items.flat_map {{ |x| [x, x] }}\n\
         puts items.reduce(0.5) {{ |sum, x| sum + {number} }}\n\
         puts items.each_with_index {{ |x, i| puts x, i }}\n\
         puts items.each_slice(2) {{ |part| puts part, part.size }}\n\
         puts items.sort, items.sort_by {{ |x| -{number} }}, items.max, items.min\n\
         puts items.max_by {{ |x| -{number} }}, items.min_by {{ |x| -{number} }}\n\
         rows = items.map {{ |x| ({number}, x) }}\nputs rows, rows.size\n\
         puts items.map {{ |x| {number} * 2 }}.select {{ |x| x > 2 }}.sort.first\n\
         items.map {{ |x| x }}\nputs items.map {{ |x| break 5 if {number} > 1\n  1 }} == nil\n"
    )
}

#[test]
fn methods_of_arrays_and_ranges() {
    const V: &str =
        "struct V\n  n : Int\n  def <=>(other : V) : Int\n    n <=> other.n\n  end\nend\n";
    for (name, items, number) in [
        ("ints", "[3, 1, 2, 1, 5]", "x"),
        ("one", "[7]", "x"),
        ("floats", "[2.5, -1.0, 3.5, 0.0]", "x"),
        ("empty", "[1].select { |x| x > 1 }", "x"),
        ("structs", "[V.new(n: 3), V.new(n: 1), V.new(n: 2)]", "x.n"),
        ("range", "(1..5)", "x"),
        ("short_range", "(1...4)", "x"),
        ("empty_range", "(3..1)", "x"),
    ] {
        let mut source = V.to_string() + &all_methods(items, number);
        // There the result would be an array or a number.
        let end = source.rfind("puts items.map { |x| break 5").unwrap();
        source.truncate(end);
        if name != "structs" {
            source += "puts items.sum, items.include?(2)\n";
        }
        same_done(&format!("methods_{name}"), &source);
    }
}

#[test]
fn new_arrays_have_one_owner() {
    let source = r##"
def evens(items : borrow Array(Int), &block : Int -> Bool) : Array(Int)
  result : Array(Int) = []
  try items.each { |x| result << x if try block.call(x) }
  result
end
def firsts(items : borrow Array(Int), n : Int, &block : Int -> Int) : Array(Int)
  result : Array(Int) = []
  return result if n == 0
  try items.each do |x|
    result << (try block.call(x))
    return result if result.size == n
  end
  result
end
xs = [1, 2, 3, 4]
a = evens(xs) { |x| x > 2 }
a << 100
puts a, xs
b = firsts(xs, 2) { |x| x * 3 }
b << 1
puts b
puts firsts(xs, 0) { |x| x }, firsts(xs, 9) { |x| x }
for i in 1..3
  c = evens(xs) { |x| x > i }
  c << i
  puts c
end
xs = xs.map { |x| x + 1 }
puts xs
xs = xs.select { |x| x > 2 }.map { |x| [x, 1].sum }
puts xs
t = [0]
xs.each { |x| t = xs.map { |y| y * x } }
puts t
big = [1]
xs.each_slice(2) { |p| big = p.map { |x| x + 1 } }
puts big
xs.each { |x| if x > 4
    v = x
    puts v
  end }
"##;
    same_done("methods_owners", source);
}

#[test]
fn simple_program_with_methods() {
    let source = r##"
def repeat(times : Int, &block : Int -> nil) : nil
  for i in 0...times
    try block.call(i)
  end
end

repeat(3) { |i| puts i }
total = 0
repeat(4) do |i|
  next if i == 1
  total += i
end
puts total
xs = [3, 1, 2]
xs.each { |x| puts x * 2 }
ys = xs.map { |x| x + 1 }
puts ys
puts xs.select { |x| x > 1 }
puts xs.map { |x| x * 1.5 }.select { |x| x > 2.0 }
def find_it(items : borrow Array(Int)) : Int
  items.each { |x| return x if x < 3 }
  -1
end
puts find_it(xs)
n = 0
r = loop do
  n += 1
  break n * 10 if n > 4
end
puts r
xs.each { |x| break if x == 1 }
xs << 9
puts xs
puts xs.sum, xs.sort, xs.max, xs.min
puts xs.reject { |x| x == 9 }
puts xs.find { |x| x < 3 } ?? 0
puts xs.any? { |x| x > 8 }, xs.all? { |x| x > 8 }, xs.none? { |x| x > 80 }, xs.count { |x| x > 1 }
puts xs.include?(3), xs.first ?? 0, xs.first(2), xs.to_a
puts xs.flat_map { |x| [x, x] }
puts xs.reduce(0) { |a, b| a + b }
xs.each_with_index { |x, i| puts x * i }
xs.each_slice(3) { |part| puts part }
puts xs.sort_by { |x| -x }
puts xs.max_by { |x| -x } ?? 0, xs.min_by { |x| -x } ?? 0
"##;
    same_done("methods_simple", source);
}

/// An own `<=>` prints what it compares.
#[test]
fn order_of_comparisons() {
    let source = r##"
struct V
  n : Int
  t : Int
  def <=>(other : V) : Int
    puts "#{n}.#{t} ? #{other.n}.#{other.t}"
    n <=> other.n
  end
end
vs = [V.new(n: 3, t: 1), V.new(n: 1, t: 2), V.new(n: 3, t: 3), V.new(n: 2, t: 4), V.new(n: 1, t: 5), V.new(n: 0, t: 6), V.new(n: 1, t: 7)]
puts vs.sort
puts vs.max
puts vs.min
puts vs.sort_by { |v| v.t % 3 }
puts vs.sort_by { |v| v }
puts vs.max_by { |v| v }, vs.min_by { |v| v }
puts [vs[0]].sort, [vs[0]].max
empty : Array(V) = []
puts empty.sort, empty.max
puts [2.5, -1.0, 0.0].sort, [2, 1].sort, [1.5].sum, [0.1, 0.2, 0.3].sum
no : Array(Float) = []
puts no.sum, no.max, no.sort
ni : Array(Int) = []
puts ni.sum, ni.min, ni.max_by { |x| x }
"##;
    same_done("methods_order", source);
}

#[test]
fn equal_keys_stay_in_order() {
    let source = "xs = (0...50).map { |i| (i * 7 % 5, i) }\n\
                  puts xs.sort_by { |x|\n  key, _ = x\n  key }\nputs (0..40).sort_by { |i| i % 3 }";
    same_done("methods_stable", source);
}

#[test]
fn errors_of_methods() {
    for (i, (source, reason)) in [
        ("puts [9223372036854775807, 1].sum", "`sum`: `Int` overflow"),
        ("puts [1.7e308, 1.7e308].sum", "`sum`: "),
        ("puts [1].first(-1)", "`first(-1)`: "),
        (
            "puts [1].each_slice(0) { |part| puts part }",
            "`each_slice(0)`: ",
        ),
        (
            "puts (..3).each_slice(0) { |part| puts part }",
            "`each_slice(0)`: ",
        ),
        ("puts (..3).map { |x| x }", "range `..3` has no start"),
        ("puts (..3).each { |x| puts x }", "range `..3` has no start"),
        (
            "puts (..3).find { |x| x > 1 }",
            "`find`: range `..3` has no start",
        ),
        ("puts (..3).first", "`first`: range `..3` has no start"),
        ("puts (1..).to_a", "`to_a`: range `1..` has no end"),
        ("puts (1..).sort", "`sort`: range `1..` has no end"),
        ("puts (1..).max", "`max`: range `1..` has no end"),
        ("puts (..3).min", "`min`: range `..3` has no start"),
    ]
    .into_iter()
    .enumerate()
    {
        same_panic(&format!("methods_error_{i}"), source, "1:6", reason);
    }
    let source = "puts (1..).first(3), (1..).find { |x| x > 100 }\n\
                  (9223372036854775806..).each { |x| puts x }";
    same_panic("methods_range_end", source, "2:1", "`Int` overflow");
    // Without a name: no `rescue` catches this one.
    let (code, _, errors) = same("methods_no_memory", "puts (1..1_000_000_000_000).to_a");
    assert_eq!(code, Some(1));
    let text = "a.dzg:1:6: `to_a`: not enough memory";
    assert!(errors.starts_with(text), "{errors}");
}
