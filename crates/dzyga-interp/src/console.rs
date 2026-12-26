//! The state of the console between inputs: the values of constants and variables.

use std::io::Write;

use dzyga_ir::{FuncId, Program};
use dzyga_syntax::Sources;

use crate::debugger::Debugger;
use crate::futures::Mail;
use crate::input::Input;
use crate::output::Output;
use crate::run::{
    Reports, Stop, add_shared_tables, execute, no_constants, start_again, stop_actors,
};
use crate::rust::Running;
use crate::settings::Settings;
use crate::stopping::Living;
use crate::supervisors::Team;
use crate::timers::Timers;
use crate::value::Value;

/// Where a console input writes.
pub struct Streams<'a> {
    /// The project and all inputs: `dbg` uses them to name the place and the expression.
    pub sources: &'a Sources,
    pub settings: &'a Settings,
    pub out: &'a mut dyn Write,
    /// The error stream for `dbg`.
    pub errors: &'a mut dyn Write,
    /// Who talks at a `debugger`.
    pub debugger: Option<&'a mut dyn Debugger>,
}

/// The values that stay between inputs.
pub struct Session {
    constants: Vec<Option<Value>>,
    /// The cells of the console variables in order.
    cells: Vec<Value>,
    team: Team,
    living: Living,
    rust: Running,
    timers: Timers,
}

impl Session {
    /// Computes the constants of the project. `ARGS` is empty.
    pub fn start(program: &Program, input: &mut Input, streams: Streams) -> Result<Self, Stop> {
        let mut session = Self {
            constants: no_constants(program, Vec::new(), streams.settings),
            cells: Vec::new(),
            team: Team::default(),
            living: Living::default(),
            rust: Running::default(),
            timers: Timers::default(),
        };
        session.execute(program, Program::MAIN, input, streams)?;
        Ok(session)
    }

    /// Runs the function of an input. Gives the text of the last value, or `None` after a
    /// declaration. Gives new variables empty cells, they must be removed later with `keep`.
    pub fn run(
        &mut self,
        program: &Program,
        func: FuncId,
        input: &mut Input,
        streams: Streams,
    ) -> Result<Option<String>, Stop> {
        let first = self.constants.len();
        self.constants.resize(program.constants.len(), None);
        add_shared_tables(program, &mut self.constants, first);
        let cells = program.functions[func].cells;
        self.cells.resize_with(cells, Value::empty_cell);
        let result = self.execute(program, func, input, streams)?;
        Ok(match result {
            Value::Str(text) => Some(text.to_string()),
            _ => None,
        })
    }

    /// Removes the variables whose assignment was not reached. Says about each one
    /// whether it stayed.
    pub fn keep(&mut self) -> Vec<bool> {
        let kept: Vec<bool> = self
            .cells
            .iter()
            .map(|cell| !cell.is_empty_cell())
            .collect();
        self.cells.retain(|cell| !cell.is_empty_cell());
        kept
    }

    pub fn has_constant(&self, id: usize) -> bool {
        self.constants[id].is_some()
    }

    /// Stops the actors at the end of the console. An `exit` in `on_stop` is an `Err`.
    pub fn stop(
        &mut self,
        program: &Program,
        input: &mut Input,
        streams: Streams,
    ) -> Result<(), Stop> {
        let mut output = self.output(streams);
        stop_actors(program, &mut self.constants, input, &mut output)
    }

    fn output<'a>(&self, streams: Streams<'a>) -> Output<'a> {
        Output {
            out: streams.out,
            errors: streams.errors,
            sources: streams.sources,
            settings: streams.settings,
            newer: None,
            renewer: None,
            held: None,
            files: None,
            example: None,
            sequences: None,
            debugger: streams.debugger,
            clock: None,
            fallen: Some(Vec::new()),
            mail: Mail::default(),
            reports: Reports::default(),
            team: self.team.clone(),
            living: self.living.clone(),
            rust: self.rust.clone(),
            timers: self.timers.clone(),
            watch: None,
            is_whole: false,
        }
    }

    fn execute(
        &mut self,
        program: &Program,
        func: FuncId,
        input: &mut Input,
        streams: Streams,
    ) -> Result<Value, Stop> {
        let mut output = self.output(streams);
        let cells = self.cells.clone();
        let constants = &mut self.constants;
        let result = execute(program, func, cells, constants, input, &mut output);
        if matches!(result, Err(Stop::Exit { .. })) {
            output.mail.forget(program);
        }
        // The next input will see them alive.
        let fallen = output.fallen.take().unwrap_or_default();
        start_again(program, fallen, constants, input, &mut output)?;
        result
    }
}
