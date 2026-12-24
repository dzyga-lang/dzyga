//! Поиск ключа в `Hash` и `Set` и всё, что делают с найденным. Свои `hash` и `==` ключа это
//! код программы, поэтому их по одному вызывает служебный вызов.

use std::rc::Rc;

use dzyga_ir::Program;

use crate::equal::same_key;
use crate::hash::hash;
use crate::run::{Called, Frame, Step, read};
use crate::steps::Steps;
use crate::table::{EntryId, Kind, Searching, Table};
use crate::value::{Lock, Value};

/// Что сделать, когда ключ нашли или его нет.
pub enum Action {
    /// `ages[key]`. Дальше нужно место или копия, как у любого чтения.
    Get {
        place: bool,
        lock: Option<Lock>,
    },
    /// `key?` и `include?`
    Has,
    /// Кортеж из одного значения, а если ключа нет, `nil`. Так для `==` видно, есть ли ключ.
    Find,
    /// Пишет эти пары, начиная с последней, и возвращает `result`.
    Put {
        value: Value,
        rest: Vec<(Value, Value)>,
        result: Value,
    },
    Delete,
}

pub struct Keys {
    table: Rc<Table>,
    key: Value,
    action: Action,
    state: State,
    /// Есть, пока ключ ищут.
    searching: Option<Searching>,
    /// Вызов, до которого дошли раньше, чем понадобился этот служебный.
    first: Option<Box<Frame>>,
}

enum State {
    Start,
    /// Ждём `hash` ключа.
    Hash,
    /// Сравниваем с ключами, у которых тот же `hash`.
    Among {
        hash: i64,
        /// В обратном порядке.
        rest: Vec<(EntryId, Value)>,
        /// Запись, с ключом которой сейчас сравниваем.
        waits: Option<EntryId>,
    },
}

/// Делает `action` с этим ключом. Если своих `hash` и `==` нет, то сразу.
pub fn start(
    program: &Program,
    table: &Rc<Table>,
    key: Value,
    action: Action,
) -> Result<Called, String> {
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
        Step::Last(_) | Step::Fail(_) => unreachable!("поиск вместо себя никого не вызывает"),
    })
}

/// Значение при этом ключе, если для поиска не нужен код программы. Снаружи `None`, если нужен,
/// внутри `None`, если ключа нет.
pub fn find_now(
    program: &Program,
    table: &Table,
    key: &Value,
) -> Result<Option<Option<Value>>, String> {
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

/// Новая коллекция из этих пар. У `Set` вместо значений `nil`.
pub fn build(
    program: &Program,
    kind: Kind,
    mut pairs: Vec<(Value, Value)>,
) -> Result<Called, String> {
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

/// Метод, которому нужен ключ. `None`, если у коллекции такого нет.
pub fn method(kind: Kind, name: &str) -> Option<Action> {
    match (kind, name) {
        (Kind::Hash, "key?") | (Kind::Set, "include?") => Some(Action::Has),
        (_, "delete") => Some(Action::Delete),
        _ => None,
    }
}

impl Keys {
    /// `result` это результат прошлого вызова.
    pub fn next(&mut self, program: &Program, mut result: Value) -> Result<Step, String> {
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
                        unreachable!("`hash` всегда `Int`: это проверено");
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
                    if let Some(done) = self.finish(hash, found)? {
                        return Ok(Step::Done(done));
                    }
                    self.state = State::Start;
                }
            }
        }
    }

    /// `None`, если дальше надо искать следующий ключ.
    fn finish(&mut self, hash: i64, found: Option<EntryId>) -> Result<Option<Value>, String> {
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
                if let Some(id) = found {
                    // Старое значение освобождаем, когда таблица уже свободна.
                    drop(table.replace(hash, id, value));
                } else {
                    let what = match table.kind {
                        Kind::Hash => "новый ключ",
                        Kind::Set => "`<<`",
                    };
                    check_size(table, what)?;
                    let key = std::mem::replace(&mut self.key, Value::Nil);
                    table.add(hash, key, value);
                }
                if let Some(pair) = rest.pop() {
                    (self.key, *next) = pair;
                    return Ok(None);
                }
                std::mem::replace(result, Value::Nil)
            }
            Action::Delete => {
                let removed = match found {
                    Some(id) => {
                        check_size(table, "`delete`")?;
                        Some(table.remove(hash, id).1)
                    }
                    None => None,
                };
                match table.kind {
                    Kind::Hash => removed.unwrap_or(Value::Nil),
                    Kind::Set => Value::Bool(removed.is_some()),
                }
            }
        };
        Ok(Some(value))
    }
}

/// Можно ли сейчас менять размер. `what` это что его меняет.
fn check_size(table: &Table, what: &str) -> Result<(), String> {
    match table.busy() {
        None => Ok(()),
        Some(reason) => {
            let kind = table.kind.name();
            Err(format!("{what} меняет размер `{kind}`, а {reason}"))
        }
    }
}

/// Можно ли сравнить ключ с теми, что уже есть. Сверяем с первым, который не `nil`.
pub fn check_type(program: &Program, table: &Table, key: &Value) -> Result<(), String> {
    match table.sample() {
        Some(sample) => same_type(program, table.kind, &sample, key, false),
        None => Ok(()),
    }
}

/// `inside` это часть ли это кортежа.
fn same_type(
    program: &Program,
    kind: Kind,
    sample: &Value,
    key: &Value,
    inside: bool,
) -> Result<(), String> {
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
            program.enums[variant.of].compared(name)?;
            true
        }
        (Value::Object(a), Value::Object(b)) => program.related(a.class, b.class),
        (Value::Struct(a), Value::Struct(b)) => a.class == b.class,
        // Общий тип у разных ошибок `Error`.
        (Value::Error(_), Value::Error(_)) => true,
        (Value::Tuple(a), Value::Tuple(b)) => {
            let (a, b) = (&a.parts, &b.parts);
            if a.len() != b.len() {
                let (kind, a, b) = (kind.name(), a.len(), b.len());
                return Err(format!(
                    "ключ не подходит: в `{kind}` кортежи, в которых частей {a}, а здесь {b}"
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
    let place = if inside {
        " в части кортежа"
    } else {
        ""
    };
    Err(format!(
        "ключ не подходит: в `{kind}`{place} лежит `{sample}`, а здесь `{key}`"
    ))
}
