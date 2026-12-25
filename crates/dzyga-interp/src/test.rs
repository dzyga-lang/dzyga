//! Running a single test.

use std::io::{self, Write};
use std::rc::Rc;

use dzyga_ir::{FuncId, Program, Ty};
use dzyga_syntax::{Error, Sources};

use crate::input::Input;
use crate::output::Output;
use crate::run::{Stop, execute, no_constants};
use crate::value::{Object, Value};

/// Where a test writes. Its input and `ARGS` are always empty.
pub struct TestEnv<'a> {
    /// The files of the program: `dbg` uses them to name the place and the expression.
    pub sources: &'a Sources,
    pub out: &'a mut dyn Write,
    /// The error stream for `dbg`.
    pub errors: &'a mut dyn Write,
    /// Gets every failure at once: `after` may never finish after it.
    pub failed: &'a mut dyn FnMut(Error) -> io::Result<()>,
}

/// Runs the test with this number from the program that `lower_tests` or
/// `lower_project_tests` gave. It passed if there were no failures. Every call starts from
/// scratch. `Err` if the output could not be written.
pub fn run_test(program: &Program, test: usize, env: TestEnv) -> io::Result<()> {
    let test = &program.tests[test];
    let nothing = &mut io::empty();
    let mut input = Input::new(nothing);
    let mut output = Output {
        out: env.out,
        errors: env.errors,
        sources: env.sources,
        files: None,
    };
    let mut constants = no_constants(program, Vec::new());
    // The object of the group: all parts of the test share the `let` values.
    let object = test.groups.last();
    let object =
        object.map(|group| Value::Object(Rc::new(Object::new(program, *group, Ty::Class(*group)))));
    let around = Vec::from_iter(object);
    // A failure ends only its own part of the test. All parts share the same constants.
    let mut passes = |func: FuncId, args: &[Value]| -> io::Result<bool> {
        let args = args.to_vec();
        let result = execute(program, func, args, &mut constants, &mut input, &mut output);
        match result {
            Ok(_) => Ok(true),
            Err(stop) => {
                (env.failed)(failure(stop)?)?;
                Ok(false)
            }
        }
    };

    if passes(Program::MAIN, &[])? {
        let mut ready = true;
        for before in &test.before {
            ready = ready && passes(*before, &around)?;
        }
        if ready {
            passes(test.func, &around)?;
        }
        for after in &test.after {
            passes(*after, &around)?;
        }
    }
    output.out.flush()
}

/// What to show about a test that stopped before the end.
fn failure(stop: Stop) -> io::Result<Error> {
    match stop {
        Stop::Panic(error) | Stop::Raised(error) => Ok(error),
        Stop::Exit { code, span } => Ok(Error {
            span,
            message: format!("test called exit {code}"),
        }),
        Stop::Output(error) => Err(error),
    }
}
