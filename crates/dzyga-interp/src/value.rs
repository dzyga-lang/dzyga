use std::cell::RefCell;
use std::collections::HashSet;
use std::convert::Infallible;
use std::fmt::Write;
use std::rc::Rc;

use dzyga_ir::{Access, ClassId, ClassKind, ConstId, EnumId, FieldId, FuncId, Program};
use dzyga_syntax::Span;

use crate::ops;
use crate::range::Range;
use crate::table::Table;

/// Сколько коллекций, объектов, структур, ошибок, вариантов и кортежей можно вложить друг в друга при
/// выводе, сравнении, копировании и вычислении `hash`.
/// Предел нужен и для массива, который лежит сам в себе.
pub const MAX_NESTING: usize = 500;

pub const DEEP_STRUCTS: &str = "слишком глубокая вложенность структур";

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
    Hash(Rc<Table>),
    Set(Rc<Table>),
    /// За `Rc`, чтобы остальные значения не стали больше.
    Range(Rc<Range>),
    Lambda(Rc<Lambda>),
    Object(Rc<Object>),
    /// У каждой переменной, поля и элемента массива свой `Rc`, общим он бывает только у места
    /// и `Place`. Клон значения структуру не копирует, для этого есть `copy`.
    Struct(Rc<Object>),
    /// Менять её нельзя, а структуры из неё достают копией, поэтому она бывает общей.
    Error(Rc<Raised>),
    /// Вариант `enum`. Менять его нельзя, поэтому он бывает общим.
    Variant(Rc<Variant>),
    /// Менять его нельзя, а структуры из него достают копией, поэтому он тоже бывает общим.
    Tuple(Rc<Tuple>),
    /// Структура, массив или `Hash` перед точкой, `[ ]` или `<<` и `self` структуры. Тоже не доходит
    /// до программы.
    Place(Rc<Place>),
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
            Self::Hash(table) | Self::Set(table) => table.kind.name(),
            Self::Range(_) => "Range",
            Self::Lambda(_) => "лямбда",
            Self::Object(object) | Self::Struct(object) => &object.class_name,
            Self::Error(error) => &error.object.class_name,
            Self::Variant(variant) => &variant.enum_name,
            Self::Tuple(_) => "кортеж",
            Self::Place(place) => place.value.type_name(),
            Self::Cell(_) => unreachable!("{NOT_A_VALUE}"),
        }
    }

    /// Само значение, если это место, где оно лежит.
    pub fn inner(&self) -> &Self {
        match self {
            Self::Place(place) => &place.value,
            _ => self,
        }
    }

    /// Значение для другого места: структура копируется вместе со структурами внутри неё.
    pub fn copy(&self) -> Result<Self, String> {
        self.copy_at(0)
    }

    fn copy_at(&self, depth: usize) -> Result<Self, String> {
        match self {
            Self::Struct(object) => Ok(Self::Struct(Rc::new(object.copy(depth)?))),
            Self::Place(place) => place.value.copy_at(depth),
            _ => Ok(self.clone()),
        }
    }

    /// То же значение, но структура остаётся там, где лежит. `lock` это почему её нельзя менять.
    pub fn at(self, lock: Option<Lock>) -> Self {
        let keep = match &self {
            Self::Struct(_) => true,
            // Коллекция общая, менять структуры в ней нельзя, только если она в константе или
            // в ошибке.
            Self::Array(_) | Self::Hash(_) => {
                matches!(lock, Some(Lock::Constant(_) | Lock::Error))
            }
            _ => false,
        };
        if keep {
            Self::Place(Rc::new(Place { value: self, lock }))
        } else {
            self
        }
    }

    /// Почему структуру нельзя менять. Без места это результат вызова, то есть копия.
    pub fn lock(&self) -> Option<Lock> {
        match self {
            Self::Place(place) => place.lock.clone(),
            Self::Struct(_) => Some(Lock::Copy),
            Self::Error(_) => Some(Lock::Error),
            _ => None,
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

    pub fn tuple(parts: Vec<Value>) -> Self {
        Self::Tuple(Rc::new(Tuple { parts }))
    }

    pub fn cell(value: Value) -> Self {
        Self::Cell(Rc::new(Cell(RefCell::new(value))))
    }

    /// Ячейка переменной консоли, которой ещё ничего не присвоили. Внутри лежит то, чего
    /// в обычной ячейке не бывает: другая ячейка.
    pub fn empty_cell() -> Self {
        Self::cell(Self::cell(Self::Nil))
    }

    pub fn is_empty_cell(&self) -> bool {
        matches!(&*self.as_cell().0.borrow(), Self::Cell(_))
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

    /// Объект, структура или ошибка из переменной IR, где лежит именно она.
    pub fn as_object(&self) -> &Rc<Object> {
        self.object()
            .expect("в этой переменной всегда объект, структура или ошибка")
    }

    pub fn object(&self) -> Option<&Rc<Object>> {
        match self.inner() {
            Self::Object(object) | Self::Struct(object) => Some(object),
            Self::Error(error) => Some(&error.object),
            _ => None,
        }
    }

    /// Текст для `puts`, `to_s` и `#{}`. Ошибка это текст для `panic`.
    pub fn text(&self, program: &Program) -> Result<Vec<Piece>, String> {
        let mut writer = Writer::new(program);
        match self {
            Self::Nil => {}
            Self::Symbol(text) | Self::Str(text) => writer.text.push_str(text),
            _ => writer.code(self, 0)?,
        }
        Ok(writer.finish())
    }

    /// Текст значения, как его пишут в коде: так оно выглядит внутри массива.
    pub fn code_text(&self, program: &Program) -> Result<Vec<Piece>, String> {
        let mut writer = Writer::new(program);
        writer.code(self, 0)?;
        Ok(writer.finish())
    }

    /// Обычный вид этого объекта. У значений внутри него свой `to_s` вызываем как всегда.
    pub fn plain_text(&self, program: &Program) -> Result<Vec<Piece>, String> {
        let mut writer = Writer::new(program);
        let object = self.object().expect("`super` бывает только у объекта");
        writer.fields(self, object, 0)?;
        Ok(writer.finish())
    }

    /// Текст для `panic`: свой `to_s` не вызываем, он сам может упасть и закрыть причину.
    pub fn shown(&self, program: &Program) -> String {
        let mut writer = Writer::new(program);
        writer.own_to_s = false;
        match writer.code(self, 0) {
            Ok(()) => writer.text,
            Err(_) => format!("`{}`", self.type_name()),
        }
    }

    /// Имя класса объекта, если это объект или он есть внутри коллекции, структуры, ошибки,
    /// варианта или кортежа.
    pub fn object_inside(&self) -> Option<Rc<str>> {
        let mut values = vec![self.clone()];
        // Массив может лежать сам в себе, а вариант, кортеж и ошибка сразу в нескольких местах,
        // поэтому каждый смотрим один раз.
        let mut seen: HashSet<*const ()> = HashSet::new();
        while let Some(value) = values.pop() {
            match value {
                Self::Object(object) => return Some(object.class_name.clone()),
                Self::Array(array) if seen.insert(Rc::as_ptr(&array).cast()) => {
                    values.extend(array.items.borrow().iter().cloned());
                }
                Self::Hash(table) | Self::Set(table) if seen.insert(Rc::as_ptr(&table).cast()) => {
                    let Ok(()) = table.each(|key, value| {
                        values.extend([key.clone(), value.clone()]);
                        Ok::<(), Infallible>(())
                    });
                }
                Self::Variant(variant) if seen.insert(Rc::as_ptr(&variant).cast()) => {
                    values.extend(variant.data.iter().cloned());
                }
                Self::Tuple(tuple) if seen.insert(Rc::as_ptr(&tuple).cast()) => {
                    values.extend(tuple.parts.iter().cloned());
                }
                Self::Error(error) if seen.insert(Rc::as_ptr(&error.object).cast()) => {
                    values.extend(error.object.values());
                }
                Self::Struct(object) => {
                    values.extend(object.values());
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
    /// Объект или структура, у которой надо вызвать свой `to_s`.
    Object(Value),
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
    /// Вызывать ли свой `to_s`.
    own_to_s: bool,
}

impl<'a> Writer<'a> {
    fn new(program: &'a Program) -> Self {
        Self {
            program,
            pieces: Vec::new(),
            text: String::new(),
            around: Vec::new(),
            own_to_s: true,
        }
    }

    fn finish(mut self) -> Vec<Piece> {
        self.pieces.push(Piece::Text(self.text));
        self.pieces
    }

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
                check_nesting(depth, "массивов")?;
                self.list("[", &array.items.borrow(), "]", depth)?;
            }
            Value::Hash(table) => {
                check_nesting(depth, "`Hash`")?;
                self.hash(table, depth)?;
            }
            Value::Set(table) => {
                check_nesting(depth, "`Set`")?;
                self.set(table, depth)?;
            }
            Value::Tuple(tuple) => {
                check_nesting(depth, "кортежей")?;
                self.list("(", &tuple.parts, ")", depth)?;
            }
            Value::Range(range) => write!(out, "{range}").expect("в строку пишем всегда"),
            Value::Lambda(_) => out.push_str("<lambda>"),
            Value::Object(object) | Value::Struct(object) => self.object(value, object, depth)?,
            Value::Error(error) => self.error(value, &error.object, depth)?,
            Value::Variant(variant) => self.variant(variant, depth)?,
            Value::Place(place) => self.code(&place.value, depth)?,
            Value::Cell(_) => unreachable!("{NOT_A_VALUE}"),
        }
        Ok(())
    }

    /// Значения через запятую между `open` и `close`.
    fn list(
        &mut self,
        open: &str,
        items: &[Value],
        close: &str,
        depth: usize,
    ) -> Result<(), String> {
        self.text.push_str(open);
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                self.text.push_str(", ");
            }
            self.code(item, depth + 1)?;
        }
        self.text.push_str(close);
        Ok(())
    }

    /// `{"a" => 1}`
    fn hash(&mut self, table: &Table, depth: usize) -> Result<(), String> {
        let mut before = "{";
        table.each(|key, value| {
            self.text.push_str(std::mem::replace(&mut before, ", "));
            self.code(key, depth + 1)?;
            self.text.push_str(" => ");
            self.code(value, depth + 1)
        })?;
        self.text
            .push_str(if table.size() == 0 { "{}" } else { "}" });
        Ok(())
    }

    /// `Set[1, 2]`
    fn set(&mut self, table: &Table, depth: usize) -> Result<(), String> {
        let mut before = "";
        self.text.push_str("Set[");
        table.each(|key, _| {
            self.text.push_str(std::mem::replace(&mut before, ", "));
            self.code(key, depth + 1)
        })?;
        self.text.push(']');
        Ok(())
    }

    /// `pending` или `paid(sum: 100)`
    fn variant(&mut self, variant: &Variant, depth: usize) -> Result<(), String> {
        let about = &self.program.enums[variant.of].variants[variant.variant];
        self.text.push_str(&about.name);
        if variant.data.is_empty() {
            return Ok(());
        }
        check_nesting(depth, "вариантов")?;
        for (i, (name, value)) in about.data.iter().zip(&variant.data).enumerate() {
            let before = if i == 0 { "(" } else { ", " };
            write!(self.text, "{before}{name}: ").expect("в строку пишем всегда");
            self.code(value, depth + 1)?;
        }
        self.text.push(')');
        Ok(())
    }

    fn object(&mut self, value: &Value, object: &Rc<Object>, depth: usize) -> Result<(), String> {
        let class = &self.program.classes[object.class];
        if self.own_to_s && class.method("to_s").is_some() {
            let text = std::mem::take(&mut self.text);
            self.pieces.push(Piece::Text(text));
            let lock = Some(Lock::Operator("to_s".into()));
            self.pieces.push(Piece::Object(value.copy()?.at(lock)));
            return Ok(());
        }
        self.fields(value, object, depth)
    }

    /// Текст из `message`, без кавычек даже внутри массива. Без `to_s` это имя и поля.
    fn error(&mut self, value: &Value, object: &Rc<Object>, depth: usize) -> Result<(), String> {
        if !self.own_to_s {
            return self.fields(value, object, depth);
        }
        let message = self.program.classes[object.class].field("message");
        let message = message.expect("`message` есть у каждой ошибки");
        match object.get(message, self.program)? {
            Value::Str(text) | Value::Symbol(text) => {
                self.text.push_str(&text);
                Ok(())
            }
            // До проверки типов там может лежать что угодно.
            other => {
                check_nesting(depth, "ошибок")?;
                self.code(&other, depth + 1)
            }
        }
    }

    /// `User(name: "Аня")`
    fn fields(&mut self, value: &Value, object: &Rc<Object>, depth: usize) -> Result<(), String> {
        let class = &self.program.classes[object.class];
        self.text.push_str(&class.name);
        if self.around.contains(&Rc::as_ptr(object)) {
            self.text.push_str("(...)");
            return Ok(());
        }
        if depth >= MAX_NESTING {
            return Err(match value {
                Value::Struct(_) => DEEP_STRUCTS.into(),
                Value::Error(_) => "слишком глубокая вложенность ошибок".into(),
                _ => "слишком глубокая вложенность объектов".into(),
            });
        }
        self.around.push(Rc::as_ptr(object));
        self.text.push('(');
        let mut first = true;
        for (id, field) in class.fields.iter().enumerate() {
            let not_ready = field.lazy.is_some() && object.value(id).is_none();
            if field.access == Access::Private || not_ready {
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

/// `what` это что вложено, в родительном падеже.
pub fn check_nesting(depth: usize, what: &str) -> Result<(), String> {
    if depth < MAX_NESTING {
        Ok(())
    } else {
        Err(format!("слишком глубокая вложенность {what}"))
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

#[derive(Debug)]
pub struct Variant {
    pub of: EnumId,
    /// Имя `enum`, чтобы назвать его в `panic` без программы.
    enum_name: Rc<str>,
    /// Номер варианта.
    pub variant: usize,
    pub data: Vec<Value>,
}

impl Variant {
    pub fn value(program: &Program, of: EnumId, variant: usize, data: Vec<Value>) -> Value {
        Value::Variant(Rc::new(Self {
            of,
            enum_name: program.enums[of].name.clone(),
            variant,
            data,
        }))
    }
}

impl Drop for Variant {
    fn drop(&mut self) {
        release(std::mem::take(&mut self.data));
    }
}

#[derive(Debug)]
pub struct Tuple {
    /// Две или больше.
    pub parts: Vec<Value>,
}

impl Drop for Tuple {
    fn drop(&mut self) {
        release(std::mem::take(&mut self.parts));
    }
}

/// Ошибка программы, созданная через `new`.
#[derive(Debug)]
pub struct Raised {
    pub object: Rc<Object>,
    /// Где её бросили. `None`, пока не бросали.
    pub place: Option<Span>,
}

impl Raised {
    pub fn value(object: Rc<Object>, place: Option<Span>) -> Value {
        Value::Error(Rc::new(Self { object, place }))
    }

    /// Имя и `message`, а если это одно и то же, то один раз.
    pub fn title(&self, program: &Program) -> String {
        let class = &program.classes[self.object.class];
        let message = class.field("message");
        let message = message.expect("`message` есть у каждой ошибки");
        let message = match self.object.get(message, program) {
            Ok(Value::Str(text) | Value::Symbol(text)) => text,
            // До проверки типов там может лежать что угодно.
            Ok(other) => other.shown(program).into(),
            Err(_) => class.name.clone(),
        };
        if message == class.name {
            return message.to_string();
        }
        format!("{}: {message}", class.name)
    }

    /// Ошибка внутри `new`: место без `lock`, поэтому её поля ещё можно записать.
    pub fn draft(object: Rc<Object>) -> Value {
        let value = Self::value(object, None);
        Value::Place(Rc::new(Place { value, lock: None }))
    }
}

/// Поля объекта класса, структуры или ошибки.
#[derive(Debug)]
pub struct Object {
    pub class: ClassId,
    /// Имя класса, чтобы назвать его в `panic` без программы.
    class_name: Rc<str>,
    fields: RefCell<Vec<Slot>>,
}

/// Место поля в объекте.
#[derive(Clone, Debug)]
enum Slot {
    /// `new` ещё не дал полю значение или `lazy` ещё не считали.
    Empty,
    /// Выражение `lazy` сейчас выполняется.
    Computing,
    Ready(Value),
}

impl Slot {
    fn value(&self) -> Option<&Value> {
        match self {
            Self::Ready(value) => Some(value),
            Self::Empty | Self::Computing => None,
        }
    }

    fn into_value(self) -> Option<Value> {
        match self {
            Self::Ready(value) => Some(value),
            Self::Empty | Self::Computing => None,
        }
    }
}

impl Object {
    pub fn new(program: &Program, class: ClassId) -> Self {
        let info = &program.classes[class];
        Self {
            class,
            class_name: info.name.clone(),
            fields: RefCell::new(vec![Slot::Empty; info.fields.len()]),
        }
    }

    pub fn get(&self, field: FieldId, program: &Program) -> Result<Value, String> {
        self.value(field)
            .ok_or_else(|| self.no_value(field, program))
    }

    /// Значение поля, если оно уже есть.
    pub fn value(&self, field: FieldId) -> Option<Value> {
        self.fields.borrow()[field].value().cloned()
    }

    /// Все значения, которые уже есть.
    fn values(&self) -> Vec<Value> {
        let fields = self.fields.borrow();
        fields.iter().filter_map(Slot::value).cloned().collect()
    }

    /// Текст `panic` о чтении поля без значения.
    pub fn no_value(&self, field: FieldId, program: &Program) -> String {
        let class = &program.classes[self.class];
        let (name, class) = (&class.fields[field].name, class.title());
        format!("у поля `{name}` {class} ещё нет значения")
    }

    /// Отмечает, что `lazy` без значения начали считать. `false`, если его уже считают.
    pub fn start(&self, field: FieldId) -> bool {
        let slot = &mut self.fields.borrow_mut()[field];
        let empty = matches!(slot, Slot::Empty);
        if empty {
            *slot = Slot::Computing;
        }
        empty
    }

    /// Считать `lazy` закончили. Если значения нет, следующее чтение начнёт заново.
    pub fn stop(&self, field: FieldId) {
        let slot = &mut self.fields.borrow_mut()[field];
        if matches!(slot, Slot::Computing) {
            *slot = Slot::Empty;
        }
    }

    fn copy(&self, depth: usize) -> Result<Self, String> {
        if depth >= MAX_NESTING {
            return Err(DEEP_STRUCTS.into());
        }
        let fields = self.fields.borrow();
        let copies = fields.iter().map(|field| match field {
            Slot::Ready(value) => value.copy_at(depth + 1).map(Slot::Ready),
            Slot::Empty | Slot::Computing => Ok(Slot::Empty),
        });
        Ok(Self {
            class: self.class,
            class_name: self.class_name.clone(),
            fields: RefCell::new(copies.collect::<Result<_, String>>()?),
        })
    }

    pub fn set(&self, field: FieldId, value: Value) {
        // Старое значение освобождаем, когда поля уже свободны.
        let old = std::mem::replace(&mut self.fields.borrow_mut()[field], Slot::Ready(value));
        drop(old);
    }

    /// Первое поле без значения, кроме `lazy`.
    pub fn missing(&self, program: &Program) -> Option<FieldId> {
        let fields = self.fields.borrow();
        let mut empty = (0..fields.len()).filter(|id| fields[*id].value().is_none());
        empty.find(|id| program.classes[self.class].fields[*id].lazy.is_none())
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        let fields = std::mem::take(self.fields.get_mut());
        release(fields.into_iter().filter_map(Slot::into_value).collect());
    }
}

/// Где лежит структура. По массиву и `Hash` тоже надо знать, что они из константы.
#[derive(Debug)]
pub struct Place {
    value: Value,
    lock: Option<Lock>,
}

/// Почему структуру нельзя менять.
#[derive(Clone, Debug)]
pub enum Lock {
    /// Результат вызова или другого выражения.
    Copy,
    Constant(ConstId),
    /// Поле класса, которое отсюда нельзя записать.
    Closed {
        class: ClassId,
        field: FieldId,
    },
    /// У поля свой сеттер. Здесь `user.position`, как это написано в коде.
    Setter(Rc<str>),
    /// Копия `self` в лямбде.
    Lambda,
    /// `self` в операторе или `to_s`.
    Operator(Rc<str>),
    /// Сама ошибка или то, что в ней лежит.
    Error,
}

impl Lock {
    /// Текст `panic` о записи в это поле.
    pub fn message(&self, program: &Program, class: ClassId, field: FieldId) -> String {
        let class = &program.classes[class];
        let of_error = class.kind == ClassKind::Error;
        let (name, class) = (&class.fields[field].name, class.title());
        let reason = match self {
            Self::Copy => "это копия, изменение пропадёт".into(),
            Self::Constant(id) => {
                let constant = &program.constants[*id].name;
                format!("она лежит в константе `{constant}`")
            }
            Self::Closed { class, field } => {
                let class = &program.classes[*class];
                let (field, class) = (&class.fields[*field], class.title());
                let (name, why) = (&field.name, field.closed());
                format!("она лежит в поле `{name}` {class}, а оно {why}")
            }
            Self::Setter(path) => {
                format!("у `{path}` свой сеттер, пиши `{path} = {path}.with({name}: ...)`")
            }
            Self::Lambda => "лямбда видит копию структуры".into(),
            Self::Operator(name) => format!("`{name}` работает с копией"),
            Self::Error if of_error => "ошибки не меняются".into(),
            Self::Error => "она лежит в ошибке, а ошибки не меняются".into(),
        };
        format!("поле `{name}` {class} менять нельзя: {reason}")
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
        if matches!(
            value,
            Value::Array(_)
                | Value::Hash(_)
                | Value::Set(_)
                | Value::Lambda(_)
                | Value::Object(_)
                | Value::Struct(_)
                | Value::Error(_)
                | Value::Variant(_)
                | Value::Tuple(_)
                | Value::Place(_)
        ) {
            release(vec![std::mem::replace(value, Value::Nil)]);
        }
    }
}

/// Вложенные значения освобождаем циклом: рекурсия на миллионе уровней уронит процесс.
/// Коллекции, лямбды, объекты, структуры, ошибки, варианты и кортежи могут лежать друг в друге, поэтому
/// цикл один на всех.
pub fn release(mut values: Vec<Value>) {
    while let Some(value) = values.pop() {
        match value {
            Value::Array(array) => {
                if let Some(mut array) = Rc::into_inner(array) {
                    values.append(array.items.get_mut());
                }
            }
            Value::Hash(table) | Value::Set(table) => {
                if let Some(mut table) = Rc::into_inner(table) {
                    values.extend(table.take());
                }
            }
            Value::Lambda(lambda) => {
                if let Some(mut lambda) = Rc::into_inner(lambda) {
                    values.append(&mut lambda.cells);
                }
            }
            Value::Object(object) | Value::Struct(object) => {
                if let Some(mut object) = Rc::into_inner(object) {
                    let fields = object.fields.get_mut().drain(..);
                    values.extend(fields.filter_map(Slot::into_value));
                }
            }
            Value::Error(error) => {
                if let Some(error) = Rc::into_inner(error) {
                    values.push(Value::Object(error.object));
                }
            }
            Value::Variant(variant) => {
                if let Some(mut variant) = Rc::into_inner(variant) {
                    values.append(&mut variant.data);
                }
            }
            Value::Tuple(tuple) => {
                if let Some(mut tuple) = Rc::into_inner(tuple) {
                    values.append(&mut tuple.parts);
                }
            }
            Value::Place(place) => {
                if let Some(place) = Rc::into_inner(place) {
                    values.push(place.value);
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

/// Обход коллекции. Заканчивается, когда это значение уничтожают.
pub enum Walk {
    Array(Rc<Array>),
    Table(Rc<Table>),
    /// Менять его нельзя, поэтому и закрывать не надо.
    Range(Rc<Range>),
}

impl Walk {
    pub fn array(array: &Rc<Array>) -> Self {
        array.walks.set(array.walks.get() + 1);
        Self::Array(array.clone())
    }

    pub fn table(table: &Rc<Table>) -> Self {
        table.start_walk();
        Self::Table(table.clone())
    }

    /// До конца обхода он не меняется.
    pub fn size(&self) -> Value {
        match self {
            Self::Array(array) => ops::size(array.items.borrow().len()),
            Self::Table(table) => ops::size(table.size()),
            Self::Range(range) => Value::Int(range.passes()),
        }
    }
}

impl Drop for Walk {
    fn drop(&mut self) {
        match self {
            Self::Array(array) => array.walks.set(array.walks.get() - 1),
            Self::Table(table) => table.end_walk(),
            Self::Range(_) => {}
        }
    }
}
