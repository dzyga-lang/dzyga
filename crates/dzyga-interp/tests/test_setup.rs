//! `around`, tags and `test_setup`. What the command does with them is checked in `dzyga/tests/cli.rs`.

use std::io;

use dzyga_interp::{Sequences, TestEnv, run_before_worker, run_test};
use dzyga_ir::{Program, lower, lower_file_tests, lower_project_tests, lower_tests};
use dzyga_syntax::{Sources, parse, parse_one};

/// The output of one test and its failures: the marked code and the text.
type Outcome<'a> = (String, Vec<(&'a str, String)>);

fn program(source: &str) -> Program {
    let lowered = lower_tests(&parse(source).unwrap());
    lowered
        .checked()
        .unwrap_or_else(|e| panic!("{e:?}\n{source}"))
}

fn launch<'a>(
    source: &'a str,
    run: impl FnOnce(&Program, TestEnv) -> io::Result<()>,
) -> Outcome<'a> {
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
    run(&program(source), env).unwrap();
    let failures = failures.into_iter();
    let failures = failures.map(|e| (&source[e.span.start..e.span.end], e.message));
    (String::from_utf8(out).unwrap(), failures.collect())
}

/// The tests print this and pass.
#[track_caller]
fn check(source: &str, expected: &[&str]) {
    let count = program(source).tests.len();
    let outcomes =
        (0..count).map(|test| launch(source, |program, env| run_test(program, test, env)));
    let expected = expected.iter().map(|out| (out.to_string(), Vec::new()));
    assert_eq!(
        outcomes.collect::<Vec<_>>(),
        expected.collect::<Vec<_>>(),
        "{source}"
    );
}

/// The first test prints this and fails at these places with these words.
#[track_caller]
fn check_failed(source: &str, output: &str, expected: &[(&str, &str)]) {
    let (out, failures) = launch(source, |program, env| run_test(program, 0, env));
    let places: Vec<&str> = failures.iter().map(|(place, _)| *place).collect();
    let expected_places: Vec<&str> = expected.iter().map(|(place, _)| *place).collect();
    assert_eq!(
        (&*out, places),
        (output, expected_places),
        "{source}\n{failures:?}"
    );
    for ((_, message), (_, word)) in failures.iter().zip(expected) {
        assert!(message.contains(word), "no {word:?}: {message}");
    }
}

/// The only error before the run, in an ordinary run too.
#[track_caller]
fn check_error(source: &str, place: &str, words: &[&str]) {
    let tree = parse(source).unwrap();
    for lowered in [lower(&tree), lower_tests(&tree)] {
        let errors = lowered.checked().err();
        let errors = errors.unwrap_or_else(|| panic!("no error:\n{source}"));
        let [error] = &errors[..] else {
            panic!("{source}\n{errors:?}");
        };
        assert_eq!(
            &source[error.span.start..error.span.end],
            place,
            "{error:?}"
        );
        for word in words {
            assert!(error.message.contains(word), "no {word:?}: {error:?}");
        }
    }
}

/// A group with this code.
fn group(code: &str) -> String {
    format!("describe \"g\" do\n{code}\nend\n")
}

/// The part prints this, `around` before and after the test.
fn says(name: &str, text: &str) -> String {
    match name {
        "around" => format!(
            "around do |example|\n  puts \"{text}1\"\n  try example.run\n  puts \"{text}2\"\nend\n"
        ),
        "t" => format!("it \"{text}\" do\n  puts \"{text}\"\nend\n"),
        _ => format!("{name} do\n  puts \"{text}\"\nend\n"),
    }
}

// Options

#[test]
fn options_add_up() {
    let source = "describe \"a\", tags: [:db], timeout: 60, serial: true do\n  \
                  it \"a\", tags: [:slow, :db] do\n  end\n  \
                  it \"b\", serial: false, timeout: 0.5 do\n  end\n  \
                  context \"c\", timeout: 7 do\n    it \"d\" do\n    end\n  end\nend\n\
                  test \"e\", tags: [] do\nend\ntest_setup do\n  timeout 5\nend";
    let options = program(source).tests.into_iter();
    let options: Vec<_> = options
        .map(|test| (test.tags.join(" "), test.timeout, test.serial))
        .collect();
    assert_eq!(
        options,
        [
            ("db slow".into(), Some(60.0), true),
            ("db".into(), Some(0.5), false),
            ("db".into(), Some(7.0), true),
            (String::new(), Some(5.0), false),
        ]
    );
    assert_eq!(program("test \"a\" do\nend").tests[0].timeout, None);
}

// `around`

#[test]
fn order() {
    let parts = says("around", "a") + &says("before", "b") + &says("after", "c") + &says("t", "t");
    check(&group(&parts), &["a1\nb\nt\nc\na2\n"]);
    // Several in one group, wherever they stand.
    let parts = says("t", "t") + &says("around", "a") + &says("around", "b");
    check(&group(&parts), &["a1\nb1\nt\nb2\na2\n"]);
}

#[test]
fn nested_groups() {
    let inner = says("t", "t") + &says("around", "in") + &says("before", "b");
    let parts = group(&inner) + &says("around", "out") + &says("before", "a");
    check(&group(&parts), &["out1\nin1\na\nb\nt\nin2\nout2\n"]);
}

#[test]
fn shares_let() {
    let code = "let list = [1]\naround do |example|\n  list << 2\n  example.run\n  puts list\nend\n\
                before do\n  list << 3\nend\nit \"a\" do\n  list << 4\nend\nit \"b\" do\nend";
    check(&group(code), &["[1, 2, 3, 4]\n", "[1, 2, 3]\n"]);
}

/// `example.run` works in blocks of the language and of the program, with `try` and without it.
#[test]
fn in_blocks() {
    let rollback = "def rollback(&block : () -> nil)\n  puts \"begin\"\n  try block.call\n  \
                    puts \"rollback\"\nend\n";
    for run in [
        "rollback { try example.run }",
        "rollback { example.run }",
        "rollback do\n  [1].each { |n| example.run if n == 1 }\nend",
    ] {
        let code = format!("around do |example|\n  {run}\nend\nit \"a\" do\n  puts \"a\"\nend");
        let source = rollback.to_string() + &group(&code);
        check(&source, &["begin\na\nrollback\n"]);
        check(&format!("# dynamic\n{source}"), &["begin\na\nrollback\n"]);
    }
    let code = "around do |example|\n  x = example.run\n  puts x == nil\nend\nit \"a\" do\nend";
    check(&group(code), &["true\n"]);
}

/// The code after `example.run` works however the test has ended.
#[test]
fn failed_test() {
    let find = "error NotFound\nend\ndef find : Int raises NotFound\n  raise NotFound\nend\n";
    for (code, place, word) in [
        ("panic \"boom\"", "panic \"boom\"", "boom"),
        ("assert 1 == 2", "1 == 2", "assert"),
        ("puts try find", "raise NotFound", "NotFound"),
        ("exit 3", "exit 3", "test called exit 3"),
    ] {
        let around = "around do |example|\n  begin\n    try example.run\n  rescue e : Error\n    \
                      puts \"caught\"\n  end\n  puts \"rollback\"\nend\n";
        let source = find.to_string() + &group(&format!("{around}it \"a\" do\n  {code}\nend"));
        check_failed(&source, "rollback\n", &[(place, word)]);
    }
}

#[test]
fn failure_in_around() {
    let parts = says("before", "b") + &says("after", "c") + &says("t", "t");
    let before = "around do |example|\n  puts 1 / 0\n  example.run\nend\n";
    check_failed(
        &group(&(before.to_string() + &parts)),
        "",
        &[("1 / 0", "division")],
    );
    let after = "around do |example|\n  example.run\n  puts 1 / 0\nend\n";
    let source = group(&(after.to_string() + &parts.replace("puts \"t\"", "assert false")));
    check_failed(
        &source,
        "b\nc\n",
        &[("false", "assert"), ("1 / 0", "division")],
    );
    // The outer one goes on.
    let source = group(&(says("around", "a") + &group(&(before.to_string() + &parts))));
    check_failed(&source, "a1\na2\n", &[("1 / 0", "division")]);
}

#[test]
fn test_was_not_run() {
    for (code, output) in [("puts 1", "1\n"), ("if false\n    example.run\n  end", "")] {
        let source = format!("around do |example|\n  {code}\nend\nit \"a\" do\n  puts \"a\"\nend");
        check_failed(&group(&source), output, &[("around", "`example.run`")]);
    }
}

#[test]
fn test_was_run_twice() {
    let code = "around do |example|\n  example.run\n  puts \"a\"\n  example.run\n  puts \"b\"\nend\n\
                it \"a\" do\n  puts \"t\"\nend";
    check_failed(&group(code), "t\na\n", &[("example.run", "only once")]);
    let code =
        "around do |example|\n  2.times { example.run }\nend\nit \"a\" do\n  puts \"t\"\nend";
    let code = code.replace("2.times {", "[1, 2].each { |n|");
    check_failed(&group(&code), "t\n", &[("example.run", "only once")]);
}

#[test]
fn other_uses_of_example() {
    for code in [
        "saved = example",
        "example.name",
        "example.run = 1",
        "example = 5",
        "f = ->() { example.run }",
        "puts example",
        "example.run(1)",
        "example.run!",
        "example?.run",
        "puts [example]",
    ] {
        let source = group(&format!("around do |example|\n  {code}\nend"));
        for source in [source.clone(), format!("# dynamic\n{source}")] {
            let errors = lower_tests(&parse(&source).unwrap()).checked().unwrap_err();
            let error = &errors[0];
            let place = &source[error.span.start..error.span.end];
            assert_eq!(place, "example", "{error:?}\n{source}");
        }
    }
}

/// They run inside each other, in a thread with the same stack as in the command.
#[test]
fn many_arounds() {
    let thread = std::thread::Builder::new().stack_size(dzyga_runtime::STACK_SIZE);
    thread.spawn(run_many_arounds).unwrap().join().unwrap();
}

fn run_many_arounds() {
    let around = "around do |example|\n  example.run\nend\n";
    let source =
        |count| group(&(around.repeat(count) + "it \"a\" do\n  puts 1\nend\nit \"b\" do\nend"));
    check(&source(100), &["1\n", ""]);
    let source = source(101);
    let errors = lower_tests(&parse(&source).unwrap()).checked().unwrap_err();
    assert_eq!(errors.len(), 1);
    assert!(errors[0].message.contains("100"), "{errors:?}");
}

// Tags

#[test]
fn code_for_a_tag() {
    let hooks = "before tag: :db do\n  puts \"db\"\nend\nafter tag: :no do\n  puts \"no\"\nend\n\
                 around tag: :db do |example|\n  puts \"a\"\n  example.run\nend\n";
    let source = hooks.to_string()
        + "it \"a\", tags: [:db] do\nend\nit \"b\" do\nend\n\
           context \"c\", tags: [:db] do\n  it \"d\", tags: [:slow] do\n  end\nend";
    check(&group(&source), &["a\ndb\n", "", "a\ndb\n"]);
}

// `test_setup`

#[test]
fn common_code() {
    let setup = "test_setup do\n".to_string()
        + &says("before", "common")
        + &says("after", "last")
        + &says("around", "a")
        + "end\n";
    let inside = group(&(says("before", "group") + &says("after", "first") + &says("t", "t")));
    let test = "test \"b\" do\nend\n";
    let expected = [
        "a1\ncommon\ngroup\nt\nfirst\nlast\na2\n",
        "a1\ncommon\nlast\na2\n",
    ];
    check(&format!("{setup}{inside}{test}"), &expected);
    check(&format!("{inside}{test}{setup}"), &expected);
}

#[test]
fn setup_does_not_see_let() {
    let source = "test_setup do\n  before do\n    puts total\n  end\nend\n\
                  describe \"a\" do\n  let total = 1\n  it \"b\" do\n  end\nend";
    check_error(source, "total", &["`total`"]);
}

/// Names are looked for in the file of `test_setup`.
#[test]
fn setup_in_another_file() {
    let mut sources = Sources::default();
    sources.add("a.dzg", "test \"a\" do\n  puts \"a\"\nend\n");
    sources.add(
        "setup.dzg",
        "extend Int as Units\n  def twice : Int\n    self * 2\n  end\nend\nuse Units\nLIMIT = 4\n\
         test_setup do\n  before do\n    puts LIMIT.twice\n  end\nend\n",
    );
    let trees = sources.files().iter();
    let trees: Vec<_> = trees
        .map(|file| parse_one(&file.text, file.start).unwrap())
        .collect();
    let program = lower_project_tests(&trees, &sources).checked().unwrap();
    let mut out = Vec::new();
    let env = TestEnv {
        sequences: &mut Sequences::default(),
        sources: &sources,
        settings: &dzyga_interp::Settings::default(),
        out: &mut out,
        errors: &mut io::sink(),
        failed: &mut |error| panic!("{error:?}"),
    };
    run_test(&program, 0, env).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "8\na\n");
}

#[test]
fn two_setups() {
    let source = "test_setup do\nend\ntest_setup do\nend";
    check_error(source, "test_setup", &["one `test_setup`"]);
    let sources = Sources::one("a.dzg", source);
    let tree = parse_one(source, 0).unwrap();
    let errors = lower_file_tests(&tree, &sources).checked().unwrap_err();
    assert_eq!(errors[0].span.start, source.rfind("test_setup").unwrap());
}

#[test]
fn errors_in_the_code() {
    let around = "test_setup do\n  around do |example|\n    puts nope\n    example.run\n  end\nend";
    check_error(around, "nope", &["`nope`"]);
    let worker = "test_setup do\n  before_worker do |number|\n    puts number.upcase\n  end\nend";
    check_error(worker, "number.upcase", &["`Int`", "`upcase`"]);
}

#[test]
fn before_worker() {
    let source = "LIST = [1]\ntest_setup do\n  before_worker do |number|\n    LIST << number + 1\n    \
                  puts LIST\n  end\n  before_worker do\n    puts \"b\"\n  end\nend\n\
                  test \"a\" do\n  puts LIST\nend";
    let outcome = launch(source, |program, env| run_before_worker(program, 4, env));
    assert_eq!(outcome, ("[1, 5]\nb\n".into(), Vec::new()));
    check(source, &["[1]\n"]);
    for (code, message) in [
        ("panic \"no database\"", "PanicError: no database"),
        ("exit 0", "before_worker called exit 0"),
    ] {
        let source = source.replacen("puts LIST", code, 1);
        let outcome = launch(&source, |program, env| run_before_worker(program, 1, env));
        assert_eq!(outcome, (String::new(), vec![(code, message.into())]));
    }
}

#[test]
fn own_names() {
    let source = "def test_setup(x : Int) : Int\n  x\nend\ndef around(&block : () -> nil)\n  \
                  try block.call\nend\ntest_setup(1)\naround do\n  puts 1\nend\n\
                  timeout = 5\nputs timeout";
    check(source, &[]);
    assert!(lower(&parse(source).unwrap()).checked().is_ok());
}
