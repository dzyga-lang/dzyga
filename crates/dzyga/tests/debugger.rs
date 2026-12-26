//! `debugger`: where the program stops, what the typed code sees and how to go on.

mod common;

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

struct Done {
    code: Option<i32>,
    out: String,
    errors: String,
}

fn folder(name: &str, text: &str) -> PathBuf {
    common::save_project(&format!("debugger_{name}"), &[("a.dzg", text.as_bytes())])
}

fn dzyga(name: &str, text: &str, args: &[&str], input: &str) -> Done {
    let mut process = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .args(args)
        .current_dir(folder(name, text))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The command may end without reading the input.
    let _ = process.stdin.take().unwrap().write_all(input.as_bytes());
    let done = process.wait_with_output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    Done {
        code: done.status.code(),
        out: text(done.stdout),
        errors: text(done.stderr),
    }
}

/// Runs the program and types `input`: both streams are exactly like this and the code is 0.
#[track_caller]
fn check(name: &str, text: &str, input: &str, out: &str, errors: &str) {
    let done = dzyga(name, text, &["run", "a.dzg"], input);
    assert_eq!(
        (&*done.out, &*done.errors, done.code),
        (out, errors, Some(0))
    );
}

/// Runs the program and types `input`: the code is 0 and the error stream has all these parts in
/// this order.
#[track_caller]
fn check_parts(name: &str, text: &str, input: &str, out: &str, parts: &[&str]) {
    let done = dzyga(name, text, &["run", "a.dzg"], input);
    assert_eq!((&*done.out, done.code), (out, Some(0)), "{}", done.errors);
    let mut rest = &*done.errors;
    for part in parts {
        let at = rest.find(part);
        let at = at.unwrap_or_else(|| panic!("no {part} in its place: {}", done.errors));
        rest = &rest[at + part.len()..];
    }
}

/// The program does not start, the only error is at this place.
#[track_caller]
fn check_not_started(name: &str, text: &str, place: &str, part: &str) {
    let text = format!("puts 1\n{text}\n");
    let done = dzyga(name, &text, &["run", "a.dzg"], "");
    assert_eq!((&*done.out, done.code), ("", Some(1)), "{}", done.errors);
    let start = format!("a.dzg:{place}: ");
    assert!(done.errors.starts_with(&start), "{}", done.errors);
    assert!(done.errors.contains(part), "{}", done.errors);
}

const FIVE: &str = "x = 5\ndebugger\nputs x\n";

#[test]
fn stops_with_a_condition() {
    let text = "for i in 1..3\n  debugger if i == 2\n  puts i\nend\n";
    let errors = "a.dzg:2: debugger if i == 2\n=> 2\n";
    check("condition", text, "i\ncontinue\n", "1\n2\n3\n", errors);
    let text = "for i in 1..3\n  debugger unless i < 3\n  puts i\nend\n";
    let errors = "a.dzg:2: debugger unless i < 3\n=> 3\n";
    check("unless", text, "i\ncontinue\n", "1\n2\n3\n", errors);
}

#[test]
fn wrong_forms() {
    let separate = "`debugger` is a separate command";
    check_not_started("args", "debugger(1)", "2:1", separate);
    check_not_started("block", "debugger { 1 }", "2:1", separate);
    check_not_started("value", "x = debugger", "2:5", separate);
    check_not_started("bang", "debugger!", "2:1", "without `!`");
    check_not_started("def", "def debugger\nend", "2:1", "`debugger`");
    check_not_started("var", "debugger = 5", "2:1", "`debugger`");
    let text = "def f(debugger : Int)\nend";
    check_not_started("param", text, "2:7", "`debugger`");
    let text = "macro m(a)\n  debugger\n  quote\n    1\n  end\nend\nputs m(1)";
    check_not_started("macro", text, "3:3", "`quote`");
}

#[test]
fn method_and_module_function_with_this_name() {
    let text = "class Tool
  def debugger : Int
    7
  end
end
module M
  def debugger : Int
    8
  end
end
tool = Tool.new
puts tool.debugger
puts M.debugger
";
    check("method", text, "", "7\n8\n", "");
}

#[test]
fn quote_of_a_macro_can_stop() {
    let text = "macro m(a)\n  quote\n    debugger\n    puts $a\n  end\nend\nm(2)\n";
    check("quote", text, "1 + 1\n", "2\n", "a.dzg:7: m(2)\n=> 2\n");
}

#[test]
fn shows_a_value() {
    let errors = "a.dzg:2: debugger\n=> 10\n";
    check("value_of", FIVE, "x * 2\ncontinue\n", "5\n", errors);
}

#[test]
fn output_of_the_program_and_of_the_input() {
    let text = "puts \"before\"\ndebugger\nputs \"after\"\n";
    let errors = "a.dzg:2: debugger\n=> nil\n";
    let out = "before\ntyped\nafter\n";
    check("output", text, "puts \"typed\"\n", out, errors);
}

#[test]
fn input_of_several_lines() {
    let errors = "a.dzg:2: debugger\n=> [6, 7]\n";
    let input = "[1, 2].map do |n|\nn + x\nend\ncontinue\n";
    check("lines", FIVE, input, "5\n", errors);
}

const ACCOUNT: &str = "class Account
  balance : Int = 0
  def withdraw(sum : Int) : Int
    debugger
    balance -= sum
  end
  private def secret : Int
    balance * 2
  end
end
a = Account.new(balance: 100)
puts a.withdraw(30)
";

#[test]
fn sees_a_method() {
    let input = "balance - sum\nself\nsecret\nbalance = 50\nsum = 20\ncontinue\n";
    let errors = "a.dzg:4: debugger\n=> 70\n=> Account(balance: 100)\n=> 200\n=> 50\n=> 20\n";
    check("in_method", ACCOUNT, input, "30\n", errors);
}

#[test]
fn sees_a_struct_and_a_lambda_in_it() {
    let text = "struct Point
  x : Int
  def move
    debugger
    f = ->() { debugger
      x }
    puts f.call()
  end
end
p1 = Point.new(x: 1)
p1.move
puts p1
";
    let input = "x = 10\ncontinue\nx\nx = 3\ncontinue\n";
    let parts = [
        "a.dzg:4: ",
        "=> 10",
        "a.dzg:5: ",
        "=> 10",
        "(debug 3):1:1: ",
    ];
    let out = "10\nPoint(x: 10)\n";
    check_parts("in_struct", text, input, out, &parts);
}

#[test]
fn changes_a_variable() {
    let errors = "a.dzg:2: debugger\n=> 7\n";
    check("change", FIVE, "x = 7\ncontinue\n", "7\n", errors);
    let parts = ["(debug 1):1:1: ", "`Int`", "`String`", "=> 5"];
    check_parts("change_type", FIVE, "x = \"a\"\nx\n", "5\n", &parts);
}

#[test]
fn new_variables_live_until_continue() {
    let text = "debugger\nputs 1\ndebugger\nputs 2\n";
    let input = "y = 4\ny + 1\ncontinue\ny\ncontinue\n";
    let parts = ["=> 4", "=> 5", "a.dzg:3: ", "(debug 3):1:1: ", "`y`"];
    // `continue` has no number.
    check_parts("new", text, input, "1\n2\n", &parts);
}

#[test]
fn sees_a_block_in_a_method() {
    let text = "class Shop
  def show(items : Array(Int), extra : Int)
    items.each { |item|
      debugger
      puts item
    }
  end
end
Shop.new.show([1, 2], 10)
";
    let input = "item + extra\nextra = 20\ncontinue\nitem + extra\ncontinue\n";
    let errors = "a.dzg:4: debugger\n=> 11\n=> 20\na.dzg:4: debugger\n=> 22\n";
    check("in_block", text, input, "1\n2\n", errors);
}

#[test]
fn block_of_a_method_can_be_called() {
    let text = "def twice(&block : Int -> Int) : Int
  debugger
  try block.call(2)
end
def f : Int
  puts twice { |x|
    break 9 if x == 5
    x * 2 }
  1
end
f
";
    let input = "try block.call(3)\ntry block.call(5)\ntry [1].map(&block)\ncontinue\n";
    let parts = ["=> 6", "(debug 2):1:1: ", "`break`", "=> [2]"];
    check_parts("own_block", text, input, "4\n", &parts);
}

#[test]
fn a_name_from_below_has_no_value() {
    let text = "debugger\ny = 1\nputs y\n";
    let parts = ["(debug 1):1:1: ", "`y`", "=> 3"];
    check_parts("below", text, "y\n1 + 2\ncontinue\n", "1\n", &parts);
}

#[test]
fn dynamic_file() {
    let text = "# dynamic\ndef f(a, b)\n  debugger\n  puts \"#{a}#{b}\"\nend\nf(1, 2)\n";
    let errors = "a.dzg:3: debugger\n=> 1\n=> \"x\"\n";
    check("dynamic", text, "a\na = \"x\"\n", "x2\n", errors);
}

#[test]
fn call_of_a_decorator() {
    let text = "decorator logged
  around do |call|
    debugger
    try call.run
  end
end
@logged
def f(n : Int) : Int
  n
end
puts f(2)
";
    let parts = ["a.dzg:3: ", "(debug 1):1:1: ", "not supported yet", "=> 1"];
    check_parts("decorator", text, "call.name\n1\n", "2\n", &parts);
}

#[test]
fn borrowed_parameter() {
    let text = "def f(items : borrow Array(Int)) : Int
  debugger
  g = ->() { debugger
    1 }
  g.call() + items.size
end
puts f([1, 2])
";
    let input = "items << 3\ncontinue\nitems\ncontinue\n";
    let parts = ["=> [1, 2, 3]", "a.dzg:3: ", "(debug 2):1:1: ", "`items`"];
    check_parts("borrow", text, input, "4\n", &parts);
}

#[test]
fn stops_twice() {
    let text = "debugger\nputs \"a\"\ndebugger\nputs \"b\"\n";
    let input = "1\ncontinue\n2\ncontinue\n";
    let errors = "a.dzg:1: debugger\n=> 1\na.dzg:3: debugger\n=> 2\n";
    check("twice", text, input, "a\nb\n", errors);
}

#[test]
fn stops_in_a_function_called_from_the_input() {
    let text = "def f(n : Int) : Int\n  debugger\n  n * 2\nend\nx = 1\ndebugger\nputs x\n";
    let input = "x = f(5)\nn\nn = 6\ncontinue\nx\ncontinue\n";
    let errors = "a.dzg:6: debugger\na.dzg:2: debugger\n=> 5\n=> 6\n=> 12\n=> 12\n";
    check("nested", text, input, "12\n", errors);
}

#[test]
fn command_continue_wins_over_a_variable() {
    let text = "continue = 4\ndebugger\nputs continue\n";
    check(
        "continue",
        text,
        "continue\n5\n",
        "4\n",
        "a.dzg:2: debugger\n",
    );
}

#[test]
fn exit_runs_finally() {
    let text = "begin\n  debugger\n  puts 1\nfinally\n  puts \"closed\"\nend\n";
    let done = dzyga("exit", text, &["run", "a.dzg"], "exit 3\n");
    assert_eq!((&*done.out, done.code), ("closed\n", Some(3)));
    assert_eq!(done.errors, "a.dzg:2: debugger\n");
}

#[test]
fn empty_input() {
    let text = "debugger\nputs 1\ndebugger\nputs 2\n";
    let errors = "a.dzg:1: debugger\na.dzg:3: debugger\n";
    check("empty", text, "", "1\n2\n", errors);
}

#[test]
fn gets_after_a_stop() {
    let text = "debugger\nname = try gets\nputs name\n";
    let input = "continue\nAnya\n";
    check("gets", text, input, "Anya\n", "a.dzg:1: debugger\n");
}

#[test]
fn panic_and_raise_do_not_stop_the_program() {
    let parts = ["(debug 1):1:", "ZeroDivisionError", "=> 5"];
    check_parts("panic", FIVE, "1 / 0\nx\ncontinue\n", "5\n", &parts);
    let text = format!("error Bad\nend\n{FIVE}");
    let parts = ["(debug 1):1:", "Bad", "=> 5"];
    check_parts("raise", &text, "raise Bad.new\nx\n", "5\n", &parts);
}

#[test]
fn nothing_is_declared_in_a_stop() {
    for (name, input) in [
        ("def_in", "def f\n1\nend\n"),
        ("class_in", "class A\nend\n"),
        ("const_in", "LIMIT = 5\n"),
    ] {
        let parts = ["(debug 1):1:1: ", "declared", "=> 5"];
        check_parts(name, FIVE, &format!("{input}x\n"), "5\n", &parts);
    }
}

#[test]
fn input_does_not_leave_the_function() {
    let text = "def f : Int\n  for i in 1..2\n    debugger\n  end\n  1\nend\nputs f\n";
    for (name, input) in [
        ("return_in", "return 5"),
        ("break_in", "break"),
        ("next_in", "next"),
        ("debugger_in", "debugger"),
    ] {
        let place = "a.dzg:3: ";
        let parts = [place, "(debug 1):1:1: ", input, "=> 1", place];
        check_parts(name, text, &format!("{input}\ni\n"), "1\n", &parts);
    }
}

const STOPS: &str = "def f : Int
  debugger
  1
end
test \"a\" do
  assert f() == 1
end
test \"b\" do
  assert 1 == 1
end
";

#[test]
fn test_fails() {
    let done = dzyga("test", STOPS, &["test", "a.dzg"], "continue\n");
    assert_eq!(done.code, Some(1), "{}", done.errors);
    let all = done.out + &done.errors;
    for part in ["✗ a", "✓ b", "a.dzg:2:3: ", "`dzyga run`", "failed: 1"] {
        assert!(all.contains(part), "no {part}: {all}");
    }
}

#[test]
fn build_refuses() {
    let text = "def f\n  debugger\nend\nputs 1\n";
    let done = dzyga("build", text, &["build", "a.dzg"], "");
    assert_eq!((&*done.out, done.code), ("", Some(1)));
    assert!(done.errors.starts_with("a.dzg:2:3: "), "{}", done.errors);
}

#[test]
fn build_ignores_tests() {
    let text = "puts 1\ntest \"a\" do\n  debugger\nend\n";
    let done = dzyga("build_test", text, &["build", "a.dzg"], "");
    assert_eq!((&*done.errors, done.code), ("", Some(0)));
}

const CONSOLE: &str = "def f(n : Int) : Int\ndebugger\nn + 1\nend\nf(1)\n";

#[test]
fn stops_in_the_console() {
    let input = format!("{CONSOLE}n = 5\ncontinue\n2 + 2\n");
    let done = dzyga("console", "", &["console"], &input);
    assert_eq!(done.code, Some(0), "{}", done.errors);
    assert!(done.out.ends_with("=> 6\n=> 4\n"), "{}", done.out);
    let errors = "(console 1):2: debugger\n=> 5\n";
    assert_eq!(done.errors, errors);
}

#[test]
fn exit_and_debugger_in_the_console() {
    let input = format!("{CONSOLE}exit 4\nputs 1\n");
    let done = dzyga("console_exit", "", &["console"], &input);
    assert_eq!((&*done.out, done.code), ("", Some(4)), "{}", done.errors);

    let done = dzyga("console_alone", "", &["console"], "debugger\n1\n");
    assert_eq!((&*done.out, done.code), ("=> 1\n", Some(0)));
    let start = "(console 1):1:1: ";
    assert!(done.errors.starts_with(start), "{}", done.errors);
}

#[test]
fn single_actor() {
    let actor = "single actor Metrics\n  n : Int = 0\n  def add : Int\n    self.n += 1\n  end\nend";
    // It has not started yet, the typed code starts it.
    let text = format!("x = 1\ndebugger\nputs Metrics.add + x\n{actor}\n");
    let errors = "a.dzg:2: debugger\n=> 1\n=> 2\n";
    check(
        "single_actor",
        &text,
        "Metrics.add\nMetrics.add\n",
        "4\n",
        errors,
    );
}
