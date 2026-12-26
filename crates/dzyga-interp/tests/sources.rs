//! A program from a file that is not the first on the line of sources: all places are shifted by
//! 1000.

use std::io;

use dzyga_interp::{Env, Sequences, Stop, TestEnv, run, run_test};
use dzyga_ir::{lower, lower_tests};
use dzyga_syntax::{Sources, parse_at};

const BASE: usize = 1000;

fn moved(source: &str) -> Sources {
    // Text of another file is noticed at once, and two-byte letters do not let it be cut anywhere.
    let mut sources = Sources::one("other.dzg", format!("{}#", "é".repeat(BASE / 2 - 1)));
    sources.add("a.dzg", source);
    assert_eq!(sources.files()[1].start, BASE);
    sources
}

/// The `dbg` output and what the command shows when the program stops.
fn launch(source: &str) -> (String, String) {
    let sources = moved(source);
    let tree = parse_at(source, BASE).unwrap();
    let program = lower(&tree).program.unwrap();
    let mut errors = Vec::new();
    let env = Env {
        sources: &sources,
        settings: &dzyga_interp::Settings::default(),
        args: Vec::new(),
        input: &mut io::empty(),
        out: &mut io::sink(),
        errors: &mut errors,
    };
    let stop = match run(&program, env) {
        Ok(()) => String::new(),
        Err(Stop::Panic(error) | Stop::Raised(error)) => error.render(&sources),
        Err(stop) => panic!("{stop:?}"),
    };
    (String::from_utf8(errors).unwrap(), stop)
}

#[track_caller]
fn check_stop(source: &str, expected: &str) {
    assert_eq!(launch(source), (String::new(), expected.to_string()));
}

#[test]
fn dbg_from_another_start() {
    let (errors, stop) = launch("x = 5\ny = dbg(x * 2)\ndbg [\n  y,\n]");
    assert_eq!(errors, "a.dzg:2:5: x * 2 = 10\na.dzg:3:1: [ ... = [10]\n");
    assert_eq!(stop, "");
}

#[test]
fn assert_from_another_start() {
    check_stop(
        "x = 5\nassert x == 6",
        "a.dzg:2:8: assert failed\n  left:  5\n  right: 6\nassert x == 6\n       ^^^^^^",
    );
}

#[test]
fn assert_raises_from_another_start() {
    check_stop(
        "error A\nend\nerror B\nend\nassert_raises(A) {\n  raise B\n}",
        "a.dzg:5:1: assert_raises failed\n  expected: A\n  got:      B\n  line:     6\n\
         assert_raises(A) {\n^^^^^^^^^^^^^^^^^^",
    );
}

#[test]
fn stops_from_another_start() {
    check_stop(
        "def f(x : Int) : Int\n  1 / x\nend\nputs f(0)",
        "a.dzg:2:3: ZeroDivisionError: division by zero\n  1 / x\n  ^^^^^",
    );
    check_stop(
        "error Lost\n  message : String = \"no\"\nend\ndef f raises Lost\n  raise Lost\nend\ntry f",
        "a.dzg:5:3: Lost: no\n  raise Lost\n  ^^^^^^^^^^",
    );
}

#[test]
fn errors_and_warnings_from_another_start() {
    let source = "n = 1\nfor n in 1..2\nend\nputs nmae";
    let sources = moved(source);
    let lowered = lower(&parse_at(source, BASE).unwrap());
    let warning = lowered.warnings[0].render(&sources);
    assert!(warning.starts_with("a.dzg:2:1: "), "{warning}");
    let error = lowered.program.unwrap_err()[0].render(&sources);
    assert!(error.starts_with("a.dzg:4:6: "), "{error}");
    assert!(error.ends_with("\nputs nmae\n     ^^^^"), "{error}");
}

#[test]
fn test_from_another_start() {
    let source = "test \"a\" do\n  dbg 1 + 1\n  assert false\nend";
    let sources = moved(source);
    let program = lower_tests(&parse_at(source, BASE).unwrap());
    let program = program.program.unwrap();
    let (mut errors, mut failures) = (Vec::new(), Vec::new());
    let env = TestEnv {
        sequences: &mut Sequences::default(),
        sources: &sources,
        settings: &dzyga_interp::Settings::default(),
        out: &mut io::sink(),
        errors: &mut errors,
        failed: &mut |error| {
            failures.push(error.render(&sources));
            Ok(())
        },
    };
    run_test(&program, 0, env).unwrap();
    assert_eq!(String::from_utf8(errors).unwrap(), "a.dzg:2:3: 1 + 1 = 2\n");
    let expected = "a.dzg:3:10: assert failed\n  got: false\n  assert false\n         ^^^^^";
    assert_eq!(failures, [expected]);
}
