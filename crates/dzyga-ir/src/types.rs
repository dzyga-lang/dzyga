//! Types of values. In an ordinary file every value has one, and `Unknown` is only after an error,
//! see `told`.

pub mod collections;

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dzyga_syntax::ast::{ClassKind, Type, TypeKind};
use dzyga_syntax::{Error, Span};

pub use self::collections::{
    Parts, block_methods, block_of, builtin_methods, changes_literals, common, compared_place,
    has_empty, has_lambda, is_complete, join, key_problem, library_kind, parts_after_star,
    ready_names,
};
use crate::generics::as_ancestor;
use crate::ir::{Target, covers, have_common, inherits, is_extended, related};
use crate::json::Json;
use crate::methods::{SUPER_LIBRARY, without_super};
use crate::names::{ASYNC, AWAIT, WITHIN};
use crate::parallel::PARALLEL_MAP;
use crate::structs::{Misfit, Use, arrange, is_exact};
use crate::{
    Bang, BinaryOp, Class, ClassId, Classes, ConstId, EnumId, Enums, FieldId, FuncId, FunctionType,
    InstrKind, Literal, Method, MethodParam, OuterVar, Package, ParamId, Spread, SpreadCall, Ty,
    TypeId, Types, UnaryOp, Var, VarId, Written,
};

/// Something in a signature or in a body that `dzyga build` cannot do yet. It does not get in the
/// way of other commands.
#[derive(Clone, Debug, PartialEq)]
pub struct Unsupported {
    /// The function with this place: it does not matter if nobody calls the function.
    pub func: FuncId,
    pub error: Error,
}

/// The type of a value after an error about it: one error is enough. In a dynamic file, where nobody
/// tells about errors, it is the type of everything we do not know.
pub fn told() -> Ty {
    Ty::Unknown
}

/// The result of a method of a string.
enum Gives {
    Type(Ty),
    /// `Array(String)`
    Parts,
    /// It can be `nil`.
    Maybe,
}

/// Methods of a string without a block.
const TEXT_METHODS: &[&str] = &[
    "to_i",
    "to_f",
    "strip",
    "downcase",
    "upcase",
    "size",
    "empty?",
    "chars",
    "lines",
    "split",
    "include?",
    "start_with?",
    "end_with?",
    "index",
    "sub",
    "gsub",
    "ljust",
    "rjust",
];

pub const TO_JSON: &str = "to_json";

/// Whether this is `to_json` of a value that is not an object. Whether everything inside has JSON
/// too, is a separate question.
pub fn is_to_json(receiver: Ty, name: &str) -> bool {
    let has_json = matches!(
        receiver,
        Ty::Int
            | Ty::Float
            | Ty::Bool
            | Ty::Nil
            | Ty::Text
            | Ty::Enum(_)
            | Ty::Array(_)
            | Ty::Hash(_)
    );
    name == TO_JSON && has_json
}

/// How many arguments the method of a string needs at least, their types and the result.
fn text_method(name: &str) -> Option<(usize, &'static [Ty], Gives)> {
    let text = Gives::Type(Ty::Text);
    Some(match name {
        "to_i" | "to_f" => (0, &[], Gives::Maybe),
        "strip" | "downcase" | "upcase" => (0, &[], text),
        "size" => (0, &[], Gives::Type(Ty::Int)),
        "empty?" => (0, &[], Gives::Type(Ty::Bool)),
        "chars" | "lines" => (0, &[], Gives::Parts),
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

/// What the value of a block or a lambda must be.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Wants {
    /// We do not know it.
    #[default]
    Unknown,
    /// Nobody needs the value.
    Nothing,
    /// `Bool` or `T?`, as in `if`.
    Condition,
    /// Anything: the type of the call depends on it. Inside is the type the place of the call
    /// suggests.
    Any(Ty),
    Type(Ty),
}

impl Wants {
    /// By the result in the type of the block.
    pub fn of(result: Ty) -> Self {
        match result {
            Ty::Nil => Self::Nothing,
            Ty::Unknown => Self::Unknown,
            ty => Self::Type(ty),
        }
    }

    /// The type of the place for the value.
    pub fn place(self) -> Ty {
        match self {
            Self::Type(ty) | Self::Any(ty) => ty,
            _ => Ty::Unknown,
        }
    }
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
    /// Set for a call with `*items`: `args` here are those before the unpacking.
    spread: Option<&'a Spread>,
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
            Self::Unknown | Self::Dynamic => "Dynamic",
            Self::Int => "Int",
            Self::Float => "Float",
            Self::Bool => "Bool",
            Self::Nil => "nil",
            Self::Text => "String",
            Self::Symbol => "Symbol",
            Self::Range => "Range",
            Self::Struct(_) => "struct",
            Self::Class(_) => "class",
            Self::Mixin(_) => "mixin",
            Self::Enum(_) => "enum",
            Self::Error(_) => "Error",
            Self::Array(_) => "Array",
            Self::Hash(_) => "Hash",
            Self::Set(_) => "Set",
            Self::Tuple(_) => "Tuple",
            Self::Function(_) => "Function",
            Self::Future(_) => "Future",
            Self::Type(_) => "Type",
            Self::Optional(_) => "nil",
            Self::Param(_) => "T",
        }
    }

    pub fn is_number(self) -> bool {
        matches!(self, Self::Int | Self::Float)
    }

    /// Whether we know enough to talk about an error.
    pub fn is_known(self) -> bool {
        !matches!(self, Self::Never | Self::Unknown)
    }

    /// The type of objects of this class, of this struct or of this `error`.
    pub fn of_class(kind: ClassKind, id: ClassId) -> Self {
        match kind {
            ClassKind::Class | ClassKind::Actor => Self::Class(id),
            ClassKind::Struct => Self::Struct(id),
            ClassKind::Error => Self::Error(Some(id)),
            ClassKind::Mixin => Self::Mixin(id),
        }
    }

    /// The class, the struct, the `error` or the mixin with this type.
    pub fn class(self) -> Option<ClassId> {
        match self {
            Self::Class(id) | Self::Struct(id) | Self::Mixin(id) | Self::Error(Some(id)) => {
                Some(id)
            }
            _ => None,
        }
    }

    /// The number in `Types`, if there are other types inside.
    pub fn number(self) -> Option<TypeId> {
        match self {
            Self::Array(id)
            | Self::Hash(id)
            | Self::Set(id)
            | Self::Tuple(id)
            | Self::Function(id)
            | Self::Future(id)
            | Self::Type(id)
            | Self::Optional(id) => Some(id),
            _ => None,
        }
    }

    /// Whether a value of type `got` can be where `self` is written, if there are no other types
    /// inside and it does not depend on parents and `?`, see `accepts`.
    pub fn accepts(self, got: Self) -> bool {
        self == got || !self.is_known() || !got.is_known()
    }
}

/// Whether a value of type `got` can be where `want` is written. A subclass can be instead of its
/// ancestor, and `T` instead of `T?`. A tuple never changes, so its parts fit one by one, and
/// types inside other collections must be the same.
pub fn accepts(classes: &Classes, types: &Types, want: Ty, got: Ty) -> bool {
    match (want, got) {
        _ if want == got => true,
        (Ty::Dynamic, _) => true,
        (Ty::Optional(_), Ty::Nil) => true,
        (Ty::Optional(want), got) => {
            let got = types.without_nil(got);
            accepts(classes, types, types.item(want), got)
        }
        (Ty::Class(want), Ty::Class(got)) => as_ancestor(classes, got, want)
            .is_some_and(|got| same(types, Ty::Class(want), Ty::Class(got))),
        (Ty::Mixin(want), Ty::Class(got) | Ty::Struct(got) | Ty::Mixin(got)) => {
            inherits(classes, got, want)
        }
        (Ty::Mixin(want), Ty::Int | Ty::Float | Ty::Text) if classes[want].is_comparable() => true,
        (Ty::Mixin(want), Ty::Array(_) | Ty::Set(_) | Ty::Range)
            if classes[want].is_enumerable() =>
        {
            true
        }
        (Ty::Mixin(want), got) if Target::of(types, got).is_some() => {
            Target::of(types, got).is_some_and(|got| is_extended(classes, got, want))
        }
        (Ty::Error(None), Ty::Error(_)) => true,
        (Ty::Error(Some(want)), Ty::Error(Some(got))) => inherits(classes, got, want),
        (Ty::Tuple(want), Ty::Tuple(got)) => {
            let (want, got) = (types.parts(want), types.parts(got));
            let mut parts = want.iter().zip(&*got);
            want.len() == got.len() && parts.all(|(a, b)| accepts(classes, types, *a, *b))
        }
        // Nobody sees the result where `nil` is written, so any lambda with these parameters fits.
        (Ty::Function(want), Ty::Function(got)) => {
            let (want, got) = (types.function_type(want), types.function_type(got));
            let raises = |id: &Option<ClassId>| covers(classes, &want.raises, *id);
            same_types(types, &want.params, &got.params)
                && got.raises.iter().all(raises)
                && (matches!(want.result, Ty::Nil | Ty::Dynamic)
                    || same(types, want.result, got.result))
        }
        // Nobody can change an answer.
        (Ty::Future(want), Ty::Future(got)) => {
            let (want, got) = (types.function_type(want), types.function_type(got));
            let raises = |id: &Option<ClassId>| covers(classes, &want.raises, *id);
            got.raises.iter().all(raises) && accepts(classes, types, want.result, got.result)
        }
        _ => same(types, want, got),
    }
}

fn same_types(types: &Types, a: &[Ty], b: &[Ty]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(types, *a, *b))
}

/// Whether it is the same type. What we do not know, for example the elements of `[]`, is not a
/// difference.
pub fn same(types: &Types, a: Ty, b: Ty) -> bool {
    if a.accepts(b) {
        return true;
    }
    match (a, b) {
        (Ty::Array(a), Ty::Array(b))
        | (Ty::Set(a), Ty::Set(b))
        | (Ty::Type(a), Ty::Type(b))
        | (Ty::Optional(a), Ty::Optional(b)) => same(types, types.item(a), types.item(b)),
        (Ty::Hash(a), Ty::Hash(b)) => {
            let ((a, x), (b, y)) = (types.pair(a), types.pair(b));
            same(types, a, b) && same(types, x, y)
        }
        (Ty::Tuple(a), Ty::Tuple(b)) => same_types(types, &types.parts(a), &types.parts(b)),
        (Ty::Function(a), Ty::Function(b)) | (Ty::Future(a), Ty::Future(b)) => {
            let (a, b) = (types.function_type(a), types.function_type(b));
            a.raises == b.raises
                && same_types(types, &a.params, &b.params)
                && same(types, a.result, b.result)
        }
        // Types in parentheses are the same too.
        (Ty::Class(_), Ty::Class(_))
        | (Ty::Struct(_), Ty::Struct(_))
        | (Ty::Enum(_), Ty::Enum(_)) => match (types.args(a), types.args(b)) {
            (Some(x), Some(y)) => {
                types.base_type(a) == types.base_type(b) && same_types(types, &x, &y)
            }
            _ => false,
        },
        _ => false,
    }
}

/// " raises NotFound, Invalid"
fn raised_names(classes: &Classes, raises: &[Option<ClassId>]) -> String {
    let names = raises.iter();
    let names: Vec<&str> = names
        .map(|id| id.map_or("Error", |id| &classes[id].name))
        .collect();
    match names.as_slice() {
        [] => String::new(),
        names => format!(" raises {}", names.join(", ")),
    }
}

/// The name for an error message, the full one: `Shop::Size`.
pub fn type_name(classes: &Classes, enums: &Enums, types: &Types, ty: Ty) -> String {
    let name = |ty: Ty| type_name(classes, enums, types, ty);
    let list = |types: &[Ty]| {
        types
            .iter()
            .map(|ty| name(*ty))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let is_unknown = |ty| matches!(ty, Ty::Never | Ty::Unknown);
    match ty {
        Ty::Array(id) | Ty::Set(id) if is_unknown(types.item(id)) => ty.name().into(),
        ty if ty.is_empty() => ty.name().into(),
        Ty::Array(id) => format!("Array({})", name(types.item(id))),
        Ty::Set(id) => format!("Set({})", name(types.item(id))),
        Ty::Type(id) => format!("Type({})", name(types.item(id))),
        Ty::Hash(id) => {
            let (key, value) = types.pair(id);
            format!("Hash({}, {})", name(key), name(value))
        }
        Ty::Tuple(id) => format!("({})", list(&types.parts(id))),
        Ty::Function(id) => {
            let ty = types.function_type(id);
            let params = match ty.params[..] {
                [one] if !matches!(one, Ty::Function(_) | Ty::Tuple(_)) => name(one),
                _ => format!("({})", list(&ty.params)),
            };
            let raises = raised_names(classes, &ty.raises);
            format!("{params} -> {}{raises}", name(ty.result))
        }
        Ty::Future(id) => {
            let ty = types.function_type(id);
            // `Future(T)` in the code does not say which errors there can be.
            let raises = match ty.raises[..] {
                [None] => String::new(),
                _ => raised_names(classes, &ty.raises),
            };
            format!("Future({}){raises}", name(ty.result))
        }
        Ty::Optional(id) => match types.item(id) {
            ty @ Ty::Function(_) => format!("({})?", name(ty)),
            ty => format!("{}?", name(ty)),
        },
        Ty::Struct(id) | Ty::Class(id) | Ty::Mixin(id) | Ty::Error(Some(id)) => {
            let name = &classes[id].name;
            types.args(ty).map_or_else(
                || name.to_string(),
                |args| format!("{name}({})", list(&args)),
            )
        }
        Ty::Enum(id) => {
            let name = &enums[id].name;
            types.args(ty).map_or_else(
                || name.to_string(),
                |args| format!("{name}({})", list(&args)),
            )
        }
        Ty::Param(id) => types.param_name(id).to_string(),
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
                "Dynamic" => Ty::Dynamic,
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
        TypeKind::Optional(ty) => match ty.kind {
            TypeKind::Function { .. } => format!("({})?", text(ty)),
            _ => format!("{}?", text(ty)),
        },
        TypeKind::Tuple(parts) => format!("({})", list(parts)),
        TypeKind::Function {
            params,
            result,
            raises,
        } => {
            let raises = match raises.as_slice() {
                [] => String::new(),
                raises => format!(" raises {}", list(raises)),
            };
            let params = match params.as_slice() {
                [one] if !matches!(one.kind, TypeKind::Function { .. } | TypeKind::Tuple(_)) => {
                    text(one)
                }
                _ => format!("({})", list(params)),
            };
            format!("{params} -> {}{raises}", text(result))
        }
    }
}

/// What to do when a value of the other type is needed.
pub fn advice(classes: &Classes, enums: &Enums, types: &Types, want: Ty, got: Ty) -> String {
    let inner = types.without_nil(got);
    if matches!(got, Ty::Optional(_)) && accepts(classes, types, want, inner) {
        return ". It can be `nil`: check it with `if` or write a value for `nil` after `??`"
            .into();
    }
    match (types.without_nil(want), inner) {
        (_, Ty::Dynamic) => {
            let want = type_name(classes, enums, types, want);
            format!(". Tell its type: `.as({want})`")
        }
        (Ty::Float, Ty::Int) => ", write `.to_f`".into(),
        (Ty::Int, Ty::Float) => ", write `.round`, `.floor` or `.to_i`".into(),
        (Ty::Enum(id), Ty::Symbol) => {
            let name = &enums[id].name;
            format!(", write the type of the variable: `name : {name} = ...`")
        }
        (Ty::Function(want), Ty::Function(got)) => {
            let (want, got) = (types.function_type(want), types.function_type(got));
            let extra = got
                .raises
                .iter()
                .find(|id| !covers(classes, &want.raises, **id));
            let Some(extra) = extra else {
                return String::new();
            };
            let name = extra.map_or("Error", |id| &classes[id].name);
            format!(". Catch `{name}` inside or add it to the type: `raises {name}`")
        }
        _ => earlier(classes, enums, want, got),
    }
}

/// In the console a class can be declared again, and then two types have one name.
fn earlier(classes: &Classes, enums: &Enums, a: Ty, b: Ty) -> String {
    let types = classes.types();
    let same = match (a, b) {
        (Ty::Enum(a), Ty::Enum(b)) => {
            types.base(a) != types.base(b) && enums[a].name == enums[b].name
        }
        _ => match (a.class(), b.class()) {
            (Some(a), Some(b)) => {
                types.base(a) != types.base(b) && classes[a].name == classes[b].name
            }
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

/// A class whose object lies in a value of this type, and the field it lies in with the
/// class of this field.
pub fn object_inside(classes: &Classes, ty: Ty) -> Option<(ClassId, Option<(ClassId, FieldId)>)> {
    let object = |ty| match ty {
        Ty::Class(id) => Some(id),
        // A struct can have a mixin too.
        Ty::Mixin(mixin) => {
            let mut real = classes.iter().enumerate();
            let has = |(id, class): &(ClassId, &Class)| {
                matches!(class.kind, ClassKind::Class | ClassKind::Actor)
                    && class.has_objects()
                    && inherits(classes, *id, mixin)
            };
            Some(real.find(has)?.0)
        }
        _ => None,
    };
    if let Some(id) = object(ty) {
        return Some((id, None));
    }
    let first = ty.class()?;
    let mut seen = HashSet::from([first]);
    let mut queue = vec![first];
    // A struct that ends up inside itself has been reported, but its types may never end.
    while let Some(id) = queue.pop().filter(|_| seen.len() < 1000) {
        for (field, about) in classes[id].fields.iter().enumerate() {
            match object(about.ty) {
                Some(found) if about.lazy.is_none() => {
                    return Some((found, Some((id, field))));
                }
                _ => queue.extend(about.ty.class().filter(|inner| seen.insert(*inner))),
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
    pub classes: &'a Classes,
    pub enums: &'a Enums,
    pub types: &'a Types,
    pub vars: &'a [Var],
    /// Values that are `nil` in some branches, with the place and the error for a type without `?`.
    pub maybe_nil: &'a HashMap<VarId, (Span, String)>,
    /// Values of branches that have no common type, see `Mixed`.
    pub mixed: &'a HashMap<VarId, Mixed>,
    /// Filled here: such values that went to a place with a type.
    pub settled: &'a RefCell<Vec<VarId>>,
    /// Filled here: `[]` that went to a place with this type, maybe inside another collection.
    pub empty: &'a RefCell<Vec<(VarId, Ty)>>,
    /// The class in whose text the code is written.
    pub from: Option<ClassId>,
    pub package: &'a Package,
    /// The variable of the code around a block.
    pub outer: &'a dyn Fn(OuterVar) -> Ty,
    pub call: &'a dyn Fn(FuncId) -> Ty,
    /// What stands for `T` from `forall` of the method that is called.
    pub found: Option<(&'a [ParamId], &'a [Ty])>,
    pub constant: &'a dyn Fn(ConstId) -> Ty,
    /// `let` of a test group.
    pub let_type: &'a dyn Fn(ClassId, FieldId) -> Ty,
    /// The integer written in the code whose value lies in the variable.
    pub int: &'a dyn Fn(VarId) -> Option<i64>,
    /// The same for a symbol.
    pub symbol: &'a dyn Fn(VarId) -> Option<Rc<str>>,
    /// The type of what stands after `*`, for the array in this variable.
    pub star: &'a dyn Fn(VarId) -> Ty,
    /// How the value in the variable is written, if it can be `nil`.
    pub source: &'a dyn Fn(VarId) -> Option<Source>,
    /// Whether it is inside a chain with `?.`.
    pub in_chain: bool,
    /// What the block of the call gives.
    pub block: Ty,
    /// The type of `&block` this many language blocks above.
    pub own_block: &'a dyn Fn(usize) -> Option<Rc<FunctionType>>,
    /// If the value is one of several errors, all of them.
    pub errors: &'a dyn Fn(VarId) -> Option<Rc<[ClassId]>>,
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
        type_name(self.classes, self.enums, self.types, ty)
    }

    fn accepts(&self, want: Ty, got: Ty) -> bool {
        accepts(self.classes, self.types, want, got)
    }

    fn without_nil(&self, ty: Ty) -> Ty {
        self.types.without_nil(ty)
    }

    fn optional(&self, ty: Ty) -> Ty {
        self.types.optional(ty)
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
        let source = (self.source)(value).filter(|source| source.text.starts_with("&:"));
        let message = match source {
            Some(Source { text, .. }) => format!(
                "`{text}` gets `{}`, it can be `nil`. Write a block: `{{ |x| x?.{} }}`",
                self.name(self.ty(value)),
                call.name
            ),
            None => format!(
                "{}. Write `?.{}` or {}",
                self.can_be_nil(value),
                call.name,
                self.check_first(value)
            ),
        };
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

    fn field(&self, id: ClassId, field: FieldId) -> Ty {
        let known = &self.classes[id].fields[field];
        if known.is_let {
            (self.let_type)(id, field)
        } else {
            known.ty
        }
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
        self.no_by_name(kind)?;
        self.no_dynamic(kind)?;
        Ok(match kind {
            InstrKind::Nil
            | InstrKind::Accept
            | InstrKind::Inline(_)
            | InstrKind::Object(_)
            | InstrKind::Puts(_)
            | InstrKind::Dbg { .. }
            | InstrKind::Debugger { .. }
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
            InstrKind::Panic(_)
            | InstrKind::Wrong(..)
            | InstrKind::NoBranch { .. }
            | InstrKind::Unexpected { .. }
            | InstrKind::Broken(_) => Ty::Never,
            InstrKind::Exit(code) => match ty(code) {
                got if Ty::Int.accepts(got) => Ty::Never,
                got => {
                    self.not_nil(*code, "`exit`")?;
                    let got = self.name(got);
                    let message = format!("expected `Int` as the code in `exit`, found `{got}`");
                    return Err(self.wrong_place(*code, message));
                }
            },
            InstrKind::Log { level, text, .. } => match ty(text) {
                got if Ty::Text.accepts(got) => Ty::Nil,
                got => {
                    let name = format!("`Log.{}`", level.name());
                    self.not_nil(*text, &name)?;
                    let got = self.name(got);
                    let message = format!("expected `String` as the text of {name}, found `{got}`");
                    return Err(self.wrong_place(*text, message));
                }
            },
            // The type of a cell is the type of the value in it.
            InstrKind::Copy(from)
            | InstrKind::Old(from)
            | InstrKind::Move(from)
            | InstrKind::SetConst(_, from)
            | InstrKind::Snapshot(from)
            | InstrKind::Message(from)
            | InstrKind::NewCell(from)
            | InstrKind::Load(from) => ty(from),
            InstrKind::Cast { ty, .. } => *ty,
            InstrKind::HasSlot { .. } => Ty::Bool,
            // The variable of the field has its type from the start.
            InstrKind::Slot { .. } => Ty::Never,
            InstrKind::SetSlot { cell, .. } => ty(cell),
            InstrKind::Recall(_) | InstrKind::Quote { .. } => Ty::Dynamic,
            InstrKind::Remember { .. } => Ty::Nil,
            InstrKind::Marks { .. } | InstrKind::OnlyMarks { .. } => Ty::Unknown,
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
                None if *op == BinaryOp::Push && ty(left).is_collection() => {
                    match self.push(*left, *right) {
                        Some(pushed) => pushed?,
                        None => self.binary(*op, ty(left), ty(right))?,
                    }
                }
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
            InstrKind::CallBlock {
                level,
                args,
                written,
            } => self.call_block(*level, args, written, None)?,
            InstrKind::Seed { .. } => Ty::Dynamic,
            InstrKind::New(id)
            | InstrKind::Single(id)
            | InstrKind::Pool(id)
            | InstrKind::StartPool(id)
            | InstrKind::Build { class: id, .. }
            | InstrKind::Spawn { class: id, .. } => {
                match self.classes.get(*id) {
                    Some(class) => Ty::of_class(class.kind, *id),
                    // The hidden object of a test group: a program cannot reach it.
                    None => Ty::Nil,
                }
            }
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
            InstrKind::Timer { .. } => Ty::Nil,
            InstrKind::Publish(event) => {
                let got = ty(event);
                self.not_nil(*event, "`Events.publish`")?;
                let is_event = match got {
                    Ty::Class(id) | Ty::Struct(id) => self.classes.get(id).is_none_or(|class| {
                        !class.is_config
                            && matches!(class.kind, ClassKind::Class | ClassKind::Struct)
                    }),
                    Ty::Unknown | Ty::Dynamic | Ty::Param(_) | Ty::Never => true,
                    _ => false,
                };
                if !is_event {
                    let got = self.name(got);
                    let message = format!(
                        "`Events.publish` takes an object of a class or a struct, found `{got}`"
                    );
                    return Err(self.wrong_place(*event, message));
                }
                Ty::Nil
            }
            InstrKind::Gets { .. } => self.optional(Ty::Text),
            InstrKind::EnvVar(name) => match ty(name) {
                got if Ty::Text.accepts(got) => self.optional(Ty::Text),
                got => {
                    self.not_nil(*name, "`ENV`")?;
                    let got = self.name(got);
                    let message =
                        format!("expected `String` as the name in `ENV[...]`, found `{got}`");
                    return Err(self.wrong_place(*name, message));
                }
            },
            InstrKind::Environment => Ty::Symbol,
            InstrKind::Sequence(_) => Ty::Int,
            InstrKind::ReadFile(_) => Ty::Dynamic,
            InstrKind::RunExample(_) => Ty::Nil,
            InstrKind::Stub { result, .. } => Ty::Class(*result),
            InstrKind::Type(of) => self.types.type_of(*of),
            InstrKind::ToJson(_) => Ty::Text,
            InstrKind::Rust { ty, .. } => *ty,
            InstrKind::ParseJson {
                text, ty: wanted, ..
            } => match ty(text) {
                got if Ty::Text.accepts(got) => *wanted,
                got => {
                    self.not_nil(*text, "`JSON.parse`")?;
                    let got = self.name(got);
                    let message =
                        format!("expected `String` as the text of `JSON.parse`, found `{got}`");
                    return Err(self.wrong_place(*text, message));
                }
            },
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
                        Use::Method(setter) => {
                            let setter = &class.methods[setter];
                            if let Some(message) = setter.closed(self.classes, self.package) {
                                return Err(message.into());
                            }
                            setter.takes()
                        }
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
                    spread: None,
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
                    spread: None,
                };
                self.dotted(*receiver, &call)?
            }
            InstrKind::Index {
                target,
                args,
                written,
            } => match self.class(ty(target)) {
                Some(class) => self.index(class, "[]", args, written)?,
                None => {
                    self.not_nil(*target, "`[]`")?;
                    self.read_index(*target, args)?
                }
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
                None => {
                    self.not_nil(*target, "`[]=`")?;
                    self.write_index(*target, args)?
                }
            },
            InstrKind::Sum(_) => Ty::Float,
            InstrKind::Array(items) => self.array(items),
            InstrKind::Walk { items, pair } => self.walk(*items, pair.as_deref())?,
            InstrKind::Item { items, part, .. } => self.walked(*items, *part),
            InstrKind::EndWalk | InstrKind::Assert { .. } => Ty::Nil,
            InstrKind::Raised(error) => {
                self.not_nil(*error, "`raise`")?;
                let ty = self.ty(*error);
                if !Ty::Error(None).accepts(ty) && !matches!(ty, Ty::Error(_) | Ty::Never) {
                    let message = format!(
                        "only an error can be raised, but this is `{}`",
                        self.name(ty)
                    );
                    return Err(self.wrong_place(*error, message));
                }
                Ty::Error(None)
            }
            InstrKind::CheckTuple {
                value,
                count,
                places,
            } => self.check_tuple(*value, *count, places.as_deref())?,
            InstrKind::CheckParts { value, count } => self.check_parts(*value, *count)?,
            InstrKind::Part {
                value,
                index,
                from_end,
            } => self.part(*value, *index, *from_end),
            InstrKind::Rest {
                value,
                before,
                after,
            } => self.rest(*value, *before, *after)?,
            InstrKind::Splat(items) | InstrKind::Elements(items) => self.after_star(*items)?,
            InstrKind::Spread(spread) => self.spread(spread)?,
            _ => told(),
        })
    }

    /// `send` and `respond_to?` need a dynamic file, unless they are written in the class itself.
    fn no_by_name(&self, kind: &InstrKind) -> Result<(), Problem> {
        let (object, name) = match kind {
            InstrKind::Method { receiver, name, .. } => (*receiver, name),
            InstrKind::Member { object, name, .. } => (*object, name),
            InstrKind::Spread(spread) => match &spread.call {
                SpreadCall::Method { receiver, name, .. } => (*receiver, name),
                _ => return Ok(()),
            },
            _ => return Ok(()),
        };
        if !is_by_name(name) {
            return Ok(());
        }
        let ty = self.without_nil(self.ty(object));
        let is_own = match self.class(ty) {
            Some(class) => class.method(name).is_some() || class.field(name).is_some(),
            // Several errors can have the same field.
            None => matches!(ty, Ty::Error(_)) || !self.ty(object).is_known(),
        };
        if is_own {
            return Ok(());
        }
        Err(only_dynamic(name).into())
    }

    /// Nothing can be done with `Dynamic` except carrying it around. Arguments are not looked at
    /// here: they are compared with the types of parameters.
    fn no_dynamic(&self, kind: &InstrKind) -> Result<(), Problem> {
        let is_object = |id: VarId| self.ty(id).class().is_some();
        let one = |id: VarId| vec![id];
        let used = match kind {
            InstrKind::Binary {
                op, left, right, ..
            } => match (op, self.ty(*left), self.ty(*right)) {
                (BinaryOp::Eq | BinaryOp::NotEq, Ty::Nil, _)
                | (BinaryOp::Eq | BinaryOp::NotEq, _, Ty::Nil) => Vec::new(),
                (BinaryOp::Push, left_ty, _) if left_ty.is_collection() => Vec::new(),
                _ if is_object(*left) => Vec::new(),
                _ => vec![*left, *right],
            },
            InstrKind::Unary(UnaryOp::Neg | UnaryOp::BitNot, value) => one(*value),
            InstrKind::Bound(value)
            | InstrKind::Exit(value)
            | InstrKind::Log { text: value, .. }
            | InstrKind::EnvVar(value)
            | InstrKind::ToJson(value)
            | InstrKind::ParseJson { text: value, .. }
            | InstrKind::Raised(value)
            | InstrKind::Splat(value)
            | InstrKind::Elements(value)
            | InstrKind::Walk { items: value, .. }
            | InstrKind::CheckTuple { value, .. }
            | InstrKind::CheckParts { value, .. }
            | InstrKind::SetName { object: value, .. }
            | InstrKind::Member { object: value, .. } => one(*value),
            InstrKind::Method { receiver, args, .. } => {
                let mut used = one(*receiver);
                let takes_types = matches!(self.ty(*receiver), Ty::Function(_));
                if !is_object(*receiver) && !takes_types {
                    used.extend(args);
                }
                used
            }
            InstrKind::Index { target, args, .. } if !is_object(*target) => one(*target)
                .into_iter()
                .chain(args.iter().copied())
                .collect(),
            InstrKind::SetIndex { target, args, .. } if !is_object(*target) => {
                let indexes = args.split_last().map_or(&[][..], |(_, indexes)| indexes);
                let indexes = indexes.iter().copied();
                one(*target).into_iter().chain(indexes).collect()
            }
            InstrKind::Spread(spread) => match spread.call {
                SpreadCall::Method { receiver, .. } => one(receiver),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        let found = used.into_iter().find(|id| self.ty(*id) == Ty::Dynamic);
        found.map_or(Ok(()), |id| Err(self.wrong_place(id, self.needs_as(id))))
    }

    /// The error about an operation with `Dynamic`.
    fn needs_as(&self, value: VarId) -> String {
        needs_as((self.source)(value).as_ref())
    }

    /// `x.name(...)` for any `x`.
    fn dotted(&self, object: VarId, call: &Dotted) -> Outcome {
        let receiver = self.ty(object);
        match (receiver.class(), receiver) {
            (Some(id), _)
                if self.classes[id].has_library(call.name)
                    || call.name.starts_with(SUPER_LIBRARY) =>
            {
                let name = without_super(call.name);
                self.ready_method(receiver, &Dotted { name, ..*call })
            }
            // The call after it checks the rest.
            (Some(id), _) if matches!(call.name, ASYNC | WITHIN) && self.classes[id].is_actor() => {
                Ok(receiver)
            }
            (Some(id), _) => self.method(id, call),
            (None, Ty::Optional(_)) => Err(self.dot_after_nil(object, call)),
            (None, Ty::Error(None)) if (self.errors)(object).is_some() => {
                self.one_of_errors(object, call)
            }
            (None, Ty::Enum(_) | Ty::Error(_)) => self.special(receiver, call),
            (None, Ty::Function(id)) if call.name == "call" => {
                if call.bang {
                    let text = (self.source)(object).map_or("f".into(), |source| source.text);
                    return Err(Bang::after_call(&format!("{text}.call(...)")).into());
                }
                if call.block {
                    return Err(no_block("call").into());
                }
                let ty = self.types.function_type(id);
                self.call_lambda(&ty, call.args, call.written, call.spread)
            }
            (None, Ty::Future(id)) => self.on_future(receiver, &self.types.function_type(id), call),
            (None, _) => self.ready_method(receiver, call),
        }
    }

    /// `f.await` and other calls of `Future(T)`.
    fn on_future(&self, receiver: Ty, answer: &FunctionType, call: &Dotted) -> Outcome {
        match call.name {
            AWAIT => {}
            "to_s" => return self.common(call),
            name if is_by_name(name) => return Err(only_dynamic(name).into()),
            name => {
                let receiver = self.name(receiver);
                let message = format!(
                    "`{receiver}` has no method `{name}`, wait for the answer first: \
                     `f.await.{name}`"
                );
                return Err(message.into());
            }
        }
        let is_optional = matches!(answer.result, Ty::Optional(_) | Ty::Unknown | Ty::Never);
        call.check_bang(match answer.raises.is_empty() {
            false => Bang::Raises {
                optional: is_optional,
            },
            true if is_optional => Bang::Optional,
            true => Bang::Useless,
        })?;
        if !call.args.is_empty() || call.spread.is_some() {
            return Err(wrong_count(AWAIT, 0, 0).into());
        }
        if call.block {
            return Err(no_block(AWAIT).into());
        }
        Ok(answer.result)
    }

    /// A method that the language has by itself.
    fn ready_method(&self, receiver: Ty, call: &Dotted) -> Outcome {
        if call.bang {
            self.check_bang(receiver, call.name, call.args.len())?;
        }
        if call.block {
            self.with_block(receiver, call)
        } else if let Some(spread) = call.spread {
            self.spread_builtin(receiver, call.name, spread)
        } else {
            self.builtin(receiver, call.name, call.args, call.written)
        }
    }

    pub fn call_block(
        &self,
        level: usize,
        args: &[VarId],
        written: &Written,
        spread: Option<&Spread>,
    ) -> Outcome {
        match (self.own_block)(level) {
            Some(ty) => self.call_lambda(&ty, args, written, spread),
            None => Ok(told()),
        }
    }

    /// A call of a lambda or a block of this type.
    fn call_lambda(
        &self,
        ty: &FunctionType,
        args: &[VarId],
        written: &Written,
        spread: Option<&Spread>,
    ) -> Outcome {
        if !written.labels.is_empty() {
            return Err("`call` has no named arguments".to_string().into());
        }
        if let Some(spread) = spread {
            let params = ty.params.iter().enumerate();
            let params = params.map(|(i, ty)| MethodParam {
                name: (i + 1).to_string().into(),
                wanted: None,
                ty: *ty,
                default: None,
                borrow: None,
                rest: false,
            });
            let params: Vec<MethodParam> = params.collect();
            self.spread_fits(&params, "`call`", spread, "")?;
            return Ok(ty.result);
        }
        let (need, given) = (ty.params.len(), args.len());
        if need != given {
            let message = format!("`call` expects arguments: {need}, got: {given}");
            return Err(message.into());
        }
        for (i, (want, arg)) in ty.params.iter().zip(args).enumerate() {
            self.fits(*want, *arg, written.literal(i), "")?;
        }
        Ok(ty.result)
    }

    /// The type of an instruction whose result nobody needs.
    fn nothing(&self, written: Ty) -> Ty {
        match written {
            Ty::Unknown => written,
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
            self.empty.borrow_mut().push((value, want));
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
        let advice = advice(self.classes, self.enums, self.types, want, got);
        let (want, got) = (self.name(want), self.name(got));
        let message = format!("{what}expected `{want}`, but this is `{got}`{advice}");
        self.wrong_place(value, message)
    }

    // Objects, structs and errors

    /// The method with types instead of its `forall T`.
    fn with_found<'m>(&self, method: &'m Method) -> Cow<'m, Method> {
        if method.forall.is_empty() {
            return Cow::Borrowed(method);
        }
        let unknown = vec![Ty::Unknown; method.forall.len()];
        let types = match self.found {
            Some((params, types)) if *params == *method.forall => types,
            _ => &unknown[..],
        };
        let ty = |ty: Ty| self.types.replace(ty, &method.forall, types);
        let mut made = method.clone();
        made.result = ty(made.result);
        for param in &mut made.params {
            param.ty = ty(param.ty);
        }
        Cow::Owned(made)
    }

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
            Use::Method(method) => {
                let method = &class.methods[method];
                if let Some(message) = method.closed(self.classes, self.package) {
                    return Err(message.into());
                }
                self.with_found(method)
            }
            Use::Field(id_there) => {
                let field = &class.fields[id_there];
                call.check_bang(field.bang)?;
                if !args.is_empty() || call.block {
                    let class = class.title();
                    let message = format!(
                        "`{name}` is a field of {class}, it takes no arguments and no block"
                    );
                    return Err(message.into());
                }
                return Ok(self.field(id, id_there));
            }
            Use::With => {
                call.check_bang(Bang::Useless)?;
                if call.block {
                    return Err(no_block("with").into());
                }
                if call.spread.is_some() {
                    return Ok(Ty::Struct(id));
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
        let fits = |param: &MethodParam, arg: usize| {
            let what = format!("argument `{}` of `{name}`: ", param.name);
            self.fits(param.ty, args[arg], written.literal(arg), &what)
        };
        if let Some(spread) = call.spread {
            self.spread_fits(&method.params, &title, spread, name)?;
        } else {
            let places = arrange(&method.params, &title, args.len(), written).map_err(misfit)?;
            for (param, arg) in method.params.iter().zip(places) {
                if let Some(arg) = arg {
                    fits(param, arg)?;
                }
            }
            if let Some(rest) = method.params.iter().position(|param| param.rest) {
                for arg in rest..args.len() - written.labels.len() {
                    fits(&method.params[rest], arg)?;
                }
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
        Ok(method.result)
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
        if matches!(name, "to_s" | "hash") || is_to_json(receiver, name) {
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
        if is_by_name(name) {
            return Err(only_dynamic(name).into());
        }
        let receiver = self.name(receiver);
        Err(format!("`{receiver}` has no method `{name}`{hint}").into())
    }

    /// `e.name`, where `e` is one of several errors: only a field that all of them have.
    fn one_of_errors(&self, object: VarId, call: &Dotted) -> Outcome {
        let is_plain = call.args.is_empty() && !call.block && call.spread.is_none();
        if !is_plain || matches!(call.name, "message" | "to_s" | "hash") {
            return self.special(self.ty(object), call);
        }
        let classes = (self.errors)(object).unwrap_or_default();
        let name = call.name;
        let mut found: Option<(Ty, ClassId)> = None;
        for id in &*classes {
            let class = &self.classes[*id];
            let Some(field) = class.field(name) else {
                let message = format!(
                    "this can be `{}`, and it has no field `{name}`. Write a separate `rescue` \
                     for it",
                    class.name
                );
                return Err(message.into());
            };
            let ty = class.fields[field].ty;
            match found {
                Some((first, other)) if !self.accepts(first, ty) || !self.accepts(ty, first) => {
                    let message = format!(
                        "field `{name}` is `{}` in `{}` and `{}` in `{}`. Write a separate \
                         `rescue` for each error",
                        self.name(first),
                        self.classes[other].name,
                        self.name(ty),
                        class.name
                    );
                    return Err(message.into());
                }
                Some(_) => {}
                None => found = Some((ty, *id)),
            }
        }
        if call.bang {
            self.check_bang(self.ty(object), name, 0)?;
        }
        Ok(found.map_or_else(told, |(ty, _)| ty))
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
        let result = method.result;
        Ok(match op {
            _ if right_ty == Ty::Unknown => right_ty,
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
        if let Some(result) = self.equal_collections(op, left, right) {
            return result;
        }
        let [left_ty, right_ty] = types.map(|ty| self.without_nil(ty));
        match (left_ty, right_ty) {
            // `nil` can be compared with anything.
            (Ty::Never, _) | (_, Ty::Never) => {}
            (Ty::Struct(a), Ty::Struct(b)) if a == b => {
                if let Some(method) = self.classes[a].method("==") {
                    if self.ty(right) == right_ty {
                        self.fits(method.takes(), right, literal, "")?;
                    }
                    return Ok(method.result);
                }
            }
            (
                Ty::Class(a) | Ty::Struct(a) | Ty::Mixin(a),
                Ty::Class(b) | Ty::Struct(b) | Ty::Mixin(b),
            ) if related(self.classes, a, b) || have_common(self.classes, a, b) => {}
            (Ty::Mixin(_), _) if self.accepts(left_ty, right_ty) => {}
            (_, Ty::Mixin(_)) if self.accepts(right_ty, left_ty) => {}
            (Ty::Enum(a), Ty::Enum(b)) if a == b => {}
            (Ty::Enum(id), Ty::Symbol) => self.compared_symbol(op, id, right)?,
            (Ty::Symbol, Ty::Enum(id)) => self.compared_symbol(op, id, left)?,
            // It is the same lambda or not.
            (Ty::Function(_), Ty::Function(_)) | (Ty::Future(_), Ty::Future(_))
                if self.accepts(left_ty, right_ty) || self.accepts(right_ty, left_ty) => {}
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
        self.all_fit(&method.params, args, written)?;
        Ok(method.result)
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
            _ if !value.is_known() => Ok(unknown(&[value])),
            UnaryOp::Neg if value.is_number() => Ok(value),
            UnaryOp::BitNot if value == Ty::Int => Ok(Ty::Int),
            UnaryOp::Neg | UnaryOp::BitNot => {
                let op = if op == UnaryOp::Neg { "-" } else { "~" };
                let any = self.any_type(&[value]);
                let value = self.name(value);
                Err(format!("`{op}` does not work with `{value}`{any}").into())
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
        let same = left == right && matches!(left, Ty::Symbol | Ty::Range | Ty::Param(_));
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
                let any = self.any_type(&[left, right]);
                let (op, left, right) = (op.text(), self.name(left), self.name(right));
                let message = format!("`{op}` does not work with `{left}` and `{right}`");
                Err(format!("{message}{earlier}{any}{advice}").into())
            }
        }
    }

    // Methods and `[]` of what is not a struct

    fn unknown_name(&self, receiver: Ty, name: &str) -> Outcome {
        if !receiver.is_known() {
            return Ok(unknown(&[receiver]));
        }
        if let Ty::Param(_) = receiver {
            let receiver = self.name(receiver);
            let message = format!("`{receiver}` can be any type, it has no method `{name}`");
            return Err(message.into());
        }
        let advice = self.method_advice(receiver, name);
        let receiver = self.name(receiver);
        Err(format!("`{receiver}` has no method `{name}`{advice}").into())
    }

    /// The end of an error about an operation, if one of the types is `T`.
    fn any_type(&self, types: &[Ty]) -> String {
        let mut types = types.iter().map(|ty| self.without_nil(*ty));
        let param = types.find(|ty| matches!(ty, Ty::Param(_)));
        param.map_or(String::new(), |ty| {
            format!(": `{}` can be any type", self.name(ty))
        })
    }

    /// `!` only changes something after a method that can give `nil`.
    fn check_bang(&self, receiver: Ty, name: &str, args: usize) -> Result<(), Problem> {
        let optional = match receiver {
            Ty::Never | Ty::Unknown => true,
            Ty::Text => text_method(name).is_none_or(|(.., gives)| matches!(gives, Gives::Maybe)),
            _ => self.may_give_nil(receiver, name, args),
        };
        if optional || self.builtin_names(receiver, name).is_none() {
            return Ok(());
        }
        Bang::Useless.check(name).map_err(Problem::from)
    }

    /// A built-in method with `*items`: how many arguments there will be is seen only at run time.
    fn spread_builtin(&self, receiver: Ty, name: &str, spread: &Spread) -> Outcome {
        if !receiver.is_known() {
            return Ok(unknown(&[receiver]));
        }
        match self.builtin_names(receiver, name) {
            None => self.unknown_name(receiver, name),
            Some(true) => Err(format!("method `{name}` needs a block").into()),
            Some(false) if !spread.written.labels.is_empty() => {
                Err(format!("`{name}` cannot have named arguments").into())
            }
            Some(false) => {
                let (min, types, result) = match (receiver, name) {
                    (_, "to_s") => (0, Vec::new(), Ty::Text),
                    (_, "hash") => (0, Vec::new(), Ty::Int),
                    (_, TO_JSON) => {
                        self.check_json(receiver)?;
                        (0, Vec::new(), Ty::Text)
                    }
                    (Ty::Text, _) => {
                        let (min, types, gives) = text_method(name).expect("there is one");
                        (min, types.to_vec(), self.text_result(name, &gives))
                    }
                    _ => self.row_takes(receiver, name, spread.args.len())?,
                };
                self.spread_row(name, min, &types, spread)?;
                Ok(result)
            }
        }
    }

    fn check_json(&self, receiver: Ty) -> Result<(), Problem> {
        let json = Json {
            types: self.types,
            has_json: &|id| self.classes.has_json(id),
            has_type: &|_| false,
            data: &|_| None,
            name: &|ty| self.name(ty),
        };
        match json.problem(receiver, false) {
            Some(reason) => Err(format!("`{TO_JSON}`: {reason}").into()),
            None => Ok(()),
        }
    }

    fn spread_row(
        &self,
        name: &str,
        min: usize,
        types: &[Ty],
        spread: &Spread,
    ) -> Result<(), Problem> {
        let params = types.iter().enumerate().map(|(i, ty)| MethodParam {
            name: (i + 1).to_string().into(),
            wanted: None,
            ty: *ty,
            // Only whether there is one matters here.
            default: (i >= min).then_some(0),
            borrow: None,
            rest: false,
        });
        let params: Vec<MethodParam> = params.collect();
        self.spread_fits(&params, &format!("`{name}`"), spread, "")
    }

    fn builtin(&self, receiver: Ty, name: &str, args: &[VarId], written: &Written) -> Outcome {
        if !receiver.is_known() {
            return Ok(unknown(&[receiver]));
        }
        let Some(needs_block) = self.builtin_names(receiver, name) else {
            return self.unknown_name(receiver, name);
        };
        if !written.labels.is_empty() && name != PARALLEL_MAP {
            return Err(format!("`{name}` cannot have named arguments").into());
        }
        if needs_block {
            return Err(format!("method `{name}` needs a block").into());
        }
        let result = match (receiver, name) {
            (_, "to_s") => Ty::Text,
            (_, "hash") => Ty::Int,
            (_, TO_JSON) => {
                self.check_json(receiver)?;
                Ty::Text
            }
            (Ty::Text, _) => return self.text_call(name, args),
            _ => return self.row_method(receiver, name, args),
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
        Ok(self.text_result(name, &gives))
    }

    fn text_result(&self, name: &str, gives: &Gives) -> Ty {
        match gives {
            Gives::Type(ty) => *ty,
            Gives::Parts => self.types.array(Ty::Text),
            Gives::Maybe => self.optional(match name {
                "to_f" => Ty::Float,
                _ => Ty::Int,
            }),
        }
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

/// The methods that call and look for others by name. Only dynamic files have them.
pub const SEND: &str = "send";
const RESPOND_TO: &str = "respond_to?";

pub fn is_by_name(name: &str) -> bool {
    matches!(name, SEND | RESPOND_TO)
}

/// The error about `send` and `respond_to?` in an ordinary file.
pub fn only_dynamic(name: &str) -> String {
    format!("`{name}` is only allowed in a file that starts with `# dynamic`")
}

/// The error about an operation with a value of type `Dynamic`.
pub fn needs_as(source: Option<&Source>) -> String {
    match source {
        Some(Source { text, .. }) => {
            format!("`{text}` is `Dynamic`, tell its type first, for example `{text}.as(Int)`")
        }
        None => "this is `Dynamic`, tell its type first, for example `(...).as(Int)`".into(),
    }
}

/// The type when we do not know the operands: a value that never exists gives nothing.
fn unknown(values: &[Ty]) -> Ty {
    let never = values.iter().find(|ty| **ty == Ty::Never);
    *never.unwrap_or(&Ty::Unknown)
}
