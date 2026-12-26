//! Errors in the code itself: their names, families, own heirs of `CodeError`, and what `rescue`
//! cannot catch.

mod common;

use common::{check, check_dynamic, check_exit, check_panic, execute};
use dzyga_ir::lower;
use dzyga_syntax::parse;

/// Tells the name of the error that this code raises, and that its text is not empty.
fn named(code: &str) -> String {
    let families = [
        "ZeroDivisionError",
        "OverflowError",
        "MathError",
        "IndexError",
        "NoMethodError",
        "TypeError",
        "CallError",
        "RequiresError",
        "EnsuresError",
        "InvariantError",
        "ContractError",
        "ChangedWhileReadError",
        "EmptyError",
        "ParseError",
        "PanicError",
        "MatchError",
        "RecursionError",
        "ReadOnlyError",
        "NoValueError",
        "DeadlockError",
        "BorrowError",
        "CodeError",
    ];
    let rescues = families.map(|name| {
        format!("rescue e : {name}\n  puts \"{name}\"\n  puts \"no text\" if e.message == \"\"\n")
    });
    format!("begin\n{code}\n{}end\n", rescues.concat())
}

#[track_caller]
fn raises(code: &str, name: &str) {
    check(&named(code), &format!("{name}\n"));
}

#[track_caller]
fn raises_dynamic(before: &str, code: &str, name: &str) {
    check_dynamic(&format!("{before}{}", named(code)), &format!("{name}\n"));
}

/// Errors of types in this program.
fn type_errors(source: &str) -> Vec<String> {
    let errors = lower(&parse(source).unwrap()).type_errors;
    errors.into_iter().map(|error| error.message).collect()
}

// Names

#[test]
fn every_kind_has_a_type() {
    for kind in dzyga_runtime::error_kind::ErrorKind::ALL {
        let name = kind.name();
        let source = format!(
            "begin\n  raise {name}.new(message: \"x\")\nrescue e : CodeError\n  puts e.message\nend"
        );
        check(&source, "x\n");
    }
}

#[test]
fn numbers_and_collections() {
    raises("puts [1][5]", "IndexError");
    raises("puts \"abc\"[7]", "IndexError");
    raises("puts 1 / 0", "ZeroDivisionError");
    raises("puts 1.5 % 0", "ZeroDivisionError");
    raises("puts 9223372036854775807 + 1", "OverflowError");
    raises("puts 1e300 * 1e300", "OverflowError");
    raises("puts 1 << -1", "MathError");
    raises("puts 1 << 63", "OverflowError");
    raises(
        "items = [1, 2]\nfor n in items\n  items << n\nend",
        "ChangedWhileReadError",
    );
    let lost = "error Lost\n  id : Int\nend\ne = Lost.new(id: 5)\n";
    raises_dynamic(lost, "e.id = 6", "ReadOnlyError");
}

#[test]
fn calls() {
    raises_dynamic("two = ->(a, b) { a }\n", "two.call(1)", "CallError");
    raises_dynamic("", "5.fly", "NoMethodError");
    raises_dynamic("", "x = 1\nputs x + \"a\"", "TypeError");
    raises_dynamic("", "x = 5\nraise x", "TypeError");
    raises("puts [1].select { |n| n > 5 }.first!", "EmptyError");
    raises("puts [1].select { |n| n > 5 }.max!", "EmptyError");
    raises("puts \"x\".to_i!", "ParseError");
    raises("puts \"x\".to_f!", "ParseError");
    raises("panic \"stop\"", "PanicError");
    let copy =
        "def copy(from : borrow Array(Int), to : borrow mut Array(Int))\nend\na = [1]\nb = a\n";
    check(&format!("{copy}{}", named("copy(a, b)")), "BorrowError\n");
    check(
        &format!(
            "def find!(n : Int) : Int\n  panic(\"no\")\nend\n{}",
            named("puts find!(5)")
        ),
        "PanicError\n",
    );
}

const ACCOUNT: &str = "class Account
  balance : Int = 100
  invariant balance >= 0
  def withdraw(sum : Int)
    requires sum > 0
    balance -= sum
  end
  def deposit(sum : Int)
    balance += sum
  end
  def half : Int
    ensures result > 1000
    balance / 2
  end
  def break(n : Int) : Int
    balance = -1
    5 / n
  end
end
acc = Account.new
";

#[test]
fn contracts() {
    let of = |code: &str| format!("{ACCOUNT}{}", named(code));
    check(&of("acc.withdraw(-1)"), "RequiresError\n");
    check(&of("puts acc.half"), "EnsuresError\n");
    check(&of("acc.withdraw(500)"), "InvariantError\n");
    let family = "begin\n  acc.withdraw(-1)\nrescue ContractError\n  puts \"caught\"\nend";
    check(&format!("{ACCOUNT}{family}"), "caught\n");
}

#[test]
fn object_keeps_what_the_method_has_done() {
    let source = format!(
        "{ACCOUNT}begin\n  acc.withdraw(500)\nrescue InvariantError\n  puts acc.balance\nend\n{}",
        named("acc.deposit(1)")
    );
    check(&source, "-400\nInvariantError\n");
    // The first error is the one that is told.
    let source = format!("{ACCOUNT}{}", named("puts acc.break(0)"));
    check(&source, "ZeroDivisionError\n");
}

#[test]
fn other_names() {
    raises_dynamic(
        "",
        "case 5\nin 1 then puts 1\nin 2 then puts 2\nend",
        "MatchError",
    );
    let deep = "def deep(n : Int) : Int\n  deep(n + 1)\nend\n";
    let twice = named("puts deep(1)").repeat(2);
    check(
        &format!("{deep}{twice}"),
        "RecursionError\nRecursionError\n",
    );
    let early = "def read : Int\n  LIMIT\nend\n";
    check(
        &format!("{early}{}LIMIT = 5\nputs read", named("puts read")),
        "NoValueError\n5\n",
    );
}

#[test]
fn own_error_with_a_known_name() {
    check(
        "error ParseError
end
begin
  begin
    puts \"x\".to_i!
  rescue ParseError
    puts 1
  end
rescue CodeError
  puts 2
end
begin
  raise ParseError
rescue ParseError
  puts 3
end",
        "2\n3\n",
    );
}

// Own heirs

const STATE: &str = "error BadState < CodeError
  id : Int
end
error Locked < MathError
end
def go(id : Int) : Int
  raise BadState.new(id: id) if id > 1
  raise Locked if id == 1
  id
end
";

#[test]
fn own_heir_needs_no_raises() {
    check(
        &format!("{STATE}begin\n  puts go(5)\nrescue e : BadState\n  puts e.id\nend"),
        "5\n",
    );
    for name in ["CodeError", "Error"] {
        check(
            &format!("{STATE}begin\n  puts go(5)\nrescue {name}\n  puts 1\nend"),
            "1\n",
        );
    }
    check(
        &format!("{STATE}begin\n  puts go(1)\nrescue MathError\n  puts 1\nend"),
        "1\n",
    );
    let written =
        "error BadState < CodeError\nend\ndef go raises CodeError\n  raise BadState\nend\n";
    check(
        &format!("{written}begin\n  go\nrescue BadState\n  puts 1\nend"),
        "1\n",
    );
}

#[test]
fn expected_error_next_to_an_own_heir() {
    let errors = type_errors(&format!(
        "{STATE}error NotFound\nend\ndef both(n : Int)\n  raise BadState.new(id: 1) if n == 1\n  \
         raise NotFound\nend\nboth(1)"
    ));
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("NotFound"), "{errors:?}");
    assert!(!errors[0].contains("BadState"), "{errors:?}");
}

#[test]
fn uncaught() {
    let source = format!("{STATE}puts go(5)");
    let (_, stop) = execute(&source);
    let place = "raise BadState.new(id: id)";
    assert_eq!(stop, Some((place, "BadState".into())));
    check_panic("puts 1 / 0", "1 / 0", "ZeroDivisionError: division by zero");
    check_panic("panic \"stop\"", "panic \"stop\"", "PanicError: stop");
    check_panic(
        "raise TypeError.new(message: \"no\")",
        "raise TypeError.new(message: \"no\")",
        "TypeError: no",
    );
}

// `rescue`

#[test]
fn rescue_error() {
    let caught = |code: &str| format!("begin\n  {code}\nrescue e : Error\n  puts e.message\nend");
    check(&caught("1 / 0"), "division by zero\n");
    check(&caught("panic \"stop\""), "stop\n");
    check("x = [1][5] rescue 0\nputs x", "0\n");
}

#[test]
fn rescue_of_a_family() {
    let of = |code: &str| {
        format!(
            "begin\n  puts {code}\nrescue MathError\n  puts 1\nrescue IndexError\n  puts 2\nend\n"
        )
    };
    let source = of("1 / 0") + &of("9223372036854775807 + 1") + &of("[1][5]");
    check(&source, "1\n1\n2\n");
}

#[test]
fn rescue_far_from_the_error() {
    check(
        "def inner(n : Int) : Int
  10 / n
end
def outer(n : Int) : Int
  inner(n)
finally
  puts \"finally\"
end
begin
  puts outer(0)
rescue ZeroDivisionError
  puts \"rescue\"
end",
        "finally\nrescue\n",
    );
}

#[test]
fn raise_again() {
    check_panic(
        "def go\n  1 / 0\nrescue e : MathError\n  raise e\nend\ngo",
        "1 / 0",
        "ZeroDivisionError: division by zero",
    );
}

#[test]
fn walk_ends_after_an_error() {
    check(
        "items = [1, 2]
begin
  items.each { |n| puts n / 0 }
rescue MathError
  items << 3
end
begin
  for n in items
    puts n / 0
  end
rescue MathError
  items << 4
end
puts items",
        "[1, 2, 3, 4]\n",
    );
}

#[test]
fn heir_after_its_family_is_useless() {
    let errors = type_errors(
        "begin\n  puts 1\nrescue MathError\n  puts 2\nrescue ZeroDivisionError\n  puts 3\nend",
    );
    assert_eq!(errors.len(), 1, "{errors:?}");
}

#[test]
fn nothing_is_said_about_a_simple_body() {
    for name in [
        "Error",
        "IndexError",
        "CodeError",
        "ActorDown",
        "ActorError",
    ] {
        check(
            &format!("begin\n  x = 1\nrescue {name}\n  puts 2\nend\nputs 3"),
            "3\n",
        );
    }
    check("puts ((1 + 2) rescue 0)", "3\n");
}

#[test]
fn error_in_lazy() {
    check(
        "class Plan
  writable size : Int = 0
  lazy part : Int = 10 / size
end
plan = Plan.new
begin
  puts plan.part
rescue e : ZeroDivisionError
  puts e.message
end
plan.size = 5
puts plan.part",
        "division by zero\n2\n",
    );
}

// What cannot be caught

#[test]
fn exit_is_not_caught() {
    check_exit("begin\n  exit 3\nrescue Error\n  puts 1\nend", "", 3);
}

// Raised again, and given to another actor

const CALC: &str = "actor Calc
  def div(n : Int) : Int
    10 / n
  end
end
def half(c : Calc) : Int
  c.div(0)
end
def safe(c : Calc) : Int
  half(c)
rescue e : Error
  puts \"log\"
  raise e
end
";

#[test]
fn error_about_an_actor_is_raised_again() {
    let down = "Calc is down: division by zero";
    for call in [
        "Box.new(calc: Calc.spawn).part",
        "safe(Calc.spawn)",
        "->() { safe(Calc.spawn) }.call",
        "[Calc.spawn].map { |c| safe(c) }",
    ] {
        let source = format!(
            "{CALC}class Box\n  calc : Calc\n  lazy part : Int = safe(calc)\nend\nbegin\n  \
             puts {call}\nrescue e : ActorDown\n  puts e.message\nend"
        );
        check(&source, &format!("log\n{down}\n"));
    }
    let (out, stop) = execute_named(&format!("{CALC}safe(Calc.spawn)"));
    assert_eq!((&*out, &*stop), ("log\n", &*format!("ActorDown: {down}")));
}

/// Without `raises` the actor falls, and the one who waits is told what was the first.
#[test]
fn error_about_an_actor_is_raised_again_in_an_actor() {
    let source = format!(
        "{CALC}actor Shop\n  calc : Calc\n  def total : Int\n    safe(calc)\n  end\nend\nbegin\n  \
         puts Shop.spawn(calc: Calc.spawn).total\nrescue e : ActorDown\n  puts e.message\nend"
    );
    let text = "log\nShop is down: Calc is down: division by zero\n";
    check(&source, text);
}

fn execute_named(source: &str) -> (String, String) {
    let (out, stop) = execute(source);
    (out, stop.expect("nobody catches it").1)
}

/// Neither the answer nor `await` gives the objects of the actor itself.
#[test]
fn error_from_requires_is_a_copy() {
    let before = "error Bad < CodeError\n  items : Array(Int)\nend\nactor Box\n  \
                  items : Array(Int) = [1]\n  def ok : Bool\n    raise Bad.new(items: items)\n  end\n  \
                  def go\n    requires ok\n  end\n  def size : Int\n    items.size\n  end\nend\n\
                  b = Box.spawn\n";
    let catch = |call: &str| {
        format!("begin\n  {call}\nrescue e : Bad\n  e.items << 2\n  puts e.items.size\nend\n")
    };
    let source = format!("{before}{}puts b.size", catch("b.go"));
    check(&source, "2\n1\n");
    let twice = catch("sent.await").repeat(2);
    let source = format!("{before}sent = b.async.go\n{twice}puts b.size");
    check(&source, "2\n2\n1\n");
    // The answer is already here.
    let source = format!("{before}sent = b.async.go\nputs b.size\n{twice}puts b.size");
    check(&source, "1\n2\n2\n1\n");
}
