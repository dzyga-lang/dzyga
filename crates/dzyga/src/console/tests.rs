//! The terminal here is fake: each part of the input is one read, an empty one is Ctrl+D.

use std::collections::VecDeque;
use std::io::{self, Read};

use dzyga_syntax::Sources;

use super::talk;
use crate::project::Project;

struct Terminal(VecDeque<&'static str>);

impl Read for Terminal {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        // After the last part the input has ended for good.
        let line = self.0.pop_front().unwrap_or_default().as_bytes();
        to[..line.len()].copy_from_slice(line);
        Ok(line.len())
    }
}

/// Output, error stream and exit code.
fn run(lines: &[&'static str]) -> (String, String, u8) {
    let project = Project {
        sources: Sources::default(),
        code: 0,
        files: dzyga_macro::Files::default(),
        folder: None,
        spins: Vec::new(),
        crates: Vec::new(),
        unknown: Vec::new(),
    };
    let mut terminal = Terminal(lines.iter().copied().collect());
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    let code = talk(project, &mut terminal, true, &mut out, &mut errors).unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (text(out), text(errors), code)
}

#[test]
fn prompts() {
    let (out, _, code) = run(&["x = 1\n", "\n", "def f\n", "end\n"]);
    let expected = "dzyga 1> => 1\ndzyga 2> dzyga 2> dzyga 2* dzyga 3> \n";
    assert_eq!((out.as_str(), code), (expected, 0));
}

#[test]
fn number_grows_after_an_error() {
    let (out, errors, _) = run(&["y\n", "1\n"]);
    assert_eq!(out, "dzyga 1> dzyga 2> => 1\ndzyga 3> \n");
    assert!(errors.starts_with("(console 1):1:1:"));
}

#[test]
fn end_of_input_cancels_unfinished() {
    let (out, errors, code) = run(&["def f\n", "", "1\n", ""]);
    let expected = "dzyga 1> dzyga 1* \ndzyga 2> => 1\ndzyga 3> \n";
    assert_eq!((out.as_str(), code), (expected, 0));
    assert!(errors.starts_with("(console 1):1:1: missing `end`"));
}

#[test]
fn end_of_input_on_the_prompt() {
    let (out, errors, code) = run(&["", "1\n"]);
    assert_eq!(
        (out.as_str(), errors.as_str(), code),
        ("dzyga 1> \n", "", 0)
    );
}

#[test]
fn end_of_input_in_gets() {
    let (out, _, code) = run(&["try gets\n", "", "1\n"]);
    let expected = "dzyga 1> => nil\ndzyga 2> => 1\ndzyga 3> \n";
    assert_eq!((out.as_str(), code), (expected, 0));
}

#[test]
fn prompts_of_a_stop() {
    let lines = [
        "def f(n : Int) : Int\n",
        "debugger\n",
        "n\n",
        "end\n",
        "f(1)\n",
        "n = 5\n",
        "if n == 5\n",
        "7\n",
        "end\n",
        // Ctrl+D goes on with the function, the console stays.
        "",
        "2\n",
    ];
    let (out, errors, code) = run(&lines);
    assert_eq!(code, 0);
    assert!(
        out.ends_with("dzyga 2> => 5\ndzyga 3> => 2\ndzyga 4> \n"),
        "{out}"
    );
    let expected =
        "(console 1):2: debugger\ndebug 1> => 5\ndebug 2> debug 2* debug 2* => 7\ndebug 3> \n";
    assert_eq!(errors, expected);
}
