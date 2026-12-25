use std::io;

use dzyga_interp::{Env, Sequences, TestEnv, run, run_test};
use dzyga_ir::{Program, lower, lower_tests};
use dzyga_syntax::{Sources, parse};

/// The output of one test and its failures: the marked code and the text.
type Outcome<'a> = (String, Vec<(&'a str, String)>);

fn program(source: &str) -> Program {
    lower_tests(&parse(source).unwrap()).program.unwrap()
}

fn launch<'a>(program: &Program, test: usize, source: &'a str) -> Outcome<'a> {
    let mut out = Vec::new();
    let mut failures = Vec::new();
    let env = TestEnv {
        sequences: &mut Sequences::default(),
        sources: &Sources::one("a.dzg", source),
        settings: &dzyga_interp::Settings::default(),
        out: &mut out,
        errors: &mut io::sink(),
        failed: &mut |error| {
            failures.push(error);
            Ok(())
        },
    };
    run_test(program, test, env).unwrap();
    let failures = failures.into_iter();
    let failures = failures.map(|e| (&source[e.span.start..e.span.end], e.message));
    (String::from_utf8(out).unwrap(), failures.collect())
}

/// Each test of the file in order.
fn launch_all(source: &str) -> Vec<Outcome<'_>> {
    let program = program(source);
    let tests = 0..program.tests.len();
    tests.map(|test| launch(&program, test, source)).collect()
}

/// All the tests passed and printed this.
#[track_caller]
fn check_passed(source: &str, expected: &[&str]) {
    let expected = expected.iter().map(|out| (out.to_string(), Vec::new()));
    assert_eq!(launch_all(source), expected.collect::<Vec<_>>(), "{source}");
}

/// The first test printed `expected` and failed once.
#[track_caller]
fn check_failed(source: &str, expected: &str, place: &str, message: &str) {
    let failed = vec![(place, message.to_string())];
    let first = launch_all(source).swap_remove(0);
    assert_eq!(first, (expected.to_string(), failed), "{source}");
}

/// One error before the run: the place and the text.
#[track_caller]
fn check_error(source: &str, place: &str, message: &str) {
    let tree = parse(source).unwrap();
    for lowered in [lower(&tree), lower_tests(&tree)] {
        let errors = lowered.program.unwrap_err();
        let errors: Vec<_> = errors
            .iter()
            .map(|e| (&source[e.span.start..e.span.end], e.message.as_str()))
            .collect();
        assert_eq!(errors, [(place, message)], "{source}");
    }
}

/// The output of an ordinary run that reached the end.
fn run_file(source: &str) -> String {
    let program = lower(&parse(source).unwrap()).program.unwrap();
    let mut out = Vec::new();
    let env = Env {
        sources: &Sources::one("a.dzg", source),
        settings: &dzyga_interp::Settings::default(),
        args: Vec::new(),
        input: &mut io::empty(),
        out: &mut out,
        errors: &mut io::sink(),
    };
    run(&program, env).unwrap();
    String::from_utf8(out).unwrap()
}

// Ordinary run

#[test]
fn ordinary_run_skips_tests() {
    let source = "puts \"a\"\ntest \"b\" do\n  puts \"b\"\n  assert false\nend\nputs \"c\"";
    assert_eq!(run_file(source), "a\nc\n");
}

#[test]
fn tests_are_listed_in_file_order() {
    let source = "def f\nend\ntest \"first\" do\nend\nmodule M\n  A = 1\nend\n\n\
                  test \"second\" do\n  f\nend";
    let program = program(source);
    let tests = program.tests.iter();
    let tests: Vec<_> = tests
        .map(|test| (&*test.name, &source[test.span.start..test.span.end]))
        .collect();
    let second = "test \"second\" do\n  f\nend";
    assert_eq!(
        tests,
        [("first", "test \"first\" do\nend"), ("second", second)]
    );
}

// What is visible in a test

#[test]
fn functions_constants_and_types_are_visible() {
    check_passed(
        "test \"a\" do\n  assert add(LIMIT, M.one) == Point.new(x: 6).x\nend\n\
         def add(a : Int, b : Int) : Int\n  a + b\nend\nLIMIT = 5\n\
         module M\n  def one : Int\n    1\n  end\nend\nstruct Point\n  x : Int\nend",
        &[""],
    );
}

#[test]
fn file_variables_are_not_visible() {
    check_error(
        "x = 5\ntest \"a\" do\n  assert x == 5\nend",
        "x",
        "unknown name `x`: there is no variable or function called that",
    );
    // Its own variable with the same name is another one.
    let source = "x = 5\ntest \"a\" do\n  x = 1\n  [1].each { |n| x += n }\n  puts x\nend\nputs x";
    check_passed(source, &["2\n"]);
    assert_eq!(run_file(source), "5\n");
}

#[test]
fn private_method_is_closed() {
    let class = "class A\n  private def secret : Int\n    1\n  end\nend\n";
    let ordinary = {
        let source = format!("{class}def f\n  puts A.new.secret\nend\nf");
        let program = lower(&parse(&source).unwrap()).program.unwrap();
        let env = Env {
            sources: &Sources::one("a.dzg", &source),
            settings: &dzyga_interp::Settings::default(),
            args: Vec::new(),
            input: &mut io::empty(),
            out: &mut io::sink(),
            errors: &mut io::sink(),
        };
        match run(&program, env).unwrap_err() {
            dzyga_interp::Stop::Panic(error) => error.message,
            stop => panic!("{stop:?}"),
        }
    };
    let source = format!("{class}test \"a\" do\n  puts A.new.secret\nend");
    check_failed(&source, "", "A.new.secret", &ordinary);
}

const FIND: &str = "error NotFound\n  id : Int\n  message : String = \"no user #{id}\"\nend\n\
                    def find(id : Int) : Int raises NotFound\n  \
                    raise NotFound.new(id: id) if id > 5\n  id\nend\n";

#[test]
fn rescue_and_finally_without_begin() {
    let source = format!(
        "{FIND}test \"a\" do\n  try find(9)\n  assert false\nrescue NotFound\n  puts \"no\"\n\
         finally\n  puts \"end\"\nend"
    );
    check_passed(&source, &["no\nend\n"]);
}

#[test]
fn what_a_test_cannot_do() {
    let test = |code: &str| format!("test \"a\" do\n  {code}\nend");
    let message = "`return` is not allowed in a test, it is not a function";
    check_error(&test("return"), "return", message);
    check_error(&test("[1].each { |n| return }"), "return", message);
    let message = "`self` is only allowed in methods of a class";
    check_error(&test("puts self"), "self", message);
    let message = "`super` is only allowed in methods of a class";
    check_error(&test("super()"), "super()", message);
    let message = "a constant is created right in the file, not in a test";
    check_error(&test("LIMIT = 5"), "LIMIT", message);
    for word in ["break", "next"] {
        let source = test(word);
        let error = parse(&source).unwrap_err().remove(0);
        assert_eq!(&source[error.span.start..error.span.end], word);
    }
    // In a loop, a block and a lambda they work as usual.
    check_passed(
        &test(
            "[1, 2].each { |n| puts n if n > 1 }\n  [1].each { |n| next }\n  while true\n    break\n  end\n  f = ->(n) { return n + 1 }\n  puts f.call(1)",
        ),
        &["2\n2\n"],
    );
}

// Commands of the file

#[test]
fn file_commands_are_skipped() {
    check_passed(
        "LIMIT = 5\nputs \"start\"\nx = 1\nx += 1\nif x == 2\n  puts \"two\"\nend\n\
         [1].each { |n| puts n }\nwhile x < 9\n  x += 1\nend\nexit 3\nLAST = LIMIT + 1\n\
         test \"a\" do\n  assert LIMIT == 5 && LAST == 6\nend\npanic \"stop\"",
        &[""],
    );
    check_passed(
        "error A\nend\nraise A.new\nLIMIT = 5\ntest \"a\" do\n  assert LIMIT == 5\nend",
        &[""],
    );
}

#[test]
fn constants_of_modules_and_classes() {
    check_passed(
        "test \"a\" do\n  assert M::A == 1 && C::B == 2\nend\nputs \"start\"\n\
         module M\n  A = 1\nend\nclass C\n  B = M::A + 1\nend",
        &[""],
    );
}

#[test]
fn typo_in_a_file_command() {
    check_error(
        "putss 5\ntest \"a\" do\nend",
        "putss 5",
        "there is no function `putss`",
    );
    check_error(
        "test \"a\" do\n  assert addd(2, 3) == 5\nend",
        "addd(2, 3)",
        "there is no function `addd`",
    );
}

#[test]
fn constant_from_a_file_variable() {
    let test = "test \"a\" do\nend";
    for value in [
        "base + 1",
        "[1].map { |n| n + base }",
        "->(n) { n + base }",
        "base.to_s",
        "[base]",
        "\"#{base}\"",
    ] {
        let source = format!("base = 5\nLIMIT = {value}\n{test}");
        assert_eq!(run_file(&source), "");
        let errors = lower_tests(&parse(&source).unwrap()).program.unwrap_err();
        let [error] = &errors[..] else {
            panic!("{source}\n{errors:?}");
        };
        let start = source.rfind("base").unwrap();
        assert_eq!((error.span.start, error.span.end), (start, start + 4));
        assert_eq!(
            error.message,
            "`base` is a variable, but commands of the file do not run in `dzyga test`. \
             Make it a constant too: `BASE = ...`"
        );
    }
    let source = format!("total = 0\nLIMIT = [1].each {{ |n| total += n }}\n{test}");
    let errors = lower_tests(&parse(&source).unwrap()).program.unwrap_err();
    assert_eq!(errors.len(), 1);
    assert!(errors[0].message.contains("`TOTAL = ...`"));
}

#[test]
fn constant_with_its_own_variables() {
    check_passed(
        "k = 1\nLIMIT = [1, 2].map { |n| n + 1 }\nputs k\nADD = ->(n) {\n  m = n\n  m + 1\n}\n\
         test \"a\" do\n  assert LIMIT == [2, 3] && ADD.call(1) == 2\nend",
        &[""],
    );
}

#[test]
fn broken_constant_fails_every_test() {
    let source = "LIMIT = 1 / 0\ntest \"a\" do\n  puts 1\nend\ntest \"b\" do\nend";
    let failed = ("1 / 0", "ZeroDivisionError: division by zero".to_string());
    let failed = (String::new(), vec![failed]);
    assert_eq!(launch_all(source), [failed.clone(), failed]);
}

// When a test passed

#[test]
fn empty_test_passes() {
    check_passed(
        "test \"a\" do\nend\ntest \"b\" do\n  puts 1\nend",
        &["", "1\n"],
    );
}

#[test]
fn uncaught_error_fails_the_test() {
    check_failed(
        &format!("{FIND}test \"a\" do\n  try find(9)\nend"),
        "",
        "raise NotFound.new(id: id)",
        "NotFound: no user 9",
    );
}

#[test]
fn other_tests_go_on() {
    let source = |code: &str| {
        format!(
            "def deep : Int\n  deep + 1\nend\ndef stop\n  exit 0\nend\n\
             test \"a\" do\n  {code}\nend\ntest \"b\" do\n  puts \"b\"\nend"
        )
    };
    for (code, place, message) in [
        ("puts 1 / 0", "1 / 0", "ZeroDivisionError: division by zero"),
        ("stop", "exit 0", "test called exit 0"),
        ("exit 3", "exit 3", "test called exit 3"),
        ("exit", "exit", "test called exit 0"),
        ("puts deep", "deep", "RecursionError: recursion is too deep"),
    ] {
        let source = source(code);
        check_failed(&source, "", place, message);
        assert_eq!(launch_all(&source)[1], ("b\n".into(), Vec::new()));
    }
}

#[test]
fn finally_runs_after_a_failure() {
    for (code, place) in [
        ("assert false", "false"),
        ("exit 1", "exit 1"),
        ("panic \"a\"", "panic \"a\""),
    ] {
        let source = format!("test \"a\" do\n  {code}\nfinally\n  puts \"closed\"\nend");
        let (out, failures) = launch_all(&source).swap_remove(0);
        assert_eq!(out, "closed\n");
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].0, place);
    }
}

#[test]
fn assert_in_the_code_the_test_calls() {
    let helpers = "def positive(n : Int)\n  assert n > 0\nend\n\
                   class Checker\n  def positive(n : Int)\n    assert n > 0\n  end\nend\n\
                   def give(n : Int, &block : Int -> nil)\n  try block.call(n)\nend\n";
    for code in [
        "positive(-1)",
        "Checker.new.positive(-1)",
        "give(-1) { |n| assert n > 0 }",
        "check = ->(n) { assert n > 0 }\n  check.call(-1)",
        "[-1].each { |n| assert n > 0 }",
    ] {
        let source = format!("{helpers}test \"a\" do\n  {code}\n  puts 1\nend");
        let message = "assert failed\n  left:  -1\n  right: 0";
        check_failed(&source, "", "n > 0", message);
    }
}

// Tests do not depend on each other

#[test]
fn constants_are_new_for_each_test() {
    check_passed(
        "def load : Int\n  puts \"loading\"\n  5\nend\nLIMIT = load()\n\
         test \"a\" do\n  assert LIMIT == 5\nend\ntest \"b\" do\n  assert LIMIT == 5\nend",
        &["loading\n", "loading\n"],
    );
    let test = |name| format!("test \"{name}\" do\n  LIST << 2\n  assert LIST.size == 2\nend\n");
    let source = format!("LIST = [1]\n{}{}", test("a"), test("b"));
    check_passed(&source, &["", ""]);
}

// Input and arguments

#[test]
fn input_and_arguments_are_empty() {
    check_passed(
        "test \"a\" do\n  assert try gets == nil\n  assert ARGS.empty?\nend",
        &[""],
    );
    let (_, failures) = launch_all("test \"a\" do\n  puts gets!\nend").swap_remove(0);
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].0, "gets!");
}

// Parts of a test one by one: `before` and `after` are functions of other tests.

/// The first test, whose `before` and `after` are the tests with these numbers.
fn launch_around<'a>(source: &'a str, before: &[usize], after: &[usize]) -> Outcome<'a> {
    let mut program = program(source);
    let funcs = |tests: &[usize]| tests.iter().map(|id| program.tests[*id].func).collect();
    let (before, after) = (funcs(before), funcs(after));
    program.tests[0].before = before;
    program.tests[0].after = after;
    launch(&program, 0, source)
}

#[test]
fn parts_of_a_test() {
    let source = "LIST = [0]\ntest \"test\" do\n  LIST << 1\n  assert LIST.size == 9\nend\n\
                  test \"1\" do\n  LIST << 2\n  puts LIST\nend\n\
                  test \"2\" do\n  panic \"stop\"\nend";
    let assert = |size: usize| {
        let message = format!("assert failed\n  left:  {size}\n  right: 9");
        ("LIST.size == 9", message)
    };
    let stop = ("panic \"stop\"", "PanicError: stop".to_string());

    // All the parts share the same constants.
    let (out, failures) = launch_around(source, &[1], &[1]);
    assert_eq!(out.lines().last(), Some("[0, 2, 1, 2]"));
    assert_eq!(failures, [assert(3)]);
    // The test and an `after` failed, the other `after`s still run.
    let (out, failures) = launch_around(source, &[], &[2, 1]);
    assert_eq!(out.lines().last(), Some("[0, 1, 2]"));
    assert_eq!(failures, [assert(2), stop.clone()]);
    // A `before` failed: neither the next one nor the test runs.
    let (out, failures) = launch_around(source, &[2, 1], &[1]);
    assert_eq!(out.lines().last(), Some("[0, 2]"));
    assert_eq!(failures, [stop]);
}

// Groups

/// Code inside `describe "group" do`.
fn group(code: &str) -> String {
    format!("describe \"group\" do\n{code}\nend")
}

const ACCOUNT: &str = "class Account\n  balance : Int = 0\n  def deposit(sum : Int)\n    \
                       balance += sum\n  end\nend\n";

fn full_names(source: &str) -> Vec<String> {
    let program = program(source);
    let tests = program.tests.iter();
    tests.map(|test| program.full_name(test)).collect()
}

#[test]
fn full_name_has_all_groups() {
    let source = format!(
        "{ACCOUNT}module Shop\n  class Cart\n  end\nend\nLIMIT = 1\n\
         describe Account do\n  it \"first\" do\n  end\n  context \"empty account\" do\n    \
         it \"does not withdraw\" do\n    end\n  end\n  it \"last\" do\n  end\nend\n\
         describe Shop::Cart do\n  describe LIMIT do\n    it \"a\" do\n    end\n  end\nend\n\
         test \"b\" do\nend"
    );
    assert_eq!(
        full_names(&source),
        [
            "Account first",
            "Account empty account does not withdraw",
            "Account last",
            "Shop::Cart LIMIT a",
            "b"
        ]
    );
}

#[test]
fn group_is_named_after_something_in_the_program() {
    let module = "module Shop\nend\nenum Size\n  big\nend\nstruct Point\n  x : Int\nend\n\
                  error Late\nend\n";
    for name in ["Shop", "Size", "Point", "Late"] {
        let source = format!("{module}describe {name} do\n  it \"a\" do\n  end\nend");
        assert_eq!(full_names(&source), [format!("{name} a")]);
    }
    for (name, message) in [
        ("Acount", "there is no name `Acount` in the program"),
        ("Shop::Cart", "there is no name `Cart` in module `Shop`"),
        ("Shp::Cart", "there is no module or class `Shp`"),
        (
            "Hash",
            "`Hash` is not a name from the program, write the group name in quotes: `\"Hash\"`",
        ),
    ] {
        let source = format!("{module}describe {name} do\nend");
        check_error(&source, name, message);
        let source = format!("{module}{}", group(&format!("context {name} do\nend")));
        check_error(&source, name, message);
    }
}

#[test]
fn file_is_visible_in_a_group() {
    let source = format!(
        "LIMIT = 5\ndef twice(n : Int) : Int\n  n * 2\nend\n{}",
        group(
            "let n = twice(LIMIT)\nbefore do\n  assert LIMIT == 5\nend\n\
             it \"a\" do\n  assert twice(n) == LIMIT * 4\nend"
        )
    );
    check_passed(&source, &[""]);
    let message = "unknown name `x`: there is no variable or function called that";
    for code in [
        "it \"a\" do\n  puts x\nend",
        "let a = x",
        "before do\n  puts x\nend",
        "after do\n  puts x\nend",
    ] {
        check_error(&format!("x = 5\n{}", group(code)), "x", message);
    }
}

/// The object of a group is hidden: the texts do not mention it.
#[test]
fn what_a_group_cannot_do() {
    let place = |code: &str| {
        [
            group(&format!("it \"a\" do\n  {code}\nend\nlet balance = 1")),
            group(&format!("before do\n  {code}\nend\nlet balance = 1")),
            group(&format!("after do\n  {code}\nend\nlet balance = 1")),
        ]
    };
    for source in place("return") {
        let message = "`return` is not allowed in a test, it is not a function";
        check_error(&source, "return", message);
    }
    for source in place("LIMIT = 5") {
        let message = "a constant is created right in the file, not in a test";
        check_error(&source, "LIMIT", message);
    }
    let message = "`self` is only allowed in methods of a class";
    let in_let = |code: &str| group(&format!("let balance = 1\nlet a = {code}"));
    for code in ["puts self", "puts self.balance", "self.balance = 5"] {
        for source in place(code) {
            check_error(&source, "self", message);
        }
    }
    for code in ["self", "->() { self }", "self.balance", "[self]"] {
        check_error(&in_let(code), "self", message);
    }
    let message = "`super` is only allowed in methods of a class";
    for source in place("super()").into_iter().chain([in_let("super()")]) {
        check_error(&source, "super()", message);
    }
    for source in place("puts super") {
        check_error(&source, "super", message);
    }
    let message = "`balance` is a `let`, it takes no arguments and no block";
    for source in place("balance(5)") {
        check_error(&source, "balance(5)", message);
    }
    let message = "`!` after `n` changes nothing: the type there is not `T?`. Write `n`";
    let source = group("let n : Int = 1\nit \"a\" do\n  puts n!\nend");
    check_error(&source, "n!", message);
}

// `let`

const LOAD: &str = "def load : Int\n  puts \"loading\"\n  5\nend\n";

#[test]
fn let_is_computed_once_and_only_when_read() {
    let code = "let user = load()\nit \"a\" do\n  puts \"test\"\n  assert user == user\nend\n\
                it \"b\" do\nend";
    let source = format!("{LOAD}{}", group(code));
    check_passed(&source, &["test\nloading\n", ""]);
}

#[test]
fn let_reads_another_let() {
    let source = format!(
        "{ACCOUNT}describe Account do\n  let acc = Account.new(balance: balance)\n  \
         let balance = 100\n  it \"a\" do\n    assert acc.balance == 100\n  end\nend"
    );
    check_passed(&source, &[""]);
}

#[test]
fn let_with_a_type() {
    let code = "let speed : Float = 2\nlet status : Status = :late\nlet none : Int? = nil\n\
                it \"a\" do\n  puts speed, status == :late, none ?? 7\nend";
    let source = format!("enum Status\n  late\nend\n{}", group(code));
    check_passed(&source, &["2.0\ntrue\n7\n"]);
}

#[test]
fn let_in_blocks_lambdas_and_strings() {
    let code = "let list = [1]\nlet n = 2\nlet add = ->(x : Int) { x + n }\n\
                it \"a\" do\n  list << n\n  list[0] = 5\n  [1].each { |x| list << x + n }\n  \
                f = ->() { list.size + n }\n  puts \"#{list} #{f.call} #{add.call(1)}\"\n  \
                puts n - 1, list[0]\nend";
    check_passed(&group(code), &["[5, 2, 3] 5 3\n1\n5\n"]);
    // A struct changes in place, like a variable.
    let code = "let point = Point.new(x: 1)\nit \"a\" do\n  point.x += 1\n  puts point.x\nend";
    let source = format!("struct Point\n  x : Int\nend\n{}", group(code));
    check_passed(&source, &["2\n"]);
}

#[test]
fn let_with_a_bang() {
    let code = "let a : Int? = nil\nlet b = \"x\".to_i\nit \"a\" do\n  puts a!\nend\n\
                it \"b\" do\n  puts b!\nend";
    let source = group(code);
    let outcomes = launch_all(&source);
    for (name, (_, failures)) in ["a", "b"].into_iter().zip(outcomes) {
        let message = format!("PanicError: `{name}!` got `nil` instead of a value");
        assert_eq!(failures, [(&*format!("{name}!"), message)]);
    }
}

#[test]
fn let_that_reads_itself() {
    let source = group("let a = b\nlet b = a\nit \"a\" do\n  puts a\nend");
    let message =
        "NoValueError: `let a` is still being computed, but its expression reads `a` again";
    check_failed(&source, "", "a", message);
}

#[test]
fn error_from_let_is_a_panic() {
    let code = "let user = try find(9)\nit \"a\" do\n  puts user\nend";
    let source = format!("{FIND}{}", group(code));
    check_failed(
        &source,
        "",
        "raise NotFound.new(id: id)",
        "PanicError: `let user` raised error `NotFound: no user 9`. Catch it in the expression \
         itself",
    );
    // `panic` and `exit` go through as they are, and its own `rescue` works.
    let code = "let a = 1 / 0\nlet b = exit 3\nlet c = try find(9) rescue 7\n\
                it \"a\" do\n  puts a\nend\nit \"b\" do\n  puts b\nend\nit \"c\" do\n  puts c\nend";
    let source = format!("{FIND}{}", group(code));
    let failed = |place, message: &str| (String::new(), vec![(place, message.to_string())]);
    assert_eq!(
        launch_all(&source),
        [
            failed("1 / 0", "ZeroDivisionError: division by zero"),
            failed("exit 3", "test called exit 3"),
            ("7\n".into(), Vec::new()),
        ]
    );
}

#[test]
fn changed_object_is_new_in_the_next_test() {
    let source = format!(
        "{ACCOUNT}describe Account do\n  let acc = Account.new(balance: 100)\n  \
         it \"a\" do\n    acc.deposit(-80)\n    assert acc.balance == 20\n  end\n  \
         it \"b\" do\n    assert acc.balance == 100\n  end\nend"
    );
    check_passed(&source, &["", ""]);
}

#[test]
fn inner_let_replaces_the_outer_one() {
    let source = format!(
        "{ACCOUNT}describe Account do\n  let balance = 100\n  \
         let acc = Account.new(balance: balance)\n  before do\n    puts \"before #{{balance}}\"\n  \
         end\n  after do\n    puts \"after #{{balance}}\"\n  end\n  \
         it \"a\" do\n    puts acc.balance\n  end\n  \
         context \"b\" do\n    let balance = 0\n    it \"b\" do\n      puts acc.balance\n    end\n    \
         context \"c\" do\n      let balance = 7\n      it \"c\" do\n        puts acc.balance\n      \
         end\n    end\n  end\n  it \"d\" do\n    puts acc.balance\n  end\nend"
    );
    check_passed(
        &source,
        &[
            "before 100\n100\nafter 100\n",
            "before 0\n0\nafter 0\n",
            "before 7\n7\nafter 7\n",
            "before 100\n100\nafter 100\n",
        ],
    );
}

#[test]
fn type_of_the_outer_let() {
    let nested = |outer: &str, inner: &str| {
        let test = "it \"a\" do\n  puts speed\nend";
        group(&format!(
            "let {outer}\ncontext \"b\" do\n  let {inner}\n  {test}\n  \
             context \"c\" do\n    let speed = 3\n    {test}\n  end\nend"
        ))
    };
    check_passed(
        &nested("speed : Float = 1", "speed = 2"),
        &["2.0\n", "3.0\n"],
    );
    let same = nested("speed : Float = 1", "speed : Float = 2");
    check_passed(&same, &["2.0\n", "3.0\n"]);
    check_passed(&nested("speed = 1.5", "speed = 2"), &["2.0\n", "3.0\n"]);
    // Only a dynamic file can do this.
    check_passed(
        &nested("speed = 1", "speed : Float = 2"),
        &["2.0\n", "3.0\n"],
    );

    let source = nested("speed : Float = 1", "speed : Int = 2");
    let errors = lower_tests(&parse(&source).unwrap()).program.unwrap_err();
    let [error] = &errors[..] else {
        panic!("{errors:?}");
    };
    assert_eq!(error.span.start, source.find("speed : Int").unwrap());
    assert_eq!(
        error.message,
        "the outer `let speed` has another type, write the same one: `let speed : Float`"
    );
}

// `before` and `after`

#[test]
fn order_of_before_and_after() {
    let print = |word: &str, text: &str| format!("{word} do\n  puts \"{text}\"\nend\n");
    let inner = [
        print("before", "b3"),
        print("after", "a3"),
        "it \"a\" do\n  puts \"test\"\nend".into(),
    ];
    let outer = [
        print("before", "b1"),
        print("after", "a1"),
        format!("context \"b\" do\n{}\nend\n", inner.concat()),
        // The ones below the test work too.
        print("before", "b2"),
        print("after", "a2"),
    ];
    let source = group(&outer.concat());
    check_passed(&source, &["b1\nb2\nb3\ntest\na3\na2\na1\n"]);
}

#[test]
fn before_shares_let_with_the_test() {
    let source = format!(
        "{ACCOUNT}describe Account do\n  let acc = Account.new(balance: 100)\n  before do\n    \
         sum = 50\n    acc.deposit(sum)\n  end\n  it \"a\" do\n    assert acc.balance == 150\n    \
         acc.deposit(1)\n  end\n  after do\n    puts acc.balance\n  end\nend"
    );
    check_passed(&source, &["151\n"]);
    let source = group("before do\n  sum = 50\nend\nit \"a\" do\n  puts sum\nend");
    let message = "unknown name `sum`: there is no variable or function called that";
    check_error(&source, "sum", message);
}

#[test]
fn failure_in_before() {
    let code = "before do\n  1 / 0\nend\nbefore do\n  puts \"second\"\nend\n\
                after do\n  puts \"cleaned up\"\nend\nit \"a\" do\n  puts \"test\"\nend";
    let message = "ZeroDivisionError: division by zero";
    check_failed(&group(code), "cleaned up\n", "1 / 0", message);
}

#[test]
fn failures_in_the_test_and_after() {
    let code = "after do\n  panic \"last\"\nend\nafter do\n  puts \"fine\"\nend\n\
                after do\n  panic \"stop\"\nend\nit \"a\" do\n  assert false\nend";
    let source = group(code);
    let (out, failures) = launch_all(&source).swap_remove(0);
    assert_eq!(out, "fine\n");
    assert_eq!(
        failures,
        [
            ("false", "assert failed\n  got: false".to_string()),
            ("panic \"stop\"", "PanicError: stop".to_string()),
            ("panic \"last\"", "PanicError: last".to_string()),
        ]
    );
}

#[test]
fn broken_constant_skips_before_and_after() {
    let code = "before do\n  puts 1\nend\nafter do\n  puts 2\nend\nit \"a\" do\n  puts 3\nend";
    let source = format!("LIMIT = 1 / 0\n{}", group(code));
    check_failed(&source, "", "1 / 0", "ZeroDivisionError: division by zero");
}

/// Functions of the groups stand among the others, and all of them have the right numbers.
#[test]
fn groups_between_other_code() {
    let source = format!(
        "{}\ndef one(n : Int = 1) : Int\n  n\nend\n{ACCOUNT}{}\nputs [1].map {{ |n| n + one }}\n\
         test \"c\" do\n  puts one\nend",
        group("let a = [one].map { |n| n + 1 }\nit \"a\" do\n  puts a\nend"),
        group("it \"b\" do\n  puts Account.new.balance\nend"),
    );
    check_passed(&source, &["[2]\n", "0\n", "1\n"]);
    assert_eq!(run_file(&source), "[2]\n");
}

/// The deepest nesting that the parser lets through.
#[test]
fn deep_groups() {
    let depth = 100;
    let open = "describe \"a\" do\nlet n = 1\nbefore do\n  puts n\nend\n".repeat(depth);
    let source = format!("{open}it \"b\" do\nend\n{}", "end\n".repeat(depth));
    check_passed(&source, &[&*"1\n".repeat(depth)]);
}

// The examples

#[test]
fn examples_in_test_mode() {
    let examples = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let mut checked = 0;
    for file in std::fs::read_dir(examples).unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_none_or(|kind| kind != "dzg") {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        let source = format!("{source}\ntest \"last\" do\n  puts \"test\"\nend");
        // Some examples are not supported even by the parser yet.
        let Ok(tree) = parse(&source) else {
            continue;
        };
        if lower(&tree).program.is_err() {
            continue;
        }
        let program = lower_tests(&tree).program.unwrap();
        let (out, failures) = launch(&program, program.tests.len() - 1, &source);
        assert_eq!(failures, [], "{path:?}");
        assert!(out.ends_with("test\n"), "{path:?}\n{out}");
        checked += 1;
    }
    assert!(checked > 15, "{checked}");
}

// `assert_raises`

#[test]
fn assert_raises_in_tests() {
    let source = "error A\nend\ntest \"no\" do\n  assert_raises(A) { 1 }\n  puts 1\nend\n\
                  test \"found\" do\n  e = assert_raises(A) { raise A }\n  puts e.message\nend";
    let message = "assert_raises failed\n  expected: A\n  got:      no error";
    let failed = vec![("assert_raises(A) { 1 }", message.to_string())];
    let expected = [(String::new(), failed), ("A\n".to_string(), Vec::new())];
    assert_eq!(launch_all(source), expected);
}

#[test]
fn assert_raises_in_a_group() {
    let source = "error Empty\nend\nclass Account\n  balance : Int\n  \
                  def withdraw(sum : Int) : Int raises Empty\n    \
                  raise Empty if sum > balance\n    balance -= sum\n    balance\n  end\nend\n\
                  describe Account do\n  let balance = 0\n  \
                  let acc = Account.new(balance: balance)\n  \
                  it \"does not withdraw\" do\n    \
                  assert_raises(Empty) { try acc.withdraw(10) }\n    \
                  assert acc.balance == 0\n  end\nend";
    check_passed(source, &[""]);
}

#[test]
fn raise_after_or_in_a_test() {
    let source = "error Bad\nend\ntest \"a\" do\n  begin\n    false || raise Bad\n  rescue Bad\n    puts \"caught\"\n  end\nend";
    check_passed(source, &["caught\n"]);
}

// A failed check cannot be hidden

const CHECKER: &str = "actor Calc
  def check(n : Int) : Int
    assert n == 2
    n
  end
end
actor Outer
  calc : Calc
  def go : Int
    calc.check(1) rescue 5
  end
end
";

/// The test stops at the check, whatever is around the call.
#[track_caller]
fn check_not_hidden(before: &str, body: &str) {
    let source = format!("{before}test \"a\" do\n{body}\nend\ntest \"b\" do\n  puts 1\nend");
    let place = if source.contains("assert n == 2") {
        ("n == 2", "assert failed\n  left:  1\n  right: 2")
    } else {
        ("1 == 2", "assert failed\n  left:  1\n  right: 2")
    };
    let all = launch_all(&source);
    let failed = vec![(place.0, place.1.to_string())];
    assert_eq!(all[0], (String::new(), failed), "{source}");
    assert_eq!(all[1], ("1\n".to_string(), Vec::new()), "{source}");
}

#[test]
fn check_in_an_actor() {
    for body in [
        "  puts (Calc.spawn.check(1) rescue 0)",
        "  begin\n    Calc.spawn.check(1)\n  rescue ActorDown\n    puts 0\n  end",
        "  puts (Outer.spawn(calc: Calc.spawn).go rescue 0)",
        "  sent = Calc.spawn.async.check(1)\n  puts (sent.await rescue 0)",
        "  calc = Calc.spawn\n  calc.async.check(1)\n  puts (calc.check(2) rescue 0)",
        "  calc = Calc.spawn\n  calc.async.check(1)\n  nil",
    ] {
        check_not_hidden(CHECKER, body);
    }
}

#[test]
fn check_in_the_life_of_an_actor() {
    let start = "actor Calc\n  def on_start\n    assert 1 == 2\n  end\n  def go : Int\n    1\n  \
                 end\nend\n";
    check_not_hidden(start, "  puts (Calc.spawn.go rescue 0)");
    let requires = "def ok : Bool\n  assert 1 == 2\n  true\nend\nactor Calc\n  def go : Int\n    \
                    requires ok\n    1\n  end\nend\n";
    check_not_hidden(requires, "  puts (Calc.spawn.go rescue 0)");
    check_not_hidden(requires, "  puts (Calc.spawn.async.go.await rescue 0)");
}

#[test]
fn check_after_the_limit_of_falls() {
    let actor =
        "actor Calc\n  def go(n : Int) : Int\n    assert n > 0\n    10 / (n - 1)\n  end\nend\n";
    let source = format!(
        "{actor}test \"a\" do\n  calc = Calc.spawn\n  (1..3).each {{ |i| calc.go(1) rescue 0 }}\n  \
         puts (calc.go(0) rescue 0)\nend"
    );
    check_failed(
        &source,
        "",
        "n > 0",
        "assert failed\n  left:  0\n  right: 0",
    );
}

#[test]
fn check_in_a_timer() {
    let timer = "actor Tick\n  def arm\n    after 0.seconds do\n      assert 1 == 2\n    end\n  end\n  \
                 def go : Int\n    1\n  end\nend\n";
    let body = "  tick = Tick.spawn\n  tick.arm\n  puts (tick.go rescue 0)";
    check_not_hidden(timer, body);
}

#[test]
fn check_in_other_code() {
    for (before, body) in [
        (
            "",
            "  puts ([1].parallel_map(limit: 2) { |n| assert 1 == 2 } rescue [])",
        ),
        (
            "def count : Int\n  assert 1 == 2\n  1\nend\nclass Page\n  lazy size : Int = count\nend\n",
            "  puts (Page.new.size rescue 0)",
        ),
        (
            "shared Hits : Table(String, Int)\n",
            "  puts (Hits.update(\"a\") { |old| assert 1 == 2\n 5 } rescue 0)",
        ),
    ] {
        check_not_hidden(before, body);
    }
}

/// The code has already failed with an error that somebody can catch.
#[test]
fn check_in_finally() {
    for code in ["1 / 0", "panic \"a\"", "assert_raises(CodeError) { 1 }"] {
        let body = format!(
            "  begin\n    begin\n      {code}\n    finally\n      assert 1 == 2\n    end\n  \
             rescue Error\n    puts \"ok\"\n  end"
        );
        if code.starts_with("assert_raises") {
            // The first check stays the first.
            let source = format!("test \"a\" do\n{body}\nend");
            let all = launch_all(&source);
            assert!(all[0].1[0].1.contains("CodeError"), "{all:?}");
        } else {
            check_not_hidden("", &body);
        }
    }
}
