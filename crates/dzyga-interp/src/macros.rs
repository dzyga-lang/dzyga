//! Runs the body of a macro.

use std::io::Write;

use dzyga_ir::{FuncId, Program};
use dzyga_syntax::Sources;

use crate::input::Input;
use crate::output::Output;
use crate::run::{Stop, execute, no_constants};
use crate::value::{Code, Value};

/// What a macro needs from outside.
pub struct MacroEnv<'a> {
    /// `dbg` uses them to name the place and the expression.
    pub sources: &'a Sources,
    /// The error stream for `dbg`.
    pub errors: &'a mut dyn Write,
}

/// Runs the macro with these arguments and gives its result.
pub fn run_macro(
    program: &Program,
    func: FuncId,
    args: Vec<Value>,
    env: MacroEnv,
) -> Result<Value, Stop> {
    let mut constants = no_constants(program, Vec::new());
    // A macro has neither input nor output, only `dbg`.
    let mut nothing = std::io::empty();
    let mut input = Input::new(&mut nothing);
    let mut output = Output {
        out: &mut std::io::sink(),
        errors: env.errors,
        sources: env.sources,
    };
    execute(program, func, args, &mut constants, &mut input, &mut output)
}

impl Code {
    /// `name.value` and other methods of a piece of code.
    pub fn method(&self, name: &str, args: usize) -> Result<Value, String> {
        if name != "value" || args > 0 {
            return Err(format!(
                "a piece of code has no method `{name}`, only `value`: the value of a literal"
            ));
        }
        match self {
            Self::Arg {
                value: Some(value), ..
            } => Ok(value.fresh()),
            Self::Arg { is_asked, .. } => {
                is_asked.set(true);
                Err("a literal is needed here".into())
            }
            Self::Block => Err("a block has no `value`, insert it with `$` in `quote`".into()),
            Self::Quote { .. } => Err("a `quote` has no `value`, insert it with `$`".into()),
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
