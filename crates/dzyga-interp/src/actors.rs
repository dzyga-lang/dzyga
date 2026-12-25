//! Messages to actors. While the one who calls always waits for the answer, a message is a service
//! call on the same stack: under it is the code that waits, above it is the method of the actor.
//! Only copies of data go through it in both directions.

use std::collections::HashMap;
use std::rc::Rc;

use dzyga_ir::{FuncId, Program};
use dzyga_syntax::Error;

use crate::renew;
use crate::run::Exit;
use crate::table::Table;
use crate::timeouts::Limit;
use crate::value::{Lambda, Object, Raised, Value};

const NO_LAMBDA: &str =
    "not supported yet: a lambda in a message to an actor, in its answer or in a shared table";

const NO_FUTURE: &str = "not supported yet: `Future` in a message to an actor, in its answer, in a \
                         shared table or in the block of `parallel_map`";

/// What an actor is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    /// Its code is running now.
    Running,
    /// Its code waits for an answer of another actor.
    Waiting,
    /// It has not answered in time, and nobody waits for it now. See `Parked`.
    Parked,
    /// It has fallen and has not started again.
    Down,
}

/// A message that is being processed, or the start of an actor.
pub struct Serving {
    actor: Rc<Object>,
    /// The actor whose code has sent the message.
    sender: Option<Rc<Object>>,
    /// What the sender was doing: while blocks of its `parallel_map` run, it waits anyway.
    before: State,
    is_over: bool,
    /// How long the sender waits. `None` if it is not right under this call or this is `spawn`.
    pub limit: Option<Limit>,
    /// The arguments do not fit, so the code of the actor has not started.
    pub is_refused: bool,
    /// This is `spawn`.
    pub is_new: bool,
    /// The message is from a timer or from `Events`: an error in its code goes to nobody.
    pub is_hook: bool,
    /// The message is from a timer of the actor itself, `idle_stop` does not count it.
    pub is_timer: bool,
    /// The actor has fallen while it was processing it.
    pub has_fallen: bool,
}

impl Serving {
    pub fn new(actor: Rc<Object>, sender: Option<Rc<Object>>, is_new: bool) -> Self {
        actor.set_state(State::Running);
        let mut serving = Self {
            actor,
            sender: None,
            before: State::Running,
            is_over: false,
            limit: None,
            is_refused: false,
            is_new,
            is_hook: false,
            is_timer: false,
            has_fallen: false,
        };
        serving.attach(sender);
        serving
    }

    pub fn actor(&self) -> &Rc<Object> {
        &self.actor
    }

    fn end(&mut self, state: State) {
        self.is_over = true;
        self.actor.set_state(state);
        self.detach();
    }

    /// The sender does not wait for this message any more.
    pub fn detach(&mut self) {
        if let Some(sender) = self.sender.take()
            && sender.state() == Some(State::Waiting)
        {
            sender.set_state(self.before);
        }
    }

    /// This actor waits for the message now.
    pub fn attach(&mut self, sender: Option<Rc<Object>>) {
        if let Some(sender) = &sender {
            self.before = sender.state().unwrap_or(State::Running);
            sender.set_state(State::Waiting);
        }
        self.sender = sender;
    }

    /// The method has given this result.
    pub fn answer(&mut self, result: Value) -> Result<Value, String> {
        self.end(State::Idle);
        copy(&result)
    }

    /// The method has ended with this exit. Gives what the sender gets.
    pub fn catch(&mut self, exit: Exit) -> Exit {
        if self.is_over {
            return exit;
        }
        self.has_fallen = matches!(exit, Exit::Panic(..)) && !self.is_refused;
        self.end(if self.has_fallen {
            State::Down
        } else {
            State::Idle
        });
        if matches!(exit, Exit::Quit { .. })
            && let Some(actor) = self.actor.actor()
        {
            actor.is_cut.set(true);
        }
        if self.is_new && !self.has_fallen {
            // Nobody will get it from `spawn`.
            self.actor.stop_actor();
        }
        match exit {
            Exit::Raise(error, fall) => match copy(&error) {
                Ok(error) => Exit::Raise(error, fall),
                Err(reason) => {
                    let Value::Error(error) = error else {
                        unreachable!("only an error is raised: `Raised` has already checked");
                    };
                    let error = Error {
                        span: error.place.expect("`raise` has recorded the place"),
                        message: format!("panic: {reason}"),
                    };
                    Exit::Panic(error, fall)
                }
            },
            exit => exit,
        }
    }
}

/// The interpreter can stop in the middle of a message, and its values can live longer.
impl Drop for Serving {
    fn drop(&mut self) {
        if !self.is_over {
            self.end(State::Down);
        }
    }
}

/// Why an actor does not take a message.
pub enum Closed {
    /// It waits for this very call.
    Busy(String),
    /// It is down or has stopped.
    Down(Rc<Object>, String),
}

/// The actor that this call is for, if it is a method of an actor and not its own code calls it.
/// `args` are `self` and the arguments. An error if it will never answer.
pub fn receiver(
    program: &Program,
    func: FuncId,
    args: &[Value],
) -> Result<Option<Rc<Object>>, Closed> {
    let Some(Value::Object(object)) = args.first() else {
        return Ok(None);
    };
    let Some(state) = object.state() else {
        return Ok(None);
    };
    let first = program.functions[func].vars.first();
    if first.is_none_or(|var| var.name.as_deref() != Some("self")) {
        return Ok(None);
    }
    match state {
        State::Running => Ok(None),
        State::Idle | State::Parked if !object.is_stopped() => Ok(Some(object.clone())),
        State::Waiting => Err(Closed::Busy(busy(program, object))),
        State::Down | State::Idle | State::Parked => {
            let title = program.classes[object.class].title();
            let message = format!("{title} is down: it has stopped with a `panic`");
            Err(Closed::Down(object.clone(), message))
        }
    }
}

/// The text about an actor that can take nothing while this call waits.
pub fn busy(program: &Program, actor: &Object) -> String {
    format!(
        "{} is busy: it waits for the answer to this very call, so it will never take the message",
        program.classes[actor.class].title()
    )
}

/// What gets to another actor instead of this value.
pub fn copy(value: &Value) -> Result<Value, String> {
    let mut copies = copy_all(vec![value.clone()])?;
    Ok(copies.pop().expect("there is a copy of each value"))
}

enum Task {
    Copy(Value),
    /// The copies of so many parts of this value are ready.
    Join(Value, usize),
}

/// Copies of the values with everything inside. What was shared between them stays shared. We go
/// without recursion: data can be of any depth.
pub fn copy_all(values: Vec<Value>) -> Result<Vec<Value>, String> {
    copy_with(values, |_| Err(NO_LAMBDA.into()))
}

/// The same, and `check` tells whether a lambda can be copied together with what it sees.
pub fn copy_with(
    values: Vec<Value>,
    check: impl Fn(&Lambda) -> Result<(), String>,
) -> Result<Vec<Value>, String> {
    let mut known: HashMap<*const (), Value> = HashMap::new();
    let mut ready: Vec<Value> = Vec::with_capacity(values.len());
    let mut tasks: Vec<Task> = values.into_iter().rev().map(Task::Copy).collect();
    while let Some(task) = tasks.pop() {
        let value = match task {
            Task::Copy(value) => value,
            Task::Join(value, count) => {
                let parts = ready.split_off(ready.len() - count);
                if let Some(copy) = join(&value, parts, ready.last()) {
                    known.extend(place(&value).map(|place| (place, copy.clone())));
                    ready.push(copy);
                }
                continue;
            }
        };
        if let Some(copy) = place(&value).and_then(|place| known.get(&place)) {
            ready.push(copy.clone());
            continue;
        }
        let parts = match &value {
            Value::Nil
            | Value::Bool(_)
            | Value::Int(_)
            | Value::Float(_)
            | Value::Symbol(_)
            | Value::Str(_)
            | Value::Range(_) => {
                ready.push(value);
                continue;
            }
            Value::Object(object) if object.is_config => {
                ready.push(value);
                continue;
            }
            Value::Object(object) if object.state().is_some() => {
                ready.push(value);
                continue;
            }
            Value::Place(_) => {
                tasks.push(Task::Copy(value.inner().clone()));
                continue;
            }
            Value::Future(_) | Value::Post(_) => return Err(NO_FUTURE.into()),
            Value::Lambda(lambda) => {
                check(lambda)?;
                lambda.cells.clone()
            }
            // They never change.
            Value::Code(_) | Value::Type(_) => {
                ready.push(value);
                continue;
            }
            Value::Array(array) => array.items.borrow().clone(),
            Value::Hash(table) | Value::Set(table) => {
                let entries = table.entries().into_iter();
                entries.flat_map(|(_, key, value)| [key, value]).collect()
            }
            Value::Object(object) | Value::Struct(object) => object.parts(),
            Value::Error(error) => error.object.parts(),
            Value::Variant(variant) => variant.data.clone(),
            Value::Tuple(tuple) => tuple.parts.clone(),
            Value::Cell(cell) => vec![cell.get()],
        };
        // What can be changed can also be inside itself, so its copy is known before the parts.
        if let Some(copy) = empty(&value) {
            known.extend(place(&value).map(|place| (place, copy.clone())));
            ready.push(copy);
        }
        tasks.push(Task::Join(value, parts.len()));
        tasks.extend(parts.into_iter().rev().map(Task::Copy));
    }
    Ok(ready)
}

/// What tells that it is the same value. A struct has none: it is in one place only.
fn place(value: &Value) -> Option<*const ()> {
    Some(match value {
        Value::Array(array) => Rc::as_ptr(array).cast(),
        Value::Hash(table) | Value::Set(table) => Rc::as_ptr(table).cast(),
        Value::Object(object) => Rc::as_ptr(object).cast(),
        Value::Error(error) => Rc::as_ptr(error).cast(),
        Value::Variant(variant) => Rc::as_ptr(variant).cast(),
        Value::Tuple(tuple) => Rc::as_ptr(tuple).cast(),
        Value::Cell(cell) => Rc::as_ptr(cell).cast(),
        Value::Lambda(lambda) => Rc::as_ptr(lambda).cast(),
        _ => return None,
    })
}

/// The copy without its parts. `None` if it is made at once.
fn empty(value: &Value) -> Option<Value> {
    Some(match value {
        Value::Array(array) => {
            let copy = Value::array(Vec::new());
            if let Value::Array(copy) = &copy {
                copy.ty.set(array.ty.get());
            }
            copy
        }
        Value::Hash(table) | Value::Set(table) => {
            let copy = Table::new(table.kind);
            copy.ty.set(table.ty.get());
            copy.value()
        }
        Value::Object(object) => Value::Object(renew::note(object.without_parts())),
        Value::Struct(object) => Value::Struct(renew::note(object.without_parts())),
        Value::Cell(_) => Value::cell(Value::Nil),
        _ => return None,
    })
}

/// Puts the parts into the copy that is already there, or gives a new copy.
fn join(value: &Value, parts: Vec<Value>, copy: Option<&Value>) -> Option<Value> {
    match (value, copy) {
        (Value::Tuple(_), _) => return Some(Value::tuple(parts)),
        (Value::Lambda(lambda), _) => {
            return Some(Value::Lambda(Rc::new(Lambda {
                func: lambda.func,
                cells: parts,
                env: lambda.env.clone(),
            })));
        }
        (Value::Variant(variant), _) => return Some(variant.with_data(parts)),
        (Value::Error(error), _) => {
            let object = error.object.without_parts();
            object.fill(&error.object, parts);
            return Some(Raised::value(renew::note(object), error.place));
        }
        (Value::Array(_), Some(Value::Array(copy))) => *copy.items.borrow_mut() = parts,
        (Value::Hash(table) | Value::Set(table), Some(Value::Hash(copy) | Value::Set(copy))) => {
            let mut parts = parts.into_iter();
            for (hash, ..) in table.entries() {
                let mut next = || parts.next().expect("each entry is a key and a value");
                let key = next();
                copy.add(hash, key, next());
            }
        }
        (
            Value::Object(object) | Value::Struct(object),
            Some(Value::Object(copy) | Value::Struct(copy)),
        ) => copy.fill(object, parts),
        (Value::Cell(_), Some(Value::Cell(copy))) => {
            parts.into_iter().for_each(|part| copy.set(part));
        }
        _ => unreachable!("`empty` has put a copy of the same kind here"),
    }
    None
}
