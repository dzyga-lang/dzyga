//! Calls of functions in Rust. Each crate is a program of its own that `dzyga` has built, it waits
//! for calls and answers them one by one. It starts with the first call.
//!
//! A call is the number of the function and its arguments, an answer is a byte and what follows it:
//! the result, the text of `Err` or the text of `panic!`. Before both there is their length. The
//! other side is in `dzyga/src/rust/program.rs`.

#[cfg_attr(not(unix), path = "rust/nowhere.rs")]
mod process;
mod values;

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{self, Write};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use dzyga_ir::{Program, RustFunction, Ty};
use dzyga_runtime::error_kind::ErrorKind;

use crate::fault::Fault;
use crate::value::Value;
use process::{Process, Step};

/// How long one call and one answer can be.
const MAX_SIZE: usize = 256 << 20;

/// A crate that is ready to run.
#[derive(Clone, Debug, PartialEq)]
pub struct RustCrate {
    /// Whose crate it is: the number of the spin, `None` for the application.
    pub spin: Option<usize>,
    /// The program with the functions.
    pub program: PathBuf,
    /// `RustFunction::signature` of each function, the place is its number.
    pub functions: Vec<String>,
}

/// Everything that `dzyga` has built for the program.
#[derive(Debug, Default)]
pub struct RustCrates {
    crates: Vec<(RustCrate, HashMap<String, u32>)>,
    /// Whether what Rust prints goes to the output of the test and not right to the terminal.
    is_captured: bool,
}

impl RustCrates {
    pub fn new(crates: Vec<RustCrate>, is_captured: bool) -> Self {
        let crates = crates.into_iter().map(|one| {
            let numbers = one.functions.iter().cloned().zip(0..).collect();
            (one, numbers)
        });
        Self {
            crates: crates.collect(),
            is_captured,
        }
    }

    /// The crate and the number of the function in it.
    fn find(&self, function: &RustFunction) -> Option<(usize, u32)> {
        let place = self.crates.iter();
        let place = place
            .clone()
            .position(|(one, _)| one.spin == function.spin)?;
        let number = self.crates[place].1.get(&*function.signature)?;
        Some((place, *number))
    }
}

/// The programs of the crates that are running now.
#[derive(Clone, Default)]
pub struct Running(Rc<RefCell<HashMap<usize, Crate>>>);

#[derive(Default)]
struct Crate {
    process: Option<Process>,
    /// Who waits for the answer of the running call. The one who fell does not need it.
    waits: Option<Weak<Ticket>>,
}

/// A call that has not been answered yet.
pub struct Ticket {
    /// The place in `RustCrates`.
    of: usize,
    state: RefCell<State>,
}

enum State {
    /// Another call is running, or this one has just started.
    New(Vec<u8>),
    Sent,
    Done(Answer),
}

pub enum Answer {
    /// The bytes of the answer.
    Given(Vec<u8>),
    /// The process has ended or it says something strange.
    Failed(String),
}

/// What a function in Rust has given.
pub enum Given {
    Value(Value),
    /// The text of `Err`.
    Error(String),
}

impl Ticket {
    /// Copies the arguments. The error is about a value that Rust cannot take.
    pub fn new(
        crates: &RustCrates,
        function: &RustFunction,
        args: &[&Value],
    ) -> Result<Rc<Self>, Fault> {
        let name = &function.name;
        let Some((of, number)) = crates.find(function) else {
            return Err(broken(format!("the Rust crate with `{name}` is not built")));
        };
        let mut call = number.to_le_bytes().to_vec();
        for ((param, ty), value) in function.params.iter().zip(args) {
            values::write(ty, value, &mut call).map_err(|found| {
                let want = values::shown(ty);
                let text =
                    format!("`{param}` of `{name}` in Rust is `{want}`, but there is `{found}`");
                Fault::new(ErrorKind::Type, text)
            })?;
            if call.len() > MAX_SIZE {
                return Err(broken(too_big(&format!("the arguments of `{name}`"))));
            }
        }
        let state = RefCell::new(State::New(call));
        Ok(Rc::new(Self { of, state }))
    }
}

fn broken(text: String) -> Fault {
    Fault::new(ErrorKind::Panic, text)
}

fn too_big(what: &str) -> String {
    let limit = MAX_SIZE >> 20;
    format!("{what} do not fit into {limit} MB, this is the most that Rust can take or give")
}

impl Running {
    /// Waits for the answer a little. `None` if it is not there yet.
    pub fn wait(
        &self,
        crates: &RustCrates,
        ticket: &Rc<Ticket>,
        out: &mut dyn Write,
    ) -> io::Result<Option<Answer>> {
        let mut state = ticket.state.borrow_mut();
        if let State::Done(_) = *state {
            let State::Done(answer) = std::mem::replace(&mut *state, State::Sent) else {
                unreachable!("this is checked");
            };
            return Ok(Some(answer));
        }
        let mut running = self.0.borrow_mut();
        let one = running.entry(ticket.of).or_default();
        if let State::New(call) = &mut *state {
            if one
                .waits
                .as_ref()
                .is_some_and(|waits| waits.strong_count() == 0)
            {
                // Nobody needs that call, and it could last forever.
                *one = Crate::default();
            }
            if one.waits.is_none() {
                if one.process.as_mut().is_none_or(Process::has_ended) {
                    let program = &crates.crates[ticket.of].0.program;
                    match Process::start(program, crates.is_captured) {
                        Ok(process) => one.process = Some(process),
                        Err(error) => {
                            let reason = format!("could not start the Rust crate: {error}");
                            return Ok(Some(Answer::Failed(reason)));
                        }
                    }
                }
                let process = one.process.as_mut().expect("it has just started");
                process.call(std::mem::take(call));
                one.waits = Some(Rc::downgrade(ticket));
                *state = State::Sent;
            }
        }
        let process = one.process.as_mut().expect("a call is running");
        let step = process.step(MAX_SIZE);
        process.pour(out)?;
        let answer = match step {
            Step::Waits => return Ok(None),
            Step::Answer(answer) => Answer::Given(answer),
            Step::Ended(reason) => {
                one.process = None;
                Answer::Failed(format!("its process has ended: {reason}"))
            }
            Step::TooBig => {
                one.process = None;
                Answer::Failed(too_big("the results"))
            }
        };
        let waits = one.waits.take().expect("a call is running");
        if waits.ptr_eq(&Rc::downgrade(ticket)) {
            *state = State::Sent;
            return Ok(Some(answer));
        }
        if let Some(other) = waits.upgrade() {
            other.state.replace(State::Done(answer));
        }
        Ok(None)
    }

    /// The code that has made the call will not wait for it.
    pub fn stop(&self, ticket: &Ticket) {
        if matches!(*ticket.state.borrow(), State::Sent) {
            self.0.borrow_mut().remove(&ticket.of);
        }
    }

    /// Reads an answer of the function.
    pub fn read(
        &self,
        program: &Program,
        ticket: &Ticket,
        function: &RustFunction,
        ty: Ty,
        answer: Answer,
    ) -> Result<Given, Fault> {
        let name = &function.name;
        let answer = match answer {
            Answer::Given(answer) => answer,
            Answer::Failed(reason) => return Err(broken(format!("`{name}` in Rust: {reason}"))),
        };
        let given = match answer.split_first() {
            Some((0, rest)) => values::read(program, ty, rest).map(Given::Value),
            Some((1, rest)) if function.raises => std::str::from_utf8(rest)
                .ok()
                .map(|text| Given::Error(text.into())),
            Some((2, rest)) => {
                let text = String::from_utf8_lossy(rest);
                return Err(broken(format!("`{name}` in Rust: {text}")));
            }
            _ => None,
        };
        given.ok_or_else(|| {
            // Something else has written to the socket, so nothing there can be trusted.
            self.0.borrow_mut().remove(&ticket.of);
            broken(format!(
                "`{name}` in Rust has given an answer that makes no sense"
            ))
        })
    }
}
