mod common;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use common::*;

fn dzyga(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn prints_version() {
    let out = dzyga(&["--version"]);
    assert!(out.status.success());
    let expected = format!("dzyga {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);
}

#[test]
fn prints_help_without_arguments() {
    let out = dzyga(&[]);
    assert!(out.status.success());
    assert!(String::from_utf8(out.stdout).unwrap().contains("--version"));
}

#[test]
fn rejects_unknown_arguments() {
    let out = dzyga(&["no-such"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8(out.stderr).unwrap().contains("no-such"));
}

#[test]
fn help_names_watch() {
    let out = dzyga(&["--help"]);
    let help = String::from_utf8(out.stdout).unwrap();
    assert!(
        help.contains("dzyga run [--watch] FILE.dzg [ARGS]"),
        "{help}"
    );
    let mut lines = help.lines().map(str::trim);
    let option = lines.find(|line| line.starts_with("--watch"));
    assert!(option.unwrap().contains("after every change"), "{help}");
}

// Language of messages

/// Every letter in the text of the command is Latin.
#[track_caller]
fn check_latin(text: &str) {
    let mut letters = text.chars().filter(|c| c.is_alphabetic()).peekable();
    assert!(letters.peek().is_some(), "no letters: {text:?}");
    assert!(letters.all(|c| c.is_ascii()), "{text}");
}

/// Runs a program from the file `a.dzg` in its own directory. The path in messages is only the file
/// name.
fn run_by_name(name: &str, source: &str) -> (Option<i32>, String, String) {
    let folder = save_project(name, &[("a.dzg", source.as_bytes())]);
    dzyga_in(&folder, &["run", "a.dzg"])
}

#[test]
fn help_is_in_english() {
    let out = dzyga(&["--help"]);
    assert!(out.status.success());
    check_latin(&String::from_utf8(out.stdout).unwrap());
}

#[test]
fn errors_before_the_start_are_in_english() {
    for (name, source, place) in [
        ("latin_syntax", "x = 5 +", "a.dzg:1:8: "),
        ("latin_function", "missing(1)", "a.dzg:1:1: "),
    ] {
        let (code, stdout, stderr) = run_by_name(name, source);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{name}");
        assert!(stderr.starts_with(place), "{stderr}");
        check_latin(&stderr);
    }
}

#[test]
fn text_of_the_program_is_kept() {
    let source = "panic \"τέλος\"";
    let (code, stdout, stderr) = run_by_name("latin_panic", source);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(stderr.contains("PanicError: τέλος\n"), "{stderr}");
    assert!(stderr.contains(&format!("\n{source}\n")), "{stderr}");
    let own = stderr.replacen(&format!("\n{source}\n"), "\n", 1);
    check_latin(&own.replacen("τέλος", "", 1));
}

// dzyga run

/// Options go before the file name.
#[test]
fn wrong_options_of_run() {
    for (args, problem) in [
        (&["run"][..], "no file given"),
        (&["run", "--watch"], "no file given"),
        (&["run", "--wach", "a.dzg"], "unknown option `--wach`"),
        (
            &["run", "--watch", "--fast", "a.dzg"],
            "unknown option `--fast`",
        ),
    ] {
        let out = dzyga(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(
            stderr.starts_with(&format!("dzyga: {problem}\n")),
            "{stderr}"
        );
        assert!(stderr.contains("Usage: dzyga run"), "{stderr}");
    }
}

#[test]
fn watch_after_the_file_is_an_argument() {
    let result = run_with_args("args_watch", "puts ARGS", &["--watch"]);
    let expected = (Some(0), "[\"--watch\"]\n".to_string(), String::new());
    assert_eq!(result, expected);
}

#[test]
fn file_that_starts_with_a_dash() {
    let folder = save_project("file_with_a_dash", &[("-a.dzg", b"puts 1")]);
    let done = (Some(0), "1\n".to_string(), String::new());
    assert_eq!(dzyga_in(&folder, &["run", "./-a.dzg"]), done);
}

/// A temporary file `name.dzg` with this program.
fn save(name: &str, source: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.dzg"));
    fs::write(&path, source).unwrap();
    path
}

/// Runs a program from a temporary file `name.dzg`.
fn run_source(name: &str, source: &str) -> (Option<i32>, String, String) {
    run_with_args(name, source, &[])
}

/// The same with program arguments.
fn run_with_args(name: &str, source: &str, args: &[&str]) -> (Option<i32>, String, String) {
    let path = save(name, source);
    let out = dzyga(&[&["run", path.to_str().unwrap()], args].concat());
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    (out.status.code(), stdout, stderr)
}

#[test]
fn runs_examples() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for name in [
        "hello",
        "variables",
        "functions",
        "control_flow",
        "unless",
        "blocks",
        "lambdas",
        "fields",
        "classes",
        "inheritance",
        "modules",
        "kernel",
        "matching",
        "enums",
        "nil",
        "collections",
        "errors",
        "error_groups",
        "short_forms",
        "ruby_syntax",
        "ruby_operators",
        "strings",
        "numbers",
        "structs",
        "struct_of_one",
        "type_names",
        "arrays",
        "generics",
        "type_arguments",
        "mixins",
        "comparable",
        "enumerable",
        "extensions",
        "decorators",
        "memoized",
        "macros",
        "auditable",
        "json",
        "config",
        "actors",
        "actor_restarts",
        "single_actors",
        "supervisor",
        "parallel_map",
        "shared_table",
        "futures",
        "actor_timeouts",
        "actor_stop",
        "keyed_actors",
        "timers",
        "contracts",
        "constructors",
        "code_errors",
    ] {
        // The log can have the name of the file as it was in the command.
        let out = Command::new(env!("CARGO_BIN_EXE_dzyga"))
            .env_remove("DZYGA_ENV")
            .args(["run", &format!("{name}.dzg")])
            .current_dir(&examples)
            .output()
            .unwrap();
        let expected = fs::read(examples.join(format!("{name}.out"))).unwrap();
        assert_eq!(out.status.code(), Some(0), "{name}");
        assert!(
            out.stdout == expected,
            "{name}: the output differs from .out"
        );
        // The log of the program, if it has one.
        let log = fs::read(examples.join(format!("{name}.err"))).unwrap_or_default();
        assert!(
            out.stderr == log,
            "{name}: the error stream differs from .err"
        );
    }
}

/// An error stops it at the end.
#[test]
fn runs_on_error_example() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let out = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .args(["run", "on_error.dzg"])
        .current_dir(&examples)
        .output()
        .unwrap();
    let read = |name: &str| fs::read_to_string(examples.join(name)).unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(String::from_utf8(out.stdout).unwrap(), read("on_error.out"));
    assert_eq!(String::from_utf8(out.stderr).unwrap(), read("on_error.err"));
}

/// The command from `examples/README.md`.
#[test]
fn runs_script_example() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let out = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .arg("run")
        .arg(examples.join("script.dzg"))
        .arg("100")
        .stdin(fs::File::open(examples.join("script.in")).unwrap())
        .output()
        .unwrap();
    let expected = fs::read(examples.join("script.out")).unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert!(out.stdout == expected, "the output differs from .out");
    assert!(out.stderr.is_empty());
}

#[test]
fn runs_empty_file() {
    let nothing = (Some(0), String::new(), String::new());
    assert_eq!(run_source("empty", ""), nothing);
    assert_eq!(run_source("comment", "# empty\n"), nothing);
}

#[test]
fn run_needs_exactly_one_file() {
    let out = dzyga(&["run"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.contains("dzyga run [--watch] FILE.dzg [ARGS]"),
        "{stderr}"
    );
}

#[test]
fn second_file_is_an_argument() {
    let other = save("second_file", "puts \"second\"");
    let other = other.to_str().unwrap();
    let (code, stdout, stderr) = run_with_args("first_file", "puts ARGS", &[other]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert_eq!(stdout, format!("[{other:?}]\n"));
}

#[test]
fn arguments_after_the_file() {
    for (name, args, expected) in [
        ("args", &["x", "y z", ""][..], "[\"x\", \"y z\", \"\"]\n"),
        ("args_none", &[], "[]\n"),
        (
            "args_options",
            &["--help", "--", "-V"],
            "[\"--help\", \"--\", \"-V\"]\n",
        ),
    ] {
        let result = run_with_args(name, "puts ARGS", args);
        assert_eq!(result, (Some(0), expected.into(), String::new()), "{name}");
    }
}

#[cfg(unix)]
#[test]
fn argument_that_is_not_utf8() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let path = save("args_bytes", "puts 1");
    let out = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .arg("run")
        .arg(path)
        .args([OsStr::new("a"), OsStr::from_bytes(b"\xFF")])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.contains("program argument number 2 is not UTF-8"),
        "{stderr}"
    );
}

#[test]
fn question_is_seen_before_the_answer() {
    let path = save(
        "question",
        "puts \"Name?\"\nname = gets\nputs \"Hello, #{name}\"",
    );
    let child = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .arg("run")
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = Running(child);
    let mut stdin = child.0.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.0.stdout.take().unwrap());
    // Another thread reads: if there is no question, the reading will not end by itself.
    let (send, seen) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        send.send(line).unwrap();
        let mut rest = String::new();
        stdout.read_to_string(&mut rest).unwrap();
        send.send(rest).unwrap();
    });
    let question = seen.recv_timeout(LIMIT).expect("the question is not seen");
    assert_eq!(question, "Name?\n");
    stdin.write_all("Anya\n".as_bytes()).unwrap();
    let answer = seen.recv_timeout(LIMIT).expect("the program did not end");
    assert_eq!(answer, "Hello, Anya\n");
}

#[cfg(unix)]
#[test]
fn folder_instead_of_input() {
    let path = save("folder_input", "puts 1\nputs gets");
    let out = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .arg("run")
        .arg(path)
        .stdin(fs::File::open(env!("CARGO_TARGET_TMPDIR")).unwrap())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stdout, b"1\n");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.contains(":2:6: InputError: could not read the input: it is a directory"),
        "{stderr}"
    );
}

#[test]
fn dbg_does_not_change_the_output() {
    let (code, stdout, stderr) = run_source("dbg", "x = 5\nputs dbg(x * 2)");
    assert_eq!((code, stdout.as_str()), (Some(0), "10\n"));
    assert!(stderr.ends_with("dbg.dzg:2:6: x * 2 = 10\n"), "{stderr}");
    assert_eq!(stderr.lines().count(), 1);
}

#[test]
fn dbg_keeps_the_order_in_one_file() {
    let path = save("dbg_order", "puts \"a\"\ndbg(1)\nputs \"b\"");
    let both = Path::new(env!("CARGO_TARGET_TMPDIR")).join("dbg_order.txt");
    let file = fs::File::create(&both).unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .arg("run")
        .arg(&path)
        .stdout(file.try_clone().unwrap())
        .stderr(file)
        .status()
        .unwrap();
    assert!(status.success());
    let expected = format!("a\n{}:2:1: 1 = 1\nb\n", path.display());
    assert_eq!(fs::read_to_string(both).unwrap(), expected);
}

/// The error stream has only the `panic` itself.
#[test]
fn dbg_with_a_panic_prints_nothing() {
    let (code, stdout, stderr) = run_source("dbg_panic", "dbg(1 / 0)");
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(
        stderr.contains(":1:5: ZeroDivisionError: division by zero\ndbg(1 / 0)\n"),
        "{stderr}"
    );
    assert_eq!(stderr.lines().count(), 3, "{stderr}");
}

#[test]
fn log_keeps_the_order_in_one_file() {
    let path = save("log_order", "puts \"a\"\nLog.error(\"b\")\nputs \"c\"");
    let both = Path::new(env!("CARGO_TARGET_TMPDIR")).join("log_order.txt");
    let file = fs::File::create(&both).unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .arg("run")
        .arg(&path)
        .stdout(file.try_clone().unwrap())
        .stderr(file)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(0));
    assert_eq!(fs::read_to_string(both).unwrap(), "a\n[error] b\nc\n");
}

/// The record is not printed if something stops its arguments.
#[test]
fn log_with_a_panic_prints_nothing() {
    let to_s = "class A\n  def to_s : String\n    panic \"no\"\n  end\nend\n";
    for (name, source, place) in [
        (
            "log_panic",
            "Log.info(\"a\", x: 1 / 0)".to_string(),
            ":1:18: ZeroDivisionError: division by zero",
        ),
        (
            "log_to_s",
            format!("{to_s}Log.info(\"a\", x: A.new)"),
            ":3:5: PanicError: no",
        ),
    ] {
        let (code, stdout, stderr) = run_source(name, &source);
        assert_eq!((code, stdout.as_str()), (Some(1), ""));
        assert!(stderr.contains(place), "{stderr}");
        assert!(!stderr.contains("[info]"), "{stderr}");
    }
}

/// Nobody reads any of the streams, as after `dzyga --help | true`.
#[test]
fn help_into_a_closed_pipe() {
    let run = |args: &[&str], is_out: bool| {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
        command.args(args).stdin(Stdio::null());
        if is_out {
            command.stdout(writer).stderr(Stdio::piped());
        } else {
            command.stdout(Stdio::piped()).stderr(writer);
        }
        let done = command.output().unwrap();
        let text = String::from_utf8([done.stdout, done.stderr].concat()).unwrap();
        (done.status.code(), text)
    };
    for args in [&[][..], &["--help"], &["--version"]] {
        let (code, stderr) = run(args, true);
        assert_eq!(code, Some(1), "{args:?}: {stderr}");
        assert!(stderr.contains("could not write the output"), "{stderr}");
        assert!(!stderr.contains("panicked"), "{stderr}");
    }
    assert_eq!(run(&["bad"], false), (Some(2), String::new()));
    let broken = save("closed_errors", "puts nope");
    let broken = broken.to_str().unwrap();
    for command in ["run", "check", "test", "expand"] {
        let (code, stdout) = run(&[command, broken], false);
        let wanted = if command == "expand" { 0 } else { 1 };
        assert_eq!(code, Some(wanted), "{command}: {stdout}");
    }
}

/// Like `dzyga run a.dzg | head -1`: an error message, not a Rust panic.
#[test]
fn closed_output_is_an_error_not_a_crash() {
    let path = save(
        "closed_output",
        "for n in 1..200_000\n  puts n\nend\nexit 0",
    );
    let child = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .arg("run")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = Running(child);
    let mut line = String::new();
    let mut stdout = BufReader::new(child.0.stdout.take().unwrap());
    stdout.read_line(&mut line).unwrap();
    assert_eq!(line, "1\n");
    drop(stdout);
    let mut stderr = String::new();
    let mut from = child.0.stderr.take().unwrap();
    from.read_to_string(&mut stderr).unwrap();
    assert!(stderr.contains("could not write the output"), "{stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
    assert_eq!(child.0.wait().unwrap().code(), Some(1));
}

#[test]
fn reports_missing_file() {
    let out = dzyga(&["run", "missing.dzg"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("`missing.dzg`: no such file"), "{stderr}");
}

#[test]
fn error_in_the_last_line_stops_everything() {
    // An error in the text, in parsing and in names.
    for (name, last, place) in [
        ("text_error", "x = 'a'", ":2:5: "),
        ("parse_error", "puts 1 +", ":2:9: "),
        ("name_error", "puts nmae", ":2:6: "),
    ] {
        let (code, stdout, stderr) = run_source(name, &format!("puts \"a\"\n{last}"));
        assert_eq!(code, Some(1), "{name}");
        assert_eq!(stdout, "", "{name}");
        assert!(stderr.contains(place), "{stderr}");
    }
}

#[test]
fn warning_does_not_stop_the_program() {
    let source = "n = 10\nfor n in 1..2\n  puts n\nend\nputs n\n";
    let (code, stdout, stderr) = run_source("warning", source);
    assert_eq!(code, Some(0));
    assert_eq!(stdout, "1\n2\n10\n");
    assert!(
        stderr.contains(":2:1: warning: `n` already exists"),
        "{stderr}"
    );
}

#[test]
fn reports_construction_of_next_stage() {
    let source = "error NotFound
end
puts 1
begin
  raise NotFound.new
rescue e : NotFound
  case e
    in _ : NotFound then 1
  end
end";
    let (code, stdout, stderr) = run_source("next_stage", source);
    assert_eq!(code, Some(1));
    assert_eq!(stdout, "");
    assert!(stderr.contains(":8:12: not supported yet"), "{stderr}");
    assert!(stderr.ends_with("\n           ^^^^^^^^\n"), "{stderr}");
}

#[test]
fn exit_codes() {
    for (name, exit, status) in [
        ("exit_one", "exit 1", 1),
        ("exit_three", "exit 3", 3),
        ("exit_zero", "exit", 0),
        ("exit_parens", "exit()", 0),
        ("exit_300", "exit 300", 44),
        ("exit_256", "exit 256", 0),
        ("exit_minus", "exit(-1)", 255),
        ("exit_finally", "begin\n  exit 1\nfinally\n  exit 2\nend", 2),
        (
            "exit_error",
            "error A\nend\nbegin\n  raise A.new\nfinally\n  exit 4\nend",
            4,
        ),
    ] {
        let result = run_source(name, &format!("puts \"a\"\n{exit}\nputs \"b\""));
        assert_eq!(
            result,
            (Some(status), "a\n".into(), String::new()),
            "{name}"
        );
    }
}

#[test]
fn exit_and_panic() {
    for (name, first, last) in [
        ("exit_then_panic", "exit 0", "1 / 0"),
        ("panic_then_exit", "1 / 0", "exit 0"),
        ("exit_wrong_code", "exit false", "2"),
    ] {
        // `exit false` is a type error in an ordinary file.
        let source = format!("# dynamic\nputs \"a\"\nbegin\n  {first}\nfinally\n  {last}\nend");
        let (code, stdout, stderr) = run_source(name, &source);
        assert_eq!((code, stdout.as_str()), (Some(1), "a\n"), "{name}");
        assert!(stderr.contains("Error: "), "{stderr}");
    }
}

/// Output bigger than the buffer is written before the exit.
#[test]
fn exit_keeps_long_output() {
    let source = "for n in 1..50_000\n  puts n\nend\nexit 3";
    let (code, stdout, stderr) = run_source("exit_long", source);
    assert_eq!((code, stderr.as_str()), (Some(3), ""));
    assert_eq!(stdout.lines().count(), 50_000);
    assert!(stdout.ends_with("\n50000\n"));
}

#[test]
fn runs_a_range_outside_of_a_loop() {
    let (code, stdout, _) = run_source("range", "x = 1..2\nputs x");
    assert_eq!((code, stdout.as_str()), (Some(0), "1..2\n"));
}

#[test]
fn runs_a_call_that_can_raise() {
    let source =
        "x = add(1, 2)\nputs x\ndef add(a : Int, b : Int) : Int raises Error\n  a + b\nend";
    let (code, stdout, _) = run_source("raises", source);
    assert_eq!((code, stdout.as_str()), (Some(0), "3\n"));
}

const FIND: &str = "error NotFound
  id : Int
  message : String = \"no user #{id}\"
end
def find(id : Int) : String raises NotFound
  raise NotFound.new(id: id) if id > 2
  \"user#{id}\"
end
";

#[test]
fn uncaught_error_keeps_output_and_shows_place() {
    let text = ":6:3: NotFound: no user 7\n  raise NotFound.new(id: id) if id > 2\n  ^^^";
    for (name, last) in [
        ("uncaught", "puts find(7)"),
        ("uncaught_block", "[7].each { |id| find(id) }"),
        ("uncaught_lambda", "f = ->() { find(7) }\nf.call"),
    ] {
        let (code, stdout, stderr) = run_source(name, &format!("{FIND}puts \"a\"\n{last}"));
        assert_eq!(code, Some(1), "{name}");
        assert_eq!(stdout, "a\n", "{name}");
        assert!(stderr.contains(text), "{stderr}");
    }
}

#[test]
fn uncaught_error_without_a_message_is_named_once() {
    let source = "error Invalid\n  field : String\nend\nraise Invalid.new(field: \"name\")";
    let (code, _, stderr) = run_source("uncaught_name", source);
    assert_eq!(code, Some(1));
    assert!(stderr.contains(":4:1: Invalid\nraise Invalid"), "{stderr}");
}

#[test]
fn many_errors_in_a_loop() {
    let source = format!(
        "{FIND}count = 0
for i in 1..1_000_000
  begin
    find(i + 2)
  rescue NotFound
    count += 1
  end
end
puts count"
    );
    let (code, stdout, _) = run_source("many_errors", &source);
    assert_eq!((code, stdout.as_str()), (Some(0), "1000000\n"));
}

#[test]
fn panic_keeps_output_and_shows_place() {
    let (code, stdout, stderr) = run_source("panic", "puts \"a\"\nputs 1 / 0");
    assert_eq!(code, Some(1));
    assert_eq!(stdout, "a\n");
    assert!(
        stderr.contains(":2:6: ZeroDivisionError: division by zero"),
        "{stderr}"
    );
}

#[test]
fn finally_runs_before_the_program_stops() {
    for (name, code, place) in [
        (
            "finally_error",
            "raise NotFound.new(id: 7)",
            ":10:3: NotFound: no user 7\n  raise NotFound",
        ),
        (
            "finally_panic",
            "1 / 0",
            ":10:3: ZeroDivisionError: division by zero\n  1 / 0",
        ),
    ] {
        let source = format!("{FIND}begin\n  {code}\nfinally\n  puts \"closed\"\nend\nputs 1");
        let (code, stdout, stderr) = run_source(name, &source);
        assert_eq!(code, Some(1), "{name}");
        assert_eq!(stdout, "closed\n", "{name}");
        assert!(stderr.contains(place), "{stderr}");
    }
}

/// Each pass leaves `begin` in its own way.
#[test]
fn many_finally_in_a_loop() {
    let source = format!(
        "{FIND}count = 0
for i in 1..1_000_000
  begin
    begin
      next if i % 3 == 0
      find(7) if i % 3 == 1
    finally
      count += 1
    end
  rescue NotFound
  end
end
puts count"
    );
    let (code, stdout, _) = run_source("many_finally", &source);
    assert_eq!((code, stdout.as_str()), (Some(0), "1000000\n"));
}

#[test]
fn endless_recursion_with_finally_is_a_panic() {
    let source = "class Counter
  writable count : Int = 0
end
def f(counter : Counter)
  f(counter)
finally
  counter.count += 1
end
f(Counter.new)";
    let (code, stdout, stderr) = run_source("finally_recursion", source);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(
        stderr.contains(":5:3: RecursionError: recursion is too deep"),
        "{stderr}"
    );
}

#[test]
fn endless_recursion_is_a_panic() {
    let (code, _, stderr) = run_source("recursion", "def f\n  f\nend\nf");
    assert_eq!(code, Some(1));
    assert!(
        stderr.contains(":2:3: RecursionError: recursion is too deep"),
        "{stderr}"
    );
}

#[test]
fn endless_recursion_through_blocks_is_a_panic() {
    let source = "def f\n  [1].each { |n| f }\nend\nf";
    let (code, _, stderr) = run_source("block_recursion", source);
    assert_eq!(code, Some(1));
    assert!(
        stderr.contains("RecursionError: recursion is too deep"),
        "{stderr}"
    );
}

#[test]
fn endless_recursion_through_a_lambda_is_a_panic() {
    let source = "f = ->() { 0 }\nf = ->() { f.call }\nf.call";
    let (code, _, stderr) = run_source("lambda_recursion", source);
    assert_eq!(code, Some(1));
    assert!(
        stderr.contains(":2:12: RecursionError: recursion is too deep"),
        "{stderr}"
    );
}

#[test]
fn deep_recursion_through_lazy_is_a_panic() {
    let source = "class Node
  tail : Node?
  lazy depth : Int = (tail?.depth ?? 0) + 1
end
node = Node.new(tail: nil)
for _ in 2..100_000
  node = Node.new(tail: node)
end
puts node.depth";
    let (code, stdout, stderr) = run_source("lazy_recursion", source);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(
        stderr.contains(":3:23: RecursionError: recursion is too deep"),
        "{stderr}"
    );
}

#[test]
fn long_chain_of_lambdas_does_not_crash() {
    let source = "def wrap(f : () -> Int) : (() -> Int)
  ->() { f.call }
end
f = ->() { 0 }
for _ in 1..1_000_000
  f = wrap(f)
end
puts \"end\"";
    let (code, stdout, _) = run_source("lambda_chain", source);
    assert_eq!((code, stdout.as_str()), (Some(0), "end\n"));
}

#[test]
fn long_chain_of_objects_does_not_crash() {
    let source = "class Node
  prev : Node?
end
node = Node.new(prev: nil)
for _ in 1..1_000_000
  node = Node.new(prev: node)
end
puts \"end\"";
    let (code, stdout, _) = run_source("object_chain", source);
    assert_eq!((code, stdout.as_str()), (Some(0), "end\n"));
}

#[test]
fn deeply_nested_array_does_not_crash() {
    let source = "# dynamic\na = [1]\nfor _ in 1..1_000_000\n  a = [a]\nend\nputs \"end\"";
    let (code, stdout, _) = run_source("nested", source);
    assert_eq!((code, stdout.as_str()), (Some(0), "end\n"));
}

#[test]
fn very_long_expression_does_not_crash() {
    let mut code = "1".to_string();
    for _ in 0..100 {
        code = format!("({code}){}", " + 1".repeat(900));
    }
    let (status, stdout, _) = run_source("long", &format!("puts {code}"));
    assert_eq!((status, stdout.as_str()), (Some(0), "90001\n"));
}

#[test]
fn long_chain_of_variants_does_not_crash() {
    let source = "enum List
  empty
  more(rest : List)
end
list : List = :empty
for _ in 1..1_000_000
  list = List.more(list)
end
puts \"end\"";
    let (code, stdout, _) = run_source("variant_chain", source);
    assert_eq!((code, stdout.as_str()), (Some(0), "end\n"));
}

#[test]
fn failed_assert_stops_the_program() {
    let source = "puts \"a\"\nassert 1 == 2\nputs \"b\"";
    let (code, stdout, stderr) = run_source("failed_assert", source);
    assert_eq!((code, stdout.as_str()), (Some(1), "a\n"));
    assert!(stderr.contains(":2:8: assert failed\n"), "{stderr}");
    assert!(
        stderr.ends_with("\nassert 1 == 2\n       ^^^^^^\n"),
        "{stderr}"
    );
}

#[test]
fn failed_assert_raises_stops_the_program() {
    let source = "error A\nend\nputs \"a\"\nassert_raises(A) do\n  1\nend\nputs \"b\"";
    let (code, stdout, stderr) = run_source("failed_assert_raises", source);
    assert_eq!((code, stdout.as_str()), (Some(1), "a\n"));
    assert!(
        stderr.contains(":4:1: assert_raises failed\n  expected: A\n  got:      no error\n"),
        "{stderr}"
    );
    assert!(
        stderr.ends_with("\nassert_raises(A) do\n^^^^^^^^^^^^^^^^^^^\n"),
        "{stderr}"
    );
}

#[test]
fn exit_in_to_s_does_not_hide_a_failed_assert() {
    let source = "class A\n  def to_s : String\n    exit 0\n  end\nend\nassert A.new == A.new";
    let (code, _, stderr) = run_source("assert_and_exit", source);
    assert_eq!(code, Some(1));
    for part in ["assert failed", "could not show the values"] {
        assert!(stderr.contains(part), "{stderr}");
    }
}

#[test]
fn run_does_not_run_tests() {
    let source = "puts \"a\"\ntest \"b\" do\n  puts \"b\"\n  assert false\nend";
    let result = run_source("skips_tests", source);
    assert_eq!(result, (Some(0), "a\n".into(), String::new()));
}

#[test]
fn run_checks_tests() {
    let source = "puts \"a\"\ntest \"b\" do\n  assert addd(2, 3) == 5\nend";
    let (code, stdout, stderr) = run_source("typo_in_a_test", source);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(
        stderr.contains(":3:10: there is no function `addd`"),
        "{stderr}"
    );
}

#[test]
fn run_skips_the_tests_of_the_example() {
    let out = dzyga_in_repo(&["run", "examples/tests.dzg"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "fee 2\n");
    assert!(out.stderr.is_empty());
}

// Project

/// Runs the command from this directory.
fn dzyga_in(folder: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    (out.status.code(), stdout, stderr)
}

#[test]
fn good_spinfile() {
    for (i, spinfile) in ["# Shop\ndzyga \"0.1\"\n", "", "# empty"]
        .iter()
        .enumerate()
    {
        let code = b"test \"a\" do\n  assert 1 == 2\nend\ndbg 1 + 1\nputs 1";
        let files = [("Spinfile", spinfile.as_bytes()), ("main.dzg", code)];
        let folder = save_project(&format!("good_spinfile_{i}"), &files);
        let (code, stdout, stderr) = dzyga_in(&folder, &["run", "main.dzg"]);
        assert_eq!((code, stdout.as_str()), (Some(0), "1\n"), "{stderr}");
        assert_eq!(stderr, "main.dzg:4:1: 1 + 1 = 2\n");
        // `Spinfile` comes earlier among the sources, but places in the report do not change.
        let (code, stdout, stderr) = dzyga_in(&folder, &["test", "main.dzg"]);
        assert_eq!((code, stderr.as_str()), (Some(1), ""));
        assert!(
            stdout.contains("1. a (main.dzg:1)\nmain.dzg:2:10: assert"),
            "{stdout}"
        );
    }
}

#[test]
fn error_in_spinfile() {
    let main = b"puts 1\ntest \"a\" do\nend";
    let files: [(&str, &[u8]); 2] = [
        ("shop/Spinfile", b"# \xC3\xA9\ndzyga \"0.2\"\n"),
        ("shop/bin/main.dzg", main),
    ];
    let folder = save_project("error_in_spinfile", &files);
    let full = folder.join("shop/bin/main.dzg");
    let full = full.to_str().unwrap();
    for command in ["run", "test"] {
        for (from, file, spinfile) in [
            ("", "shop/bin/main.dzg", "shop/Spinfile".to_string()),
            ("shop", "bin/main.dzg", "Spinfile".to_string()),
            ("shop/bin", "main.dzg", "../Spinfile".to_string()),
            ("", full, folder.join("shop/Spinfile").display().to_string()),
        ] {
            let (code, stdout, stderr) = dzyga_in(&folder.join(from), &[command, file]);
            assert_eq!((code, stdout.as_str()), (Some(1), ""), "{command} {file}");
            assert!(stderr.starts_with(&format!("{spinfile}:2:7: ")), "{stderr}");
            assert!(
                stderr.ends_with("\ndzyga \"0.2\"\n      ^^^^^\n"),
                "{stderr}"
            );
        }
    }
}

#[test]
fn error_in_spinfile_of_all_tests() {
    let files: [(&str, &[u8]); 2] = [
        ("Spinfile", b"# a\ndzyga \"0.2\"\n"),
        ("main.dzg", b"puts 1\ntest \"a\" do\nend"),
    ];
    let folder = save_project("error_in_spinfile_of_all_tests", &files);
    let (code, stdout, stderr) = dzyga_in(&folder, &["test"]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(stderr.starts_with("Spinfile:2:7: "), "{stderr}");
}

#[test]
fn spinfile_that_is_not_utf8() {
    let files: [(&str, &[u8]); 2] = [("Spinfile", b"# \xFF"), ("main.dzg", b"puts 1")];
    let folder = save_project("spinfile_not_utf8", &files);
    let (code, stdout, stderr) = dzyga_in(&folder, &["run", "main.dzg"]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(
        stderr.contains("`Spinfile`") && stderr.contains("UTF-8"),
        "{stderr}"
    );
}

#[cfg(unix)]
#[test]
fn spinfile_that_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;

    let folder = save_project(
        "spinfile_closed",
        &[("Spinfile", b""), ("main.dzg", b"puts 1")],
    );
    let spinfile = folder.join("Spinfile");
    fs::set_permissions(&spinfile, fs::Permissions::from_mode(0o000)).unwrap();
    // For root there are no closed files.
    if fs::read(&spinfile).is_ok() {
        return;
    }
    let (code, stdout, stderr) = dzyga_in(&folder, &["run", "main.dzg"]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(stderr.contains("`Spinfile`: access denied"), "{stderr}");
}

/// Runs `file` from the `from` directory of this project.
fn run_in(folder: &Path, from: &str, file: &str) -> (Option<i32>, String, String) {
    dzyga_in(&folder.join(from), &["run", file])
}

/// The program reached the end, the error stream is empty.
#[track_caller]
fn check_run(folder: &Path, file: &str, expected: &str) {
    let done = (Some(0), expected.to_string(), String::new());
    assert_eq!(run_in(folder, "", file), done);
}

/// The program did not start, the error stream has this text.
#[track_caller]
fn check_not_started(folder: &Path, file: &str, text: &str) {
    let (code, stdout, stderr) = run_in(folder, "", file);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert!(stderr.contains(text), "{stderr}");
}

const HELLO: &[u8] = "def hello : String\n  \"hello\"\nend".as_bytes();

#[test]
fn root_is_above_the_file() {
    let files: [(&str, &[u8]); 3] = [
        ("shop/Spinfile", b""),
        ("shop/text.dzg", HELLO),
        ("shop/bin/start.dzg", b"puts hello"),
    ];
    let folder = save_project("root_above", &files);
    check_run(&folder, "shop/bin/start.dzg", "hello\n");
}

/// The test directory is inside the repository: there must be no `Spinfile` above it either.
#[test]
fn file_without_a_project() {
    let folder = save_project("no_project", &[("a.dzg", b"puts hello"), ("b.dzg", HELLO)]);
    check_not_started(&folder, "a.dzg", "a.dzg:1:6: unknown name `hello`");
}

/// The hint for words from Ruby is also given in other project files.
#[test]
fn words_of_ruby_in_a_project() {
    for (name, code, text) in [
        (
            "ruby_until",
            "def hello\n  puts 1 until true\nend",
            "lib.dzg:2:10: there is no `until` keyword, write `while !(...)`",
        ),
        (
            "ruby_yield",
            "def hello\n  yield 1\nend",
            "lib.dzg:2:3: there is no `yield` keyword, take the block as the parameter `&block`",
        ),
    ] {
        let files: [(&str, &[u8]); 3] = [
            ("Spinfile", b""),
            ("lib.dzg", code.as_bytes()),
            ("main.dzg", b"hello()"),
        ];
        check_not_started(&save_project(name, &files), "main.dzg", text);
    }
}

#[test]
fn project_inside_a_project() {
    let files: [(&str, &[u8]); 5] = [
        ("shop/Spinfile", b""),
        ("shop/text.dzg", HELLO),
        ("shop/main.dzg", b"puts hello"),
        ("shop/tools/Spinfile", b""),
        ("shop/tools/a.dzg", b"puts hello"),
    ];
    let folder = save_project("project_inside", &files);
    check_not_started(
        &folder,
        "shop/tools/a.dzg",
        "shop/tools/a.dzg:1:6: unknown name `hello`",
    );
    check_run(&folder, "shop/main.dzg", "hello\n");
}

#[cfg(unix)]
#[test]
fn links_in_a_project() {
    use std::os::unix::fs::symlink;

    let files: [(&str, &[u8]); 4] = [
        ("shop/Spinfile", b""),
        ("shop/lib/cart.dzg", b"class Cart\n  n : Int = 1\nend"),
        ("shop/main.dzg", b"puts Cart.new.n"),
        ("bin/readme.txt", b""),
    ];
    let folder = save_project("links", &files);
    let shop = fs::canonicalize(folder.join("shop")).unwrap();
    // A link to a project file from outside, to the root itself and a second name of a file inside.
    symlink(shop.join("main.dzg"), folder.join("bin/shop.dzg")).unwrap();
    symlink(&shop, folder.join("shop/again")).unwrap();
    symlink(shop.join("lib/cart.dzg"), folder.join("shop/copy.dzg")).unwrap();
    check_run(&folder, "bin/shop.dzg", "1\n");
    check_run(&folder, "shop/main.dzg", "1\n");
}

#[test]
fn files_of_a_project() {
    let files: [(&str, &[u8]); 9] = [
        ("Spinfile", b""),
        ("lib/shop/cart.dzg", b"class Cart\n  n : Int = 1\nend"),
        ("main.dzg", b"puts Cart.new.n"),
        // Below is what does not belong to the project.
        (".old/a.dzg", b"("),
        (".b.dzg", b"("),
        ("tools/Spinfile", b""),
        ("tools/c.dzg", b"("),
        ("notes.txt", b"("),
        (".try.dzg", b"puts Cart.new.n + 1"),
    ];
    let folder = save_project("files_of_a_project", &files);
    check_run(&folder, "main.dzg", "1\n");
    // A hidden file is included if it is the one being run, and then the commands of `main.dzg`
    // are extra.
    check_not_started(
        &folder,
        ".try.dzg",
        "main.dzg:1:1: the file being run is `.try.dzg`",
    );
    fs::write(folder.join("main.dzg"), "").unwrap();
    check_run(&folder, ".try.dzg", "2\n");
}

#[test]
fn syntax_errors_of_all_files() {
    let files: [(&str, &[u8]); 4] = [
        ("Spinfile", b""),
        ("lib/b.dzg", b"def"),
        ("lib/a.dzg", b"\nx = ("),
        ("main.dzg", b"puts nothing"),
    ];
    let folder = save_project("syntax_errors", &files);
    let (code, stdout, stderr) = run_in(&folder, "", "main.dzg");
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    let places = stderr.lines().filter(|line| line.contains(".dzg:"));
    let places: Vec<&str> = places.map(|line| line.split(':').next().unwrap()).collect();
    // Names are checked when all files are parsed.
    assert_eq!(places, ["lib/a.dzg", "lib/b.dzg"], "{stderr}");
}

#[test]
fn files_that_are_not_utf8() {
    let files: [(&str, &[u8]); 4] = [
        ("Spinfile", b""),
        ("lib/a.dzg", b"# \xFF"),
        ("lib/b.dzg", b"\xFF"),
        ("main.dzg", b"puts 1"),
    ];
    let folder = save_project("files_not_utf8", &files);
    let (code, stdout, stderr) = run_in(&folder, "", "main.dzg");
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(lines.len(), 2, "{stderr}");
    for (line, name) in lines.iter().zip(["`lib/a.dzg`", "`lib/b.dzg`"]) {
        assert!(line.contains(name) && line.contains("UTF-8"), "{stderr}");
    }
}

#[cfg(unix)]
#[test]
fn files_without_access() {
    use std::os::unix::fs::PermissionsExt;

    let files: [(&str, &[u8]); 3] = [
        ("Spinfile", b""),
        ("lib/a.dzg", b"def f\nend"),
        ("main.dzg", b"puts 1"),
    ];
    let folder = save_project("files_without_access", &files);
    for closed in ["lib/a.dzg", "lib"] {
        let path = folder.join(closed);
        let before = fs::metadata(&path).unwrap().permissions();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        // For root there are no closed files.
        let is_root = fs::read(folder.join("lib/a.dzg")).is_ok();
        let result = run_in(&folder, "", "main.dzg");
        // Permissions come back first: otherwise the directory cannot be deleted next time either.
        fs::set_permissions(&path, before).unwrap();
        if is_root {
            return;
        }
        let (code, stdout, stderr) = result;
        assert_eq!((code, stdout.as_str()), (Some(1), ""));
        assert!(
            stderr.contains(&format!("`{closed}`: access denied")),
            "{stderr}"
        );
    }
}

#[test]
fn panic_names_its_file() {
    let math = "# 1\n# 2\n# 3\n# 4\n# 5\ndef half(x : Int) : Int\n  10 / x\nend";
    let files = [
        ("shop/Spinfile", &b""[..]),
        ("shop/lib/math.dzg", math.as_bytes()),
        ("shop/main.dzg", b"puts half(0)"),
    ];
    let folder = save_project("panic_in_a_file", &files);
    let full = folder.join("shop/main.dzg");
    let full_math = folder.join("shop/lib/math.dzg").display().to_string();
    for (from, file, name) in [
        ("shop", "main.dzg", "lib/math.dzg"),
        ("shop/lib", "../main.dzg", "math.dzg"),
        ("", "shop/main.dzg", "shop/lib/math.dzg"),
        ("", full.to_str().unwrap(), &*full_math),
    ] {
        let (code, stdout, stderr) = run_in(&folder, from, file);
        assert_eq!((code, stdout.as_str()), (Some(1), ""));
        let expected =
            format!("{name}:7:3: ZeroDivisionError: division by zero\n  10 / x\n  ^^^^^^\n");
        assert_eq!(stderr, expected);
    }
}

#[test]
fn uncaught_error_dbg_and_warning_name_their_file() {
    let find = "error Lost\n  message : String = \"no\"\nend\ndef find(id : Int) raises Lost\n  \
                dbg(id)\n  raise Lost\nend\ndef shadow\n  n = 1\n  for n in 1..2\n  end\nend";
    let files = [
        ("Spinfile", &b""[..]),
        ("lib/find.dzg", find.as_bytes()),
        ("main.dzg", b"puts 1\nfind(7)"),
    ];
    let folder = save_project("error_in_a_file", &files);
    let (code, stdout, stderr) = run_in(&folder, "", "main.dzg");
    assert_eq!((code, stdout.as_str()), (Some(1), "1\n"));
    let first = stderr.lines().next().unwrap();
    assert!(
        first.starts_with("lib/find.dzg:10:3: warning: "),
        "{stderr}"
    );
    let end = "lib/find.dzg:5:3: id = 7\nlib/find.dzg:6:3: Lost: no\n  raise Lost\n  ^^^^^^^^^^\n";
    assert!(stderr.ends_with(end), "{stderr}");
}

#[test]
fn error_from_a_constant_looks_uncaught() {
    let a = "error Lost\n  message : String = \"no\"\nend\ndef load : Int raises Lost\n  \
             raise Lost\nend\nA = load()";
    let files = [
        ("Spinfile", &b""[..]),
        ("lib/a.dzg", a.as_bytes()),
        ("main.dzg", b"puts 1"),
    ];
    let folder = save_project("error_in_a_constant", &files);
    let (code, stdout, stderr) = run_in(&folder, "", "main.dzg");
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert_eq!(
        stderr,
        "lib/a.dzg:5:3: Lost: no\n  raise Lost\n  ^^^^^^^^^^\n"
    );
}

#[test]
fn arguments_and_no_file_in_a_project() {
    let files: [(&str, &[u8]); 3] = [
        ("Spinfile", b""),
        ("lib/a.dzg", b"def args : Array(String)\n  ARGS\nend"),
        ("main.dzg", b"puts args"),
    ];
    let folder = save_project("arguments_in_a_project", &files);
    let done = (Some(0), "[\"x\"]\n".to_string(), String::new());
    assert_eq!(dzyga_in(&folder, &["run", "main.dzg", "x"]), done);
    let (code, stdout, stderr) = dzyga_in(&folder, &["run"]);
    assert_eq!((code, stdout.as_str()), (Some(2), ""));
    assert!(stderr.contains("dzyga run [--watch] FILE.dzg"), "{stderr}");
}

/// A program from a pipe: it has no real file and no project either.
#[cfg(unix)]
#[test]
fn program_from_the_input() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .args(["run", "/dev/stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(b"puts 1").unwrap();
    drop(input);
    let out = child.wait_with_output().unwrap();
    assert_eq!((out.status.code(), &out.stdout[..]), (Some(0), &b"1\n"[..]));
}

// dzyga test

fn dzyga_in_repo(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .args(args)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .output()
        .unwrap()
}

/// Runs tests from a temporary file `name.dzg`. In the output its path is replaced by `FILE`.
fn test_source(name: &str, source: &str) -> (Option<i32>, String, String) {
    let path = save(name, source);
    let path = path.to_str().unwrap();
    let out = dzyga(&["test", path]);
    let text = |bytes| String::from_utf8(bytes).unwrap().replace(path, "FILE");
    (out.status.code(), text(out.stdout), text(out.stderr))
}

/// The exit code and the output are these, the error stream is empty.
#[track_caller]
fn check_report(name: &str, source: &str, code: i32, expected: &str) {
    let result = test_source(name, source);
    assert_eq!(result, (Some(code), expected.into(), String::new()));
}

#[test]
fn tests_of_the_example() {
    let out = dzyga_in_repo(&["test", "examples/tests.dzg"]);
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let expected = fs::read(examples.join("tests.out")).unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout == expected, "the output differs from .out");
    assert!(out.stderr.is_empty());
}

#[test]
fn example_with_test_setup() {
    let out = dzyga_in_repo(&["test", "examples/test_setup.dzg"]);
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let expected = fs::read(examples.join("test_setup.out")).unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout == expected, "the output differs from .out");
}

#[test]
fn example_with_stubs() {
    let out = dzyga_in_repo(&["test", "examples/stub.dzg"]);
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let expected = fs::read(examples.join("stub.out")).unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout == expected, "the output differs from .out");
}

#[test]
fn example_with_test_helpers() {
    let out = dzyga_in_repo(&["test", "examples/test_helpers.dzg"]);
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let expected = fs::read(examples.join("test_helpers.out")).unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout == expected, "the output differs from .out");
}

/// A test from `shared_examples` stands where it was included, its own place is in `Failed:`.
#[test]
fn test_helpers_in_a_project() {
    let set = "matcher be(n : Int)\n  match do |x|\n    x == n\n  end\nend\n\
               shared_examples \"one\" do\n  let subject = size\n  should be(1)\nend\n\
               shared_examples \"two\" do\n  it_behaves_like \"one\"\nend\n";
    let tests = "describe \"a\" do\n  let size = 2\n  it_behaves_like \"one\" do\n    \
                 let size = 1\n  end\n  it_behaves_like \"one\"\n  it_behaves_like \"two\"\nend\n";
    let folder = save_project(
        "test_helpers_in_a_project",
        &[
            ("Spinfile", b"dzyga \"0.1\"\n"),
            ("main.dzg", b"puts \"main\"\n"),
            ("tests/a.dzg", tests.as_bytes()),
            ("tests/set.dzg", set.as_bytes()),
        ],
    );
    let failed = "should failed\n  subject: 2\n  should be(1)\n  ^^^^^^^^^^^^";
    let expected = format!(
        "tests/a.dzg\n  a\n    behaves like one\n      ✓ should be(1)\n    behaves like one\n      \
         ✗ should be(1)\n    behaves like two\n      behaves like one\n        ✗ should be(1)\n\n\
         Failed:\n\n1. a behaves like one should be(1) (tests/set.dzg:8)\n\
         included at tests/a.dzg:6\ntests/set.dzg:8:3: {failed}\n\n\
         2. a behaves like two behaves like one should be(1) (tests/set.dzg:8)\n\
         included at tests/set.dzg:11\nincluded at tests/a.dzg:7\ntests/set.dzg:8:3: {failed}\n\n\
         Tests: 3, failed: 2\n"
    );
    check_tests(&folder, &[], 1, &expected);
    // These are the tests of the file that included them.
    let in_one = test_in(&folder, &["tests/a.dzg"]);
    assert!(in_one.1.ends_with("Tests: 3, failed: 2\n"), "{in_one:?}");
    check_tests(&folder, &["tests/set.dzg"], 0, "No tests\n");
    let run = dzyga_in(&folder, &["run", "main.dzg"]);
    assert_eq!(run, (Some(0), "main\n".into(), String::new()));
}

#[test]
fn example_with_factories() {
    let out = dzyga_in_repo(&["test", "examples/factories.dzg"]);
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let expected = fs::read(examples.join("factories.out")).unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout == expected, "the output differs from .out");
}

/// `sequence` goes on in the next test of the same process.
#[test]
fn factories_in_a_project() {
    let main = "class User\n  number : Int\nend\nputs \"main\"\n";
    let factory = "factory User do\n  number = sequence { |n| n }\nend\n";
    let tests: String = (0..200)
        .map(|i| format!("test \"{i}\" do\n  puts build(User).number\nend\n"))
        .collect();
    let folder = save_project(
        "factories_in_a_project",
        &[
            ("Spinfile", b"dzyga \"0.1\"\n"),
            ("main.dzg", main.as_bytes()),
            ("tests/a.dzg", tests.as_bytes()),
            ("tests/factories.dzg", factory.as_bytes()),
        ],
    );
    let (code, out, errors) = test_in(&folder, &[]);
    assert_eq!((code, &*errors), (Some(0), ""), "{out}");
    let numbers = out
        .lines()
        .filter_map(|line| line.trim().strip_prefix("| "));
    let mut numbers: Vec<usize> = numbers.map(|number| number.parse().unwrap()).collect();
    numbers.sort_unstable();
    // Each process counts from 1, there are at most as many processes as numbers 1.
    let processes = numbers.iter().filter(|number| **number == 1).count();
    assert_eq!(numbers.len(), 200);
    assert!(numbers[199] >= 200 / processes, "{numbers:?}");
    for number in &numbers {
        let same = numbers.iter().filter(|other| *other == number).count();
        assert!(same <= processes, "{numbers:?}");
    }
    let run = dzyga_in(&folder, &["run", "main.dzg"]);
    assert_eq!(run, (Some(0), "main\n".into(), String::new()));
}

/// The real function has a decorator, and code of another file calls it.
#[test]
fn stub_in_a_project() {
    let http = "decorator logged\n  around do |call|\n    puts \"-> #{call.name}\"\n    \
                call.run\n  end\nend\nmodule Http\n  @logged\n  \
                def get(url : String) : String\n    \"real\"\n  end\nend\n";
    let weather = "module Weather\n  def now(city : String) : String\n    \
                   Http.get(city)\n  end\nend\n";
    let tests = "test \"stub\" do\n  sent = stub Http.get(url : String) : String\n    \
                 \"+5\"\n  end\n  puts Weather.now(\"Kyiv\")\n  puts sent.calls\nend\n\
                 test \"real\" do\n  puts Weather.now(\"Lviv\")\nend\n";
    let folder = save_project(
        "stub_in_a_project",
        &[
            ("Spinfile", b"dzyga \"0.1\"\n"),
            ("lib/http.dzg", http.as_bytes()),
            ("lib/weather.dzg", weather.as_bytes()),
            ("tests/weather.dzg", tests.as_bytes()),
        ],
    );
    let expected = "tests/weather.dzg\n  ✓ stub\n    | +5\n    | [Http.get(url: \"Kyiv\")]\n  \
                    ✓ real\n    | -> get\n    | real\n\nTests: 2, all passed\n";
    check_tests(&folder, &[], 0, expected);
}

#[test]
fn all_tests_passed() {
    check_report(
        "test_passed",
        "puts \"start\"\nexit 3\nLIMIT = 5\ntest \"a\" do\n  assert LIMIT == 5\nend\n\
         test \"b\" do\nend",
        0,
        "✓ a\n✓ b\n\nTests: 2, all passed\n",
    );
}

#[test]
fn no_tests() {
    for (name, source) in [
        ("test_nothing", ""),
        ("test_no_tests", "puts 1"),
        ("test_empty_group", "describe \"a\" do\n  let b = 1\nend"),
    ] {
        check_report(name, source, 0, "No tests\n");
    }
}

#[test]
fn wrong_call_of_test() {
    let path = save("test_wrong_call", "test \"a\" do\n  puts 1\nend");
    let path = path.to_str().unwrap();
    for (args, problem) in [
        (&["test"][..], "no file given"),
        (&["test", path, "b.dzg"], "`b.dzg` is extra"),
        (&["test", "--native", path], "unknown option `--native`"),
        (&["test", path, "--native"], "unknown option `--native`"),
        (&["test", "--native"], "unknown option `--native`"),
        (&["test", "--tag"], "no tag given after `--tag`"),
        (
            &["test", "--tag", "--skip", "a", path],
            "no tag given after `--tag`",
        ),
        (
            &["test", "--skip", "a", "--native", path],
            "unknown option `--native`",
        ),
        (
            &["test", path, "--tag", "db"],
            "`--tag` goes before the file name",
        ),
    ] {
        let out = dzyga(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(stderr.contains(problem), "{stderr}");
        assert!(
            stderr.contains("dzyga test [--tag NAME] [--skip NAME] [--seed N] [FILE.dzg]"),
            "{stderr}"
        );
    }
}

#[test]
fn help_names_test_but_not_the_hidden_command() {
    let help = String::from_utf8(dzyga(&["--help"]).stdout).unwrap();
    assert!(
        help.contains("dzyga test [--tag NAME] [--skip NAME] [--seed N] [FILE.dzg]"),
        "{help}"
    );
    assert!(help.contains("from the whole project"), "{help}");
    assert!(help.contains("The project root"), "{help}");
    assert!(!help.contains("__"), "{help}");
}

#[test]
fn file_with_tests_that_cannot_be_read() {
    for (file, problem) in [
        ("missing.dzg", "`missing.dzg`: no such file"),
        (env!("CARGO_TARGET_TMPDIR"), "it is a directory"),
    ] {
        let out = dzyga(&["test", file]);
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(stderr.contains(problem), "{stderr}");
    }
}

#[test]
fn errors_before_the_tests() {
    // An error in the text, in parsing and in names.
    for (name, code, place) in [
        ("test_text_error", "x = 'a'", ":5:7: "),
        ("test_parse_error", "puts 1 +", ":6:1: "),
        (
            "test_name_error",
            "assert addd(2, 3) == 5",
            ":5:10: there is no function `addd`",
        ),
    ] {
        let source = format!("test \"a\" do\n  puts 1\nend\ntest \"b\" do\n  {code}\nend");
        let (status, stdout, stderr) = test_source(name, &source);
        assert_eq!((status, stdout.as_str()), (Some(1), ""), "{name}");
        assert_eq!(stderr.matches(place).count(), 1, "{stderr}");
    }
}

#[test]
fn constant_from_a_variable_of_the_file() {
    let source = "base = 5\nLIMIT = base + 1\ntest \"a\" do\n  puts 1\nend";
    let (code, stdout, stderr) = test_source("test_base", source);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(stderr.contains(":2:9: `base` is a variable"), "{stderr}");
    let result = run_source("run_base", source);
    assert_eq!(result, (Some(0), String::new(), String::new()));
}

#[test]
fn warning_is_printed_once() {
    let source = "n = 10\nfor n in 1..2\nend\ntest \"a\" do\nend\ntest \"b\" do\nend";
    let (code, stdout, stderr) = test_source("test_warning", source);
    assert_eq!(code, Some(0));
    assert_eq!(stdout, "✓ a\n✓ b\n\nTests: 2, all passed\n");
    assert_eq!(stderr.matches("warning").count(), 1, "{stderr}");
}

/// The first test ends last, but it is first in the report. The report is the same every time.
#[test]
fn report_is_in_file_order() {
    let source = "def slow\n  i = 0\n  while i < 300_000\n    i += 1\n  end\nend\n\
                  test \"long\" do\n  slow\n  puts \"done\"\nend\n\
                  describe \"empty\" do\n  context \"too\" do\n  end\nend\n\
                  describe \"a\" do\n  it \"1\" do\n  end\n  context \"b\" do\n    it \"2\" do\n    \
                  end\n  end\n  it \"3\" do\n  end\nend\n\
                  describe \"a\" do\n  context \"c\" do\n    it \"4\" do\n    end\n  end\nend\n\
                  test \"last\" do\nend";
    let expected = "✓ long\n  | done\na\n  ✓ 1\n  b\n    ✓ 2\n  ✓ 3\na\n  c\n    ✓ 4\n\
                    ✓ last\n\nTests: 6, all passed\n";
    for _ in 0..3 {
        check_report("test_order", source, 0, expected);
    }
}

#[test]
fn failed_tests_are_explained_at_the_end() {
    let source = "def positive(n : Int)\n  puts \"check\"\n  assert n > 0\nend\n\
                  describe \"account\" do\n  after do\n    panic \"stop\"\n  end\n\n  \
                  it \"withdraws\" do\n    positive(-1)\n  end\nend\n\
                  test \"correct\" do\nend\ntest \"exit\" do\n  exit 0\nend";
    check_report(
        "test_failed",
        source,
        1,
        "account\n  ✗ withdraws\n    | check\n✓ correct\n✗ exit\n\nFailed:\n\n\
         1. account withdraws (FILE:10)\n\
         FILE:3:10: assert failed\n  left:  -1\n  right: 0\n  assert n > 0\n         ^^^^^\n\
         FILE:7:5: PanicError: stop\n    panic \"stop\"\n    ^^^^^^^^^^^^\n\n\
         2. exit (FILE:16)\n\
         FILE:17:3: test called exit 0\n  exit 0\n  ^^^^^^\n\n\
         Tests: 3, failed: 2\n",
    );
}

#[test]
fn output_of_tests_is_not_mixed() {
    let test = |name: &str| {
        let code = format!("puts \"{name}1\"\n  puts \"{name}2\"\n  puts \"{name}3\"");
        format!("test \"{name}\" do\n  {code}\nend\n")
    };
    let names = ["a", "b", "c", "d", "e", "f"];
    let source: String = names.iter().map(|name| test(name)).collect();
    let expected = names.map(|name| format!("✓ {name}\n  | {name}1\n  | {name}2\n  | {name}3\n"));
    let expected = format!("{}\nTests: 6, all passed\n", expected.concat());
    check_report("test_output", &source, 0, &expected);
}

#[test]
fn puts_and_dbg_keep_the_order() {
    let source = "describe \"a\" do\n  it \"b\" do\n    puts \"a\"\n    dbg(1)\n    \
                  puts \"b\\n\", \"\"\n  end\nend";
    check_report(
        "test_dbg",
        source,
        0,
        "a\n  ✓ b\n    | a\n    | FILE:4:5: 1 = 1\n    | b\n    | \n    | \n\n\
         Tests: 1, all passed\n",
    );
}

#[test]
fn log_goes_to_the_report() {
    let source = "test \"a\" do\n  puts \"x\"\n  Log.info(\"a\", n: 1)\n  puts \"y\"\nend";
    check_report(
        "test_log",
        source,
        0,
        "✓ a\n  | x\n  | [info] a n=1\n  | y\n\nTests: 1, all passed\n",
    );
}

#[test]
fn fall_of_an_actor_goes_to_the_report() {
    let source = "actor A\n  def go(n : Int) : Int\n    10 / n\n  end\nend\n\
                  test \"a\" do\n  assert (A.spawn.go(0) rescue 1) == 1\nend\n\
                  test \"b\" do\n  puts \"x\"\nend";
    check_report(
        "test_actor_fall",
        source,
        0,
        "✓ a\n  | [error] actor down name=\"A\" error=\"division by zero\" at=\"FILE:3:5\"\n\
         ✓ b\n  | x\n\nTests: 2, all passed\n",
    );
}

#[test]
fn variable_with_wrong_text_can_be_caught() {
    use std::os::unix::ffi::OsStrExt;
    let source = "begin\n  puts ENV[\"NAME\"]\nrescue ParseError\n  puts \"caught\"\nend";
    let out = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .env("NAME", std::ffi::OsStr::from_bytes(b"\xFF"))
        .arg("run")
        .arg(save("env_parse_error", source))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "caught\n");
    assert_eq!(out.status.code(), Some(0));
}

/// `dzyga run` makes the code shorter and calls the short way. A caught error looks the same there:
/// the variable keeps its old value.
#[test]
fn caught_errors_in_shortened_code() {
    let source = r##"class Point
  x : Int
  def half(by : Int) : Int
    x / by
  end
end

def deep(n : Int) : Int
  deep(n + 1) + 1
end

n = 9223372036854775807
begin
  n = n + 1
rescue e : OverflowError
  puts "#{n} #{e.message}"
end
items = [1, 2]
i = 5
sum = 7
begin
  sum = sum + items[i - 1]
rescue e : IndexError
  puts sum
end
point = Point.new(x: 8)
total = 0
for by in -1..1
  begin
    total = total + point.half(by)
  rescue e : ZeroDivisionError
    total = total + 100
  end
end
puts total
begin
  puts deep(0)
rescue e : RecursionError
  puts "deep"
end
puts point.half(2)"##;
    let out = dzyga(&["run", save("short_errors", source).to_str().unwrap()]);
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "9223372036854775807 `Int` overflow: 9223372036854775807 + 1\n7\n100\ndeep\n4\n"
    );
    assert_eq!(out.status.code(), Some(0));
}

#[test]
fn fall_that_nobody_caught() {
    let source = "actor A\n  def go(n : Int) : Int\n    10 / n\n  end\nend\nA.spawn.go(0)";
    let out = dzyga(&["run", save("actor_fall", source).to_str().unwrap()]);
    let errors = String::from_utf8(out.stderr).unwrap();
    let mut lines = errors.lines();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        lines
            .next()
            .unwrap()
            .starts_with("[error] actor down name=\"A\""),
        "{errors}"
    );
    assert!(
        lines
            .next()
            .unwrap()
            .ends_with(":3:5: ActorDown: A is down: division by zero"),
        "{errors}"
    );
}

#[test]
fn long_output_is_cut() {
    let test = |name: &str, code: &str| format!("test \"{name}\" do\n  {code}\nend\n");
    let source = [
        test("many", "for n in 1..5000\n    puts n\n  end"),
        test("exact", "for n in 1..1000\n    puts n\n  end"),
        // One line of about 4 megabytes.
        test(
            "wide",
            "text = \"éé\"\n  for _ in 1..20\n    text = \"#{text}#{text}\"\n  end\n  \
             puts \"a#{text}\"\n  puts 2",
        ),
    ];
    let (code, stdout, stderr) = test_source("test_long", &source.concat());
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    let numbers: String = (1..=1000).map(|n| format!("  | {n}\n")).collect();
    let cut = "  | ... the rest is not shown\n";
    let start = format!("✓ many\n{numbers}{cut}✓ exact\n{numbers}✓ wide\n  | aéé");
    assert!(stdout.starts_with(&start));
    assert!(stdout.ends_with(&format!("é\n{cut}\nTests: 3, all passed\n")));
    assert!(stdout.len() < 1_200_000, "{}", stdout.len());
}

#[test]
fn error_of_gets_in_a_function_of_tests() {
    let path = save(
        "test_gets",
        "def f\n  puts gets\nend\ntest \"a\" do\n  f\nend",
    );
    let out = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .arg("test")
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.contains(":2:8: `gets` can raise `InputError`, but `f` does not say so"),
        "{stderr}"
    );
}

#[test]
fn tests_do_not_read_the_input() {
    let path = save(
        "test_input",
        "test \"a\" do\n  assert gets == nil && ARGS.empty?\n  assert gets == nil\nend",
    );
    let child = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .arg("test")
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = Running(child);
    let mut stdin = child.0.stdin.take().unwrap();
    // The command may end earlier.
    let _ = stdin.write_all("Anya\n".as_bytes());
    let mut stdout = String::new();
    let mut from = child.0.stdout.take().unwrap();
    from.read_to_string(&mut stdout).unwrap();
    assert_eq!(stdout, "✓ a\n\nTests: 1, all passed\n");
}

#[test]
fn recursion_in_a_test() {
    let source = "def deep : Int\n  deep + 1\nend\ntest \"a\" do\n  puts deep\nend\n\
                  test \"b\" do\nend";
    let (code, stdout, stderr) = test_source("test_recursion", source);
    assert_eq!((code, stderr.as_str()), (Some(1), ""));
    assert!(stdout.starts_with("✗ a\n✓ b\n"), "{stdout}");
    assert!(
        stdout.contains(":2:3: RecursionError: recursion is too deep"),
        "{stdout}"
    );
}

/// All scenarios about 10 seconds at once, to wait only once.
#[test]
fn endless_tests_are_stopped() {
    let source = "describe \"endless\" do\n  after do\n    puts \"cleaned up\"\n  end\n  \
                  it \"first\" do\n    puts \"a\"\n    loop { }\n  finally\n    puts \"end\"\n  \
                  end\nend\n\
                  describe \"second\" do\n  after do\n    loop { puts 1 }\n  end\n  \
                  it \"prints\" do\n    assert false\n  end\nend\n\
                  test \"correct\" do\nend\n\
                  test \"longer\", timeout: 12 do\n  loop { }\nend";
    let start = Instant::now();
    let (code, stdout, stderr) = test_source("test_endless", source);
    let time = start.elapsed();
    assert_eq!((code, stderr.as_str()), (Some(1), ""));
    let ones = "    | 1\n".repeat(1000);
    let expected = format!(
        "endless\n  ✗ first\n    | a\nsecond\n  ✗ prints\n{ones}    \
         | ... the rest is not shown\n✓ correct\n✗ longer\n\nFailed:\n\n\
         1. endless first (FILE:5)\n\
         FILE:5:6: test did not finish in 10 seconds\n  it \"first\" do\n     ^^^^^^^\n\n\
         2. second prints (FILE:16)\n\
         FILE:17:12: assert failed\n  got: false\n    assert false\n           ^^^^^\n\
         FILE:16:6: test did not finish in 10 seconds\n  it \"prints\" do\n     ^^^^^^^^\n\n\
         3. longer (FILE:22)\n\
         FILE:22:6: test did not finish in 12 seconds\ntest \"longer\", timeout: 12 do\n     ^^^^^^^^\n\n\
         Tests: 4, failed: 3\n"
    );
    assert_eq!(stdout, expected);
    assert!(time >= Duration::from_secs(12), "{time:?}");
    if cores() > 1 {
        assert!(time < Duration::from_secs(21), "{time:?}");
    }
}

#[test]
fn own_time_and_serial_tests() {
    // A `serial` test starts only after all the others, one at a time.
    let source = "test \"serial\", serial: true, timeout: 1 do\n  loop { }\nend\n\
                  test \"fast\" do\nend\n\
                  test \"half\", timeout: 0.5 do\n  loop { }\nend\n\
                  describe \"g\", serial: true, timeout: 1 do\n  it \"a\" do\n    loop { }\n  end\nend\n\
                  test \"big\", timeout: 1e300 do\nend";
    let start = Instant::now();
    let (code, stdout, stderr) = test_source("test_serial", source);
    let time = start.elapsed();
    assert_eq!((code, stderr.as_str()), (Some(1), ""));
    let report = "✗ serial\n✓ fast\n✗ half\ng\n  ✗ a\n✓ big\n\nFailed:\n";
    assert!(stdout.starts_with(report), "{stdout}");
    for text in ["1 second\n", "0.5 seconds\n"] {
        let text = format!("test did not finish in {text}");
        assert!(stdout.contains(&text), "{stdout}");
    }
    assert!(time >= Duration::from_millis(2500), "{time:?}");
}

#[test]
fn chosen_tests() {
    let source = "test \"a\", tags: [:db] do\nend\ntest \"b\", tags: [:db, :slow] do\nend\n\
                  test \"c\" do\nend\ntest \"d\", tags: [:net] do\nend";
    let folder = save_project("chosen_tests", &[("a.dzg", source.as_bytes())]);
    let check = |options: &[&str], expected: &str| {
        check_tests(&folder, &[options, &["a.dzg"]].concat(), 0, expected);
    };
    check(&["--tag", "db"], "✓ a\n✓ b\n\nTests: 2, all passed\n");
    check(&["--skip", "db"], "✓ c\n✓ d\n\nTests: 2, all passed\n");
    check(
        &["--tag", "db", "--skip", "slow"],
        "✓ a\n\nTests: 1, all passed\n",
    );
    let several = ["--tag", "slow", "--tag", "net"];
    check(&several, "✓ b\n✓ d\n\nTests: 2, all passed\n");
    check(&["--tag", "slow", "--skip", "db"], "No tests\n");
    let typo = "dzyga: no test has the tag `dbb`, there are `db`, `net`, `slow`\n";
    for option in ["--tag", "--skip"] {
        let out = test_in(&folder, &[option, "dbb", "a.dzg"]);
        assert_eq!(out, (Some(1), String::new(), typo.into()));
    }
}

#[test]
fn chosen_tests_of_a_project() {
    let files = [
        ("Spinfile", &b""[..]),
        ("tests/a.dzg", b"test \"a\" do\nend"),
        ("tests/b.dzg", b"test \"b\", tags: [:db] do\nend"),
    ];
    let folder = save_project("chosen_in_a_project", &files);
    let only_b = "tests/b.dzg\n  ✓ b\n\nTests: 1, all passed\n";
    check_tests(&folder, &["--tag", "db"], 0, only_b);
    check_tests(&folder, &["--tag", "db", "tests/a.dzg"], 0, "No tests\n");
    let (code, stdout, stderr) = test_in(&folder, &["--tag", "dbb"]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(stderr.contains("`dbb`"), "{stderr}");
}

#[test]
fn setup_in_a_project() {
    let setup = "test_setup do\n  before do\n    puts \"common\"\n  end\nend";
    let files = [
        ("Spinfile", &b""[..]),
        ("main.dzg", b"puts \"main\""),
        ("tests/a.dzg", b"test \"a\" do\nend"),
        ("tests/setup.dzg", setup.as_bytes()),
    ];
    let folder = save_project("setup_in_a_project", &files);
    let expected = "✓ a\n  | common\n\nTests: 1, all passed\n";
    check_tests(&folder, &["tests/a.dzg"], 0, expected);
    let done = (Some(0), "main\n".into(), String::new());
    assert_eq!(dzyga_in(&folder, &["run", "main.dzg"]), done);

    fs::write(folder.join("tests/b.dzg"), "# Second\ntest_setup do\nend").unwrap();
    let (code, stdout, stderr) = test_in(&folder, &[]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    let place = "tests/setup.dzg:1:1: there can only be one `test_setup`";
    assert!(stderr.starts_with(place), "{stderr}");
    assert!(stderr.contains("tests/b.dzg:2"), "{stderr}");
}

#[test]
fn before_worker_runs_once_in_each_process() {
    let setup =
        "test_setup do\n  before_worker do |number|\n    puts \"worker #{number}\"\n  end\nend\n";
    let count = cores() + 3;
    let tests: String = (0..count)
        .map(|n| format!("test \"{n}\" do\nend\n"))
        .collect();
    let (code, stdout, stderr) = test_source("workers", &(setup.to_string() + &tests));
    assert_eq!(code, Some(0));
    assert!(
        stdout.ends_with(&format!("Tests: {count}, all passed\n")),
        "{stdout}"
    );
    let mut numbers: Vec<&str> = stderr.lines().collect();
    numbers.sort_by_key(|line| (line.len(), *line));
    let expected: Vec<String> = (1..=cores()).map(|n| format!("worker {n}")).collect();
    assert_eq!(numbers, expected);

    // The process that replaces a stopped one has the same number.
    let source = setup.to_string()
        + "describe \"g\", serial: true do\n  it \"a\", timeout: 0.5 do\n    loop { }\n  end\n  \
           it \"b\" do\n  end\nend";
    let (code, stdout, stderr) = test_source("replaced_worker", &source);
    assert_eq!((code, stderr.as_str()), (Some(1), "worker 1\nworker 1\n"));
    assert!(stdout.starts_with("g\n  ✗ a\n  ✓ b\n"), "{stdout}");

    let nothing = (Some(0), "No tests\n".into(), String::new());
    assert_eq!(test_source("workers_without_tests", setup), nothing);
}

#[test]
fn broken_before_worker() {
    let tests: String = (0..cores() + 1)
        .map(|n| format!("test \"{n}\" do\nend\n"))
        .collect();
    let setup = "test_setup do\n  before_worker do\n    panic \"no database\"\n  end\nend\n";
    let (code, stdout, stderr) = test_source("broken_worker", &(setup.to_string() + &tests));
    let failure =
        "FILE:3:5: PanicError: no database\n    panic \"no database\"\n    ^^^^^^^^^^^^^^^^^^^\n";
    assert_eq!((code, stderr.as_str()), (Some(1), failure));
    assert!(!stdout.contains("Tests:"), "{stdout}");
}

fn cores() -> usize {
    thread::available_parallelism().map_or(1, usize::from)
}

// Tests of a project

/// `dzyga test` in this directory, `args` go after `test`.
fn test_in(folder: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    dzyga_in(folder, &[&["test"], args].concat())
}

/// The report is this one, the error stream is empty.
#[track_caller]
fn check_tests(folder: &Path, args: &[&str], code: i32, expected: &str) {
    let done = (Some(code), expected.to_string(), String::new());
    assert_eq!(test_in(folder, args), done);
}

/// Commands from `examples/README.md`.
#[test]
fn example_with_a_project() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let folder = examples.join("project");
    let expected = |name: &str| fs::read_to_string(folder.join(name)).unwrap();
    let out = dzyga_in_repo(&["run", "examples/project/main.dzg"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(
        out.stdout == expected("main.out").as_bytes(),
        "the output differs from .out"
    );
    assert!(out.stderr.is_empty());
    check_tests(&folder, &[], 0, &expected("test.out"));
}

#[test]
fn tests_of_one_file_in_a_project() {
    let a = "describe \"a\" do\n  it \"1\" do\n    puts hello\n  end\nend\n\
             test \"fails\" do\n  assert hello == \"\"\nend";
    let files = [
        ("Spinfile", &b""[..]),
        ("lib/text.dzg", HELLO),
        ("tests/a.dzg", a.as_bytes()),
        ("tests/b.dzg", b"test \"b\" do\nend"),
        ("tests/c.dzg", b""),
    ];
    let folder = save_project("one_file_of_tests", &files);
    let expected = "a\n  ✓ 1\n    | hello\n✗ fails\n\nFailed:\n\n1. fails (tests/a.dzg:6)\n\
                    tests/a.dzg:7:10: assert failed\n  left:  \"hello\"\n  right: \"\"\n  difference: character 1: \"h\" and nothing\n  \
                    assert hello == \"\"\n         ^^^^^^^^^^^\n\nTests: 2, failed: 1\n";
    check_tests(&folder, &["tests/a.dzg"], 1, expected);
    // The second file comes after the first in the program, the numbers of its tests do not start
    // from zero.
    let expected = "✓ b\n\nTests: 1, all passed\n";
    check_tests(&folder, &["tests/b.dzg"], 0, expected);
    check_tests(&folder.join("tests"), &["b.dzg"], 0, expected);
    check_tests(&folder, &["tests/c.dzg"], 0, "No tests\n");
}

#[test]
fn commands_of_a_project_do_not_run_in_tests() {
    // `x` in two files are different variables, in `main.dzg` a lambda changes it.
    let main = "puts \"a\"\nx = 1\nadd = ->() { x += 1 }\nadd.call\nexit 3";
    let load = "x = \"b\"\nputs x\nloop { }";
    let files = [
        ("Spinfile", &b""[..]),
        ("main.dzg", main.as_bytes()),
        ("bin/load.dzg", load.as_bytes()),
        ("tests/a.dzg", b"test \"a\" do\n  puts 1\nend\nputs \"c\""),
    ];
    let folder = save_project("commands_and_tests", &files);
    let expected = "tests/a.dzg\n  ✓ a\n    | 1\n\nTests: 1, all passed\n";
    check_tests(&folder, &[], 0, expected);
    let expected = "✓ a\n  | 1\n\nTests: 1, all passed\n";
    check_tests(&folder, &["tests/a.dzg"], 0, expected);

    // The variable from `bin/load.dzg` is not visible in `main.dzg`.
    fs::write(folder.join("main.dzg"), "puts x").unwrap();
    let (code, stdout, stderr) = test_in(&folder, &[]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(
        stderr.starts_with("main.dzg:1:6: unknown name `x`"),
        "{stderr}"
    );
}

#[test]
fn error_in_another_file_stops_the_tests() {
    let files: [(&str, &[u8]); 3] = [
        ("Spinfile", b""),
        ("lib/a.dzg", b"def f\n  helo\nend"),
        ("tests/a.dzg", b"test \"a\" do\n  puts 1\nend"),
    ];
    let folder = save_project("error_near_tests", &files);
    for args in [&["tests/a.dzg"][..], &[]] {
        let (code, stdout, stderr) = test_in(&folder, args);
        assert_eq!((code, stdout.as_str()), (Some(1), ""));
        assert!(
            stderr.starts_with("lib/a.dzg:2:3: unknown name `helo`"),
            "{stderr}"
        );
    }
}

/// All processes work with the texts that the command read at the start.
#[test]
fn another_file_changes_during_the_tests() {
    let tests: String = (0..40)
        .map(|n| format!("test \"{n}\" do\n  slow\n  puts {n}\nend\n"))
        .collect();
    let tests = format!("test \"start\" do\nend\n{tests}");
    let slow = SLOW.replace("500_000", "50_000");
    let files = [
        ("Spinfile", &b""[..]),
        ("lib/slow.dzg", slow.as_bytes()),
        ("tests/a.dzg", tests.as_bytes()),
    ];
    let folder = save_project("changed_project", &files);
    let child = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .arg("test")
        .current_dir(&folder)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = Running(child);
    let mut stdout = BufReader::new(child.0.stdout.take().unwrap());
    let mut text = String::new();
    for _ in 0..2 {
        stdout.read_line(&mut text).unwrap();
    }
    fs::write(
        folder.join("lib/slow.dzg"),
        "def slow\n  panic \"new\"\nend",
    )
    .unwrap();
    stdout.read_to_string(&mut text).unwrap();
    let expected: String = (0..40).map(|n| format!("  ✓ {n}\n    | {n}\n")).collect();
    let expected = format!("tests/a.dzg\n  ✓ start\n{expected}\nTests: 41, all passed\n");
    assert_eq!(text, expected);
}

#[test]
fn own_assert_in_another_file() {
    let check = "def assert(x : Int)\n  puts \"own #{x}\"\nend";
    let tests = "test \"check\" do\n  assert 1 == 1\nend\ntest \"call\" do\n  assert(5)\nend\n\
                 test \"fails\" do\n  assert 1 == 2\nend";
    let files = [
        ("Spinfile", &b""[..]),
        ("lib/check.dzg", check.as_bytes()),
        ("tests/a.dzg", tests.as_bytes()),
    ];
    let folder = save_project("own_assert", &files);
    let (code, stdout, stderr) = test_in(&folder, &["tests/a.dzg"]);
    assert_eq!((code, stderr.as_str()), (Some(1), ""));
    let start = "✓ check\n✓ call\n  | own 5\n✗ fails\n";
    assert!(stdout.starts_with(start), "{stdout}");
    assert!(
        stdout.contains("tests/a.dzg:8:10: assert failed"),
        "{stdout}"
    );
}

#[test]
fn constants_in_tests_of_a_project() {
    let files: [(&str, &[u8]); 4] = [
        ("Spinfile", b""),
        ("main.dzg", b"MAX = 5\nputs MAX"),
        ("lib/a.dzg", b"LIMIT = MAX + 1"),
        ("tests/a.dzg", b"test \"a\" do\n  assert LIMIT == 6\nend"),
    ];
    let folder = save_project("constants_in_tests", &files);
    let expected = "tests/a.dzg\n  ✓ a\n\nTests: 1, all passed\n";
    check_tests(&folder, &[], 0, expected);

    // A project with one file is a project too: a constant below can be read.
    let source =
        b"A = B + 1\nmodule M\n  C = A\nend\nB = 1\ntest \"a\" do\n  assert M::C == 2\nend";
    let folder = save_project(
        "constants_in_one_file",
        &[("Spinfile", b""), ("a.dzg", source)],
    );
    let expected = "✓ a\n\nTests: 1, all passed\n";
    check_tests(&folder, &["a.dzg"], 0, expected);
}

#[test]
fn constant_from_a_variable_in_a_project() {
    let source = "base = 5\nLIMIT = base + 1\ntest \"a\" do\n  puts 1\nend";
    let files = [
        ("Spinfile", &b""[..]),
        ("a.dzg", b"base = 1"),
        ("b.dzg", source.as_bytes()),
        // Here it is not a variable of the file but a typo.
        ("c.dzg", b"MAX = base"),
    ];
    let folder = save_project("constant_from_a_variable", &files);
    let (code, stdout, stderr) = test_in(&folder, &[]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    let errors: Vec<&str> = stderr.lines().filter(|l| l.contains(".dzg:")).collect();
    assert_eq!(errors.len(), 2, "{stderr}");
    assert!(
        errors[0].starts_with("b.dzg:2:9: `base` is a variable"),
        "{stderr}"
    );
    assert!(
        errors[1].starts_with("c.dzg:1:7: unknown name `base`"),
        "{stderr}"
    );
}

#[test]
fn broken_constant_in_a_project_fails_every_test() {
    let files: [(&str, &[u8]); 4] = [
        ("Spinfile", b""),
        ("lib/a.dzg", b"\nLIMIT = 1 / 0"),
        ("tests/a.dzg", b"test \"a\" do\nend"),
        ("tests/b.dzg", b"test \"b\" do\nend"),
    ];
    let folder = save_project("broken_constant", &files);
    let (code, stdout, stderr) = test_in(&folder, &[]);
    assert_eq!((code, stderr.as_str()), (Some(1), ""));
    assert_eq!(
        stdout.matches("lib/a.dzg:2:9: ZeroDivisionError: ").count(),
        2,
        "{stdout}"
    );
}

#[test]
fn tests_from_a_folder_inside_a_project() {
    let files: [(&str, &[u8]); 4] = [
        ("shop/Spinfile", b""),
        ("shop/lib/a.dzg", b"test \"a\" do\nend"),
        ("shop/tests/b.dzg", b"test \"b\" do\nend"),
        ("other.dzg", b"("),
    ];
    let folder = save_project("tests_from_a_folder", &files);
    let expected = "a.dzg\n  ✓ a\n../tests/b.dzg\n  ✓ b\n\nTests: 2, all passed\n";
    check_tests(&folder.join("shop/lib"), &[], 0, expected);
    // There is no project root above.
    let (code, stdout, stderr) = test_in(&folder, &[]);
    assert_eq!((code, stdout.as_str()), (Some(2), ""));
    assert!(stderr.contains("no file given"), "{stderr}");
}

#[test]
fn project_without_tests() {
    let files: [(&str, &[u8]); 2] = [("Spinfile", b""), ("main.dzg", b"puts 1")];
    let folder = save_project("project_without_tests", &files);
    check_tests(&folder, &[], 0, "No tests\n");
    // And with no files at all.
    fs::remove_file(folder.join("main.dzg")).unwrap();
    check_tests(&folder, &[], 0, "No tests\n");
}

#[test]
fn wrong_call_of_test_in_a_project() {
    let test = b"test \"a\" do\n  puts 1\nend";
    let files: [(&str, &[u8]); 3] = [("Spinfile", b""), ("a.dzg", test), ("b.dzg", b"")];
    let folder = save_project("wrong_call_in_a_project", &files);
    for args in [
        &["a.dzg", "b.dzg"][..],
        &["--native", "a.dzg"],
        &["--native"],
    ] {
        let (code, stdout, stderr) = test_in(&folder, args);
        assert_eq!((code, stdout.as_str()), (Some(2), ""), "{args:?}");
        assert!(
            stderr.contains("dzyga test [--tag NAME] [--skip NAME] [--seed N] [FILE.dzg]"),
            "{stderr}"
        );
    }
    for (file, problem) in [("missing.dzg", "no such file"), (".", "it is a directory")] {
        let (code, stdout, stderr) = test_in(&folder, &[file]);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{file}");
        assert!(stderr.contains(problem), "{stderr}");
    }
}

#[test]
fn error_in_spinfile_stops_the_tests() {
    let files: [(&str, &[u8]); 2] = [
        ("shop/Spinfile", b"#\ndzyga \"0.2\"\n"),
        ("shop/a.dzg", b"test \"a\" do\nend"),
    ];
    let folder = save_project("spinfile_and_tests", &files);
    let (code, stdout, stderr) = test_in(&folder.join("shop"), &[]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(stderr.starts_with("Spinfile:2:7: "), "{stderr}");
}

#[test]
fn report_of_a_project() {
    let test = "test \"adds\" do\n  puts \"one\\ntwo\"\nend\n\
                describe \"account\" do\n  it \"empty\" do\n    puts 1\n  end\nend";
    let second = "describe \"account\" do\n  it \"empty\" do\n  end\n  context \"c\" do\n    \
                  it \"d\" do\n    end\n  end\nend\ntest \"adds\" do\nend";
    let files = [
        ("Spinfile", &b""[..]),
        ("lib/empty.dzg", b"def f\nend"),
        ("tests/b.dzg", second.as_bytes()),
        ("tests/a.dzg", test.as_bytes()),
    ];
    let folder = save_project("report_of_a_project", &files);
    let expected = "tests/a.dzg\n  ✓ adds\n    | one\n    | two\n  account\n    ✓ empty\n      \
                    | 1\ntests/b.dzg\n  account\n    ✓ empty\n    c\n      ✓ d\n  ✓ adds\n\n\
                    Tests: 5, all passed\n";
    for _ in 0..3 {
        check_tests(&folder, &[], 0, expected);
    }

    let two = b"test \"a\" do\nend";
    let files: [(&str, &[u8]); 3] = [
        ("Spinfile", b""),
        ("tests/a.dzg", two),
        ("tests/b.dzg", two),
    ];
    let folder = save_project("two_files_with_tests", &files);
    let expected = "tests/a.dzg\n  ✓ a\ntests/b.dzg\n  ✓ a\n\nTests: 2, all passed\n";
    check_tests(&folder, &[], 0, expected);
}

#[test]
fn failure_in_another_file() {
    let files: [(&str, &[u8]); 3] = [
        ("Spinfile", b""),
        ("lib/a.dzg", b"def positive(n : Int)\n  assert n > 0\nend"),
        (
            "tests/a.dzg",
            b"describe \"a\" do\n  it \"b\" do\n  end\n  it \"c\" do\n    positive(-1)\n  end\nend",
        ),
    ];
    let folder = save_project("failure_in_a_file", &files);
    let expected = "tests/a.dzg\n  a\n    ✓ b\n    ✗ c\n\nFailed:\n\n1. a c (tests/a.dzg:4)\n\
                    lib/a.dzg:2:10: assert failed\n  left:  -1\n  right: 0\n  assert n > 0\n         \
                    ^^^^^\n\nTests: 2, failed: 1\n";
    check_tests(&folder, &[], 1, expected);
}

// Processes with tests

/// `dzyga test` that the test stops itself.
#[cfg(unix)]
fn start_tests(path: &Path) -> Running {
    let child = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .arg("test")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    Running(child)
}

/// Looks again and again until there is an answer.
#[cfg(unix)]
#[track_caller]
fn wait_for<T>(what: &str, look: impl Fn() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(start.elapsed() < LIMIT, "waited too long for {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

const SLOW: &str = "def slow\n  i = 0\n  while i < 500_000\n    i += 1\n  end\nend\n";

#[cfg(unix)]
#[test]
fn killed_process_fails_only_its_test() {
    let source = format!(
        "{SLOW}test \"first\" do\n  puts \"a\"\n  loop {{ }}\nend\ntest \"second\" do\n  for _ in 1..4\n    slow\n  end\nend"
    );
    let path = save("test_killed", &source);
    let mut command = start_tests(&path);
    let id = command.0.id();
    // The second process ends by itself, the one that runs the first test stays.
    if cores() > 1 {
        wait_for("two processes", || (children(id).len() == 2).then_some(()));
    }
    let process = wait_for("one process", || match children(id)[..] {
        [process] => Some(process),
        _ => None,
    });
    // Let it have time to print.
    thread::sleep(Duration::from_millis(1000));
    kill("KILL", process);
    let mut stdout = String::new();
    let mut from = command.0.stdout.take().unwrap();
    from.read_to_string(&mut stdout).unwrap();
    assert_eq!(command.0.wait().unwrap().code(), Some(1));
    let expected = "✗ first\n  | a\n✓ second\n\nFailed:\n\n1. first (FILE:7)\n\
                    FILE:7:6: the test process stopped\ntest \"first\" do\n     ^^^^^^^\n\n\
                    Tests: 2, failed: 1\n";
    assert_eq!(stdout.replace(path.to_str().unwrap(), "FILE"), expected);
}

#[cfg(unix)]
#[test]
fn processes_end_with_the_command() {
    let path = save(
        "test_stopped",
        "test \"a\" do\n  loop { }\nend\ntest \"b\" do\n  loop { puts 1 }\nend",
    );
    // One at a time: tests live for 10 seconds, and the last command could end by itself.
    for signal in ["KILL", "INT", "TERM"] {
        let mut command = start_tests(&path);
        let id = command.0.id();
        let need = cores().min(2);
        let ids = wait_for("processes", || {
            let ids = children(id);
            (ids.len() == need).then_some(ids)
        });
        kill(signal, id);
        command.0.wait().unwrap();
        check_gone(&ids);
    }
}

#[cfg(unix)]
#[test]
fn closed_output_stops_the_tests() {
    let source = format!(
        "{SLOW}test \"a\" do\nend\ntest \"b\" do\n  slow\nend\ntest \"c\" do\n  loop {{ }}\nend"
    );
    let mut command = start_tests(&save("test_closed", &source));
    let mut stdout = BufReader::new(command.0.stdout.take().unwrap());
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    assert_eq!(line, "✓ a\n");
    drop(stdout);
    let ids = children(command.0.id());
    let mut stderr = String::new();
    let mut from = command.0.stderr.take().unwrap();
    from.read_to_string(&mut stderr).unwrap();
    assert!(stderr.contains("could not write the output"), "{stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
    assert_eq!(command.0.wait().unwrap().code(), Some(1));
    check_gone(&ids);
}

/// All processes work with the text that the command read at the start.
#[test]
fn file_changes_during_the_tests() {
    let tests: String = (0..40)
        .map(|n| format!("test \"{n}\" do\n  slow\n  puts {n}\nend\n"))
        .collect();
    let source = format!("{SLOW}test \"start\" do\nend\n{tests}");
    let path = save("test_changed", &source.replace("500_000", "50_000"));
    let child = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .arg("test")
        .arg(&path)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = Running(child);
    let mut stdout = BufReader::new(child.0.stdout.take().unwrap());
    let mut text = String::new();
    stdout.read_line(&mut text).unwrap();
    fs::write(&path, "test \"other\" do\n  assert false\nend").unwrap();
    stdout.read_to_string(&mut text).unwrap();
    let expected: String = (0..40).map(|n| format!("✓ {n}\n  | {n}\n")).collect();
    let expected = format!("✓ start\n{expected}\nTests: 41, all passed\n");
    assert_eq!(text, expected);
}

/// The command is already running, but its file is gone. The file with tests is a pipe: while it
/// is empty, the command waits.
#[cfg(unix)]
#[test]
fn process_that_cannot_be_started() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let program = folder.join("dzyga_removed");
    let file = folder.join("test_pipe.dzg");
    let _ = fs::remove_file(&file);
    fs::copy(env!("CARGO_BIN_EXE_dzyga"), &program).unwrap();
    let made = Command::new("mkfifo").arg(&file).status().unwrap();
    assert!(made.success());
    let child = Command::new(&program)
        .env_remove("DZYGA_ENV")
        .arg("test")
        .arg(&file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = Running(child);
    // It opens when the command starts reading.
    let (send, opened) = mpsc::channel();
    let pipe = file.clone();
    thread::spawn(move || send.send(fs::OpenOptions::new().write(true).open(pipe)));
    let mut pipe = opened
        .recv_timeout(LIMIT)
        .expect("the file is not read")
        .unwrap();
    fs::remove_file(&program).unwrap();
    pipe.write_all(b"test \"a\" do\nend").unwrap();
    drop(pipe);
    let mut stderr = String::new();
    let mut from = child.0.stderr.take().unwrap();
    from.read_to_string(&mut stderr).unwrap();
    assert!(
        stderr.contains("could not start the test process"),
        "{stderr}"
    );
    assert_eq!(child.0.wait().unwrap().code(), Some(1));
    fs::remove_file(file).unwrap();
}

#[test]
fn single_actor_sees_settings() {
    let source = "single actor Metrics\n  size : Int = App.size\n  def on_start\n    puts size\n  \
                  end\nend\nconfig App\n  size : Int = 7\nend\n";
    let expected = (Some(0), "7\n".to_string(), String::new());
    assert_eq!(run_source("single_settings", source), expected);
}
