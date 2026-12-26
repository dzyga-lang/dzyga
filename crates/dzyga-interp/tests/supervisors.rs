//! `supervisor Root`: who starts, who answers in a `pool`, and what happens after a fall.

use std::cell::{Cell, RefCell};
use std::io::{self, Read};
use std::time::Duration;

use dzyga_interp::{Env, Sequences, Settings, Stop, TestEnv, run_at, run_before_worker, run_test};
use dzyga_ir::{Program, lower_files, lower_tests};
use dzyga_syntax::{Error, Sources, parse, parse_one};

mod common;

use common::check_dynamic;

/// The output, the log and the code with the text where it stopped.
type Ran = (String, String, Option<(String, String)>);

fn compile(files: &[(&str, &str)]) -> (Sources, Result<Program, Vec<Error>>) {
    let mut sources = Sources::one("Spinfile", "dzyga \"0.1\"\n");
    for (name, text) in files {
        sources.add(*name, *text);
    }
    let code = sources.files()[1..].iter();
    let trees: Vec<_> = code
        .map(|file| parse_one(&file.text, file.start).unwrap_or_else(|e| panic!("{e:?}")))
        .collect();
    let main = files.iter().position(|(name, _)| *name == "main.dzg");
    let program = lower_files(&trees, main.unwrap(), &sources).checked();
    (sources, program)
}

/// The time goes only here: each `gets` lasts this many seconds.
struct Slow<'a> {
    now: &'a Cell<Duration>,
    seconds: u64,
}

impl Read for Slow<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.now
            .set(self.now.get() + Duration::from_secs(self.seconds));
        buffer[0] = b'\n';
        Ok(1)
    }
}

fn ran_files(files: &[(&str, &str)], seconds: u64) -> Ran {
    let (sources, program) = compile(files);
    let program = program.unwrap_or_else(|e| panic!("{}", e[0].render(&sources)));
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    let now = Cell::new(Duration::ZERO);
    let env = Env {
        sources: &sources,
        settings: &Settings::default(),
        args: Vec::new(),
        input: &mut Slow { now: &now, seconds },
        out: &mut out,
        errors: &mut errors,
    };
    let stop = run_at(&program, env, None, Some(&|| now.get())).err();
    let stop = stop.map(|stop| match stop {
        Stop::Panic(e) | Stop::Raised(e) => (sources.text(e.span).into(), e.message),
        stop => panic!("{stop:?}"),
    });
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (text(out), text(errors), stop)
}

fn ran(source: &str) -> Ran {
    ran_files(&[("main.dzg", source)], 0)
}

/// Gives the log.
#[track_caller]
fn check(source: &str, expected: &str) -> String {
    let (out, log, stop) = ran(source);
    assert_eq!((out.as_str(), stop), (expected, None), "{source}\n{log}");
    log
}

/// The program prints this and stops at this code.
#[track_caller]
fn check_stops((out, _, stop): Ran, expected: &str, place: &str, words: &[&str]) {
    let (code, message) = stop.unwrap_or_else(|| panic!("it did not stop: {out}"));
    let got = (out.as_str(), code.as_str());
    assert_eq!(got, (expected, place), "{message}");
    for word in words {
        assert!(message.contains(word), "{message}");
    }
}

/// The program has one error before the run: at the last such code, with these words.
#[track_caller]
fn check_error(source: &str, place: &str, words: &[&str]) {
    let (sources, program) = compile(&[("main.dzg", source)]);
    let errors = program.expect_err(source);
    let [error] = &errors[..] else {
        panic!("{source}\n{errors:?}");
    };
    let start = source.rfind(place).unwrap();
    let file = &sources.files()[1];
    let got = (error.span.start - file.start, sources.text(error.span));
    assert_eq!(got, (start, place), "{source}\n{error:?}");
    for word in words {
        assert!(error.message.contains(word), "{source}\n{error:?}");
    }
}

/// An actor that prints its name when it starts, counts and falls.
fn loud(kind: &str, name: &str) -> String {
    format!(
        "{kind} {name}\n  n : Int = 0\n  def on_start\n    puts \"{name}\"\n  end\n  \
         def add : Int\n    self.n += 1\n  end\n  def fail : Int\n    1 / 0\n  end\nend\n"
    )
}

/// The same without printing.
fn quiet(kind: &str, name: &str) -> String {
    let print = format!("  def on_start\n    puts \"{name}\"\n  end\n");
    loud(kind, name).replace(&print, "")
}

fn root(lines: &str) -> String {
    format!("supervisor Root\n  {}\nend\n", lines.replace("; ", "\n  "))
}

/// `single actor A`, `B` and `C` that print their names.
fn three() -> String {
    ["A", "B", "C"]
        .map(|name| loud("single actor", name))
        .concat()
}

fn records(log: &str) -> usize {
    log.matches("actor down").count()
}

// Declaration

#[test]
fn second_root() {
    let one = root("restart :one");
    check_error(&format!("{one}{one}"), "Root", &["`Root`", "already"]);
    let class = format!("{one}class Root\nend");
    check_error(&class, "Root", &["`Root`", "already"]);
    let files = [("lib/a.dzg", &*one), ("main.dzg", &*one)];
    let errors = compile(&files).1.unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].message.contains("`Root`"), "{errors:?}");
}

#[test]
fn root_is_not_a_value() {
    for declared in ["", &root("restart :one")] {
        check_error(&format!("{declared}x = Root"), "Root", &["`Root.spawn("]);
        let source = format!("{declared}Root.stop");
        let errors = compile(&[("main.dzg", &source)]).1.unwrap_err();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].message.contains("`Root.spawn("), "{errors:?}");
    }
    let source = format!("{}def f(a : Root)\nend", root("restart :one"));
    check_error(&source, "Root", &["not a type"]);
}

#[test]
fn an_actor_has_one_line() {
    let actors = quiet("single actor", "Metrics") + &quiet("actor", "Mailer");
    let twice = actors.clone() + &root("child Metrics; child Metrics");
    check_error(&twice, "Metrics", &["already"]);
    let twice = actors + &root("pool Mailer, size: 2; pool Mailer, size: 2");
    check_error(&twice, "Mailer", &["already"]);
}

// `child`

#[test]
fn child_from_a_module_of_another_file() {
    let shop = format!("module Shop\n{}end", loud("single actor", "Stock"));
    let main = format!("puts \"a\"\n{}puts \"b\"", root("child Shop::Stock"));
    let (out, _, stop) = ran_files(&[("lib/shop.dzg", &shop), ("main.dzg", &main)], 0);
    assert_eq!((&*out, stop), ("a\nStock\nb\n", None));
}

#[test]
fn child_is_a_main_actor_too() {
    check(&(loud("main actor", "Ui") + &root("child Ui")), "Ui\n");
}

#[test]
fn child_is_not_an_ordinary_actor() {
    let source = quiet("actor", "Account") + &root("child Account");
    check_error(&source, "Account", &["`single actor`", "`Root.spawn("]);
}

#[test]
fn only_actors_are_in_a_supervisor() {
    for line in ["child User", "pool User, size: 2"] {
        let source = format!("class User\nend\n{}", root(line));
        check_error(&source, "User", &["a class"]);
        check_error(&root(line), "User", &["no actor"]);
    }
}

// `pool`

#[test]
fn wrong_actor_in_a_pool() {
    let pool = root("pool Mailer, size: 2");
    let single = quiet("single actor", "Mailer") + &pool;
    check_error(&single, "Mailer", &["`single actor`"]);
    let field = format!("actor Mailer\n  host : String\nend\n{pool}");
    check_error(&field, "Mailer", &["`host`", "default value"]);
    let method = format!("actor Mailer\n  def self.open : Int\n    1\n  end\nend\n{pool}");
    check_error(&method, "Mailer", &["`def self.open`"]);
}

#[test]
fn spawn_makes_a_separate_actor() {
    let source = quiet("actor", "Mailer")
        + &root("pool Mailer, size: 1")
        + "m = Mailer.spawn\nm.add\nputs m.add\nputs Mailer.add\nputs m.add";
    check(&source, "2\n1\n3\n");
}

const MAILER: &str = "error NotFound
end
actor Mailer
  limit : Int = 1
  def [](key : String) : Int
    key.size
  end
  def +(n : Int) : Int
    limit + n
  end
  def limit=(value : Int)
    limit = value
  end
  def limit : Int
    limit
  end
  def find(key : String) : Int raises NotFound
    raise NotFound if key == \"\"
    7
  end
end
supervisor Root
  pool Mailer, size: 2
end
";

#[test]
fn calls_of_a_pool() {
    let code = "puts Mailer[\"abc\"]\nMailer.limit = 5\nputs Mailer.limit, Mailer + 1\n\
                puts (try Mailer.find(\"a\"))\nputs Mailer.async.limit.await";
    check(&format!("{MAILER}{code}"), "3\n5\n6\n7\n5\n");
    let (_, program) = compile(&[(
        "main.dzg",
        &format!("{MAILER}def f\n  Mailer.find(\"a\")\nend"),
    )]);
    let errors = program.unwrap_err();
    assert!(
        errors[0].message.contains("`raises NotFound`"),
        "{errors:?}"
    );
}

#[test]
fn name_of_a_pool_is_not_a_value() {
    for code in ["m = Mailer", "puts Mailer", "x = [Mailer]"] {
        let source = format!("{MAILER}{code}");
        check_error(&source, "Mailer", &["`pool`", "`Mailer.name(...)`"]);
    }
}

#[test]
fn pool_from_a_dynamic_file() {
    let source = quiet("actor", "Mailer") + &root("pool Mailer, size: 2");
    check_dynamic(&(source + "puts Mailer.add\nputs Mailer.add"), "1\n2\n");
}

// Who answers

#[test]
fn free_one_answers_again() {
    let source = quiet("actor", "Mailer") + &root("pool Mailer, size: 2");
    check(&(source + "puts Mailer.add\nputs Mailer.add"), "1\n2\n");
}

#[test]
fn another_one_answers_when_the_first_is_busy() {
    let source = "actor Mailer\n  n : Int = 0\n  def send : Int\n    self.n += 1\n  end\n  \
                  def twice : Int\n    self.n += 10\n    Mailer.send\n  end\nend\n"
        .to_string()
        + &root("pool Mailer, size: 2");
    check(&(source + "puts Mailer.twice\nputs Mailer.send"), "1\n11\n");
}

#[test]
fn all_are_busy() {
    let source = "single actor Shop\n  def go : Int\n    Mailer.send\n  end\nend\nactor Mailer\n  \
                  def send : Int\n    Mailer.go\n  end\n  def go : Int\n    Mailer.send\n  end\nend\n"
        .to_string()
        + &root("pool Mailer, size: 2")
        + "Shop.go";
    check_stops(ran(&source), "", "Mailer", &["Mailer", "busy"]);
}

#[test]
fn another_one_answers_when_the_first_is_down() {
    let source = quiet("actor", "Mailer")
        + &root("pool Mailer, size: 2")
        + "Mailer.add\ndef go : Int raises ActorDown\n  try Mailer.fail\nfinally\n  puts (Mailer.add rescue -1)\nend\n\
           puts (go rescue 0)\nputs Mailer.add";
    check(&source, "1\n0\n1\n");
}

#[test]
fn queue_of_a_pool() {
    let source = quiet("actor", "Mailer")
        + &root("pool Mailer, size: 2")
        + "all = (1..4).map { |i| Mailer.async.add }\nputs all.map { |one| one.await }";
    check(&source, "[1, 1, 2, 2]\n");
}

/// `slow` lasts for 10 seconds, so its answer is late.
fn slow(kind: &str, name: &str) -> String {
    quiet(kind, name).replace(
        "  def fail",
        "  def slow : Int\n    self.n += 10\n    gets rescue nil\n    n\n  end\n  def fail",
    )
}

#[test]
fn late_one_is_not_free() {
    let start = slow("actor", "Mailer");
    let code = "puts (Mailer.slow rescue -1)\nputs Mailer.add\nputs Mailer.within(9.seconds).add";
    let two = format!("{start}{}{code}", root("pool Mailer, size: 2"));
    let ran = |source: &str| {
        let (out, _, stop) = ran_files(&[("main.dzg", source)], 10);
        assert_eq!(stop, None, "{source}");
        out
    };
    assert_eq!(ran(&two), "-1\n1\n2\n");
    // There is nobody else, so it ends the old message first.
    let one = format!("{start}{}{code}", root("pool Mailer, size: 1"));
    assert_eq!(ran(&one), "-1\n11\n12\n");
}

// The start

#[test]
fn starts_in_the_order_of_lines() {
    let source = loud("single actor", "A")
        + &loud("single actor", "B")
        + &loud("actor", "C")
        + "puts \"a\"\n"
        + &root("child B; pool C, size: 2; child A")
        + "puts \"b\"";
    check(&source, "a\nB\nC\nC\nA\nb\n");
}

#[test]
fn supervisor_of_another_file_starts_first() {
    let other = three() + &root("child B; child A");
    let files = [("lib/root.dzg", &*other), ("main.dzg", "puts \"main\"")];
    let (out, _, stop) = ran_files(&files, 0);
    // `C` is not in `Root`, so it starts by itself.
    assert_eq!((&*out, stop), ("C\nB\nA\nmain\n", None));
}

#[test]
fn starts_at_an_earlier_call() {
    let source = loud("single actor", "A")
        + &loud("actor", "C")
        + "puts A.add, C.add\nputs \"-\"\n"
        + &root("child A; pool C, size: 2")
        + "puts \"-\"";
    check(&source, "A\nC\n1\n1\n-\nC\n-\n");
}

#[test]
fn broken_start_stops_the_program() {
    let actor = "actor Mailer\n  n : Int = 0\n  def on_start\n    n = 1 / 0\n  end\n  \
                 def add : Int\n    n\n  end\nend\n";
    let pool = root("pool Mailer, size: 2");
    check_stops(ran(&format!("{actor}{pool}")), "", "1 / 0", &["division"]);
    let source = format!("{actor}puts (Mailer.add rescue 0)\n{pool}");
    check_stops(ran(&source), "", "1 / 0", &["division"]);
    let single = actor.replace("actor", "single actor");
    let source = format!("{single}{}", root("child Mailer"));
    check_stops(ran(&source), "", "1 / 0", &["division"]);
}

// `limit`

/// `Metrics` falls twice, and between the falls there are so many seconds.
fn two_falls(limit: &str, seconds: u64) -> Ran {
    let source = quiet("single actor", "Metrics")
        + &root(&format!("limit {limit}.seconds; child Metrics"))
        + "puts (Metrics.fail rescue 0)\ntry gets\nputs (Metrics.fail rescue 0)\nputs Metrics.add";
    ran_files(&[("main.dzg", &source)], seconds)
}

#[test]
fn own_limit() {
    let words = &["`Metrics`", "2 times in 60 seconds"];
    check_stops(two_falls("1, within: 60", 50), "0\n", "1 / 0", words);
}

#[test]
fn old_falls_are_forgotten() {
    let (out, _, stop) = two_falls("1, within: 2", 3);
    assert_eq!((&*out, stop), ("0\n0\n1\n", None));
}

#[test]
fn never_starts_again() {
    let words = &["`Metrics`", "1 time in 5 seconds"];
    check_stops(two_falls("0, within: 5", 0), "", "1 / 0", words);
}

#[test]
fn limit_is_for_every_single_actor() {
    let source = quiet("single actor", "Cache")
        + &root("limit 1, within: 5.seconds")
        + "puts (Cache.fail rescue 0)\nputs (Cache.fail rescue 0)";
    let words = &["`Cache`", "2 times in 5 seconds"];
    check_stops(ran(&source), "0\n", "1 / 0", words);
}

#[test]
fn each_one_in_a_pool_has_its_own_count() {
    // The second one falls inside the message of the first one.
    let source = "actor Mailer\n  n : Int = 0\n  def add : Int\n    self.n += 1\n  end\n  \
                  def fail : Int\n    1 / 0\n  end\n  def both : Int\n    puts (Mailer.fail rescue 0)\n    \
                  1 / 0\n  end\nend\n"
        .to_string()
        + &root("limit 1, within: 5.seconds; pool Mailer, size: 2")
        + "puts (Mailer.both rescue 0)\nputs Mailer.async.add.await, Mailer.add";
    let log = check(&source, "0\n0\n1\n2\n");
    assert_eq!(records(&log), 2, "{log}");
}

#[test]
fn limit_is_not_for_actors_of_others() {
    let source = quiet("actor", "Calc")
        + &root("limit 0, within: 5.seconds")
        + "calc = Calc.spawn\ncalc.add\nputs (calc.fail rescue 0)\nputs calc.add";
    check(&source, "0\n1\n");
}

// `restart`

/// The actors have counted once, then `B` falls, and all count again.
fn fall_of_b(lines: &str) -> String {
    three()
        + &root(lines)
        + "A.add\nB.add\nC.add\nputs \"-\"\nputs (B.fail rescue 0)\nputs A.add, B.add, C.add"
}

#[test]
fn restart_one() {
    for restart in ["", "restart :one; "] {
        let source = fall_of_b(&format!("{restart}child A; child B; child C"));
        check(&source, "A\nB\nC\n-\nB\n0\n2\n1\n2\n");
    }
}

#[test]
fn restart_all() {
    let source = fall_of_b("restart :all; child A; child B; child C");
    let log = check(&source, "A\nB\nC\n-\nA\nB\nC\n0\n1\n1\n1\n");
    assert_eq!(records(&log), 1, "{log}");
    assert!(log.contains("name=\"B\""), "{log}");
}

#[test]
fn restart_rest() {
    let source = fall_of_b("restart :rest; child A; child B; child C");
    check(&source, "A\nB\nC\n-\nB\nC\n0\n2\n1\n1\n");
}

/// Both actors of the pool have counted, then the first one falls.
fn fall_in_a_pool(restart: &str) -> String {
    loud("actor", "P")
        + &loud("single actor", "A")
        + &root(&format!("restart {restart}; pool P, size: 2; child A"))
        + "all = (1..2).map { |i| P.async.add }\nall.each { |one| one.await }\nA.add\nputs \"-\"\n\
           puts (P.fail rescue 0)\nmore = (1..2).map { |i| P.async.add }\n\
           puts more.map { |one| one.await }, A.add"
}

#[test]
fn restart_rest_in_a_pool() {
    check(&fall_in_a_pool(":rest"), "P\nP\nA\n-\nP\nA\n0\n[1, 2]\n1\n");
}

#[test]
fn restart_all_in_a_pool() {
    check(
        &fall_in_a_pool(":all"),
        "P\nP\nA\n-\nP\nP\nA\n0\n[1, 1]\n1\n",
    );
}

#[test]
fn restart_is_only_for_the_lines() {
    let source = quiet("single actor", "A")
        + &quiet("single actor", "D")
        + &quiet("actor", "Cart")
        + &root("restart :all; child A")
        + "cart = Root.spawn(Cart)\nA.add\nD.add\ncart.add\nputs (A.fail rescue 0)\n\
           puts D.add, cart.add, A.add\nputs (D.fail rescue 0)\nputs A.add, cart.add";
    check(&source, "0\n2\n2\n1\n0\n2\n3\n");
}

// Neighbours

#[test]
fn neighbour_waited_for_the_fallen() {
    let source = "single actor A\n  n : Int = 0\n  def add : Int\n    self.n += 1\n  end\n  \
                  def run : Int\n    B.fail rescue 0\n  end\nend\n"
        .to_string()
        + &quiet("single actor", "B")
        + &root("restart :all; child A; child B")
        + "A.add\nB.add\nputs (A.run rescue -1)\nputs A.add, B.add";
    let log = check(&source, "-1\n1\n1\n");
    assert_eq!(records(&log), 2, "{log}");
    assert!(
        log.contains("name=\"A\"") && log.contains("name=\"B\""),
        "{log}"
    );
}

#[test]
fn neighbour_does_not_answer_before_rescue() {
    let source = quiet("single actor", "A")
        + &quiet("single actor", "B")
        + &root("restart :all; child A; child B")
        + "def go : Int raises ActorDown\n  try B.fail\nfinally\n  puts (A.add rescue 0)\nend\nputs (go rescue -1)\n\
           puts A.add";
    let log = check(&source, "0\n-1\n1\n");
    assert_eq!(records(&log), 1, "{log}");
}

#[test]
fn fall_at_the_restart() {
    // The table remembers how many times `A` has started.
    let source = "shared Starts : Table(String, Int)\nsingle actor A\n  n : Int = 0\n  def on_start\n    \
                  count = (Starts[\"a\"] ?? 0) + 1\n    Starts[\"a\"] = count\n    puts \"A #{count}\"\n    \
                  n = 1 / (count - 2)\n  end\n  def fail : Int\n    1 / 0\n  end\nend\n"
        .to_string()
        + &loud("single actor", "B")
        + &root("restart :rest; child A; child B")
        + "puts (A.fail rescue 0)\nputs B.add";
    let log = check(&source, "A 1\nB\nA 2\nA 3\nB\n0\n1\n");
    assert_eq!(records(&log), 2, "{log}");
}

#[test]
fn actors_of_a_neighbour_stop() {
    let source = quiet("actor", "Cart")
        + "single actor A\n  carts : Array(Cart) = []\n  def on_start\n    carts << Cart.spawn\n  \
           end\n  def cart : Cart\n    carts[0]\n  end\nend\n"
        + &quiet("single actor", "B")
        + &root("restart :all; child A; child B")
        + "old = A.cart\nputs old.add\nputs (B.fail rescue 0)\nputs (old.add rescue -1)\n\
           puts A.cart.add\nold.add";
    let ran = ran(&source);
    check_stops(ran, "1\n0\n-1\n1\n", "old.add", &["Cart has stopped"]);
}

#[test]
fn queue_of_a_neighbour_stays() {
    let source = quiet("single actor", "A")
        + &quiet("single actor", "B")
        + &root("restart :all; child A; child B")
        + "A.add\nanswer = A.async.add\nputs (B.fail rescue 0)\nputs answer.await";
    check(&source, "0\n1\n");
}

#[test]
fn late_message_of_a_neighbour_is_lost() {
    let source = slow("single actor", "A")
        + &quiet("single actor", "B")
        + &root("restart :all; child A; child B")
        + "late = A.async.slow\nputs (late.await rescue -1)\nputs (B.fail rescue 0)\n\
           begin\n  puts late.await\nrescue e : ActorDown\n  puts \"down\"\nend\nputs A.add";
    let (out, log, stop) = ran_files(&[("main.dzg", &source)], 10);
    assert_eq!((&*out, stop), ("-1\n0\ndown\n1\n", None), "{log}");
}

#[test]
fn fall_from_the_queue() {
    let source = three()
        + &root("restart :rest; child A; child B; child C")
        + "A.add\nC.add\nputs \"-\"\nputs (B.async.fail.await rescue 0)\nputs A.add, C.add";
    let log = check(&source, "A\nB\nC\n-\nB\nC\n0\n2\n1\n");
    assert_eq!(records(&log), 1, "{log}");
}

#[test]
fn fall_of_an_owned_actor_reaches_the_neighbours() {
    // `Cart` falls too many times, so its owner `A` falls too, and `B` starts again with it.
    let source = quiet("actor", "Cart")
        + "single actor A\n  carts : Array(Cart) = []\n  def on_start\n    carts << Cart.spawn\n    \
           puts \"A\"\n  end\n  def cart : Cart\n    carts[0]\n  end\nend\n"
        + &loud("single actor", "B")
        + &root("restart :rest; child A; child B")
        + "B.add\ncart = A.cart\nputs \"-\"\n(1..4).each { |i| puts (cart.fail rescue 0) }\nputs B.add";
    check(&source, "A\nB\n-\n0\n0\n0\nA\nB\n0\n1\n");
}

// `Root.spawn`

#[test]
fn lives_longer_than_the_one_who_started_it() {
    let source = quiet("actor", "Cart")
        + "actor Shop\n  def cart : Cart\n    Root.spawn(Cart)\n  end\n  def fail : Int\n    1 / 0\n  \
           end\nend\nshop = Shop.spawn\ncart = shop.cart\ncart.add\nputs (shop.fail rescue 0)\n\
           puts cart.add";
    check(&source, "0\n2\n");
}

#[test]
fn limit_of_a_spawned_actor() {
    let source = quiet("actor", "Account").replace("def add", "def total")
        + "acc = Root.spawn(Account)\n(1..4).each { |i| puts (acc.fail rescue 0) }\nbegin\n  \
           puts acc.total\nrescue e : ActorDown\n  puts e.message\nend\nputs \"on\"";
    let (out, log, stop) = ran(&source);
    assert_eq!(stop, None, "{log}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[..4], ["0"; 4]);
    assert!(lines[4].contains("Account"), "{out}");
    assert_eq!(lines[5..], ["on"]);
    let last = log.lines().rfind(|line| line.contains("actor down"));
    let last = last.unwrap();
    assert!(last.contains("4 times in 5 seconds"), "{log}");
    assert!(last.contains("will not start again"), "{log}");
    assert_eq!(records(&log), 4, "{log}");
}

#[test]
fn spawned_actor_did_not_start() {
    let source = "actor Account\n  n : Int = 0\n  def on_start\n    n = 1 / 0\n  end\nend\n\
                  acc = Root.spawn(Account) rescue nil\nputs (acc ? 1 : 0)\nputs \"on\"";
    check(source, "0\non\n");
}

#[test]
fn wrong_spawn() {
    let start = quiet("single actor", "Metrics") + "class User\nend\n";
    let cases = [
        ("Root.spawn", None),
        ("Root.spawn(5)", Some("5")),
        ("Root.spawn(User)", Some("User")),
        ("Root.spawn(Metrics)", Some("Metrics")),
    ];
    for (code, place) in cases {
        let source = format!("{start}{code}");
        let (sources, program) = compile(&[("main.dzg", &source)]);
        let errors = program.expect_err(code);
        assert_eq!(errors.len(), 1, "{code}: {errors:?}");
        assert!(errors[0].message.contains("actor"), "{code}: {errors:?}");
        if let Some(place) = place {
            assert_eq!(sources.text(errors[0].span), place, "{errors:?}");
        }
    }
}

#[test]
fn fields_of_a_spawned_actor() {
    let account = "actor Account\n  balance : Int\nend\n";
    for args in ["balance: \"5\"", ""] {
        let message = |code: String| {
            let errors = compile(&[("main.dzg", &format!("{account}{code}"))]).1;
            let errors = errors.unwrap_err();
            assert_eq!(errors.len(), 1, "{errors:?}");
            errors[0].message.clone()
        };
        let own = message(format!("Account.spawn({args})"));
        let root = message(format!("Root.spawn(Account, {args})").replace(", )", ")"));
        assert_eq!(root.replace("Root.spawn", "Account.spawn"), own);
    }
}

// The ordinary `Root`

#[test]
fn nobody_declared_root() {
    let source = "actor Account\n  balance : Int\n  def total : Int\n    balance\n  end\nend\n\
                  acc = Root.spawn(Account, balance: 5)\nputs acc.total";
    check(source, "5\n");
    check_dynamic(source, "5\n");
}

#[test]
fn own_root() {
    let source =
        "class Root\n  def self.spawn(n : Int) : Int\n    n + 1\n  end\nend\nputs Root.spawn(5)";
    check(source, "6\n");
    let source = source.replace("class", "module").replace("self.", "");
    check(&source, "6\n");
}

// Tests

/// The output, the log and failures of each test. All of them run in this process.
fn tests(source: &str) -> Vec<(String, String, Vec<String>)> {
    let sources = Sources::one("a.dzg", source);
    let program = lower_tests(&parse(source).unwrap()).checked();
    let program = program.unwrap_or_else(|e| panic!("{}", e[0].render(&sources)));
    let one = |run: &dyn Fn(TestEnv) -> io::Result<()>| {
        let (mut out, mut log) = (Vec::new(), Vec::new());
        let failed = RefCell::new(Vec::new());
        run(TestEnv {
            sources: &sources,
            settings: &Settings::default(),
            out: &mut out,
            errors: &mut log,
            sequences: &mut Sequences::default(),
            failed: &mut |error| {
                failed.borrow_mut().push(error.message);
                Ok(())
            },
        })
        .unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (text(out), text(log), failed.into_inner())
    };
    if !program.before_worker.is_empty() {
        let (out, _, failed) = one(&|env| run_before_worker(&program, 1, env));
        assert_eq!((&*out, failed), ("P\n", Vec::new()));
    }
    let count = program.tests.len();
    (0..count)
        .map(|test| one(&|env| run_test(&program, test, env)))
        .collect()
}

#[test]
fn each_test_has_its_own() {
    let test = "do\n  assert P.add == 1\nend\n";
    let source = loud("single actor", "A")
        + &loud("actor", "P")
        + &root("child A; pool P, size: 3")
        + "test_setup do\n  before_worker do |number|\n    P.add\n  end\nend\n"
        + &format!("test \"a\" {test}test \"b\" {test}");
    let passed = ("P\n".to_string(), String::new(), Vec::new());
    assert_eq!(tests(&source), [passed.clone(), passed]);
}

#[test]
fn restart_in_a_test() {
    let source = three()
        + &root("restart :all; child A; child B")
        + "test \"a\" do\n  B.add\n  puts (B.fail rescue 0)\n  assert B.add == 1\nend";
    let found = tests(&source);
    assert_eq!(
        (&*found[0].0, found[0].2.len()),
        ("B\nB\n0\n", 0),
        "{found:?}"
    );
}

#[test]
fn limit_in_a_test() {
    let source = quiet("single actor", "A")
        + &root("limit 0, within: 5.seconds; child A")
        + "test \"a\" do\n  A.fail rescue 0\nend";
    let found = tests(&source);
    assert!(found[0].2[0].contains("1 time in 5 seconds"), "{found:?}");
}
