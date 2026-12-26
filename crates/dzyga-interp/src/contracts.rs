//! `invariant` and what a broken contract says. After everything that is done to an object from
//! outside there is a service call under it on the stack: it waits for the end of the method,
//! checks the object and gives the result further.

use std::collections::HashSet;
use std::rc::Rc;

use dzyga_ir::{ContractKind, FuncId, Program, contracts};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_syntax::{Sources, Span};

use crate::fault::Fault;
use crate::run::{Exit, Frame, panic};
use crate::steps::Steps;
use crate::value::{Object, Value};

/// Waits for the method of the object, then checks `invariant`.
pub struct Guard {
    /// An object or a struct of one value.
    object: Value,
    /// `None` after `new` and after a change of a field.
    method: Option<FuncId>,
    /// How many of the functions with `invariant` lines have been called.
    checked: usize,
    /// How the method has ended. `None` while it is running.
    outcome: Option<Outcome>,
    is_over: bool,
}

/// What the caller will get if the object is fine.
pub enum Outcome {
    Value(Value),
    /// An error or `break`.
    Exit(Exit),
}

/// What the service call does next.
pub enum Next {
    /// Calls this function with the object.
    Check(FuncId, Value),
    Give(Outcome),
}

impl Guard {
    fn new(object: Value, method: Option<FuncId>, outcome: Option<Outcome>) -> Self {
        object.as_object().set_open(true);
        Self {
            object,
            method,
            checked: 0,
            outcome,
            is_over: false,
        }
    }

    /// For a message to an actor.
    pub fn of_message(program: &Program, actor: &Rc<Object>, func: FuncId) -> Option<Self> {
        has_invariants(program, actor)
            .then(|| Self::new(Value::Object(actor.clone()), Some(func), None))
    }

    /// For a call of a method from outside. `args` are `self` and the arguments.
    pub fn of_call(program: &Program, func: FuncId, args: &[Value]) -> Option<Self> {
        let Some(own @ Value::Object(object)) = args.first() else {
            return None;
        };
        if !has_invariants(program, object) || object.is_open() || object.state().is_some() {
            return None;
        }
        let mut methods = program.classes[object.class].methods.iter();
        let method = methods.find(|method| method.func == func)?;
        let mut guard = Self::new(own.clone(), Some(func), None);
        if method.private {
            // Only another object of the class can call it, and it knows what it does.
            guard.checked = usize::MAX;
        }
        Some(guard)
    }

    /// For `new`, which has just finished, `value` is the object.
    pub fn of_new(program: &Program, value: &Value) -> Option<Self> {
        let Value::Object(object) = value else {
            return None;
        };
        let outcome = Outcome::Value(value.clone());
        has_invariants(program, object).then(|| Self::new(value.clone(), None, Some(outcome)))
    }

    /// For a struct of one value that is made without `new`.
    pub fn of_wrapper(program: &Program, value: &Value) -> Option<Self> {
        let Value::Struct(object) = value.inner() else {
            return None;
        };
        let value = value.inner().clone();
        let outcome = Outcome::Value(value.clone());
        has_invariants(program, object).then(|| Self::new(value, None, Some(outcome)))
    }

    /// For a change of a field from outside, `value` is the result of the assignment.
    pub fn of_write(program: &Program, target: &Value, value: &Value) -> Option<Self> {
        let own @ Value::Object(object) = target.inner() else {
            return None;
        };
        let is_checked =
            has_invariants(program, object) && !object.is_open() && object.state().is_none();
        let outcome = Outcome::Value(value.clone());
        is_checked.then(|| Self::new(own.clone(), None, Some(outcome)))
    }

    /// Whether the method has not started or is running now.
    pub fn is_waiting(&self) -> bool {
        self.outcome.is_none()
    }

    /// Whether an exit waits for the checks.
    pub fn holds_exit(&self) -> bool {
        matches!(self.outcome, Some(Outcome::Exit(_)))
    }

    /// `result` is what the method has given.
    pub fn next(&mut self, program: &Program, result: Value) -> Next {
        let outcome = self.outcome.take().unwrap_or(Outcome::Value(result));
        let checks = &program.classes[self.object.as_object().class].invariants;
        if let Some(func) = checks.get(self.checked) {
            self.checked += 1;
            self.outcome = Some(outcome);
            return Next::Check(*func, self.object.clone());
        }
        self.end();
        Next::Give(outcome)
    }

    /// `None` if the exit has to wait for the checks.
    pub fn catch(&mut self, mut exit: Exit) -> Option<Exit> {
        let waits = matches!(exit, Exit::Raise(..) | Exit::Result { .. });
        if waits && !self.is_over && self.outcome.is_none() {
            self.outcome = Some(Outcome::Exit(exit));
            return None;
        }
        self.end();
        // The check has replaced the exit that was waiting.
        if let Some(Outcome::Exit(old)) = &mut self.outcome {
            exit.add_fall(old.take_fall());
        }
        Some(exit)
    }

    fn end(&mut self) {
        if !std::mem::replace(&mut self.is_over, true) {
            self.object.as_object().set_open(false);
        }
    }
}

/// The interpreter can stop in the middle of a call, and its values can live longer.
impl Drop for Guard {
    fn drop(&mut self) {
        self.end();
    }
}

fn has_invariants(program: &Program, object: &Object) -> bool {
    !program.classes[object.class].invariants.is_empty()
}

/// Whether the method itself is to blame for this broken contract, and not the one who called it.
pub fn is_of_method(frames: &[Frame], kind: ContractKind) -> bool {
    let guard = || frames.iter().rev().nth(1).and_then(Frame::guard);
    match kind {
        ContractKind::Requires => false,
        ContractKind::Ensures => true,
        ContractKind::Invariant => guard().is_some_and(|guard| guard.method.is_some()),
    }
}

/// The contract at `span` is broken, its function is on the top. The place is the one who is to
/// blame.
#[cold]
pub fn broken(
    program: &Program,
    frames: &[Frame],
    kind: ContractKind,
    span: Span,
    sources: &Sources,
) -> Exit {
    let (top, below) = frames.split_last().expect("the check is running now");
    let here = |kind, text: String| Exit::panic(Fault::new(kind, text).at(span));
    if kind != ContractKind::Invariant {
        let message = contracts::broken(program, top.func(), span, sources);
        return match kind {
            ContractKind::Requires => {
                panic(program, below, Fault::new(ErrorKind::Requires, message))
            }
            _ => here(ErrorKind::Ensures, message),
        };
    }
    let own = contracts::shown_name(program, top.func());
    let text = contracts::written(span, sources);
    let class = own.strip_suffix(".invariant").unwrap_or(&own);
    let guard = below.last().and_then(Frame::guard);
    match guard.and_then(|guard| guard.method) {
        Some(method) => {
            let method = if program.functions[method].lambda.is_some() {
                format!("{class}.after")
            } else {
                contracts::shown_name(program, method)
            };
            let text = format!("contract of `{class}` is broken after `{method}`: {text}");
            here(ErrorKind::Invariant, text)
        }
        None => {
            let message = contracts::broken_invariant(program, top.func(), span, sources);
            panic(program, below, Fault::new(ErrorKind::Invariant, message))
        }
    }
}

/// The value for `old(...)`.
pub fn old(value: &Value) -> Result<Value, Fault> {
    if let Some(what) = changeable(value) {
        return Err(Fault::new(
            ErrorKind::Type,
            format!(
                "`old` cannot keep `{what}`: the method can change it. Take a value from it, for \
             example `old(items.size)`"
            ),
        ));
    }
    value.copy()
}

/// The type of what can be changed in this value.
fn changeable(value: &Value) -> Option<String> {
    let mut values = vec![value.clone()];
    let mut seen: HashSet<*const ()> = HashSet::new();
    while let Some(value) = values.pop() {
        match value.inner() {
            other @ (Value::Object(_)
            | Value::Array(_)
            | Value::Hash(_)
            | Value::Set(_)
            | Value::Lambda(_)) => return Some(other.type_name().to_string()),
            Value::Variant(variant) if seen.insert(Rc::as_ptr(variant).cast()) => {
                values.extend(variant.data.iter().cloned());
            }
            Value::Tuple(tuple) if seen.insert(Rc::as_ptr(tuple).cast()) => {
                values.extend(tuple.parts.iter().cloned());
            }
            Value::Error(error) if seen.insert(Rc::as_ptr(&error.object).cast()) => {
                values.extend(error.object.values());
            }
            Value::Struct(object) => values.extend(object.values()),
            _ => {}
        }
    }
    None
}

impl Frame {
    /// The service call that checks `invariant`, if this is it.
    pub fn guard(&self) -> Option<&Guard> {
        match self.as_steps() {
            Some(Steps::Guard(guard)) => Some(guard),
            _ => None,
        }
    }

    pub fn guarded_by(guard: Guard) -> Self {
        Self::steps(Steps::Guard(guard))
    }
}
