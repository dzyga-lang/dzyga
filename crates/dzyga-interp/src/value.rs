use std::cell::RefCell;
use std::collections::HashSet;
use std::convert::Infallible;
use std::fmt::Write;
use std::rc::Rc;

use dzyga_ir::{
    Access, ClassId, ClassKind, ConstId, EnumId, FieldId, FuncId, Known, Program, SlotId, Ty,
};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_runtime::strings;
use dzyga_syntax::Span;

use crate::actors::State;
use crate::falls::Actor;
use crate::fault::Fault;
use crate::futures::Future;
use crate::ops;
use crate::quick;
use crate::range::Range;
use crate::renew;
use crate::settings::HIDDEN;
use crate::table::Table;
use crate::timeouts::Address;

/// How many collections, objects, structs, errors, variants and tuples can be nested in each other
/// when printing, comparing, copying and computing `hash`.
/// An array that contains itself needs the limit too.
pub const MAX_NESTING: usize = 500;

pub const DEEP_STRUCTS: &str = "structs nested too deep";

const NOT_A_VALUE: &str = "the program does not see a cell";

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
    /// Behind `Rc`, so that the other values do not get bigger.
    Range(Rc<Range>),
    Lambda(Rc<Lambda>),
    /// `acc.async`: a call of its method does not wait for the answer.
    Post(Rc<Address>),
    Future(Rc<Future>),
    Object(Rc<Object>),
    /// Every variable, field and array element has its own `Rc`, only a place and `Place`
    /// can share it. Cloning the value does not copy the struct, `copy` is for that.
    Struct(Rc<Object>),
    /// It cannot be changed, and structs are taken out of it as copies, so it can be shared.
    Error(Rc<Raised>),
    /// A variant of an `enum`. It cannot be changed, so it can be shared.
    Variant(Rc<Variant>),
    /// It cannot be changed, and structs are taken out of it as copies, so it can be shared too.
    Tuple(Rc<Tuple>),
    /// A piece of code. Only macros have them.
    Code(Rc<Code>),
    /// A type in the place of `Type(T)`. The program can only pass it on.
    Type(Ty),
    /// A struct, an array or `Hash` before a dot, `[ ]` or `<<`, and `self` of a struct. It does
    /// not reach the program either.
    Place(Rc<Place>),
    /// A variable that a lambda sees. Stored only in IR variables, does not reach the program.
    Cell(Rc<Cell>),
}

/// What a macro gets and what it gives.
#[derive(Debug)]
pub enum Code {
    /// An argument of the call.
    Arg {
        id: usize,
        /// The value of a literal.
        value: Option<Value>,
        /// The parts of a string, for `sql"id = #{id}"` too.
        text: Option<TextParts>,
        /// What the macro needed and did not get.
        asked: std::cell::Cell<Asked>,
    },
    /// The block of the call.
    Block,
    /// `quote`, its place and the values of `$` in it.
    Quote { id: usize, values: Vec<Value> },
}

/// A string in a call of a macro. There is one more part than values.
#[derive(Debug)]
pub struct TextParts {
    /// The texts around `#{}`.
    pub parts: Vec<Value>,
    /// The code in `#{}`.
    pub values: Vec<Value>,
}

/// What a macro needed from an argument.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Asked {
    #[default]
    Nothing,
    Literal,
    Text,
}

/// Why a piece of code cannot be printed or be a part of a string.
const NO_TEXT: &str = "a piece of code has no text, the value of a literal is `name.value`";

impl Value {
    /// The elements of an array.
    pub fn items(&self) -> Option<Vec<Value>> {
        match self.inner() {
            Self::Array(array) => Some(array.items.borrow().clone()),
            _ => None,
        }
    }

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
            Self::Lambda(_) => "lambda",
            Self::Post(address) if address.is_async => "async",
            Self::Post(_) => "within",
            Self::Future(_) => "Future",
            Self::Object(object) | Self::Struct(object) => &object.class_name,
            Self::Error(error) => &error.object.class_name,
            Self::Variant(variant) => &variant.enum_name,
            Self::Tuple(_) => "tuple",
            Self::Code(_) => "a piece of code",
            Self::Type(_) => "a type",
            Self::Place(place) => place.value.type_name(),
            Self::Cell(_) => unreachable!("{NOT_A_VALUE}"),
        }
    }

    /// The value itself, if this is a place where it is stored.
    pub fn inner(&self) -> &Self {
        match self {
            Self::Place(place) => &place.value,
            _ => self,
        }
    }

    /// Whether this is the same struct or it lies in this one.
    pub fn has(&self, value: &Self) -> bool {
        match (self.inner(), value.inner()) {
            (Self::Struct(own), Self::Struct(other)) => {
                Rc::ptr_eq(own, other) || own.has_inside(value)
            }
            _ => false,
        }
    }

    /// The value for another place: a struct is copied together with the structs inside it.
    pub fn copy(&self) -> Result<Self, Fault> {
        self.copy_at(0)
    }

    fn copy_at(&self, depth: usize) -> Result<Self, Fault> {
        match self {
            Self::Struct(object) => Ok(Self::Struct(renew::note(object.copy(depth)?))),
            Self::Place(place) => place.value.copy_at(depth),
            _ => Ok(self.clone()),
        }
    }

    /// What to store in a place where `self` is now, when `new` is written there. A struct is
    /// written into the one that is already there: a method or an assignment that started earlier
    /// may still be working with that place.
    pub fn replaced(&self, new: Self) -> Self {
        match (self, &new) {
            (Self::Struct(old), Self::Struct(value))
                if old.class == value.class && !Rc::ptr_eq(old, value) && old.is_shared() =>
            {
                old.refill(value);
                self.clone()
            }
            _ => new,
        }
    }

    /// The same value, but a struct stays where it is stored. `lock` is why it cannot be changed.
    pub fn at(self, lock: Option<Lock>) -> Self {
        let keep = match &self {
            Self::Struct(_) => true,
            // A collection is shared, the structs in it are locked only if it is in a constant or
            // in an error.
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

    /// Why the struct cannot be changed. Without a place it is the result of a call, that is, a
    /// copy.
    pub fn lock(&self) -> Option<Lock> {
        match self {
            Self::Place(place) => place.lock.clone(),
            Self::Struct(_) => Some(Lock::Copy),
            Self::Error(_) => Some(Lock::Error),
            _ => None,
        }
    }

    /// How a condition understands the value: `false` and `nil` mean "no".
    pub fn truth(&self) -> bool {
        !matches!(self, Self::Nil | Self::Bool(false))
    }

    pub fn array(items: Vec<Value>) -> Self {
        Self::Array(Rc::new(Array {
            items: RefCell::new(items),
            ty: std::cell::Cell::new(Ty::Never),
            walks: std::cell::Cell::new(0),
        }))
    }

    pub fn tuple(parts: Vec<Value>) -> Self {
        Self::Tuple(Rc::new(Tuple { parts }))
    }

    pub fn cell(value: Value) -> Self {
        Self::Cell(Rc::new(Cell(RefCell::new(value))))
    }

    /// The cell of a console variable that has not been assigned yet. Inside is something
    /// that an ordinary cell never has: another cell.
    pub fn empty_cell() -> Self {
        Self::cell(Self::cell(Self::Nil))
    }

    pub fn is_empty_cell(&self) -> bool {
        matches!(&*self.as_cell().0.borrow(), Self::Cell(_))
    }

    /// The cell from an IR variable that holds exactly a cell.
    pub fn as_cell(&self) -> &Cell {
        match self {
            Self::Cell(cell) => cell,
            _ => unreachable!("this variable always holds a cell"),
        }
    }

    /// A ready string: it came from the `Text` instruction or a piece of a string in the code.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Str(text) => text,
            _ => unreachable!("this variable always holds a string"),
        }
    }

    /// An object, a struct or an error from an IR variable that holds exactly that.
    pub fn as_object(&self) -> &Rc<Object> {
        self.object()
            .expect("this variable always holds an object, a struct or an error")
    }

    pub fn object(&self) -> Option<&Rc<Object>> {
        match self.inner() {
            Self::Object(object) | Self::Struct(object) => Some(object),
            Self::Error(error) => Some(&error.object),
            _ => None,
        }
    }

    /// The text for `puts`, `to_s` and `#{}`. The error is a text for `panic`.
    pub fn text(&self, program: &Program) -> Result<Vec<Piece>, Fault> {
        if let Self::Struct(object) = self.inner()
            && program.classes[object.class].method("to_s").is_none()
            && let Some(value) = object.wrapped(program)
        {
            return value.text(program);
        }
        let mut writer = Writer::new(program);
        match self {
            Self::Nil => {}
            Self::Symbol(text) | Self::Str(text) => writer.text.push_str(text),
            _ => writer.code(self, 0)?,
        }
        Ok(writer.finish())
    }

    /// The text of the value as it is written in code: this is how it looks inside an array.
    pub fn code_text(&self, program: &Program) -> Result<Vec<Piece>, Fault> {
        let mut writer = Writer::new(program);
        writer.code(self, 0)?;
        Ok(writer.finish())
    }

    /// The usual look of this object. For the values inside it we call their own `to_s` as always.
    pub fn plain_text(&self, program: &Program) -> Result<Vec<Piece>, Fault> {
        let mut writer = Writer::new(program);
        let object = self.object().expect("only an object has `super`");
        writer.fields(self, object, 0)?;
        Ok(writer.finish())
    }

    /// The text for `panic`: we do not call an own `to_s`, it can fail itself and hide the reason.
    pub fn shown(&self, program: &Program) -> String {
        let mut writer = Writer::new(program);
        writer.own_to_s = false;
        match writer.code(self, 0) {
            Ok(()) => writer.text,
            Err(_) => format!("`{}`", self.type_name()),
        }
    }

    /// The class name of the object, if this is an object or there is one inside a collection, a
    /// struct, an error, a variant or a tuple.
    pub fn object_inside(&self) -> Option<Rc<str>> {
        let mut values = vec![self.clone()];
        // An array can contain itself, and a variant, a tuple and an error can be in several places
        // at once, so we look at each one only once.
        let mut seen: HashSet<*const ()> = HashSet::new();
        while let Some(value) = values.pop() {
            match value {
                Self::Object(object) => return Some(object.class_name.clone()),
                Self::Future(_) | Self::Post(_) => return Some(value.type_name().into()),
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

/// A part of the text of a value.
#[derive(Debug)]
pub enum Piece {
    Text(String),
    /// An object or a struct whose own `to_s` must be called, and the objects it is inside of.
    Object(Value, Vec<Rc<Object>>),
}

/// The objects whose fields are being printed while an own `to_s` runs. When the program prints
/// them again from there, they look like `User(...)`.
pub struct Printing(Vec<Rc<Object>>);

impl Printing {
    pub fn new(objects: Vec<Rc<Object>>) -> Self {
        for object in &objects {
            object.printing.set(object.printing.get() + 1);
        }
        Self(objects)
    }
}

/// An error can leave `to_s` early, so the marks are removed here.
impl Drop for Printing {
    fn drop(&mut self) {
        for object in &self.0 {
            object.printing.set(object.printing.get() - 1);
        }
    }
}

/// Builds the text of a value. An own `to_s` is not called from here: it can change what
/// we are iterating now.
struct Writer<'a> {
    program: &'a Program,
    pieces: Vec<Piece>,
    /// The text after the last ready part.
    text: String,
    /// The objects we are inside of now.
    around: Vec<*const Object>,
    /// Those of them that are objects of classes. A struct cannot get into itself.
    objects: Vec<Rc<Object>>,
    /// Whether to call an own `to_s`.
    own_to_s: bool,
}

impl<'a> Writer<'a> {
    fn new(program: &'a Program) -> Self {
        Self {
            program,
            pieces: Vec::new(),
            text: String::new(),
            around: Vec::new(),
            objects: Vec::new(),
            own_to_s: true,
        }
    }

    fn finish(mut self) -> Vec<Piece> {
        self.pieces.push(Piece::Text(self.text));
        self.pieces
    }

    /// The value as it is written in code. This is how it looks inside an array.
    fn code(&mut self, value: &Value, depth: usize) -> Result<(), Fault> {
        let out = &mut self.text;
        match value {
            Value::Nil => out.push_str("nil"),
            Value::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
            Value::Int(value) => write!(out, "{value}").expect("writing to a string works"),
            Value::Float(value) => out.push_str(&dzyga_runtime::float_text(*value)),
            Value::Symbol(name) => {
                out.push(':');
                out.push_str(name);
            }
            Value::Str(text) => out.push_str(&strings::quoted(text)),
            Value::Array(array) => {
                check_nesting(depth, "arrays")?;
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
                check_nesting(depth, "tuples")?;
                self.list("(", &tuple.parts, ")", depth)?;
            }
            Value::Range(range) => write!(out, "{range}").expect("writing to a string works"),
            Value::Lambda(_) => out.push_str("<lambda>"),
            Value::Post(_) => out.push_str("<message>"),
            Value::Future(_) => out.push_str("<future>"),
            Value::Code(_) => return Err(Fault::new(ErrorKind::Type, NO_TEXT)),
            Value::Type(_) => out.push_str("<type>"),
            Value::Object(object) | Value::Struct(object) => self.object(value, object, depth)?,
            Value::Error(error) => self.error(value, &error.object, depth)?,
            Value::Variant(variant) => self.variant(variant, depth)?,
            Value::Place(place) => self.code(&place.value, depth)?,
            Value::Cell(_) => unreachable!("{NOT_A_VALUE}"),
        }
        Ok(())
    }

    /// Values separated by commas between `open` and `close`.
    fn list(
        &mut self,
        open: &str,
        items: &[Value],
        close: &str,
        depth: usize,
    ) -> Result<(), Fault> {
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
    fn hash(&mut self, table: &Table, depth: usize) -> Result<(), Fault> {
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
    fn set(&mut self, table: &Table, depth: usize) -> Result<(), Fault> {
        let mut before = "";
        self.text.push_str("Set[");
        table.each(|key, _| {
            self.text.push_str(std::mem::replace(&mut before, ", "));
            self.code(key, depth + 1)
        })?;
        self.text.push(']');
        Ok(())
    }

    /// `pending` or `paid(sum: 100)`
    fn variant(&mut self, variant: &Variant, depth: usize) -> Result<(), Fault> {
        let about = &self.program.enums[variant.of].variants[variant.variant];
        self.text.push_str(&about.name);
        if variant.data.is_empty() {
            return Ok(());
        }
        check_nesting(depth, "variants")?;
        for (i, (name, value)) in about.data.iter().zip(&variant.data).enumerate() {
            let before = if i == 0 { "(" } else { ", " };
            write!(self.text, "{before}{name}: ").expect("writing to a string works");
            self.code(value, depth + 1)?;
        }
        self.text.push(')');
        Ok(())
    }

    fn object(&mut self, value: &Value, object: &Rc<Object>, depth: usize) -> Result<(), Fault> {
        let class = &self.program.classes[object.class];
        if self.own_to_s && class.method("to_s").is_some() {
            let text = std::mem::take(&mut self.text);
            self.pieces.push(Piece::Text(text));
            let lock = Some(Lock::Operator("to_s".into()));
            let object = value.copy()?.at(lock);
            self.pieces
                .push(Piece::Object(object, self.objects.clone()));
            return Ok(());
        }
        self.fields(value, object, depth)
    }

    /// The text from `message`, without quotes even inside an array. Without `to_s` it is the name
    /// and the fields.
    fn error(&mut self, value: &Value, object: &Rc<Object>, depth: usize) -> Result<(), Fault> {
        if !self.own_to_s {
            return self.fields(value, object, depth);
        }
        let message = self.program.classes[object.class].field("message");
        let message = message.expect("every error has `message`");
        match object.get(message, self.program)? {
            Value::Str(text) | Value::Symbol(text) => {
                self.text.push_str(&text);
                Ok(())
            }
            // Until types are checked, anything can be there.
            other => {
                check_nesting(depth, "errors")?;
                self.code(&other, depth + 1)
            }
        }
    }

    /// `User(name: "Anya")`
    fn fields(&mut self, value: &Value, object: &Rc<Object>, depth: usize) -> Result<(), Fault> {
        let class = &self.program.classes[object.class];
        self.text.push_str(&class.name);
        // What is inside an actor is seen only by its methods.
        if class.is_actor() {
            return Ok(());
        }
        let printing = self.own_to_s && object.printing.get() > 0;
        if printing || self.around.contains(&Rc::as_ptr(object)) {
            self.text.push_str("(...)");
            return Ok(());
        }
        if depth >= MAX_NESTING {
            return Err(Fault::new(
                ErrorKind::Recursion,
                match value {
                    Value::Struct(_) => DEEP_STRUCTS,
                    Value::Error(_) => "errors nested too deep",
                    _ => "objects nested too deep",
                },
            ));
        }
        self.around.push(Rc::as_ptr(object));
        let of_class = matches!(value.inner(), Value::Object(_));
        if of_class {
            self.objects.push(object.clone());
        }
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
            if !class.is_wrapper {
                write!(self.text, "{}: ", field.name).expect("writing to a string works");
            }
            if field.is_secret {
                self.text.push_str(HIDDEN);
                continue;
            }
            self.code(&object.get(id, self.program)?, depth + 1)?;
        }
        self.text.push(')');
        self.around.pop();
        if of_class {
            self.objects.pop();
        }
        Ok(())
    }
}

/// `what` is what is nested.
pub fn check_nesting(depth: usize, what: &str) -> Result<(), Fault> {
    if depth < MAX_NESTING {
        Ok(())
    } else {
        Err(Fault::new(
            ErrorKind::Recursion,
            format!("{what} nested too deep"),
        ))
    }
}

/// How this text looks inside quotes.
pub fn quoted(text: &str) -> String {
    let text = strings::quoted(text);
    text[1..text.len() - 1].to_string()
}

#[derive(Debug)]
pub struct Array {
    pub items: RefCell<Vec<Value>>,
    /// See `tags`: `Never` is no mark.
    pub ty: std::cell::Cell<Ty>,
    /// How many times the array is being iterated now. While it is not 0, the size cannot be
    /// changed.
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
    /// The cells of the variables that the lambda sees from outside.
    pub cells: Vec<Value>,
    /// What stands for `T` in the code around.
    pub env: Option<Rc<Known>>,
}

impl Drop for Lambda {
    fn drop(&mut self) {
        release(std::mem::take(&mut self.cells));
    }
}

#[derive(Debug)]
pub struct Variant {
    pub of: EnumId,
    /// The type together with the types in parentheses. `Never` if they are not known: a symbol
    /// has become a variant.
    pub ty: Ty,
    /// The name of the `enum`, to name it in `panic` without the program.
    enum_name: Rc<str>,
    /// The number of the variant.
    pub variant: usize,
    pub data: Vec<Value>,
}

impl Variant {
    pub fn value(
        program: &Program,
        (of, ty): (EnumId, Ty),
        variant: usize,
        data: Vec<Value>,
    ) -> Value {
        Value::Variant(Rc::new(Self {
            of,
            ty,
            enum_name: program.enums[of].name.clone(),
            variant,
            data,
        }))
    }

    /// The same variant with other data of the same types.
    pub fn with_data(&self, data: Vec<Value>) -> Value {
        Value::Variant(Rc::new(Self {
            of: self.of,
            ty: self.ty,
            enum_name: self.enum_name.clone(),
            variant: self.variant,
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
    /// Two or more.
    pub parts: Vec<Value>,
}

impl Drop for Tuple {
    fn drop(&mut self) {
        release(std::mem::take(&mut self.parts));
    }
}

/// An error of the program created with `new`.
#[derive(Debug)]
pub struct Raised {
    pub object: Rc<Object>,
    /// Where it was raised. `None` until it is raised.
    pub place: Option<Span>,
    /// See `Broken::is_told`.
    pub is_told: bool,
}

impl Raised {
    pub fn value(object: Rc<Object>, place: Option<Span>) -> Value {
        Self::told(object, place, false)
    }

    pub fn told(object: Rc<Object>, place: Option<Span>, is_told: bool) -> Value {
        Value::Error(Rc::new(Self {
            object,
            place,
            is_told,
        }))
    }

    /// The name and `message`, or just one of them if they are the same.
    pub fn title(&self, program: &Program) -> String {
        let class = &program.classes[self.object.class];
        let message = self.message(program);
        if *message == *class.name {
            return message;
        }
        format!("{}: {message}", class.name)
    }

    pub fn message(&self, program: &Program) -> String {
        let class = &program.classes[self.object.class];
        let message = class.field("message");
        let message = message.expect("every error has `message`");
        match self.object.get(message, program) {
            Ok(Value::Str(text) | Value::Symbol(text)) => text.to_string(),
            // Until types are checked, anything can be there.
            Ok(other) => other.shown(program),
            Err(_) => class.name.to_string(),
        }
    }

    /// An error inside `new`: a place without `lock`, so its fields can still be written.
    pub fn draft(object: Rc<Object>) -> Value {
        let value = Self::value(object, None);
        Value::Place(Rc::new(Place { value, lock: None }))
    }
}

/// The fields of an object of a class, a struct or an error.
#[derive(Debug)]
pub struct Object {
    pub class: ClassId,
    /// The type together with the types in parentheses.
    pub ty: Ty,
    /// The name of the class, to name it in `panic` without the program.
    class_name: Rc<str>,
    fields: RefCell<Vec<Slot>>,
    /// How many running `to_s` calls this object is waiting for, see `Printing`.
    printing: std::cell::Cell<u32>,
    /// Fields of decorators, each value is a cell.
    slots: RefCell<Vec<(SlotId, Value)>>,
    /// It is the value of a `config`: nobody changes it, so actors share it.
    pub is_config: bool,
    actor: Option<Box<Actor>>,
    /// `new` has not finished yet, or a method of an object with `invariant` is running: nobody
    /// checks it until the end.
    is_open: std::cell::Cell<bool>,
    /// The number of the object that this one is a copy of, see `number`.
    copy_of: Option<u64>,
}

/// The place of a field in an object.
#[derive(Clone, Debug)]
enum Slot {
    /// `new` has not given the field a value yet, or `lazy` has not been computed yet.
    Empty,
    /// The `lazy` expression is running now.
    Computing,
    Ready(Value),
    /// What the `lazy` expression has given.
    Computed(Value),
}

impl Slot {
    fn value(&self) -> Option<&Value> {
        match self {
            Self::Ready(value) | Self::Computed(value) => Some(value),
            Self::Empty | Self::Computing => None,
        }
    }

    fn into_value(self) -> Option<Value> {
        match self {
            Self::Ready(value) | Self::Computed(value) => Some(value),
            Self::Empty | Self::Computing => None,
        }
    }
}

impl Object {
    /// The value inside `struct OrderId(Int)`.
    fn wrapped(&self, program: &Program) -> Option<Value> {
        let is_wrapper = program.classes[self.class].is_wrapper;
        is_wrapper.then(|| self.value(0)).flatten()
    }

    pub fn new(program: &Program, class: ClassId, ty: Ty) -> Self {
        let info = &program.classes[class];
        Self {
            class,
            ty,
            class_name: info.name.clone(),
            fields: RefCell::new(vec![Slot::Empty; info.fields.len()]),
            printing: std::cell::Cell::new(0),
            slots: RefCell::default(),
            is_config: info.is_config,
            actor: info.is_actor().then(|| Box::new(Actor::new())),
            is_open: true.into(),
            copy_of: None,
        }
    }

    /// What an actor is doing. `None` if it is not an actor.
    pub fn state(&self) -> Option<State> {
        Some(self.actor()?.state.get())
    }

    pub fn set_state(&self, state: State) {
        if let Some(actor) = &self.actor {
            actor.state.set(state);
        }
    }

    pub fn actor(&self) -> Option<&Actor> {
        self.actor.as_deref()
    }

    /// Takes away all the values, together with those of `lazy` and of decorators.
    pub fn clear(&self) {
        let count = self.fields.borrow().len();
        self.clear_to(count);
    }

    /// The same, and then the object has so many fields.
    pub fn clear_to(&self, count: usize) {
        let old = self.fields.replace(vec![Slot::Empty; count]);
        let slots = self.slots.take();
        drop((old, slots));
    }

    /// What the expressions of `lazy` and `@memoized` have given will be computed again. `memoized`
    /// is the functions of `@memoized`.
    pub fn forget(&self, memoized: &HashSet<FuncId>) {
        let mut old = Vec::new();
        for slot in self.fields.borrow_mut().iter_mut() {
            if matches!(slot, Slot::Computed(_)) {
                old.extend(std::mem::replace(slot, Slot::Empty).into_value());
            }
        }
        let gone = |(slot, _): &mut (SlotId, Value)| memoized.contains(&slot.func);
        let slots: Vec<_> = self.slots.borrow_mut().extract_if(.., gone).collect();
        old.extend(slots.into_iter().map(|(_, value)| value));
        release(old);
    }

    pub fn is_open(&self) -> bool {
        self.is_open.get()
    }

    pub fn set_open(&self, is_open: bool) {
        self.is_open.set(is_open);
    }

    /// What tells objects apart in `hash`. While the object is stored somewhere, its address will
    /// not be taken. A copy for another actor has the number of the first object: then the keys in
    /// the copy of a `Hash` stay in their places.
    pub fn number(&self) -> u64 {
        let address = std::ptr::from_ref(self).addr() as u64;
        self.copy_of.unwrap_or(address)
    }

    /// The values of the fields and then the cells of decorators, without what is not there yet.
    pub fn parts(&self) -> Vec<Value> {
        let slots = self.slots.borrow();
        let slots = slots.iter().map(|(_, cell)| cell.clone());
        self.values().into_iter().chain(slots).collect()
    }

    /// A new object of the same class. Its parts are added by `fill`.
    pub fn without_parts(&self) -> Self {
        Self {
            class: self.class,
            ty: self.ty,
            class_name: self.class_name.clone(),
            fields: RefCell::new(vec![Slot::Empty; self.fields.borrow().len()]),
            printing: std::cell::Cell::new(0),
            slots: RefCell::default(),
            is_config: self.is_config,
            actor: None,
            is_open: false.into(),
            copy_of: Some(self.number()),
        }
    }

    /// Puts here the copies of what `parts` gives for `from`.
    pub fn fill(&self, from: &Self, parts: Vec<Value>) {
        let mut parts = parts.into_iter();
        for (field, old) in from.fields.borrow().iter().enumerate() {
            if old.value().is_some() {
                let value = parts.next().expect("there is a copy of each field");
                self.set(field, value);
                self.keep_mark(field, old);
            }
        }
        for ((slot, _), cell) in from.slots.borrow().iter().zip(parts) {
            self.set_slot(*slot, cell);
        }
    }

    pub fn get(&self, field: FieldId, program: &Program) -> Result<Value, Fault> {
        self.value(field)
            .ok_or_else(|| Fault::new(ErrorKind::NoValue, self.no_value(field, program)))
    }

    /// The value of a `lazy` field from its expression.
    pub fn set_computed(&self, field: FieldId, value: Value) {
        self.set(field, value);
        self.mark_computed(field);
    }

    fn mark_computed(&self, field: FieldId) {
        let slot = &mut self.fields.borrow_mut()[field];
        if let Slot::Ready(value) = std::mem::replace(slot, Slot::Empty) {
            *slot = Slot::Computed(value);
        }
    }

    /// The value has just been written, and `from` is where it was copied from.
    fn keep_mark(&self, field: FieldId, from: &Slot) {
        if matches!(from, Slot::Computed(_)) {
            self.mark_computed(field);
        }
    }

    /// The cell of a field of a decorator, if it is already there.
    pub fn slot(&self, slot: SlotId) -> Option<Value> {
        let slots = self.slots.borrow();
        let found = slots.iter().find(|(known, _)| *known == slot);
        found.map(|(_, cell)| cell.clone())
    }

    pub fn set_slot(&self, slot: SlotId, cell: Value) {
        self.slots.borrow_mut().push((slot, cell));
    }

    /// The value of the field, if it is a number or a `Bool`.
    pub fn plain_value(&self, field: FieldId) -> Option<Value> {
        match &self.fields.borrow()[field] {
            Slot::Ready(value) => quick::number(value),
            _ => None,
        }
    }

    /// The value of the field, if there is one already.
    pub fn value(&self, field: FieldId) -> Option<Value> {
        self.fields.borrow()[field].value().cloned()
    }

    /// All the values that are already there.
    pub fn values(&self) -> Vec<Value> {
        let fields = self.fields.borrow();
        fields.iter().filter_map(Slot::value).cloned().collect()
    }

    /// The `panic` text about reading a field without a value.
    pub fn no_value(&self, field: FieldId, program: &Program) -> String {
        let class = &program.classes[self.class];
        let (name, class) = (&class.fields[field].name, class.title());
        format!("field `{name}` of {class} has no value yet")
    }

    /// Marks that computing a `lazy` without a value has started. `false` if it is already being
    /// computed.
    pub fn start(&self, field: FieldId) -> bool {
        let slot = &mut self.fields.borrow_mut()[field];
        let empty = matches!(slot, Slot::Empty);
        if empty {
            *slot = Slot::Computing;
        }
        empty
    }

    /// Computing `lazy` is over. If there is no value, the next read will start again.
    pub fn stop(&self, field: FieldId) {
        let slot = &mut self.fields.borrow_mut()[field];
        if matches!(slot, Slot::Computing) {
            *slot = Slot::Empty;
        }
    }

    fn copy(&self, depth: usize) -> Result<Self, Fault> {
        if depth >= MAX_NESTING {
            return Err(Fault::new(ErrorKind::Recursion, DEEP_STRUCTS));
        }
        let fields = self.fields.borrow();
        let copies = fields.iter().map(|field| match field {
            Slot::Ready(value) => value.copy_at(depth + 1).map(Slot::Ready),
            Slot::Computed(value) => value.copy_at(depth + 1).map(Slot::Computed),
            Slot::Empty | Slot::Computing => Ok(Slot::Empty),
        });
        Ok(Self {
            class: self.class,
            ty: self.ty,
            class_name: self.class_name.clone(),
            fields: RefCell::new(copies.collect::<Result<_, Fault>>()?),
            printing: std::cell::Cell::new(0),
            slots: RefCell::default(),
            is_config: self.is_config,
            actor: None,
            is_open: true.into(),
            copy_of: None,
        })
    }

    /// Whether this struct lies in a field of this one, at any depth.
    pub fn has_inside(&self, value: &Value) -> bool {
        let fields = self.fields.borrow();
        fields
            .iter()
            .any(|field| field.value().is_some_and(|own| own.has(value)))
    }

    pub fn set(&self, field: FieldId, value: Value) {
        let value = match self.fields.borrow()[field].value() {
            Some(old) => old.replaced(value),
            None => value,
        };
        // Drop the old value when the fields are already free.
        let old = std::mem::replace(&mut self.fields.borrow_mut()[field], Slot::Ready(value));
        drop(old);
    }

    /// Whether something else looks at this struct or at a struct inside it.
    fn is_shared(self: &Rc<Self>) -> bool {
        Rc::strong_count(self) > 1
            || self.fields.borrow().iter().any(|field| match field {
                Slot::Ready(Value::Struct(inner)) | Slot::Computed(Value::Struct(inner)) => {
                    inner.is_shared()
                }
                _ => false,
            })
    }

    /// Takes all the fields of another struct of the same class.
    fn refill(&self, new: &Self) {
        for (id, field) in new.fields.borrow().iter().enumerate() {
            match field {
                Slot::Ready(value) | Slot::Computed(value) => {
                    self.set(id, value.clone());
                    self.keep_mark(id, field);
                }
                Slot::Empty | Slot::Computing => {
                    let old = std::mem::replace(&mut self.fields.borrow_mut()[id], Slot::Empty);
                    drop(old);
                }
            }
        }
    }

    /// The first field without a value, except `lazy`.
    fn missing(&self, program: &Program) -> Option<FieldId> {
        let fields = self.fields.borrow();
        let mut empty = (0..fields.len()).filter(|id| fields[*id].value().is_none());
        empty.find(|id| program.classes[self.class].fields[*id].lazy.is_none())
    }

    /// Whether `new` can give the object away.
    pub fn check_ready(&self, program: &Program) -> Result<(), Fault> {
        let Some(field) = self.missing(program) else {
            return Ok(());
        };
        let class = &program.classes[self.class];
        let (name, maker, class) = (&class.fields[field].name, class.maker(), &class.name);
        Err(Fault::new(
            ErrorKind::NoValue,
            format!(
                "field `{name}` has no value after `{class}.{maker}`: the setter did not write it"
            ),
        ))
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        let fields = std::mem::take(self.fields.get_mut());
        let slots = std::mem::take(self.slots.get_mut());
        let slots = slots.into_iter().map(|(_, value)| value);
        let fields = fields.into_iter().filter_map(Slot::into_value);
        let own = self.actor.iter_mut().flat_map(|actor| actor.take());
        release(fields.chain(slots).chain(own).collect());
    }
}

/// Where the struct is stored. For an array and `Hash` we also need to know they are from a
/// constant.
#[derive(Debug)]
pub struct Place {
    value: Value,
    lock: Option<Lock>,
}

/// Why the struct cannot be changed.
#[derive(Clone, Debug)]
pub enum Lock {
    /// The result of a call or of another expression.
    Copy,
    Constant(ConstId),
    /// A field of a class that cannot be written from here.
    Closed {
        class: ClassId,
        field: FieldId,
    },
    /// The field has its own setter. Here is `user.position` as it is written in the code.
    Setter(Rc<str>),
    /// The copy of `self` in a lambda.
    Lambda,
    /// `self` in an operator or `to_s`.
    Operator(Rc<str>),
    /// The error itself or something stored in it.
    Error,
}

impl Lock {
    /// The `panic` text about writing to this field.
    pub fn message(&self, program: &Program, class: ClassId, field: FieldId) -> String {
        let class = &program.classes[class];
        let of_error = class.kind == ClassKind::Error;
        let (name, class) = (&class.fields[field].name, class.title());
        let reason = match self {
            Self::Setter(path) => {
                format!("`{path}` has its own setter, write `{path} = {path}.with({name}: ...)`")
            }
            Self::Error if of_error => "errors never change".into(),
            lock => lock.reason(program),
        };
        format!("field `{name}` of {class} cannot be changed: {reason}")
    }

    /// Why the struct cannot be changed.
    pub fn reason(&self, program: &Program) -> String {
        match self {
            Self::Copy => "it is a copy, the change would be lost".into(),
            Self::Constant(id) => {
                let constant = &program.constants[*id].name;
                format!("the struct is in constant `{constant}`")
            }
            Self::Closed { class, field } => {
                let class = &program.classes[*class];
                if class.is_wrapper {
                    return class.never_written();
                }
                let (field, class) = (&class.fields[*field], class.title());
                let (name, why) = (&field.name, field.closed());
                format!("the struct is in field `{name}` of {class}, and the field is {why}")
            }
            Self::Setter(path) => format!("`{path}` has its own setter"),
            Self::Lambda => "the lambda sees a copy of the struct".into(),
            Self::Operator(name) => format!("`{name}` works with a copy"),
            Self::Error => "the struct is in an error, and errors never change".into(),
        }
    }
}

#[derive(Debug)]
pub struct Cell(RefCell<Value>);

impl Cell {
    pub fn get(&self) -> Value {
        self.0.borrow().clone()
    }

    pub fn set(&self, value: Value) {
        let value = self.0.borrow().replaced(value);
        // Drop the old value when the cell is already free.
        let old = self.0.replace(value);
        drop(old);
    }
}

impl Drop for Cell {
    fn drop(&mut self) {
        let value = self.0.get_mut();
        // A simple value holds nothing inside.
        if matches!(
            value,
            Value::Array(_)
                | Value::Hash(_)
                | Value::Set(_)
                | Value::Lambda(_)
                | Value::Post(_)
                | Value::Future(_)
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

/// We free nested values in a loop: recursion over a million levels would crash the process.
/// Collections, lambdas, objects, structs, errors, variants and tuples can be inside each other, so
/// there is one loop for all of them.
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
            Value::Future(future) => {
                let future = Rc::into_inner(future);
                values.extend(future.and_then(Future::into_value));
            }
            Value::Post(address) => {
                let address = Rc::into_inner(address);
                values.extend(address.map(|address| Value::Object(address.actor)));
            }
            Value::Object(object) | Value::Struct(object) => {
                if let Some(mut object) = Rc::into_inner(object) {
                    let fields = object.fields.get_mut().drain(..);
                    values.extend(fields.filter_map(Slot::into_value));
                    values.extend(object.actor.iter_mut().flat_map(|actor| actor.take()));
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

/// An iteration over a collection. It ends when this value is dropped.
pub enum Walk {
    Array(Rc<Array>),
    Table(Rc<Table>),
    /// It cannot be changed, so there is no need to lock it.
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

    /// It does not change until the end of the iteration.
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
