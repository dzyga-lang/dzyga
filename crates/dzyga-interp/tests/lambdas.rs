//! Lambdas: the call, variables from outside, passing instead of a block.

mod common;
use common::{check, check_dynamic, check_panic};

/// `double` and `adder` from `examples/lambdas.dzg`, `repeat` from `examples/blocks.dzg`.
const COMMON: &str = "double = ->(x : Int) { x * 2 }
def adder(n : Int) : (Int -> Int)
  ->(x : Int) { x + n }
end
def repeat(times : Int, start : Int, &block : Int -> Int) : Int
  value = start
  for _ in 1..times
    value = try block.call(value)
  end
  value
end
";

#[track_caller]
fn check_common(source: &str, expected: &str) {
    check(&format!("{COMMON}{source}"), expected);
}

#[track_caller]
fn check_common_panic(source: &str, place: &str, message: &str) {
    check_panic(&format!("{COMMON}{source}"), place, message);
}

// Call

#[test]
fn calling_a_lambda() {
    check_common("puts double.call(5)", "10\n");
    check("five = ->() { 5 }\nputs five.call", "5\n");
    check("puts ->() { }.call == nil", "true\n");
    check("puts ->(x : Int) { x + 1 }.call(2)", "3\n");
}

#[test]
fn variables_are_new_in_every_call() {
    check(
        "f = ->(x : Int) {\n  seen = [x]\n  x += 1\n  seen << x\n}\nputs f.call(1), f.call(5)",
        "[1, 2]\n[5, 6]\n",
    );
}

// Value

#[test]
fn lambda_is_a_value() {
    check_common(
        "def apply_twice(value : Int, change : Int -> Int) : Int
  change.call(change.call(value))
end
puts apply_twice(5, double)",
        "20\n",
    );
    check_common("puts adder(10).call(5)", "15\n");
    check(
        "handlers = [->(x : Int) { x + 1 }]\nputs handlers[0].call(1)",
        "2\n",
    );
    check(
        "DOUBLE = ->(x : Int) { x * 2 }\ndef f : Int\n  DOUBLE.call(4)\nend\nputs f",
        "8\n",
    );
}

#[test]
fn wrong_arguments() {
    let count = |given| format!("CallError: the lambda expects arguments: 1, got: {given}");
    check_common_panic("double.call(1, 2)", "double.call(1, 2)", &count(2));
    check_common_panic("double.call", "double.call", &count(0));
    check_common_panic(
        "double.call(x: 5)",
        "double.call(x: 5)",
        "CallError: `call` cannot have named arguments",
    );
    let block = "CallError: method `call` does not take a block";
    let call = "double.call(1) { |n| n }";
    check_common_panic(call, call, block);
    check_common_panic("double.call(1, &double)", "double.call(1, &double)", block);
    check_panic(
        "x = 5\nx.call",
        "x.call",
        "NoMethodError: `Int` has no method `call`",
    );
}

// Written type

#[test]
fn written_type() {
    check(
        "def f(change : Float -> Float) : Float\n  change.call(3)\nend\nputs f(->(x) { x / 2 })",
        "1.5\n",
    );
    check(
        "def f(change : Int -> nil) : nil\n  change.call(1)\nend\nputs f(->(x) { 5 }) == nil",
        "true\n",
    );
    check(
        "def f(change : Int -> nil) : Array(nil)\n  [1].map(&change)\nend\nputs f(->(x) { 5 })",
        "[nil]\n",
    );
    // `nil` also when the lambda was left through `return`, including from a block.
    check(
        "f : Int -> nil = ->(x) { [x].each { |n| return n } }\nputs f.call(1) == nil, [1].map(&f)",
        "true\n[nil]\n",
    );
}

#[test]
fn written_type_with_nil() {
    check(
        "def f(change : (Float -> Float)?) : Float?\n  change?.call(3)\nend\nputs f(->(x) { x / 2 })",
        "1.5\n",
    );
    check_dynamic(
        "def f(change : (Float -> Float)?) : Float\n  change.call(3)\nend\nputs f(->(x) { x / 2 })",
        "1.5\n",
    );
    let f = "def f(change : (Int -> Int)?) : Int\n";
    check_panic(
        &format!("{f}  change.call(1)\nend\nf(nil)"),
        "change.call(1)",
        "NoMethodError: `nil` has no method `call`",
    );
    check(
        &format!(
            "{f}  if change then change.call(1) else 0 end\nend\nputs f(nil), f(->(x) {{ x }})"
        ),
        "0\n1\n",
    );
}

#[test]
fn float_parameter() {
    let half = "half = ->(x : Float) { x / 2 }\n";
    check(
        &format!("{half}puts half.call(3), half.call(-3)"),
        "1.5\n-1.5\n",
    );
    check_dynamic(
        &format!("{half}n = 3\nputs half.call(n), half.call(1 + 2)"),
        "1\n1\n",
    );
    check(
        "handlers = [->(x : Float) { x / 2 }]\nputs handlers[0].call(3)",
        "1.5\n",
    );
    check_dynamic(
        "same = ->(x : Float?) { x }\nputs same.call(9007199254740993), same.call(3), \
         same.call(9223372036854775807)",
        "9007199254740993\n3.0\n9223372036854775807\n",
    );
    check_dynamic(
        "same = ->(x : Array(Float)) { x }\nputs same.call([1])",
        "[1]\n",
    );
    check(
        "same = ->(x : Array(Float)) { x }\nputs same.call([1])",
        "[1.0]\n",
    );
    check(
        "def f(&block : Int -> Float) : Float\n  try block.call(0)\nend\nputs f(&->(x) { 1 })",
        "1.0\n",
    );
    // A lambda is also called through `block.call`.
    check_dynamic(
        "def f(&block) : Float\n  try block.call(3)\nend\nputs f(&->(x : Float) { x / 2 })",
        "1.5\n",
    );
}

#[test]
fn lambda_where_the_type_is_known() {
    check("f : Int -> Float = ->(x) { 1 }\nputs f.call(0)", "1.0\n");
    check(
        "f : Int -> Float = ->(x) do\n  return 1 if x == 0\n  2.5\nend\nputs f.call(0)",
        "1.0\n",
    );
    check(
        "def f : (Int -> Float)\n  ->(x) { 1 }\nend\nputs f.call(0)",
        "1.0\n",
    );
    check(
        "def f(g : Int -> Float) : Float\n  g.call(0)\nend\nputs f(->(x) { 1 })",
        "1.0\n",
    );
}

// Variables from outside

#[test]
fn outer_variable_is_shared() {
    check(
        "total = 0\nadd = ->(x : Int) { total += x }\nadd.call(3)\nadd.call(4)\nputs total",
        "7\n",
    );
    check(
        "rate = 2\nf = ->(x : Int) { x * rate }\nrate = 3\nputs f.call(1)",
        "3\n",
    );
    check(
        "def pair : Array(() -> Int)
  n = 0
  [->() { n += 1 }, ->() { n += 10 }]
end
a = pair
b = pair
puts a[0].call, a[1].call, a[0].call, b[0].call",
        "1\n11\n12\n1\n",
    );
}

#[test]
fn variable_lives_after_the_function() {
    check(
        "def counter : (() -> Int)
  count = 0
  ->() { count += 1 }
end
c = counter
c.call
puts c.call, counter.call",
        "2\n1\n",
    );
    check_common(
        "a = adder(1)\nb = adder(10)\nputs a.call(5), b.call(5)",
        "6\n15\n",
    );
}

#[test]
fn lambda_inside_a_lambda() {
    check(
        "def f : Int
  n = 1
  outer = ->(a : Int) {
    inner = ->(b : Int) { n += a * b }
    inner.call(3)
  }
  outer.call(2)
  outer.call(10)
  n
end
puts f",
        "37\n",
    );
}

#[test]
fn lambda_and_a_block() {
    check(
        "def f
  total = 0
  handlers : Array(() -> Int) = []
  [1, 2].each { |n|
    own = n * 10
    handlers << ->() {
      total += n
      own += 1
    }
    handlers[n - 1].call
    puts own
  }
  puts total, handlers[0].call, handlers[1].call, total
end
f",
        "11\n21\n3\n12\n22\n6\n",
    );
    // A block inside a lambda sees both its variables and what is outside.
    check(
        "total = 0
f = ->(k : Int) {
  sum = 0
  [1, 2].each { |n|
    sum += n * k
    total += n
  }
  sum
}
puts f.call(10), total",
        "30\n3\n",
    );
    // The block changes a variable that the lambda holds.
    check(
        "n = 0\nf = ->() { n }\n[1, 2].each { |x| n += x }\nputs f.call",
        "3\n",
    );
}

#[test]
fn default_value_with_a_lambda() {
    check(
        "def f(n : Int, g : () -> Int = ->() { n + 1 }) : Int\n  g.call\nend\nputs f(1)",
        "2\n",
    );
}

#[test]
fn loop_variables() {
    let show = "\nputs handlers.map { |f| f.call }";
    let handlers = "handlers : Array(() -> Int) = []\n";
    for (body, expected) in [
        (
            "for n in 1..3\n  handlers << ->() { n }\nend",
            "[1, 2, 3]\n",
        ),
        ("for n in [5, 2]\n  handlers << ->() { n }\nend", "[5, 2]\n"),
        (
            "i = 1
while i <= 3
  copy = i
  handlers << ->() { copy }
  i += 1
end",
            "[1, 2, 3]\n",
        ),
        (
            "last = 0\nfor n in 1..3\n  last = n\n  handlers << ->() { last }\nend",
            "[3, 3, 3]\n",
        ),
        (
            "for n in 1..3\n  handlers << ->() { n }\n  n *= 10\nend",
            "[10, 20, 30]\n",
        ),
    ] {
        check(&format!("{handlers}{body}{show}"), expected);
    }
}

// `return`

#[test]
fn return_leaves_only_the_lambda() {
    check(
        "limit = ->(x : Int) do
  return 100 if x > 100
  puts \"rest\"
  x
end
puts limit.call(500)",
        "100\n",
    );
    check(
        "def f : Int\n  g = ->() { return 1 }\n  g.call + 1\nend\nputs f",
        "2\n",
    );
    check("f = ->() {\n  return\n  5\n}\nputs f.call == nil", "true\n");
    check("f = ->(x : Int) { return x }\nputs f.call(5)", "5\n");
    check(
        "f = ->() {
  g = ->() { return 1 }
  g.call
  2
}
puts f.call",
        "2\n",
    );
}

#[test]
fn return_from_a_block_inside_a_lambda() {
    check(
        "big = ->(items : Array(Int)) {
  items.each { |n|
    puts n
    return n if n > 100
  }
  0
}
puts big.call([5, 200, 300])",
        "5\n200\n200\n",
    );
    check(
        "def f : Int
  g = ->() { [1].each { |n| return 5 }.size }
  puts g.call
  6
end
puts f",
        "5\n6\n",
    );
}

#[test]
fn loop_inside_a_lambda() {
    check(
        "f = ->() {\n  while true\n    break\n  end\n  7\n}\nputs f.call",
        "7\n",
    );
    check(
        "f = ->() { [1, 2].map { |n| next 0 if n == 1\n n } }\nputs f.call",
        "[0, 2]\n",
    );
}

// A lambda instead of a block

#[test]
fn lambda_instead_of_a_block() {
    check_common("puts [1, 2, 3].map(&double).sum", "12\n");
    check_common("puts repeat(3, 1, &double)", "8\n");
    check_common("puts [1, 2].map(&adder(10))", "[11, 12]\n");
    check("puts [1, 2].select(&->(x : Int) { x > 1 })", "[2]\n");
    check(
        "f = ->(x : Int) {\n  return 0 if x == 1\n  x\n}\nputs [1, 2].map(&f)",
        "[0, 2]\n",
    );
    check(
        "total = 0\nadd = ->(x : Int) { total += x }\n[1, 2].each &add\nputs total",
        "3\n",
    );
}

#[test]
fn value_after_ampersand_is_computed_once_and_last() {
    check(
        "def say(n : Int) : Int
  puts n
  n
end
def make : (Int -> Int)
  puts \"lambda\"
  ->(x : Int) { x }
end
def f(a : Int, b : Int = say(2), &block : Int -> Int)
  try block.call(a)
  try block.call(b)
end
f(say(1), &make)
puts [say(3), 4].map(&make)",
        "1\n2\nlambda\n3\nlambda\n[3, 4]\n",
    );
}

#[test]
fn wrong_value_after_ampersand() {
    let not_lambda = "TypeError: expected a lambda after `&`, found `Int`";
    check_panic("x = 5\n[1].map(&x)", "[1].map(&x)", not_lambda);
    // The function may never call the block, the error is still there.
    check_panic("def f(&block)\nend\nf(&5)", "f(&5)", not_lambda);
    check_panic(
        "f = ->(a : Int, b : Int) { a }\n[1].each(&f)",
        "[1].each(&f)",
        "CallError: the lambda for `each` must have one parameter, got: 2",
    );
    let message = "CallError: the lambda for `repeat` must have one parameter, got: 0";
    check_common_panic(
        "f = ->() { 1 }\nrepeat(3, 1, &f)",
        "repeat(3, 1, &f)",
        message,
    );
    // The type of the block is not written, so the lambda is checked only at run time.
    check_panic(
        "[1].each(&->() { 1 })",
        "[1].each(&->() { 1 })",
        "CallError: the lambda for `each` must have one parameter, got: 0",
    );
    check_common_panic(
        "[1].size(&double)",
        "[1].size(&double)",
        "CallError: method `size` does not take a block",
    );
}

// Passing a block on

#[test]
fn block_is_passed_on() {
    check(
        "def f(items : Array(Int), &block : Int -> Int) : Array(Int)
  items.map(&block)
end
puts f([1, 2]) { |n| n * 2 }",
        "[2, 4]\n",
    );
    check_common(
        "def f(&block : Int -> Int) : Int
  repeat(3, 1, &block)
end
puts f { |x| x * 2 }, f(&double)",
        "8\n8\n",
    );
    check(
        "def f(rows : Array(Array(Int)), &block : Int -> nil)
  rows.each { |row| row.each(&block) }
end
total = 0
f([[1, 2], [3]]) { |n| total += n }
puts total",
        "6\n",
    );
    check(
        "def f(&block : Int -> nil) : Array(nil)\n  [1, 2].map(&block)\nend
puts f { |n| 5 }, f(&->(n) { 5 })",
        "[nil, nil]\n[nil, nil]\n",
    );
    // `nil` from the type also works through a function where the type is not written.
    check_dynamic(
        "def inner(&block) : Array(nil)\n  [1].map(&block)\nend
def f(&block : Int -> nil) : Array(nil)\n  inner(&block)\nend
puts f { |n| 5 }",
        "[nil]\n",
    );
}

#[test]
fn leaving_a_block_that_was_passed_on() {
    let f = "def f(items : Array(Int), &block : Int -> nil) : Int
  items.each(&block)
  puts \"end\"
  0
end
";
    check(&format!("{f}puts f([1, 2]) {{ |n| break 7 }}"), "7\n");
    check(
        &format!("{f}def g : Int\n  f([1]) {{ |n| return 5 }}\n  6\nend\nputs g"),
        "5\n",
    );
    check(
        &format!("{f}g = ->() {{\n  f([1]) {{ |n| return 5 }}\n  6\n}}\nputs g.call"),
        "5\n",
    );
    check(
        "def f(&block : () -> nil)
  loop(&block)
end
n = 0
f {
  n += 1
  break if n == 3
}
puts n",
        "3\n",
    );
}

#[test]
fn wrong_block_passed_on() {
    check_panic(
        "def f(&block)\n  [1].each(&block)\nend\nf { |a, b| a }",
        "[1].each(&block)",
        "CallError: the block for `each` must have one parameter, got: 2",
    );
    check_panic(
        "def f(&block)\n  loop(&block)\nend\nf { |a| a }",
        "loop(&block)",
        "CallError: the block for `loop` must have no parameters, got: 1",
    );
}

// Depth

#[test]
fn endless_recursion_through_a_lambda() {
    check_panic(
        "f = ->() { 0 }\nf = ->() { f.call }\nf.call",
        "f.call",
        "RecursionError: recursion is too deep",
    );
}

#[test]
fn lambdas_and_arrays_inside_each_other() {
    check(
        "def wrap(f : Array(() -> Int)) : (() -> Int)
  ->() { f.size }
end
f = ->() { 0 }
for _ in 1..200000
  f = wrap([f])
end
puts f.call
f = ->() { 1 }
puts f.call",
        "1\n1\n",
    );
}
