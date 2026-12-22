use std::cell::{Cell, RefCell};
use std::fmt::Write;
use std::rc::Rc;

/// Сколько массивов можно вложить друг в друга при выводе и сравнении.
/// Предел нужен и для массива, который лежит сам в себе.
pub const MAX_NESTING: usize = 500;

#[derive(Clone, Debug)]
pub enum Value {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Symbol(Rc<str>),
    Str(Rc<str>),
    Array(Rc<Array>),
}

impl Value {
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Nil => "nil",
            Self::Bool(_) => "Bool",
            Self::Int(_) => "Int",
            Self::Float(_) => "Float",
            Self::Symbol(_) => "Symbol",
            Self::Str(_) => "String",
            Self::Array(_) => "Array",
        }
    }

    /// Как значение понимает условие: `false` и `nil` это «нет».
    pub fn truth(&self) -> bool {
        !matches!(self, Self::Nil | Self::Bool(false))
    }

    pub fn array(items: Vec<Value>) -> Self {
        Self::Array(Rc::new(Array {
            items: RefCell::new(items),
            walks: Cell::new(0),
        }))
    }

    /// Текст для `puts`, `to_s` и `#{}`. Ошибка это текст для `panic`.
    pub fn text(&self) -> Result<String, String> {
        let mut out = String::new();
        match self {
            Self::Nil => {}
            Self::Symbol(text) | Self::Str(text) => out.push_str(text),
            _ => self.write_code(&mut out, 0)?,
        }
        Ok(out)
    }

    /// Значение, как его пишут в коде. Так оно выглядит внутри массива.
    fn write_code(&self, out: &mut String, depth: usize) -> Result<(), String> {
        match self {
            Self::Nil => out.push_str("nil"),
            Self::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
            Self::Int(value) => write!(out, "{value}").expect("в строку пишем всегда"),
            // `{:?}` даёт самую короткую запись и всегда с `.0` или степенью.
            Self::Float(value) => write!(out, "{value:?}").expect("в строку пишем всегда"),
            Self::Symbol(name) => {
                out.push(':');
                out.push_str(name);
            }
            Self::Str(text) => write_quoted(text, out),
            Self::Array(array) => {
                check_nesting(depth)?;
                out.push('[');
                for (i, item) in array.items.borrow().iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    item.write_code(out, depth + 1)?;
                }
                out.push(']');
            }
        }
        Ok(())
    }
}

pub fn check_nesting(depth: usize) -> Result<(), String> {
    if depth < MAX_NESTING {
        Ok(())
    } else {
        Err("слишком глубокая вложенность массивов".into())
    }
}

fn write_quoted(text: &str, out: &mut String) {
    out.push('"');
    for (i, c) in text.char_indices() {
        match c {
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '#' if text[i..].starts_with("#{") => out.push_str("\\#"),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[derive(Debug)]
pub struct Array {
    pub items: RefCell<Vec<Value>>,
    /// Сколько раз массив сейчас обходят. Пока не 0, размер менять нельзя.
    walks: Cell<usize>,
}

impl Array {
    pub fn is_walked(&self) -> bool {
        self.walks.get() > 0
    }
}

/// Вложенные массивы освобождаем циклом: рекурсия на миллионе уровней уронит процесс.
impl Drop for Array {
    fn drop(&mut self) {
        let mut values = std::mem::take(self.items.get_mut());
        while let Some(value) = values.pop() {
            if let Value::Array(array) = value
                && let Some(mut array) = Rc::into_inner(array)
            {
                values.append(array.items.get_mut());
            }
        }
    }
}

/// Обход массива. Заканчивается, когда это значение уничтожают.
pub struct Walk(Rc<Array>);

impl Walk {
    pub fn new(array: &Rc<Array>) -> Self {
        array.walks.set(array.walks.get() + 1);
        Self(array.clone())
    }
}

impl Drop for Walk {
    fn drop(&mut self) {
        self.0.walks.set(self.0.walks.get() - 1);
    }
}
