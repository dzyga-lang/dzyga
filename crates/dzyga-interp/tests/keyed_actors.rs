//! Actors with a `key`: `Wallet.at(5)`, their falls, `idle_stop` and the start after it.

use std::cell::Cell;
use std::io::{self, Write};
use std::sync::Arc;
use std::time::Duration;

use dzyga_interp::{Env, Sequences, Settings, Stop, TestEnv, run_test, run_until};
use dzyga_ir::{Program, lower, lower_tests};
use dzyga_syntax::{Sources, parse};

mod common;

use common::dynamic;

const WALLET: &str = "shared Saved : Table(Int, Int)
actor Other
  def go : Int
    0
  end
end
actor Wallet
  key id : Int
  idle_stop 10.minutes
  balance : Int = 0
  def on_start
    self.balance = Saved[id] ?? 0
    puts \"start #{id}\"
  end
  def add : Int
    self.balance += 1
  end
  def div(n : Int) : Int
    10 / n
  end
  def number : Int
    id
  end
  def saved : Int
    balance
  end
  def on_stop
    puts \"stop #{id} #{balance}\"
  end
end
";

struct Ran {
    out: String,
    log: String,
    end: Result<(), String>,
}

/// The line `wait 60` moves the clock by a minute and is not in the output.
struct Out<'a> {
    text: Vec<u8>,
    line: Vec<u8>,
    time: &'a Cell<Duration>,
}

impl Write for Out<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        for byte in bytes {
            self.line.push(*byte);
            if *byte != b'\n' {
                continue;
            }
            let line = String::from_utf8(std::mem::take(&mut self.line)).unwrap();
            match line.trim_end().strip_prefix("wait ") {
                Some(seconds) => {
                    let wait = Duration::from_secs(seconds.parse().unwrap());
                    self.time.set(self.time.get() + wait);
                }
                None => self.text.extend(line.bytes()),
            }
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn run_program(program: &Program, source: &str) -> Ran {
    let time = Cell::new(Duration::ZERO);
    let clock = || time.get();
    let mut out = Out {
        text: Vec::new(),
        line: Vec::new(),
        time: &time,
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
    let end = match run_until(program, env, None, Some(&clock), Arc::default()) {
        Ok(()) => Ok(()),
        Err(Stop::Panic(error) | Stop::Raised(error)) => Err(error.message),
        Err(stop) => panic!("{stop:?}"),
    };
    Ran {
        out: String::from_utf8(out.text).unwrap(),
        log: String::from_utf8(log).unwrap(),
        end,
    }
}

/// Runs this source and checks the lines of its output. Gives the log.
#[track_caller]
fn check_source(source: &str, lines: &[&str]) -> String {
    let lowered = lower(&parse(source).unwrap());
    assert_eq!(lowered.type_errors, [], "{source}");
    let ran = run_program(&lowered.program.unwrap(), source);
    let printed: Vec<_> = ran.out.lines().collect();
    assert_eq!((&printed[..], &ran.end), (lines, &Ok(())), "{}", ran.log);
    ran.log
}

/// The same with this code after `Wallet`.
#[track_caller]
fn check(code: &str, lines: &[&str]) -> String {
    check_source(&format!("{WALLET}{code}"), lines)
}

#[track_caller]
fn check_silent(code: &str, lines: &[&str]) {
    assert_eq!(check(code, lines), "");
}

#[test]
fn one_key() {
    check_silent(
        "Wallet.at(5).add\nWallet.at(6).add\nputs Wallet.at(5).add",
        &["start 5", "start 6", "2", "stop 6 1", "stop 5 2"],
    );
}

#[test]
fn key_is_a_string() {
    let room = "actor Room\n  key name : String\n  def shown : String\n    name\n  end\n  n : Int = 0\n  def add : Int\n    self.n += 1\n  \
                end\nend\n";
    let code = "Room.at(\"ab\").add\nputs Room.at(\"a#{\"b\"}\").add\nputs Room.at(\"b\").add\n\
                puts Room.at(\"ab\").shown";
    check_source(&format!("{room}{code}"), &["2", "1", "ab"]);
}

#[test]
fn from_an_actor() {
    let shop = "actor Shop\n  def go(n : Int) : Int\n    Wallet.at(5).add\n    1 / n\n  end\nend\n";
    let log = check(
        &format!("{shop}s = Shop.spawn\ns.go(0) rescue 0\nputs Wallet.at(5).add"),
        &["start 5", "2", "stop 5 2"],
    );
    assert_eq!(log.lines().count(), 1, "{log}");
}

#[test]
fn dynamic_file() {
    let run = |code: &str| {
        let source = format!("{WALLET}{code}");
        run_program(&dynamic(&source), &source).end.unwrap_err()
    };
    let message = run("Wallet.at(\"a\")");
    for word in ["`id`", "Int", "String"] {
        assert!(message.contains(word), "{message}");
    }
    let message = run("w = Wallet.at(1)\nw.id = 6");
    println!("{message}");
    assert!(message.contains("id"), "{message}");
}

#[test]
fn new_in_each_test() {
    let source = format!(
        "{WALLET}test \"one\" do\n  assert Wallet.at(5).add == 1\nend\ntest \"two\" do\n  assert \
         Wallet.at(5).add == 1\nend\n"
    );
    let lowered = lower_tests(&parse(&source).unwrap());
    assert_eq!(lowered.type_errors, []);
    let program = lowered.program.unwrap();
    assert_eq!(program.tests.len(), 2);
    for test in 0..2 {
        let env = TestEnv {
            sources: &Sources::one("a.dzg", &source),
            settings: &Settings::default(),
            out: &mut Vec::new(),
            errors: &mut Vec::new(),
            failed: &mut |error| panic!("{}", error.message),
            sequences: &mut Sequences::default(),
        };
        run_test(&program, test, env).unwrap();
    }
}

#[test]
fn started_again() {
    let log = check(
        "w = Wallet.at(5)\nw.add\nw.div(0) rescue 0\nputs Wallet.at(5).number\nputs w.add",
        &["start 5", "start 5", "5", "1", "stop 5 1"],
    );
    assert_eq!(log.lines().count(), 1, "{log}");
}

#[test]
fn too_many_falls() {
    let fall = "(1..4).each { |i| w.div(0) rescue 0 }\n";
    let code = format!(
        "w = Wallet.at(5)\n{fall}puts (w.add rescue -1)\nputs Wallet.at(5).add\nputs w.add\n\
         w.div(0) rescue 0\nputs w.add"
    );
    let log = check(
        &code,
        &[
            "start 5", "start 5", "start 5", "start 5", "-1", "start 5", "1", "2", "start 5", "1",
            "stop 5 1",
        ],
    );
    assert!(
        log.contains("will not start again until the next `Wallet.at`"),
        "{log}"
    );
}

#[test]
fn first_start_falls() {
    let source = "shared Tries : Table(Int, Int)\nactor A\n  key id : Int\n  def on_start\n    n = \
                  Tries[id] ?? 0\n    Tries[id] = n + 1\n    puts \"try #{n}\"\n    1 / n\n  end\n  \
                  def go : Int\n    7\n  end\nend\n\
                  puts (A.at(5).go rescue -1)\nputs A.at(5).go";
    check_source(source, &["try 0", "-1", "try 1", "7"]);
}

#[test]
fn at_while_the_program_stops() {
    let db = "actor Db\n  def on_stop\n    puts (Wallet.at(5).add rescue -1)\n    puts Wallet.at(6).number\n  \
              end\nend\n";
    check(
        &format!("{db}Db.spawn\nWallet.at(5).add"),
        &["start 5", "stop 5 1", "-1", "start 6", "6", "stop 6 0"],
    );
}

#[test]
fn idle() {
    check_silent(
        "o = Other.spawn\nWallet.at(5).add\nputs \"wait 599\"\no.go\nputs \"wait 1\"\no.go\nputs \
         \"end\"",
        &["start 5", "stop 5 1", "end"],
    );
}

#[test]
fn idle_before_gets_and_at() {
    let start = "Wallet.at(5).add\nputs \"wait 600\"\n";
    check_silent(
        &format!("{start}gets\nputs \"end\""),
        &["start 5", "stop 5 1", "end"],
    );
    check_silent(
        &format!("{start}Wallet.at(6)"),
        &["start 5", "stop 5 1", "start 6", "stop 6 0"],
    );
}

#[test]
fn called_from_an_actor() {
    let shop = "actor Shop\n  def by_key : Int\n    Wallet.at(5).add\n  end\n  def by_name(w : Wallet) : \
                Int\n    w.add\n  end\nend\nshop = Shop.spawn\n";
    let lines = ["start 5", "1", "stop 5 1", "start 5", "1", "stop 5 1"];
    let wait = "puts \"wait 600\"\n";
    let by_key = "puts shop.by_key\n";
    check_silent(&format!("{shop}{by_key}{wait}{by_key}"), &lines);
    let by_name = "puts shop.by_name(w)\n";
    let w = "w = Wallet.at(5)\n";
    check_silent(&format!("{shop}{w}{by_name}{wait}{by_name}"), &lines);
    // The time is over inside a message.
    let long = "actor Long\n  def go : Int\n    Wallet.at(5).add\n    puts \"wait 600\"\n    \
                Wallet.at(5).add\n  end\nend\nputs Long.spawn.within(1000.seconds).go";
    check_silent(long, &["start 5", "stop 5 1", "start 5", "1", "stop 5 1"]);
}

#[test]
fn called_often() {
    check_silent(
        "(1..5).each do |i|\n  puts Wallet.at(5).add\n  puts \"wait 540\"\nend",
        &["start 5", "1", "2", "3", "4", "5", "stop 5 5"],
    );
    // `at` also counts.
    check_silent(
        "w = Wallet.at(5)\nw.add\nputs \"wait 540\"\nWallet.at(5)\nputs \"wait 540\"\nputs w.add",
        &["start 5", "2", "stop 5 2"],
    );
}

#[test]
fn end_of_the_program() {
    check_silent("Wallet.at(5).add", &["start 5", "stop 5 1"]);
    // An actor that sleeps does not stop for the second time.
    check_silent(
        "o = Other.spawn\nWallet.at(5).add\nputs \"wait 600\"\no.go",
        &["start 5", "stop 5 1"],
    );
}

#[test]
fn owned_actors() {
    let source = "actor Part\n  def go : Int\n    1\n  end\n  def on_stop\n    puts \"part\"\n  end\nend\n\
                  actor A\n  key id : Int\n  idle_stop 5.seconds\n  part : Part? = nil\n  def \
                  on_start\n    self.part = Part.spawn\n  end\n  def give : Part\n    part ?? panic(\"none\")\n  end\n  \
                  def on_stop\n    puts \"a #{part?.go}\"\n  end\nend\np = A.at(1).give\nputs \
                  \"wait 5\"\nA.at(2)\nputs (p.go rescue -1)\n";
    check_source(source, &["a 1", "part", "-1", "a 1", "part"]);
}

#[test]
fn fall_in_on_stop() {
    let source = "actor A\n  key id : Int\n  idle_stop 5.seconds\n  n : Int = 0\n  def add : Int\n    \
                  self.n += 1\n  end\n  def on_stop\n    1 / (n - 1)\n  end\nend\nA.at(1).add\nputs \
                  \"wait 5\"\nputs A.at(1).add\nputs A.at(1).add\n";
    let log = check_source(source, &["1", "2"]);
    assert_eq!(log.matches("actor down").count(), 1, "{log}");
}

#[test]
fn at_after_a_sleep() {
    let source = WALLET.replace("puts \"stop", "Saved[id] = balance\n    puts \"stop");
    check_source(
        &format!("{source}Wallet.at(5).add\nputs \"wait 600\"\nputs Wallet.at(5).saved"),
        &["start 5", "stop 5 1", "start 5", "1", "stop 5 1"],
    );
}

#[test]
fn old_reference_after_a_sleep() {
    check_silent(
        "w = Wallet.at(5)\nw.add\nputs \"wait 600\"\nputs w.add\nputs w.async.add.await",
        &["start 5", "stop 5 1", "start 5", "1", "2", "stop 5 2"],
    );
    check_silent(
        "w = Wallet.at(5)\nw.add\nputs \"wait 600\"\nputs w.async.add.await\nputs w.add",
        &["start 5", "stop 5 1", "start 5", "1", "2", "stop 5 2"],
    );
    // Many sleeps are not falls.
    let lines = ["start 5", "1", "stop 5 1"].repeat(6);
    check_silent(
        "w = Wallet.at(5)\n(1..6).each do |i|\n  puts w.add\n  puts \"wait 600\"\nend\nOther.spawn.go",
        &lines,
    );
}

#[test]
fn on_start_falls_after_a_sleep() {
    let source = |starts: u8| {
        format!(
            "shared Tries : Table(Int, Int)\nactor A\n  key id : Int\n  idle_stop 5.seconds\n  def \
             on_start\n    n = Tries[id] ?? 0\n    Tries[id] = n + 1\n    1 / 0 if n > 0 && n < \
             {starts}\n  end\n  def go : Int\n    7\n  end\nend\nw = A.at(5)\nputs w.go\nputs \
             \"wait 5\"\nputs (w.go rescue -1)\nputs (A.at(5).go rescue -2)\n"
        )
    };
    // It is started again as after any fall.
    check_source(&source(2), &["7", "7", "7"]);
    check_source(&source(5), &["7", "-1", "7"]);
}

#[test]
fn busy_actor_does_not_sleep() {
    // Its message is longer than its time.
    let source = "actor Part\n  def go : Int\n    puts \"wait 2\"\n    1\n  end\nend\nactor A\n  key id : \
                  Int\n  idle_stop 3.seconds\n  n : Int = 0\n  def shown : Int\n    n\n  end\n  def go(p : Part) : Int\n    self.n += \
                  p.go\n    self.n += p.go\n  end\n  def on_stop\n    puts \"stop #{n}\"\n  end\nend\n\
                  p = Part.spawn\nputs A.at(1).go(p)\nputs A.at(1).shown\n";
    check_source(source, &["2", "2", "stop 2"]);
}
