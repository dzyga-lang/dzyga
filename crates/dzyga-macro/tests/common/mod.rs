// Each test file takes only a part of this.
#![allow(dead_code)]

use dzyga_interp::{Env, Stop};
use dzyga_ir::{lower_files, lower_project_tests};
use dzyga_macro::{Env as MacroEnv, Files, parse_files};
use dzyga_syntax::{Error, Sources};

/// What the program printed and why it stopped, the last file is the main one. Files are pairs of
/// a name and a text. Tests are checked too, but they do not run.
pub struct Outcome {
    pub output: String,
    /// What `dbg` wrote.
    pub log: String,
    /// Errors before the run as a person sees them.
    pub errors: Vec<Error>,
    pub stop: Option<Error>,
    pub sources: Sources,
}

pub fn launch(files: &[(&str, &str)]) -> Outcome {
    launch_with(files, &Files::default())
}

/// The same, and macros can read these files.
pub fn launch_with(files: &[(&str, &str)], for_macros: &Files) -> Outcome {
    let mut sources = Sources::default();
    for (name, text) in files {
        sources.add(*name, *text);
    }
    let mut log = Vec::new();
    let mut output = Vec::new();
    let mut errors = Vec::new();
    let mut stop = None;
    let parsed = parse_files(
        &mut sources,
        0,
        &mut MacroEnv {
            log: &mut log,
            files: for_macros,
        },
    );
    let program = parsed.and_then(|trees| {
        lower_project_tests(&trees, &sources).checked().map(drop)?;
        lower_files(&trees, trees.len() - 1, &sources).checked()
    });
    match program {
        Ok(program) => {
            let env = Env {
                sources: &sources,
                settings: &dzyga_interp::Settings::default(),
                args: Vec::new(),
                input: &mut std::io::empty(),
                out: &mut output,
                errors: &mut log,
            };
            match dzyga_interp::run(&program, env) {
                Ok(()) => {}
                Err(Stop::Panic(error) | Stop::Raised(error)) => stop = Some(error),
                Err(Stop::Exit { .. } | Stop::Shown | Stop::Output(_)) => {
                    panic!("an unexpected end")
                }
            }
        }
        Err(found) => errors.extend(found.into_iter().map(|error| sources.explain(error))),
    }
    Outcome {
        output: String::from_utf8(output).unwrap(),
        log: String::from_utf8(log).unwrap(),
        errors,
        stop,
        sources,
    }
}

impl Outcome {
    fn shown(&self) -> String {
        let all = self.errors.iter().chain(&self.stop);
        let all: Vec<String> = all.map(|error| error.render(&self.sources)).collect();
        all.join("\n")
    }

    /// Whether the error points at this text of a file and has these words.
    fn matches(&self, error: &Error, code: &str, words: &[&str]) {
        let (span, _) = self.sources.place(error.span);
        let shown = error.render(&self.sources);
        assert_eq!(self.sources.text(span), code, "{shown}");
        for word in words {
            assert!(error.message.contains(word), "no {word:?} in:\n{shown}");
        }
    }
}

pub fn check(source: &str, output: &str) {
    check_files(&[("main.dzg", source)], output);
}

pub fn check_files(files: &[(&str, &str)], output: &str) {
    let outcome = launch(files);
    let shown = outcome.shown();
    assert!(shown.is_empty(), "{}\n{shown}", files[0].1);
    assert_eq!(outcome.output, output, "{}", files[0].1);
}

/// Errors in order: the code they point at and words in the text. Nothing runs.
pub fn check_errors(files: &[(&str, &str)], expected: &[(&str, &[&str])]) {
    let outcome = launch(files);
    let shown = outcome.shown();
    assert_eq!(outcome.output, "", "{shown}");
    assert_eq!(
        outcome.errors.len(),
        expected.len(),
        "{}\n{shown}",
        files[0].1
    );
    for (error, (code, words)) in outcome.errors.iter().zip(expected) {
        outcome.matches(error, code, words);
    }
}

pub fn check_error(source: &str, code: &str, words: &[&str]) {
    check_errors(&[("main.dzg", source)], &[(code, words)]);
}

/// The same at this line of the only file.
pub fn check_line(source: &str, line: usize, words: &[&str]) {
    let outcome = launch(&[("main.dzg", source)]);
    let shown = outcome.shown();
    let [error] = &outcome.errors[..] else {
        panic!("one error is expected:\n{shown}");
    };
    let found = outcome.sources.line_col(error.span.start).0;
    assert_eq!(found, line, "{shown}");
    for word in words {
        assert!(error.message.contains(word), "no {word:?} in:\n{shown}");
    }
}

/// The program starts and stops with a `panic` at this code.
pub fn check_panic(source: &str, output: &str, code: &str, words: &[&str]) {
    let outcome = launch(&[("main.dzg", source)]);
    let shown = outcome.shown();
    assert_eq!(outcome.output, output, "{shown}");
    let stop = outcome.stop.as_ref();
    outcome.matches(stop.expect("a panic is expected"), code, words);
}
