//! Scenarios of the `execution` spec. The tests of `dzyga-ir` check errors before the start.

mod common;
use common::{check, check_panic, execute};

#[test]
fn puts_prints_every_argument() {
    check("puts 1, 2", "1\n2\n");
    check("puts\nputs()", "\n\n");
    check("x = puts(1)\nputs(x == nil)", "1\ntrue\n");
}

#[test]
fn function_without_arguments_is_called_by_name() {
    check("def answer : Int\n  42\nend\nputs answer", "42\n");
}

#[test]
fn variable_wins_over_function() {
    check("def x : Int\n  1\nend\nx = 2\nputs(x, x())", "2\n1\n");
}

#[test]
fn variable_changes_in_a_loop() {
    check(
        "total = 0\nfor n in 1..4\n  total += n\nend\nputs total",
        "10\n",
    );
}

#[test]
fn compound_assignments() {
    check(
        "x = 7\nx += 3\nx -= 1\nx *= 4\nx /= 5\nx %= 4\nputs x",
        "3\n",
    );
}

#[test]
fn assignment_at_the_end_is_the_value() {
    check("def f : Int\n  x = 5\nend\nputs f", "5\n");
    check("def f : Int\n  x = 5\n  x += 1\nend\nputs f", "6\n");
    check("y = if true then x = 5 end\nputs y", "5\n");
}

#[test]
fn assignment_later_in_the_line_does_not_change_the_left_side() {
    check("x = 1\nputs(x, if true then x = 2 end, x)", "1\n2\n2\n");
}

#[test]
fn constant_in_a_function() {
    check("MAX = 5\ndef max : Int\n  MAX\nend\nputs max", "5\n");
}

#[test]
fn constant_read_before_assignment() {
    check_panic(
        "def max : Int\n  MAX\nend\nputs max\nMAX = 5",
        "MAX",
        "NoValueError: constant `MAX` has no value yet",
    );
}

#[test]
fn call_before_definition() {
    check("greet\ndef greet\n  puts \"Hello\"\nend", "Hello\n");
}

#[test]
fn arguments_by_name_and_default() {
    let greet = "def greet(name : String, greeting : String = \"Hello\")\n  \
                 puts \"#{greeting}, #{name}!\"\nend\n";
    let calls = "greet(\"Anya\")\ngreet(\"Boris\", greeting: \"Welcome\")\n\
                 greet(greeting: \"Hey\", name: \"Vera\")";
    check(
        &format!("{greet}{calls}"),
        "Hello, Anya!\nWelcome, Boris!\nHey, Vera!\n",
    );
}

#[test]
fn default_value_sees_previous_parameters_and_runs_every_time() {
    let source = "def next_id(from : Int) : Int
  puts \"counting\"
  from + 1
end
def f(a : Int, b : Int = next_id(a), c : Int = a + b) : Int
  c
end
puts f(1)
puts f(10)
puts f(1, 1)";
    check(source, "counting\n3\ncounting\n21\n2\n");
}

#[test]
fn function_result() {
    check(
        "def add(a : Int, b : Int) : Int\n  a + b\nend\nputs add(2, 3)",
        "5\n",
    );
    check("def f\n  5\nend\nputs(f == nil)", "true\n");
    check(
        "def f\n  puts 1\n  return if true\n  puts 2\nend\nputs(f == nil)",
        "1\ntrue\n",
    );
}

#[test]
fn early_return() {
    let source = "def f(n : Int) : Int
  return 1 if n <= 1
  puts \"next\"
  2
end
puts f(1)
puts f(2)";
    check(source, "1\nnext\n2\n");
}

#[test]
fn return_from_a_loop() {
    let source = "def f : Int
  for a in 1..
    while true
      return a if a > 2
      break
    end
  end
end
puts f";
    check(source, "3\n");
}

#[test]
fn condition_with_value_or_nil() {
    check("n = \"42\".to_i\nputs \"yes\" if n", "yes\n");
    check("n = \"abc\".to_i\nputs \"yes\" if n\nputs \"end\"", "end\n");
}

#[test]
fn logic_skips_the_right_side() {
    let check_fn = "def check : Bool\n  puts \"check\"\n  true\nend\n";
    check(
        &format!("{check_fn}puts(false && check())\nputs(1 || check())"),
        "false\ntrue\n",
    );
    check(&format!("{check_fn}puts(true && check())"), "check\ntrue\n");
}

#[test]
fn logic_returns_bool() {
    check(
        "puts(!nil, !1, 1 && 2, nil || 3, nil || false)",
        "true\nfalse\ntrue\ntrue\nfalse\n",
    );
}

#[test]
fn value_of_if() {
    check(
        "size = if 3 > 2 then \"many\" else \"few\" end\nputs size",
        "many\n",
    );
    check(
        "size = if 1 > 2\n  1\nelsif 2 > 1\n  puts \"b\"\n  2\nend\nputs size",
        "b\n2\n",
    );
    check("size = if 1 > 2 then 1 end\nputs(size == nil)", "true\n");
}

#[test]
fn unless() {
    let ready = |value: &str, code: &str| format!("ready = {value}\n{code}");
    let line = "puts \"wait\" unless ready";
    check(&ready("false", line), "wait\n");
    check(&ready("true", line), "");
    let short = "x = unless ready then 1 end\nputs x == nil";
    check(&ready("true", short), "true\n");
    check(&ready("false", short), "false\n");
    let full = "x = unless ready then \"wait\" else \"go\" end\nputs x";
    check(&ready("true", full), "go\n");
    check(&ready("false", full), "wait\n");
    check("n = \"abc\".to_i\nputs \"no\" unless n", "no\n");
    check("n = \"0\".to_i\nputs \"no\" unless n", "");
    // The condition is computed once.
    check(
        "def ready? : Bool\n  puts \"asked\"\n  true\nend\nunless ready?\n  puts 1\nelse\n  puts 2\nend",
        "asked\n2\n",
    );
    check_panic(
        "puts 1 unless 1 / 0 > 1",
        "1 / 0",
        "ZeroDivisionError: division by zero",
    );
}

#[test]
fn while_with_false_condition() {
    check("while false\n  puts 1\nend\nputs 2", "2\n");
}

#[test]
fn break_and_next_in_nested_loops() {
    let source = "for a in 1..3
  next if a == 2
  for b in 1..3
    break if b == 2
    puts \"#{a} #{b}\"
  end
end";
    check(source, "1 1\n3 1\n");
}

#[test]
fn next_in_while_checks_the_condition() {
    check(
        "n = 0\nwhile n < 4\n  n += 1\n  next if n % 2 == 0\n  puts n\nend",
        "1\n3\n",
    );
}

#[test]
fn for_over_a_range() {
    check("for n in 1..3\n  puts n\nend", "1\n2\n3\n");
    check("for n in 1...3\n  puts n\nend", "1\n2\n");
    check("for n in 5..1\n  puts n\nend\nputs 0", "0\n");
    check(
        "for n in 1..\n  break if n == 5\nend\nputs \"next\"",
        "next\n",
    );
}

#[test]
fn for_up_to_the_biggest_integer() {
    let source = "for n in 9223372036854775806..9223372036854775807\n  puts n\nend";
    check(source, "9223372036854775806\n9223372036854775807\n");
}

#[test]
fn range_bounds_are_computed_once() {
    let source = "def last : Int\n  puts \"last\"\n  2\nend\nfor n in 1..last\n  puts n\nend";
    check(source, "last\n1\n2\n");
}

#[test]
fn changing_the_loop_variable_does_not_change_the_loop() {
    check("for n in 1..3\n  puts n\n  n = 10\nend", "1\n2\n3\n");
}

#[test]
fn loop_variable_is_a_new_one() {
    check("n = 10\nfor n in 1..3\nend\nputs n", "10\n");
    check(
        "def f(n : Int)\n  for n in 1..2\n    puts n\n  end\n  puts n\nend\nf(10)",
        "1\n2\n10\n",
    );
}

#[test]
fn range_bound_of_wrong_type() {
    check_panic(
        "for n in 1..2.5\nend",
        "2.5",
        "TypeError: the bound of a range is `Float`, expected `Int`",
    );
}

#[test]
fn endless_recursion() {
    let source = "def f : Int\n  1 + f\nend\nputs f";
    check_panic(source, "f", "RecursionError: recursion is too deep");
}

#[test]
fn recursion_within_the_limit() {
    let sum = "def sum(n : Int) : Int\n  return 0 if n == 0\n  n + sum(n - 1)\nend\n";
    check(&format!("{sum}puts sum(9_999)"), "49995000\n");
    assert!(execute(&format!("{sum}puts sum(10_000)")).1.is_some());
}

#[test]
fn output_before_panic_is_kept() {
    let (out, panic) = execute("puts \"a\"\nputs 1 / 0");
    assert_eq!(out, "a\n");
    assert_eq!(panic.unwrap().0, "1 / 0");
}

#[test]
fn program_stops_itself() {
    let source = "n = -1\nputs \"a\"\npanic \"bad number #{n}\" if n < 0\nputs \"b\"";
    let (out, panic) = execute(source);
    assert_eq!(out, "a\n");
    let message = "PanicError: bad number -1".to_string();
    assert_eq!(panic, Some(("panic \"bad number #{n}\"", message)));
}

#[test]
fn break_leaves_only_the_inner_while() {
    let source = "a = 0
while a < 2
  a += 1
  while true
    break
  end
  puts a
end";
    check(source, "1\n2\n");
}

// `for` over a range from an expression

#[test]
fn for_over_a_range_from_an_expression() {
    let pass = "for n in r\n  puts n\nend\n";
    check(&format!("r = 1...3\n{pass}{pass}"), "1\n2\n1\n2\n");
    check(
        "def days : Range\n  1..2\nend\nfor n in days\n  puts n\nend",
        "1\n2\n",
    );
    check("for n in (if true then 1..2 end)\n  puts n\nend", "1\n2\n");
    check(&format!("r = 5..1\n{pass}puts 0"), "0\n");
    check(
        "r = 1..\nfor n in r\n  break if n == 5\nend\nputs \"next\"",
        "next\n",
    );
    check(
        "r = 9223372036854775806..9223372036854775807\nfor n in r\n  puts n\nend",
        "9223372036854775806\n9223372036854775807\n",
    );
}

#[test]
fn two_names_for_a_range() {
    let message =
        "TypeError: a range gives one number at a time, the second name in `for` is extra";
    check_panic("r = 1..3\nfor a, b in r\nend", "r", message);
    check_panic("for a, b in 1..3\nend", "1..3", message);
}

// The value of `?:`

#[test]
fn ternary() {
    check(
        "n = 5
puts n > 3 ? \"more\" : \"less\"
puts n < 3 ? \"few\" : n < 10 ? \"some\" : \"many\"
puts nil ? 1 : 2, 0 ? 1 : 2
puts \"[#{n > 3 ? \"yes\" : \"no\"}]\"
n == 5 ? puts(\"five\") : puts(\"no\")
add = ->(a : Int) { n > a ? n : a }
puts add.call(7), add.call(1)",
        "more\nsome\n2\n1\n[yes]\nfive\n7\n5\n",
    );
}

#[test]
fn ternary_runs_one_part() {
    check(
        "def load(n : Int) : Int
  puts \"load #{n}\"
  n
end
puts true ? 1 : load(2)
puts false ? load(1) : load(2)",
        "1\nload 2\n2\n",
    );
}

#[test]
fn ternary_follows_the_type() {
    check(
        "enum Status
  ok
  error
end
ready = false
x : Float = ready ? 1 : 2
s : Status = ready ? :ok : :error
puts x, s, s == Status.error
def half(x : Float) : Float
  x / 2
end
puts half(ready ? 1 : ready ? 2 : 3)",
        "2.0\nerror\ntrue\n1.5\n",
    );
}

#[test]
fn ternary_copies_a_struct() {
    check(
        "struct Point
  x : Int
end
p = Point.new(x: 1)
q = Point.new(x: 2)
r = true ? p : q
r.x = 5
puts p.x, q.x, r.x",
        "1\n2\n5\n",
    );
}

/// A `private` field is visible in `?:`, and a block captures variables from there too.
#[test]
fn ternary_in_a_class() {
    check(
        "DEBUG = false
class Limits
  low : Int = 1
  limit : Int = DEBUG ?
    low :
    low + 9
  def all : Array(Int)
    [1, 2].map { |n| n > 1 ? extra : limit }
  end
  private
  extra : Int = 2
end
puts Limits.new.all",
        "[10, 2]\n",
    );
}

// Names of built-in functions: a method and a variable

#[test]
fn builtin_names_for_a_method_and_a_variable() {
    check(
        "class Door
  def exit : Int
    5
  end
  def go : Int
    exit
  end
end
gets = 1
dbg = 2
puts Door.new.go, gets, dbg",
        "5\n1\n2\n",
    );
    check(
        "module Door
  def exit(n : Int) : Int
    n
  end
  def go : Int
    exit(5)
  end
end
puts Door.go",
        "5\n",
    );
}

/// The program's own names are more important than the hints for words from Ruby.
#[test]
fn own_names_like_words_of_ruby() {
    check(
        "def ensure : Int\n  5\nend\nclass A\n  yield : Int = 6\n  def show\n    puts yield\n  end\nend\n\
         puts ensure\nA.new.show\nwhen = 7\nputs when",
        "5\n6\n7\n",
    );
    check(
        "def yield(x : Int) : Int\n  x\nend\ndef not(x : Bool) : Bool\n  !x\nend\n\
         def when(x : Int) : Int\n  puts \"when #{x}\"\n  x\nend\ndef until(x : Int) : Int\n  x\nend\n\
         a = yield 5\nb = not true\nwhen 5\nputs a, b, when(6), until(7)",
        "when 5\nwhen 6\n5\nfalse\n6\n7\n",
    );
}
