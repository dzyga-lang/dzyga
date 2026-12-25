//! Programs whose time does not depend on the real one: it goes by a millisecond with every look at
//! the clock, and by so many seconds when the program prints `pass 5` or reads a line `5`.

#![allow(dead_code)]

use std::cell::Cell;
use std::io::{self, Read, Write};
use std::time::Duration;

use dzyga_interp::{Debugger, Env, Settings, Stop, Talk, Typed, run_at};
use dzyga_ir::{Program, lower};
use dzyga_syntax::{Error, Sources, Span, parse};

use crate::common::dynamic;

struct Out<'a> {
    now: &'a Cell<Duration>,
    line: Vec<u8>,
    text: String,
}

impl Write for Out<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        for byte in bytes {
            if *byte != b'\n' {
                self.line.push(*byte);
                continue;
            }
            let line = String::from_utf8(std::mem::take(&mut self.line)).unwrap();
            match line.strip_prefix("pass ") {
                Some(time) => pass(self.now, time),
                None => {
                    let seconds = self.now.get().as_secs();
                    self.text.push_str(&format!("{seconds} {line}\n"));
                }
            }
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Slow<'a> {
    now: &'a Cell<Duration>,
    lines: std::str::Lines<'a>,
}

impl Read for Slow<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let Some(line) = self.lines.next() else {
            return Ok(0);
        };
        pass(self.now, line);
        buffer[..line.len()].copy_from_slice(line.as_bytes());
        buffer[line.len()] = b'\n';
        Ok(line.len() + 1)
    }
}

fn pass(now: &Cell<Duration>, seconds: &str) {
    now.set(now.get() + Duration::from_secs(seconds.parse().unwrap()));
}

/// Stands at every `debugger` for a minute.
struct Minute<'a>(&'a Cell<Duration>);

impl Debugger for Minute<'_> {
    fn stop(&mut self, _: usize, _: Span, _: Talk) -> io::Result<()> {
        Ok(())
    }

    fn next(&mut self, _: Talk) -> io::Result<Option<Typed>> {
        pass(self.0, "60");
        Ok(None)
    }

    fn answer(&mut self, _: Result<&str, Error>, _: &[bool], _: Talk) -> io::Result<()> {
        unreachable!("nothing is typed")
    }
}

pub struct Ran {
    /// Each line has the time before it.
    pub out: String,
    pub log: String,
    pub stop: Option<Stop>,
}

impl Ran {
    /// The code under the mark and the text of the `panic`.
    pub fn panic<'a>(&self, source: &'a str) -> (&'a str, &str) {
        match &self.stop {
            Some(Stop::Panic(e) | Stop::Raised(e)) => {
                (&source[e.span.start..e.span.end], &e.message)
            }
            stop => panic!("{source}\n{stop:?}\n{}", self.out),
        }
    }
}

pub fn run_program(program: &Program, source: &str, input: &str) -> Ran {
    let now = Cell::new(Duration::ZERO);
    let mut errors = Vec::new();
    let mut out = Out {
        now: &now,
        line: Vec::new(),
        text: String::new(),
    };
    let env = Env {
        sources: &Sources::one("a.dzg", source),
        args: Vec::new(),
        settings: &Settings::default(),
        input: &mut Slow {
            now: &now,
            lines: input.lines(),
        },
        out: &mut out,
        errors: &mut errors,
    };
    let clock = || {
        now.set(now.get() + Duration::from_millis(1));
        now.get()
    };
    let stop = run_at(program, env, Some(&mut Minute(&now)), Some(&clock)).err();
    Ran {
        out: out.text,
        log: String::from_utf8(errors).unwrap(),
        stop,
    }
}

pub fn run_timed(source: &str, input: &str) -> Ran {
    let program = lower(&parse(source).unwrap_or_else(|e| panic!("{source}\n{e:#?}"))).checked();
    let program = program.unwrap_or_else(|errors| panic!("{source}\n{errors:#?}"));
    run_program(&program, source, input)
}

pub fn run_dynamic(source: &str) -> Ran {
    run_program(&dynamic(source), source, "")
}

/// `expected` are the lines with their times: `2 tick, 4 tick`.
#[track_caller]
pub fn check(source: &str, input: &str, expected: &str) -> String {
    let ran = run_timed(source, input);
    let out: Vec<&str> = ran.out.lines().collect();
    assert_eq!(
        out.join(", "),
        expected,
        "{source}\n{}\n{:?}",
        ran.log,
        ran.stop
    );
    assert!(
        matches!(ran.stop, None | Some(Stop::Exit { .. })),
        "{source}\n{:?}",
        ran.stop
    );
    ran.log
}

/// The errors of the program: the code under the mark and the text of the first one.
#[track_caller]
pub fn problem(source: &str) -> (&str, String) {
    let errors = match parse(source) {
        Ok(tree) => lower(&tree).checked().map(|_| ()).expect_err(source),
        Err(errors) => errors,
    };
    let error = &errors[0];
    let end = error.span.end.min(source.len());
    (&source[error.span.start..end], error.message.clone())
}

#[track_caller]
pub fn check_problem(source: &str, span: &str, words: &[&str]) {
    let (at, text) = problem(source);
    assert_eq!(at, span, "{source}\n{text}");
    for word in words {
        assert!(text.contains(word), "{source}\n{text}");
    }
}
