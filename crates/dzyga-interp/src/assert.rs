//! A failed `assert`: the text of both sides and the place where they differ. The program's own
//! `to_s`, `hash` and `==` are program code, so a service call puts everything together.

use std::rc::Rc;

use dzyga_ir::{Access, BinaryOp, Program};
use dzyga_syntax::{Error, Sources, Span};

use crate::equal::same_key;
use crate::keys::{self, Action, check_type};
use crate::run::{Called, Step};
use crate::steps::shown;
use crate::table::Table;
use crate::value::{Object, Value};

/// The text of a failed `assert_raises` or an example. `span` is its place, `got` is the error that
/// came or the ready text of the value.
pub fn wrong_result(
    program: &Program,
    sources: &Sources,
    span: Span,
    (what, expected): (&str, &str),
    got: Option<&Value>,
) -> String {
    let mut message = format!("{what} failed\n  expected: {expected}\n  got:      ");
    let error = match got {
        Some(Value::Error(error)) => error,
        Some(value) => return message + value.as_str(),
        None => return message + "no error",
    };
    message += &error.title(program);
    let place = error.place.expect("`raise` has recorded the place");
    let (line, _) = sources.line_col(place.start);
    let file = sources.file(place.start);
    if file.start == sources.file(span.start).start {
        message + &format!("\n  line:     {line}")
    } else {
        // A number without a name would be taken for a line of the file with the check.
        message + &format!("\n  line:     {}:{line}", file.name)
    }
}

/// Something that one of the sides does not have.
const NOTHING: &str = "nothing";

pub struct Failed {
    /// The condition without `try`.
    span: Span,
    sides: Sides,
    /// The sides or the single value we got.
    values: Vec<Value>,
    /// The ready text of the sides.
    texts: Vec<String>,
    /// The line about the difference.
    difference: Option<String>,
    /// What else to compare, in reverse order. Empty until the search starts.
    pairs: Vec<Pair>,
    state: State,
}

/// What is shown.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sides {
    One,
    /// A comparison.
    Two(BinaryOp),
    /// The `subject` of `should`.
    Subject,
}

enum State {
    /// Showing the sides.
    Sides,
    /// Taking the next pair.
    Search,
    /// Waiting to learn whether the other side has the key.
    Key(Pair),
    /// Waiting to learn whether the values are equal.
    Same(Pair),
    /// Showing the difference: this is what is left to show, in reverse order.
    Difference { rest: Vec<Shown>, text: String },
}

/// The values at the same place in both sides. `None` if the side has no such place.
struct Pair {
    place: Place,
    left: Option<Value>,
    right: Option<Value>,
}

enum Place {
    Index(usize),
    /// The key and the side where we still have to look for it.
    Key(Value, Option<(Side, Rc<Table>)>),
    Field(Rc<str>),
}

#[derive(Clone, Copy)]
enum Side {
    Left,
    Right,
}

/// A part of the line about the difference.
enum Shown {
    Text(String),
    Value(Value),
}

impl Failed {
    pub fn new(span: Span, sides: Sides, values: Vec<Value>) -> Self {
        Self {
            span,
            sides,
            values,
            texts: Vec::new(),
            difference: None,
            pairs: Vec::new(),
            state: State::Sides,
        }
    }

    /// `result` is the result of the previous call.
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
                        // A key of another type is certainly not there.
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
                            // This key was already compared when we went through the left keys.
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

    /// Prepares the search for the difference. `false` if there is nothing to search for.
    fn start_search(&mut self, program: &Program) -> bool {
        if self.sides != Sides::Two(BinaryOp::Eq) {
            return false;
        }
        if self.texts[0] == self.texts[1] {
            let same = "same text, but the values are not equal";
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
                // First the keys on the left, then those that are only on the right.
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
            message += &format!("\n  difference: {difference}");
        }
        Step::Fail(self.error(message))
    }

    /// The values could not be shown: `reason` says why.
    pub fn broken(&self, reason: &str) -> Error {
        let reason = reason.lines().next().unwrap_or_default();
        let reason = reason.strip_prefix("panic: ").unwrap_or(reason);
        let message = self.sides();
        self.error(format!("{message}\n  could not show the values: {reason}"))
    }

    /// The start of the text and the sides that are already ready.
    fn sides(&self) -> String {
        let (what, names): (_, &[&str]) = match self.sides {
            Sides::Two(_) => ("assert", &["left:  ", "right: "]),
            Sides::One => ("assert", &["got: "]),
            Sides::Subject => ("should", &["subject: "]),
        };
        let mut message = format!("{what} failed");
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

/// Takes the ready text if the previous call was showing a value.
fn ready_text(result: &mut Value) -> Option<String> {
    match std::mem::replace(result, Value::Nil) {
        Value::Str(text) => Some(text.to_string()),
        _ => None,
    }
}

impl Pair {
    /// The values here are different: show the place and the values.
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
        parts.push(Shown::Text(" and ".into()));
        parts.push(value(self.right));
        parts.reverse();
        State::Difference {
            rest: parts,
            text: String::new(),
        }
    }
}

/// The entries of `table` paired with what `other` has under the same key. `side` is the side of
/// `other`.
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

/// The fields of structs of the same type. `private` ones are not shown, as in the text of a
/// struct.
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

/// The first difference between strings: a character, or a line if the text has several lines.
fn strings(left: &str, right: &str) -> State {
    let lines = left.contains('\n') || right.contains('\n');
    let (what, (index, a, b)) = if lines {
        (
            "line",
            first_difference(left.split('\n'), right.split('\n')),
        )
    } else {
        ("character", first_difference(chars(left), chars(right)))
    };
    let value = |text: Option<String>| match text {
        Some(text) => Shown::Value(Value::Str(text.into())),
        None => Shown::Text(NOTHING.into()),
    };
    let mut rest = vec![
        Shown::Text(format!("{what} {}: ", index + 1)),
        value(a),
        Shown::Text(" and ".into()),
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

/// The number of the first pair where the parts differ, and the parts. The strings are not equal,
/// so there is one.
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
