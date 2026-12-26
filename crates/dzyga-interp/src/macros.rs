//! Runs the body of a macro.

use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use dzyga_ir::{FuncId, Program};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_syntax::{Error, Sources};

use crate::fault::Fault;
use crate::futures::Mail;
use crate::input::Input;
use crate::output::{Output, ReadFile};
use crate::random::Watch;
use crate::run::{Reports, Stop, execute, no_constants};
use crate::rust::Running;
use crate::settings::Settings;
use crate::stopping::Living;
use crate::supervisors::Team;
use crate::timers::Timers;
use crate::value::{Asked, Code, Value};

/// The text of the `panic` after `MACRO_STEPS`.
pub const TOO_LONG: &str = "the macro works for too long";

/// How many steps one call of a macro can take. Every pass of a loop and every call is at least
/// one step.
pub const MACRO_STEPS: usize = 10_000_000;

/// What a macro needs from outside.
pub struct MacroEnv<'a> {
    /// `dbg` uses them to name the place and the expression.
    pub sources: &'a Sources,
    /// The error stream for `dbg`.
    pub errors: &'a mut dyn Write,
    pub files: ReadFile<'a>,
    /// When somebody sets this flag, the macro stops with the `panic` `STOPPED`.
    pub stop: Arc<AtomicBool>,
}

/// Runs the macro with these arguments and gives its result. After `MACRO_STEPS` it stops with the
/// `panic` `TOO_LONG`.
pub fn run_macro(
    program: &Program,
    func: FuncId,
    args: Vec<Value>,
    env: MacroEnv,
) -> Result<Value, Stop> {
    // The code of a macro does not see them.
    let settings = Settings::default();
    let mut constants = no_constants(program, Vec::new(), &settings);
    // A macro has neither input nor output, only `dbg`.
    let mut nothing = std::io::empty();
    let mut input = Input::new(&mut nothing);
    input.stop_with(env.stop);
    let mut output = Output {
        out: &mut std::io::sink(),
        errors: env.errors,
        sources: env.sources,
        settings: &settings,
        newer: None,
        renewer: None,
        held: None,
        files: Some(env.files),
        example: None,
        sequences: None,
        debugger: None,
        clock: None,
        fallen: None,
        mail: Mail::default(),
        reports: Reports::default(),
        team: Team::default(),
        living: Living::default(),
        rust: Running::default(),
        timers: Timers::default(),
        watch: Some(Watch::new(MACRO_STEPS)),
        is_whole: false,
    };
    let result = execute(program, func, args, &mut constants, &mut input, &mut output);
    let is_over = output.watch.is_some_and(|watch| watch.is_over());
    result.map_err(|stop| match stop {
        Stop::Exit { span, .. } if is_over => Stop::Panic(Error {
            span,
            message: TOO_LONG.into(),
        }),
        stop => stop,
    })
}

impl Code {
    /// `name.value`, `name.parts` and `name.values`.
    pub fn method(&self, name: &str, args: usize) -> Result<Value, Fault> {
        if !matches!(name, "value" | "parts" | "values") || args > 0 {
            return Err(Fault::new(
                ErrorKind::NoMethod,
                format!(
                    "a piece of code has no method `{name}`, only `value`: the value of a literal, \
                 and `parts` and `values` of a string"
                ),
            ));
        }
        match self {
            Self::Arg {
                value, text, asked, ..
            } => {
                let found = match (name, text) {
                    ("value", _) => value.as_ref().map(Value::fresh),
                    ("parts", Some(text)) => Some(Value::array(text.parts.clone())),
                    (_, Some(text)) => Some(Value::array(text.values.clone())),
                    (_, None) => None,
                };
                found.ok_or_else(|| {
                    let needs = if name == "value" {
                        Asked::Literal
                    } else {
                        Asked::Text
                    };
                    asked.set(needs);
                    Fault::new(ErrorKind::Call, "another argument is needed here")
                })
            }
            Self::Block => Err(Fault::new(
                ErrorKind::Type,
                "a block has no value, insert it with `$` in `quote`",
            )),
            Self::Quote { .. } => Err(Fault::new(
                ErrorKind::Type,
                "a `quote` has no value, insert it with `$`",
            )),
        }
    }
}

impl Value {
    /// A copy with its own arrays: a macro can change what it got.
    fn fresh(&self) -> Self {
        match self.items() {
            Some(items) => Self::array(items.iter().map(Self::fresh).collect()),
            None => self.clone(),
        }
    }
}
