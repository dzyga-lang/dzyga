//! Stops at `debugger`. The code typed there is an ordinary call above the function that has
//! stopped, and between them there is a service call: errors do not go further than it.

use std::io::{self, Write};
use std::rc::Rc;

use dzyga_ir::{FuncId, PointId, Program};
use dzyga_syntax::{Error, Sources, Span};

use crate::input::Input;
use crate::output::Output;
use crate::run::{Exit, Frame, Stack, Stop, passed_around};
use crate::steps::Steps;
use crate::value::Value;

pub const NOT_HERE: &str = "the program can stop at `debugger` only in `dzyga run` and \
                            `dzyga console`, run this code with `dzyga run`";

/// Reads and translates what is typed at a `debugger` and shows the answers.
pub trait Debugger {
    /// The program has stopped at this `debugger`.
    fn stop(&mut self, point: PointId, span: Span, talk: Talk) -> io::Result<()>;

    /// The next input. `None` if the program has to go on.
    fn next(&mut self, talk: Talk) -> io::Result<Option<Typed>>;

    /// What came out of the last input: the text of its value or an error. `vars` says for each
    /// variable of the stop whether it has a value, the others go away.
    fn answer(&mut self, answer: Result<&str, Error>, vars: &[bool], talk: Talk) -> io::Result<()>;
}

/// The streams of the program.
pub struct Talk<'a, 'b> {
    pub input: &'a mut Input<'b>,
    pub out: &'a mut dyn Write,
    pub errors: &'a mut dyn Write,
}

/// An input that is ready to run.
pub struct Typed {
    /// The program together with this input. Numbers of everything else are the same.
    pub program: Rc<Program>,
    /// The function of the input. Its parameters are the cells of the variables.
    pub func: FuncId,
    /// Where the input is.
    pub span: Span,
    pub sources: Rc<Sources>,
}

/// The state of one stop.
pub struct Asking {
    /// The cells of the variables of the program and then of the new ones.
    cells: Vec<Value>,
    /// Where the input that is running now starts.
    runs: Option<Span>,
    failed: Option<Error>,
}

impl Asking {
    /// An error in the input stays in the stop, and `exit` goes through it.
    pub fn catch(&mut self, program: &Program, exit: Exit) -> Option<Exit> {
        self.failed = Some(match exit {
            Exit::Panic(broken, _) => broken.error(program),
            Exit::Raise(Value::Error(error), _) => Error {
                span: error.place.expect("`raise` has recorded the place"),
                message: error.title(program),
            },
            // The block of the function that has stopped has `break`.
            Exit::Result { .. } => Error {
                span: self.runs.expect("an input is running"),
                message: "the block has left the function with `break` or `return`, but the \
                          program is stopped"
                    .into(),
            },
            exit => return Some(exit),
        });
        None
    }
}

/// `None` if nobody can talk here.
pub fn stop(
    point: PointId,
    span: Span,
    cells: Vec<Value>,
    input: &mut Input,
    output: &mut Output,
) -> io::Result<Option<Asking>> {
    let Some((debugger, talk)) = talk(input, output) else {
        return Ok(None);
    };
    debugger.stop(point, span, talk)?;
    Ok(Some(Asking {
        cells,
        runs: None,
        failed: None,
    }))
}

/// Shows what the last input gave and starts the next one. The top call is `Steps::Debug`. Gives
/// the program with the new input.
pub fn ask(
    program: &Program,
    frames: &mut Stack,
    input: &mut Input,
    output: &mut Output,
) -> Result<Option<Rc<Program>>, Stop> {
    let (frame, below) = frames.split_last_mut().expect("the program is stopped");
    let (asking, value) = frame.asking();
    if asking.runs.take().is_some() {
        let has_value: Vec<bool> = (asking.cells.iter())
            .map(|cell| !cell.is_empty_cell())
            .collect();
        asking.cells.retain(|cell| !cell.is_empty_cell());
        let answer = match asking.failed.take() {
            Some(error) => Err(error),
            None => Ok(value.as_str()),
        };
        let (debugger, talk) = talk(input, output).expect("it has stopped the program");
        debugger.answer(answer, &has_value, talk)?;
    }
    let (debugger, talk) = talk(input, output).expect("it has stopped the program");
    let Some(typed) = debugger.next(talk)? else {
        frames.pop();
        let stopped = frames.last_mut().expect("it was there");
        stopped.pass_debugger(program);
        return Ok(None);
    };
    let passed = passed_around(below);
    let stopped = below.last().expect("it was there");
    let count = typed.program.functions[typed.func].cells;
    asking.cells.resize_with(count, Value::empty_cell);
    asking.runs = Some(typed.span);
    let cells = asking.cells.clone();
    let called = Frame::new(&typed.program, typed.func, cells, 0);
    let called = called.standing_in(stopped, passed);
    frames.push(called);
    output.newer = Some(typed.sources);
    Ok(Some(typed.program))
}

fn talk<'a, 'b>(
    input: &'a mut Input<'b>,
    output: &'a mut Output,
) -> Option<(&'a mut dyn Debugger, Talk<'a, 'b>)> {
    let debugger = output.debugger.as_deref_mut()?;
    let talk = Talk {
        input,
        out: output.out,
        errors: output.errors,
    };
    Some((debugger, talk))
}

impl Frame {
    /// The stop and the result of its last input.
    fn asking(&mut self) -> (&mut Asking, Value) {
        let (steps, value) = self.steps_and_result();
        match steps {
            Some(Steps::Debug(asking)) => (asking, value),
            _ => unreachable!("this is the call of a stop"),
        }
    }
}
