//! Types of values. What we do not check yet is `Dynamic`, see `later`. The interpreter does not
//! look at types.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dzyga_syntax::ast::{ClassKind, Type, TypeKind};
use dzyga_syntax::{Error, Span};

use crate::ir::{inherits, related};
use crate::structs::{Misfit, Use, arrange, is_exact};
use crate::{
    ArrayId, Arrays, Bang, BinaryOp, Class, ClassId, ConstId, Enum, EnumId, FieldId, FuncId,
    InstrKind, Literal, Method, MethodParam, OuterVar, Ty, UnaryOp, Var, VarId, Written,
};

/// Something in a signature or in a body that `dzyga build` cannot do yet. It does not get in the
/// way of other commands.
#[derive(Clone, Debug, PartialEq)]
pub struct Unsupported {
    /// The function with this place: it does not matter if nobody calls the function.
    pub func: FuncId,
    pub error: Error,
}

/// The type of a value that we do not check yet: next to it the check says nothing. With
/// `DZYGA_LATER` in the environment a debug build lists the places in the compiler and in the
/// program that still come here.
#[track_caller]
pub fn later(span: Span) -> Ty {
    #[cfg(debug_assertions)]
    {
        static SHOW: std::sync::LazyLock<bool> =
            std::sync::LazyLock::new(|| std::env::var_os("DZYGA_LATER").is_some());
        if *SHOW {
            let place = std::panic::Location::caller();
            eprintln!("later: {place}, program: {}..{}", span.start, span.end);
        }
    }
    let _ = span;
    Ty::Dynamic
}

/// The type of a value after an error about it: one error is enough.
pub fn told() -> Ty {
    Ty::Dynamic
}

/// `Array(item)`, or `later` if we do not check arrays of such elements yet.
#[track_caller]
pub fn array_of(arrays: &RefCell<Arrays>, item: Ty, span: Span) -> Ty {
    let found = arrays.borrow_mut().of(item);
    match found {
        Some(array) => array,
        None if item == Ty::Dynamic => item,
        None => later(span),
    }
}

/// Methods of an array that are not checked yet.
const ARRAY_METHODS: &[&str] = &[
    "first",
    "last",
    "include?",
    "sum",
    "sort",
    "sort_in_place",
    "each",
    "map",
    "select",
    "join",
];

/// The result of a method of a string.
enum Gives {
    Type(Ty),
    /// `Array(String)`
    Parts,
    /// It can be `nil`.
    Maybe,
}

/// How many arguments the method of a string needs at least, their types and the result.
fn text_method(name: &str) -> Option<(usize, &'static [Ty], Gives)> {
    let text = Gives::Type(Ty::Text);
    Some(match name {
        "to_i" | "to_f" => (0, &[], Gives::Maybe),
        "strip" | "downcase" | "upcase" => (0, &[], text),
        "size" => (0, &[], Gives::Type(Ty::Int)),
        "empty?" => (0, &[], Gives::Type(Ty::Bool)),
        "chars" => (0, &[], Gives::Parts),
        "split" => (0, &[Ty::Text], Gives::Parts),
        "include?" | "start_with?" | "end_with?" => (1, &[Ty::Text], Gives::Type(Ty::Bool)),
        "index" => (1, &[Ty::Text], Gives::Maybe),
        "sub" | "gsub" => (2, &[Ty::Text, Ty::Text], text),
        "ljust" | "rjust" => (1, &[Ty::Int, Ty::Text], text),
        _ => return None,
    })
}

/// `method `name` takes ...`: `min` and `max` are how many arguments it can have.
fn wrong_count(name: &str, min: usize, max: usize) -> String {
    let count = match (min, max) {
        (0, 0) => "no arguments",
        (0, _) => "at most one argument",
        (1, 1) => "one argument",
        (1, _) => "one or two arguments",
        _ => "two arguments",
    };
    format!("method `{name}` takes {count}")
}

fn no_block(name: &str) -> String {
    format!("method `{name}` does not take a block")
}

/// `x.name(...)`
struct Dotted<'a> {
    name: &'a str,
    /// `name!`
    bang: bool,
    args: &'a [VarId],
    written: &'a Written,
    /// Whether there is a block.
    block: bool,
}

impl Dotted<'_> {
    fn check_bang(&self, bang: Bang) -> Result<(), String> {
        if self.bang {
            bang.check(self.name)
        } else {
            Ok(())
        }
    }
}

impl Ty {
    /// `[]` until we know what lies in it.
    pub const EMPTY: Self = Self::Array(0);

    /// As it is written in a program. Names of structs and types of elements are only in the
    /// program: `type_name`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Never => "no value",
            Self::Dynamic => "Dynamic",
            Self::Int => "Int",
            Self::Float => "Float",
            Self::Bool => "Bool",
            Self::Nil => "nil",
            Self::Text => "String",
            Self::Symbol => "Symbol",
            Self::Range => "Range",
            Self::Struct(_) => "struct",
            Self::Class(_) => "class",
            Self::Enum(_) => "enum",
            Self::Error(_) => "Error",
            Self::Array(_) => "Array",
            Self::Optional(_) => "nil",
        }
    }

    pub fn is_number(self) -> bool {
        matches!(self, Self::Int | Self::Float)
    }

    /// Whether we know enough to talk about an error.
    pub fn is_known(self) -> bool {
        !matches!(self, Self::Never | Self::Dynamic)
    }

    /// The type of objects of this class, of this struct or of this `error`.
    pub fn of_class(kind: ClassKind, id: ClassId) -> Self {
        match kind {
            ClassKind::Class => Self::Class(id),
            ClassKind::Struct => Self::Struct(id),
            ClassKind::Error => Self::Error(Some(id)),
        }
    }

    /// The class, the struct or the `error` with this type.
    pub fn class(self) -> Option<ClassId> {
        match self {
            Self::Class(id) | Self::Struct(id) | Self::Error(Some(id)) => Some(id),
            _ => None,
        }
    }

    /// Whether a value of type `got` can be where `self` is written, if it does not depend on
    /// parents and `?`, see `accepts`.
    pub fn accepts(self, got: Self) -> bool {
        let arrays = matches!((self, got), (Self::Array(_), Self::Array(_)));
        self == got
            || !self.is_known()
            || !got.is_known()
            || arrays && (self == Self::EMPTY || got == Self::EMPTY)
    }
}

/// Whether a value of type `got` can be where `want` is written. A subclass can be instead of its
/// ancestor, and `T` instead of `T?`.
pub fn accepts(classes: &[Class], arrays: &Arrays, want: Ty, got: Ty) -> bool {
    match (want, got) {
        (Ty::Optional(_), Ty::Nil) => true,
        (Ty::Optional(want), got) => {
            let got = arrays.without_nil(got);
            accepts(classes, arrays, arrays.item(want), got)
        }
        (Ty::Class(want), Ty::Class(got)) => inherits(classes, got, want),
        (Ty::Error(None), Ty::Error(_)) => true,
        _ => want.accepts(got),
    }
}

/// The name for an error message, the full one: `Shop::Size`.
pub fn type_name(classes: &[Class], enums: &[Enum], arrays: &Arrays, ty: Ty) -> String {
    match ty {
        Ty::Array(id) if ty != Ty::EMPTY => {
            let item = type_name(classes, enums, arrays, arrays.item(id));
            format!("Array({item})")
        }
        Ty::Optional(id) => {
            let inner = type_name(classes, enums, arrays, arrays.item(id));
            format!("{inner}?")
        }
        Ty::Struct(id) | Ty::Class(id) | Ty::Error(Some(id)) => classes[id].name.to_string(),
        Ty::Enum(id) => enums[id].name.to_string(),
        ty => ty.name().into(),
    }
}

/// The written type if the language has it by itself and we check it.
pub fn written(ty: &Type) -> Option<Ty> {
    match &ty.kind {
        TypeKind::Nil => Some(Ty::Nil),
        TypeKind::Named { path, args } if args.is_empty() => match path.as_slice() {
            [name] => Some(match name.as_str() {
                "Int" => Ty::Int,
                "Float" => Ty::Float,
                "Bool" => Ty::Bool,
                "String" => Ty::Text,
                "Symbol" => Ty::Symbol,
                "Range" => Ty::Range,
                "Error" => Ty::Error(None),
                _ => return None,
            }),
            _ => None,
        },
        _ => None,
    }
}

/// The type for an error message.
pub fn text(ty: &Type) -> String {
    let list = |types: &[Type]| types.iter().map(text).collect::<Vec<_>>().join(", ");
    match &ty.kind {
        TypeKind::Nil => "nil".into(),
        TypeKind::Named { path, args } if args.is_empty() => path.join("::"),
        TypeKind::Named { path, args } => format!("{}({})", path.join("::"), list(args)),
        TypeKind::Optional(ty) => format!("{}?", text(ty)),
        TypeKind::Tuple(parts) => format!("({})", list(parts)),
        TypeKind::Function { params, result, .. } => {
            format!("({}) -> {}", list(params), text(result))
        }
    }
}

/// What to do when a value of the other type is needed.
pub fn advice(classes: &[Class], enums: &[Enum], arrays: &Arrays, want: Ty, got: Ty) -> String {
    let inner = arrays.without_nil(got);
    if matches!(got, Ty::Optional(_)) && accepts(classes, arrays, want, inner) {
        return ". It can be `nil`: check it with `if` or write a value for `nil` after `??`"
            .into();
    }
    match (arrays.without_nil(want), inner) {
        (Ty::Float, Ty::Int) => ", write `.to_f`".into(),
        (Ty::Int, Ty::Float) => ", write `.round`, `.floor` or `.to_i`".into(),
        (Ty::Enum(id), Ty::Symbol) => {
            let name = &enums[id].name;
            format!(", write the type of the variable: `name : {name} = ...`")
        }
        _ => earlier(classes, enums, want, got),
    }
}

/// In the console a class can be declared again, and then two types have one name.
fn earlier(classes: &[Class], enums: &[Enum], a: Ty, b: Ty) -> String {
    let same = match (a, b) {
        (Ty::Enum(a), Ty::Enum(b)) => a != b && enums[a].name == enums[b].name,
        _ => match (a.class(), b.class()) {
            (Some(a), Some(b)) => a != b && classes[a].name == classes[b].name,
            _ => false,
        },
    };
    let text = if same {
        ", one of them was declared earlier"
    } else {
        ""
    };
    text.into()
}

/// A class whose object certainly lies in a value of this type, and the field it lies in with the
/// class of this field.
pub fn object_inside(classes: &[Class], ty: Ty) -> Option<(ClassId, Option<(ClassId, FieldId)>)> {
    if let Ty::Class(id) = ty {
        return Some((id, None));
    }
    let first = ty.class()?;
    let mut seen = HashSet::from([first]);
    let mut queue = vec![first];
    while let Some(id) = queue.pop() {
        for (field, about) in classes[id].fields.iter().enumerate() {
            match about.ty {
                Ty::Class(found) if about.lazy.is_none() => {
                    return Some((found, Some((id, field))));
                }
                ty => queue.extend(ty.class().filter(|inner| seen.insert(*inner))),
            }
        }
    }
    None
}

/// A type error. `place` is the operand that is wrong, without it the whole instruction is.
pub struct Problem {
    pub place: Option<VarId>,
    /// The place in the code if it is not the whole operand.
    pub span: Option<Span>,
    pub message: String,
}

impl From<String> for Problem {
    fn from(message: String) -> Self {
        Self {
            place: None,
            span: None,
            message,
        }
    }
}

/// What the type of a result depends on.
pub struct Known<'a> {
    pub classes: &'a [Class],
    pub enums: &'a [Enum],
    pub arrays: &'a RefCell<Arrays>,
    pub vars: &'a [Var],
    /// Values that are `nil` in some branches, with the place and the error for a type without `?`.
    pub maybe_nil: &'a HashMap<VarId, (Span, String)>,
    /// Values of branches that have no common type, see `Mixed`.
    pub mixed: &'a HashMap<VarId, Mixed>,
    /// Filled here: such values that went to a place with a type.
    pub settled: &'a RefCell<Vec<VarId>>,
    /// Filled here: `[]` that went to a place with this type.
    pub empty: &'a RefCell<Vec<(VarId, Ty)>>,
    /// The class in whose text the code is written.
    pub from: Option<ClassId>,
    /// The whole instruction.
    pub span: Span,
    /// The variable of the code around a block.
    pub outer: &'a dyn Fn(OuterVar) -> Ty,
    pub call: &'a dyn Fn(FuncId) -> Ty,
    pub constant: &'a dyn Fn(ConstId) -> Ty,
    /// The integer written in the code whose value lies in the variable.
    pub int: &'a dyn Fn(VarId) -> Option<i64>,
    /// The same for a symbol.
    pub symbol: &'a dyn Fn(VarId) -> Option<Rc<str>>,
    /// How the value in the variable is written, if it can be `nil`.
    pub source: &'a dyn Fn(VarId) -> Option<Source>,
    /// Whether it is inside a chain with `?.`.
    pub in_chain: bool,
}

/// How a value that can be `nil` is written in the code.
#[derive(Clone)]
pub struct Source {
    pub text: String,
    /// A variable can be checked right in place, and anything else can change after the check.
    pub is_var: bool,
}

/// Types of branches with their places. The next branch or the place the value goes to can still
/// have a type that all of them fit.
pub type Mixed = Vec<(Ty, Span)>;

type Outcome = Result<Ty, Problem>;

impl Known<'_> {
    fn ty(&self, id: VarId) -> Ty {
        self.vars[id].ty
    }

    fn name(&self, ty: Ty) -> String {
        type_name(self.classes, self.enums, &self.arrays.borrow(), ty)
    }

    fn accepts(&self, want: Ty, got: Ty) -> bool {
        accepts(self.classes, &self.arrays.borrow(), want, got)
    }

    fn without_nil(&self, ty: Ty) -> Ty {
        self.arrays.borrow().without_nil(ty)
    }

    fn optional(&self, ty: Ty) -> Ty {
        self.arrays.borrow_mut().optional(ty)
    }

    /// An error if the value can be `nil`, and `what` cannot be done with `nil`.
    fn not_nil(&self, value: VarId, what: &str) -> Result<(), Problem> {
        let ty = self.ty(value);
        if !matches!(ty, Ty::Optional(_)) {
            return Ok(());
        }
        let message = format!(
            "{}, {what} does not work with `nil`. Write a value for `nil` after `??` or {}",
            self.can_be_nil(value),
            self.check_first(value)
        );
        Err(self.wrong_place(value, message))
    }

    /// "`user` is `User?`, it can be `nil`"
    fn can_be_nil(&self, value: VarId) -> String {
        let ty = self.name(self.ty(value));
        match (self.source)(value) {
            Some(source) => format!("`{}` is `{ty}`, it can be `nil`", source.text),
            None => format!("this is `{ty}`, it can be `nil`"),
        }
    }

    /// How to check that the value is not `nil`.
    fn check_first(&self, value: VarId) -> String {
        match (self.source)(value) {
            Some(Source { text, is_var: true }) => format!("check it first: `if {text}`"),
            Some(Source { text, .. }) => {
                let name = text.rsplit(['.', ':']).next().unwrap_or(&text);
                let name = name.trim_end_matches(['?', '!']);
                let name = name.split('[').next().unwrap_or(name);
                format!("put it into a variable first, `{name} = {text}`, and check it with `if`")
            }
            None => "put it into a variable first and check it with `if`".into(),
        }
    }

    /// `x.name` where `x` can be `nil`.
    fn dot_after_nil(&self, value: VarId, call: &Dotted) -> Problem {
        let message = format!(
            "{}. Write `?.{}` or {}",
            self.can_be_nil(value),
            call.name,
            self.check_first(value)
        );
        if self.in_chain {
            // The object is the result of the chain so far, the mistake is this dot.
            return message.into();
        }
        self.wrong_place(value, message)
    }

    fn earlier(&self, a: Ty, b: Ty) -> String {
        earlier(self.classes, self.enums, a, b)
    }

    fn class(&self, ty: Ty) -> Option<&Class> {
        Some(&self.classes[ty.class()?])
    }

    /// The hidden classes of test groups are created later, they are not in the list.
    fn field(&self, class: ClassId, field: FieldId) -> Ty {
        let class = self.classes.get(class);
        class.map_or_else(|| later(self.span), |class| class.fields[field].ty)
    }

    fn array_of(&self, item: Ty) -> Ty {
        array_of(self.arrays, item, self.span)
    }

    fn wrong_place(&self, place: VarId, message: String) -> Problem {
        Problem {
            place: Some(place),
            span: None,
            message,
        }
    }

    /// The type of the result.
    pub fn result(&self, kind: &InstrKind) -> Outcome {
        let ty = |id: &VarId| self.ty(*id);
        Ok(match kind {
            InstrKind::Nil
            | InstrKind::Puts(_)
            | InstrKind::Dbg { .. }
            | InstrKind::Store { .. }
            | InstrKind::SetOuter(..) => Ty::Nil,
            InstrKind::Bool(_) => Ty::Bool,
            InstrKind::Int(_) => Ty::Int,
            InstrKind::Float(_) => Ty::Float,
            InstrKind::Str(_)
            | InstrKind::Text(_)
            | InstrKind::Shown(_)
            | InstrKind::Plain(_)
            | InstrKind::Concat(_) => Ty::Text,
            InstrKind::Symbol(_) => Ty::Symbol,
            InstrKind::Range { .. } => Ty::Range,
            InstrKind::Panic(_) => Ty::Never,
            InstrKind::Exit(code) => match ty(code) {
                got if Ty::Int.accepts(got) => Ty::Never,
                got => {
                    self.not_nil(*code, "`exit`")?;
                    let got = self.name(got);
                    let message = format!("expected `Int` as the code in `exit`, found `{got}`");
                    return Err(self.wrong_place(*code, message));
                }
            },
            // The type of a cell is the type of the value in it.
            InstrKind::Copy(from)
            | InstrKind::Move(from)
            | InstrKind::SetConst(_, from)
            | InstrKind::Snapshot(from)
            | InstrKind::NewCell(from)
            | InstrKind::Load(from) => ty(from),
            InstrKind::Outer(var) => (self.outer)(*var),
            InstrKind::IsLiteral { .. }
            | InstrKind::InRange { .. }
            | InstrKind::IsVariant { .. }
            | InstrKind::IsClass { .. }
            | InstrKind::IsError { .. }
            | InstrKind::Same(..) => Ty::Bool,
            InstrKind::Hash(_) | InstrKind::PlainHash(_) => Ty::Int,
            InstrKind::Const(id) => (self.constant)(*id),
            InstrKind::Place(read) => self.result(read)?,
            InstrKind::Unary(op, value) => {
                if !matches!(op, UnaryOp::Not | UnaryOp::Truth) {
                    let op = if *op == UnaryOp::Neg { "`-`" } else { "`~`" };
                    self.not_nil(*value, op)?;
                }
                self.unary(*op, ty(value))?
            }
            InstrKind::Binary {
                op,
                left,
                right,
                literal,
            } => match self.class(ty(left)) {
                _ if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) => {
                    self.equal(*op, *left, *right, *literal)?
                }
                _ if matches!(ty(left), Ty::Optional(_)) && self.is_ready(*right) => {
                    self.not_nil(*left, &format!("`{}`", op.text()))?;
                    unreachable!("the left value can be `nil`")
                }
                _ if matches!(ty(left), Ty::Array(_)) => self.array_operator(*op, *left, *right)?,
                Some(class) if self.is_ready(*right) => {
                    self.operator(class, *op, *left, *right, *literal)?
                }
                _ => {
                    if ty(left).is_known() {
                        self.not_nil(*right, &format!("`{}`", op.text()))?;
                    }
                    self.binary(*op, ty(left), ty(right))?
                }
            },
            InstrKind::Bound(value) => match ty(value) {
                got if Ty::Int.accepts(got) => got,
                got => {
                    self.not_nil(*value, "a range bound")?;
                    let got = self.name(got);
                    return Err(format!("a range bound must be `Int`, but this is `{got}`").into());
                }
            },
            InstrKind::Call { func, .. } => (self.call)(*func),
            InstrKind::New(id) => match self.classes.get(*id) {
                Some(class) => Ty::of_class(class.kind, *id),
                None => later(self.span),
            },
            InstrKind::Ready(object) => ty(object),
            InstrKind::Field { class, field, .. } | InstrKind::ParentPlace { class, field, .. } => {
                self.field(*class, *field)
            }
            InstrKind::Variant { of, .. } => Ty::Enum(*of),
            InstrKind::NotNil { value, .. } => match ty(value) {
                // `save!`: the method has `raises` and gives nothing.
                Ty::Nil => Ty::Nil,
                ty => self.without_nil(ty),
            },
            InstrKind::Gets => self.optional(Ty::Text),
            InstrKind::SetField {
                class,
                field,
                value,
                ..
            } => {
                let want = self.field(*class, *field);
                self.fits(want, *value, Literal::Other, "")?;
                self.nothing(want)
            }
            InstrKind::SetName {
                object,
                name,
                value,
                literal,
            } => match (ty(object).class(), ty(object)) {
                (None, Ty::Optional(_)) => {
                    let message = format!(
                        "{}. To write to its field `{name}` {}",
                        self.can_be_nil(*object),
                        self.check_first(*object)
                    );
                    return Err(self.wrong_place(*object, message));
                }
                (Some(id), _) => {
                    let class = &self.classes[id];
                    let want = match Class::find_write(self.classes, id, name, self.from)? {
                        Use::Method(setter) => class.methods[setter].takes(),
                        Use::Field(field) => class.fields[field].ty,
                        Use::With | Use::Common => unreachable!("they are not written to"),
                    };
                    self.fits(want, *value, *literal, &format!("field `{name}`: "))?;
                    self.nothing(want)
                }
                (None, Ty::Enum(id)) => {
                    let ty = &self.enums[id].name;
                    let message = format!(
                        "`{ty}` has no field `{name}`: it is an `enum`, it cannot be changed"
                    );
                    return Err(message.into());
                }
                (None, Ty::Error(None)) => {
                    let message = if &**name == "message" {
                        "field `message` of `Error` cannot be changed: errors never change".into()
                    } else {
                        format!("`Error` has no field or setter `{name}`")
                    };
                    return Err(message.into());
                }
                (None, other) => self.unknown_name(other, &format!("{name}="))?,
            },
            InstrKind::Member { object, name, .. } => {
                let written = Written::default();
                let call = Dotted {
                    name,
                    bang: false,
                    args: &[],
                    written: &written,
                    block: false,
                };
                self.dotted(*object, &call)?
            }
            InstrKind::Method {
                receiver,
                name,
                bang,
                args,
                written,
                block,
            } => {
                let call = Dotted {
                    name,
                    bang: *bang,
                    args,
                    written,
                    block: block.is_some(),
                };
                self.dotted(*receiver, &call)?
            }
            InstrKind::Index {
                target,
                args,
                written,
            } => match self.class(ty(target)) {
                Some(class) => self.index(class, "[]", args, written)?,
                None => match ty(target) {
                    Ty::Optional(_) => {
                        self.not_nil(*target, "`[]`")?;
                        unreachable!("the value can be `nil`")
                    }
                    Ty::Array(id) => self.element(id, args)?,
                    Ty::Text => self.character(args)?,
                    other => self.no_index(other, "[]")?,
                },
            },
            InstrKind::SetIndex {
                target,
                args,
                written,
            } => match self.class(ty(target)) {
                Some(class) => {
                    self.index(class, "[]=", args, written)?;
                    Ty::Nil
                }
                None => match (ty(target), args.split_last()) {
                    (Ty::Optional(_), _) => {
                        self.not_nil(*target, "`[]=`")?;
                        unreachable!("the value can be `nil`")
                    }
                    (Ty::Array(id), Some((value, args))) => {
                        self.element(id, args)?;
                        self.put(id, *value)?;
                        Ty::Nil
                    }
                    (other, _) => self.no_index(other, "[]=")?,
                },
            },
            InstrKind::Array(items) => self.array(items)?,
            InstrKind::Walk { items, .. } => match ty(items) {
                Ty::Optional(_) => {
                    self.not_nil(*items, "`for`")?;
                    unreachable!("the value can be `nil`")
                }
                Ty::Array(_) | Ty::Range => Ty::Int,
                Ty::Int | Ty::Float | Ty::Bool | Ty::Nil | Ty::Text | Ty::Symbol => {
                    let got = self.name(ty(items));
                    let message = format!("`for` cannot go over `{got}`");
                    return Err(self.wrong_place(*items, message));
                }
                Ty::Never => Ty::Never,
                Ty::Struct(_) | Ty::Class(_) | Ty::Enum(_) | Ty::Error(_) | Ty::Dynamic => {
                    later(self.span)
                }
            },
            InstrKind::Item { items, .. } => match ty(items) {
                Ty::Array(id) => self.arrays.borrow().item(id),
                Ty::Range => Ty::Int,
                Ty::Never => Ty::Never,
                _ => later(self.span),
            },
            InstrKind::EndWalk | InstrKind::Assert { .. } => Ty::Nil,
            InstrKind::Raised(error) => {
                self.not_nil(*error, "`raise`")?;
                later(self.span)
            }
            InstrKind::CheckTuple { value, .. } | InstrKind::CheckParts { value, .. } => {
                self.not_nil(*value, "taking parts")?;
                later(self.span)
            }
            InstrKind::Splat(items) => {
                self.not_nil(*items, "`*`")?;
                later(self.span)
            }
            _ => later(self.span),
        })
    }

    /// `x.name(...)` for any `x`.
    fn dotted(&self, object: VarId, call: &Dotted) -> Outcome {
        let receiver = self.ty(object);
        match (receiver.class(), receiver) {
            (Some(id), _) => self.method(id, call),
            (None, Ty::Optional(_)) => Err(self.dot_after_nil(object, call)),
            (None, Ty::Enum(_) | Ty::Error(_)) => self.special(receiver, call),
            (None, _) => {
                if call.bang {
                    self.check_bang(receiver, call.name)?;
                }
                if call.block {
                    self.with_block(receiver, call.name)
                } else {
                    self.builtin(receiver, call.name, call.args, call.written)
                }
            }
        }
    }

    /// The type of an instruction whose result nobody needs.
    fn nothing(&self, written: Ty) -> Ty {
        match written {
            Ty::Dynamic => written,
            _ => Ty::Nil,
        }
    }

    fn is_ready(&self, id: VarId) -> bool {
        self.ty(id) != Ty::Never
    }

    /// Whether the value can be written to a place of type `want`. `literal` is how the value is
    /// written in the code: an integer there becomes a float and a symbol becomes a variant. `what`
    /// is the place for the error: "field `age`: ".
    fn fits(&self, want: Ty, value: VarId, literal: Literal, what: &str) -> Result<(), Problem> {
        let got = self.ty(value);
        if want.is_known()
            && let Some(branches) = self.mixed.get(&value)
        {
            self.settled.borrow_mut().push(value);
            let mut branches = branches.iter();
            let wrong = branches.find(|(got, _)| !self.accepts(want, *got));
            return wrong.map_or(Ok(()), |(got, span)| {
                Err(Problem {
                    span: Some(*span),
                    ..self.unfit(want, *got, value, what)
                })
            });
        }
        if !self.accepts(want, got)
            && let Some((_, message)) = self.maybe_nil.get(&value)
        {
            return Err(self.wrong_place(value, message.clone()));
        }
        if self.accepts(want, got) {
            if got == Ty::EMPTY {
                self.empty.borrow_mut().push((value, want));
            }
            return Ok(());
        }
        let place = self.without_nil(want);
        let is_float = place == Ty::Float && got == Ty::Int && literal.is_int();
        if is_float && (self.int)(value).is_none_or(is_exact) {
            return Ok(());
        }
        if let (Ty::Enum(id), Ty::Symbol, Literal::Symbol) = (place, got, literal)
            && let Some(name) = (self.symbol)(value)
        {
            let found = self.enums[id].by_symbol(&name);
            return match found {
                Ok(_) => Ok(()),
                Err(message) => Err(self.wrong_place(value, message)),
            };
        }
        Err(self.unfit(want, got, value, what))
    }

    fn unfit(&self, want: Ty, got: Ty, value: VarId, what: &str) -> Problem {
        let advice = advice(self.classes, self.enums, &self.arrays.borrow(), want, got);
        let (want, got) = (self.name(want), self.name(got));
        let message = format!("{what}expected `{want}`, but this is `{got}`{advice}");
        self.wrong_place(value, message)
    }

    // Arrays

    /// `[a, b]`: all elements have the same type.
    fn array(&self, items: &[VarId]) -> Outcome {
        if items.is_empty() {
            return Ok(Ty::EMPTY);
        }
        // `[1, nil]` is an array of `Int?`.
        if items
            .iter()
            .any(|item| matches!(self.ty(*item), Ty::Nil | Ty::Optional(_)))
        {
            return Ok(later(self.span));
        }
        let first = &items[0];
        let types = || items.iter().map(|item| self.ty(*item));
        // `[Dog.new, Cat.new]`: we do not look for their common type yet.
        if types().any(|ty| matches!(ty, Ty::Class(_) | Ty::Enum(_) | Ty::Error(_))) {
            return Ok(later(self.span));
        }
        if types().any(|ty| !ty.is_known()) {
            let types: Vec<Ty> = types().collect();
            return Ok(unknown(&types));
        }
        let want = self.ty(*first);
        for item in items {
            let got = self.ty(*item);
            if got == Ty::EMPTY {
                // The array around cannot be compiled yet, that error is enough.
                self.empty.borrow_mut().push((*item, later(self.span)));
            }
            if !want.accepts(got) {
                let (want, got) = (self.name(want), self.name(got));
                let message = format!(
                    "elements of an array must have the same type, but here are `{want}` and \
                     `{got}`"
                );
                return Err(self.wrong_place(*item, message));
            }
        }
        Ok(self.array_of(want))
    }

    /// `items[args]`
    fn element(&self, array: ArrayId, args: &[VarId]) -> Outcome {
        let [index] = args else {
            let count = args.len();
            return Err(format!("an array takes one index, got: {count}").into());
        };
        self.not_nil(*index, "an index")?;
        match self.ty(*index) {
            Ty::Int => Ok(self.arrays.borrow().item(array)),
            Ty::Range => Ok(Ty::Array(array)),
            got if got.is_known() => {
                let got = self.name(got);
                let message = format!("an index of an array must be `Int`, but this is `{got}`");
                Err(self.wrong_place(*index, message))
            }
            got => Ok(got),
        }
    }

    /// A new element. An integer in the code is already a float if `Array(Float)` is written, and
    /// otherwise `run` puts an integer.
    fn put(&self, array: ArrayId, value: VarId) -> Result<(), Problem> {
        let want = self.arrays.borrow().item(array);
        if (want, self.ty(value)) == (Ty::Float, Ty::Int)
            && let Some(number) = (self.int)(value)
        {
            let message = format!("expected `Float`, but this is `Int`, write `{number}.0`");
            return Err(self.wrong_place(value, message));
        }
        self.fits(want, value, Literal::Other, "")
    }

    /// `items op value`
    fn array_operator(&self, op: BinaryOp, left: VarId, right: VarId) -> Outcome {
        let (left_ty, right_ty) = (self.ty(left), self.ty(right));
        let Ty::Array(id) = left_ty else {
            unreachable!("only arrays get here");
        };
        if right_ty == Ty::Never {
            return Ok(Ty::Never);
        }
        if op == BinaryOp::Push {
            self.put(id, right)?;
            return Ok(left_ty);
        }
        self.binary(op, left_ty, right_ty)
    }

    // Objects, structs and errors

    /// `x.name(...)`
    fn method(&self, id: ClassId, call: &Dotted) -> Outcome {
        let Dotted {
            name,
            args,
            written,
            ..
        } = *call;
        let class = &self.classes[id];
        let misfit = |misfit: Misfit| Problem {
            place: misfit.arg.map(|arg| args[arg]),
            span: None,
            message: misfit.message,
        };
        let method = match Class::find(self.classes, id, name, self.from)? {
            Use::Method(method) => &class.methods[method],
            Use::Field(field) => {
                let field = &class.fields[field];
                call.check_bang(field.bang)?;
                if !args.is_empty() || call.block {
                    let class = class.title();
                    let message = format!(
                        "`{name}` is a field of {class}, it takes no arguments and no block"
                    );
                    return Err(message.into());
                }
                return Ok(field.ty);
            }
            Use::With => {
                call.check_bang(Bang::Useless)?;
                if call.block {
                    return Err(no_block("with").into());
                }
                let fields = class.with_fields(self.classes, args.len(), written, self.from);
                for (field, arg) in fields.map_err(misfit)? {
                    let want = class.written_to(field);
                    let what = format!("field `{}`: ", class.fields[field].name);
                    self.fits(want, args[arg], written.literal(arg), &what)?;
                }
                return Ok(Ty::Struct(id));
            }
            Use::Common => return self.common(call),
        };
        call.check_bang(method.bang)?;
        let title = format!("`{name}` of {}", class.title());
        let places = arrange(&method.params, &title, args.len(), written).map_err(misfit)?;
        for (param, arg) in method.params.iter().zip(places) {
            if let Some(arg) = arg {
                let what = format!("argument `{}` of `{name}`: ", param.name);
                self.fits(param.ty, args[arg], written.literal(arg), &what)?;
            }
        }
        if method.block != call.block {
            let name = format!("{}.{name}", class.name);
            let message = if method.block {
                format!("method `{name}` needs a block")
            } else {
                no_block(&name)
            };
            return Err(message.into());
        }
        Ok((self.call)(method.func))
    }

    /// The built-in `to_s` and `hash`.
    fn common(&self, call: &Dotted) -> Outcome {
        call.check_bang(Bang::Useless)?;
        if !call.args.is_empty() {
            return Err(wrong_count(call.name, 0, 0).into());
        }
        if call.block {
            return Err(no_block(call.name).into());
        }
        Ok(if call.name == "hash" {
            Ty::Int
        } else {
            Ty::Text
        })
    }

    /// `x.name(...)` where `x` is a variant or any error.
    fn special(&self, receiver: Ty, call: &Dotted) -> Outcome {
        let name = call.name;
        if matches!(name, "to_s" | "hash") {
            return self.common(call);
        }
        let hint = match receiver {
            Ty::Enum(_) => ", get the data of a variant with an `in` branch",
            _ if name == "message" && call.args.is_empty() && !call.block => {
                call.check_bang(Bang::Useless)?;
                return Ok(Ty::Text);
            }
            _ => "",
        };
        let receiver = self.name(receiver);
        Err(format!("`{receiver}` has no method `{name}`{hint}").into())
    }

    /// `x op value`, where `x` is an object or a struct, and the operation is not `==`.
    fn operator(
        &self,
        class: &Class,
        op: BinaryOp,
        left: VarId,
        right: VarId,
        literal: Literal,
    ) -> Outcome {
        let (left_ty, right_ty) = (self.ty(left), self.ty(right));
        let Some(method) = own_operator(class, op) else {
            return Err(self.wrong_pair(op, left_ty, right_ty).into());
        };
        self.fits(method.takes(), right, literal, "")?;
        let result = (self.call)(method.func);
        Ok(match op {
            _ if right_ty == Ty::Dynamic => right_ty,
            op if op == BinaryOp::Compare || op.is_order() => {
                self.compared(Ty::Int, result, class, "<=>")?;
                if op == BinaryOp::Compare {
                    Ty::Int
                } else {
                    Ty::Bool
                }
            }
            _ => result,
        })
    }

    fn wrong_pair(&self, op: BinaryOp, left: Ty, right: Ty) -> String {
        let earlier = self.earlier(left, right);
        let (op, left, right) = (op.text(), self.name(left), self.name(right));
        format!("`{op}` does not work with `{left}` and `{right}`{earlier}")
    }

    /// `==` and `!=`. A value that can be `nil` is compared like a value without `?`.
    fn equal(&self, op: BinaryOp, left: VarId, right: VarId, literal: Literal) -> Outcome {
        let types = [self.ty(left), self.ty(right)];
        if types.iter().any(|ty| !ty.is_known()) {
            return Ok(unknown(&types));
        }
        let [left_ty, right_ty] = types.map(|ty| self.without_nil(ty));
        match (left_ty, right_ty) {
            // `nil` can be compared with anything.
            (Ty::Never, _) | (_, Ty::Never) => {}
            (Ty::Array(_), Ty::Array(_)) if left_ty.accepts(right_ty) => {
                self.empty
                    .borrow_mut()
                    .extend([(left, right_ty), (right, left_ty)]);
            }
            (Ty::Struct(a), Ty::Struct(b)) if a == b => {
                if let Some(method) = self.classes[a].method("==") {
                    if self.ty(right) == right_ty {
                        self.fits(method.takes(), right, literal, "")?;
                    }
                    return Ok((self.call)(method.func));
                }
            }
            (Ty::Class(a), Ty::Class(b)) if related(self.classes, a, b) => {}
            (Ty::Enum(a), Ty::Enum(b)) if a == b => {}
            (Ty::Enum(id), Ty::Symbol) => self.compared_symbol(op, id, right)?,
            (Ty::Symbol, Ty::Enum(id)) => self.compared_symbol(op, id, left)?,
            // Different errors are just not equal.
            (Ty::Error(_), Ty::Error(_)) => {}
            _ => return self.binary(op, left_ty, right_ty),
        }
        Ok(Ty::Bool)
    }

    /// Only a symbol right in the code can be compared with a variant.
    fn compared_symbol(&self, op: BinaryOp, id: EnumId, symbol: VarId) -> Result<(), Problem> {
        let about = &self.enums[id];
        let message = match (self.symbol)(symbol) {
            Some(name) => match about.compared(&name) {
                Ok(_) => return Ok(()),
                Err(message) => message,
            },
            None => {
                let (op, name) = (op.text(), &about.name);
                format!(
                    "`{op}` does not work with `{name}` and `Symbol`, write the type of the \
                     variable: `name : {name} = ...`"
                )
            }
        };
        Err(self.wrong_place(symbol, message))
    }

    /// The builder has already checked the written result type of `==` and `<=>`.
    fn compared(&self, want: Ty, got: Ty, class: &Class, name: &str) -> Result<(), Problem> {
        if want.accepts(got) {
            return Ok(());
        }
        let (class, want, got) = (class.title(), self.name(want), self.name(got));
        Err(format!("`{name}` of {class} returned `{got}`, expected `{want}`").into())
    }

    /// `x[args]` and `x[args] = value`
    fn index(&self, class: &Class, name: &str, args: &[VarId], written: &Written) -> Outcome {
        let Some(method) = class.method(name) else {
            return Err(format!("`{}` has no operator `{name}`", class.name).into());
        };
        if method.params.len() != args.len() {
            let extra = usize::from(name == "[]=");
            let (need, given) = (method.params.len() - extra, args.len() - extra);
            let class = class.title();
            return Err(
                format!("`{name}` of {class} expects indexes: {need}, got: {given}").into(),
            );
        }
        if method.params.iter().any(|param| param.rest) {
            return Ok(later(self.span));
        }
        self.all_fit(&method.params, args, written)?;
        Ok((self.call)(method.func))
    }

    fn all_fit(
        &self,
        params: &[MethodParam],
        args: &[VarId],
        written: &Written,
    ) -> Result<(), Problem> {
        for (i, (param, arg)) in params.iter().zip(args).enumerate() {
            self.fits(param.ty, *arg, written.literal(i), "")?;
        }
        Ok(())
    }

    // Numbers

    fn unary(&self, op: UnaryOp, value: Ty) -> Outcome {
        match op {
            // The builder checks the condition itself: it knows its place.
            UnaryOp::Not | UnaryOp::Truth => Ok(Ty::Bool),
            _ if !value.is_known() => Ok(value),
            UnaryOp::Neg if value.is_number() => Ok(value),
            UnaryOp::BitNot if value == Ty::Int => Ok(Ty::Int),
            UnaryOp::Neg | UnaryOp::BitNot => {
                let op = if op == UnaryOp::Neg { "-" } else { "~" };
                let value = self.name(value);
                Err(format!("`{op}` does not work with `{value}`").into())
            }
        }
    }

    fn binary(&self, op: BinaryOp, left: Ty, right: Ty) -> Outcome {
        use BinaryOp::{
            Add, BitAnd, BitOr, BitXor, Compare, Div, Eq, Greater, GreaterEq, Less, LessEq, Mul,
            NotEq, Push, Rem, Shr, Sub, WrappingAdd, WrappingMul, WrappingSub,
        };
        let numbers = left.is_number() && right.is_number();
        let ints = left == Ty::Int && right == Ty::Int;
        let bools = left == Ty::Bool && right == Ty::Bool;
        let texts = left == Ty::Text && right == Ty::Text;
        let same = left == right && matches!(left, Ty::Symbol | Ty::Range);
        if !left.is_known() || !right.is_known() {
            return Ok(unknown(&[left, right]));
        }
        match op {
            Mul if left == Ty::Text && right == Ty::Int => Ok(Ty::Text),
            Add if texts => Err(String::from(
                "`+` does not join `String` and `String`, write `\"#{a}#{b}\"`",
            )
            .into()),
            Add | Sub | Mul | Div | Rem if ints => Ok(Ty::Int),
            Add | Sub | Mul | Div | Rem if numbers => Ok(Ty::Float),
            WrappingAdd | WrappingSub | WrappingMul | BitAnd | BitOr | BitXor | Push | Shr
                if ints =>
            {
                Ok(Ty::Int)
            }
            Less | LessEq | Greater | GreaterEq if numbers || texts => Ok(Ty::Bool),
            Eq | NotEq if numbers || bools || texts || same => Ok(Ty::Bool),
            Compare if numbers || texts => Ok(Ty::Int),
            _ => {
                let advice = match op {
                    Mul if left == Ty::Int && right == Ty::Text => {
                        ", write the string first: `\"...\" * count`"
                    }
                    BitAnd if bools => ", write `&&`",
                    BitOr if bools => ", write `||`",
                    BitXor if bools => ", write `!=`",
                    _ => "",
                };
                let earlier = self.earlier(left, right);
                let (op, left, right) = (op.text(), self.name(left), self.name(right));
                let message = format!("`{op}` does not work with `{left}` and `{right}`");
                Err(format!("{message}{earlier}{advice}").into())
            }
        }
    }

    // Methods and `[]` of what is not a struct

    fn unknown_name(&self, receiver: Ty, name: &str) -> Outcome {
        if !receiver.is_known() {
            return Ok(receiver);
        }
        let receiver = self.name(receiver);
        Err(format!("`{receiver}` has no method `{name}`").into())
    }

    /// `!` only changes something after a method that can give `nil`.
    fn check_bang(&self, receiver: Ty, name: &str) -> Result<(), Problem> {
        let optional = match receiver {
            Ty::Never | Ty::Dynamic => true,
            Ty::Text => text_method(name).is_none_or(|(.., gives)| matches!(gives, Gives::Maybe)),
            Ty::Array(_) => matches!(name, "first" | "last"),
            _ => false,
        };
        if optional || self.builtin_names(receiver, name).is_none() {
            return Ok(());
        }
        Bang::Useless.check(name).map_err(Problem::from)
    }

    /// Whether the value has a method with this name, and whether it needs a block.
    fn builtin_names(&self, receiver: Ty, name: &str) -> Option<bool> {
        let plain = match receiver {
            Ty::Int => matches!(name, "to_f" | "abs"),
            Ty::Float => matches!(name, "to_i" | "abs" | "floor" | "round"),
            Ty::Text => text_method(name).is_some(),
            Ty::Range => matches!(name, "size" | "sum" | "include?" | "to_a"),
            Ty::Array(_) => matches!(name, "size" | "empty?") || ARRAY_METHODS.contains(&name),
            _ => false,
        };
        let block = matches!(receiver, Ty::Array(_) | Ty::Range)
            && matches!(name, "each" | "map" | "select");
        if block {
            Some(true)
        } else {
            (plain || matches!(name, "to_s" | "hash")).then_some(false)
        }
    }

    /// A call with a block. Blocks themselves are not checked yet.
    fn with_block(&self, receiver: Ty, name: &str) -> Outcome {
        if !receiver.is_known() {
            return Ok(receiver);
        }
        match self.builtin_names(receiver, name) {
            None => self.unknown_name(receiver, name),
            Some(true) => Ok(later(self.span)),
            Some(false) => Err(no_block(name).into()),
        }
    }

    fn builtin(&self, receiver: Ty, name: &str, args: &[VarId], written: &Written) -> Outcome {
        if !receiver.is_known() {
            return Ok(receiver);
        }
        let Some(needs_block) = self.builtin_names(receiver, name) else {
            return self.unknown_name(receiver, name);
        };
        if !written.labels.is_empty() {
            return Err(format!("`{name}` cannot have named arguments").into());
        }
        if needs_block {
            return Err(format!("method `{name}` needs a block").into());
        }
        let result = match (receiver, name) {
            (_, "to_s") => Ty::Text,
            (_, "hash") => Ty::Int,
            (Ty::Text, _) => return self.text_call(name, args),
            (Ty::Range, "include?") => {
                let [wanted] = args else {
                    return Err(wrong_count(name, 1, 1).into());
                };
                let got = self.ty(*wanted);
                let number = self.without_nil(got);
                if number.is_known() && !number.is_number() {
                    let got = self.name(got);
                    let message =
                        format!("`include?` looks for a number in `Range`, found `{got}`");
                    return Err(self.wrong_place(*wanted, message));
                }
                return Ok(Ty::Bool);
            }
            (Ty::Range, "to_a") => self.array_of(Ty::Int),
            (Ty::Range, _) => Ty::Int,
            (Ty::Int, "to_f") => Ty::Float,
            (Ty::Int | Ty::Float, "abs") => receiver,
            (Ty::Float, _) => Ty::Int,
            (_, "size") => Ty::Int,
            (_, "empty?") => Ty::Bool,
            _ => return Ok(later(self.span)),
        };
        if args.is_empty() {
            Ok(result)
        } else {
            Err(wrong_count(name, 0, 0).into())
        }
    }

    /// `text.name(args)`, the name is already checked.
    fn text_call(&self, name: &str, args: &[VarId]) -> Outcome {
        let (min, types, gives) = text_method(name).expect("the name is already checked");
        if args.len() < min || args.len() > types.len() {
            return Err(wrong_count(name, min, types.len()).into());
        }
        for (arg, want) in args.iter().zip(types) {
            let got = self.ty(*arg);
            if !want.accepts(got) {
                if want.accepts(self.without_nil(got)) {
                    self.not_nil(*arg, &format!("`{name}`"))?;
                }
                let (want, got) = (self.name(*want), self.name(got));
                let message = format!("method `{name}` expected `{want}`, got `{got}`");
                return Err(self.wrong_place(*arg, message));
            }
        }
        Ok(match gives {
            Gives::Type(ty) => ty,
            Gives::Parts => self.array_of(Ty::Text),
            Gives::Maybe => self.optional(match name {
                "to_f" => Ty::Float,
                _ => Ty::Int,
            }),
        })
    }

    /// `text[args]`
    fn character(&self, args: &[VarId]) -> Outcome {
        let [index] = args else {
            let count = args.len();
            return Err(format!("a string takes one index, got: {count}").into());
        };
        self.not_nil(*index, "an index")?;
        let got = self.ty(*index);
        if !got.is_known() || matches!(got, Ty::Int | Ty::Range) {
            return Ok(Ty::Text);
        }
        let message = format!(
            "an index of a string must be `Int`, but this is `{}`",
            self.name(got)
        );
        Err(self.wrong_place(*index, message))
    }

    /// `op` is `[]` or `[]=`.
    fn no_index(&self, target: Ty, op: &str) -> Outcome {
        if !target.is_known() {
            return Ok(target);
        }
        let target = self.name(target);
        Err(format!("`{op}` does not work with `{target}`").into())
    }
}

/// The method that does `x op value` for a struct. Comparisons go through `<=>`.
pub fn own_operator(class: &Class, op: BinaryOp) -> Option<&Method> {
    let name = match op {
        BinaryOp::NotEq => "==",
        op if op.is_order() => "<=>",
        op => op.text(),
    };
    class.method(name)
}

/// The type when we do not know the operands: a value that never exists gives nothing.
fn unknown(values: &[Ty]) -> Ty {
    let never = values.iter().find(|ty| **ty == Ty::Never);
    let unknown = values.iter().find(|ty| !ty.is_known());
    *never.or(unknown).expect("one of the types is not known")
}
