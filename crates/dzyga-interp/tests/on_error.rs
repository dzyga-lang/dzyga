//! Scenarios of the `on-error` spec. Tests, the console, the build and `--watch` are checked together
//! with their commands.

mod common;
#[path = "common/time.rs"]
mod time;

use std::io;

use common::launch_program;
use dzyga_interp::Stop;
use dzyga_ir::{Program, lower};
use dzyga_syntax::parse;
use time::{Ran as Timed, run_timed};

/// Prints everything it gets.
const TELL: &str = "on_error do |e, place, actor|
  puts \"told #{e.message} | #{place} | #{actor ?? \"-\"}\"
end
";

const NOT_FOUND: &str = "error NotFound
  id : Int
end
";

const CALC: &str = "actor Calc
  count : Int = 0
  def div(n : Int) : Int
    self.count += 1
    10 / n
  end
  def count : Int
    count
  end
end
calc = Calc.spawn
";

const PAGER: &str = "single actor Pager
  def send(text : String) : Int
    puts \"sent #{text}\"
    1
  end
  def fail(n : Int) : Int
    1 / n
  end
end
";

struct Ran {
    out: String,
    log: String,
    /// `1` after an error.
    code: u8,
}

fn code_of(stop: Option<Stop>, source: &str) -> u8 {
    match stop {
        None => 0,
        Some(Stop::Exit { code, .. }) => code,
        Some(Stop::Shown) => 1,
        // It has nothing to tell about, or the program has no `on_error`.
        Some(Stop::Panic(_) | Stop::Raised(_)) => 1,
        Some(stop) => panic!("{source}\n{stop:?}"),
    }
}

/// An ordinary file: it has no errors before the run.
#[track_caller]
fn compiled(source: &str) -> Program {
    let lowered = lower(&parse(source).unwrap_or_else(|error| panic!("{source}\n{error:?}")));
    let checked = lowered.checked();
    checked.unwrap_or_else(|errors| panic!("{source}\n{errors:?}"))
}

#[track_caller]
fn ran(source: &str) -> Ran {
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    let program = compiled(source);
    let input = &mut io::empty();
    let stop = launch_program(&program, source, &[], input, &mut out, &mut errors);
    Ran {
        out: String::from_utf8(out).unwrap(),
        log: String::from_utf8(errors).unwrap(),
        code: code_of(stop, source),
    }
}

/// The output and the exit code. Gives the log.
#[track_caller]
fn check(source: &str, out: &str, code: u8) -> String {
    let ran = ran(source);
    assert_eq!((&*ran.out, ran.code), (out, code), "{source}\n{}", ran.log);
    ran.log
}

/// The only error before the run and the code it points at.
#[track_caller]
fn wrong(source: &str, code: &str, words: &[&str]) {
    let errors = lower(&parse(source).unwrap()).checked().err();
    let errors = errors.unwrap_or_else(|| panic!("no error:\n{source}"));
    let [error] = &errors[..] else {
        panic!("{source}\n{errors:?}");
    };
    assert_eq!(&source[error.span.start..error.span.end], code, "{error:?}");
    for word in words {
        assert!(error.message.contains(word), "no {word:?}: {error:?}");
    }
}

fn count(text: &str, part: &str) -> usize {
    text.matches(part).count()
}

// The declaration

#[test]
fn number_of_parameters() {
    for params in ["", " |e|", " |e, place|", " |e, place, actor|"] {
        let source = format!("on_error do{params}\n  puts \"told\"\nend\n1 / 0");
        check(&source, "told\n", 1);
    }
}

#[test]
fn second_in_one_file() {
    let source = "on_error do |e|\nend\non_error do\nend";
    let errors = lower(&parse(source).unwrap()).checked().unwrap_err();
    let [error] = &errors[..] else {
        panic!("{errors:?}");
    };
    assert_eq!(error.span.start, source.rfind("on_error").unwrap());
    assert!(error.message.contains("only be one"), "{error:?}");
}

// The body

#[test]
fn written_below() {
    let source = "puts \"start\"\n1 / 0\non_error do |e, place, actor|\n  puts e.message, place\n  \
                  puts actor\nend";
    let log = check(source, "start\ndivision by zero\na.dzg:2:1\n\n", 1);
    assert!(
        log.starts_with("a.dzg:2:1: ZeroDivisionError: division by zero\n"),
        "{log}"
    );
}

#[test]
fn kinds_of_errors() {
    let source = format!(
        "{NOT_FOUND}{CALC}on_error do |e|\n  begin\n    raise e\n  rescue found : NotFound\n    puts \
         \"no #{{found.id}}\"\n  rescue ZeroDivisionError\n    puts \"zero\"\n  end\nend\n\
         calc.div(0) rescue 0\nraise NotFound.new(id: 7)"
    );
    check(&source, "zero\nno 7\n", 1);
}

#[test]
fn variable_of_the_file() {
    let source = "x = 1\non_error do |e|\n  puts x\nend\nputs x";
    let errors = lower(&parse(source).unwrap()).checked().unwrap_err();
    let [error] = &errors[..] else {
        panic!("{errors:?}");
    };
    assert_eq!(error.span.start, source.find("puts x").unwrap() + 5);
}

#[test]
fn constants_functions_and_types() {
    let source = "NAME = \"app\"\ndef about(text : String) : String\n  \"#{NAME}: #{text}\"\nend\n\
                  on_error do |e|\n  puts about(e.message)\nend\n1 / 0";
    check(source, "app: division by zero\n", 1);
}

#[test]
fn return_ends_it() {
    let source = "on_error do |e, place, actor|\n  puts \"told\"\n  return if actor == nil\n  \
                  puts \"actor\"\nend\n1 / 0";
    check(source, "told\n", 1);
}

#[test]
fn return_with_a_value() {
    let source = "on_error do |e|\n  return 5\nend";
    let checked = lower(&parse(source).unwrap()).checked();
    assert!(checked.is_err());
}

// What comes

#[test]
fn code_of_the_file() {
    let source = format!(
        "{NOT_FOUND}{TELL}def load : Int raises NotFound\n  raise NotFound.new(id: 7)\nend\nload"
    );
    check(&source, "told NotFound | a.dzg:8:3 | -\n", 1);
}

#[test]
fn caught_fall() {
    let source = format!("{TELL}{CALC}puts (calc.div(0) rescue 0)\nputs \"on\"");
    let log = check(
        &source,
        "told division by zero | a.dzg:8:5 | Calc\n0\non\n",
        0,
    );
    assert_eq!(count(&log, "[error] actor down name=\"Calc\""), 1, "{log}");
}

#[test]
fn another_actor_waited() {
    let source = format!(
        "{TELL}{CALC}actor Shop\n  calc : Calc\n  def total : Int\n    calc.div(0)\n  end\nend\n\
         shop = Shop.spawn(calc:)\nputs (shop.total rescue 0)"
    );
    let ran = ran(&source);
    let lines: Vec<&str> = ran.out.lines().collect();
    assert_eq!(lines.len(), 3, "{}", ran.out);
    assert_eq!(lines[0], "told division by zero | a.dzg:8:5 | Calc");
    assert!(lines[1].starts_with("told Calc is down"), "{}", ran.out);
    assert!(lines[1].ends_with("| Shop"), "{}", ran.out);
    assert_eq!((lines[2], ran.code), ("0", 0));
}

const ACCOUNT: &str = "error NotEnoughMoney
  sum : Int
end
actor Account
  def withdraw(sum : Int) : Int raises NotEnoughMoney
    raise NotEnoughMoney.new(sum:) if sum > 0
    sum
  end
end
acc = Account.spawn
";

#[test]
fn lost_answer() {
    let source = format!("{TELL}{ACCOUNT}acc.async.withdraw(5)");
    check(&source, "told NotEnoughMoney | a.dzg:9:5 | Account\n", 0);
}

#[test]
fn fall_after_async() {
    let source = format!("{TELL}{CALC}calc.async.div(0)");
    check(&source, "told division by zero | a.dzg:8:5 | Calc\n", 0);
}

#[test]
fn hooks_of_an_actor() {
    let show = "on_error do |e, place, actor|\n  begin\n    raise e\n  rescue found : NotFound\n    \
                puts \"no #{found.id} #{actor ?? \"-\"}\"\n  end\nend\n";
    let bodies = [
        (
            "  def go : Int\n    after 1.seconds do\n      find\n    end\n    1\n  end\n",
            "\njob.go",
            0,
        ),
        ("  def on_start\n    find\n  end\n", " rescue nil", 0),
        ("  def on_stop\n    find\n  end\n", "", 0),
    ];
    for (body, rest, code) in bodies {
        let source = format!(
            "{NOT_FOUND}{show}def find : Int raises NotFound\n  raise NotFound.new(id: 7)\nend\n\
             actor Job\n  n : Int = 0\n{body}end\njob = Job.spawn{rest}"
        );
        let ran = run_timed(&source, "");
        let lines: Vec<&str> = ran.out.lines().collect();
        assert_eq!(lines.len(), 1, "{source}\n{}\n{}", ran.out, ran.log);
        assert!(lines[0].ends_with(" no 7 Job"), "{}", ran.out);
        assert_eq!(code_of(ran.stop, &source), code);
    }
}

#[test]
fn in_parallel_map() {
    let source = format!("{TELL}[1, 0].parallel_map(limit: 2) {{ |n| 5 / n }}");
    check(&source, "told division by zero | a.dzg:4:37 | -\n", 1);
}

#[test]
fn too_many_falls() {
    let source = format!("{TELL}{CALC}(1..5).each {{ |n| calc.div(0) rescue 0 }}\nputs \"on\"");
    let ran = ran(&source);
    let lines: Vec<&str> = ran.out.lines().collect();
    assert_eq!(lines.len(), 5, "{}", ran.out);
    for line in &lines[..4] {
        assert_eq!(*line, "told division by zero | a.dzg:8:5 | Calc");
    }
    assert!(lines[4].contains("4 times in 5 seconds"), "{}", ran.out);
    assert!(lines[4].ends_with("| -"), "{}", ran.out);
    assert_eq!(ran.code, 1);
}

#[test]
fn too_many_falls_in_root() {
    let calc = CALC.replace("Calc.spawn", "Root.spawn(Calc)");
    let source = format!("{TELL}{calc}(1..4).each {{ |n| calc.div(0) rescue 0 }}\nputs \"on\"");
    let ran = ran(&source);
    let lines: Vec<&str> = ran.out.lines().collect();
    assert_eq!(lines.len(), 5, "{}", ran.out);
    assert!(lines[3].contains("4 times in 5 seconds"), "{}", ran.out);
    assert!(lines[3].ends_with("| Calc"), "{}", ran.out);
    assert_eq!((lines[4], ran.code), ("on", 0));
}

/// The program needs a `single actor`, and its fall is already told.
#[test]
fn single_actor_did_not_start() {
    let source = format!(
        "{TELL}single actor Metrics\n  n : Int = 0\n  def on_start\n    self.n = 1 / 0\n  end\nend\n\
         puts \"on\""
    );
    check(&source, "told division by zero | a.dzg:7:14 | Metrics\n", 1);
}

// What does not come

#[test]
fn uncaught_fall_comes_once() {
    let source = format!("{TELL}{CALC}calc.div(0)");
    let log = check(&source, "told division by zero | a.dzg:8:5 | Calc\n", 1);
    assert_eq!(count(&log, "ActorDown: Calc is down"), 1, "{log}");
}

/// It is the same fall.
#[test]
fn fall_raised_again() {
    let source = format!(
        "{TELL}{CALC}begin\n  calc.div(0)\nrescue e : ActorDown\n  puts \"caught\"\n  raise e\nend"
    );
    let out = "told division by zero | a.dzg:8:5 | Calc\ncaught\n";
    check(&source, out, 1);
}

#[test]
fn caught_errors() {
    let source = format!(
        "{TELL}x = 1 / 0 rescue 0\nputs x\nactor Job\n  def run : Int\n    1 / 0\n  rescue \
         ZeroDivisionError\n    5\n  end\nend\nputs Job.spawn.run"
    );
    assert_eq!(check(&source, "0\n5\n", 0), "");
}

#[test]
fn not_errors() {
    check(&format!("{TELL}exit 3"), "", 3);
    check(&format!("{TELL}assert 1 == 2"), "", 1);
    let source = format!("{TELL}{PAGER}Pager.async.send(\"a\")\nexit");
    check(&source, "", 0);
}

// When

#[test]
fn order() {
    let source = "on_error do\n  puts \"told\"\nend\nactor Job\n  n : Int = 0\n  def on_start\n    \
                  puts \"start\"\n  end\n  def run : Int\n    1 / 0\n  end\nend\njob = Job.spawn\n\
                  begin\n  job.run\nrescue ActorDown\n  puts \"rescue\"\nend";
    check(source, "start\nstart\ntold\nrescue\n", 0);
}

#[test]
fn call_of_the_fallen_actor() {
    let calc = CALC.replace("calc = Calc.spawn\n", "");
    let source = format!(
        "single {calc}on_error do\n  puts \"count #{{Calc.count}}\"\nend\nputs Calc.div(5)\nCalc.div(0) rescue \
         0\nputs Calc.div(2)"
    );
    check(&source, "2\ncount 0\n5\n", 0);
}

#[test]
fn call_of_a_busy_actor() {
    let start = format!(
        "single {CALC}single actor Shop\n  def total : Int\n    Calc.div(0) rescue 5\n  end\n  def \
         note(text : String) : Int\n    puts \"note #{{text}}\"\n    1\n  end\nend\n"
    )
    .replace("calc = Calc.spawn\n", "");
    let source =
        format!("{start}on_error do\n  Shop.note(\"a\")\nend\nputs Shop.total\nputs Shop.total");
    let log = check(&source, "5\n5\n", 0);
    assert_eq!(
        count(&log, "[error] on_error failed error=\"DeadlockError: "),
        2
    );
    let source =
        format!("{start}on_error do\n  Shop.async.note(\"a\")\nend\nputs Shop.total\nputs \"end\"");
    let log = check(&source, "5\nend\nnote a\n", 0);
    assert_eq!(count(&log, "on_error"), 0, "{log}");
}

/// The limit of the one who waits does not take the place of `on_error` in the middle of its work.
#[test]
fn others_wait_for_it() {
    let source = format!(
        "{CALC}actor Shop\n  calc : Calc\n  def total : Int\n    calc.div(0) rescue 5\n  end\nend\n\
         shop = Shop.spawn(calc:)\non_error do\n  puts \"pass 20\"\n  puts \"told\"\nend\n\
         puts (shop.total rescue 7)"
    );
    let ran = run_timed(&source, "");
    assert!(ran.out.starts_with("20 told\n"), "{}\n{}", ran.out, ran.log);
    assert_eq!(count(&ran.log, "on_error"), 0, "{}", ran.log);
}

// An error inside

#[test]
fn error_inside() {
    let source = format!(
        "on_error do\n  puts [1][5]\nend\n{CALC}calc.div(0) rescue 0\ncalc.div(0) rescue 0\nputs \"on\""
    );
    let log = check(&source, "on\n", 0);
    assert_eq!(
        count(&log, "[error] on_error failed error=\"IndexError: "),
        2
    );
    assert_eq!(count(&log, "at=\"a.dzg:2:"), 2, "{log}");
}

#[test]
fn raise_inside() {
    let source = format!(
        "{NOT_FOUND}on_error do\n  raise NotFound.new(id: 5)\nend\n{CALC}calc.div(0) rescue 0\nputs \
         \"on\""
    );
    let log = check(&source, "on\n", 0);
    assert_eq!(
        count(&log, "on_error failed error=\"NotFound\" at=\"a.dzg:5:3\""),
        1,
        "{log}"
    );
}

#[test]
fn actor_falls_because_of_it() {
    let source = format!(
        "{PAGER}on_error do\n  puts \"told\"\n  Pager.fail(0)\nend\n{CALC}calc.div(0) rescue 0\nputs \
         \"on\""
    );
    let log = check(&source, "told\non\n", 0);
    assert_eq!(count(&log, "[error] actor down name=\"Pager\""), 1, "{log}");
    assert_eq!(
        count(&log, "on_error failed error=\"ActorDown: Pager is down"),
        1,
        "{log}"
    );
}

#[test]
fn message_from_it_fails() {
    let source = format!(
        "{PAGER}on_error do\n  puts \"told\"\n  Pager.async.fail(0)\nend\n{CALC}calc.div(0) rescue \
         0\nputs \"on\""
    );
    let log = check(&source, "told\non\n", 0);
    assert_eq!(count(&log, "[error] actor down name=\"Pager\""), 1, "{log}");
    assert_eq!(count(&log, "on_error"), 0, "{log}");
}

/// It has fallen because of `on_error`, and the program cannot go on without it.
#[test]
fn actor_falls_too_many_times_because_of_it() {
    let source = format!(
        "{PAGER}on_error do\n  puts \"told\"\n  Pager.fail(0)\nend\n{CALC}(1..4).each {{ |n| calc.div(0) \
         rescue 0 }}"
    );
    let ran = ran(&source);
    assert_eq!(
        (&*ran.out, ran.code),
        ("told\ntold\ntold\ntold\n", 1),
        "{}",
        ran.log
    );
}

#[test]
fn exit_inside() {
    let handler = "on_error do\n  puts \"told\"\n  exit 4\nend\n";
    let source = format!("{handler}{CALC}calc.div(0) rescue 0\nputs \"on\"");
    check(&source, "told\n", 4);
    check(&format!("{handler}1 / 0"), "told\n", 1);
}

// The end of the program

const LOOP: &str = "on_error do\n  loop { }\nend\n";
const LATE: &str =
    "[error] on_error failed error=\"`on_error` did not end in 5 seconds\" at=\"a.dzg:2:";

fn seconds(ran: &Timed) -> u64 {
    let last = ran.out.lines().last().unwrap();
    last.split_once(' ').unwrap().0.parse().unwrap()
}

#[test]
fn long_work_in_the_end() {
    let ran = run_timed(&format!("{LOOP}1 / 0"), "");
    let error = ran
        .log
        .find("ZeroDivisionError")
        .expect("the error is shown");
    assert!(error < ran.log.find(LATE).expect(&ran.log), "{}", ran.log);
    assert_eq!(count(&ran.log, "on_error"), 2, "{}", ran.log);
    assert_eq!(code_of(ran.stop, LOOP), 1);
}

#[test]
fn long_work_and_on_stop() {
    let source = format!(
        "{LOOP}actor A\n  n : Int = 0\n  def on_stop\n    puts \"A\"\n  end\nend\nactor B\n  n : Int = \
         0\n  def on_stop\n    puts \"B\"\n    self.n = 1 / 0\n  end\nend\na = A.spawn\nb = B.spawn"
    );
    let ran = run_timed(&source, "");
    assert_eq!(count(&ran.log, LATE), 1, "{}", ran.log);
    assert_eq!(count(&ran.out, " A\n"), 1, "{}", ran.out);
    assert_eq!(seconds(&ran), 5, "{}", ran.out);
    assert!(ran.stop.is_none(), "{:?}", ran.stop);
}

/// The actor that `on_error` waits for does not end its message either.
#[test]
fn long_work_of_an_actor() {
    let source = "single actor Pager\n  n : Int = 0\n  def send : Int\n    loop { }\n    1\n  end\n  def \
                  on_stop\n    puts \"stop\"\n  end\nend\non_error do\n  \
                  Pager.within(60.seconds).send\nend\n";
    let ran = run_timed(&format!("{source}1 / 0"), "");
    assert_eq!(
        count(&ran.log, "did not end in 5 seconds"),
        1,
        "{}",
        ran.log
    );
    assert_eq!(code_of(ran.stop, source), 1);
    let job =
        "actor Job\n  n : Int = 0\n  def on_stop\n    self.n = 1 / 0\n  end\nend\njob = Job.spawn";
    let ran = run_timed(&format!("{source}{job}"), "");
    assert_eq!(
        count(&ran.log, "did not end in 5 seconds"),
        1,
        "{}",
        ran.log
    );
    assert_eq!(
        count(&ran.log, "actor not stopped name=\"Pager\""),
        1,
        "{}",
        ran.log
    );
}

#[test]
fn async_in_the_end() {
    let source = format!("{PAGER}on_error do |e, place|\n  Pager.async.send(place)\nend\n1 / 0");
    check(&source, "sent a.dzg:13:1\n", 1);
}

/// The queue still has what it has sent before the end.
#[test]
fn async_from_the_middle_in_the_end() {
    let start = format!(
        "{PAGER}on_error do |e, place|\n  Pager.async.send(place)\nend\n{CALC}Pager.async.send(\"own\")\n\
         calc.div(0) rescue 0\n"
    );
    check(
        &format!("{start}1 / 0"),
        "sent a.dzg:17:5\nsent a.dzg:26:1\n",
        1,
    );
    check(&format!("{start}exit 3"), "sent a.dzg:17:5\n", 3);
    let stops =
        "actor B\n  n : Int = 0\n  def on_stop\n    puts \"stop\"\n  end\nend\nb = B.spawn\n";
    check(
        &format!("{start}{stops}exit 3"),
        "sent a.dzg:17:5\nstop\n",
        3,
    );
}

/// What the program has sent itself before the error is not done, as without `on_error`.
#[test]
fn old_messages_in_the_end() {
    let source = format!("{TELL}{PAGER}Pager.async.send(\"a\")\n1 / 0");
    check(&source, "told division by zero | a.dzg:14:1 | -\n", 1);
}

#[test]
fn exit_with_a_lost_answer() {
    let source =
        format!("{TELL}{ACCOUNT}f = acc.async.withdraw(5)\nacc.withdraw(0) rescue 0\nexit 3");
    check(&source, "told NotEnoughMoney | a.dzg:9:5 | Account\n", 3);
}

// Too many

#[test]
fn many_at_once() {
    let source = format!(
        "{ACCOUNT}on_error do\n  puts \"told\"\nend\nall = (1..150).map {{ |n| acc.async.withdraw(n) }}\n\
         acc.withdraw(0) rescue 0\nputs all.size"
    );
    let ran = ran(&source);
    assert_eq!(count(&ran.out, "told\n"), 100);
    assert_eq!(count(&ran.log, "[error] async failed"), 150);
    assert!(
        ran.log.ends_with("[error] on_error skipped count=50\n"),
        "{}",
        ran.log
    );
    assert_eq!(ran.code, 0);
}

#[test]
fn no_time_for_the_rest() {
    let source = format!(
        "{LOOP}{ACCOUNT}all = [acc.async.withdraw(1), acc.async.withdraw(2)]\nacc.withdraw(0) rescue 0\n\
         1 / 0"
    );
    let ran = run_timed(&source, "");
    assert_eq!(count(&ran.log, LATE), 1, "{}", ran.log);
    assert_eq!(
        count(&ran.log, "[error] on_error skipped count=2\n"),
        1,
        "{}",
        ran.log
    );
    assert_eq!(code_of(ran.stop, &source), 1);
}

/// Without a stop nobody hurries it.
#[test]
fn long_work_in_the_middle() {
    let source = format!(
        "on_error do\n  puts \"pass 20\"\n  puts \"told\"\nend\n{CALC}calc.div(0) rescue 0\nputs \"on\""
    );
    let ran = run_timed(&source, "");
    assert_eq!(ran.out, "20 told\n20 on\n", "{}", ran.log);
}

#[test]
fn without_actors_nothing_is_wrong() {
    check(TELL, "", 0);
    wrong("on_error do |e|\n  puts e.nothing\nend", "e.nothing", &[]);
}

// `on_error Billing do |e|` in `supervisor Root`

/// `One` and `Two` fall on `fail(0)`. `own` is what is in `Root`.
fn own(root: &str, code: &str) -> String {
    let actor = |name: &str| {
        format!("single actor {name}\n  def fail(n : Int) : Int\n    1 / n\n  end\nend\n")
    };
    let (one, two) = (actor("One"), actor("Two"));
    format!("{one}{two}supervisor Root\n  child One\n  child Two\n{root}end\n{code}")
}

const COMMON: &str = "on_error do |e, place, actor|\n  puts \"common #{actor ?? \"-\"}\"\nend\n";
const OF_ONE: &str = "  on_error One do |e, place, actor|\n    puts \"own #{actor ?? \"-\"} #{place} \
                      #{e.message}\"\n  end\n";

#[test]
fn each_gets_its_own() {
    let code = format!("{COMMON}One.fail(0) rescue 0\nTwo.fail(0) rescue 0");
    let log = check(
        &own(OF_ONE, &code),
        "own One a.dzg:3:5 division by zero\ncommon Two\n",
        0,
    );
    assert_eq!(count(&log, "actor down"), 2, "{log}");
}

#[test]
fn any_actor_can_have_it() {
    let source = "module Shop
  single actor Stock
    def fail(n : Int) : Int
      1 / n
    end
  end
end
actor Mailer
  def fail(n : Int) : Int
    1 / n
  end
end
single actor Cache
  def fail(n : Int) : Int
    1 / n
  end
end
actor Wallet
  key id : Int
  def fail(n : Int) : Int
    1 / n
  end
end
actor Calc
  def fail(n : Int) : Int
    1 / n
  end
end
on_error do
  puts \"common\"
end
supervisor Root
  on_error Shop::Stock do puts 1 end
  on_error Mailer do puts 2 end
  on_error Cache do puts 3 end
  on_error Wallet do puts 4 end
  on_error Calc do |e, place, actor| puts actor ?? \"-\" end
  child Shop::Stock
  pool Mailer, size: 2
end
Shop::Stock.fail(0) rescue 0
Mailer.fail(0) rescue 0
Cache.fail(0) rescue 0
Wallet.at(5).fail(0) rescue 0
a = Root.spawn(Calc)
a.fail(0) rescue 0
b = Calc.spawn
b.fail(0) rescue 0";
    check(source, "1\n2\n3\n4\nCalc\nCalc\n", 0);
}

#[test]
fn several_actors() {
    let root = "  on_error One do puts 1 end\n  on_error Two do puts 2 end\n";
    let code = "Two.fail(0) rescue 0\nOne.fail(0) rescue 0";
    check(&own(root, code), "2\n1\n", 0);
}

#[test]
fn second_for_the_same_actor() {
    wrong(
        &own(&format!("{OF_ONE}  on_error One do\n  end\n"), "puts 1"),
        "One",
        &["`One` already has its own `on_error`"],
    );
}

#[test]
fn not_an_actor() {
    let types = "class Job\nend\nmodule Shop\nend\n";
    for (name, words) in [
        ("Job", "`Job` is a class"),
        ("Shop", "`Shop` is a module"),
        ("Nobody", "there is no actor `Nobody`"),
    ] {
        let source = own(&format!("  on_error {name} do |e|\n  end\n"), types);
        wrong(&source, name, &[words]);
    }
}

#[test]
fn own_and_the_one_that_waited() {
    let shop = "actor Shop\n  def sell : Int\n    One.fail(0)\n  end\nend\n";
    let code = format!("{COMMON}{shop}Shop.spawn.sell rescue 0");
    check(
        &own(OF_ONE, &code),
        "own One a.dzg:3:5 division by zero\ncommon Shop\n",
        0,
    );
}

#[test]
fn own_for_all_its_errors() {
    let source = format!(
        "{NOT_FOUND}actor Job\n  n : Int = 0\n  def find : Int raises NotFound\n    raise \
         NotFound.new(id: 7)\n  end\n  def go : Int\n    after 1.seconds do\n      [1][5]\n    end\n    \
         1\n  end\n  def on_stop\n    1 / 0\n  end\nend\n{COMMON}supervisor Root\n  on_error Job do \
         |e|\n    puts \"own #{{e.message}}\"\n  end\nend\njob = Job.spawn\njob.async.find\njob.go"
    );
    let ran = run_timed(&source, "");
    let lines: Vec<&str> = ran.out.lines().collect();
    assert_eq!(lines.len(), 3, "{}\n{}", ran.out, ran.log);
    assert!(
        lines[0].contains("own ") && lines[0].contains("NotFound"),
        "{}",
        ran.out
    );
    assert!(lines[1].contains("own there is no element"), "{}", ran.out);
    assert!(lines[2].ends_with("own division by zero"), "{}", ran.out);
    assert_eq!(code_of(ran.stop, &source), 0);
}

#[test]
fn without_the_common_one() {
    let code = "Two.fail(0) rescue 0\nOne.fail(0) rescue 0\n1 / 0";
    let log = check(
        &own(OF_ONE, code),
        "own One a.dzg:3:5 division by zero\n",
        1,
    );
    assert_eq!(count(&log, "actor down"), 2, "{log}");
}

#[test]
fn error_inside_its_own() {
    let root = "  on_error One do |e|\n    1 / 0\n  end\n";
    let log = check(&own(root, &format!("{COMMON}One.fail(0) rescue 0")), "", 0);
    assert_eq!(count(&log, "on_error failed"), 1, "{log}");
}

/// The program stops with another error, and it is not from an actor.
#[test]
fn own_and_too_many_falls() {
    let root = format!("  limit 1, within: 60.seconds\n{OF_ONE}");
    let told = "own One a.dzg:3:5 division by zero\n";
    let code = format!("{COMMON}One.fail(0) rescue 0\nOne.fail(0) rescue 0\nputs \"never\"");
    let log = check(&own(&root, &code), &format!("{told}{told}common -\n"), 1);
    assert_eq!(count(&log, "2 times in 60 seconds"), 1, "{log}");
}

/// The fall stops the program, and nobody hears about it twice.
#[test]
fn own_and_an_uncaught_fall() {
    let told = "own One a.dzg:3:5 division by zero\n";
    let log = check(&own(OF_ONE, &format!("{COMMON}One.fail(0)")), told, 1);
    assert_eq!(count(&log, "ActorDown"), 1, "{log}");
}

#[test]
fn blocks_and_lambdas_in_its_own() {
    let root = "  on_error One do |e|\n    add = ->(x : Int) { x + 1 }\n    [1, 2].each { |x| puts \
                add.call(x) }\n  end\n";
    check(&own(root, "One.fail(0) rescue 0"), "2\n3\n", 0);
}

/// A second name of a type works in the body too.
#[test]
fn second_name_of_a_type() {
    check(
        "type Numbers = Array(Int)\non_error do |e|\n  all : Numbers = [1, 2]\n  puts all.size\nend\n1 / 0",
        "2\n",
        1,
    );
}

/// The second name can stand for the actor and in the body.
#[test]
fn second_names_in_a_supervisor() {
    let root = "  on_error First do |e|\n    all : Numbers = [1, 2]\n    puts all.size\n  end\n";
    let code = "type First = One\ntype Numbers = Array(Int)\nOne.fail(0) rescue 0";
    check(&own(root, code), "2\n", 0);
}
