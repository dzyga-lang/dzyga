//! Looking up a key in `Hash` and `Set` and everything done with what was found. The key's own
//! `hash` and `==` are program code, so a service call calls them one by one.

use std::rc::Rc;

use dzyga_ir::Program;
use dzyga_runtime::error_kind::ErrorKind;

use crate::actors;
use crate::boundary;
use crate::equal::same_key;
use crate::fault::Fault;
use crate::hash::hash;
use crate::run::{Called, Frame, Step, read};
use crate::steps::Steps;
use crate::table::{EntryId, Kind, Searching, Table};
use crate::value::{Lock, Value};

/// What to do when the key is found or is not there.
pub enum Action {
    /// `ages[key]`. Then a place or a copy is needed, as for any read.
    Get {
        place: bool,
        lock: Option<Lock>,
    },
    /// `key?` and `include?`
    Has,
    /// A tuple of one value, or `nil` if there is no key. This way `==` sees whether the key is
    /// there.
    Find,
    /// Writes these pairs starting from the last one and returns `result`.
    Put {
        value: Value,
        rest: Vec<(Value, Value)>,
        result: Value,
    },
    Delete,
    /// Calls the block with a copy of the old value and writes what it gives.
    Update,
}

pub struct Keys {
    table: Rc<Table>,
    key: Value,
    action: Action,
    state: State,
    /// Present while the key is being looked up.
    searching: Option<Searching>,
    /// The call that was reached before this service call was needed.
    first: Option<Box<Frame>>,
}

enum State {
    Start,
    /// Waiting for the `hash` of the key.
    Hash,
    /// Comparing with the keys that have the same `hash`.
    Among {
        hash: i64,
        /// In reverse order.
        rest: Vec<(EntryId, Value)>,
        /// The entry whose key is being compared now.
        waits: Option<EntryId>,
    },
    /// The block of `update` is running. Nobody can change the table now, so the entry stays where
    /// it was found.
    Block {
        hash: i64,
        found: Option<EntryId>,
    },
}

/// Does `action` with this key. Right away if there are no own `hash` and `==`.
pub fn start(
    program: &Program,
    table: &Rc<Table>,
    key: Value,
    action: Action,
) -> Result<Called, Fault> {
    let mut keys = Keys {
        table: table.clone(),
        key,
        action,
        state: State::Start,
        searching: None,
        first: None,
    };
    Ok(match keys.next(program, Value::Nil)? {
        Step::Done(value) => Called::Value(value),
        Step::Call(frame) => {
            keys.first = Some(frame);
            Called::Frame(Box::new(Frame::steps(Steps::Keys(keys))))
        }
        Step::Last(_) | Step::Fail(_) | Step::Block(_) => {
            unreachable!("a lookup calls nobody instead of itself")
        }
    })
}

/// Puts the value into the entry that the lookup has found, or makes a new one.
#[inline(always)]
fn write(
    table: &Table,
    key: &mut Value,
    (hash, found): (i64, Option<EntryId>),
    value: Value,
) -> Result<(), Fault> {
    if let Some(id) = found {
        // Drop the old value when the table is already free.
        drop(table.replace(hash, id, value));
        return Ok(());
    }
    let what = match table.kind {
        Kind::Hash | Kind::Table => "a new key",
        Kind::Set => "`<<`",
    };
    check_size(table, what)?;
    table.add(hash, std::mem::replace(key, Value::Nil), value);
    Ok(())
}

/// `Hits.update(key) { |old| ... }`: the frame of this service call has the block.
pub fn update(program: &Program, table: &Rc<Table>, key: Value) -> Result<Keys, Fault> {
    if program.has_boundary {
        boundary::check_key(program, &table.clone().value(), &key)?;
    }
    Ok(Keys {
        table: table.clone(),
        key,
        action: Action::Update,
        state: State::Start,
        searching: None,
        first: None,
    })
}

/// The value under this key if the lookup needs no program code. The outer `None` if it does,
/// the inner `None` if there is no key.
pub fn find_now(
    program: &Program,
    table: &Table,
    key: &Value,
) -> Result<Option<Option<Value>>, Fault> {
    let Called::Value(Value::Int(hash)) = hash(program, key)? else {
        return Ok(None);
    };
    for (id, other) in table.candidates(hash) {
        match same_key(program, key, &other)? {
            Called::Value(same) if same.truth() => return Ok(Some(Some(table.get(hash, id)))),
            Called::Value(_) => {}
            Called::Frame(_) => return Ok(None),
        }
    }
    Ok(Some(None))
}

/// A new collection of these pairs. `Set` has `nil` instead of values.
pub fn build(
    program: &Program,
    kind: Kind,
    mut pairs: Vec<(Value, Value)>,
) -> Result<Called, Fault> {
    let table = Table::new(kind);
    let result = table.clone().value();
    pairs.reverse();
    let Some((key, value)) = pairs.pop() else {
        return Ok(Called::Value(result));
    };
    let rest = pairs;
    let action = Action::Put {
        value,
        rest,
        result,
    };
    start(program, &table, key, action)
}

/// A method that needs a key. `None` if the collection has no such method.
pub fn method(kind: Kind, name: &str) -> Option<Action> {
    match (kind, name) {
        (Kind::Hash | Kind::Table, "key?") | (Kind::Set, "include?") => Some(Action::Has),
        (_, "delete") => Some(Action::Delete),
        _ => None,
    }
}

impl Keys {
    /// Whether the block of `update` is running.
    pub fn is_updating(&self) -> bool {
        matches!(self.state, State::Block { .. })
    }

    /// `result` is the result of the previous call.
    pub fn next(&mut self, program: &Program, mut result: Value) -> Result<Step, Fault> {
        if let Some(first) = self.first.take() {
            return Ok(Step::Call(first));
        }
        loop {
            match &mut self.state {
                State::Start => {
                    self.searching = Some(Searching::new(&self.table));
                    let called = hash(program, &self.key)?;
                    check_type(program, &self.table, &self.key)?;
                    self.state = State::Hash;
                    match called {
                        Called::Value(value) => result = value,
                        Called::Frame(frame) => return Ok(Step::Call(frame)),
                    }
                }
                State::Hash => {
                    let Value::Int(hash) = result else {
                        unreachable!("`hash` is always `Int`: this is checked");
                    };
                    let mut rest = self.table.candidates(hash);
                    rest.reverse();
                    let waits = None;
                    self.state = State::Among { hash, rest, waits };
                }
                State::Among { hash, rest, waits } => {
                    let hash = *hash;
                    let mut found = waits.take().filter(|_| result.truth());
                    while found.is_none()
                        && let Some((id, other)) = rest.pop()
                    {
                        match same_key(program, &self.key, &other)? {
                            Called::Value(same) => found = same.truth().then_some(id),
                            Called::Frame(frame) => {
                                *waits = Some(id);
                                return Ok(Step::Call(frame));
                            }
                        }
                    }
                    self.searching = None;
                    if let Action::Update = self.action {
                        return self.ask_block(hash, found);
                    }
                    if let Some(done) = self.finish(hash, found)? {
                        return Ok(Step::Done(done));
                    }
                    self.state = State::Start;
                }
                State::Block { hash, found } => {
                    let place = (*hash, *found);
                    return self.save(program, place, result);
                }
            }
        }
    }

    /// Most lookups are not for `update`, so its code is apart.
    #[cold]
    fn ask_block(&mut self, hash: i64, found: Option<EntryId>) -> Result<Step, Fault> {
        let old = match found {
            Some(id) => actors::copy(&self.table.get(hash, id))?,
            None => Value::Nil,
        };
        self.state = State::Block { hash, found };
        Ok(Step::Block(Box::new(old)))
    }

    /// Writes what the block of `update` has given.
    #[cold]
    fn save(
        &mut self,
        program: &Program,
        place: (i64, Option<EntryId>),
        new: Value,
    ) -> Result<Step, Fault> {
        if program.has_boundary {
            let table = self.table.clone().value();
            boundary::check_write(program, &table, Some(&self.key), &new)?;
        }
        write(&self.table, &mut self.key, place, actors::copy(&new)?)?;
        Ok(Step::Done(new))
    }

    /// `None` if the next key must be looked up.
    fn finish(&mut self, hash: i64, found: Option<EntryId>) -> Result<Option<Value>, Fault> {
        let table = &self.table;
        let value = match &mut self.action {
            Action::Get { place, lock } => match found {
                Some(id) => read(table.get(hash, id), *place, lock.take())?,
                None => Value::Nil,
            },
            Action::Has => Value::Bool(found.is_some()),
            Action::Find => found.map_or(Value::Nil, |id| Value::tuple(vec![table.get(hash, id)])),
            Action::Put {
                value: next,
                rest,
                result,
            } => {
                let value = std::mem::replace(next, Value::Nil);
                write(table, &mut self.key, (hash, found), value)?;
                if let Some(pair) = rest.pop() {
                    (self.key, *next) = pair;
                    return Ok(None);
                }
                std::mem::replace(result, Value::Nil)
            }
            Action::Update => unreachable!("`next` calls its block"),
            Action::Delete => {
                let removed = match found {
                    Some(id) => {
                        check_size(table, "`delete`")?;
                        Some(table.remove(hash, id).1)
                    }
                    None => None,
                };
                match table.kind {
                    Kind::Hash | Kind::Table => removed.unwrap_or(Value::Nil),
                    Kind::Set => Value::Bool(removed.is_some()),
                }
            }
        };
        Ok(Some(value))
    }
}

/// Whether the size can be changed now. `what` is what changes it.
fn check_size(table: &Table, what: &str) -> Result<(), Fault> {
    match table.busy() {
        None => Ok(()),
        Some(reason) => {
            let kind = table.kind.name();
            Err(Fault::new(
                ErrorKind::ChangedWhileRead,
                format!("{what} changes the size of `{kind}`, but {reason}"),
            ))
        }
    }
}

/// Whether the key can be compared with those already there. We check against the first one that
/// is not `nil`.
pub fn check_type(program: &Program, table: &Table, key: &Value) -> Result<(), Fault> {
    match table.sample() {
        Some(sample) => same_type(program, table.kind, &sample, key, false),
        None => Ok(()),
    }
}

/// `inside` is whether this is a part of a tuple.
pub fn same_type(
    program: &Program,
    kind: Kind,
    sample: &Value,
    key: &Value,
    inside: bool,
) -> Result<(), Fault> {
    let same = match (sample.inner(), key.inner()) {
        (Value::Nil, _) | (_, Value::Nil) => true,
        (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_))
        | (Value::Bool(_), Value::Bool(_))
        | (Value::Str(_), Value::Str(_))
        | (Value::Symbol(_), Value::Symbol(_))
        | (Value::Range(_), Value::Range(_)) => true,
        (Value::Variant(a), Value::Variant(b)) => a.of == b.of,
        (Value::Variant(variant), Value::Symbol(name))
        | (Value::Symbol(name), Value::Variant(variant)) => {
            program.enums[variant.of]
                .compared(name)
                .map_err(Fault::of(ErrorKind::Type))?;
            true
        }
        (Value::Object(a) | Value::Struct(a), Value::Object(b) | Value::Struct(b)) => {
            program.related(a.class, b.class)
        }
        // Different errors have the common type `Error`.
        (Value::Error(_), Value::Error(_)) => true,
        (Value::Tuple(a), Value::Tuple(b)) => {
            let (a, b) = (&a.parts, &b.parts);
            if a.len() != b.len() {
                let (kind, a, b) = (kind.name(), a.len(), b.len());
                return Err(Fault::new(
                    ErrorKind::Type,
                    format!(
                        "the key does not fit: tuples in `{kind}` have parts: {a}, this one has: {b}"
                    ),
                ));
            }
            for (a, b) in a.iter().zip(b) {
                same_type(program, kind, a, b, true)?;
            }
            true
        }
        _ => false,
    };
    if same {
        return Ok(());
    }
    let (kind, sample, key) = (kind.name(), sample.type_name(), key.type_name());
    let place = if inside { " in a tuple part" } else { "" };
    Err(Fault::new(
        ErrorKind::Type,
        format!("the key does not fit: `{kind}` has `{sample}`{place}, found `{key}`"),
    ))
}
