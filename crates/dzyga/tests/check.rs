//! Checks before the run: `dzyga check`, type errors in every command and `# dynamic`.

mod common;

use std::path::Path;
use std::process::Command;

use common::*;

type Outcome = (Option<i32>, String, String);

fn dzyga_in(folder: &Path, args: &[&str]) -> Outcome {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
    let out = command.args(args).current_dir(folder).output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (out.status.code(), text(out.stdout), text(out.stderr))
}

fn one(name: &str, source: &str, command: &str) -> Outcome {
    let folder = save_project(name, &[("a.dzg", source.as_bytes())]);
    dzyga_in(&folder, &[command, "a.dzg"])
}

/// The first line of each error: the place and the text.
fn places(errors: &str) -> Vec<&str> {
    let lines = errors.lines().filter(|line| line.contains(".dzg:"));
    lines.collect()
}

/// The program is not run, and the command gives one error with these words.
#[track_caller]
fn check_one(name: &str, source: &str, command: &str, place: &str, words: &[&str]) {
    let (code, stdout, stderr) = one(name, source, command);
    assert_eq!((code, &*stdout), (Some(1), ""), "{stderr}");
    let found = places(&stderr);
    assert_eq!(found.len(), 1, "{stderr}");
    assert!(found[0].starts_with(place), "{stderr}");
    for word in words {
        assert!(found[0].contains(word), "{stderr}");
    }
}

// dzyga check

#[test]
fn correct_file() {
    let example = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/numbers.dzg");
    let done = (Some(0), String::new(), String::new());
    assert_eq!(dzyga_in(Path::new("."), &["check", example]), done);
    let project = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/project");
    assert_eq!(dzyga_in(Path::new(project), &["check"]), done);
    assert_eq!(one("check_no_run", "puts 1\nexit 5", "check"), done);
}

#[test]
fn check_shows_the_error_of_run() {
    let source = "x : Int = 1.5\nputs x";
    let error = one("check_error", source, "check");
    assert_eq!(error, one("check_error_run", source, "run"));
    check_one("check_error_2", source, "check", "a.dzg:1:11: ", &["`Int`"]);
}

#[test]
fn check_shows_warnings() {
    let source = "n = 1\nfor n in 1..2\n  puts n\nend\nputs n";
    let (code, stdout, stderr) = one("check_warning", source, "check");
    assert_eq!((code, &*stdout), (Some(0), ""));
    assert!(stderr.contains("warning: `n` already exists"), "{stderr}");
}

#[test]
fn check_the_whole_project() {
    let files: &[(&str, &[u8])] = &[
        ("Spinfile", b""),
        ("main.dzg", b"puts double(2)"),
        (
            "lib/a.dzg",
            b"def double(n : Int) : Int\n  n * 2\nend\ntest \"a\" do\n  x : Int = 1.5\nend",
        ),
    ];
    let folder = save_project("check_project", files);
    for args in [&["check"][..], &["check", "main.dzg"]] {
        let (code, stdout, stderr) = dzyga_in(&folder, args);
        assert_eq!((code, &*stdout), (Some(1), ""), "{args:?}");
        assert_eq!(places(&stderr).len(), 1, "{stderr}");
        assert!(stderr.starts_with("lib/a.dzg:5:13: "), "{stderr}");
    }
}

#[test]
fn commands_of_every_file_are_checked() {
    let files: &[(&str, &[u8])] = &[
        ("Spinfile", b""),
        ("a.dzg", b"x : Int = 1.5"),
        ("b.dzg", b"y : Int = true"),
    ];
    let folder = save_project("check_commands", files);
    let (code, _, stderr) = dzyga_in(&folder, &["check"]);
    assert_eq!(code, Some(1));
    assert_eq!(places(&stderr).len(), 2, "{stderr}");
}

#[test]
fn wrong_usage_of_check() {
    let folder = save_project("check_usage", &[("a.dzg", b"")]);
    for (args, problem) in [
        (&["check", "a.dzg", "b.dzg"][..], "`b.dzg` is extra"),
        (&["check", "--all"], "unknown option `--all`"),
        (&["check", "a.dzg", "--all"], "unknown option `--all`"),
        (&["check"], "no file given"),
    ] {
        let (code, stdout, stderr) = dzyga_in(&folder, args);
        assert_eq!((code, &*stdout), (Some(2), ""), "{args:?}");
        assert!(stderr.contains(problem), "{stderr}");
        assert!(stderr.contains("Usage: "), "{stderr}");
    }
    let (code, _, stderr) = dzyga_in(&folder, &["check", "no.dzg"]);
    assert_eq!(code, Some(1));
    assert!(stderr.contains("could not read `no.dzg`"), "{stderr}");
    let (_, help, _) = dzyga_in(&folder, &["--help"]);
    assert!(help.contains("dzyga check [FILE.dzg]"), "{help}");
}

#[test]
fn calls_with_a_bang() {
    let source =
        "puts [1].first!\ntest \"a\" do\n  find!(2)\nend\ndef find!(n : Int) : Int?\n  n\nend\n";
    let source = source.replace("def find!", "def find");
    let expected = "a.dzg:1:10: first!\n".to_string();
    let found = one("check_bang", &source, "check");
    assert_eq!((found.0, &found.1), (Some(0), &expected), "{}", found.2);
    // Errors go without the list.
    let (code, stdout, _) = one(
        "check_bang_error",
        "puts [1].first!\nputs 1 + true",
        "check",
    );
    assert_eq!((code, &*stdout), (Some(1), ""));
    let source = "x = [\"1\"].map(&:to_i!)\nputs \"#{x.first!} #{x[0]}\"";
    let expected = "a.dzg:1:16: to_i!\na.dzg:2:11: first!\n".to_string();
    let found = one("check_bang_symbol", source, "check");
    assert_eq!((found.0, &found.1), (Some(0), &expected), "{}", found.2);
}

// Types in every command

#[test]
fn both_errors_in_every_command() {
    let source = "x = 1 + true\ny : Int = 1.5";
    let all = ["run", "test", "check", "build"].map(|command| {
        let (code, stdout, stderr) = one("two_errors", source, command);
        assert_eq!((code, &*stdout), (Some(1), ""), "{command}");
        assert_eq!(places(&stderr).len(), 2, "{command}: {stderr}");
        stderr
    });
    assert!(all.iter().all(|errors| *errors == all[0]), "{all:#?}");
}

#[test]
fn function_nobody_calls() {
    let source = "puts 1\ndef extra\n  x : Int = 1.5\nend";
    for command in ["run", "check", "build"] {
        let name = format!("extra_{command}");
        check_one(&name, source, command, "a.dzg:3:13: ", &["`Int`"]);
    }
}

#[test]
fn no_test_is_run() {
    let source = "test \"a\" do\n  puts 1\nend\ntest \"b\" do\n  x = 1 + \"a\"\nend";
    let words = &["`+`", "`Int`", "`String`"];
    check_one("types_in_tests", source, "test", "a.dzg:5:7: ", words);
}

#[test]
fn errors_in_names_go_first() {
    let source = "x : Int = 1.5\nputs coutn";
    check_one("names_first", source, "run", "a.dzg:2:6: ", &["`coutn`"]);
}

#[test]
fn error_instead_of_a_panic() {
    let source = "puts \"a\"\n\"a\".round";
    let words = &["`round`", "`String`"];
    check_one("instead_of_panic", source, "run", "a.dzg:2:1: ", words);
    let (code, stdout, stderr) = one("dynamic_panic", &format!("# dynamic\n{source}"), "run");
    assert_eq!((code, &*stdout), (Some(1), "a\n"));
    assert!(stderr.contains("a.dzg:3:1: panic: "), "{stderr}");
    // A panic because of the value itself stays.
    let (code, _, stderr) = one("value_panic", "zero = 0\nputs 5 / zero", "run");
    assert_eq!(code, Some(1));
    assert!(stderr.contains("panic: "), "{stderr}");
}

// `# dynamic`

#[test]
fn dynamic_file() {
    for (name, source, output) in [
        (
            "untyped",
            "def double(x)\n  puts x * 2\nend\ndouble(2)",
            "4\n",
        ),
        ("no_type", "def f(x : Nope)\n  puts x\nend\nf(1)", "1\n"),
        ("question", "def ok? : Int\n  5\nend\nputs ok?", "5\n"),
        ("float", "x : Float = 1 + 2\nputs x", "3\n"),
    ] {
        let source = format!("# dynamic\n{source}");
        let found = one(&format!("dynamic_{name}"), &source, "run");
        assert_eq!(found, (Some(0), output.into(), String::new()), "{source}");
        let (code, _, stderr) = one(&format!("dynamic_check_{name}"), &source, "check");
        assert_eq!((code, &*stderr), (Some(0), ""), "{source}");
    }
    let (code, _, stderr) = one("dynamic_plus", "# dynamic\nputs 1 + \"a\"", "run");
    assert_eq!(code, Some(1));
    assert!(stderr.contains("a.dzg:2:6: panic: "), "{stderr}");
    let source = "# dynamic\nputs coutn";
    check_one("dynamic_typo", source, "run", "a.dzg:2:6: ", &["`coutn`"]);
}

#[test]
fn dynamic_and_ordinary_files() {
    let code = "def f_NAME\n  x = 1 + \"a\"\nend";
    let a = format!("# dynamic\n{}", code.replace("NAME", "a"));
    let b = code.replace("NAME", "b");
    let files: &[(&str, &[u8])] = &[
        ("Spinfile", b""),
        ("a.dzg", a.as_bytes()),
        ("b.dzg", b.as_bytes()),
        ("main.dzg", b"puts 1"),
    ];
    let folder = save_project("dynamic_two_files", files);
    let (code, stdout, stderr) = dzyga_in(&folder, &["run", "main.dzg"]);
    assert_eq!((code, &*stdout), (Some(1), ""));
    assert_eq!(places(&stderr).len(), 1, "{stderr}");
    assert!(stderr.starts_with("b.dzg:2:7: "), "{stderr}");
}

/// The specs say `panic` about these programs in a dynamic file.
#[test]
fn ordinary_and_dynamic_answers() {
    for (name, source, place) in [
        ("exit", "exit \"1\"", "a.dzg:1:6: "),
        ("exit_false", "exit false", "a.dzg:1:6: "),
        ("exit_nil", "exit nil", "a.dzg:1:6: "),
        ("bound_nil", "x = 1..nil\nputs x", "a.dzg:1:8: "),
        ("bound", "x = 1..2.5\nputs x", "a.dzg:1:8: "),
        (
            "letters",
            "for c in \"a\"..\"z\"\n  puts c\nend",
            "a.dzg:1:10: ",
        ),
        ("range_index", "puts (1..3)[0]", "a.dzg:1:6: "),
    ] {
        let (code, stdout, stderr) = one(&format!("ordinary_{name}"), source, "run");
        assert_eq!((code, &*stdout), (Some(1), ""), "{name}");
        assert!(stderr.starts_with(place), "{stderr}");
        assert!(!stderr.contains("panic"), "{stderr}");
        let source = format!("# dynamic\n{source}");
        let (code, _, stderr) = one(&format!("dynamic_{name}"), &source, "run");
        assert_eq!(code, Some(1), "{name}");
        assert!(stderr.contains("panic: "), "{stderr}");
    }
}
