//! The `dzyga console` command with input from a pipe.

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use common::{LIMIT, save_project};

fn start(folder: &Path, input: &[u8]) -> Output {
    let mut process = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .arg("console")
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The console may end without reading all the input.
    let _ = process.stdin.take().unwrap().write_all(input);
    process.wait_with_output().unwrap()
}

/// Output, error stream and exit code.
fn run_in(folder: &Path, input: &str) -> (String, String, i32) {
    let out = start(folder, input.as_bytes());
    (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
        out.status.code().unwrap(),
    )
}

/// The console without a project.
fn run(input: &str) -> (String, String, i32) {
    run_in(Path::new(env!("CARGO_TARGET_TMPDIR")), input)
}

/// No errors, code 0.
#[track_caller]
fn check(input: &str, expected: &str) {
    let (out, errors, code) = run(input);
    assert_eq!((out.as_str(), errors.as_str()), (expected, ""));
    assert_eq!(code, 0);
}

/// First lines of errors: the place and the text.
fn first_lines(errors: &str) -> Vec<&str> {
    let lines = errors.lines();
    lines.filter(|line| line.starts_with("(console")).collect()
}

#[track_caller]
fn check_errors(input: &str, expected: &str, places: &[&str]) {
    let (out, errors, code) = run(input);
    assert_eq!(out, expected, "{errors}");
    assert_eq!(first_lines(&errors), places);
    assert_eq!(code, 0);
}

const UNKNOWN_Y: &str = "unknown name `y`: there is no variable or function called that";

// Start

#[test]
fn one_expression() {
    check("1 + 2\n", "=> 3\n");
    check("1 + 2", "=> 3\n");
    check("ARGS\n", "=> []\n");
}

#[test]
fn empty_input() {
    check("", "");
    check("\n\n# word\n  \n", "");
}

#[test]
fn extra_argument() {
    for extra in ["a.dzg", "--all"] {
        let out = Command::new(env!("CARGO_BIN_EXE_dzyga"))
            .env_remove("DZYGA_ENV")
            .args(["console", extra])
            .output()
            .unwrap();
        let errors = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(errors.contains(extra) && errors.contains("Usage"));
    }
}

#[test]
fn no_prompts_without_a_terminal() {
    check("x = 1\nx + 1\n", "=> 1\n=> 2\n");
}

// Unfinished input

#[test]
fn function_in_several_lines() {
    check(
        "def twice(x : Int) : Int\n  x * 2\nend\ntwice(4)\n",
        "=> 8\n",
    );
    // An empty line and a comment inside do not end the input.
    check("def f : Int\n\n  # one\n  1\nend\nf\n", "=> 1\n");
}

#[test]
fn brackets_and_operators() {
    check("[1,\n2]\n1 +\n2\n", "=> [1, 2]\n=> 3\n");
    check("4 |\n3\n40 >>\n2\n~\n5\n", "=> 7\n=> 10\n=> -6\n");
    check(
        "a = [1]\n[*a,\n2]\nx = ..\n5\n",
        "=> [1]\n=> [1, 2]\n=> ..5\n",
    );
    check("[1, 2].\nsize\n", "=> 2\n");
    check("\"\"\"\n  a\n\"\"\"\n", "=> \"a\\n\"\n");
}

#[test]
fn error_inside_unfinished() {
    let (out, errors, _) = run("def f\n  1 + * 2\n5\n");
    assert_eq!(out, "=> 5\n");
    assert!(errors.starts_with("(console 1):2:7:"), "{errors}");
}

#[test]
fn string_without_a_quote() {
    check_errors(
        "x = \"abc\n1\n",
        "=> 1\n",
        &["(console 1):1:5: the string is not closed, `\"` is needed"],
    );
}

#[test]
fn input_ends_inside_a_function() {
    check_errors("def f\n", "", &["(console 1):1:1: missing `end` for `def`"]);
}

#[test]
fn line_not_in_utf8() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let out = start(folder, b"def f\n\xff\n1\n");
    assert_eq!(out.stdout, b"=> 1\n");
    let errors = String::from_utf8(out.stderr).unwrap();
    assert_eq!(errors, "dzyga: the input line is not UTF-8 text\n");
}

// Values

#[test]
fn shown_values() {
    check(
        "\"a\"\nnil\n:ok\n[\"a\", \"b\"]\nX = 5\n",
        "=> \"a\"\n=> nil\n=> :ok\n=> [\"a\", \"b\"]\n=> 5\n",
    );
    check("puts \"hello\"\n", "hello\n=> nil\n");
    check("x = 0\nwhile x < 2\n  x += 1\nend\n", "=> 0\n=> nil\n");
    check("a, b = (1, 2)\nb\n", "=> (1, 2)\n=> 2\n");
}

#[test]
fn nothing_after_declarations() {
    let input = "def f\nend\nclass A\nend\nstruct S\n  x : Int\nend\nenum E\n  one\nend\n\
                 error Lost\nend\nmodule M\n  X = 1\nend\n";
    check(input, "");
}

#[test]
fn own_text_breaks() {
    check_errors(
        "class A\n  def to_s : String\n    panic \"no\"\n  end\nend\na = A.new\n1\n",
        "=> 1\n",
        &["(console 1):3:5: PanicError: no"],
    );
}

// Variables

#[test]
fn variables_between_inputs() {
    check(
        "x = 1\nx += 1\n[1, 2].map { |n| n + x }\n",
        "=> 1\n=> 2\n=> [3, 4]\n",
    );
    check(
        "x = 1\nf = ->() { x }\nx = 5\nf.call\n",
        "=> 1\n=> <lambda>\n=> 5\n=> 5\n",
    );
    check(
        "n = 1\nf = ->(v : Int) { n += v }\nf.call(2)\nn\n",
        "=> 1\n=> <lambda>\n=> 3\n=> 3\n",
    );
    check(
        "struct P\n  x : Int\nend\np = P.new(x: 1)\nq = p\np.x = 2\n[p, q]\n",
        "=> P(x: 1)\n=> P(x: 1)\n=> 2\n=> [P(x: 2), P(x: 1)]\n",
    );
}

#[test]
fn function_does_not_see_variables() {
    check_errors(
        "y = 1\ndef f : Int\n  y\nend\nputs f\n",
        "=> 1\n",
        &[
            &format!("(console 2):2:3: {UNKNOWN_Y}"),
            "(console 3):1:6: unknown name `f`: there is no variable or function called that",
        ],
    );
}

#[test]
fn unpacking_with_a_star() {
    check(
        "a, *rest = [1, 2]\nrest\nrest << 5\n[a, *rest]\n",
        "=> [1, 2]\n=> [2]\n=> [2, 5]\n=> [1, 2, 5]\n",
    );
    // After a `panic` the old values are in place, and there are no new variables.
    let (out, errors, _) = run("a = 1\nrest = [2]\na, b, *rest = [9]\n(a, rest)\nb\n");
    assert_eq!(out, "=> 1\n=> [2]\n=> (1, [2])\n");
    let lines = first_lines(&errors);
    assert_eq!(lines.len(), 2, "{errors}");
    assert!(
        lines[0].contains("needs at least this many values: 2"),
        "{errors}"
    );
    assert!(lines[1].contains("unknown name `b`"), "{errors}");
}

#[test]
fn assignment_did_not_happen() {
    let (out, errors, _) = run("x = 1\nx = [1][5]\ny = [1][5]\nx\ny\n");
    assert_eq!(out, "=> 1\n=> 1\n");
    let lines = first_lines(&errors);
    assert_eq!(lines.len(), 3);
    assert!(
        lines[..2]
            .iter()
            .all(|line| line.contains(": IndexError: "))
    );
    assert_eq!(lines[2], format!("(console 5):1:1: {UNKNOWN_Y}"));
    // A lambda from an interrupted input keeps its variables.
    check_errors(
        "xs : Array(() -> Int) = []\na = 1\nxs << ->() { a }\nb = 2\nxs << ->() { b }\nxs[1].call\n",
        "=> []\n=> 1\n=> [<lambda>]\n=> 2\n=> [<lambda>, <lambda>]\n=> 2\n",
        &[],
    );
}

#[test]
fn type_of_a_collection_is_kept_between_inputs() {
    check_errors(
        "x : Array(Float) = []\nx << 3\nx << \"a\"\nh : Hash(String, Int) = {}\nh[\"a\"] = 1\nh[5]\nx\n",
        "=> []\n=> [3.0]\n=> {}\n=> 1\n=> [3.0]\n",
        &[
            "(console 3):1:6: expected `Float`, but this is `String`",
            "(console 6):1:3: `[]` looks for `String` in `Hash(String, Int)`, found `Int`",
        ],
    );
}

// Declarations

#[test]
fn class_from_another_input() {
    check(
        "class User\n  name : String\nend\nUser.new(name: \"Anya\").name\n",
        "=> \"Anya\"\n",
    );
}

#[test]
fn name_below_is_not_seen() {
    let unknown =
        |name| format!("unknown name `{name}`: there is no variable or function called that");
    check_errors(
        "def a : Int\n  b\nend\ndef b : Int\n  1\nend\na\n",
        "",
        &[
            &format!("(console 1):2:3: {}", unknown("b")),
            &format!("(console 3):1:1: {}", unknown("a")),
        ],
    );
}

#[test]
fn test_in_the_console() {
    let (out, errors, code) = run("test \"a\" do\nend\n1\n");
    assert_eq!((out.as_str(), code), ("=> 1\n", 0));
    assert!(errors.contains("dzyga test"), "{errors}");
}

#[test]
fn function_again() {
    check(
        "def f : Int\n  1\nend\ndef g : Int\n  f\nend\ndef f : Int\n  2\nend\nf\ng\n",
        "=> 2\n=> 1\n",
    );
}

#[test]
fn class_again() {
    check(
        "class A\n  def name : Int\n    1\n  end\nend\na = [A.new]\n\
         class A\n  def name : Int\n    2\n  end\nend\na[0].name\nA.new.name\n",
        "=> [A()]\n=> 1\n=> 2\n",
    );
    check(
        "enum E\n  one\nend\nxs = [E.one]\nenum E\n  two\nend\nxs[0] == :one\nE.two\nxs\n",
        "=> [one]\n=> true\n=> two\n=> [one]\n",
    );
    check(
        "def f : Int\n  1\nend\nxs = [->() { f }]\ndef f : Int\n  2\nend\nxs[0].call\n",
        "=> [<lambda>]\n=> 1\n",
    );
}

#[test]
fn child_declared_later() {
    let start = "class A\n  size : Int = 1\n  def name : Int\n    1\n  end\n  def all : Array(Int)\n    \
                 [name, self.name, size, self.size]\n  end\nend\na = A.new\na.all\n";
    let child = "class B < A\n  def name : Int\n    2\n  end\n  def size : Int\n    3\n  end\nend\n\
                 B.new.all\na.all\n";
    check(
        &format!("{start}{child}"),
        "=> A(size: 1)\n=> [1, 1, 1, 1]\n=> [2, 2, 1, 3]\n=> [1, 1, 1, 1]\n",
    );
}

#[test]
fn error_with_a_parent_from_another_input() {
    let parent = "error Failed\n  id : Int\n  message : String = \"no #{id}\"\nend\n";
    check(
        &format!(
            "{parent}error Lost < Failed\nend\n\
             error Slow < Lost\n  message : String = \"#{{id}} in #{{n}}\"\n  n : Int = 2\nend\n\
             begin\n  raise Lost.new(id: 1)\nrescue e : Failed\n  puts e\nend\n\
             begin\n  raise Slow.new(id: 1)\nrescue e : Failed\n  puts e\nend\n"
        ),
        "no 1\n=> nil\n1 in 2\n=> nil\n",
    );
    check_errors(
        "error Failed\n  message : String = \"no\"\n  text : String = message\nend\n\
         error Lost < Failed\n  message : String = \"lost\"\nend\n",
        "",
        &[
            "(console 2):2:3: `message` of an error with a parent gets its value last, but field `text` reads it",
        ],
    );
}

#[test]
fn constant_and_module_again() {
    check("X = 1\nX = 2\nX\n", "=> 1\n=> 2\n=> 2\n");
    check(
        "module Shop\n  def a : Int\n    1\n  end\nend\n\
         module Shop\n  def b : Int\n    a + 1\n  end\nend\nShop.a\nShop.b\n",
        "=> 1\n=> 2\n",
    );
}

#[test]
fn own_check_functions() {
    check(
        "def assert(x : Int) : Int\n  x\nend\nassert(5)\n\
         def assert_raises(x : Int) : Int\n  x\nend\nassert_raises(6)\n",
        "=> 5\n=> 6\n",
    );
}

// Errors

#[test]
fn error_before_the_start() {
    check_errors(
        "puts y\n1\n",
        "=> 1\n",
        &[&format!("(console 1):1:6: {UNKNOWN_Y}")],
    );
}

#[test]
fn panic_in_an_old_input() {
    let (out, errors, _) = run("def f(xs : Array(Int)) : Int\n  xs[5]\nend\nf([1])\n");
    assert_eq!(out, "");
    assert!(
        errors.starts_with("(console 1):2:3: IndexError: "),
        "{errors}"
    );
    assert!(errors.contains("\n  xs[5]\n"), "{errors}");
}

#[test]
fn uncaught_error() {
    check_errors(
        "error Lost\nend\ndef f raises Lost\n  raise Lost.new\nend\nf\n1\n",
        "=> 1\n",
        &["(console 2):2:3: Lost"],
    );
}

#[test]
fn done_before_panic_stays() {
    let (out, _, _) = run("xs = [1]\nf = ->() do\n  xs << 2\n  panic \"a\"\nend\nf.call\nxs\n");
    assert_eq!(out, "=> [1]\n=> <lambda>\n=> [1, 2]\n");
    // The iteration was interrupted, the array can be changed again.
    let (out, _, _) = run("xs = [1]\nxs.each { |x| panic \"a\" }\nxs << 2\n");
    assert_eq!(out, "=> [1]\n=> [1, 2]\n");
}

#[test]
fn constant_without_a_value() {
    check_errors(
        "X = panic(\"a\")\nX\nX = 1\nX\n",
        "=> 1\n=> 1\n",
        &[
            "(console 1):1:5: PanicError: a",
            "(console 2):1:1: NoValueError: constant `X` has no value yet",
        ],
    );
}

#[test]
fn finally_before_the_stop() {
    let body = |last| format!("begin\n  {last}\nfinally\n  puts \"end\"\nend\n1\n");
    let (out, _, code) = run(&body("panic \"a\""));
    assert_eq!((out.as_str(), code), ("end\n=> 1\n", 0));
    let (out, _, code) = run(&body("exit 4"));
    assert_eq!((out.as_str(), code), ("end\n", 4));
}

#[test]
fn deep_recursion() {
    check_errors(
        "def f : Int\n  f\nend\nf\n1\n",
        "=> 1\n",
        &["(console 1):2:3: RecursionError: recursion is too deep"],
    );
}

#[test]
fn warnings_are_shown() {
    let (out, errors, _) = run("x = 1\nfor x in 1..2\nend\nx\n");
    assert_eq!(out, "=> 1\n=> nil\n=> 1\n");
    assert!(
        errors.starts_with("(console 2):1:1: warning: `x` already exists"),
        "{errors}"
    );
}

// End

#[test]
fn exit_ends_the_console() {
    assert_eq!(run("exit 3\nputs 1\n"), (String::new(), String::new(), 3));
    assert_eq!(run("exit\nputs 1\n").2, 0);
}

#[test]
fn closed_output() {
    let mut process = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .arg("console")
        .current_dir(env!("CARGO_TARGET_TMPDIR"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(process.stdout.take());
    // Processes of neighbouring tests also keep this output open right after they start,
    // so we write until the console ends.
    let mut input = process.stdin.take().unwrap();
    let start = Instant::now();
    while input.write_all(b"1\n").is_ok() && start.elapsed() < LIMIT {
        thread::sleep(Duration::from_millis(10));
    }
    drop(input);
    let out = process.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let errors = String::from_utf8(out.stderr).unwrap();
    assert!(errors.starts_with("dzyga: could not write the output"));
}

#[test]
fn gets_reads_the_next_line() {
    check("name = gets\nAnya\nname\n", "=> \"Anya\"\n=> \"Anya\"\n");
    check("gets\n", "=> nil\n");
    check("gets\n1\n2\n", "=> \"1\"\n=> 2\n");
}

// Project

#[test]
fn names_of_the_project() {
    let folder = save_project(
        "console-names",
        &[
            ("Spinfile", b"dzyga \"0.1\"\n"),
            (
                "lib/shop.dzg",
                b"module Shop\n  def total : Int\n    LIMIT + 1\n  end\n  LIMIT = 4\nend\n\
                  class A\n  def name : Int\n    1\n  end\n  def hi : Int\n    name\n  end\nend\n",
            ),
            (
                "main.dzg",
                "puts \"start\"\nx = 1\ntest \"a\" do\nend\n".as_bytes(),
            ),
        ],
    );
    let (out, errors, code) = run_in(&folder.join("lib"), "Shop.total\nx\n");
    assert_eq!((out.as_str(), code), ("=> 5\n", 0));
    assert_eq!(first_lines(&errors).len(), 1, "{errors}");
    assert!(errors.starts_with("(console 2):1:1: unknown name `x`"));

    // A project name can be declared again, and a class can be extended by a subclass.
    let input = "class B < A\n  def name : Int\n    2\n  end\nend\nB.new.hi\n\
                 module Shop\n  def total : Int\n    0\n  end\nend\nShop.total\n";
    let (out, errors, _) = run_in(&folder, input);
    assert_eq!((out.as_str(), errors.as_str()), ("=> 2\n=> 0\n", ""));
}

#[test]
fn no_spinfile() {
    let folder = save_project("console-alone", &[("a.dzg", b"def f : Int\n  1\nend\n")]);
    let (out, errors, _) = run_in(&folder, "f\n");
    assert_eq!(out, "");
    assert!(
        errors.starts_with("(console 1):1:1: unknown name `f`"),
        "{errors}"
    );
}

#[test]
fn broken_project() {
    let spinfile: (&str, &[u8]) = ("Spinfile", b"dzyga \"0.1\"\n");
    type Files<'a> = &'a [(&'a str, &'a [u8])];
    let cases: [(&str, Files, &str, i32); 5] = [
        ("syntax", &[spinfile, ("a.dzg", b"def\n")], "a.dzg:1:4:", 1),
        (
            "names",
            &[spinfile, ("a.dzg", b"puts y\n")],
            "a.dzg:1:6:",
            1,
        ),
        ("spinfile", &[("Spinfile", b"end\n")], "Spinfile:1:1:", 1),
        (
            "constant",
            &[spinfile, ("a.dzg", b"X = [1][5]\n")],
            "a.dzg:1:5: IndexError: ",
            1,
        ),
        ("exit", &[spinfile, ("a.dzg", b"X = exit(4)\n")], "", 4),
    ];
    for (name, files, start, expected) in cases {
        let folder = save_project(&format!("console-broken-{name}"), files);
        let (out, errors, code) = run_in(&folder, "puts 1\n");
        assert_eq!((out.as_str(), code), ("", expected), "{name}: {errors}");
        assert!(errors.starts_with(start), "{name}: {errors}");
    }
}

/// Words from Ruby give a hint at once and do not wait for `end`.
#[test]
fn words_of_ruby() {
    let (out, errors, code) = run("x = not true\nuntil x\ncase 5\nwhen 1\n1 + 1\nensure\n");
    assert_eq!((out.as_str(), code), ("=> 2\n", 0), "{errors}");
    let lines = first_lines(&errors);
    let starts = [
        ("(console 1):1:5:", "`!`"),
        ("(console 2):1:1:", "`while !(...)`"),
        ("(console 3):2:1:", "`in 1`"),
        ("(console 5):1:1:", "`finally`"),
    ];
    assert_eq!(lines.len(), starts.len(), "{errors}");
    for (line, (start, advice)) in lines.iter().zip(starts) {
        assert!(line.starts_with(start) && line.contains(advice), "{line}");
    }
}

/// `unless` waits for `end`, and at the end of a line it does not.
#[test]
fn unless_waits_for_its_end() {
    let (out, errors, code) = run("unless false\n1\nelse\n2\nend\nputs 3 unless false\n4\n");
    assert_eq!((&*out, &*errors, code), ("=> 1\n3\n=> nil\n=> 4\n", "", 0));
}

// Types

#[test]
fn types_between_inputs() {
    let (out, errors, code) = run("x = 1\nx = \"a\"\nx\n");
    assert_eq!((&*out, code), ("=> 1\n=> 1\n", 0));
    let lines = first_lines(&errors);
    assert_eq!(lines.len(), 1, "{errors}");
    assert!(lines[0].starts_with("(console 2):1:1: "), "{errors}");
    assert!(lines[0].contains("`Int`") && lines[0].contains("`String`"));
    // The input with an error leaves nothing: neither a variable nor a function.
    let source = "x : Float = 1\nputs 5; y = 1 + true\ny\nx += 1\ndef f : Int\n  1.5\nend\nf()\n";
    let (out, errors, _) = run(source);
    assert_eq!(out, "=> 1.0\n=> 2.0\n");
    let lines = first_lines(&errors);
    assert_eq!(lines.len(), 4, "{errors}");
    assert!(lines[1].contains("unknown name `y`"), "{errors}");
    assert!(lines[2].contains("`.round`"), "{errors}");
    // Types of functions and constants are known later too.
    let source = "def two : Int\n  2\nend\nLIMIT = \"a\"\nputs two + LIMIT\n";
    let (out, errors, _) = run(source);
    assert_eq!(out, "=> \"a\"\n");
    assert!(first_lines(&errors)[0].contains("`Int` and `String`"));
}

#[test]
fn nil_between_inputs() {
    // A check and an assignment work only inside their own input.
    let source = "x : Int? = nil\nx + 1\nif x == nil\n  x = 5\n  puts x + 1\nend\nx + 1\n";
    let (out, errors, _) = run(source);
    assert_eq!(out, "=> nil\n6\n=> nil\n", "{errors}");
    let lines = first_lines(&errors);
    assert_eq!(lines.len(), 2, "{errors}");
    assert!(
        lines.iter().all(|line| line.contains("can be `nil`")),
        "{errors}"
    );
    // A lambda from an earlier input changes the variable.
    let source = "x : Int? = 5\nf = ->() { x = nil }\nif x\n  f.call\n  puts x + 1\nend\n";
    let (_, errors, _) = run(source);
    let lines = first_lines(&errors);
    assert_eq!(lines.len(), 1, "{errors}");
    assert!(lines[0].contains("can be `nil`"), "{errors}");
}

/// Two classes with one name are different types.
#[test]
fn class_declared_again() {
    let input = "class A\nend\ndef show(a : A)\n  puts 1\nend\nclass A\nend\nshow(A.new)\n";
    let (_, errors, _) = run(input);
    assert!(errors.contains("expected `A`, but this is `A`"), "{errors}");
    assert!(errors.contains("declared earlier"), "{errors}");
}

// Mixins

const NAMED: &str = "mixin Named\n  def hello : Int\n    1\n  end\nend\n";

#[test]
fn mixin_from_another_input() {
    check(
        &format!("{NAMED}class User\n  include Named\nend\nUser.new.hello\n"),
        "=> 1\n",
    );
    // A subclass and a struct see it too, and an own method of the struct goes first.
    check(
        &format!(
            "{NAMED}mixin Twice\n  include Named\n  def twice : Int\n    hello * 2\n  end\nend\n\
             class User\n  include Twice\nend\n\
             class Admin < User\n  def hello : Int\n    super + 9\n  end\nend\n\
             struct Point\n  include Twice\n  def hello : Int\n    super + 2\n  end\nend\n\
             User.new.twice\nAdmin.new.twice\nPoint.new.twice\n"
        ),
        "=> 2\n=> 20\n=> 6\n",
    );
}

#[test]
fn mixin_again() {
    let again = "mixin Named\n  def hello : Int\n    2\n  end\nend\n";
    check(
        &format!(
            "{NAMED}class User\n  include Named\nend\n{again}class Admin\n  include Named\nend\n\
             class Child < User\nend\nUser.new.hello\nAdmin.new.hello\nChild.new.hello\n"
        ),
        "=> 1\n=> 2\n=> 1\n",
    );
}

#[test]
fn wrong_mixin_changes_nothing() {
    let (out, errors, code) = run(&format!(
        "{NAMED}class User\n  include Named\n  def hello : Int\n    \"a\"\n  end\nend\n\
         class User\n  include Named\nend\nUser.new.hello\n"
    ));
    assert_eq!((&*out, code), ("=> 1\n", 0), "{errors}");
    assert_eq!(first_lines(&errors).len(), 1, "{errors}");
}

const VERSION: &str = "class Version\n  include Comparable\n  n : Int\n  \
                       def <=>(other : Version) : Int\n    n <=> other.n\n  end\nend\n";

#[test]
fn comparable() {
    let later = "def later?(a : Comparable, b : Comparable) : Bool\n  a > b\nend\n";
    check(
        &format!(
            "x = 1\n{VERSION}{later}later?(2, x)\nlater?(Version.new(n: 1), Version.new(n: 2))\n\
             [Version.new(n: 5), Version.new(n: 3)].min!.n\n"
        ),
        "=> 1\n=> true\n=> false\n=> 3\n",
    );
}

#[test]
fn json() {
    check(
        "struct A\ninclude Json\nn : Int\nend\nA.new(n: 1).to_json\n\
         JSON.parse(\"[2]\", Array(Int))\nx = JSON.parse(\"{\\\"n\\\": 2}\", A)\nx.n\n",
        "=> \"{\\\"n\\\":1}\"\n=> [2]\n=> A(n: 2)\n=> 2\n",
    );
}

#[test]
fn enumerable() {
    let bag = "class Bag\n  include Enumerable(Int)\n  def each(&block : Int -> nil)\n    \
               block.call(4)\n    block.call(2)\n  end\nend\nbag = Bag.new\n";
    let (out, errors, code) = run(&format!(
        "{bag}bag.sort\nbag.map {{ |n| n + 1 }}\nbag.nope\nbag.group_by\n\
         [1, 2].partition {{ |n| n > 1 }}\n(1..3).first(2)\nSet[2].max\n"
    ));
    let out: Vec<_> = out.lines().skip(1).collect();
    let expected = ["[2, 4]", "[5, 3]", "([2], [1])", "[1, 2]", "2"];
    let expected: Vec<_> = expected.iter().map(|text| format!("=> {text}")).collect();
    assert_eq!((out, code), (expected.iter().map(|x| &**x).collect(), 0));
    assert_eq!(first_lines(&errors).len(), 2, "{errors}");
}

/// An own declaration goes first from then on, and an input with an error takes nothing.
#[test]
fn own_comparable() {
    let own = "mixin Comparable\n  def hi : Int\n    7\n  end\nend\n";
    let user = "class User\n  include Comparable\nend\n";
    let (out, errors, code) = run(&format!(
        "{VERSION}{user}{own}{user}User.new.hi\nVersion.new(n: 1).n\n"
    ));
    assert_eq!((&*out, code), ("=> 7\n=> 1\n", 0), "{errors}");
    assert_eq!(first_lines(&errors).len(), 1, "{errors}");
}

#[test]
fn extensions() {
    let double = |body: &str| format!("extend Int\ndef double : Int\n{body}\nend\nend\n");
    let (out, errors, code) = run(&format!(
        "{}5.double\n{}5.double\nextend Int as Units\ndef minutes : Int\nself * 60\nend\nend\n\
         use Units\n5.minutes\n5.nope\n[1].map(&:double)\n",
        double("self"),
        double("self * 2"),
    ));
    let out: Vec<_> = out.lines().collect();
    assert_eq!((out, code), (vec!["=> 5", "=> 10", "=> 300", "=> [2]"], 0));
    assert_eq!(first_lines(&errors).len(), 1, "{errors}");
}

#[test]
fn mixin_from_an_extension() {
    let (out, errors, code) = run(
        "mixin Named\ndef hello : String\n\"hi\"\nend\nend\nextend Bool\ninclude Named\nend\n\
         true.hello\nclass User\nend\nextend User\ninclude Named\nend\nUser.new\n",
    );
    let out: Vec<_> = out.lines().collect();
    assert_eq!((out, code), (vec!["=> \"hi\"", "=> User()"], 0));
    assert_eq!(first_lines(&errors).len(), 1, "{errors}");
    assert!(errors.contains("not supported yet"), "{errors}");
}

#[test]
fn decorators() {
    let logged = |text: &str| {
        format!("decorator logged\naround do |call|\nputs \"{text}\"\ncall.run\nend\nend\n")
    };
    let function = |name: &str| format!("@logged\ndef {name} : Int\n5\nend\n");
    check(
        &format!(
            "{}{}one\n{}{}two\none\nclass A\n@logged\ndef go : Int\n6\nend\nend\nA.new.go\n",
            logged("a"),
            function("one"),
            logged("b"),
            function("two")
        ),
        "a\n=> 5\nb\n=> 5\na\n=> 5\nb\n=> 6\n",
    );
}

// Macros

#[test]
fn macro_in_the_console() {
    let double = "macro double(value)\n  quote\n    x = $value\n    x + x\n  end\nend\n";
    check(&format!("{double}double(4)\n"), "=> 8\n");
    check(
        &format!("{double}x = 5\ndouble(x + 1)\nx\n"),
        "=> 5\n=> 12\n=> 5\n",
    );
    let mixin = "mixin A\n  macro acc(n)\n    quote\n      $(n) : Int = 3\n    end\n  end\nend\n\
                 class B\n  include A\n  acc :hey\nend\nB.new.hey\n";
    check(mixin, "=> 3\n");
    let shout = "macro shout(text)\n  quote\n    \"#{$text}!\"\n  end\nend\n";
    check(
        &format!("{shout}x = 5\nshout\"a #{{x}}\"\n"),
        "=> 5\n=> \"a 5!\"\n",
    );
}

#[test]
fn errors_with_macros_in_the_console() {
    let double = "macro double(value)\n  quote\n    x = $value\n    x + x\n  end\nend\n";
    check_errors(
        &format!(
            "{double}double(oops)\ndouble = 5\ndef double\nend\ndouble(1)\nmacro double(x)\nend\n\
             macro bad(x)\n  puts 1\nend\nmacro bad(x)\n  quote\n    $x + 1\n  end\nend\nbad(4)\n1 / double(0)\n"
        ),
        "=> 2\n=> 5\n",
        &[
            "(console 2):1:8: unknown name `oops`: there is no variable or function called that",
            "(console 3):1:1: `double` is a macro, choose another name for the variable",
            "(console 4):1:5: `double` is a macro, choose another name for the function",
            "(console 6):1:7: macro `double` already exists",
            "(console 7):2:3: `puts` is not allowed in a macro: its code runs before the program",
            "(console 10):1:1: ZeroDivisionError: division by zero",
        ],
    );
}

#[test]
fn log_in_the_console() {
    let (out, errors, code) = run("Log.info(\"a\")\n");
    assert_eq!((&*out, &*errors, code), ("=> nil\n", "[info] a\n", 0));
}

#[test]
fn shared_table() {
    let table = "shared Hits : Table(String, Int)\n";
    let start = format!("{table}Hits[\"a\"] = 1\nHits[\"a\"]\n");
    check(&start, "=> 1\n=> 1\n");
    check(&format!("{start}{table}Hits.size\n"), "=> 1\n=> 1\n=> 0\n");
}

#[test]
fn update_of_a_shared_table() {
    let (out, errors, _) = run("shared Hits : Table(String, Int)
Hits.update(\"a\") { |old| 1 / (old ?? 0) }
Hits.update(\"a\") { |old| (old ?? 0) + 1 }
Hits[\"a\"]
");
    assert_eq!(out, "=> 1\n=> 1\n", "{errors}");
    assert!(errors.contains("division by zero"), "{errors}");
}

// Actors

const LOUD: &str = "actor Calc\n  def on_start\n    puts \"start\"\n  end\n  \
                    def div(n : Int) : Int\n    10 / n\n  end\nend\ncalc = Calc.spawn\n";

#[test]
fn actor_starts_again_after_the_input() {
    let input = format!("{LOUD}calc.div(0)\ncalc.div(5)\ncalc.div(0) rescue 1\n");
    let (out, errors, code) = run(&input);
    assert_eq!(code, 0);
    assert_eq!(
        out, "start\n=> Calc\nstart\n=> 2\nstart\n=> 1\n",
        "{errors}"
    );
    assert_eq!(
        first_lines(&errors),
        ["(console 1):6:5: ActorDown: Calc is down: division by zero"]
    );
    assert_eq!(errors.matches("actor down").count(), 2);
}

#[test]
fn limit_in_the_console() {
    let falls = "calc.div(0)\n".repeat(4);
    let (out, errors, code) = run(&format!("{LOUD}{falls}calc.div(5)\n"));
    assert_eq!(code, 0);
    assert_eq!(out, "start\n=> Calc\nstart\nstart\nstart\n", "{errors}");
    let lines = first_lines(&errors);
    assert_eq!(lines.len(), 5, "{errors}");
    assert!(lines[3].contains("4 times in 5 seconds"), "{errors}");
    assert!(lines[4].contains("Calc has stopped"), "{errors}");
}

#[test]
fn actors_stop_at_the_end() {
    let actor = "actor A\n  n : Int = 0\n  def add : Int\n    self.n += 1\n  end\n  \
                 def on_stop\n    puts \"stop #{n}\"\n  end\nend\na = A.spawn\na.add\n";
    for (end, code) in [("", 0), ("exit 3\n", 3), ("a.async.add\nexit 3\n", 3)] {
        let (out, errors, ended) = run(&format!("{actor}1 / 0\n{end}"));
        let count = if end.contains("async") { 2 } else { 1 };
        assert!(out.starts_with("=> A\n=> 1\n"), "{out}");
        assert!(out.ends_with(&format!("stop {count}\n")), "{out}");
        assert_eq!(out.matches("stop").count(), 1, "{out}");
        assert_eq!(ended, code);
        assert_eq!(first_lines(&errors).len(), 1, "{errors}");
    }
    let quits = actor.replace("puts \"stop #{n}\"", "exit 4");
    assert_eq!(run(&quits).2, 4);
}

#[test]
fn actor_with_a_key_lives_until_the_end() {
    let actor =
        "actor A\n  key id : Int\n  n : Int = 0\n  def add : Int\n    self.n += 1\n  end\nend\n";
    let (out, errors, code) = run(&format!("{actor}A.at(5).add\nA.at(5).add\nA.at(6).add\n"));
    assert_eq!((&*out, &*errors, code), ("=> 1\n=> 2\n=> 1\n", "", 0));
}

const METRICS: &str = "single actor Metrics\n  n : Int = 0\n  def add : Int\n    self.n += 1\n  \
                       end\n  def fail : Int\n    1 / 0\n  end\nend\n";

#[test]
fn single_actor_lives_until_the_end() {
    let twice = "def twice : Int\n  Metrics.add\n  Metrics.add\nend\n";
    let input = format!("{METRICS}{twice}Metrics.add\nMetrics.add\n{METRICS}Metrics.add\ntwice\n");
    let (out, errors, code) = run(&input);
    // The code from an earlier input keeps the old one.
    let expected = ("=> 1\n=> 2\n=> 1\n=> 4\n", "", 0);
    assert_eq!((&*out, &*errors, code), expected);

    let (out, errors, code) = run(&format!(
        "{METRICS}Metrics.add\nMetrics.fail\nMetrics.add\n"
    ));
    assert_eq!((&*out, code), ("=> 1\n=> 1\n", 0), "{errors}");
    let panic = "(console 1):7:5: ActorDown: Metrics is down: division by zero";
    assert_eq!(first_lines(&errors), [panic]);
}

#[test]
fn supervisor_in_the_console() {
    let root = "supervisor Root\n  limit 0, within: 5.seconds\n  child Metrics\nend\n";
    let input = format!("{METRICS}Metrics.add\n{root}Metrics.add\nMetrics.fail\nMetrics.add\n");
    let (out, errors, code) = run(&input);
    assert_eq!((&*out, code), ("=> 1\n=> 2\n", 0), "{errors}");
    let lines = first_lines(&errors);
    assert!(lines[0].contains("1 time in 5 seconds"), "{errors}");
    assert!(lines[1].contains("Metrics has stopped"), "{errors}");
}

#[test]
fn repeated_supervisor_in_the_console() {
    let mailer = METRICS
        .replace("single actor Metrics", "actor Mailer")
        .replace(
            "def add",
            "def on_start\n    puts \"start\"\n  end\n  def add",
        );
    let root = |size: usize| format!("supervisor Root\n  pool Mailer, size: {size}\nend\n");
    let input = format!(
        "{mailer}{}Mailer.add\n{}Mailer.add\nsupervisor Root\n  child Nobody\nend\nMailer.add\n",
        root(1),
        root(2)
    );
    let (out, errors, code) = run(&input);
    let expected = "start\n=> 1\nstart\n=> 2\n=> 3\n";
    assert_eq!((&*out, code), (expected, 0), "{errors}");
    assert!(errors.contains("no actor `Nobody`"), "{errors}");
}

#[test]
fn second_main_actor_in_the_console() {
    let input = "main actor Ui\nend\nmain actor Ui\nend\nmain actor Menu\nend\nputs Ui\n";
    let (out, errors, code) = run(input);
    assert_eq!((&*out, code), ("Ui\n=> nil\n", 0), "{errors}");
    let lines = first_lines(&errors);
    assert!(
        lines.len() == 1 && lines[0].contains("`main actor Ui`"),
        "{errors}"
    );
}

// Settings

#[test]
fn config_is_only_in_files() {
    let (out, errors, code) = run("config App\n  size : Int = 1\nend\nputs 5\n");
    assert_eq!((&*out, code), ("5\n=> nil\n", 0));
    assert!(
        errors.contains("`config`") && errors.contains("file"),
        "{errors}"
    );
    let folder = save_project(
        "console_config",
        &[
            ("Spinfile", b"dzyga \"0.1\"\n"),
            ("app.dzg", b"config App\n  size : Int = 7\nend\n"),
        ],
    );
    let (out, _, code) = run_in(&folder, "App.size\nDzyga.env\n");
    assert_eq!((&*out, code), ("=> 7\n=> :development\n", 0));
}

// Messages without waiting

const LIST: &str =
    "actor A\n  def say(n : Int) : Int\n    puts n\n    10 / n\n  end\nend\na = A.spawn\n";

#[test]
fn an_input_waits_for_messages() {
    let (out, errors, _) = run(&format!("{LIST}a.async.say(1)\nputs 5\n"));
    assert_eq!(out, "=> A\n1\n=> <future>\n5\n=> nil\n", "{errors}");
}

/// A failed input leaves its messages, and they go before the next input.
#[test]
fn messages_after_a_failed_input() {
    let (out, errors, _) = run(&format!(
        "{LIST}[a.async.say(1).to_s, [1][5].to_s]\nputs 5\n"
    ));
    assert_eq!(out, "=> A\n1\n5\n=> nil\n", "{errors}");
    let (out, errors, _) = run(&format!("{LIST}f = a.async.say(0)\nf.await rescue 7\n"));
    assert_eq!(out, "=> A\n0\n=> <future>\n=> 7\n", "{errors}");
}

/// A message that has not answered in time goes on when its actor is needed in a later input.
#[test]
fn messages_put_aside() {
    let (out, errors, _) = run("shared Flags : Table(String, Bool)
actor Calc
  done : Int = 0
  def wait : Int
    while !(Flags[\"go\"] ?? false)
    end
    self.done += 1
  end
  def done : Int
    done
  end
end
calc = Calc.spawn
calc.within(1.seconds).wait rescue -1
5
Flags[\"go\"] = true
calc.done
");
    assert_eq!(out, "=> Calc\n=> -1\n=> 5\n=> true\n=> 1\n", "{errors}");
    assert_eq!(errors, "");
}

#[test]
fn name_from_the_top() {
    let input = "module Http
  MAX = 1
end
module Shop
  module Http
    MAX = 2
  end
  def max : Int
    ::Http::MAX
  end
end
Shop.max
";
    let (out, errors, code) = run(input);
    assert_eq!((&*errors, code), ("", 0));
    assert!(out.ends_with("1\n"), "{out}");
}

#[test]
fn struct_of_one_value() {
    check(
        "struct OrderId(Int)\nid = OrderId.new(5)\nid\nputs id\n",
        "=> OrderId(5)\n=> OrderId(5)\n5\n=> nil\n",
    );
    // One letter is a parameter, and fields come next.
    check(
        "struct Box(T)\n  item : T\nend\nBox(Int).new(item: 5)\n",
        "=> Box(item: 5)\n",
    );
    check(
        "struct Pair(A, B)\n  a : A\n  b : B\nend\nPair(Int, Int).new(a: 5, b: 6)\n",
        "=> Pair(a: 5, b: 6)\n",
    );
    check_errors(
        "struct Box(T)\n",
        "",
        &["(console 1):1:1: `struct Box(T)` needs fields"],
    );
}

#[test]
fn second_names_of_types() {
    check(
        "type Rows = Array(Int)\na : Rows = [1]\ntype Rows = Array(String)\n\
         b : Rows = [\"a\"]\na\ntype Table = Rows\nJSON.parse(\"[\\\"b\\\"]\", Table)\n",
        "=> [1]\n=> [\"a\"]\n=> [1]\n=> [\"b\"]\n",
    );
    check_errors(
        "type Rows = Array(Rwo)\ntype Rows = Array(Int)\nx : Rows = 5\n",
        "",
        &[
            "(console 1):1:19: there is no type `Rwo`",
            "(console 3):1:12: expected `Rows`, that is `Array(Int)`, but this is `Int`",
        ],
    );
}
