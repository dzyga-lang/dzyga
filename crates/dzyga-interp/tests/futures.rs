//! The queue of an actor: `async`, `Future` and `await`.

use std::time::Duration;

use dzyga_interp::{Env, Sequences, Stop, TestEnv, run_at, run_test};
use dzyga_ir::{Program, lower, lower_tests};
use dzyga_syntax::{Sources, parse};

mod common;

use common::dynamic;

const ACTORS: &str = "error NotEnoughMoney
  need : Int
end
actor Account
  balance : Int = 10
  def withdraw(sum : Int) : Int raises NotEnoughMoney
    requires sum > 0
    raise NotEnoughMoney.new(need: sum - balance) if sum > balance
    self.balance -= sum
    balance
  end
  def balance : Int
    balance
  end
  def find(id : Int) : Int?
    id if id > 0
  end
  def say(n : Int)
    puts n
  end
end
actor Calc
  def on_start
    puts \"start\"
  end
  def div(n : Int) : Int
    10 / n
  end
end
actor List
  items : Array(Int) = []
  def add(n : Int) : Int
    items << n
    items.size
  end
  def add_all(all : Array(Int))
    all.each { |n| items << n }
  end
  def items : Array(Int)
    items
  end
end
acc = Account.spawn
calc = Calc.spawn
list = List.spawn
";

struct Ran {
    out: String,
    log: String,
    /// The code under the mark and the text.
    stop: Option<(String, String)>,
}

fn run_program(program: &Program, source: &str, input: &str) -> Ran {
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    let env = Env {
        sources: &Sources::one("a.dzg", source),
        args: Vec::new(),
        settings: &dzyga_interp::Settings::default(),
        input: &mut input.as_bytes(),
        out: &mut out,
        errors: &mut errors,
    };
    let stop = run_at(program, env, None, Some(&|| Duration::ZERO)).err();
    let stop = stop.map(|stop| match stop {
        Stop::Panic(e) | Stop::Raised(e) => {
            (source[e.span.start..e.span.end].to_string(), e.message)
        }
        Stop::Exit { code, .. } => (format!("exit {code}"), String::new()),
        stop => panic!("{source}\n{stop:?}"),
    });
    Ran {
        out: String::from_utf8(out).unwrap(),
        log: String::from_utf8(errors).unwrap(),
        stop,
    }
}

#[track_caller]
fn ran(source: &str, input: &str) -> Ran {
    let lowered = lower(&parse(source).unwrap());
    let program = match lowered.checked() {
        Ok(program) => program,
        Err(errors) => panic!("{}", errors[0].render(&Sources::one("a.dzg", source))),
    };
    run_program(&program, source, input)
}

/// This code after the actors reaches the end and prints this after `start`.
#[track_caller]
fn check(code: &str, out: &str) {
    check_log(code, out, &[]);
}

/// The same, and the log has these records without their places.
#[track_caller]
fn check_log(code: &str, out: &str, log: &[&str]) {
    let source = format!("{ACTORS}{code}\n");
    let ran = ran(&source, "");
    let out = format!("start\n{out}");
    assert_eq!((ran.out, ran.stop), (out, None), "{code}\n{}", ran.log);
    let lines = ran.log.lines().map(|line| line.split(" at=").next());
    let lines: Vec<&str> = lines.map(Option::unwrap).collect();
    assert_eq!(lines, log, "{code}");
}

/// The code prints this and stops at `place`, the text has these words.
#[track_caller]
fn check_stops(code: &str, out: &str, place: &str, words: &[&str]) {
    let source = format!("{ACTORS}{code}\n");
    let ran = ran(&source, "");
    stops(ran, code, &format!("start\n{out}"), place, words);
}

#[track_caller]
fn stops(ran: Ran, code: &str, out: &str, place: &str, words: &[&str]) {
    let (at, message) = ran.stop.unwrap_or_else(|| panic!("{code}\n{}", ran.out));
    assert_eq!((&*ran.out, &*at), (out, place), "{code}\n{message}");
    for word in words {
        assert!(message.contains(word), "{code}\n{message}");
    }
}

const DOWN: &str = "[error] actor down name=\"Calc\" error=\"division by zero\"";

// `async`

#[test]
fn messages_keep_their_order() {
    check(
        "list.async.add(1)\nlist.async.add(2)\nputs list.items",
        "[1, 2]\n",
    );
}

#[test]
fn the_sender_does_not_wait() {
    check(
        "f = acc.async.say(5)\nputs \"sent\"\nf.await\nputs \"end\"",
        "sent\n5\nend\n",
    );
}

#[test]
fn arguments_are_copied_when_sent() {
    let code = "items = [1]\nlist.async.add_all(items)\nitems << 2\nputs list.items";
    check(code, "[1]\n");
}

#[test]
fn to_itself() {
    let code = "actor A
  def go
    self.async.step
    puts \"go\"
  end
  private def step
    puts \"step\"
  end
end
A.spawn.go
puts \"end\"";
    check(code, "go\nend\nstep\n");
}

#[test]
fn arguments_with_default_values() {
    let code = "actor A
  step : Int = 3
  def add(a : Int, b : Int = step, *rest : Int) : Int
    a + b + rest.sum
  end
end
a = A.spawn
puts a.async.add(1).await
puts a.async.add(b: 5, a: 1).await
puts a.async.add(*[1, 2, 3]).await";
    check(code, "4\n6\n6\n");
}

#[test]
fn dynamic_file() {
    let source = "actor A\n  n : Int = 0\n  def add(x) : Int\n    self.n += x\n    n\n  end\nend\na = A.spawn\n\
                  f = a.async.add(2)\nputs f, f.await, a.async.send(:add, 3).await\n";
    let ran = run_program(&dynamic(source), source, "");
    assert_eq!((&*ran.out, ran.stop), ("<future>\n2\n5\n", None));
}

/// What an ordinary file sees before the run.
#[test]
fn names_with_a_bang() {
    let source = "actor A\n  def find : Int?\n    nil\n  end\n  def add!(n : Int) : Int\n    n + 1\n  \
                  end\nend\na = A.spawn\n";
    assert_eq!(
        ran(&format!("{source}puts a.async.add!(1).await"), "").out,
        "2\n"
    );
    for (code, name) in [("a.async.find!", "find"), ("a.async.find.await!", "await")] {
        let text = format!("{source}puts {code}");
        let errors = lower(&parse(&text).unwrap()).checked().err().unwrap();
        let [error] = &errors[..] else {
            panic!("{errors:?}");
        };
        assert_eq!(&text[error.span.start..error.span.end], code);
        let words = format!("write `{name} ?? raise ...");
        assert!(error.message.contains(&words), "{error:?}");
    }
}

#[test]
fn wrong_calls_in_a_dynamic_file() {
    let start = "actor A\n  def add(x)\n    x\n  end\nend\na = A.spawn\n";
    let cases: &[(&str, &str, &str)] = &[
        ("a.async.nope", "a.async.nope", "has no method `nope`"),
        ("a.async.add!(1)", "a.async.add!(1)", "`add!`"),
        ("a.async.async", "a.async.async", "acc.async.name(...)"),
        ("a.async(1)", "a.async(1)", "`async`"),
        ("a.async.to_s", "a.async.to_s", "not supported yet"),
        ("a.async.add(1).size", "a.async.add(1).size", "`size`"),
        (
            "a.async.add(1).await(2)",
            "a.async.add(1).await(2)",
            "`await`",
        ),
        (
            "x = {a.async.add(1) => 1}",
            "{a.async.add(1) => 1}",
            "`Future`",
        ),
    ];
    for (code, place, word) in cases {
        let source = format!("{start}{code}\n");
        let ran = run_program(&dynamic(&source), &source, "");
        stops(ran, &source, "", place, &["Error: ", word]);
    }
}

#[test]
fn single_actor() {
    let code = "single actor Metrics\n  total : Int = 0\n  def add(n : Int) : Int\n    \
                self.total += n\n  end\nend\nMetrics.async.add(1)\n\
                puts Metrics.async.add(2).await\nputs Metrics.add(3)";
    check(code, "3\n6\n");
}

// `await`

#[test]
fn two_answers() {
    let code = "a = acc.async.withdraw(1)\nb = list.async.add(7)\nputs b.await\nputs a.await";
    check(code, "1\n9\n");
}

#[test]
fn the_same_answer_again() {
    let code = "f = list.async.add(1)\nputs f.await, f.await, list.items.size";
    check(code, "1\n1\n1\n");
}

/// Each `await` gives a copy.
#[test]
fn the_answer_is_a_copy() {
    let code = "list.add(1)\nf = list.async.items\nx = f.await\nx << 5\nputs f.await, list.items";
    check(code, "[1]\n[1]\n");
}

#[test]
fn error_of_the_program() {
    let code = "f = acc.async.withdraw(50)\nputs \"sent\"\nbegin\n  f.await\n\
                rescue e : NotEnoughMoney\n  puts e.need\nend\nputs acc.balance";
    check(code, "sent\n40\n10\n");
}

#[test]
fn error_that_nobody_catches() {
    let code = "f = acc.async.withdraw(50)\nputs f.await";
    check_stops(
        code,
        "",
        "raise NotEnoughMoney.new(need: sum - balance)",
        &["NotEnoughMoney"],
    );
}

#[test]
fn broken_requires() {
    let code = "f = acc.async.withdraw(-1)\nputs \"sent\"\nputs f.await";
    let words = &["RequiresError: ", "sum > 0"];
    check_stops(code, "sent\n", "acc.async.withdraw(-1)", words);
    // It is not a fall of the actor.
    let code = "f = acc.async.withdraw(-1)\nbegin\n  f.await\nrescue ActorDown\n  puts 1\n\
                rescue RequiresError\n  puts 2\nrescue NotEnoughMoney\n  puts 3\nend";
    check(code, "2\n");
}

// Falls

#[test]
fn caught_fall() {
    let code = "f = calc.async.div(0)\nputs (f.await rescue -1)\nputs calc.div(5)";
    check_log(code, "start\n-1\n2\n", &[DOWN]);
    let code =
        "f = calc.async.div(0)\nbegin\n  f.await\nrescue e : ActorDown\n  puts e.message\nend";
    check_log(code, "start\nCalc is down: division by zero\n", &[DOWN]);
}

#[test]
fn fall_that_nobody_catches() {
    let code = "f = calc.async.div(0)\nputs f.await";
    check_stops(
        code,
        "",
        "10 / n",
        &["ActorDown: Calc is down: division by zero"],
    );
}

#[test]
fn fall_before_await() {
    let code = "f = calc.async.div(0)\nputs calc.div(5)\nputs (f.await rescue -1)\n\
                puts (f.await rescue -2)";
    check_log(code, "start\n2\n-1\n-2\n", &[DOWN]);
    let code = "f = calc.async.div(0)\nputs calc.div(5)\nputs f.await";
    check_stops(code, "start\n2\n", "10 / n", &["division by zero"]);
}

#[test]
fn fall_through_raises() {
    let code = "def half(calc : Calc) : Int raises ActorDown\n  calc.async.div(0).await\nend\n\
                puts (half(calc) rescue 7)";
    check_log(code, "start\n7\n", &[DOWN]);
}

/// The one who waits falls too, and then both start again.
#[test]
fn fall_of_an_actor_that_waits() {
    let code = "actor Shop
  calc : Calc
  def total(n : Int) : Int
    calc.async.div(n).await + 1
  end
end
shop = Shop.spawn(calc:)
puts (shop.total(0) rescue -1)
puts shop.total(5)
f = shop.async.total(0)
puts shop.total(2)
puts (f.await rescue -2)";
    let shop = DOWN.replace("Calc", "Shop");
    let log = [DOWN, &shop, DOWN, &shop];
    check_log(code, "start\n-1\n3\nstart\n6\n-2\n", &log);
}

const STOPPED: &str = "actor Cart
  def total : Int
    1
  end
end
actor Shop
  cart : Cart = Cart.spawn
  def cart : Cart
    cart
  end
  def fall : Int
    1 / 0
  end
end
shop = Shop.spawn
cart = shop.cart
";

#[test]
fn stopped_actor() {
    let code = "puts (shop.fall rescue 0)\nf = cart.async.total\nbegin\n  f.await\n\
                rescue e : ActorDown\n  puts e.message\nend";
    let log = "[error] actor down name=\"Shop\" error=\"division by zero\"";
    check_log(&format!("{STOPPED}{code}"), "0\nCart has stopped\n", &[log]);
}

#[test]
fn the_owner_falls_while_the_message_waits() {
    let code = "f = cart.async.total\nputs (shop.fall rescue 0)\nputs (f.await rescue -1)";
    let log = "[error] actor down name=\"Shop\" error=\"division by zero\"";
    check_log(&format!("{STOPPED}{code}"), "0\n-1\n", &[log]);
}

#[test]
fn the_queue_outlives_a_fall() {
    let code =
        "a = calc.async.div(0)\nb = calc.async.div(5)\nputs b.await\nputs (a.await rescue 0)";
    check_log(code, "start\n2\n0\n", &[DOWN]);
}

// Nobody has asked for the answer

#[test]
fn lost_error() {
    let source = format!("{ACTORS}acc.async.withdraw(50)\nputs \"ok\"\n");
    let ran = ran(&source, "");
    assert_eq!((&*ran.out, ran.stop), ("start\nok\n", None));
    let log = "[error] async failed name=\"Account.withdraw\" error=\"NotEnoughMoney\" \
               at=\"a.dzg:8:5\"\n";
    assert_eq!(ran.log, log);
}

#[test]
fn other_lost_errors() {
    let requires = "[error] async failed name=\"Account.withdraw\" \
                    error=\"contract of `Account.withdraw` is broken: `requires sum > 0`\"";
    check_log("acc.async.withdraw(-1)\nputs \"ok\"", "ok\n", &[requires]);
    let code = "puts (shop.fall rescue 0)\ncart.async.total\nputs \"ok\"";
    let fall = "[error] actor down name=\"Shop\" error=\"division by zero\"";
    let stopped = "[error] async failed name=\"Cart.total\" error=\"Cart has stopped\"";
    check_log(&format!("{STOPPED}{code}"), "0\nok\n", &[fall, stopped]);
}

#[test]
fn a_fall_has_one_record() {
    check_log("calc.async.div(0)", "start\n", &[DOWN]);
}

/// Nobody can ask for the answer any more, so the record does not wait for the end.
#[test]
fn a_lost_error_is_seen_at_once() {
    let code = "def send(acc : Account)\n  acc.async.withdraw(50)\n  nil\nend\nsend(acc)\n\
                acc.balance\ncalc.async.div(0)\nputs calc.div(1)";
    let lost = "[error] async failed name=\"Account.withdraw\" error=\"NotEnoughMoney\"";
    check_log(code, "start\n10\n", &[lost, DOWN]);
}

// The limit of the queue

#[test]
fn full_queue() {
    let code = "i = 0\nwhile i < 1000\n  i += 1\n  acc.async.say(i)\nend\nputs \"full\"\n\
                acc.async.say(1001)\nputs \"sent\"";
    let rest: String = (2..=1001).map(|n| format!("{n}\n")).collect();
    check(code, &format!("full\n1\nsent\n{rest}"));
}

#[test]
fn many_messages() {
    let code = "actor Counter\n  total : Int = 0\n  def add(n : Int)\n    self.total += n\n  end\n  \
                def total : Int\n    total\n  end\nend\nc = Counter.spawn\ni = 0\n\
                while i < 10000\n  i += 1\n  c.async.add(1)\nend\nputs c.total";
    check(code, "10000\n");
}

#[test]
fn full_queue_of_the_sender_itself() {
    let code = "actor A\n  def go\n    i = 0\n    while i < 2000\n      i += 1\n      \
                self.async.step\n    end\n  end\n  def step\n    nil\n  end\nend\nA.spawn.go";
    let words = &["ActorDown: ", "actor `A`", "1000"];
    let name = "DeadlockError\n    puts \"caught\"\n  end\n  def step";
    let caught = code.replace("end\n  def step", &format!("rescue {name}"));
    check(&caught, "caught\n");
    check_stops(code, "", "self.async.step", words);
}

/// Messages that an actor sends to itself do not hold an ordinary call.
#[test]
fn an_ordinary_call_waits_only_for_earlier_messages() {
    let code = "actor A\n  def tick(n : Int)\n    puts n\n    self.async.tick(n + 1) if n < 3\n  \
                end\n  def total : Int\n    7\n  end\nend\na = A.spawn\na.async.tick(1)\n\
                puts a.total\nputs \"end\"";
    check(code, "1\n7\nend\n2\n3\n");
}

// A circle

#[test]
fn await_of_its_own_answer() {
    let code = "actor A\n  def go : Int\n    self.async.step.await\n  end\n  def step : Int\n    \
                1\n  end\nend\nputs A.spawn.go";
    check_stops(code, "", "self.async.step.await", &["actor `A` is busy"]);
}

const CIRCLE: &str = "actor A
  peer : B? = nil
  total : Int = 0
  def meet(b : B)
    self.peer = b
  end
  def go : Int
    self.total = 5
    b = peer
    return 0 if b == nil
    b.async.go.await
  end
  def add(n : Int)
    self.total += n
  end
  def total : Int
    total
  end
end
actor B
  a : A
  def go : Int
    BODY
  end
end
a = A.spawn
a.meet(B.spawn(a:))
puts a.go
puts a.total";

#[test]
fn two_actors_wait_for_each_other() {
    let code = CIRCLE.replace("BODY", "a.async.total.await");
    check_stops(&code, "", "a.async.total.await", &["actor `A` is busy"]);
}

#[test]
fn a_message_back_without_waiting() {
    let code = CIRCLE.replace("BODY", "a.async.add(1)\n    3");
    check(&code, "3\n6\n");
}

// The end of the program

#[test]
fn the_end_waits_for_messages() {
    check("acc.async.say(1)\nputs \"end\"", "end\n1\n");
}

#[test]
fn messages_from_the_last_messages() {
    let code = "actor A\n  acc : Account\n  def go\n    acc.async.say(2)\n  end\nend\n\
                A.spawn(acc:).async.go\nputs \"end\"";
    check(code, "end\n2\n");
}

#[test]
fn exit_does_not_wait() {
    check_stops("acc.async.say(1)\nexit 3", "", "exit 3", &[]);
    check_stops("acc.async.say(1)\nputs 1 / 0", "", "1 / 0", &["zero"]);
}

#[test]
fn messages_go_before_gets() {
    let source = format!("{ACTORS}acc.async.say(1)\nname = gets\nputs name\n");
    let ran = ran(&source, "Anya\n");
    assert_eq!((&*ran.out, ran.stop), ("start\n1\nAnya\n", None));
}

#[test]
fn too_many_falls_at_the_end() {
    let code = "i = 0\nwhile i < 4\n  i += 1\n  calc.async.div(0)\nend\nputs \"end\"";
    let words = &["`Calc` has fallen 4 times"];
    check_stops(code, "end\nstart\nstart\nstart\n", "10 / n", words);
}

#[test]
fn a_part_of_a_test_waits_for_messages() {
    let source = "actor Counter
  total : Int = 0
  def add(n : Int)
    self.total += n
    puts total
  end
  def total : Int
    total
  end
end
describe \"counter\" do
  let counter = Counter.spawn
  after do
    puts \"after #{counter.total}\"
  end
  it \"adds\" do
    counter.async.add(1)
    puts \"test\"
  end
end
";
    let lowered = lower_tests(&parse(source).unwrap());
    let program = lowered.checked().unwrap();
    let mut out = Vec::new();
    let env = TestEnv {
        sources: &Sources::one("a.dzg", source),
        out: &mut out,
        errors: &mut Vec::new(),
        settings: &dzyga_interp::Settings::default(),
        sequences: &mut Sequences::default(),
        failed: &mut |error| panic!("{error:?}"),
    };
    run_test(&program, 0, env).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "test\n1\nafter 1\n");
}

// `Future` as a value

#[test]
fn futures_in_an_array() {
    let code = "all = [1, 2].map { |n| list.async.add(n) }\nputs all.map { |f| f.await }";
    check(code, "[1, 2]\n");
}

#[test]
fn written_type() {
    let code = "def get(f : Future(Int)) : Int raises Error\n  f.await\nend\n\
                puts get(list.async.add(5))\nputs get(acc.async.withdraw(1))\n\
                puts (get(calc.async.div(0)) rescue -1)";
    check_log(code, "1\n9\nstart\n-1\n", &[DOWN]);
}

#[test]
fn text_and_comparison() {
    let code = "f = list.async.add(1)\ng = f\nh = list.async.add(1)\nputs f, [f], f == g, f == h";
    check(code, "<future>\n[<future>]\ntrue\nfalse\n");
}

#[test]
fn future_in_a_message() {
    let code = "actor A\n  def take(f : Future(Int))\n    nil\n  end\nend\na = A.spawn\n\
                a.take(list.async.add(1))";
    let words = &["not supported yet", "`Future`"];
    check_stops(code, "", "a.take(list.async.add(1))", words);
    let code = "f = list.async.add(1)\nputs [1].parallel_map(limit: 1) { |n| f == f }";
    let ran = ran(&format!("{ACTORS}{code}\n"), "");
    let (_, message) = ran.stop.unwrap();
    assert!(message.contains("`Future`"), "{message}");
}
