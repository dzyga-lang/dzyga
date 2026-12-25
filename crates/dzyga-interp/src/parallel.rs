//! `parallel_map`. Values of the interpreter cannot go to another thread, so for now the calls of
//! the block go one after another. But each of them already sees only its own copies.

use std::rc::Rc;

use dzyga_ir::parallel::{self, LIMIT, NEEDS_LIMIT, PARALLEL_MAP, Suspect};
use dzyga_ir::{FuncId, OuterVar, Program};
use dzyga_runtime::error_kind::ErrorKind;

use crate::actors::{self, State};
use crate::fault::Fault;
use crate::run::{MethodCall, needs_block};
use crate::value::{Lambda, Object, Value};

/// What one call of the block has instead of what is around it.
pub struct Isolated {
    /// The variables around the block, as the block itself counts the levels.
    seen: Vec<(OuterVar, Value)>,
    /// The actor whose method has called `parallel_map`, and what it was doing.
    actor: Option<(Rc<Object>, State)>,
}

impl Isolated {
    /// Replaces `given`, the arguments and the cells of a lambda, with copies. What is the same
    /// value for the block stays the same value.
    pub fn new(
        program: &Program,
        func: FuncId,
        given: &mut [Value],
        seen: Vec<(OuterVar, Value)>,
        actor: Option<Rc<Object>>,
    ) -> Result<Self, Fault> {
        let (vars, values): (Vec<_>, Vec<_>) = seen.into_iter().unzip();
        let all = given.iter().cloned().chain(values).collect();
        let mut copies = actors::copy_with(all, |lambda| check_lambda(program, lambda))?;
        let values = copies.split_off(given.len());
        for (place, copy) in given.iter_mut().zip(copies) {
            *place = copy;
        }
        let seen: Vec<_> = vars.into_iter().zip(values).collect();
        for fault in parallel::faults(program, func, None) {
            if let Some((var, suspect)) = fault.only_if
                && let Some((_, value)) = seen.iter().find(|(known, _)| *known == var)
                && is_changed(value, suspect)
            {
                return Err(Fault::new(ErrorKind::Call, fault.message));
            }
        }
        // Until the block ends, the actor takes no messages.
        let actor = actor.and_then(|actor| {
            let before = actor.state()?;
            actor.set_state(State::Waiting);
            Some((actor, before))
        });
        Ok(Self { seen, actor })
    }

    pub fn get(&self, from: OuterVar) -> &Value {
        let mut seen = self.seen.iter();
        let found = seen.find(|(known, _)| *known == from);
        &found.expect("`reads` has found all of them").1
    }
}

impl Drop for Isolated {
    fn drop(&mut self) {
        if let Some((actor, before)) = &self.actor
            && actor.state() == Some(State::Waiting)
        {
            actor.set_state(*before);
        }
    }
}

fn is_changed(value: &Value, suspect: Suspect) -> bool {
    match (value.inner(), suspect) {
        (Value::Cell(cell), _) => is_changed(&cell.get(), suspect),
        (value, Suspect::NotNumber) => !matches!(value, Value::Int(_)),
        (value, Suspect::Struct) => matches!(value, Value::Struct(_)),
    }
}

/// The first thing this code cannot do.
fn check_code(program: &Program, func: FuncId) -> Result<(), Fault> {
    let mut faults = parallel::faults(program, func, None).into_iter();
    match faults.find(|fault| fault.only_if.is_none()) {
        Some(fault) => Err(Fault::new(ErrorKind::Call, fault.message)),
        None => Ok(()),
    }
}

fn check_lambda(program: &Program, lambda: &Lambda) -> Result<(), Fault> {
    check_code(program, lambda.func)
}

/// The arguments and the block. In an ordinary file only `&f` and `&block` can be wrong here.
pub fn check_call(program: &Program, call: &MethodCall) -> Result<(), Fault> {
    let Some(block) = &call.block else {
        return Err(Fault::new(ErrorKind::Call, needs_block(PARALLEL_MAP)));
    };
    let limit = match (&call.args[..], &call.written.labels[..]) {
        ([limit], [label]) if **label == *LIMIT => limit.inner(),
        _ => return Err(Fault::new(ErrorKind::Call, NEEDS_LIMIT)),
    };
    match limit {
        Value::Int(limit) if *limit < 1 => {
            return Err(Fault::new(
                ErrorKind::Call,
                format!("`parallel_map(limit: {limit})`: the limit must be at least 1"),
            ));
        }
        Value::Int(_) => {}
        other => {
            let ty = other.type_name();
            return Err(Fault::new(
                ErrorKind::Type,
                format!("`limit` of `parallel_map` must be `Int`, not `{ty}`"),
            ));
        }
    }
    if let Value::Range(range) = call.receiver.inner() {
        range.check_end(PARALLEL_MAP)?;
    }
    check_code(program, block.func())
}
