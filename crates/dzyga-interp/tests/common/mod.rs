// Each test file takes only a part from here.
#![allow(dead_code)]

use std::io::{self, Read, Write};

use dzyga_interp::{Env, Stop, run};
use dzyga_ir::{Program, lower, lower_files};
use dzyga_syntax::{Sources, parse, parse_one};

/// Only a dynamic file can run with errors of types, so such a program is taken as if it had the line
/// `# dynamic`.
pub fn program(source: &str) -> Program {
    let lowered = lower(&parse(source).unwrap());
    if let (Ok(program), []) = (lowered.program, &lowered.type_errors[..]) {
        return program;
    }
    if let Ok(path) = std::env::var("DZYGA_FALL") {
        let all: Vec<_> = lowered
            .type_errors
            .iter()
            .map(|e| (&source[e.span.start..e.span.end], &e.message))
            .collect();
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)
            .unwrap();
        file.write_all(
            format!(
                "=== {:?} {source:?}\n    {all:?}\n",
                std::thread::current().name().unwrap_or("")
            )
            .as_bytes(),
        )
        .unwrap();
    }
    dynamic(source)
}

/// The program as if it had the line `# dynamic`.
pub fn dynamic(source: &str) -> Program {
    let tree = parse_one(source, 0).unwrap();
    let dynamic = lower_files(&[tree], 0, &Sources::one("a.dzg", "# dynamic\n"));
    assert_eq!(dynamic.type_errors, [], "{source}");
    dynamic.program.unwrap()
}

/// The output of the program and why it stopped before the end. No arguments, the input is empty.
pub fn launch(source: &str) -> (String, Option<Stop>) {
    launch_with(source, &[], b"")
}

/// The same with its own arguments and input.
pub fn launch_with(source: &str, args: &[&str], mut input: &[u8]) -> (String, Option<Stop>) {
    let mut out = Vec::new();
    let stop = launch_in(source, args, &mut input, &mut out, &mut io::sink());
    (String::from_utf8(out).unwrap(), stop)
}

/// The same, but reads and writes where the test says.
pub fn launch_in(
    source: &str,
    args: &[&str],
    input: &mut dyn Read,
    out: &mut dyn Write,
    errors: &mut dyn Write,
) -> Option<Stop> {
    launch_program(&program(source), source, args, input, out, errors)
}

pub fn launch_program(
    program: &Program,
    source: &str,
    args: &[&str],
    input: &mut dyn Read,
    out: &mut dyn Write,
    errors: &mut dyn Write,
) -> Option<Stop> {
    let env = Env {
        sources: &Sources::one("a.dzg", source),
        args: args.iter().map(|arg| arg.to_string()).collect(),
        input,
        out,
        errors,
    };
    run(program, env).err()
}

/// The output of the program and, if it stopped, the code under the mark and the text of the
/// `panic` or of the error that nobody caught.
pub fn execute(source: &str) -> (String, Option<(&str, String)>) {
    execute_with(source, &[], b"")
}

pub fn execute_with<'a>(
    source: &'a str,
    args: &[&str],
    input: &[u8],
) -> (String, Option<(&'a str, String)>) {
    let (out, stop) = launch_with(source, args, input);
    let panic = stop.map(|stop| match stop {
        Stop::Panic(e) | Stop::Raised(e) => (&source[e.span.start..e.span.end], e.message),
        Stop::Exit { code, .. } => panic!("the program called `exit {code}` and printed {out:?}"),
        Stop::Output(error) => unreachable!("{error}"),
    });
    (out, panic)
}

/// The output of a program that reached the end.
#[track_caller]
pub fn check(source: &str, expected: &str) {
    assert_eq!(execute(source), (expected.to_string(), None));
}

/// The same for a dynamic file.
#[track_caller]
pub fn check_dynamic(source: &str, expected: &str) {
    let (mut out, program) = (Vec::new(), dynamic(source));
    let (input, errors) = (&mut io::empty(), &mut io::sink());
    let stop = launch_program(&program, source, &[], input, &mut out, errors);
    assert!(stop.is_none(), "{source}: {stop:?}");
    assert_eq!(String::from_utf8(out).unwrap(), expected, "{source}");
}

/// The program has errors of types, and with `# dynamic` it runs and stops with a `panic`.
#[track_caller]
pub fn check_dynamic_panic(source: &str, place: &str, words: &[&str]) {
    let errors = lower(&parse(source).unwrap()).type_errors;
    assert!(!errors.is_empty(), "{source}");
    let (mut out, program) = (Vec::new(), dynamic(source));
    let (input, errors) = (&mut io::empty(), &mut io::sink());
    match launch_program(&program, source, &[], input, &mut out, errors) {
        Some(Stop::Panic(e)) => {
            assert_eq!(&source[e.span.start..e.span.end], place, "{source}");
            let has = |word: &&str| e.message.contains(word);
            assert!(words.iter().all(has), "{source}: {}", e.message);
        }
        stop => panic!("{source}: {stop:?}"),
    }
}

#[track_caller]
pub fn check_panic(source: &str, place: &str, message: &str) {
    let panic = execute(source).1;
    assert_eq!(panic, Some((place, format!("panic: {message}"))));
}

/// The program prints `expected` and ends through `exit` with this code.
#[track_caller]
pub fn check_exit(source: &str, expected: &str, code: u8) {
    match launch(source) {
        (out, Some(Stop::Exit { code: actual, .. })) => {
            assert_eq!((out.as_str(), actual), (expected, code), "{source}");
        }
        (out, stop) => panic!("`exit` did not happen: {out:?}, {stop:?}\n{source}"),
    }
}
