//! `requires`, `ensures` and `invariant` of functions, classes and actors.

use dzyga_interp::{Sequences, TestEnv, run_test};
use dzyga_ir::{lower, lower_tests};
use dzyga_syntax::{Sources, parse};

mod common;

use common::{check, check_dynamic, check_dynamic_panic, check_exit, execute};

const HALF: &str = "
def half(n : Int) : Int
  requires n > 0
  requires n % 2 == 0
  puts \"half\"
  n / 2
end
";

const ACCOUNT: &str = "
error Bad
end
class Account
  writable balance : Int = 0
  invariant balance >= 0
  def spend(sum : Int) : Int
    self.balance -= sum
    balance
  end
  def fail(sum : Int) raises Bad
    self.balance -= sum
    raise Bad.new
  end
  def each_step(&block : Int -> nil)
    self.balance -= 10
    try block.call(balance)
    self.balance += 10
  end
  def leave
    self.balance -= 10
    exit 3
  end
  private def drop
    self.balance -= 10
  end
  def shown : Int
    puts \"shown\"
    balance
  end
  def both
    drop
    puts shown
    self.balance += 10
  end
end
";

const BANK: &str = "
error Bad
end
actor Account
  balance : Int = 10
  invariant balance >= 0
  def withdraw(sum : Int) : Int
    requires sum > 0
    self.balance -= sum
    balance
  end
  def odd(n : Int) : Int
    requires 10 / n > 1
    n
  end
  def wrong : Int
    ensures result > 1
    1
  end
  def own : Int
    withdraw(-1)
  end
  def fail raises Bad
    self.balance -= 100
    raise Bad.new
  end
  def total : Int
    balance
  end
end
actor Shop
  def buy(account : Account) : Int
    account.withdraw(-1)
  end
  def open : Bool
    true
  end
end
";

/// The program stops with a `panic` at this code, the text has these words.
#[track_caller]
fn check_stops(source: &str, output: &str, place: &str, words: &[&str]) {
    let (out, stop) = execute(source);
    let (code, message) = stop.unwrap_or_else(|| panic!("no stop: {source}\n{out}"));
    assert_eq!((out.as_str(), code), (output, place), "{source}\n{message}");
    let name = message.split(": ").next().unwrap();
    assert!(name.ends_with("Error") || name == "ActorDown", "{message}");
    for word in words {
        assert!(message.contains(word), "no {word:?} in {message}");
    }
}

/// The program does not start. The only error is at the last such code in the text.
#[track_caller]
fn check_error(source: &str, place: &str, words: &[&str]) {
    let tree = match parse(source) {
        Ok(tree) => tree,
        Err(error) => return check_message(source, &error[0], place, words),
    };
    let lowered = lower(&tree);
    let errors = lowered.program.err().unwrap_or(lowered.type_errors);
    let [error] = &errors[..] else {
        panic!("{source}\n{errors:?}");
    };
    check_message(source, error, place, words);
}

#[track_caller]
fn check_message(source: &str, error: &dzyga_syntax::Error, place: &str, words: &[&str]) {
    let start = source.rfind(place).unwrap();
    let span = error.span;
    let found = (span.start, &source[span.start..span.end]);
    assert_eq!(found, (start, place), "{source}\n{error:?}");
    for word in words {
        assert!(error.message.contains(word), "no {word:?} in {error:?}");
    }
}

fn after(code: &str, rest: &str) -> String {
    format!("{code}{rest}\n")
}

// `requires`

#[test]
fn fine_condition() {
    check(&after(HALF, "puts half(4)"), "half\n2\n");
}

#[test]
fn broken_condition() {
    let words = ["contract of `half` is broken: `requires n % 2 == 0`"];
    check_stops(&after(HALF, "puts half(3)"), "", "half(3)", &words);
    let words = ["`requires n > 0`"];
    check_stops(&after(HALF, "puts half(-1)"), "", "half(-1)", &words);
}

#[test]
fn condition_in_other_methods() {
    let source = "class Shop
  def self.open(sum : Int) : Int
    requires sum > 0
    sum
  end
end
struct Point
  x : Int
  def scale(n : Int) : Int
    requires n > x
    n
  end
end
extend Int
  def third : Int
    requires self % 3 == 0
    self / 3
  end
end
puts Shop.open(1) + Point.new(x: 1).scale(2) + 9.third
";
    check(source, "6\n");
    let words = ["`Shop.open`", "`requires sum > 0`"];
    check_stops(
        &after(source, "Shop.open(0)"),
        "6\n",
        "Shop.open(0)",
        &words,
    );
    let last = "Point.new(x: 5).scale(3)";
    check_stops(&after(source, last), "6\n", last, &["`requires n > x`"]);
    let words = ["`requires self % 3 == 0`"];
    check_stops(&after(source, "puts 7.third"), "6\n", "7.third", &words);
}

#[test]
fn condition_before_decorators() {
    let source = "decorator logged
  around do |call|
    puts \"in\"
    result = try call.run
    puts \"out\"
    result
  end
end
@logged
def f(n : Int) : Int
  requires n > 0
  ensures result > 1
  n
end
puts f(2)
";
    check(source, "in\nout\n2\n");
    let out = "in\nout\n2\n";
    check_stops(&after(source, "f(0)"), out, "f(0)", &["`f`", "n > 0"]);
    let out = "in\nout\n2\nin\nout\n";
    check_stops(&after(source, "f(1)"), out, "ensures result > 1", &["`f`"]);
}

#[test]
fn memoized_method_checks_each_call() {
    let source = "class A
  @memoized
  def f(n : Int) : Int
    requires n > 0
    puts \"f\"
    n
  end
end
a = A.new
puts a.f(1) + a.f(1)
";
    check(source, "f\n2\n");
    check_stops(&after(source, "a.f(0)"), "f\n2\n", "a.f(0)", &["n > 0"]);
}

#[test]
fn condition_before_branches() {
    let source = "def name(n : Int) : String
  requires n < 10
  in 0 then \"zero\"
  in _ then \"many\"
end
puts name(0)
";
    check(source, "zero\n");
    check_stops(
        &after(source, "name(10)"),
        "zero\n",
        "name(10)",
        &["n < 10"],
    );
}

#[test]
fn rescue_catches_it() {
    let source = |name: &str| {
        format!(
            "error Bad
end
def f(n : Int) raises Bad
  requires n > 0
  raise Bad.new
end
begin
  try f(0)
rescue e : {name}
  puts \"rescue\"
finally
  puts \"finally\"
end
"
        )
    };
    check(&source("Error"), "rescue\nfinally\n");
    let words = &["RequiresError: ", "n > 0"];
    check_stops(&source("EnsuresError"), "finally\n", "f(0)", words);
}

#[test]
fn all_kinds_of_parameters() {
    let source = "def f(a : Int, b : Int = a + 1, *rest : Int, &block : Int -> Int) : Int
  requires b > a
  requires rest.size < 3
  ensures result > b
  try block.call(a) + b + rest.sum
end
puts f(1) { |n| n * 10 }
puts f(1, 2, 3, 4) { |n| n * 10 }
";
    check(source, "12\n19\n");
}

// `ensures`

#[test]
fn broken_result() {
    let source = "def add(n : Int) : Int\n  ensures result > n\n  n\nend\nadd(1)";
    let words = ["contract of `add` is broken: `ensures result > n`"];
    check_stops(source, "", "ensures result > n", &words);
}

#[test]
fn result_of_return() {
    for body in [
        "return n",
        "[1].each { |i| return n }\n  5",
        "begin\n    return n\n  finally\n    puts \"finally\"\n  end",
    ] {
        let source = format!("def f(n : Int) : Int\n  ensures result > n\n  {body}\nend\nf(1)");
        let (_, stop) = execute(&source);
        let (place, message) = stop.expect("the contract is broken");
        assert_eq!(place, "ensures result > n", "{message}");
    }
}

#[test]
fn error_goes_past_ensures() {
    let source = "error Bad
end
def f : Int raises Bad
  ensures false
  raise Bad.new
end
begin
  try f
rescue e : Bad
  puts \"bad\"
end
";
    check(source, "bad\n");
}

#[test]
fn break_goes_past_ensures() {
    let source = "def f(&block : Int -> nil)
  ensures false
  try block.call(1)
end
f { |n| break }
puts \"end\"
";
    check(source, "end\n");
}

#[test]
fn ensures_sees_the_passed_value() {
    let source = "def f(n : Int) : Int
  ensures result == n + 1
  n += 1
  n
end
puts f(1)
";
    check(source, "2\n");
}

// `result` and `old`

#[test]
fn wrong_sum() {
    let source = "class Account
  balance : Int = 10
  def withdraw(sum : Int)
    ensures balance == old(balance) - sum
    self.balance -= sum + 1
  end
end
Account.new.withdraw(2)
";
    let place = "ensures balance == old(balance) - sum";
    check_stops(source, "", place, &["`Account.withdraw`"]);
}

#[test]
fn old_size() {
    let source = "class Box
  items : Array(Int) = []
  def add(n : Int) : Int
    ensures items.size == old(items.size) + 1
    items << n
    items.size
  end
end
puts Box.new.add(1)
";
    check(source, "1\n");
}

#[test]
fn old_in_a_block() {
    let source = "class Box
  items : Array(Int) = [1, 2]
  limit : Int = 2
  def lower : Int
    ensures items.all? { |i| i <= old(limit) }
    self.limit = 0
    limit
  end
end
puts Box.new.lower
";
    check(source, "0\n");
}

#[test]
fn old_does_not_see_the_block() {
    let source = "class Box
  items : Array(Int) = [1, 2]
  def go
    ensures items.all? { |i| i == old(i) }
  end
end
";
    check_error(source, "i", &["`i`"]);
}

#[test]
fn old_is_always_computed() {
    let source = "def f(n : Int) : Int
  ensures result == 0 || old(10 / n) > 0
  0
end
f(0)
";
    check_stops(source, "", "10 / n", &["zero"]);
}

#[test]
fn no_result() {
    let source = "def f\n  ensures result > 0\n  puts 1\nend\n";
    check_error(source, "result", &["f"]);
}

#[test]
fn only_in_ensures() {
    for word in ["old(n)", "result"] {
        for code in [
            format!("def f(n : Int) : Int\n  requires {word} > 0\n  n\nend"),
            format!("class A\n  n : Int = 1\n  invariant {word} > 0\nend"),
            format!("def f(n : Int) : Int\n  {word}\nend"),
        ] {
            let lowered = parse(&code).map(|tree| lower(&tree));
            let message = match lowered {
                Err(error) => error[0].message.clone(),
                Ok(lowered) => {
                    let errors = lowered.program.err().unwrap_or(lowered.type_errors);
                    assert_eq!(errors.len(), 1, "{code}\n{errors:?}");
                    errors[0].message.clone()
                }
            };
            assert!(message.contains("`ensures`"), "{code}\n{message}");
        }
    }
}

#[test]
fn old_in_old() {
    for word in ["old(old(n))", "old(result)"] {
        let source = format!("def f(n : Int) : Int\n  ensures {word} > 0\n  n\nend\n");
        let has_errors = parse(&source).map_or(true, |tree| {
            let lowered = lower(&tree);
            lowered.program.is_err() || !lowered.type_errors.is_empty()
        });
        assert!(has_errors, "{source}");
    }
}

#[test]
fn ordinary_names() {
    let source = "def old(n : Int) : Int
  n + 1
end
def f : Int
  result = old(1)
  old = 5
  result + old
end
puts f
";
    check(source, "7\n");
}

// `old` of a value that can be changed

#[test]
fn old_of_an_array() {
    let source = "class Box
  items : Array(Int) = []
  def go
    ensures old(items) != items
    items << 1
  end
end
";
    let start = source.find("old(items)").unwrap() + 4;
    let lowered = lower(&parse(source).unwrap());
    let errors = lowered.type_errors;
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].span.start, start);
    let message = &errors[0].message;
    assert!(message.contains("old(items.size)"), "{message}");
    assert!(message.contains("Array(Int)"), "{message}");
}

#[test]
fn old_of_a_struct_with_an_array() {
    let source = "struct Cart
  items : Array(Int)
end
def f(cart : Cart) : Int
  ensures old(cart).items.size > 0
  1
end
";
    check_error(source, "cart", &["`items`", "Array(Int)"]);
}

#[test]
fn old_in_a_dynamic_file() {
    let source = "class Box
  items : Array(Int) = []
  def go
    ensures old(items) != items
    items << 1
  end
end
Box.new.go
";
    check_dynamic_panic(source, "old(items)", &["`old` cannot keep"]);
}

// `invariant` of a class

#[test]
fn invariant_after_new() {
    let code = "Account.new(balance: -5)";
    let words = ["contract of `Account` is broken: `invariant balance >= 0`"];
    check_stops(&after(ACCOUNT, code), "", code, &words);
}

#[test]
fn invariant_after_a_method() {
    let code = "a = Account.new(balance: 5)\nputs a.spend(5)\na.spend(1)";
    let words = ["contract of `Account` is broken after `Account.spend`"];
    let place = "invariant balance >= 0";
    check_stops(&after(ACCOUNT, code), "0\n", place, &words);
}

#[test]
fn invariant_in_the_middle_of_a_method() {
    let code = "a = Account.new\na.both\nputs a.balance";
    check(&after(ACCOUNT, code), "shown\n-10\n0\n");
}

#[test]
fn method_in_an_invariant() {
    let source = "class Box
  size : Int = 0
  invariant total >= 0
  def total : Int
    size
  end
  def drop
    self.size -= 1
  end
end
box = Box.new
puts box.total
box.drop
";
    check_stops(source, "0\n", "invariant total >= 0", &["`Box.drop`"]);
}

#[test]
fn error_and_a_broken_invariant() {
    let code = "begin
  try Account.new.fail(1)
rescue e : Bad
  puts \"bad\"
end";
    let words = ["`Account.fail`"];
    check_stops(&after(ACCOUNT, code), "", "invariant balance >= 0", &words);
}

#[test]
fn error_and_a_fine_invariant() {
    let code = "begin
  try Account.new.fail(0)
rescue e : Bad
  puts \"bad\"
end";
    check(&after(ACCOUNT, code), "bad\n");
}

#[test]
fn break_and_a_broken_invariant() {
    let code = "Account.new(balance: 50).each_step { |n| break }\nputs \"fine\"\n\
                Account.new.each_step { |n| puts n }\nAccount.new.each_step { |n| break }";
    let words = ["`Account.each_step`"];
    let place = "invariant balance >= 0";
    check_stops(&after(ACCOUNT, code), "fine\n-10\n", place, &words);
}

#[test]
fn methods_of_the_language() {
    let source = "class Box
  include Enumerable(Int)
  items : Array(Int) = [1, 2]
  writable limit : Int = 5
  invariant items.size <= limit
  def each(&block : Int -> nil)
    try items.each { |i| try block.call(i) }
  end
  def to_s : String
    \"box\"
  end
  def ==(other : Box) : Bool
    other.limit == limit
  end
  def hash : Int
    limit.hash
  end
end
box = Box.new
puts box
puts box == Box.new
box.each { |i| puts i }
puts box.map { |i| i + 1 }
box.each { |i| box.limit = 0 }
";
    let out = "box\ntrue\n1\n2\n[2, 3]\n";
    let words = ["`Box.each`"];
    check_stops(source, out, "invariant items.size <= limit", &words);
}

#[test]
fn exit_goes_past_an_invariant() {
    check_exit(&after(ACCOUNT, "Account.new.leave"), "", 3);
}

#[test]
fn invariant_after_a_change_from_outside() {
    let code = "account = Account.new\naccount.balance = 5\nputs account.balance\n\
                account.balance = -5";
    let place = "account.balance";
    let words = ["contract of `Account` is broken: `invariant balance >= 0`"];
    check_stops(&after(ACCOUNT, code), "5\n", place, &words);
}

#[test]
fn invariant_after_json() {
    let source = "class Account
  include Json
  balance : Int
  invariant balance >= 0
end
puts JSON.parse!(\"{\\\"balance\\\": 5}\", Account).balance
text = \"{\\\"balance\\\": -5}\"
";
    let code = "JSON.parse!(text, Account)";
    let words = ["`invariant balance >= 0`"];
    check_stops(&after(source, code), "5\n", code, &words);
}

#[test]
fn invariant_of_the_parent() {
    let source = after(
        ACCOUNT,
        "class Savings < Account\n  rate : Int = 1\n  invariant rate > 0\nend",
    );
    let code = "Savings.new(balance: -1, rate: 0)";
    check_stops(&after(&source, code), "", code, &["balance >= 0"]);
    let code = "Savings.new(rate: 0)";
    check_stops(&after(&source, code), "", code, &["rate > 0"]);
    let place = "invariant balance >= 0";
    check_stops(
        &after(&source, "Savings.new.spend(1)"),
        "",
        place,
        &["spend"],
    );
}

// Actors

#[test]
fn refused_message() {
    let code = "account = Account.spawn
begin
  account.withdraw(-1)
finally
  puts account.total
end";
    let words = ["`Account.withdraw`", "`requires sum > 0`"];
    check_stops(&after(BANK, code), "10\n", "account.withdraw(-1)", &words);
}

#[test]
fn panic_in_requires_of_a_message() {
    let code = "account = Account.spawn
begin
  account.odd(0)
finally
  puts account.total
end";
    check_stops(&after(BANK, code), "10\n", "10 / n", &["zero"]);
}

/// Runs `call` in a test and `then` after it. Gives the output and both failures.
fn failures(call: &str, then: &str) -> (String, Vec<String>) {
    let source = format!(
        "{BANK}describe \"a\" do\n  let account = Account.spawn\n  let shop = Shop.spawn\n  \
         after do\n    {then}\n  end\n  it \"b\" do\n    {call}\n  end\nend\n"
    );
    let lowered = lower_tests(&parse(&source).unwrap());
    let program = lowered.checked().unwrap_or_else(|e| panic!("{e:?}"));
    let (mut out, mut failures) = (Vec::new(), Vec::new());
    let env = TestEnv {
        sequences: &mut Sequences::default(),
        sources: &Sources::one("a.dzg", &source),
        settings: &dzyga_interp::Settings::default(),
        out: &mut out,
        errors: &mut std::io::sink(),
        failed: &mut |error| {
            failures.push(error.message);
            Ok(())
        },
    };
    run_test(&program, 0, env).unwrap();
    (String::from_utf8(out).unwrap(), failures)
}

#[test]
fn caller_is_an_actor() {
    let (out, failures) = failures("shop.buy(account)", "puts account.total\n    shop.open");
    let [first, second] = &failures[..] else {
        panic!("{failures:?}");
    };
    assert_eq!(out, "10\n");
    assert!(first.contains("`requires sum > 0`"), "{first}");
    assert!(second.contains("ActorDown: Shop is down: "), "{second}");
}

#[test]
fn own_call_with_a_broken_condition() {
    let (_, failures) = failures("account.own", "account.total");
    let [first, second] = &failures[..] else {
        panic!("{failures:?}");
    };
    assert!(first.contains("`requires sum > 0`"), "{first}");
    assert!(second.contains("ActorDown: Account is down: "), "{second}");
}

#[test]
fn actor_breaks_its_contract() {
    for (call, place) in [
        ("wrong", "ensures result > 1"),
        ("withdraw(50)", "invariant balance >= 0"),
    ] {
        let code = format!("account = Account.spawn\naccount.{call}");
        check_stops(&after(BANK, &code), "", place, &["`Account"]);
        let (_, failures) = failures(&format!("account.{call}"), "account.total");
        let [first, second] = &failures[..] else {
            panic!("{failures:?}");
        };
        assert!(first.contains(place), "{first}");
        assert!(second.contains("ActorDown: Account is down: "), "{second}");
    }
}

#[test]
fn invariant_after_spawn() {
    let code = "Account.spawn(balance: -5)";
    let words = ["`invariant balance >= 0`"];
    check_stops(&after(BANK, code), "", code, &words);
}

#[test]
fn method_in_an_invariant_of_an_actor() {
    let source = "decorator twice
  around do |call|
    try call.run
    try call.run
  end
end
actor A
  n : Int = 1
  step : Int = 2
  invariant total > 0
  @twice
  def add(k : Int = step) : Int
    requires k < 5
    ensures total == old(total) + k * 2
    self.n += k
  end
  def drop(k : Int = step) : Int
    requires fine?(k)
    self.n -= k
  end
  def total : Int
    n
  end
  private def fine?(k : Int) : Bool
    k > 0
  end
end
a = A.spawn
puts a.add
puts a.add(1)
puts a.drop
a.drop(k: 7)
";
    let words = ["`A.drop`"];
    check_stops(source, "5\n7\n5\n", "invariant total > 0", &words);
}

#[test]
fn error_of_a_message_and_a_broken_invariant() {
    let code = "begin
  try Account.spawn.fail
rescue e : Bad
  puts \"bad\"
end";
    let words = ["`Account.fail`"];
    check_stops(&after(BANK, code), "", "invariant balance >= 0", &words);
}

// What a condition can do

#[test]
fn condition_is_bool() {
    let source =
        "def f(n : Int)\n  puts 1\n  puts 2\nend\ndef g(count : Int)\n  requires count\nend\n";
    check_error(source, "count", &["Bool"]);
}

#[test]
fn condition_changes_nothing() {
    for (word, change) in [
        ("requires", "self.n += 1"),
        ("ensures", "self.n += 1"),
        ("invariant", "self.n += 1"),
        ("requires", "puts 1"),
        ("ensures", "puts 1"),
        ("invariant", "puts 1"),
    ] {
        let line = format!("{word} touch");
        let (own, method) = match word {
            "invariant" => (format!("  {line}\n"), String::new()),
            _ => (String::new(), format!("    {line}\n")),
        };
        let source = format!(
            "class A\n  n : Int = 0\n{own}  def touch : Bool\n    {change}\n    true\n  end\n  \
             def go\n{method}    puts 2\n  end\nend\n"
        );
        let lowered = lower(&parse(&source).unwrap());
        let errors = lowered.type_errors;
        assert_eq!(errors.len(), 1, "{source}\n{errors:?}");
        let message = &errors[0].message;
        let start = format!("`{word}` must change nothing");
        assert!(message.contains(&start), "{message}");
        assert!(message.contains("touch"), "{message}");
    }
}

const RISKY: &str = "
error Bad
end
def risky(n : Int) : Bool raises Bad
  raise Bad.new if n == 0
  n > 0
end
";

#[test]
fn error_in_a_condition() {
    let source = after(RISKY, "def f(n : Int)\n  requires risky(n)\n  puts n\nend");
    let lowered = lower(&parse(&source).unwrap());
    assert!(!lowered.type_errors.is_empty());
    let source = after(
        RISKY,
        "def f(n : Int)\n  requires try risky(n)\n  puts n\nend",
    );
    let lowered = lower(&parse(&source).unwrap());
    let errors = lowered.type_errors;
    assert!(
        errors.iter().any(|e| e.message.contains("rescue false")),
        "{errors:?}"
    );
    let source = after(
        RISKY,
        "def f(n : Int)\n  requires risky(n) rescue false\n  puts n\nend\nf(1)",
    );
    check(&source, "1\n");
    check_stops(&after(&source, "f(0)"), "1\n", "f(0)", &["rescue false"]);
}

#[test]
fn error_in_a_condition_of_a_dynamic_file() {
    let code = "def f(n : Int)
  requires risky(n)
  puts n
end
begin
  f(0)
rescue e : Bad
  puts \"rescue\"
end";
    check_dynamic_panic(&after(RISKY, code), "risky(n)", &["Bad"]);
}

#[test]
fn contracts_in_a_dynamic_file() {
    check_dynamic(
        "class A\n  n : Int = 1\n  invariant n > 0\n  def go(x)\n    requires x > 0\n    \
         ensures n == old(n) + x\n    self.n += x\n  end\nend\na = A.new\na.go(2)\nputs a.n\n",
        "3\n",
    );
}

// Inheritance

const PARENT: &str = "
class A
  def go(n : Int) : Int
    requires n > 0
    n
  end
end
";

#[test]
fn overridden_method_has_no_contracts() {
    let code = "class B < A\n  def go(n : Int) : Int\n    7\n  end\nend\nputs B.new.go(0)";
    check(&after(PARENT, code), "7\n");
}

#[test]
fn super_checks_the_parent() {
    let code = "class B < A\n  def go(n : Int) : Int\n    super\n  end\nend\nputs B.new.go(1)\n\
                B.new.go(0)";
    check_stops(&after(PARENT, code), "1\n", "super", &["`A.go`", "n > 0"]);
}

// Stubs

#[test]
fn stub_replaces_the_contracts() {
    let source = "module Shop
  def price(id : Int) : Int
    requires id > 0
    id
  end
end
test \"a\" do
  stub Shop.price(id : Int) : Int
    5
  end
  puts Shop.price(-1)
end
";
    let tree = parse(source).unwrap();
    let lowered = lower_tests(&tree);
    let program = lowered.checked().unwrap_or_else(|e| panic!("{e:?}"));
    let mut out = Vec::new();
    let env = TestEnv {
        sequences: &mut Sequences::default(),
        sources: &Sources::one("a.dzg", source),
        settings: &dzyga_interp::Settings::default(),
        out: &mut out,
        errors: &mut std::io::sink(),
        failed: &mut |error| panic!("{error:?}"),
    };
    run_test(&program, 0, env).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "5\n");
}

/// A `lazy` field by its bare name, also one from a parent.
#[test]
fn lazy_field_that_changes_data() {
    let start = "class Counter\n  hits : Int = 0\n  def hit : Int\n    hits += 1\n    hits\n  end\nend\n\
                 class A\n  counter : Counter = Counter.new\n  lazy total : Int = counter.hit\n  \
                 lazy fine : Int = 5\n";
    let go = |field: &str| format!("  def go : Int\n    requires {field} > 0\n    1\n  end\nend\n");
    let wrong = ["`requires` must change nothing", "`Counter.hit`"];
    check_error(&format!("{start}{}", go("total")), "total", &wrong);
    check_error(
        &format!("{start}end\nclass B < A\n{}", go("total")),
        "total",
        &wrong,
    );
    check(&format!("{start}{}puts A.new.go", go("fine")), "1\n");
}
