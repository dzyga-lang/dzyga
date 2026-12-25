//! How long the program waits for an actor: 5 seconds, `within` and `ActorTimeout`.

use std::cell::Cell;
use std::io::{self, Read};
use std::time::Duration;

use dzyga_interp::{
    Debugger, Env, Sequences, Settings, Stop, Talk, TestEnv, Typed, run_at, run_test,
};
use dzyga_ir::{Program, lower, lower_tests};
use dzyga_syntax::{Error, Sources, Span, parse};

mod common;

use common::dynamic;

/// `work` lasts as many seconds as the next line of the input says. `turns` does 250 turns a second:
/// each look at the clock takes a millisecond.
const ACTORS: &str = "error NotEnough
end
actor Calc
  count : Int = 0
  def spin : Int
    loop do
    end
    1
  end
  def work : Int
    gets rescue nil
    self.count += 1
    count
  end
  def turns(n : Int) : Int
    (1..n).each { |i| self.count += 1 }
    count
  end
  def find(n : Int) : Int raises NotEnough
    gets rescue nil
    raise NotEnough if n > 0
    n
  end
  def add(n : Int) : Int
    self.count += n
  end
  def div(n : Int) : Int
    (gets rescue nil) if n == 0
    10 / n
  end
  def count : Int
    count
  end
end
actor Shop
  calc : Calc
  count : Int = 0
  def total : Int
    self.count += 1
    calc.within(60.seconds).work + 100
  end
  def spin : Int
    self.count += 1
    calc.within(1.seconds).spin
  end
  def count : Int
    count
  end
end
calc = Calc.spawn
shop = Shop.spawn(calc:)
";

struct Ran {
    out: String,
    log: String,
    /// The code under the mark and the text.
    stop: Option<(String, String)>,
}

/// Gives the lines one by one. A number there is how many seconds pass before it comes.
struct Slow<'a> {
    now: &'a Cell<Duration>,
    lines: std::str::Lines<'a>,
}

impl Read for Slow<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let Some(line) = self.lines.next() else {
            return Ok(0);
        };
        let time = Duration::from_secs(line.parse().unwrap());
        self.now.set(self.now.get() + time);
        let line = format!("{line}\n");
        buffer[..line.len()].copy_from_slice(line.as_bytes());
        Ok(line.len())
    }
}

fn run_program(
    program: &Program,
    source: &str,
    input: &str,
    debugger: Option<fn(&Cell<Duration>)>,
) -> Ran {
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    let now = Cell::new(Duration::ZERO);
    let env = Env {
        sources: &Sources::one("a.dzg", source),
        args: Vec::new(),
        settings: &Settings::default(),
        input: &mut Slow {
            now: &now,
            lines: input.lines(),
        },
        out: &mut out,
        errors: &mut errors,
    };
    let clock = || {
        now.set(now.get() + Duration::from_millis(1));
        now.get()
    };
    let mut waiting = debugger.map(|wait| Waiting { now: &now, wait });
    let debugger = waiting.as_mut().map(|one| one as &mut dyn Debugger);
    let stop = run_at(program, env, debugger, Some(&clock)).err();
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

fn whole(code: &str) -> String {
    format!("{ACTORS}{code}")
}

fn ran(code: &str, input: &str) -> Ran {
    let source = whole(code);
    let program = lower(&parse(&source).unwrap()).checked();
    let program = program.unwrap_or_else(|errors| panic!("{source}\n{errors:#?}"));
    run_program(&program, &source, input, None)
}

/// `input` is how long each `gets` lasts.
#[track_caller]
fn check(code: &str, input: &str, expected: &str) -> String {
    let ran = ran(code, input);
    assert_eq!((ran.out.as_str(), ran.stop), (expected, None), "{code}");
    ran.log
}

#[track_caller]
fn check_stops(code: &str, input: &str, expected: &str, span: &str, words: &[&str]) {
    let ran = ran(code, input);
    assert_eq!(ran.out, expected, "{code}");
    let (at, text) = ran.stop.expect(code);
    assert_eq!(at, span, "{text}");
    for word in words {
        assert!(text.contains(word), "{text}");
    }
}

// Ordinary calls

#[test]
fn endless_loop() {
    let words = &["Calc did not answer in 5 seconds"];
    check_stops("puts 1\ncalc.spin", "", "1\n", "calc.spin", words);
}

#[test]
fn in_time() {
    check("puts calc.work", "4", "1\n");
}

#[test]
fn late_answer() {
    check_stops("puts calc.work", "6", "", "calc.work", &["5 seconds"]);
}

/// The time can be over at any step of the call.
#[test]
fn answer_at_the_last_moment() {
    let code = "(240..255).each { |n|\n  one = Calc.spawn\n  \
                late = one.within(1.seconds).turns(n) rescue -1\n  \
                puts late == n || late == -1, one.count == n\n}";
    let log = check(code, "", &"true\ntrue\n".repeat(16));
    assert_eq!(log, "");
    let one = |turns: &str, expected| {
        let code = format!("puts (calc.within(1.seconds).turns({turns}) rescue -1)");
        check(&code, "", expected);
    };
    one("240", "240\n");
    one("255", "-1\n");
}

#[test]
fn time_in_the_queue_counts() {
    let code = "calc.async.work\ncalc.async.work\n";
    check_stops(
        &format!("{code}calc.count"),
        "3\n3",
        "",
        "calc.count",
        &["5 seconds"],
    );
    check(&format!("{code}puts calc.count"), "2\n2", "2\n");
}

#[test]
fn spawn_has_no_limit() {
    let code = "actor Slow\n  def on_start\n    gets rescue nil\n  end\n  def n : Int\n    5\n  end\nend\n\
                puts Slow.spawn.n";
    check(code, "6", "5\n");
}

// `ActorTimeout`

#[test]
fn caught() {
    let code = "begin\n  calc.spin\nrescue e : ActorTimeout\n  puts e.message\nend\n\
                puts (Calc.spawn.spin rescue -1)";
    let log = check(code, "", "Calc did not answer in 5 seconds\n-1\n");
    assert!(!log.contains("actor down"), "{log}");
}

#[test]
fn caught_as_any_error() {
    let code = "begin\n  calc.spin\nrescue e : Error\n  puts e.message\nend";
    check(code, "", "Calc did not answer in 5 seconds\n");
}

#[test]
fn another_error() {
    let code = "begin\n  calc.spin\nrescue ActorDown\n  puts 1\nend";
    check_stops(code, "", "", "calc.spin", &["did not answer"]);
    let code = "begin\n  calc.div(0)\nrescue ActorTimeout\n  puts 1\nend";
    check_stops(code, "0", "", "10 / n", &["division by zero"]);
}

#[test]
fn both_errors() {
    let code = "begin\n  calc.spin\nrescue ActorDown\n  puts 1\nrescue ActorTimeout\n  puts 2\nend";
    check(code, "", "2\n");
}

#[test]
fn through_raises() {
    let start = "def ask(calc : Calc) : Int raises ActorTimeout\n  try calc.CALL\nend\n\
                 puts (ask(calc) rescue 7)";
    check(&start.replace("CALL", "spin"), "", "7\n");
    // A fall is another error.
    let code = start.replace("CALL", "div(0)");
    check_stops(&code, "0", "", "10 / n", &["division by zero"]);
}

#[test]
fn another_actor_waited() {
    let code = "begin\n  shop.spin\nrescue e : ActorDown\n  puts e.message\nend\nputs shop.count";
    let log = check(
        code,
        "",
        "Shop is down: Calc did not answer in 1 second\n0\n",
    );
    assert_eq!(log.matches("actor down").count(), 1, "{log}");
}

#[test]
fn in_a_block() {
    let code = "begin\n  [1, 2].each { |n|\n    puts n\n    calc.spin\n  }\nrescue ActorTimeout\n  \
                puts 7\nend";
    check(code, "", "1\n7\n");
}

// `within`

#[test]
fn longer() {
    check("puts calc.within(30.seconds).work", "6", "1\n");
}

#[test]
fn shorter() {
    let call = "calc.within(2.seconds).work";
    check_stops(&format!("puts {call}"), "3", "", call, &["in 2 seconds"]);
}

#[test]
fn zero() {
    let call = "calc.within(0.seconds)";
    check_stops(&format!("{call}.count"), "", "", call, &["more than 0"]);
}

#[test]
fn to_itself() {
    let code = "actor A\n  def go : Int\n    self.within(9.seconds).step\n  end\n  \
                def step : Int\n    1\n  end\nend\nputs A.spawn.go";
    let call = "self.within(9.seconds).step";
    check_stops(code, "", "", call, &["busy", "`A`"]);
}

#[test]
fn dynamic_file() {
    let source = whole(
        "puts calc.within(9.seconds).work\nputs calc.within(9.seconds).async.work.await\n\
         puts calc.send(:within, 9.seconds).count\ncalc.within(9).count",
    );
    let ran = run_program(&dynamic(&source), &source, "6\n6", None);
    assert_eq!(ran.out, "1\n2\n2\n");
    let (at, text) = ran.stop.unwrap();
    assert_eq!(at, "calc.within(9)");
    assert!(text.contains("`Duration`"), "{text}");
}

#[test]
fn own_duration_is_another_type() {
    let code = "struct Duration\n  seconds : Int\nend\nputs Duration.new(seconds: 5).seconds\n\
                puts calc.within(9.seconds).count";
    check(code, "", "5\n0\n");
    let source = whole(&format!(
        "{}\ncalc.within(Duration.new(seconds: 5)).count",
        code.lines().take(3).collect::<Vec<_>>().join("\n")
    ));
    let ran = run_program(&dynamic(&source), &source, "", None);
    assert!(ran.stop.unwrap().1.contains("`Duration`"));
}

// `await`

#[test]
fn time_goes_from_await() {
    let code = "f = calc.async.count\ntry gets\nputs f.await";
    check(code, "10", "0\n");
    // The messages go before `gets`, so here nothing is sent before the pause.
    let code = "f = calc.async.work\n(1..9000).each { |i| calc }\nputs f.await";
    check(code, "4", "1\n");
}

#[test]
fn await_again() {
    let code = "f = calc.async.turns(1800)\nputs (f.await rescue -1)\nputs f.await\nputs f.await";
    check(code, "", "-1\n1800\n1800\n");
    let code = "f = calc.async.work\nputs (f.await rescue -1)\nputs f.await";
    check(code, "6", "-1\n1\n");
}

#[test]
fn within_and_async() {
    check("puts calc.within(9.seconds).async.work.await", "6", "1\n");
    let call = "calc.within(2.seconds).async.work.await";
    check_stops(call, "3", "", call, &["in 2 seconds"]);
}

#[test]
fn full_queue() {
    let code = "calc.async.spin\n(1..999).each { |i| calc.async.add(1) }\nputs 1\n\
                f = calc.async.add(1)\nputs 2\n";
    // The first message leaves the queue when the actor takes it, so there is room after it.
    let more = "g = calc.async.add(1)\nputs 3\nputs (g.await rescue -1)";
    check(&format!("{code}{more}"), "", "1\n2\n3\n-1\n");
    let waiting = "begin\n  g.await\nrescue e : ActorTimeout\n  puts e.message\nend";
    let code = format!("{code}g = calc.async.add(1)\n{waiting}");
    check(&code, "", "1\n2\nCalc did not answer in 5 seconds\n");
}

// The actor after that

#[test]
fn goes_on_later() {
    let code = "puts (calc.turns(1800) rescue 0)\nputs calc.count";
    let log = check(code, "", "0\n1800\n");
    assert_eq!(log, "");
}

#[test]
fn late_again() {
    let code = "calc.spin rescue 0\nputs (calc.count rescue -1)\nputs (calc.count rescue -2)";
    check(code, "", "-1\n-2\n");
}

#[test]
fn stood_in_the_queue() {
    let code = "f = calc.async.turns(1800)\nputs (calc.add(1) rescue -1)\nputs calc.count";
    check(code, "", "-1\n1801\n");
}

#[test]
fn error_later() {
    let code = "puts (calc.find(1) rescue -1)\nputs calc.count";
    let log = check(code, "6", "-1\n0\n");
    assert!(
        log.starts_with("[error] async failed name=\"Calc.find\" error=\"NotEnough\""),
        "{log}"
    );
}

#[test]
fn fall_later() {
    let code = "calc.add(3)\nputs (calc.div(0) rescue -1)\nputs calc.count";
    let log = check(code, "6", "-1\n0\n");
    assert_eq!(log.matches("actor down").count(), 1, "{log}");
    assert_eq!(log.lines().count(), 1, "{log}");
}

#[test]
fn chain() {
    // `Shop` waits for `Calc` longer than the program waits for `Shop`.
    let code = "puts (shop.total rescue 0)\nputs calc.count\nputs shop.count";
    let log = check(code, "6", "0\n1\n1\n");
    assert_eq!(log, "");
    let code = "puts (shop.total rescue 0)\nputs shop.count\nputs calc.count";
    check(code, "6", "0\n1\n1\n");
}

#[test]
fn limits_inside_a_chain_go_on() {
    let code = "actor Top\n  calc : Calc\n  def go : Int\n    \
                (calc.within(3.seconds).spin rescue 7)\n  end\nend\ntop = Top.spawn(calc:)\n\
                puts (top.within(1.seconds).go rescue 0)\nputs top.within(9.seconds).go\nputs (calc.count rescue 1)";
    check(code, "", "0\n7\n1\n");
}

#[test]
fn from_a_block() {
    let source = "actor Finder
  def find : Int
    [1, 2, 3].each { |n|
      (1..3000).each { |i|
        break if i == 2900 && n == 1
        return n * 100 + i if i == 1800 && n == 2
      }
    }
    0
  end
end
def deep(n : Int, finder : Finder) : Int
  return deep(n - 1, finder) if n > 0
  [1].map { |i| finder.within(99.seconds).find }.first!
end
one = Finder.spawn
puts (one.within(2.seconds).find rescue 0)
puts (one.within(1.seconds).find rescue 0)
puts deep(20, one)
f = one.async.find
puts (f.await rescue 0)
def wait(n : Int, f : Future(Int)) : Int raises Error
  return try wait(n - 1, f) if n > 0
  try f.await rescue 0
end
puts try wait(30, f)
puts f.await rescue 0
puts one.within(99.seconds).find";
    let ran = ran(source, "");
    assert_eq!(ran.stop, None);
    assert_eq!(ran.out.lines().last(), Some("2000"), "{}", ran.out);
    assert_eq!(
        ran.out.lines().take(3).collect::<Vec<_>>(),
        ["0", "0", "2000"]
    );
}

#[test]
fn owner_has_fallen() {
    let code = "actor Owner\n  calc : Calc? = nil\n  def open : Calc\n    self.calc = Calc.spawn\n    \
                calc!\n  end\n  def fail : Int\n    1 / 0\n  end\nend\nowner = Owner.spawn\n\
                one = owner.open\none.spin rescue 0\nowner.fail rescue 0\nbegin\n  one.count\n\
                rescue e : ActorDown\n  puts e.message\nend\none.count";
    let words = &["Calc has stopped"];
    check_stops(code, "", "Calc has stopped\n", "one.count", words);
}

/// The fourth fall of an actor makes its owner fall, and the owner has a message put aside.
#[test]
fn owner_falls_while_it_is_put_aside() {
    let code = "actor Owner\n  calc : Calc? = nil\n  n : Int = 5\n  def open : Calc\n    \
                self.n = 6\n    self.calc = Calc.spawn\n    calc!\n  end\n  def spin : Int\n    \
                loop do\n    end\n    1\n  end\n  def n : Int\n    n\n  end\nend\n\
                owner = Owner.spawn\none = owner.open\nowner.within(1.seconds).spin rescue 0\n\
                (1..4).each { |i| one.div(0) rescue 0 }\nputs owner.n";
    let log = check(code, "0\n0\n0\n0", "5\n");
    assert_eq!(log.matches("actor down").count(), 5, "{log}");
}

#[test]
fn does_not_wait_for_a_circle() {
    let code = "actor A\n  def go(b : B) : Int\n    b.back(self)\n  end\n  def n : Int\n    1\n  \
                end\nend\nactor B\n  def back(a : A) : Int\n    a.n\n  end\nend\nA.spawn.go(B.spawn)";
    check_stops(code, "", "", "a.n", &["busy"]);
}

#[test]
fn many_times() {
    let code = "(1..50).each { |i| calc.within(1.seconds).turns(400) rescue 0 }\n\
                puts calc.within(999.seconds).count";
    check(code, "", "20000\n");
}

// What is not interrupted

#[test]
fn spawn_inside() {
    let code = "actor Slow\n  def on_start\n    gets rescue nil\n  end\n  def n : Int\n    5\n  end\nend\n\
                actor Maker\n  slow : Slow? = nil\n  def make : Int\n    self.slow = Slow.spawn\n    \
                puts \"made\"\n    1\n  end\n  def slow : Slow?\n    slow\n  end\nend\n\
                maker = Maker.spawn\nputs (maker.make rescue -1)\nputs maker.slow!.n";
    check(code, "6", "-1\nmade\n5\n");
}

#[test]
fn finally_after_an_error() {
    let code = "actor A\n  def go : Int\n    begin\n      1 / 0\n    finally\n      gets rescue nil\n      \
                puts \"finally\"\n    end\n  end\nend\nputs (A.spawn.go rescue -1)";
    let log = check(code, "6", "finally\n-1\n");
    assert_eq!(log.matches("actor down").count(), 1, "{log}");
}

/// Waits instead of a person.
struct Waiting<'a> {
    now: &'a Cell<Duration>,
    wait: fn(&Cell<Duration>),
}

impl Debugger for Waiting<'_> {
    fn stop(&mut self, _: usize, _: Span, _: Talk) -> io::Result<()> {
        Ok(())
    }

    fn next(&mut self, _: Talk) -> io::Result<Option<Typed>> {
        (self.wait)(self.now);
        Ok(None)
    }

    fn answer(&mut self, _: Result<&str, Error>, _: &[bool], _: Talk) -> io::Result<()> {
        unreachable!("nothing is typed")
    }
}

#[test]
fn time_at_a_debugger() {
    let source = whole(
        "actor A\n  def go : Int\n    debugger\n    (1..9).each { |i| i }\n    5\n  end\nend\n\
         puts A.spawn.go",
    );
    let program = lower(&parse(&source).unwrap()).checked().unwrap();
    let wait = |now: &Cell<Duration>| now.set(now.get() + Duration::from_secs(60));
    let ran = run_program(&program, &source, "", Some(wait));
    assert_eq!(ran.stop, None);
    assert!(ran.out.ends_with("5\n"), "{}", ran.out);
}

// The end

#[test]
fn end_of_the_program() {
    let code = "calc.spin rescue 0\ncalc.async.add(1)\nputs \"end\"";
    let log = check(code, "", "end\n");
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 2, "{log}");
    for (line, name) in lines.iter().zip(["Calc.spin", "Calc.add"]) {
        let start = format!(
            "[error] async failed name=\"{name}\" error=\"the program has ended before the answer\""
        );
        assert!(line.starts_with(&start), "{log}");
    }
}

#[test]
fn gets_does_not_wait_for_it() {
    let code = "calc.spin rescue 0\ncalc.async.add(1)\nputs try gets";
    check(code, "7", "7\n");
}

/// Tests have the real clock.
#[test]
fn end_of_a_test() {
    let source = format!(
        "{}test \"a\" do\n  calc = Calc.spawn\n  puts (calc.within(1.seconds).spin rescue 5)\n  \
         puts \"end\"\nend",
        ACTORS.split("calc = ").next().unwrap()
    );
    let program = lower_tests(&parse(&source).unwrap()).checked().unwrap();
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    let env = TestEnv {
        sources: &Sources::one("a.dzg", &source),
        out: &mut out,
        errors: &mut errors,
        settings: &Settings::default(),
        sequences: &mut Sequences::default(),
        failed: &mut |error| panic!("{error:?}"),
    };
    run_test(&program, 0, env).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "5\nend\n");
    let log = String::from_utf8(errors).unwrap();
    assert!(log.contains("name=\"Calc.spin\""), "{log}");
}
