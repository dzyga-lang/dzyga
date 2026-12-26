//! `single actor` and `main actor`: the name, the start, the owner and tests.

use std::cell::RefCell;
use std::io;
use std::time::Duration;

use dzyga_interp::{Env, Sequences, Stop, TestEnv, run, run_at, run_before_worker, run_test};
use dzyga_ir::{Program, lower, lower_files, lower_tests};
use dzyga_syntax::{Error, Sources, parse, parse_one};

mod common;

use common::{check_dynamic, check_dynamic_panic};

const METRICS: &str = "error NotFound
end
single actor Metrics
  count : Int = 0
  limit : Int = 1
  def add : Int
    self.count += 1
    count
  end
  def twice : Int
    Metrics.add
    add
  end
  def fail : Int
    1 / 0
  end
  def [](key : String) : Int
    key.size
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
";

/// The output, the log and the code with the text where it stopped.
type Ran = (String, String, Option<(String, String)>);

fn launch(program: &Program, source: &str) -> Ran {
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    let env = Env {
        sources: &Sources::one("a.dzg", source),
        settings: &dzyga_interp::Settings::default(),
        args: Vec::new(),
        input: &mut io::empty(),
        out: &mut out,
        errors: &mut errors,
    };
    let stop = run_at(program, env, None, Some(&|| Duration::ZERO)).err();
    let stop = stop.map(|stop| match stop {
        Stop::Panic(e) | Stop::Raised(e) => (source[e.span.start..e.span.end].into(), e.message),
        stop => panic!("{source}\n{stop:?}"),
    });
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (text(out), text(errors), stop)
}

fn ran(source: &str) -> Ran {
    let program = lower(&parse(source).unwrap()).checked();
    let program = program
        .unwrap_or_else(|errors| panic!("{}", errors[0].render(&Sources::one("a.dzg", source))));
    launch(&program, source)
}

#[track_caller]
fn check(source: &str, expected: &str) {
    let (out, _, stop) = ran(source);
    assert_eq!((out.as_str(), stop), (expected, None), "{source}");
}

fn metrics(code: &str) -> String {
    format!("{METRICS}{code}\n")
}

/// The program prints this and stops at this code. Gives the log.
#[track_caller]
fn check_stops(source: &str, expected: &str, place: &str, words: &[&str]) -> String {
    let (out, log, stop) = ran(source);
    let (code, message) = stop.unwrap_or_else(|| panic!("{source}\n{out}"));
    let got = (out.as_str(), code.as_str());
    assert_eq!(got, (expected, place), "{source}\n{message}");
    for word in words {
        assert!(message.contains(word), "{source}\n{message}");
    }
    log
}

/// The program has one error before the run: at the last such code, with these words.
#[track_caller]
fn check_error(source: &str, place: &str, words: &[&str]) {
    let errors = lower(&parse(source).unwrap()).checked();
    let errors = errors.expect_err(source);
    let [error] = &errors[..] else {
        panic!("{source}\n{errors:?}");
    };
    let start = source.rfind(place).unwrap();
    let span = error.span;
    let got = (span.start, &source[span.start..span.end]);
    assert_eq!(got, (start, place), "{source}\n{error:?}");
    for word in words {
        assert!(error.message.contains(word), "{source}\n{error:?}");
    }
}

/// An actor that prints `start` when it starts.
fn loud(name: &str, body: &str) -> String {
    format!(
        "single actor {name}\n  n : Int = 0\n{body}\n  def add : Int\n    self.n += 1\n  end\nend\n"
    )
}

const START: &str = "  def on_start\n    puts \"start\"\n  end";
const BROKEN: &str = "  def on_start\n    n = 1 / 0\n  end";

// Declaration

#[test]
fn one_state_for_everybody() {
    let code = "def f : Int\n  Metrics.add\nend\nactor Other\n  def go : Int\n    Metrics.add\n  \
                end\nend\nputs Metrics.add, f, Other.spawn.go";
    check(&metrics(code), "1\n2\n3\n");
}

fn compile(files: &[(&str, &str)]) -> (Sources, Result<Program, Vec<Error>>) {
    let mut sources = Sources::one("Spinfile", "dzyga \"0.1\"\n");
    for (name, text) in files {
        sources.add(*name, *text);
    }
    let code = &sources.files()[1..];
    let trees = code
        .iter()
        .map(|file| parse_one(&file.text, file.start).unwrap());
    let trees: Vec<_> = trees.collect();
    let main = files.iter().position(|(name, _)| *name == "main.dzg");
    let program = lower_files(&trees, main.unwrap(), &sources).checked();
    (sources, program)
}

#[track_caller]
fn check_files(files: &[(&str, &str)], expected: &str) {
    let (sources, program) = compile(files);
    let program = program.unwrap_or_else(|e| panic!("{}", e[0].render(&sources)));
    let mut out = Vec::new();
    let env = Env {
        sources: &sources,
        settings: &dzyga_interp::Settings::default(),
        args: Vec::new(),
        input: &mut io::empty(),
        out: &mut out,
        errors: &mut io::sink(),
    };
    run(&program, env).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), expected);
}

#[test]
fn in_a_module_of_another_file() {
    let stock = loud("Stock", "").replace('\n', "\n  ");
    let shop = format!("module Shop\n  {stock}\n  def sell : Int\n    Stock.add\n  end\nend");
    check_files(
        &[
            ("lib/shop.dzg", &shop),
            ("main.dzg", "puts Shop::Stock.add\nputs Shop.sell"),
        ],
        "1\n2\n",
    );
}

#[test]
fn actors_of_other_files_start_first() {
    let metrics = loud("Metrics", START);
    let files = [("lib/metrics.dzg", &*metrics), ("main.dzg", "puts \"a\"")];
    check_files(&files, "start\na\n");
}

#[test]
fn each_field_needs_a_value() {
    let source = "single actor Metrics\n  name : String\nend";
    check_error(source, "name : String", &["`name`", "default value"]);
    check(
        "single actor A\n  lazy n : Int = 5\n  def n : Int\n    n\n  end\nend\nputs A.n",
        "5\n",
    );
}

#[test]
fn no_methods_of_the_type_itself() {
    let source = "single actor Metrics\n  def self.open : Int\n    1\n  end\nend";
    let errors = lower(&parse(source).unwrap()).checked().unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(source[errors[0].span.start..].starts_with("def self.open"));
    assert!(errors[0].message.contains("def self."), "{errors:?}");
}

#[test]
fn nobody_starts_it_by_hand() {
    for call in ["Metrics.spawn", "Metrics.new", "Metrics.spawn(count: 5)"] {
        check_error(&metrics(call), call, &["`Metrics`", "starts it itself"]);
    }
}

// The name

#[test]
fn calls_by_the_name() {
    let code = "puts Metrics[\"abc\"]\nMetrics.limit = 5\nMetrics.limit += 1\nputs Metrics.limit\n\
                puts try Metrics.find(\"a\")\nputs Metrics.find(\"a\")\nputs (Metrics.find(\"\") rescue 0)";
    check(&metrics(code), "3\n6\n7\n7\n0\n");
    let source = metrics("def f\n  Metrics.find(\"a\")\nend");
    check_error(&source, "Metrics.find(\"a\")", &["`raises NotFound`"]);
    let source = metrics("Metrics?.add");
    check_error(&source, "Metrics?.add", &["`Metrics.add`"]);
}

#[test]
fn name_is_a_reference() {
    let code = "def log(m : Metrics) : Int\n  m.add\nend\nm = Metrics\nputs m.add, log(Metrics), \
                Metrics.add\nputs m == Metrics\nputs \"#{Metrics}\"\nputs [Metrics]";
    check(&metrics(code), "1\n2\n3\ntrue\nMetrics\n[Metrics]\n");
    check_error(&metrics("X = Metrics"), "Metrics", &["`X`", "`Metrics`"]);
}

#[test]
fn fields_are_closed() {
    let source = metrics("puts Metrics.count");
    check_error(&source, "Metrics.count", &["`count`", "method"]);
    let source = metrics("Metrics.count = 5");
    check_error(&source, "Metrics.count", &["`count`"]);
}

#[test]
fn own_name_inside() {
    check(&metrics("puts Metrics.twice"), "2\n");
}

#[test]
fn from_a_dynamic_file() {
    check_dynamic(
        &metrics("puts Metrics.add\nm = Metrics\nputs m.add"),
        "1\n2\n",
    );
    check_dynamic_panic(
        &metrics("puts Metrics.count"),
        "Metrics.count",
        &["`count`"],
    );
}

#[test]
fn name_is_taken() {
    let second = metrics("single actor Metrics\nend");
    check_error(&second, "Metrics", &["`Metrics` already exists"]);
    let errors = lower(&parse(&metrics("Metrics = 5")).unwrap()).checked();
    let errors = errors.expect_err("the name is taken");
    assert!(errors[0].message.contains("`Metrics`"), "{errors:?}");
}

// The start

#[test]
fn starts_in_its_place() {
    let source = format!("puts \"a\"\n{}puts \"b\"", loud("Metrics", START));
    check(&source, "a\nstart\nb\n");
}

#[test]
fn starts_in_its_place_in_a_module() {
    let body = "    def on_start\n      puts LIMIT\n    end\n  end\n";
    let source = format!(
        "puts 1\nmodule Shop\n  LIMIT = 5\n  single actor Stock\n{body}end\nputs 2\n\
         internal single actor M\n  def on_start\n    puts 3\n  end\nend\nputs 4"
    );
    check(&source, "1\n5\n2\n3\n4\n");
}

#[test]
fn sees_constants_of_every_file() {
    let actor = "single actor A\n  def on_start\n    puts SIZE, Shop::LIMIT\n  end\nend";
    let constants = "SIZE = [1, 2].size\nmodule Shop\n  LIMIT = SIZE + 1\nend";
    check_files(
        &[
            ("lib/a.dzg", actor),
            ("lib/z.dzg", constants),
            ("main.dzg", "puts \"main\""),
        ],
        "2\n3\nmain\n",
    );
}

#[test]
fn sees_a_constant_above() {
    let body = "  def on_start\n    puts LIMIT\n  end";
    check(&format!("LIMIT = 5\n{}", loud("Metrics", body)), "5\n");
}

#[test]
fn starts_at_the_first_call() {
    let source = format!(
        "puts Metrics.add\n{}puts Metrics.add",
        loud("Metrics", START)
    );
    check(&source, "start\n1\n2\n");
}

#[test]
fn one_needs_another() {
    let body = "  def on_start\n    puts Store.add\n    puts \"cache\"\n  end";
    let source = loud("Cache", body) + &loud("Store", START) + "puts Store.add";
    check(&source, "start\n1\ncache\n2\n");
}

#[test]
fn circle_at_the_start() {
    let body = |other: &str| format!("  def on_start\n    {other}.add\n  end");
    let source = loud("A", &body("B")) + &loud("B", &body("A"));
    check_stops(&source, "", "A.add", &["DeadlockError: ", "`A` is busy"]);
}

// It has not started

#[test]
fn broken_start() {
    let log = check_stops(
        &format!("puts \"a\"\n{}puts \"b\"", loud("Metrics", BROKEN)),
        "a\n",
        "1 / 0",
        &["division by zero"],
    );
    assert_eq!(log.matches("actor down").count(), 1, "{log}");
}

#[test]
fn rescue_does_not_hide_a_broken_start() {
    let call =
        "begin\n  puts Metrics.add rescue 0\nfinally\n  puts \"finally\"\nend\nputs \"no\"\n";
    let source = format!("{call}{}", loud("Metrics", BROKEN));
    check_stops(&source, "finally\n", "1 / 0", &["division by zero"]);
    // The one who has called it falls too, and nobody catches that either.
    let shop =
        "actor Shop\n  def go : Int\n    Metrics.add\n  end\nend\nputs (Shop.spawn.go rescue 0)\n";
    let source = format!("{shop}{}", loud("Metrics", BROKEN));
    check_stops(&source, "", "1 / 0", &["division by zero"]);
}

#[test]
fn error_from_the_value_of_a_field() {
    let source = "error NotFound\nend\ndef load(n : Int) : Int raises NotFound\n  raise NotFound\n\
                  end\nsingle actor A\n  n : Int = try load(1)\n  def n : Int\n    n\n  end\nend";
    // An ordinary file does not let an error out of there at all.
    let program = common::dynamic(source);
    let (_, _, stop) = launch(&program, source);
    let (_, message) = stop.unwrap();
    assert!(message.starts_with("ActorError: "), "{message}");
    assert!(message.contains("NotFound"), "{message}");
}

#[test]
fn invariant_at_the_start() {
    let source = "single actor A\n  n : Int = 0\n  invariant n > 0\nend\nputs \"no\"";
    check_stops(source, "", "A", &["invariant n > 0"]);
}

// The owner

#[test]
fn starts_again_after_a_fall() {
    let code = "Metrics.add\nMetrics.add\nputs (Metrics.fail rescue 0)\nputs Metrics.add";
    check(&metrics(code), "0\n1\n");
}

#[test]
fn first_caller_is_not_the_owner() {
    // The call stands above the declaration, so `Shop` starts `Metrics`.
    let shop = "actor Shop\n  def go : Int\n    Metrics.add\n  end\n  def fail : Int\n    1 / 0\n  \
                end\nend\nshop = Shop.spawn\nputs shop.go\nputs (shop.fail rescue 0)\n\
                puts Metrics.add\n";
    check(&format!("{shop}{METRICS}puts Metrics.add"), "1\n0\n2\n3\n");
}

#[test]
fn limit() {
    let code = "(1..4).each { |i| puts (Metrics.fail rescue 0) }";
    let words = &["`Metrics`", "4 times in 5 seconds"];
    check_stops(&metrics(code), "0\n0\n0\n", "1 / 0", words);
}

#[test]
fn limit_inside_another_actor() {
    let code = "actor Shop\n  def run : Int\n    (1..4).each { |i| puts (Metrics.fail rescue 0) }\n    \
                5\n  end\nend\nputs (Shop.spawn.run rescue -1)";
    let words = &["`Metrics`", "4 times in 5 seconds"];
    check_stops(&metrics(code), "0\n0\n0\n", "1 / 0", words);
}

#[test]
fn owns_its_actors() {
    let source = "actor Cart\n  def total : Int\n    3\n  end\nend\nsingle actor Shop\n  \
                  carts : Array(Cart) = []\n  def on_start\n    carts << Cart.spawn\n  end\n  \
                  def cart : Cart\n    carts[0]\n  end\n  def fail : Int\n    1 / 0\n  end\nend\n\
                  old = Shop.cart\nputs old.total\nShop.fail rescue 0\nputs (old.total rescue 0)\n\
                  puts Shop.cart.total";
    check(source, "3\n0\n3\n");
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
            settings: &dzyga_interp::Settings::default(),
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
        let (_, _, failed) = one(&|env| run_before_worker(&program, 1, env));
        assert!(failed.is_empty(), "{failed:?}");
    }
    let count = program.tests.len();
    (0..count)
        .map(|test| one(&|env| run_test(&program, test, env)))
        .collect()
}

#[track_caller]
fn check_tests(source: &str, expected: &[&str]) {
    let expected = expected.iter();
    let expected: Vec<_> = expected
        .map(|out| (out.to_string(), String::new(), Vec::new()))
        .collect();
    assert_eq!(tests(source), expected, "{source}");
}

const ONE: &str = "test \"a\" do\n  assert Metrics.add == 1\nend\n\
                   test \"b\" do\n  assert Metrics.add == 1\nend\n";

#[test]
fn each_test_has_its_own() {
    check_tests(&metrics(ONE), &["", ""]);
    // The declaration does not start it, and what is above does not matter.
    check_tests(
        &format!("Metrics.add\n{METRICS}Metrics.add\n{ONE}"),
        &["", ""],
    );
}

#[test]
fn parts_of_a_test_share_it() {
    let group = "describe \"g\" do\n  around do |example|\n    puts Metrics.add\n    \
                 try example.run\n  end\n  before do\n    puts Metrics.add\n  end\n  after do\n    \
                 puts Metrics.add\n  end\n  it \"a\" do\n    puts Metrics.add\n  end\n  \
                 it \"b\" do\n    puts Metrics.add\n  end\nend";
    check_tests(&metrics(group), &["1\n2\n3\n4\n", "1\n2\n3\n4\n"]);
}

#[test]
fn before_worker_has_its_own() {
    let setup = "test_setup do\n  before_worker do |number|\n    Metrics.add\n  end\nend\n";
    check_tests(&metrics(&format!("{setup}{ONE}")), &["", ""]);
}

#[test]
fn starts_only_in_a_test_that_needs_it() {
    let source = loud("Metrics", BROKEN)
        + "test \"a\" do\n  Metrics.add\nend\ntest \"b\" do\n  puts \"b\"\nend";
    let found = tests(&source);
    assert_eq!(found[0].2, ["ZeroDivisionError: division by zero"]);
    assert_eq!(found[1], ("b\n".into(), String::new(), Vec::new()));
}

#[test]
fn stub_works_in_its_start() {
    let source = "module Http\n  def get : Int\n    1\n  end\nend\nsingle actor Rates\n  \
                  usd : Int = 0\n  def on_start\n    usd = Http.get\n  end\n  def usd : Int\n    usd\n  \
                  end\nend\ntest \"a\" do\n  stub Http.get : Int\n    41\n  end\n  \
                  assert Rates.usd == 41\nend\ntest \"b\" do\n  assert Rates.usd == 1\nend";
    check_tests(source, &["", ""]);
}

#[test]
fn fall_does_not_get_to_the_next_test() {
    let source = metrics(&format!(
        "test \"0\" do\n  Metrics.add\n  Metrics.fail\nend\n{ONE}"
    ));
    let found = tests(&source);
    assert_eq!(found[0].2, ["ActorDown: Metrics is down: division by zero"]);
    assert!(found[1].2.is_empty() && found[2].2.is_empty(), "{found:?}");
}

#[test]
fn stub_of_a_method() {
    let source = metrics("test \"a\" do\n  stub Metrics.add : Int\n    1\n  end\nend");
    let errors = lower_tests(&parse(&source).unwrap()).checked().unwrap_err();
    let span = errors[0].span;
    assert_eq!(&source[span.start..span.end], "add", "{errors:?}");
    assert!(
        errors[0].message.contains("not supported yet"),
        "{errors:?}"
    );
}

// `main actor`

#[test]
fn main_actor() {
    let source = "main actor Ui\n  def show : String\n    \"ready\"\n  end\nend\nputs Ui.show";
    check(source, "ready\n");
}

#[test]
fn only_one_main_actor() {
    let words = &["`main actor Ui`", "only one"];
    check_error("main actor Ui\nend\nmain actor Menu\nend", "Menu", words);
    let files = [
        ("lib/ui.dzg", "main actor Ui\nend"),
        ("main.dzg", "main actor Menu\nend"),
    ];
    let (sources, program) = compile(&files);
    let errors = program.unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(sources.text(errors[0].span), "Menu");
    let message = &errors[0].message;
    assert!(
        message.contains("`main actor Ui`") && message.contains("lib/ui.dzg"),
        "{message}"
    );
}

// Together with the rest

#[test]
fn in_parallel_map() {
    let code = "puts [1, 2].parallel_map(limit: 2) { |n| Metrics.add + n }";
    check(&metrics(code), "[2, 4]\n");
}

#[test]
fn in_a_contract() {
    let code = "def f(n : Int) : Int\n  requires Metrics.limit > n\n  n\nend\nputs f(0)";
    check(&metrics(code), "0\n");
    check_error(
        &metrics(&code.replace("limit", "add")),
        "Metrics.add",
        &["changes"],
    );
    // Its start is not a part of the contract.
    let body = format!("{START}\n  def n : Int\n    n\n  end");
    let code = "def f(x : Int) : Int\n  requires Metrics.n < x\n  x\nend\nputs f(1)";
    check(&(loud("Metrics", &body) + code), "start\n1\n");
}
