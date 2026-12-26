//! Falls of actors and starting them again: `ActorDown`, `on_start`, owners, the limit and the log.

use std::cell::{Cell, RefCell};
use std::io;
use std::time::Duration;

use dzyga_interp::{Env, Sequences, Stop, TestEnv, run_at, run_test};
use dzyga_ir::{Program, lower, lower_tests};
use dzyga_syntax::{Sources, parse};

mod common;

use common::dynamic;

const CALC: &str = "actor Calc
  total : Int = 0
  def div(n : Int) : Int
    self.total += 1
    10 / n
  end
  def total : Int
    total
  end
end
calc = Calc.spawn
";

/// `Shop` waits for `Calc`, which was created outside.
const SHOP: &str = "actor Shop
  calc : Calc
  sold : Int = 0
  def sell : Int
    self.sold += 1
    sold
  end
  def sold : Int
    sold
  end
  def total : Int
    self.sold = 100
    calc.div(0)
  end
end
shop = Shop.spawn(calc:)
";

struct Ran {
    out: String,
    log: String,
    /// The code under the mark and the text.
    stop: Option<(String, String)>,
}

fn run_program(program: &Program, source: &str, clock: &dyn Fn() -> Duration) -> Ran {
    run_with_input(program, source, clock, &mut io::empty())
}

fn run_with_input(
    program: &Program,
    source: &str,
    clock: &dyn Fn() -> Duration,
    input: &mut dyn io::Read,
) -> Ran {
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    let env = Env {
        settings: &dzyga_interp::Settings::default(),
        sources: &Sources::one("a.dzg", source),
        args: Vec::new(),
        input,
        out: &mut out,
        errors: &mut errors,
    };
    let stop = run_at(program, env, None, Some(clock)).err();
    let stop = stop.map(|stop| match stop {
        Stop::Panic(e) | Stop::Raised(e) => {
            (source[e.span.start..e.span.end].to_string(), e.message)
        }
        stop => panic!("{source}\n{stop:?}"),
    });
    Ran {
        out: String::from_utf8(out).unwrap(),
        log: String::from_utf8(errors).unwrap(),
        stop,
    }
}

/// An ordinary file: it has no errors before the run.
#[track_caller]
fn ran(source: &str) -> Ran {
    let lowered = lower(&parse(source).unwrap());
    let program = match lowered.checked() {
        Ok(program) => program,
        Err(errors) => panic!("{}", errors[0].render(&Sources::one("a.dzg", source))),
    };
    run_program(&program, source, &|| Duration::ZERO)
}

fn ran_dynamic(source: &str) -> Ran {
    run_program(&dynamic(source), source, &|| Duration::ZERO)
}

/// The program reaches the end and prints this.
#[track_caller]
fn check(source: &str, out: &str) {
    let ran = ran(source);
    assert_eq!((ran.out.as_str(), ran.stop), (out, None), "{source}");
}

/// The program prints this and stops at this code, the text has these words.
#[track_caller]
fn check_stops(source: &str, out: &str, place: &str, words: &[&str]) {
    stops(ran(source), source, out, place, words);
}

#[track_caller]
fn check_dynamic_stops(source: &str, out: &str, place: &str, words: &[&str]) {
    stops(ran_dynamic(source), source, out, place, words);
}

#[track_caller]
fn stops(ran: Ran, source: &str, out: &str, place: &str, words: &[&str]) {
    let (code, message) = ran.stop.unwrap_or_else(|| panic!("{source}\n{}", ran.out));
    let got = (ran.out.as_str(), code.as_str());
    assert_eq!(got, (out, place), "{source}\n{message}");
    for word in words {
        assert!(message.contains(word), "{source}\n{message}");
    }
}

fn calc(code: &str) -> String {
    format!("{CALC}{code}\n")
}

fn shop(code: &str) -> String {
    format!("{CALC}{SHOP}{code}\n")
}

const DIVISION: &str = "10 / n";
const DOWN: &[&str] = &["ActorDown: Calc is down: division by zero"];

// `rescue` around the call

#[test]
fn rescue_in_line() {
    check(&calc("x = calc.div(0) rescue -1\nputs x"), "-1\n");
}

#[test]
fn rescue_by_name() {
    let code = "begin\n  calc.div(0)\nrescue e : ActorDown\n  puts e.message\nend\n\
                begin\n  calc.div(0)\nrescue e : ActorError\n  puts e.message\nend\n\
                begin\n  calc.div(0)\nrescue e : Error\n  puts e.message\nend";
    check(&calc(code), &"Calc is down: division by zero\n".repeat(3));
}

/// It goes up like the first time: to a `rescue` above, or it stops the one who waits.
#[test]
fn raise_again() {
    let half = "def half(calc : Calc) : Int\n  calc.div(0)\nrescue e : ActorDown\n  puts \"half\"\n  \
                raise e\nend\n";
    let caught = "begin\n  half(calc)\nrescue ActorDown\n  puts \"caught\"\nend";
    check(&format!("{CALC}{half}{caught}"), "half\ncaught\n");
    let source = format!("{CALC}{half}half(calc)");
    check_stops(
        &source,
        "half\n",
        "10 / n",
        &["ActorDown", "division by zero"],
    );
}

#[test]
fn rescue_of_another_error() {
    let source = "error NotFound\nend\nactor A\n  def get(n : Int) : Int raises NotFound\n    \
                  raise NotFound if n == 1\n    10 / n\n  end\nend\na = A.spawn\nbegin\n  \
                  a.get(0)\nrescue NotFound\n  puts 1\nend";
    check_stops(
        source,
        "",
        DIVISION,
        &["ActorDown: A is down: division by zero"],
    );
    // The other `rescue` that is farther gets it.
    let source = source.replace("begin", "begin\n begin") + "\nrescue ActorDown\n  puts 2\nend";
    check(&source, "2\n");
}

#[test]
fn block_is_a_part_of_the_function() {
    let code = "begin\n  [0, 5].each { |n| puts calc.div(n) }\nrescue ActorDown\n  puts 1\nend";
    check(&calc(code), "1\n");
    let twice = "def twice(&block : (Int) -> Int) : Int\n  block.call(1) + block.call(0)\nend\n\
                 x = twice { |n| calc.div(n) } rescue 7\nputs x";
    check(&calc(twice), "7\n");
}

#[test]
fn call_inside_a_lambda() {
    let code = "f = ->() { calc.div(0) }\nbegin\n  puts f.call\nrescue Error\n  puts 1\nend";
    check(&calc(code), "1\n");
}

#[test]
fn call_inside_another_function() {
    let source = "def half(calc : Calc) : Int\n  calc.div(0)\nend\nbegin\n  puts half(calc)\n\
                  rescue ActorDown\n  puts 1\nend";
    check(&calc(source), "1\n");
    // Without `rescue` it goes through both.
    let source = "def half(calc : Calc) : Int\n  calc.div(0)\nend\nputs half(calc)";
    check_stops(&calc(source), "", DIVISION, DOWN);
}

#[test]
fn another_actor_was_waiting() {
    let ran = ran(&shop(
        "x = shop.total rescue 0\nputs x, shop.sold, calc.total",
    ));
    assert_eq!((ran.out.as_str(), ran.stop), ("0\n0\n0\n", None));
    assert_eq!(ran.log.matches("actor down").count(), 2);
}

#[test]
fn implicit_call() {
    let source = "actor A\n  n : Int = 0\n  def to_s : String\n    \"#{10 / n}\"\n  end\nend\n\
                  a = A.spawn\ntext = \"#{a}\" rescue \"none\"\nputs text\n";
    check(source, "none\n");
    let source = format!("{source}text = \"#{{[a]}}\" rescue \"none\"\nputs text");
    check(&source, "none\nnone\n");
}

#[test]
fn own_operators() {
    let source = "actor A\n  n : Int = 0\n  def ==(other : A) : Bool\n    10 / n == 1\n  end\n  \
                  def hash : Int\n    10 / n\n  end\n  def [](i : Int) : Int\n    10 / i\n  end\n\
                  end\na = A.spawn\nb = A.spawn\nputs ((a == b) rescue true)\n\
                  puts (a.hash rescue 2)\nputs (a[0] rescue 3)";
    check(source, "true\n2\n3\n");
}

// What is not a fall

#[test]
fn argument() {
    let code = "begin\n  calc.div(1 / 0)\nrescue ActorDown\n  puts 1\n\
                rescue ZeroDivisionError\n  puts 2\nend";
    let ran = ran(&calc(code));
    assert_eq!((ran.out.as_str(), ran.log.as_str()), ("2\n", ""));
}

#[test]
fn requires_of_the_message() {
    let source = "actor Account\n  def withdraw(sum : Int) : Int\n    requires sum > 0\n    sum\n  \
                  end\nend\nacc = Account.spawn\nbegin\n  acc.withdraw(-1)\nrescue ActorDown\n  puts 1\n\
                  rescue RequiresError\n  puts 2\nend";
    let ran = ran(source);
    assert_eq!((ran.out.as_str(), ran.log.as_str()), ("2\n", ""));
}

#[test]
fn own_method() {
    let source = "actor A\n  def div(n : Int) : Int\n    10 / n\n  end\n  def go : Int\n    \
                  me = self\n    me.div(0) rescue 0\n  end\nend\nputs A.spawn.go";
    let ran = ran(source);
    assert_eq!((ran.out.as_str(), ran.log.as_str()), ("0\n", ""));
}

#[test]
fn lambda_in_a_message() {
    let source = "actor A\n  def go(f)\n    1\n  end\nend\nputs (A.spawn.go(->() { 1 }) rescue 0)";
    let ran = ran_dynamic(source);
    assert_eq!((ran.out.as_str(), ran.log.as_str()), ("0\n", ""));
    let ran = ran_dynamic(&source.replace("rescue 0", ""));
    let (_, message) = ran.stop.unwrap();
    assert!(message.starts_with("TypeError: "), "{message}");
}

#[test]
fn circle() {
    let source = "actor A\n  writer : Int = 0\n  def one : Int\n    1\n  end\n  \
                  def go(b : B) : Int\n    b.go(self) rescue 0\n  end\nend\n\
                  actor B\n  def go(a : A) : Int\n    a.one\n  rescue ActorDown\n    1\n  end\nend\n\
                  puts A.spawn.go(B.spawn)";
    let gone = ran(source);
    assert_eq!((gone.out.as_str(), gone.stop), ("0\n", None));
    assert!(gone.log.contains("name=\"B\"") && !gone.log.contains("name=\"A\""));
    // It has its own name, so `B` does not have to fall.
    let ran = ran(&source.replace("rescue ActorDown", "rescue DeadlockError"));
    assert_eq!((ran.out.as_str(), ran.log.as_str()), ("1\n", ""));
}

// `raises`

const HALF: &str = "def half(calc : Calc) : Int raises ActorDown\n  calc.div(0)\nend\n";

#[test]
fn through_a_function() {
    check(
        &calc(&format!("{HALF}x = half(calc) rescue 7\nputs x")),
        "7\n",
    );
}

#[test]
fn through_a_lambda() {
    let code = "def run(f : () -> Int raises ActorDown) : Int\n  f.call rescue 7\nend\n\
                puts run(->() { calc.div(0) })";
    check(&calc(code), "7\n");
}

#[test]
fn through_a_method_of_an_actor() {
    let source = "actor Desk\n  calc : Calc\n  n : Int = 1\n  \
                  def total : Int raises ActorDown\n    self.n = 5\n    calc.div(0)\n  end\n  \
                  def n : Int\n    n\n  end\nend\ndesk = Desk.spawn(calc:)\n\
                  x = desk.total rescue 0\nputs x, desk.n";
    let ran = ran(&calc(source));
    assert_eq!((ran.out.as_str(), ran.stop), ("0\n5\n", None));
    assert_eq!(ran.log.matches("actor down").count(), 1);
}

#[test]
fn nobody_caught_it() {
    let source = calc(&format!("{HALF}puts half(calc)"));
    let program = lower(&parse(&source).unwrap()).checked().unwrap();
    let env = Env {
        settings: &dzyga_interp::Settings::default(),
        sources: &Sources::one("a.dzg", &source),
        args: Vec::new(),
        input: &mut io::empty(),
        out: &mut io::sink(),
        errors: &mut io::sink(),
    };
    match run_at(&program, env, None, None) {
        Err(Stop::Raised(e)) => {
            assert_eq!(&source[e.span.start..e.span.end], DIVISION);
            assert!(e.message.contains("ActorDown"), "{}", e.message);
            let text = "Calc is down: division by zero";
            assert!(e.message.contains(text), "{}", e.message);
        }
        stop => panic!("{stop:?}"),
    }
}

// The error

#[test]
fn text_names_the_called_actor() {
    let code = "begin\n  shop.total\nrescue e : ActorDown\n  puts e.message\nend";
    check(&shop(code), "Shop is down: division by zero\n");
}

#[test]
fn own_error_with_this_name() {
    // It is not the one that actors give, and `rescue Error` still gets that one.
    let code = "begin\n  calc.div(0)\nrescue e : Error\n  puts e.message\nend";
    let source = calc(&format!(
        "error ActorDown\n  message : String = \"own\"\nend\n{code}"
    ));
    check(&source, "Calc is down: division by zero\n");
}

// Starting again

#[test]
fn first_state() {
    let source = "actor Account\n  balance : Int\n  def take(n : Int) : Int\n    \
                  self.balance -= n\n    100 / balance\n  end\n  def total : Int\n    balance\n  \
                  end\nend\nacc = Account.spawn(balance: 100)\nacc.take(80)\nputs acc.total\n\
                  acc.take(20) rescue 0\nputs acc.total";
    check(source, "20\n100\n");
}

#[test]
fn argument_was_changed() {
    let source = "actor A\n  items : Array(Int)\n  def add(n : Int) : Int\n    items << n\n    \
                  10 / (n - 2)\n  end\n  def items : Array(Int)\n    items\n  end\nend\n\
                  items = [1]\na = A.spawn(items:)\nitems << 9\n(1..2).each { |i| a.add(2) rescue 0 }\n\
                  puts a.items";
    check(source, "[1]\n");
}

#[test]
fn default_and_lazy_are_computed_again() {
    let source = "def note(n : Int) : Int\n  puts \"note #{n}\"\n  n\nend\nactor A\n  \
                  a : Int = note(1)\n  lazy b : Int = note(2)\n  def go(n : Int) : Int\n    \
                  b + 10 / n\n  end\nend\na = A.spawn\na.go(5)\na.go(0) rescue 0\nputs a.go(5)";
    check(source, "note 1\nnote 2\nnote 1\nnote 2\n4\n");
}

#[test]
fn reference_is_the_same() {
    let code = "names = {calc => \"it\"}\nhash = calc.hash\nsame = calc\ncalc.div(0) rescue 0\n\
                puts names[calc], calc.hash == hash, same == calc\nputs (shop.total rescue -1)\n\
                puts calc.div(5)";
    check(&shop(code), "it\ntrue\ntrue\n-1\n2\n");
}

const LOUD: &str = "actor Loud
  def on_start
    puts \"start\"
  end
  def div(n : Int) : Int
    10 / n
  end
end
loud = Loud.spawn
";

#[test]
fn order() {
    let code = "begin\n  begin\n    loud.div(0)\n  finally\n    puts \"finally\"\n  end\n\
                rescue Error\n  puts \"rescue\"\nend";
    check(&format!("{LOUD}{code}"), "start\nfinally\nstart\nrescue\n");
}

#[test]
fn finally_cancels_the_error() {
    let code = "def go(loud : Loud) : Int raises ActorDown\n  begin\n    loud.div(0)\n  \
                finally\n    return 5\n  end\nend\nputs go(loud)";
    check(&format!("{LOUD}{code}"), "start\nstart\n5\n");
}

#[test]
fn error_in_finally_replaces_the_fall() {
    let code = "error Other\nend\nbegin\n  begin\n    loud.div(0)\n  finally\n    \
                raise Other\n  end\nrescue Other\n  puts \"other\"\nrescue ActorDown\n  \
                puts \"down\"\nend\nputs loud.div(5)";
    check(&format!("{LOUD}{code}"), "start\nstart\nother\n2\n");
}

#[test]
fn stays_down_until_it_is_caught() {
    let code = "begin\n  calc.div(0)\nfinally\n  puts (calc.total rescue 0)\n  \
                puts (calc.total rescue 0)\nend";
    let ran = ran(&calc(code));
    assert_eq!(ran.out, "0\n0\n");
    assert_eq!(ran.stop.unwrap().0, DIVISION);
    assert_eq!(ran.log.matches("actor down").count(), 1);
}

#[test]
fn call_of_a_fallen_actor_is_its_first_panic() {
    let code = "begin\n  calc.div(0)\nfinally\n  begin\n    calc.total\n  \
                rescue e : ActorDown\n    puts e.message\n  end\nend";
    let source = calc(code);
    check_stops(&source, "Calc is down: division by zero\n", DIVISION, DOWN);
}

// `on_start`

#[test]
fn on_start_at_spawn() {
    let source = "actor A\n  n : Int = 0\n  def on_start\n    self.n = 7\n  end\n  \
                  def total : Int\n    n\n  end\nend\nputs A.spawn.total";
    check(source, "7\n");
}

#[test]
fn invariant_is_checked_after_on_start() {
    let source = "actor A\n  invariant n > 0\n  n : Int = 0\n  def on_start\n    self.n = 7\n  \
                  end\n  def total : Int\n    n\n  end\nend\nputs A.spawn.total";
    check(source, "7\n");
    let source = source.replace("self.n = 7", "self.n = -7");
    check_stops(&source, "", "A.spawn", &["contract of `A` is broken"]);
}

#[test]
fn error_in_on_start() {
    let source = "error NotFound\nend\ndef load(n : Int) : Int raises NotFound\n  \
                  raise NotFound if n == 1\n  n\nend\nactor A\n  def on_start\n    load(1)\n  \
                  end\nend\nA.spawn";
    let ran = ran(source);
    let (_, message) = ran.stop.unwrap();
    assert!(message.starts_with("ActorDown: A is down: "), "{message}");
    assert!(message.contains("NotFound"), "{message}");
}

#[test]
fn call_of_on_start_from_a_dynamic_file() {
    let own = "actor A\n  def on_start\n  end\n  def go\n    on_start\n  end\nend\n";
    let words = &["`on_start`", "the language calls it"];
    check_dynamic_stops(
        &format!("{own}a = A.spawn\na.on_start"),
        "",
        "a.on_start",
        words,
    );
    check_dynamic_stops(&format!("{own}a = A.spawn\na.go"), "", "on_start", words);
}

#[test]
fn on_start_and_on_stop_of_a_class() {
    let source = "class A\n  def on_start(n : Int) : Int\n    n + 1\n  end\n  def on_stop : Int\n    \
                  5\n  end\nend\nputs A.new.on_start(1), A.new.on_stop";
    check(source, "2\n5\n");
}

#[test]
fn self_in_on_start() {
    let source = "actor Hub\n  def add(one : One) : Int\n    one.n\n  end\nend\nactor One\n  \
                  hub : Hub\n  def on_start\n    hub.add(self)\n  end\n  def n : Int\n    1\n  end\n\
                  end\nOne.spawn(hub: Hub.spawn)";
    check_stops(source, "", "one.n", &["busy"]);
}

// It has not started

const BAD: &str = "actor Bad
  def on_start
    puts \"start\"
    puts 1 / 0
  end
end
";

#[test]
fn failed_start_is_caught() {
    check(
        &format!("{BAD}a = Bad.spawn rescue nil\nputs a == nil"),
        "start\ntrue\n",
    );
}

#[test]
fn failed_start_is_not_caught() {
    check_stops(
        &format!("{BAD}Bad.spawn"),
        "start\n",
        "1 / 0",
        &["ActorDown: Bad is down: "],
    );
}

#[test]
fn failed_values_and_invariant() {
    let source = "def zero : Int\n  0\nend\nactor A\n  n : Int = 10 / zero\nend\n\
                  a = A.spawn rescue nil\nputs a == nil";
    check(source, "true\n");
    let source = "actor A\n  invariant n > 0\n  n : Int = 0\nend\nbegin\n  A.spawn\n\
                  rescue e : ActorDown\n  puts e.message\nend";
    check(
        source,
        "A is down: contract of `A` is broken: `invariant n > 0`\n",
    );
}

#[test]
fn reference_from_a_failed_start() {
    let source = "actor Hub\n  one : One? = nil\n  def add(value : One)\n    self.one = value\n  \
                  end\n  def ask : Int\n    found = one\n    return 0 if found == nil\n    \
                  found.n\n  end\nend\nactor One\n  hub : Hub\n  def on_start\n    \
                  hub.add(self)\n    puts 1 / 0\n  end\n  def n : Int\n    1\n  end\nend\n\
                  hub = Hub.spawn\none = One.spawn(hub:) rescue nil\nhub.ask";
    check_stops(source, "", "found.n", &["One has stopped"]);
}

// The owner

/// `Shop` owns a `Cart` and gives it out.
const CART: &str = "actor Cart
  n : Int = 1
  def fail : Int
    10 / (n - 1)
  end
  def n : Int
    n
  end
end
actor Shop
  cart : Cart? = nil
  def on_start
    puts \"start\"
    self.cart = Cart.spawn
  end
  def cart : Cart
    cart ?? panic(\"none\")
  end
  def fail : Int
    [1][7]
  end
  def wait : Int
    (cart ?? panic(\"none\")).fail
  end
  def run : Int
    (1..4).each { |i| (cart ?? panic(\"none\")).fail rescue 0 }
    1
  end
end
shop = Shop.spawn
";

fn cart(code: &str) -> String {
    format!("{CART}{code}\n")
}

#[test]
fn owner_has_fallen() {
    let code = "old = shop.cart\nshop.fail rescue 0\nputs old == shop.cart, shop.cart.n\n\
                begin\n  old.n\nrescue e : ActorDown\n  puts e.message\nend\nold.n";
    check_stops(
        &cart(code),
        "start\nstart\nfalse\n1\nCart has stopped\n",
        "old.n",
        &["ActorDown: Cart has stopped"],
    );
}

#[test]
fn owner_was_waiting() {
    let source = "actor Cart\n  def on_start\n    puts \"cart\"\n  end\n  def fail : Int\n    \
                  10 / 0\n  end\nend\nactor Shop\n  cart : Cart? = nil\n  def open : Cart\n    \
                  self.cart = Cart.spawn\n    cart ?? panic(\"none\")\n  end\n  def wait : Int\n    (cart ?? panic(\"none\")).fail\n  \
                  end\n  def is_empty : Bool\n    cart == nil\n  end\nend\nshop = Shop.spawn\n\
                  old = shop.open\nputs (shop.wait rescue 0)\nputs shop.is_empty\n\
                  puts (old.fail rescue 5)";
    let ran = ran(source);
    assert_eq!((ran.out.as_str(), ran.stop), ("cart\n0\ntrue\n5\n", None));
    // The last call is not a new fall.
    assert_eq!(ran.log.matches("actor down").count(), 2);
}

#[test]
fn actor_of_somebody_else() {
    let code = "calc.div(5)\nshop.sell\nputs (shop.total rescue 0)\nputs calc.total, shop.sold";
    check(&shop(code), "0\n0\n0\n");
}

#[test]
fn owners_of_owners() {
    let source = "actor Leaf\n  def n : Int\n    1\n  end\nend\ndef make : Leaf\n  Leaf.spawn\n\
                  end\nactor Middle\n  leaf : Leaf = make\n  def leaf : Leaf\n    leaf\n  end\nend\n\
                  actor Top\n  def make : Middle\n    f = ->() { Middle.spawn }\n    f.call\n  \
                  end\n  def fail : Int\n    1 / 0\n  end\nend\ntop = Top.spawn\n\
                  leaf = top.make.leaf\nputs leaf.n\ntop.fail rescue 0\nleaf.n";
    check_stops(source, "1\n", "leaf.n", &["Leaf has stopped"]);
}

#[test]
fn many_actors_of_one_owner() {
    let source = "actor Leaf\nend\nactor Top\n  def go : Int\n    (1..10000).each { |i| Leaf.spawn }\n    \
                  1\n  end\nend\nputs Top.spawn.go";
    check(source, "1\n");
}

#[test]
fn long_chain_of_owners() {
    let source = "actor Node\n  child : Node? = nil\n  def grow : Node\n    self.child = Node.spawn\n    \
                  child ?? panic(\"none\")\n  end\n  def fail : Int\n    1 / 0\n  end\nend\nfirst = Node.spawn\n\
                  last = first\n(1..50000).each { |i| last = last.grow }\nfirst.fail rescue 0\n\
                  last.fail rescue 0\nputs 1";
    check(source, "1\n");
}

// The limit

#[test]
fn owner_is_the_program() {
    let code = "(1..4).each { |i| puts (calc.div(0) rescue 0) }";
    let words = &["Calc", "4 times in 5 seconds", "division by zero"];
    check_stops(&calc(code), "0\n0\n0\n", DIVISION, words);
}

/// Each `gets` takes this time.
struct Pause<'a> {
    now: &'a Cell<Duration>,
    time: Duration,
}

impl io::Read for Pause<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.now.set(self.now.get() + self.time);
        buffer[0] = b'\n';
        Ok(1)
    }
}

#[test]
fn falls_far_from_each_other() {
    // Three falls at once, then the rest after a pause.
    let source =
        calc("(1..5).each { |i|\n  (gets rescue nil) if i == 4\n  puts (calc.div(0) rescue 0)\n}");
    let program = lower(&parse(&source).unwrap()).checked().unwrap();
    let after = |millis| {
        let now = Cell::new(Duration::ZERO);
        let mut input = Pause {
            now: &now,
            time: Duration::from_millis(millis),
        };
        run_with_input(&program, &source, &|| now.get(), &mut input)
    };
    let ran = after(5001);
    assert_eq!((ran.out.as_str(), ran.stop), ("0\n0\n0\n0\n0\n", None));
    assert_eq!(after(5000).out, "0\n0\n0\n");
}

#[test]
fn owner_is_an_actor() {
    let ran = ran(&cart("puts (shop.run rescue -1)\nputs shop.cart.n"));
    assert_eq!(
        (ran.out.as_str(), ran.stop),
        ("start\nstart\n-1\n1\n", None)
    );
    assert_eq!(ran.log.matches("name=\"Cart\"").count(), 4);
    assert_eq!(ran.log.matches("name=\"Shop\"").count(), 1);
    assert!(
        ran.log
            .lines()
            .last()
            .unwrap()
            .contains("4 times in 5 seconds")
    );
}

#[test]
fn owner_is_not_waiting() {
    let code = "cart = shop.cart\n(1..4).each { |i| puts (cart.fail rescue 0) }\n\
                begin\n  cart.n\nrescue e : ActorDown\n  puts e.message\nend\nputs shop.cart.n";
    check(
        &cart(code),
        "start\n0\n0\n0\nstart\n0\nCart has stopped\n1\n",
    );
}

#[test]
fn on_start_falls_each_time() {
    let source = "actor Hub\n  n : Int = 0\n  def next : Int\n    self.n += 1\n    n\n  end\nend\n\
                  actor A\n  hub : Hub\n  def on_start\n    n = hub.next\n    puts n\n    \
                  puts 10 / 0 if n > 1\n  end\n  def fail : Int\n    [1][7]\n  end\nend\n\
                  a = A.spawn(hub: Hub.spawn)\na.fail rescue 0\nputs \"no\"";
    // The first start and three more.
    let words = &["`A`", "4 times in 5 seconds"];
    check_stops(source, "1\n2\n3\n4\n", "10 / 0", words);
}

#[test]
fn each_has_its_own_count() {
    let code = "other = Calc.spawn\n(1..2).each { |i| calc.div(0) rescue 0 }\n\
                (1..2).each { |i| other.div(0) rescue 0 }\nputs calc.div(5), other.div(5)";
    check(&calc(code), "2\n2\n");
}

/// The report of the only file: what each part has printed as an error.
fn failures(source: &str) -> (Vec<Vec<String>>, String) {
    let sources = Sources::one("a_test.dzg", source);
    let program = lower_tests(&parse(source).unwrap()).checked();
    let program = program.unwrap();
    let mut log = Vec::new();
    let mut found = Vec::new();
    for test in 0..program.tests.len() {
        let failed = RefCell::new(Vec::new());
        let env = TestEnv {
            settings: &dzyga_interp::Settings::default(),
            sources: &sources,
            out: &mut io::sink(),
            errors: &mut log,
            sequences: &mut Sequences::default(),
            failed: &mut |error| {
                failed.borrow_mut().push(format!("{error:?}"));
                Ok(())
            },
        };
        run_test(&program, test, env).unwrap();
        found.push(failed.into_inner());
    }
    (found, String::from_utf8(log).unwrap())
}

#[test]
fn limit_in_a_test() {
    let tests = "test \"a\" do\n  calc = Calc.spawn\n  (1..4).each { |i| calc.div(0) rescue 0 }\nend\n\
                 test \"b\" do\n  assert Calc.spawn.div(5) == 2\nend\n";
    let actor = CALC.strip_suffix("calc = Calc.spawn\n").unwrap();
    let (found, log) = failures(&format!("{actor}{tests}"));
    let [first, second] = &found[..] else {
        panic!("{found:?}");
    };
    assert!(first.len() == 1 && first[0].contains("4 times in 5 seconds"));
    assert!(second.is_empty(), "{second:?}");
    assert_eq!(log.matches("actor down").count(), 4);
}

// The log

const RECORD: &str =
    "[error] actor down name=\"Calc\" error=\"division by zero\" at=\"a.dzg:5:5\"\n";

#[test]
fn record_of_a_caught_fall() {
    let ran = ran(&calc("calc.div(0) rescue 0"));
    assert_eq!((ran.log.as_str(), ran.stop), (RECORD, None));
}

#[test]
fn records_of_a_chain() {
    let ran = ran(&shop("shop.total rescue 0"));
    let second = RECORD.replace("Calc", "Shop");
    assert_eq!(ran.log, format!("{RECORD}{second}"));
}

#[test]
fn record_of_an_uncaught_fall() {
    let ran = ran(&calc("calc.div(0)"));
    assert_eq!(ran.log, RECORD);
    assert_eq!(ran.stop.unwrap().0, DIVISION);
}

#[test]
fn record_goes_before_finally() {
    let code = "begin\n  calc.div(0)\nfinally\n  Log.info(\"finally\")\nend";
    assert_eq!(ran(&calc(code)).log, format!("{RECORD}[info] finally\n"));
}

#[test]
fn own_log_changes_nothing() {
    let code = "class Log\n  def self.error(text : String)\n    puts text\n  end\nend\n\
                calc.div(0) rescue 0";
    let ran = ran(&calc(code));
    assert_eq!((ran.log.as_str(), ran.out.as_str()), (RECORD, ""));
}

// Contracts

#[test]
fn error_from_a_message_that_breaks_an_invariant() {
    let source = "error Bad\nend\nactor A\n  invariant n > 0\n  n : Int = 1\n  \
                  def go raises Bad\n    self.n = -1\n    raise Bad\n  end\nend\na = A.spawn\n\
                  begin\n  a.go\nrescue Bad\n  puts 1\nend";
    check_stops(
        source,
        "",
        "invariant n > 0",
        &["contract of `A` is broken after"],
    );
    let source = source.replace("rescue Bad\n  puts 1", "rescue e : Error\n  puts e.message");
    let ran = ran(&source);
    assert!(
        ran.out.starts_with("A is down: contract of `A`"),
        "{}",
        ran.out
    );
}

// `assert_raises`

#[test]
fn assert_raises_gets_the_fall() {
    let actor = CALC.strip_suffix("calc = Calc.spawn\n").unwrap();
    let test = "error NotFound\nend\ntest \"a\" do\n  calc = Calc.spawn\n  \
                e = assert_raises(ActorDown) { calc.div(0) }\n  \
                assert e.message.include?(\"division by zero\")\nend\n";
    let (found, _) = failures(&format!("{actor}{test}"));
    assert_eq!(found, [Vec::<String>::new()]);
    let source = "error NotFound\nend\nactor A\n  def go(n : Int) : Int raises NotFound\n    \
                  raise NotFound if n == 1\n    10 / n\n  end\nend\ntest \"a\" do\n  \
                  a = A.spawn\n  assert_raises(NotFound) { a.go(0) }\nend\n";
    let (found, _) = failures(source);
    let [failed] = &found[..] else {
        panic!("{found:?}");
    };
    assert!(
        failed.len() == 1 && failed[0].contains("ActorDown: A is down: division by zero"),
        "{failed:?}"
    );
}

// Depth

#[test]
fn deep_recursion_in_an_actor() {
    let source = "actor A\n  def go(n : Int) : Int\n    go(n + 1)\n  end\n  def one : Int\n    1\n  \
                  end\nend\na = A.spawn\nputs (a.go(0) rescue 0)\nputs a.one";
    check(source, "0\n1\n");
}

/// `owner` has a value from `spawn`, and the field before it does not.
#[test]
fn values_from_spawn_after_a_default() {
    let source = "actor Account
  limit : Int = 5
  owner : String = \"nobody\"
  def div(n : Int) : Int
    limit / n
  end
  def about : String
    \"#{owner} #{limit}\"
  end
end
a = Account.spawn(owner: \"Anya\")
puts (a.div(0) rescue -1)
puts a.about
";
    check(source, "-1\nAnya 5\n");
}
