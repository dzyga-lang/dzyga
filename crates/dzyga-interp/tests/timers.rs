//! `every` and `after` of an actor.

mod common;
#[path = "common/time.rs"]
mod time;

use dzyga_interp::{Sequences, Settings, Stop, TestEnv, run_test};
use dzyga_ir::lower_tests;
use dzyga_syntax::{Sources, parse};
use time::{check, check_problem, problem, run_dynamic, run_timed};

fn actor(body: &str) -> String {
    format!("actor A\n{body}\nend\n")
}

// Syntax

#[test]
fn wrong_form() {
    let wrong = [
        ("every do\nend", "every", "every 1.minutes do"),
        ("every 5.seconds", "every", "do ... end"),
        ("every 5.seconds { 1 }", "every", "do ... end"),
        ("every 5.seconds do |x|\nend", "|", "every 1.minutes do"),
        ("private every 5.seconds do\nend", "private", "`every`"),
        ("after do\nend", "after", "after 5.seconds do"),
        ("after 5.seconds", "after", "do ... end"),
        ("def go\nafter 5.seconds\nend", "after", "do ... end"),
        ("def go\nafter do\nend\nend", "after", "after 5.seconds do"),
        (
            "def go\nafter 5.seconds do |x|\nend\nend",
            "|",
            "after 5.seconds do",
        ),
    ];
    for (body, span, word) in wrong {
        check_problem(&actor(body), span, &[word]);
    }
    check_problem(
        &actor("every 5.seconds do\nputs 1"),
        "actor",
        &["missing `end`"],
    );
}

#[test]
fn wrong_place() {
    let every = "every 5.seconds do\nend\n";
    let after = "after 5.seconds do\nend\n";
    let places = [
        (actor(&format!("def go\n{every}end")), "every"),
        (format!("class A\n{every}end\n"), "every"),
        (every.to_string(), "every"),
        (actor(&format!("def self.go\n{after}end")), "after"),
        (format!("class A\ndef go\n{after}end\nend\n"), "after"),
        (format!("class A\n{after}end\n"), "after"),
        (after.to_string(), "after"),
        (actor(&format!("class B\ndef go\n{after}end\nend")), "after"),
    ];
    for (source, word) in places {
        check_problem(&source, word, &["only allowed", "actor"]);
    }
}

#[test]
fn ordinary_names() {
    let source = "def after(n : Int) : Int\n  n + 1\nend\nactor A\n  every : Int = 7\n  def go : Int\n    \
                  every + after(1)\n  end\nend\nevery = 2\nputs after(every), after(5)\nputs A.spawn.go";
    check(source, "", "0 3, 0 6, 0 9");
}

#[test]
fn own_after() {
    check_problem(&actor("def after\nend"), "after", &["already has `after`"]);
    let (_, text) = problem("actor A\nafter : Int = 1\nend\n");
    assert!(text.contains("already has `after`"), "{text}");
}

// Time

#[test]
fn time_from_a_field() {
    let source = "actor A\n  pause : Duration = 1.seconds\n  def on_start\n    self.pause = 3.seconds\n  \
                  end\n  every pause do\n    puts \"tick\"\n  end\n  after 7.seconds do\n    exit\n  end\n\
                  end\nA.spawn";
    check(source, "", "3 tick, 6 tick");
}

#[test]
fn not_a_duration() {
    check_problem(&actor("every 5 do\nend"), "5", &["Duration", "Int"]);
    check_problem(
        &actor("def go\nafter 5 do\nend\nend"),
        "5",
        &["Duration", "Int"],
    );
    let source = actor("every 5 do\nend") + "A.spawn";
    let ran = run_dynamic(&source);
    let (_, text) = ran.panic(&source);
    assert!(text.contains("Duration") && text.contains("Int"), "{text}");
}

#[test]
fn zero_and_less() {
    let source = actor("every 0.seconds do\nend") + "A.spawn";
    let ran = run_timed(&source, "");
    let (at, text) = ran.panic(&source);
    assert_eq!(at, "every");
    assert!(text.contains("more than 0"), "{text}");

    let source = "actor A\n  def go\n    after 0.seconds do\n      puts \"after\"\n    end\n    \
                  puts \"go\"\n  end\nend\nA.spawn.go";
    check(source, "", "0 go, 0 after");

    let source = "actor A\n  def go\n    after Duration.new(seconds: -1) do\n    end\n  end\nend\n\
                  A.spawn.go";
    let ran = run_timed(source, "");
    let (at, text) = ran.panic(source);
    assert_eq!(at, "after");
    assert!(text.contains("`after`") && text.contains("-1"), "{text}");
}

// When

const TICK: &str = "actor A
  every 2.seconds do
    puts \"tick\"
  end
  def call
    puts \"call\"
  end
end
a = A.spawn
";

#[test]
fn turns() {
    let source = "actor A\n  every 2.seconds do\n    puts \"tick\"\n  end\n  after 5.seconds do\n    \
                  puts \"last\"\n    exit\n  end\nend\nA.spawn\n";
    check(source, "", "2 tick, 4 tick, 5 last");
}

#[test]
fn busy_code() {
    let source = format!("{TICK}puts \"pass 3\"\nputs \"busy\"\na.call\nexit");
    check(&source, "", "3 busy, 3 tick, 3 call");
}

#[test]
fn before_gets() {
    let source = format!("{TICK}try gets\nputs \"a\"\ntry gets\nputs \"b\"\nexit");
    check(&source, "5\n0", "5 a, 5 tick, 5 b");
}

/// New timers from this code cannot keep the program from its question.
#[test]
fn before_gets_once() {
    let source = "actor A\n  def again\n    after 0.seconds do\n      again\n    end\n  end\nend\n\
                  A.spawn.again\ntry gets\nputs \"b\"\nexit";
    check(source, "1", "1 b");
}

#[test]
fn debugger_time() {
    let source = "actor A\n  after 5.seconds do\n    puts \"after\"\n  end\n  def call\n    puts \
                  \"call\"\n  end\nend\na = A.spawn\ndebugger\na.call\nputs \"pass 4\"\na.call\n";
    check(source, "", "60 call, 64 call, 65 after");
}

#[test]
fn place_in_the_queue() {
    let source = "actor A\n  def start\n    after 1.seconds do\n      puts \"after\"\n    end\n  end\n  \
                  def one\n    puts \"one\"\n  end\n  def two\n    puts \"two\"\n  end\nend\n\
                  a = A.spawn\na.start\nputs \"pass 1\"\na.async.one\na.two";
    check(source, "", "1 after, 1 one, 1 two");
}

#[test]
fn two_actors() {
    let source = "actor A\n  name : String\n  pause : Duration\n  every pause do\n    puts name\n  end\n\
                  end\nactor Stop\n  after 7.seconds do\n    exit\n  end\nend\n\
                  A.spawn(name: \"a\", pause: 2.seconds)\nA.spawn(name: \"b\", pause: 3.seconds)\n\
                  Stop.spawn";
    check(source, "", "2 a, 3 b, 4 a, 6 a, 6 b");
}

// Skipping

#[test]
fn long_turn() {
    let source = "actor A\n  count : Int = 0\n  every 2.seconds do\n    self.count += 1\n    puts count\n    \
                  puts \"pass 5\" if count == 1\n    exit if count == 2\n  end\nend\nA.spawn";
    check(source, "", "2 1, 8 2");
}

#[test]
fn missed_turns() {
    let source = "actor A\n  count : Int = 0\n  every 2.seconds do\n    self.count += 1\n    puts count\n    \
                  exit if count == 3\n  end\nend\nA.spawn\nputs \"pass 7\"";
    check(source, "", "7 1, 8 2, 10 3");
}

// Code

#[test]
fn state() {
    let source = "actor A\n  count : Int = 0\n  every 2.seconds do\n    self.count += 1\n  end\n  \
                  def count : Int\n    count\n  end\nend\na = A.spawn\nputs \"pass 2\"\nputs a.count\n\
                  puts \"pass 2\"\nputs a.count\nexit";
    check(source, "", "2 1, 4 2");
}

#[test]
fn variables_of_the_method() {
    let source = "actor A\n  def pay(sum : Int)\n    after 5.seconds do\n      [sum].each do |one|\n        \
                  puts one\n      end\n    end\n  end\nend\na = A.spawn\na.pay(1)\na.pay(2)";
    check(source, "", "5 1, 5 2");
}

#[test]
fn return_ends_one_turn() {
    let source = "actor A\n  count : Int = 0\n  every 1.seconds do\n    self.count += 1\n    \
                  exit if count == 4\n    return if count == 2\n    puts count\n  end\nend\nA.spawn";
    check(source, "", "1 1, 3 3");
    let source = "actor A\n  def go(n : Int)\n    after 1.seconds do\n      return if n > 1\n      puts n\n    \
                  end\n    puts \"go\"\n  end\nend\na = A.spawn\na.go(2)\na.go(1)";
    check(source, "", "0 go, 0 go, 1 1");
}

#[test]
fn uncaught_error() {
    let source = "error NotFound\nend\nactor A\n  count : Int = 0\n  every 1.seconds do\n    \
                  self.count += 1\n    puts count\n    raise NotFound if count == 2\n  end\nend\n\
                  actor Stop\n  after 5.seconds do\n    exit\n  end\nend\nA.spawn\nStop.spawn";
    let log = check(source, "", "1 1, 2 2, 3 1, 4 2");
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 2, "{log}");
    for line in lines {
        let text = "`every` of `A` has stopped because of error `NotFound`";
        assert!(line.contains("actor down") && line.contains(text), "{line}");
    }
}

#[test]
fn uncaught_error_in_the_log() {
    let source = "error NotFound\nend\nactor A\n  def go\n    after 1.seconds do\n      raise NotFound\n    \
                  end\n  end\n  def call\n    puts \"call\"\n  end\nend\na = A.spawn\na.go\nputs \"pass 1\"\n\
                  a.call\n";
    let log = check(source, "", "1 call");
    assert!(log.starts_with("[error] actor down name=\"A\""), "{log}");
    assert!(
        log.contains("`after` of `A` has stopped because of error `NotFound`"),
        "{log}"
    );
    assert_eq!(log.lines().count(), 1, "{log}");
}

#[test]
fn invariant_after_a_timer() {
    for (body, word) in [
        (
            "  every 1.seconds do\n    self.count -= 1\n  end\n",
            "A.every",
        ),
        (
            "  def on_start\n    after 1.seconds do\n      self.count -= 1\n    end\n  end\n",
            "A.after",
        ),
    ] {
        let source = format!(
            "actor A\n  count : Int = 0\n  invariant count >= 0\n{body}  def call\n    puts \"call\"\n  \
             end\nend\na = A.spawn\nputs \"pass 1\"\na.call\nexit"
        );
        let log = check(&source, "", "1 call");
        assert!(log.contains("contract of `A` is broken after"), "{log}");
        assert!(log.contains(word) && log.contains("count >= 0"), "{log}");
    }
}

#[test]
fn after_in_after() {
    let source = "actor A\n  after 1.seconds do\n    puts 1\n    after 2.seconds do\n      puts 2\n      \
                  after 1.seconds do\n        puts 3\n      end\n    end\n  end\nend\nA.spawn";
    check(source, "", "1 1, 3 2, 4 3");
}

/// Nobody waits for the answer, so the code can work for a long time.
#[test]
fn no_time_limit() {
    let source = "actor A\n  every 1.seconds do\n    puts \"pass 20\"\n    (1..9).each { |n| n }\n    \
                  puts \"done\"\n    exit\n  end\nend\nA.spawn";
    check(source, "", "21 done");
}

#[test]
fn the_last_value_is_not_an_answer() {
    let source = "actor A\n  def go\n    after 1.seconds do\n      puts \"after\"\n      ->() { 1 }\n    \
                  end\n  end\nend\nA.spawn.go";
    assert_eq!(check(source, "", "1 after"), "");
}

// Falls

const FALLS: &str = "actor A
  every 5.seconds do
    puts \"tick\"
    exit
  end
  def order
    after 4.seconds do
      puts \"after\"
    end
  end
  def fall
    1 / 0
  end
  def hello
    puts \"call\"
  end
end
a = A.spawn
";

#[test]
fn after_a_restart() {
    let source = format!("{FALLS}puts \"pass 3\"\na.fall rescue nil");
    check(&source, "", "8 tick");
}

#[test]
fn after_of_the_fallen_one() {
    let source = format!("{FALLS}a.order\nputs \"pass 3\"\na.fall rescue nil");
    check(&source, "", "8 tick");
}

/// The turn is already in the queue when the actor falls.
#[test]
fn outdated_turn() {
    let source =
        format!("{FALLS}a.order\na.async.fall\nputs \"pass 4\"\na.async.hello\nputs \"end\"");
    let log = check(&source, "", "4 end, 4 call, 9 tick");
    assert_eq!(log.lines().count(), 1, "{log}");
}

#[test]
fn falls_every_time() {
    let source = "actor A\n  every 1.seconds do\n    puts \"tick\"\n    1 / 0\n  end\nend\nA.spawn";
    let ran = run_timed(source, "");
    assert_eq!(ran.out, "1 tick\n2 tick\n3 tick\n4 tick\n");
    let (at, text) = ran.panic(source);
    assert_eq!(at, "1 / 0");
    assert!(text.contains("4 times"), "{text}");
}

#[test]
fn stopped_actor() {
    let source = "actor Child\n  every 2.seconds do\n    puts \"tick\"\n  end\nend\nactor A\n  \
                  child : Child? = nil\n  def go\n    self.child = Child.spawn\n  end\n  def fall\n    1 / 0\n  \
                  end\nend\na = A.spawn\na.go\nputs \"pass 1\"\na.fall rescue nil\nputs \"end\"";
    let log = check(source, "", "1 end");
    assert_eq!(log.lines().count(), 1, "{log}");
}

#[test]
fn nobody_has_it() {
    check(
        "actor Ticker\n  after 1.seconds do\n    puts \"tick\"\n  end\nend\nTicker.spawn",
        "",
        "1 tick",
    );
}

/// The message that has not answered in time goes on first, and the timer waits behind it.
#[test]
fn behind_a_late_message() {
    let source = "shared Trays : Table(String, Int)\nactor A\n  after 2.seconds do\n    puts \"after\"\n  \
                  end\n  def print : Int\n    while !Trays.key?(\"paper\")\n    end\n    puts \"print\"\n    \
                  1\n  end\n  def hello\n    puts \"hello\"\n  end\nend\na = A.spawn\n\
                  a.within(1.seconds).print rescue 0\nputs \"pass 5\"\nTrays[\"paper\"] = 1\na.hello";
    check(source, "", "6 print, 6 after, 6 hello");
}

// The end of the program

#[test]
fn waits_for_after() {
    let source =
        "actor A\n  after 2.seconds do\n    puts \"after\"\n  end\nend\nA.spawn\nputs \"end\"";
    let ran = run_timed(source, "");
    assert_eq!(ran.out, "0 end\n2 after\n");
    assert!(ran.stop.is_none());
}

#[test]
fn waits_for_every() {
    let source = "actor A\n  count : Int = 0\n  every 1.seconds do\n    self.count += 1\n    puts count\n    \
                  exit 3 if count == 3\n  end\nend\nA.spawn";
    let ran = run_timed(source, "");
    assert_eq!(ran.out, "1 1\n2 2\n3 3\n");
    assert!(matches!(ran.stop, Some(Stop::Exit { code: 3, .. })));
}

#[test]
fn ends_at_once() {
    check(&format!("{TICK}puts \"pass 3\"\nexit"), "", "");
    let source = format!("{TICK}puts \"pass 3\"\n1 / 0");
    let ran = run_timed(&source, "");
    assert_eq!(ran.out, "");
    assert_eq!(ran.panic(&source).0, "1 / 0");
}

#[test]
fn late_actor() {
    let source = "actor A\n  every 1.seconds do\n    puts \"tick\"\n  end\n  def spin : Int\n    loop do\n    \
                  end\n    1\n  end\nend\na = A.spawn\nputs (a.spin rescue 0)";
    let log = check(source, "", "5 0");
    assert!(!log.contains("every"), "{log}");
}

// Tests

#[test]
fn test_does_not_wait() {
    let source = "actor A\n  count : Int = 0\n  every 1.seconds do\n    puts \"tick\"\n  end\n  \
                  def on_start\n    after 0.seconds do\n      puts \"now\"\n    end\n  end\nend\n\
                  test \"starts\" do\n  A.spawn\nend\n";
    let program = lower_tests(&parse(source).unwrap()).checked().unwrap();
    let mut out = Vec::new();
    let env = TestEnv {
        sources: &Sources::one("a.dzg", source),
        settings: &Settings::default(),
        out: &mut out,
        errors: &mut Vec::new(),
        sequences: &mut Sequences::default(),
        failed: &mut |error| panic!("{error:?}"),
    };
    run_test(&program, 0, env).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "now\n");
}

/// A server can have a lot of timers, and a call does not look through all of them.
#[test]
fn many_timers() {
    let source = "actor A
  n : Int = 0
  def later
    after 100.seconds do
      self.n += 1
    end
  end
  after 1000.seconds do
    puts n
  end
end
a = A.spawn
for i in 1..20000
  a.later
end
";
    check(source, "", "1000 20000");
}
