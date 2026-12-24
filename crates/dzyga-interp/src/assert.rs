//! Непройденный `assert`: текст сторон и место, где они отличаются. Свои `to_s`, `hash` и `==`
//! это код программы, поэтому всё собирает служебный вызов.

use std::rc::Rc;

use dzyga_ir::{Access, BinaryOp, Program};
use dzyga_syntax::{Error, Sources, Span};

use crate::equal::same_key;
use crate::keys::{self, Action, check_type};
use crate::run::{Called, Step};
use crate::steps::shown;
use crate::table::Table;
use crate::value::{Object, Value};

/// Текст непройденного `assert_raises`. `span` это его место, `raised` это ошибка, которая пришла
/// вместо ожидаемой.
pub fn no_error(
    program: &Program,
    sources: &Sources,
    span: Span,
    expected: &str,
    raised: Option<&Value>,
) -> String {
    let mut message = format!("assert_raises не прошёл\n  ждали:    {expected}\n  получили: ");
    let Some(Value::Error(error)) = raised else {
        return message + "ошибки не было";
    };
    message += &error.title(program);
    let place = error.place.expect("место записал `raise`");
    let (line, _) = sources.line_col(place.start);
    let file = sources.file(place.start);
    if file.start == sources.file(span.start).start {
        message + &format!("\n  строка:   {line}")
    } else {
        // Номер без имени приняли бы за строку файла с проверкой.
        message + &format!("\n  строка:   {}:{line}", file.name)
    }
}

/// То, чего нет с одной из сторон.
const NOTHING: &str = "ничего";

pub struct Failed {
    /// Условие без `try`.
    span: Span,
    /// Есть у сравнения: тогда сторон две.
    op: Option<BinaryOp>,
    /// Стороны или одно полученное значение.
    values: Vec<Value>,
    /// Готовый текст сторон.
    texts: Vec<String>,
    /// Строка о разнице.
    difference: Option<String>,
    /// Что ещё сравнить, в обратном порядке. До начала поиска пусто.
    pairs: Vec<Pair>,
    state: State,
}

enum State {
    /// Показываем стороны.
    Sides,
    /// Берём следующую пару.
    Search,
    /// Ждём, есть ли ключ в другой стороне.
    Key(Pair),
    /// Ждём, равны ли значения.
    Same(Pair),
    /// Показываем отличие: осталось показать это, в обратном порядке.
    Difference { rest: Vec<Shown>, text: String },
}

/// Значения с одного места в обеих сторонах. `None`, если его там нет.
struct Pair {
    place: Place,
    left: Option<Value>,
    right: Option<Value>,
}

enum Place {
    Index(usize),
    /// Ключ и в какой стороне его ещё надо искать.
    Key(Value, Option<(Side, Rc<Table>)>),
    Field(Rc<str>),
}

#[derive(Clone, Copy)]
enum Side {
    Left,
    Right,
}

/// Часть строки о разнице.
enum Shown {
    Text(String),
    Value(Value),
}

impl Failed {
    pub fn new(span: Span, op: Option<BinaryOp>, values: Vec<Value>) -> Self {
        Self {
            span,
            op,
            values,
            texts: Vec::new(),
            difference: None,
            pairs: Vec::new(),
            state: State::Sides,
        }
    }

    /// `result` это результат прошлого вызова.
    pub fn next(&mut self, program: &Program, mut result: Value) -> Result<Step, String> {
        loop {
            let called = match std::mem::replace(&mut self.state, State::Search) {
                State::Sides => {
                    self.texts.extend(ready_text(&mut result));
                    if let Some(value) = self.values.get(self.texts.len()) {
                        let called = shown(program, value)?;
                        self.state = State::Sides;
                        called
                    } else {
                        if !self.start_search(program) {
                            return Ok(self.finish());
                        }
                        continue;
                    }
                }
                State::Search => {
                    let Some(pair) = self.pairs.pop() else {
                        return Ok(self.finish());
                    };
                    if let Place::Key(key, Some((_, table))) = &pair.place {
                        // Ключа другого типа там точно нет.
                        if check_type(program, table, key).is_err() {
                            self.state = pair.difference();
                            continue;
                        }
                        let called = keys::start(program, table, key.clone(), Action::Find)?;
                        self.state = State::Key(pair);
                        called
                    } else if let (Some(left), Some(right)) = (&pair.left, &pair.right) {
                        let called = same_key(program, left, right)?;
                        self.state = State::Same(pair);
                        called
                    } else {
                        self.state = pair.difference();
                        continue;
                    }
                }
                State::Key(mut pair) => {
                    let found = match &result {
                        Value::Tuple(found) => Some(found.parts[0].clone()),
                        _ => None,
                    };
                    if let Place::Key(_, other) = &mut pair.place
                        && let Some((side, _)) = other.take()
                    {
                        match side {
                            // Этот ключ уже сравнили, когда шли по ключам слева.
                            Side::Left if found.is_some() => continue,
                            Side::Left => {}
                            Side::Right => pair.right = found,
                        }
                    }
                    self.pairs.push(pair);
                    continue;
                }
                State::Same(pair) => {
                    if !result.truth() {
                        self.state = pair.difference();
                    }
                    continue;
                }
                State::Difference { mut rest, mut text } => {
                    text.extend(ready_text(&mut result));
                    match rest.pop() {
                        None => {
                            self.difference = Some(text);
                            return Ok(self.finish());
                        }
                        Some(Shown::Text(part)) => {
                            text.push_str(&part);
                            self.state = State::Difference { rest, text };
                            continue;
                        }
                        Some(Shown::Value(value)) => {
                            let called = shown(program, &value)?;
                            self.state = State::Difference { rest, text };
                            called
                        }
                    }
                }
            };
            match called {
                Called::Value(value) => result = value,
                Called::Frame(frame) => return Ok(Step::Call(frame)),
            }
        }
    }

    /// Готовит поиск разницы. `false`, если искать нечего.
    fn start_search(&mut self, program: &Program) -> bool {
        if self.op != Some(BinaryOp::Eq) {
            return false;
        }
        if self.texts[0] == self.texts[1] {
            let same = "текст одинаковый, но это не равные значения";
            self.difference = Some(same.to_string());
            return false;
        }
        match (self.values[0].inner(), self.values[1].inner()) {
            (Value::Str(left), Value::Str(right)) => {
                self.state = strings(left, right);
                return true;
            }
            (Value::Array(left), Value::Array(right)) => {
                let (left, right) = (left.items.borrow(), right.items.borrow());
                let places = 0..left.len().max(right.len());
                let pairs = places.map(|index| Pair {
                    place: Place::Index(index),
                    left: left.get(index).cloned(),
                    right: right.get(index).cloned(),
                });
                self.pairs = pairs.collect();
            }
            (Value::Hash(left), Value::Hash(right)) => {
                // Сначала ключи слева, потом те, что есть только справа.
                self.pairs = entries(left, right, Side::Right);
                self.pairs.extend(entries(right, left, Side::Left));
            }
            (Value::Struct(left), Value::Struct(right)) if left.class == right.class => {
                if program.classes[left.class].method("==").is_some() {
                    return false;
                }
                self.pairs = fields(program, left, right);
            }
            _ => return false,
        }
        self.pairs.reverse();
        true
    }

    fn finish(&self) -> Step {
        let mut message = self.sides();
        if let Some(difference) = &self.difference {
            message += &format!("\n  разница: {difference}");
        }
        Step::Fail(self.error(message))
    }

    /// Показать значения не вышло: `reason` это почему.
    pub fn broken(&self, reason: &str) -> Error {
        let reason = reason.lines().next().unwrap_or_default();
        let reason = reason.strip_prefix("panic: ").unwrap_or(reason);
        let message = self.sides();
        self.error(format!(
            "{message}\n  значения показать не получилось: {reason}"
        ))
    }

    /// Начало текста и стороны, которые уже готовы.
    fn sides(&self) -> String {
        let names: &[&str] = match self.op {
            Some(_) => &["слева:  ", "справа: "],
            None => &["получилось: "],
        };
        let mut message = "assert не прошёл".to_string();
        for (name, text) in names.iter().zip(&self.texts) {
            message += &format!("\n  {name}{text}");
        }
        message
    }

    fn error(&self, message: String) -> Error {
        let span = self.span;
        Error { span, message }
    }
}

/// Забирает готовый текст, если прошлый вызов показывал значение.
fn ready_text(result: &mut Value) -> Option<String> {
    match std::mem::replace(result, Value::Nil) {
        Value::Str(text) => Some(text.to_string()),
        _ => None,
    }
}

impl Pair {
    /// Значения здесь разные: показываем место и их самих.
    fn difference(self) -> State {
        let mut parts = Vec::new();
        match self.place {
            Place::Index(index) => parts.push(Shown::Text(format!("[{index}]"))),
            Place::Key(key, _) => {
                parts.push(Shown::Text("[".into()));
                parts.push(Shown::Value(key));
                parts.push(Shown::Text("]".into()));
            }
            Place::Field(name) => parts.push(Shown::Text(name.to_string())),
        }
        let value = |value: Option<Value>| match value {
            Some(value) => Shown::Value(value),
            None => Shown::Text(NOTHING.into()),
        };
        parts.push(Shown::Text(": ".into()));
        parts.push(value(self.left));
        parts.push(Shown::Text(" и ".into()));
        parts.push(value(self.right));
        parts.reverse();
        State::Difference {
            rest: parts,
            text: String::new(),
        }
    }
}

/// Записи `table` в паре с тем, что при этом ключе лежит в `other`. `side` это сторона `other`.
fn entries(table: &Table, other: &Rc<Table>, side: Side) -> Vec<Pair> {
    let mut pairs = Vec::new();
    let Ok(()) = table.each(|key, value| {
        let place = Place::Key(key.clone(), Some((side, other.clone())));
        let value = Some(value.clone());
        let (left, right) = match side {
            Side::Left => (None, value),
            Side::Right => (value, None),
        };
        pairs.push(Pair { place, left, right });
        Ok::<(), std::convert::Infallible>(())
    });
    pairs
}

/// Поля структур одного типа. `private` не показываем, как и в тексте структуры.
fn fields(program: &Program, left: &Object, right: &Object) -> Vec<Pair> {
    let fields = program.classes[left.class].fields.iter().enumerate();
    let visible = fields.filter(|(_, field)| field.access != Access::Private);
    let pairs = visible.map(|(id, field)| Pair {
        place: Place::Field(field.name.clone()),
        left: left.value(id),
        right: right.value(id),
    });
    pairs.collect()
}

/// Первое отличие в строках: символ, а если строк текста несколько, то строка.
fn strings(left: &str, right: &str) -> State {
    let lines = left.contains('\n') || right.contains('\n');
    let (what, (index, a, b)) = if lines {
        (
            "строка",
            first_difference(left.split('\n'), right.split('\n')),
        )
    } else {
        ("символ", first_difference(chars(left), chars(right)))
    };
    let value = |text: Option<String>| match text {
        Some(text) => Shown::Value(Value::Str(text.into())),
        None => Shown::Text(NOTHING.into()),
    };
    let mut rest = vec![
        Shown::Text(format!("{what} {}: ", index + 1)),
        value(a),
        Shown::Text(" и ".into()),
        value(b),
    ];
    rest.reverse();
    let text = String::new();
    State::Difference { rest, text }
}

fn chars(text: &str) -> impl Iterator<Item = &str> {
    text.char_indices()
        .map(|(at, c)| &text[at..at + c.len_utf8()])
}

/// Номер первой пары, где части разные, и сами части. Строки не равны, поэтому она есть.
fn first_difference<'a>(
    mut left: impl Iterator<Item = &'a str>,
    mut right: impl Iterator<Item = &'a str>,
) -> (usize, Option<String>, Option<String>) {
    let mut index = 0;
    loop {
        let (a, b) = (left.next(), right.next());
        if a != b || a.is_none() {
            return (index, a.map(String::from), b.map(String::from));
        }
        index += 1;
    }
}
