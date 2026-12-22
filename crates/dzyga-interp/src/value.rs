use std::cell::RefCell;
use std::collections::HashSet;
use std::fmt::Write;
use std::rc::Rc;

use dzyga_ir::{Access, ClassId, FieldId, FuncId, Program};

/// Сколько массивов и объектов можно вложить друг в друга при выводе и сравнении.
/// Предел нужен и для массива, который лежит сам в себе.
pub const MAX_NESTING: usize = 500;

const NOT_A_VALUE: &str = "ячейку программа не видит";

#[derive(Clone, Debug)]
pub enum Value {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Symbol(Rc<str>),
    Str(Rc<str>),
    Array(Rc<Array>),
    Lambda(Rc<Lambda>),
    Object(Rc<Object>),
    /// Переменная, которую видит лямбда. Лежит только в переменных IR, до программы не доходит.
    Cell(Rc<Cell>),
}

impl Value {
    pub fn type_name(&self) -> &str {
        match self {
            Self::Nil => "nil",
            Self::Bool(_) => "Bool",
            Self::Int(_) => "Int",
            Self::Float(_) => "Float",
            Self::Symbol(_) => "Symbol",
            Self::Str(_) => "String",
            Self::Array(_) => "Array",
            Self::Lambda(_) => "лямбда",
            Self::Object(object) => &object.class_name,
            Self::Cell(_) => unreachable!("{NOT_A_VALUE}"),
        }
    }

    /// Как значение понимает условие: `false` и `nil` это «нет».
    pub fn truth(&self) -> bool {
        !matches!(self, Self::Nil | Self::Bool(false))
    }

    pub fn array(items: Vec<Value>) -> Self {
        Self::Array(Rc::new(Array {
            items: RefCell::new(items),
            walks: std::cell::Cell::new(0),
        }))
    }

    pub fn cell(value: Value) -> Self {
        Self::Cell(Rc::new(Cell(RefCell::new(value))))
    }

    /// Ячейка из переменной IR, где лежит именно она.
    pub fn as_cell(&self) -> &Cell {
        match self {
            Self::Cell(cell) => cell,
            _ => unreachable!("в этой переменной всегда ячейка"),
        }
    }

    /// Готовая строка: её дала инструкция `Text` или кусок строки из кода.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Str(text) => text,
            _ => unreachable!("в этой переменной всегда строка"),
        }
    }

    /// Объект из переменной IR, где лежит именно он.
    pub fn as_object(&self) -> &Object {
        match self {
            Self::Object(object) => object,
            _ => unreachable!("в этой переменной всегда объект"),
        }
    }

    /// Текст для `puts`, `to_s` и `#{}`. Ошибка это текст для `panic`.
    pub fn text(&self, program: &Program) -> Result<Vec<Piece>, String> {
        let mut writer = Writer {
            program,
            pieces: Vec::new(),
            text: String::new(),
            around: Vec::new(),
        };
        match self {
            Self::Nil => {}
            Self::Symbol(text) | Self::Str(text) => writer.text.push_str(text),
            _ => writer.code(self, 0)?,
        }
        writer.pieces.push(Piece::Text(writer.text));
        Ok(writer.pieces)
    }

    /// Имя класса объекта, если это объект или массив, где он есть.
    pub fn object_inside(&self) -> Option<Rc<str>> {
        let mut values = vec![self.clone()];
        // Массив может лежать сам в себе, поэтому каждый смотрим один раз.
        let mut seen = HashSet::new();
        while let Some(value) = values.pop() {
            match value {
                Self::Object(object) => return Some(object.class_name.clone()),
                Self::Array(array) if seen.insert(Rc::as_ptr(&array)) => {
                    values.extend(array.items.borrow().iter().cloned());
                }
                _ => {}
            }
        }
        None
    }
}

/// Часть текста значения.
#[derive(Debug)]
pub enum Piece {
    Text(String),
    /// Объект, у которого надо вызвать свой `to_s`.
    Object(Rc<Object>),
}

/// Собирает текст значения. Свой `to_s` отсюда не вызываем: он может изменить то, что
/// сейчас обходим.
struct Writer<'a> {
    program: &'a Program,
    pieces: Vec<Piece>,
    /// Текст после последней готовой части.
    text: String,
    /// Объекты, внутри которых мы сейчас находимся.
    around: Vec<*const Object>,
}

impl Writer<'_> {
    /// Значение, как его пишут в коде. Так оно выглядит внутри массива.
    fn code(&mut self, value: &Value, depth: usize) -> Result<(), String> {
        let out = &mut self.text;
        match value {
            Value::Nil => out.push_str("nil"),
            Value::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
            Value::Int(value) => write!(out, "{value}").expect("в строку пишем всегда"),
            // `{:?}` даёт самую короткую запись и всегда с `.0` или степенью.
            Value::Float(value) => write!(out, "{value:?}").expect("в строку пишем всегда"),
            Value::Symbol(name) => {
                out.push(':');
                out.push_str(name);
            }
            Value::Str(text) => write_quoted(text, out),
            Value::Array(array) => {
                check_nesting(depth)?;
                out.push('[');
                for (i, item) in array.items.borrow().iter().enumerate() {
                    if i > 0 {
                        self.text.push_str(", ");
                    }
                    self.code(item, depth + 1)?;
                }
                self.text.push(']');
            }
            Value::Lambda(_) => out.push_str("<lambda>"),
            Value::Object(object) => self.object(object, depth)?,
            Value::Cell(_) => unreachable!("{NOT_A_VALUE}"),
        }
        Ok(())
    }

    fn object(&mut self, object: &Rc<Object>, depth: usize) -> Result<(), String> {
        let class = &self.program.classes[object.class];
        if class.method("to_s").is_some() {
            let text = std::mem::take(&mut self.text);
            self.pieces.push(Piece::Text(text));
            self.pieces.push(Piece::Object(object.clone()));
            return Ok(());
        }
        self.text.push_str(&class.name);
        if self.around.contains(&Rc::as_ptr(object)) {
            self.text.push_str("(...)");
            return Ok(());
        }
        if depth >= MAX_NESTING {
            return Err("слишком глубокая вложенность объектов".into());
        }
        self.around.push(Rc::as_ptr(object));
        self.text.push('(');
        let mut first = true;
        for (id, field) in class.fields.iter().enumerate() {
            if field.access == Access::Private {
                continue;
            }
            if !std::mem::take(&mut first) {
                self.text.push_str(", ");
            }
            write!(self.text, "{}: ", field.name).expect("в строку пишем всегда");
            self.code(&object.get(id, self.program)?, depth + 1)?;
        }
        self.text.push(')');
        self.around.pop();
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
    walks: std::cell::Cell<usize>,
}

impl Array {
    pub fn is_walked(&self) -> bool {
        self.walks.get() > 0
    }
}

impl Drop for Array {
    fn drop(&mut self) {
        release(std::mem::take(self.items.get_mut()));
    }
}

#[derive(Debug)]
pub struct Lambda {
    pub func: FuncId,
    /// Ячейки переменных, которые лямбда видит снаружи.
    pub cells: Vec<Value>,
}

impl Drop for Lambda {
    fn drop(&mut self) {
        release(std::mem::take(&mut self.cells));
    }
}

/// Объект класса.
#[derive(Debug)]
pub struct Object {
    pub class: ClassId,
    /// Имя класса, чтобы назвать его в `panic` без программы.
    class_name: Rc<str>,
    /// `None`, пока `new` не дал полю значение.
    fields: RefCell<Vec<Option<Value>>>,
}

impl Object {
    pub fn new(program: &Program, class: ClassId) -> Self {
        let info = &program.classes[class];
        Self {
            class,
            class_name: info.name.clone(),
            fields: RefCell::new(vec![None; info.fields.len()]),
        }
    }

    pub fn get(&self, field: FieldId, program: &Program) -> Result<Value, String> {
        self.fields.borrow()[field].clone().ok_or_else(|| {
            let name = &program.classes[self.class].fields[field].name;
            let class = &self.class_name;
            format!("у поля `{name}` класса `{class}` ещё нет значения")
        })
    }

    pub fn set(&self, field: FieldId, value: Value) {
        // Старое значение освобождаем, когда поля уже свободны.
        let old = self.fields.borrow_mut()[field].replace(value);
        drop(old);
    }

    /// Первое поле без значения.
    pub fn missing(&self) -> Option<FieldId> {
        self.fields.borrow().iter().position(Option::is_none)
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        let fields = std::mem::take(self.fields.get_mut());
        release(fields.into_iter().flatten().collect());
    }
}

#[derive(Debug)]
pub struct Cell(RefCell<Value>);

impl Cell {
    pub fn get(&self) -> Value {
        self.0.borrow().clone()
    }

    pub fn set(&self, value: Value) {
        // Старое значение освобождаем, когда ячейка уже свободна.
        let old = self.0.replace(value);
        drop(old);
    }
}

impl Drop for Cell {
    fn drop(&mut self) {
        let value = self.0.get_mut();
        // Простое значение внутри себя ничего не держит.
        if matches!(value, Value::Array(_) | Value::Lambda(_) | Value::Object(_)) {
            release(vec![std::mem::replace(value, Value::Nil)]);
        }
    }
}

/// Вложенные значения освобождаем циклом: рекурсия на миллионе уровней уронит процесс.
/// Массивы, лямбды и объекты могут лежать друг в друге, поэтому цикл один на всех.
fn release(mut values: Vec<Value>) {
    while let Some(value) = values.pop() {
        match value {
            Value::Array(array) => {
                if let Some(mut array) = Rc::into_inner(array) {
                    values.append(array.items.get_mut());
                }
            }
            Value::Lambda(lambda) => {
                if let Some(mut lambda) = Rc::into_inner(lambda) {
                    values.append(&mut lambda.cells);
                }
            }
            Value::Object(object) => {
                if let Some(mut object) = Rc::into_inner(object) {
                    values.extend(object.fields.get_mut().drain(..).flatten());
                }
            }
            Value::Cell(cell) => {
                if let Some(mut cell) = Rc::into_inner(cell) {
                    values.push(std::mem::replace(cell.0.get_mut(), Value::Nil));
                }
            }
            _ => {}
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
