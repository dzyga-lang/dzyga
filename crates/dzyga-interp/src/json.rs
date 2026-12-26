//! `to_json` and `JSON.parse`. A text is first read as a whole, then checked against the type, and
//! only then code of the program runs: it creates objects from the inside out, as `new` does.

use std::collections::HashMap;
use std::fmt::Write;
use std::rc::Rc;

use dzyga_ir::{ClassId, ClassKind, Program, Ty, type_name};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_runtime::strings;

use crate::contracts::Guard;
use crate::fault::Fault;
use crate::renew;
use crate::run::{Called, Frame, Step};
use crate::steps::Steps;
use crate::table::{Kind, Table};
use crate::value::{Array, Object, Raised, Value, Variant};
use crate::{keys, tags};

/// How many arrays and objects can be inside each other.
const MAX_DEPTH: usize = 1000;

// Writing

/// Whether the value has `to_json` without a mixin.
pub fn has_method(value: &Value) -> bool {
    matches!(
        value,
        Value::Nil
            | Value::Bool(_)
            | Value::Int(_)
            | Value::Float(_)
            | Value::Str(_)
            | Value::Variant(_)
            | Value::Array(_)
            | Value::Hash(_)
    )
}

pub fn write(program: &Program, value: &Value) -> Result<Value, Fault> {
    let mut out = String::new();
    match write_value(program, value, 0, &mut out) {
        Ok(()) => Ok(Value::Str(out.into())),
        Err(fault) => Err(fault.told(|text| format!("`to_json`: {text}"))),
    }
}

/// No code of the program runs here, so nothing changes while it is being written. The parts are
/// separate functions, so that nested values take less stack.
fn write_value(
    program: &Program,
    value: &Value,
    depth: usize,
    out: &mut String,
) -> Result<(), Fault> {
    match value.inner() {
        Value::Array(array) => write_array(program, array, depth, out),
        Value::Hash(table) => write_hash(program, table, depth, out),
        Value::Struct(object) if program.classes[object.class].is_wrapper => {
            write_value(program, &object.get(0, program)?, depth, out)
        }
        Value::Object(object) | Value::Struct(object) if program.classes.has_json(object.class) => {
            write_object(program, object, depth, out)
        }
        value => write_plain(program, value, out),
    }
}

#[inline(never)]
fn write_plain(program: &Program, value: &Value, out: &mut String) -> Result<(), Fault> {
    match value {
        Value::Nil => out.push_str("null"),
        Value::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
        Value::Int(value) => write!(out, "{value}").expect("writing to a string works"),
        Value::Float(value) => {
            let text = dzyga_runtime::float_text(*value);
            if !value.is_finite() {
                return Err(Fault::new(
                    ErrorKind::Type,
                    format!("there is no JSON for the number `{text}`"),
                ));
            }
            out.push_str(&text);
        }
        Value::Str(text) => write_text(text, out),
        Value::Variant(variant) => {
            let about = &program.enums[variant.of];
            let name = &about.variants[variant.variant].name;
            if !variant.data.is_empty() {
                let of = &about.name;
                return Err(Fault::new(
                    ErrorKind::Type,
                    format!("there is no JSON for `{of}`: its variant `{name}` has data"),
                ));
            }
            write_text(name, out);
        }
        Value::Object(_) | Value::Struct(_) => {
            let ty = value.type_name();
            return Err(Fault::new(
                ErrorKind::Type,
                format!("`{ty}` has no JSON, add `include Json` to it"),
            ));
        }
        other => {
            let ty = other.type_name();
            return Err(Fault::new(
                ErrorKind::Type,
                format!("there is no JSON for `{ty}`"),
            ));
        }
    }
    Ok(())
}

fn write_array(
    program: &Program,
    array: &Array,
    depth: usize,
    out: &mut String,
) -> Result<(), Fault> {
    check_depth(depth)?;
    let mut before = "[";
    for item in array.items.borrow().iter() {
        out.push_str(std::mem::replace(&mut before, ","));
        write_value(program, item, depth + 1, out)?;
    }
    out.push_str(if before == "[" { "[]" } else { "]" });
    Ok(())
}

#[inline(never)]
fn check_depth(depth: usize) -> Result<(), Fault> {
    if depth < MAX_DEPTH {
        return Ok(());
    }
    Err(Fault::new(
        ErrorKind::Recursion,
        format!("values are nested deeper than {MAX_DEPTH}, maybe one of them contains itself"),
    ))
}

fn write_hash(
    program: &Program,
    table: &Table,
    depth: usize,
    out: &mut String,
) -> Result<(), Fault> {
    check_depth(depth)?;
    let mut before = "{";
    table.each(|key, value| {
        let Value::Str(key) = key.inner() else {
            let ty = key.type_name();
            return Err(Fault::new(
                ErrorKind::Type,
                format!("keys in JSON are strings, and here is `{ty}`"),
            ));
        };
        out.push_str(std::mem::replace(&mut before, ","));
        write_text(key, out);
        out.push(':');
        write_value(program, value, depth + 1, out)
    })?;
    out.push_str(if before == "{" { "{}" } else { "}" });
    Ok(())
}

fn write_object(
    program: &Program,
    object: &Object,
    depth: usize,
    out: &mut String,
) -> Result<(), Fault> {
    check_depth(depth)?;
    let mut before = "{";
    let fields = program.classes[object.class].fields.iter().enumerate();
    for (id, field) in fields.filter(|(_, field)| field.is_in_json()) {
        out.push_str(std::mem::replace(&mut before, ","));
        write_text(&field.name, out);
        out.push(':');
        write_value(program, &object.get(id, program)?, depth + 1, out)?;
    }
    out.push_str(if before == "{" { "{}" } else { "}" });
    Ok(())
}

pub fn write_text(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => {
                write!(out, "\\u{:04x}", u32::from(c)).expect("writing to a string works");
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

// Reading the text

enum Tree<'a> {
    Null,
    Bool(bool),
    /// As it is written.
    Number(&'a str),
    Text(String),
    Array(Vec<Tree<'a>>),
    Object(Vec<(String, Tree<'a>)>),
}

struct Reader<'a> {
    text: &'a str,
    pos: usize,
    depth: usize,
}

type Read<T> = Result<T, String>;

impl<'a> Reader<'a> {
    fn whole(text: &'a str) -> Read<Tree<'a>> {
        let mut reader = Reader {
            text,
            pos: 0,
            depth: 0,
        };
        let tree = reader.value()?;
        match reader.next() {
            None => Ok(tree),
            Some(_) => reader.expected("the end of the text"),
        }
    }

    /// Skips spaces and looks at the next character.
    fn next(&mut self) -> Option<char> {
        let rest = &self.text[self.pos..];
        self.pos += rest.len() - rest.trim_start_matches([' ', '\t', '\n', '\r']).len();
        self.text[self.pos..].chars().next()
    }

    fn eat(&mut self, c: char) -> bool {
        let is_here = self.next() == Some(c);
        if is_here {
            self.pos += c.len_utf8();
        }
        is_here
    }

    #[cold]
    fn fail<T>(&self, message: &str) -> Read<T> {
        let before = &self.text[..self.pos];
        let line = before.matches('\n').count() + 1;
        let start = before.rfind('\n').map_or(0, |end| end + 1);
        let column = before[start..].chars().count() + 1;
        Err(format!("line {line}, column {column}: {message}"))
    }

    fn expected<T>(&self, what: &str) -> Read<T> {
        let found = match self.text[self.pos..].chars().next() {
            None => "the text ends here".to_string(),
            Some(c) if c.is_control() => "found a control character".to_string(),
            Some(c) => format!("found `{c}`"),
        };
        self.fail(&format!("expected {what}, {found}"))
    }

    fn value(&mut self) -> Read<Tree<'a>> {
        match self.next() {
            Some('[') => self.nested(Self::array),
            Some('{') => self.nested(Self::object),
            Some('"') => Ok(Tree::Text(self.string()?)),
            Some('-' | '0'..='9') => self.number(),
            _ => self.word(),
        }
    }

    fn nested(&mut self, read: fn(&mut Self) -> Read<Tree<'a>>) -> Read<Tree<'a>> {
        if self.depth == MAX_DEPTH {
            return self.fail(&format!("values are nested deeper than {MAX_DEPTH}"));
        }
        self.depth += 1;
        self.pos += 1;
        let tree = read(self);
        self.depth -= 1;
        tree
    }

    fn array(&mut self) -> Read<Tree<'a>> {
        let mut items = Vec::new();
        if self.eat(']') {
            return Ok(Tree::Array(items));
        }
        loop {
            items.push(self.value()?);
            if self.eat(']') {
                return Ok(Tree::Array(items));
            }
            if !self.eat(',') {
                return self.expected("`,` or `]`");
            }
        }
    }

    fn object(&mut self) -> Read<Tree<'a>> {
        let mut pairs = Vec::new();
        if self.eat('}') {
            return Ok(Tree::Object(pairs));
        }
        loop {
            if self.next() != Some('"') {
                return self.expected("a key in double quotes");
            }
            let key = self.string()?;
            if !self.eat(':') {
                return self.expected("`:`");
            }
            pairs.push((key, self.value()?));
            if self.eat('}') {
                return Ok(Tree::Object(pairs));
            }
            if !self.eat(',') {
                return self.expected("`,` or `}`");
            }
        }
    }

    fn word(&mut self) -> Read<Tree<'a>> {
        let rest = &self.text[self.pos..];
        let end = rest.find(|c: char| !c.is_alphanumeric() && c != '_');
        let word = &rest[..end.unwrap_or(rest.len())];
        let tree = match word {
            "null" => Tree::Null,
            "true" => Tree::Bool(true),
            "false" => Tree::Bool(false),
            _ => return self.expected("a value"),
        };
        self.pos += word.len();
        Ok(tree)
    }

    fn digits(&mut self) -> Read<()> {
        let rest = &self.text[self.pos..];
        let count = rest.bytes().take_while(u8::is_ascii_digit).count();
        if count == 0 {
            return self.expected("a digit");
        }
        self.pos += count;
        Ok(())
    }

    fn eat_here(&mut self, wanted: &[char]) -> bool {
        let is_here = self.text[self.pos..].starts_with(wanted);
        self.pos += usize::from(is_here);
        is_here
    }

    fn number(&mut self) -> Read<Tree<'a>> {
        let start = self.pos;
        self.eat_here(&['-']);
        // There can be nothing after a zero at the start.
        if !self.eat_here(&['0']) {
            self.digits()?;
        } else if self.text[self.pos..].starts_with(|c: char| c.is_ascii_digit()) {
            return self.fail("a number cannot start with `0`");
        }
        if self.eat_here(&['.']) {
            self.digits()?;
        }
        if self.eat_here(&['e', 'E']) {
            self.eat_here(&['+', '-']);
            self.digits()?;
        }
        Ok(Tree::Number(&self.text[start..self.pos]))
    }

    /// We are at the first quote.
    fn string(&mut self) -> Read<String> {
        self.pos += 1;
        let mut out = String::new();
        loop {
            let rest = &self.text[self.pos..];
            let end = rest.find(|c: char| matches!(c, '"' | '\\') || c < ' ');
            let end = end.unwrap_or(rest.len());
            out.push_str(&rest[..end]);
            self.pos += end;
            match rest[end..].chars().next() {
                Some('"') => {
                    self.pos += 1;
                    return Ok(out);
                }
                Some('\\') => out.push(self.escape()?),
                Some(_) => {
                    return self.fail("a line break and other control characters are written in a string with `\\`");
                }
                None => return self.expected("`\"`"),
            }
        }
    }

    /// We are at `\`.
    fn escape(&mut self) -> Read<char> {
        let c = match self.text[self.pos + 1..].chars().next() {
            Some(c @ ('"' | '\\' | '/')) => c,
            Some('n') => '\n',
            Some('r') => '\r',
            Some('t') => '\t',
            Some('b') => '\u{8}',
            Some('f') => '\u{c}',
            Some('u') => return self.unicode(),
            _ => return self.fail("there is no such character after `\\` in JSON"),
        };
        self.pos += 2;
        Ok(c)
    }

    /// `\u0410`. Characters that need more than four digits are written as a pair.
    fn unicode(&mut self) -> Read<char> {
        let wrong = "`\\u` needs four hexadecimal digits";
        let Some(first) = self.code(self.pos) else {
            return self.fail(wrong);
        };
        let (code, length) = match first {
            0xD800..0xDC00 => match self.code(self.pos + 6) {
                Some(second @ 0xDC00..0xE000) => {
                    (0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00), 12)
                }
                _ => return self.fail("there is only a half of a character here"),
            },
            0xDC00..0xE000 => return self.fail("there is only a half of a character here"),
            code => (code, 6),
        };
        self.pos += length;
        Ok(char::from_u32(code).expect("halves of characters are already joined"))
    }

    /// The number from `\u0410` at this place.
    fn code(&self, at: usize) -> Option<u32> {
        let digits = self.text.get(at..at + 6)?.strip_prefix("\\u")?;
        let is_hex = digits.bytes().all(|b| b.is_ascii_hexdigit());
        u32::from_str_radix(digits, 16).ok().filter(|_| is_hex)
    }
}

// Checking against the type

/// What to do to get the value. Each step takes what the previous ones have made.
enum Make {
    Ready(Value),
    /// This many last values.
    Array(usize, Ty),
    Hash(Vec<Rc<str>>, Ty),
    /// For each field whether the last values have one for it.
    Object(Ty, Vec<bool>),
}

struct Plan<'a> {
    program: &'a Program,
    steps: Vec<Make>,
    /// Where we are: `[1].id`
    path: Vec<String>,
}

impl Plan<'_> {
    fn name(&self, ty: Ty) -> String {
        let program = self.program;
        type_name(&program.classes, &program.enums, &program.types, ty)
    }

    #[cold]
    fn fail<T>(&self, message: &str) -> Read<T> {
        let path = self.path.concat();
        let path = path.strip_prefix('.').unwrap_or(&path);
        let colon = if path.is_empty() { "" } else { ": " };
        Err(format!("{path}{colon}{message}"))
    }

    fn unexpected<T>(&self, want: Ty, got: &str) -> Read<T> {
        self.fail(&format!("expected {}, got {got}", self.name(want)))
    }

    fn inside(&mut self, place: String, want: Ty, tree: &Tree) -> Read<()> {
        self.path.push(place);
        self.add(want, tree)?;
        self.path.pop();
        Ok(())
    }

    /// `want` is known to have JSON. The parts are separate functions, so that nested values take
    /// less stack.
    fn add(&mut self, want: Ty, tree: &Tree) -> Read<()> {
        let types = &self.program.types;
        let want = match (want, tree) {
            (Ty::Optional(id), tree) if !matches!(tree, Tree::Null) => types.item(id),
            _ => want,
        };
        match (want, tree) {
            (Ty::Array(id), Tree::Array(items)) => self.array(want, types.item(id), items),
            (Ty::Hash(_), Tree::Object(pairs)) => self.hash(want, pairs),
            (Ty::Struct(id), tree) if let Some(ty) = self.program.classes[id].wrapped() => {
                self.add(ty, tree)?;
                self.steps.push(Make::Object(want, vec![true]));
                Ok(())
            }
            (Ty::Class(id) | Ty::Struct(id), Tree::Object(pairs)) => self.object(want, id, pairs),
            _ => self.plain(want, tree),
        }
    }

    #[inline(never)]
    fn plain(&mut self, want: Ty, tree: &Tree) -> Read<()> {
        let value = match (want, tree) {
            (Ty::Optional(_), Tree::Null) => Value::Nil,
            (Ty::Bool, Tree::Bool(value)) => Value::Bool(*value),
            (Ty::Text, Tree::Text(text)) => Value::Str(text.as_str().into()),
            (Ty::Int, Tree::Number(text)) => match text.parse() {
                Ok(number) => Value::Int(number),
                Err(_) if text.contains(['.', 'e', 'E']) => {
                    return self.unexpected(want, "a fractional number");
                }
                Err(_) => return self.unexpected(want, "a number that is too big"),
            },
            (Ty::Float, Tree::Number(text)) => match strings::parse_float(text) {
                Some(number) => Value::Float(number),
                None => return self.unexpected(want, "a number that is too big"),
            },
            (Ty::Enum(id), Tree::Text(text)) => {
                let Ok(variant) = self.program.enums[id].by_symbol(text) else {
                    let name = self.name(want);
                    return self.fail(&format!("`{name}` has no variant `{text}`"));
                };
                let of = (self.program.types.base(id), want);
                Variant::value(self.program, of, variant, Vec::new())
            }
            (want, tree) => {
                let got = match tree {
                    Tree::Null => "null",
                    Tree::Bool(true) => "true",
                    Tree::Bool(false) => "false",
                    Tree::Number(_) => "a number",
                    Tree::Text(_) => "a string",
                    Tree::Array(_) => "an array",
                    Tree::Object(_) => "an object",
                };
                return self.unexpected(want, got);
            }
        };
        self.steps.push(Make::Ready(value));
        Ok(())
    }

    fn array(&mut self, want: Ty, item: Ty, items: &[Tree]) -> Read<()> {
        for (i, tree) in items.iter().enumerate() {
            self.inside(format!("[{i}]"), item, tree)?;
        }
        self.steps.push(Make::Array(items.len(), want));
        Ok(())
    }

    fn hash(&mut self, want: Ty, pairs: &[(String, Tree)]) -> Read<()> {
        let Ty::Hash(id) = want else {
            unreachable!("this is a `Hash`");
        };
        let value = self.program.types.pair(id).1;
        let last = last_ones(pairs);
        let mut keys = Vec::with_capacity(last.len());
        // The value is the last one, and the place is where the key was first met.
        let mut left = last.clone();
        for (key, _) in pairs {
            if let Some(tree) = left.remove(key.as_str()) {
                self.inside(format!("[{key:?}]"), value, tree)?;
                keys.push(key.as_str().into());
            }
        }
        self.steps.push(Make::Hash(keys, want));
        Ok(())
    }

    fn object(&mut self, want: Ty, id: ClassId, pairs: &[(String, Tree)]) -> Read<()> {
        let program = self.program;
        let last = last_ones(pairs);
        let mut given = Vec::new();
        for field in &program.classes[id].fields {
            let tree = last.get(&*field.name).filter(|_| field.is_in_json());
            given.push(tree.is_some());
            let place = format!(".{}", field.name);
            if let Some(tree) = tree {
                self.inside(place, field.ty, tree)?;
            } else if field.default.is_none() && field.lazy.is_none() {
                self.path.push(place);
                return self.unexpected(field.ty, "nothing: there is no such key");
            }
        }
        self.steps.push(Make::Object(want, given));
        Ok(())
    }
}

/// When a key is repeated, the last one counts.
fn last_ones<'a>(pairs: &'a [(String, Tree<'a>)]) -> HashMap<&'a str, &'a Tree<'a>> {
    let pairs = pairs.iter();
    pairs.map(|(key, tree)| (key.as_str(), tree)).collect()
}

/// `Err` is the message of `JsonError`.
pub fn parse(program: &Program, text: &str, ty: Ty) -> Result<Building, String> {
    let tree = Reader::whole(text)?;
    let mut plan = Plan {
        program,
        steps: Vec::new(),
        path: Vec::new(),
    };
    plan.add(ty, &tree)?;
    Ok(Building {
        steps: plan.steps.into_iter(),
        ready: Vec::new(),
        object: None,
    })
}

/// `JsonError` with this message.
pub fn error(program: &Program, class: ClassId, message: String) -> Rc<Object> {
    let object = Object::new(program, class, Ty::Error(Some(class)));
    let field = program.classes[class].field("message");
    let field = field.expect("every error has `message`");
    object.set(field, Value::Str(message.into()));
    renew::note(object)
}

// Creating

/// Creates the value from the inside out.
pub struct Building {
    steps: std::vec::IntoIter<Make>,
    ready: Vec<Value>,
    object: Option<Unfinished>,
}

/// An object that does not have all its fields yet.
pub struct Unfinished {
    object: Value,
    /// Fields that have no value yet, the next one is the last.
    left: Vec<(usize, Option<Value>)>,
    /// The field whose default value is being computed now.
    waits: Option<usize>,
    /// Whether `invariant` has been checked.
    is_checked: bool,
}

impl Building {
    /// Only this object.
    pub fn object(object: Unfinished) -> Self {
        Self {
            steps: Vec::new().into_iter(),
            ready: Vec::new(),
            object: Some(object),
        }
    }

    pub fn start(mut self, program: &Program) -> Result<Called, Fault> {
        // Most often there is nothing to call.
        match self.next(program, Value::Nil)? {
            Step::Done(value) => Ok(Called::Value(value)),
            Step::Call(call) => {
                let steps = Steps::Json {
                    first: Some(call),
                    building: Box::new(self),
                };
                Ok(Called::Frame(Box::new(Frame::steps(steps))))
            }
            Step::Last(_) | Step::Fail(_) | Step::Block(_) => {
                unreachable!("only calls are needed here")
            }
        }
    }

    /// `result` is what the previous call gave.
    pub fn next(&mut self, program: &Program, result: Value) -> Result<Step, Fault> {
        let mut result = Some(result);
        loop {
            if let Some(unfinished) = &mut self.object {
                let result = result.take().unwrap_or(Value::Nil);
                if let Some(call) = unfinished.next(program, result)? {
                    return Ok(Step::Call(call));
                }
                let object = std::mem::take(&mut self.object);
                let object = object.expect("it is here").object;
                self.ready.push(object.inner().clone());
            }
            let Some(step) = self.steps.next() else {
                return Ok(Step::Done(self.ready.pop().expect("there is one value")));
            };
            let value = match step {
                Make::Ready(value) => value,
                Make::Array(count, ty) => {
                    let items = self.ready.split_off(self.ready.len() - count);
                    marked(program, ty, Value::array(items))
                }
                Make::Hash(keys, ty) => {
                    let values = self.ready.split_off(self.ready.len() - keys.len());
                    let pairs = keys.into_iter().map(Value::Str).zip(values);
                    match keys::build(program, Kind::Hash, pairs.collect())? {
                        Called::Value(value) => marked(program, ty, value),
                        Called::Frame(_) => unreachable!("strings have no code of their own"),
                    }
                }
                Make::Object(ty, given) => {
                    let count = given.iter().filter(|given| **given).count();
                    let values = self.ready.split_off(self.ready.len() - count);
                    self.object = Some(Unfinished::new(program, ty, &given, values));
                    continue;
                }
            };
            self.ready.push(value);
        }
    }
}

fn marked(program: &Program, ty: Ty, value: Value) -> Value {
    if tags::are_needed(program) {
        tags::mark(program, ty, &value, None);
    }
    value
}

impl Unfinished {
    fn new(program: &Program, ty: Ty, given: &[bool], values: Vec<Value>) -> Self {
        let class = program.types.base(ty.class().expect("this is an object"));
        let object = renew::note(Object::new(program, class, ty));
        let info = &program.classes[class];
        let mut values = values.into_iter();
        let fields = info.fields.iter().zip(given).enumerate();
        let fields = fields.filter(|(_, (field, _))| field.lazy.is_none());
        let mut left: Vec<_> = fields
            .map(|(id, (_, given))| (id, if *given { values.next() } else { None }))
            .collect();
        left.reverse();
        Self {
            object: match info.kind {
                // Until it is ready, it is changed in place, also by setters.
                ClassKind::Struct => Value::Struct(object).at(None),
                _ => Value::Object(object),
            },
            left,
            waits: None,
            is_checked: false,
        }
    }

    /// For `super` in an own `new`: `invariant` is checked later, when `new` has finished. A field
    /// without a value here gets its default one.
    pub fn in_new(program: &Program, object: Rc<Object>, values: Vec<Option<Value>>) -> Self {
        let fields = &program.classes[object.class].fields;
        let left = values.into_iter().enumerate();
        let left = left.filter(|(id, _)| fields[*id].lazy.is_none());
        let mut left: Vec<_> = left.collect();
        left.reverse();
        Self {
            object: Value::Object(object),
            left,
            waits: None,
            is_checked: true,
        }
    }

    /// The next call: a default value or a setter. `None` when the object is ready.
    fn next(&mut self, program: &Program, result: Value) -> Result<Option<Box<Frame>>, Fault> {
        let object = self.object.as_object().clone();
        let class = &program.classes[object.class];
        let mut computed = self.waits.take().map(|field| (field, Some(result)));
        while let Some((id, value)) = computed.take().or_else(|| self.left.pop()) {
            let field = &class.fields[id];
            let call = |func, args| Some(Box::new(Frame::new(program, func, args, 0)));
            let Some(value) = value else {
                self.waits = Some(id);
                let default = field
                    .default
                    .expect("a field without a value has a default one");
                return Ok(call(default, vec![self.object.clone()]));
            };
            if let Some(setter) = class.setter(&field.name) {
                return Ok(call(setter.func, vec![self.object.clone(), value]));
            }
            object.set(id, value);
        }
        object.check_ready(program)?;
        if !std::mem::replace(&mut self.is_checked, true)
            && let Some(guard) = Guard::of_new(program, &self.object)
                .or_else(|| Guard::of_wrapper(program, &self.object))
        {
            return Ok(Some(Box::new(Frame::guarded_by(guard))));
        }
        Ok(None)
    }
}

/// `Err` is `JsonError`.
pub fn run(
    program: &Program,
    text: &str,
    ty: Ty,
    class: ClassId,
    span: dzyga_syntax::Span,
) -> Result<Building, Value> {
    parse(program, text, ty)
        .map_err(|message| Raised::value(error(program, class, message), Some(span)))
}
