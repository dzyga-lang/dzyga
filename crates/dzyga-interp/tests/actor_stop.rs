//! `on_stop`: when it runs, in what order, what a signal does and how long it can take.

use std::cell::Cell;
use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use dzyga_interp::{
    Env, Sequences, Settings, Stop, TestEnv, run_before_worker, run_test, run_until,
};
use dzyga_ir::{Program, lower, lower_tests};
use dzyga_syntax::{Sources, parse};

mod common;

use common::dynamic;

/// Three actors, each one says when it stops.
const ACTORS: &str = "error NotFound
end
actor A
  name : String = \"A\"
  count : Int = 0
  def add : Int
    self.count += 1
  end
  def say
    puts \"say #{name}\"
  end
  def div(n : Int) : Int
    10 / n
  end
  def quit
    exit 3
  end
  def spin
    loop { }
  end
  def on_stop
    puts \"stop #{name} #{count}\"
  end
end
";

struct Ran {
    out: String,
    log: String,
    /// The code of the program. `Err` is the text of its error.
    end: Result<u8, String>,
}

/// Sends a signal when the program prints `now`.
struct Out {
    text: Vec<u8>,
    signal: Arc<AtomicUsize>,
}

impl Write for Out {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.text.extend(bytes);
        if self.text.ends_with(b"now\n") {
            self.signal.store(143, Ordering::Relaxed);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Each look at the clock takes 10 milliseconds.
fn run_program(program: &Program, source: &str) -> Ran {
    let time = Cell::new(Duration::ZERO);
    let clock = || {
        time.set(time.get() + Duration::from_millis(10));
        time.get()
    };
    let signal = Arc::new(AtomicUsize::new(0));
    let mut out = Out {
        text: Vec::new(),
        signal: signal.clone(),
    };
    let mut log = Vec::new();
    let env = Env {
        sources: &Sources::one("a.dzg", source),
        settings: &Settings::default(),
        args: Vec::new(),
        input: &mut io::empty(),
        out: &mut out,
        errors: &mut log,
    };
    let end = match run_until(program, env, None, Some(&clock), signal) {
        Ok(()) => Ok(0),
        Err(Stop::Exit { code, .. }) => Ok(code),
        Err(Stop::Panic(error) | Stop::Raised(error)) => Err(error.message),
        Err(Stop::Shown) => unreachable!("the program has no `on_error`"),
        Err(Stop::Output(error)) => panic!("{error}"),
    };
    Ran {
        out: String::from_utf8(out.text).unwrap(),
        log: String::from_utf8(log).unwrap(),
        end,
    }
}

#[track_caller]
fn ran(source: &str) -> Ran {
    let lowered = lower(&parse(source).unwrap());
    assert_eq!(lowered.type_errors, [], "{source}");
    run_program(&lowered.program.unwrap(), source)
}

/// `code` goes after `ACTORS`. Checks the lines of the output and the code of the program. Gives the
/// log.
#[track_caller]
fn check(code: &str, lines: &[&str], end: u8) -> String {
    let source = format!("{ACTORS}{code}");
    let ran = ran(&source);
    let printed: Vec<_> = ran.out.lines().collect();
    assert_eq!((&printed[..], &ran.end), (lines, &Ok(end)), "{}", ran.log);
    ran.log
}

#[track_caller]
fn check_silent(code: &str, lines: &[&str], end: u8) {
    assert_eq!(check(code, lines, end), "");
}

#[test]
fn state() {
    check_silent("a = A.spawn\na.add\na.add", &["stop A 2"], 0);
}

#[test]
fn closed_in_a_dynamic_file() {
    let source = format!("{ACTORS}a = A.spawn\na.on_stop");
    let ran = run_program(&dynamic(&source), &source);
    let message = ran.end.unwrap_err();
    assert!(
        message.contains("`on_stop`") && message.contains("itself"),
        "{message}"
    );
}

#[test]
fn try_without_raises() {
    let code = "actor B\n  def on_stop\n    puts \"b\"\n    fail\n  end\n  \
                def fail raises NotFound\n    raise NotFound\n  end\nend\nA.spawn\nB.spawn";
    let log = check(code, &["b", "stop A 0"], 0);
    assert_eq!(
        log,
        "[error] actor down name=\"B\" error=\"`B` could not stop because of error `NotFound`\" \
         at=\"a.dzg:31:5\"\n"
    );
}

#[test]
fn nobody_has_the_actor() {
    check_silent(
        "def make\n  A.spawn\n  nil\nend\nmake\nputs \"end\"",
        &["end", "stop A 0"],
        0,
    );
}

#[test]
fn end_of_the_program() {
    check_silent(
        "a = A.spawn\na.async.say\nputs \"end\"",
        &["end", "say A", "stop A 0"],
        0,
    );
}

#[test]
fn exit() {
    check_silent(
        "a = A.spawn\nbegin\n  a.async.say\n  exit 3\nfinally\n  puts \"finally\"\nend",
        &["finally", "stop A 0"],
        3,
    );
    // A message that was not taken stays so, even if somebody needs the actor.
    let b = "actor B\n  a : A\n  def on_stop\n    puts a.add\n  end\nend\n";
    check_silent(
        &format!("{b}a = A.spawn\nb = B.spawn(a:)\na.async.say\nexit"),
        &["1", "stop A 1"],
        0,
    );
}

#[test]
fn panic_of_the_program() {
    let raise = "def fail raises NotFound\n  raise NotFound\nend\nfail";
    for (code, text) in [
        ("puts 1 / (a.add - 1)", "division by zero"),
        (raise, "NotFound"),
    ] {
        let ran = ran(&format!("{ACTORS}a = A.spawn\n{code}"));
        assert_eq!(ran.out, "");
        assert!(
            ran.end.as_ref().unwrap_err().contains(text),
            "{:?}",
            ran.end
        );
    }
}

#[test]
fn too_many_falls() {
    let ran = ran(&format!(
        "{ACTORS}a = A.spawn\n(1..4).each {{ |i| a.div(0) rescue 0 }}"
    ));
    assert_eq!(ran.out, "");
    assert!(ran.end.unwrap_err().contains("will not start again"));
}

#[test]
fn started_again() {
    let log = check(
        "a = A.spawn\na.add\na.div(0) rescue 0\na.add",
        &["stop A 1"],
        0,
    );
    assert_eq!(log.lines().count(), 1, "{log}");
}

#[test]
fn owner_has_fallen() {
    let shop = "actor Shop\n  a : A? = nil\n  n : Int = 0\n  def on_start\n    self.a = A.spawn(name: \
                \"own\")\n  end\n  def div(n : Int) : Int\n    a!.add\n    1 / n\n  end\nend\n";
    let log = check(
        &format!("{shop}s = Shop.spawn\ns.div(0) rescue 0\ns.div(1)\ns.div(1)"),
        &["stop own 2"],
        0,
    );
    assert_eq!(log.lines().count(), 1, "{log}");
}

#[test]
fn supervisor_starts_neighbours_again() {
    let source = "actor A\n  n : Int = 0\n  def add : Int\n    self.n += 1\n  end\n  def div(n : Int) : \
                  Int\n    1 / n\n  end\n  def on_stop\n    puts \"A #{n}\"\n  end\nend\nsingle actor \
                  M\n  n : Int = 0\n  def add : Int\n    self.n += 1\n  end\n  def on_stop\n    puts \
                  \"M #{n}\"\n  end\nend\nsupervisor Root\n  restart :all\n  child M\n  pool A, size: \
                  2\nend\nM.add\nM.add\nA.div(0) rescue 0\nputs M.add\n";
    let ran = ran(source);
    // Only the new states are there at the end.
    let mut lines: Vec<_> = ran.out.lines().collect();
    lines.sort_unstable();
    assert_eq!((lines, ran.end), (vec!["1", "A 0", "A 0", "M 1"], Ok(0)));
}

#[test]
fn exit_in_a_message() {
    let b = "actor B\n  a : A\n  def go\n    a.quit\n  end\n  def on_stop\n    puts \"b\"\n  end\n\
             end\n";
    let log = check(
        &format!("{b}a = A.spawn\nb = B.spawn(a:)\nc = A.spawn(name: \"C\")\nb.go"),
        &["stop C 0"],
        3,
    );
    assert_eq!(
        log,
        "[error] actor not stopped name=\"B\" error=\"its message has not ended\" at=\"a.dzg:35:5\"\n\
         [error] actor not stopped name=\"A\" error=\"its message has not ended\" at=\"a.dzg:34:5\"\n"
    );
}

#[test]
fn late_message() {
    let log = check(
        "def try_it(a : A)\n  a.spin\nrescue ActorTimeout\n  puts \"late\"\nend\n\
         a = A.spawn\ntry_it(a)",
        &["late"],
        0,
    );
    assert!(log.contains("actor not stopped name=\"A\""), "{log}");
    assert!(
        log.contains("the program has ended before the answer"),
        "{log}"
    );
}

#[test]
fn reverse_order() {
    check(
        "a = A.spawn\nb = A.spawn(name: \"B\")\nc = A.spawn(name: \"C\")\na.div(0) rescue 0",
        &["stop C 0", "stop B 0", "stop A 0"],
        0,
    );
}

#[test]
fn needed_in_on_stop() {
    let wallet = "actor Wallet\n  sum : Int = 0\n  def on_start\n    self.sum = Db.sum\n  end\n  \
                  def on_stop\n    Db.save(sum + 5)\n  end\nend\n";
    let db = "\nsingle actor Db\n  sum : Int = 1\n  def sum : Int\n    sum\n  end\n  \
              def save(n : Int)\n    puts \"save #{n}\"\n  end\n  def on_stop\n    puts \"db\"\n  \
              end\nend";
    check_silent(
        &format!("{wallet}w = Wallet.spawn{db}"),
        &["save 6", "db"],
        0,
    );
}

#[test]
fn already_stopped() {
    let b = "actor B\n  other : A? = nil\n  def use(other : A)\n    self.other = other\n  end\n  \
             def on_stop\n    puts other!.add rescue -1\n    puts((other!.add rescue -1))\n  end\nend\n";
    let b = b.replace("    puts other!.add rescue -1\n", "");
    check_silent(
        &format!("{b}b = B.spawn\na = A.spawn\nb.use(a)"),
        &["stop A 0", "-1"],
        0,
    );
}

#[test]
fn async_in_on_stop() {
    let b = "actor B\n  a : A\n  def on_stop\n    a.async.say\n    puts \"b\"\n  end\nend\n";
    check_silent(
        &format!("{b}a = A.spawn\nb = B.spawn(a:)"),
        &["b", "say A", "stop A 0"],
        0,
    );
    // The message to itself comes too late.
    let own = "actor B\n  def go\n    puts \"go\"\n  end\n  def on_stop\n    me.async.go\n  end\n  \
               me : B? = nil\n  def know(me : B)\n    self.me = me\n  end\nend\n";
    let own = own.replace("me.async", "me!.async");
    let log = check(&format!("{own}b = B.spawn\nb.know(b)"), &[], 0);
    assert!(
        log.contains("async failed name=\"B.go\" error=\"B has stopped\""),
        "{log}"
    );
}

#[test]
fn start_during_the_stop() {
    let b = "actor B\n  def on_stop\n    A.spawn\n    puts \"b\"\n  end\nend\n";
    check_silent(&format!("{b}B.spawn"), &["b", "stop A 0"], 0);
}

#[test]
fn owned_actor_after_its_owner_has_fallen_in_on_stop() {
    let b = "actor B\n  def on_start\n    A.spawn\n  end\n  def on_stop\n    1 / 0\n    nil\n  end\n\
             end\n";
    let log = check(&format!("{b}B.spawn"), &["stop A 0"], 0);
    assert!(log.contains("actor down name=\"B\""), "{log}");
}

#[test]
fn fall_in_on_stop() {
    let b = "actor B\n  a : A\n  def on_stop\n    puts a.div(0)\n  end\nend\n";
    let log = check(
        &format!("{b}a = A.spawn\na.add\nb = B.spawn(a:)"),
        // `A` has fallen with it and started again.
        &["stop A 0"],
        0,
    );
    let names: Vec<_> = log.lines().map(|line| &line[..26]).collect();
    assert_eq!(
        names,
        ["[error] actor down name=\"A", "[error] actor down name=\"B"]
    );
}

#[test]
fn exit_in_on_stop() {
    let b = "actor B\n  def on_stop\n    exit 4\n  end\nend\n";
    check_silent(&format!("{b}A.spawn\nB.spawn"), &["stop A 0"], 4);
}

#[test]
fn signal_in_a_loop() {
    check_silent(
        "a = A.spawn\nbegin\n  a.async.say\n  puts \"now\"\n  loop { }\nfinally\n  \
         puts \"finally\"\nend",
        &["now", "finally", "say A", "stop A 0"],
        143,
    );
}

#[test]
fn signal_in_a_message() {
    let b = "actor B\n  def go(a : A) : Int\n    puts \"now\"\n    (1..10).each { |i| a.add }\n    \
             a.async.say\n    puts \"done\"\n    1\n  end\nend\n";
    for call in ["b.go(a)", "b.async.go(a).await", "x = b.go(a) + 1"] {
        check_silent(
            &format!("{b}a = A.spawn\nb = B.spawn\n{call}\nputs \"never\""),
            &["now", "done", "say A", "stop A 10"],
            143,
        );
    }
    // It has fallen, and the program catches this.
    let falls = b.replace(
        "    1\n  end",
        "    1 / 0\n  end\n  def on_stop\n    puts \"b\"\n  end",
    );
    let log = check(
        &format!("{falls}a = A.spawn\nb = B.spawn\nputs((b.go(a) rescue 7))\nputs \"never\""),
        &["now", "done", "say A", "b", "stop A 10"],
        143,
    );
    assert_eq!(log.lines().count(), 1, "{log}");
}

#[test]
fn signal_after_the_code() {
    let b = "actor B\n  def go\n    puts \"now\"\n    (1..3).each { |i| puts \"go\" if i > 5 }\n    puts \"done\"\n  end\nend\n";
    check_silent(
        &format!("{b}a = A.spawn\nb = B.spawn\nb.async.go\na.async.say\nputs \"end\""),
        &["end", "now", "done", "say A", "stop A 0"],
        143,
    );
}

#[test]
fn signal_to_an_endless_actor() {
    let b = "actor B\n  me : B? = nil\n  n : Int = 0\n  def go(me : B)\n    self.me = me\n    self.n += 1\n    \
             puts \"now\" if n == 3\n    me.async.go(me)\n  end\n  def on_stop\n    puts \"stop B #{n}\"\n  \
             end\nend\n";
    let log = check(
        &format!("{b}A.spawn\nb = B.spawn\nb.async.go(b)"),
        &["now", "stop B 3", "stop A 0"],
        143,
    );
    assert_eq!(log.lines().count(), 1, "{log}");
    let words = "async failed name=\"B.go\" error=\"the program is stopping\"";
    assert!(log.contains(words), "{log}");
}

/// Messages of other actors are still taken, so only the limit ends this.
#[test]
fn signal_to_actors_that_never_end() {
    let b = "actor B\n  n : Int = 0\n  def go(other : B)\n    self.n += 1\n    puts \"now\" if n == 3\n    \
             other.async.back(other)\n  end\n  def back(me : B)\n    self.n += 1\n    c!.async.go(me)\n  \
             end\n  c : B? = nil\n  def know(c : B)\n    self.c = c\n  end\n  def on_stop\n    puts \
             \"stop B\"\n  end\nend\n";
    let log = check(
        &format!("{b}b = B.spawn\nc = B.spawn\nc.know(b)\nb.async.go(c)"),
        &["now"],
        1,
    );
    let late = "actor not stopped name=\"B\" error=\"30 seconds to stop are over\"";
    assert_eq!(log.matches(late).count(), 2, "{log}");
}

#[test]
fn exit_after_a_signal() {
    let b = "actor B\n  def go\n    puts \"now\"\n    (1..3).each { |i| puts \"go\" if i > 5 }\n    exit 5\n  end\nend\n";
    check_silent(
        &format!("{b}a = A.spawn\nb = B.spawn\na.async.add\nb.go"),
        &["now", "stop A 1"],
        5,
    );
}

#[test]
fn long_queue() {
    let log = check(
        "a = A.spawn\na.async.spin\na.async.say\nputs \"now\"\nloop { }",
        &["now"],
        1,
    );
    let ended = "error=\"the program has ended before the answer\"";
    assert_eq!(
        log,
        format!(
            "[error] actor not stopped name=\"A\" error=\"30 seconds to stop are over\" \
             at=\"a.dzg:25:5\"\n\
             [error] async failed name=\"A.spin\" {ended} at=\"a.dzg:26:1\"\n\
             [error] async failed name=\"A.say\" {ended} at=\"a.dzg:27:1\"\n"
        )
    );
}

#[test]
fn long_on_stop() {
    let b = "actor B\n  def on_stop\n    puts \"b\"\n    loop { }\n  end\nend\n";
    let log = check(&format!("{b}a = A.spawn\nb = B.spawn"), &["b"], 1);
    let names: Vec<_> = log.lines().map(|line| &line[..33]).collect();
    assert_eq!(
        names,
        [
            "[error] actor not stopped name=\"B",
            "[error] actor not stopped name=\"A"
        ],
    );
    assert_eq!(log.matches("30 seconds to stop are over").count(), 2);
}

/// The output, the log and the failures of the only test.
fn run_one(source: &str) -> (String, String, Vec<String>) {
    let lowered = lower_tests(&parse(source).unwrap());
    assert_eq!(lowered.type_errors, [], "{source}");
    let program = lowered.program.unwrap();
    let (mut out, mut log, mut failures) = (Vec::new(), Vec::new(), Vec::new());
    let mut sequences = Sequences::default();
    let env = TestEnv {
        sources: &Sources::one("a.dzg", source),
        settings: &Settings::default(),
        out: &mut out,
        errors: &mut log,
        failed: &mut |error| {
            failures.push(error.message);
            Ok(())
        },
        sequences: &mut sequences,
    };
    if program.tests.is_empty() {
        run_before_worker(&program, 1, env).unwrap();
    } else {
        run_test(&program, 0, env).unwrap();
    }
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (text(out), text(log), failures)
}

#[test]
fn passed_test() {
    let (out, _, failures) = run_one(&format!(
        "{ACTORS}test_setup do\n  after do\n    puts \"after\"\n  end\nend\ntest \"a\" do\n  A.spawn\n  assert true\nend"
    ));
    assert_eq!((&*out, failures.len()), ("after\nstop A 0\n", 0));
}

#[test]
fn failed_test() {
    let (out, _, failures) = run_one(&format!(
        "{ACTORS}test_setup do\n  after do\n    puts \"after\"\n  end\nend\ntest \"a\" do\n  A.spawn\n  assert 1 == 2\nend"
    ));
    assert_eq!((&*out, failures.len()), ("after\n", 1));
}

#[test]
fn stub_in_on_stop() {
    let (out, log, failures) = run_one(
        "module Disk\n  def save(n : Int)\n    puts \"real\"\n  end\nend\nactor A\n  def on_stop\n    Disk.save(5)\n    1 / 0\n    \
         nil\n  end\nend\ntest \"a\" do\n  stub Disk.save(n : Int)\n    puts \"stub #{n}\"\n  end\n  A.spawn\n  \
         assert true\nend",
    );
    assert_eq!((&*out, failures.len()), ("stub 5\n", 0));
    assert!(log.contains("actor down name=\"A\""), "{log}");
}

#[test]
fn before_worker() {
    let (out, ..) = run_one(&format!(
        "{ACTORS}test_setup do\n  before_worker do\n    A.spawn\n    puts \"ready\"\n  end\nend"
    ));
    assert_eq!(out, "ready\nstop A 0\n");
}

const TICKER: &str = "actor Ticker
  n : Int = 0
  every 1.seconds do
    self.n += 1
    puts n == 2 ? \"now\" : \"tick\"
  end
  def on_stop
    (1..200).each { |i| puts \"!\" if i > 200 }
    puts \"stop Ticker #{n}\"
  end
end
";

/// Timers do not fire any more, even if `on_stop` is longer than their time.
#[test]
fn signal_while_waiting_for_a_timer() {
    check_silent(
        &format!("{TICKER}A.spawn\nTicker.spawn\nputs \"end\""),
        &["end", "tick", "now", "stop Ticker 2", "stop A 0"],
        143,
    );
}

#[test]
fn exit_from_a_timer() {
    let b = "actor B\n  after 1.seconds do\n    exit 3\n  end\n  def on_stop\n    puts \"b\"\n  end\nend\n";
    let log = check(&format!("{b}A.spawn\nB.spawn"), &["stop A 0"], 3);
    assert!(
        log.contains("name=\"B\" error=\"its message has not ended\""),
        "{log}"
    );
}

#[test]
fn end_after_the_last_timer() {
    let b = "actor B\n  after 1.seconds do\n    puts \"after\"\n  end\n  def on_stop\n    puts \"b\"\n  end\nend\n";
    check_silent(
        &format!("{b}B.spawn\nputs \"end\""),
        &["end", "after", "b"],
        0,
    );
}

/// The timers of the actor itself do not keep it awake, and in its sleep there are none.
#[test]
fn idle_stop_with_timers() {
    let keyed = "actor Keyed\n  key id : Int\n  idle_stop 5.seconds\n  n : Int = 0\n  every 2.seconds do\n    \
                 self.n += 1\n    puts \"tick #{n}\"\n  end\n  def on_stop\n    puts \"sleep #{n}\"\n  end\n  def \
                 hi\n    puts \"hi #{n}\"\n  end\nend\nw = Keyed.at(1)\n";
    // The program does not wait for it after that.
    check_silent(keyed, &["tick 1", "tick 2", "sleep 2"], 0);
    let other = "actor Other\n  w : Keyed\n  after 20.seconds do\n    puts \"other\"\n    w.hi\n  end\nend\n\
                 Other.spawn(w:)\n";
    check_silent(
        &format!("{keyed}{other}"),
        &[
            "tick 1", "tick 2", "sleep 2", "other", "hi 0", "tick 1", "tick 2", "sleep 2",
        ],
        0,
    );
    let signal = other.replace("\"other\"", "\"now\"");
    check_silent(
        &format!("{keyed}{signal}"),
        &["tick 1", "tick 2", "sleep 2", "now", "hi 0", "sleep 0"],
        143,
    );
}

/// Nobody needs the actor, but the program waits for another one.
#[test]
fn idle_stop_while_waiting_for_a_timer() {
    let code = "actor Keyed\n  key id : Int\n  idle_stop 2.seconds\n  def on_stop\n    puts \"sleep #{id}\"\n  \
                end\nend\nactor Other\n  after 5.seconds do\n    puts \"after\"\n  end\nend\nKeyed.at(1)\n\
                Keyed.at(2)\nOther.spawn\n";
    check_silent(code, &["sleep 1", "sleep 2", "after"], 0);
}
