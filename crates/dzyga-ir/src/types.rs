//! Types of values. What we do not check yet is `Dynamic`, see `later`. The interpreter does not
//! look at types.

use std::cell::RefCell;
use std::collections::HashMap;

use dzyga_syntax::ast::{Type, TypeKind};
use dzyga_syntax::{Error, Span};

use crate::structs::{Misfit, Use, arrange, is_exact};
use crate::{
    ArrayId, Arrays, Bang, BinaryOp, Class, ClassId, ConstId, FieldId, FuncId, InstrKind, Literal,
    Method, MethodParam, OuterVar, Ty, UnaryOp, Var, VarId, Written,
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
            Self::Array(_) => "Array",
        }
    }

    pub fn is_number(self) -> bool {
        matches!(self, Self::Int | Self::Float)
    }

    /// Whether we know enough to talk about an error.
    pub fn is_known(self) -> bool {
        !matches!(self, Self::Never | Self::Dynamic)
    }

    /// Whether a value of type `got` can be where `self` is written.
    pub fn accepts(self, got: Self) -> bool {
        let arrays = matches!((self, got), (Self::Array(_), Self::Array(_)));
        self == got
            || !self.is_known()
            || !got.is_known()
            || arrays && (self == Self::EMPTY || got == Self::EMPTY)
    }
}

/// The name for an error message, for a struct the full one: `Shop::Size`.
pub fn type_name(classes: &[Class], arrays: &Arrays, ty: Ty) -> String {
    match ty {
        Ty::Array(id) if ty != Ty::EMPTY => {
            format!("Array({})", type_name(classes, arrays, arrays.item(id)))
        }
        Ty::Struct(id) => classes[id].name.to_string(),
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

/// What to do when a number of the other type is needed.
pub fn advice(want: Ty, got: Ty) -> &'static str {
    match (want, got) {
        (Ty::Float, Ty::Int) => ", write `.to_f`",
        (Ty::Int, Ty::Float) => ", write `.round`, `.floor` or `.to_i`",
        _ => "",
    }
}

/// A type error. `place` is the operand that is wrong, without it the whole instruction is.
pub struct Problem {
    pub place: Option<VarId>,
    pub message: String,
}

impl From<String> for Problem {
    fn from(message: String) -> Self {
        Self {
            place: None,
            message,
        }
    }
}

/// What the type of a result depends on.
pub struct Known<'a> {
    pub classes: &'a [Class],
    pub arrays: &'a RefCell<Arrays>,
    pub vars: &'a [Var],
    /// Values that are `nil` in some branches, with the place and the error for a type without `?`.
    pub maybe_nil: &'a HashMap<VarId, (Span, String)>,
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
}

type Outcome = Result<Ty, Problem>;

impl Known<'_> {
    fn ty(&self, id: VarId) -> Ty {
        self.vars[id].ty
    }

    fn name(&self, ty: Ty) -> String {
        type_name(self.classes, &self.arrays.borrow(), ty)
    }

    /// The struct with its number.
    fn class(&self, ty: Ty) -> Option<(ClassId, &Class)> {
        match ty {
            Ty::Struct(id) => Some((id, &self.classes[id])),
            _ => None,
        }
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
            InstrKind::Unary(op, value) => self.unary(*op, ty(value))?,
            InstrKind::Binary {
                op,
                left,
                right,
                literal,
            } => match self.class(ty(left)) {
                _ if matches!(ty(left), Ty::Array(_)) => self.array_operator(*op, *left, *right)?,
                Some((_, class)) if self.is_ready(*right) => {
                    self.operator(class, *op, *left, *right, *literal)?
                }
                _ => self.binary(*op, ty(left), ty(right))?,
            },
            InstrKind::Bound(value) => match ty(value) {
                got if Ty::Int.accepts(got) => got,
                got => {
                    let got = self.name(got);
                    return Err(format!("a range bound must be `Int`, but this is `{got}`").into());
                }
            },
            InstrKind::Call { func, .. } => (self.call)(*func),
            InstrKind::New(id) => match self.classes.get(*id) {
                Some(class) if class.is_struct() => Ty::Struct(*id),
                _ => later(self.span),
            },
            InstrKind::Ready(object) => ty(object),
            InstrKind::Field { class, field, .. } => self.field(*class, *field),
            InstrKind::SetField {
                class,
                field,
                value,
                ..
            } => {
                let want = self.field(*class, *field);
                self.fits(want, *value, Literal::Other)?;
                self.nothing(want)
            }
            InstrKind::SetName {
                object,
                name,
                value,
                literal,
            } => match self.class(ty(object)) {
                Some((id, class)) => {
                    let want = match class.find_write(id, name, self.from)? {
                        Use::Method(setter) => class.methods[setter].params[0].ty,
                        Use::Field(field) => class.fields[field].ty,
                        Use::With | Use::Common => unreachable!("they are not written to"),
                    };
                    self.fits(want, *value, *literal)?;
                    self.nothing(want)
                }
                None => self.unknown_name(ty(object), &format!("{name}="))?,
            },
            InstrKind::Member { object, name, .. } => match self.class(ty(object)) {
                Some((id, class)) => self.method(id, class, name, &[], &Written::default())?,
                None => self.builtin(ty(object), name, &[], &Written::default())?,
            },
            InstrKind::Method {
                receiver,
                name,
                bang,
                args,
                written,
                block,
            } => match self.class(ty(receiver)) {
                Some((id, class)) if !bang && block.is_none() => {
                    self.method(id, class, name, args, written)?
                }
                Some(_) => later(self.span),
                None => {
                    let receiver = ty(receiver);
                    if *bang {
                        self.check_bang(receiver, name)?;
                    }
                    if block.is_some() {
                        self.with_block(receiver, name)?
                    } else {
                        self.builtin(receiver, name, args, written)?
                    }
                }
            },
            InstrKind::Index {
                target,
                args,
                written,
            } => match self.class(ty(target)) {
                Some((_, class)) => self.index(class, "[]", args, written)?,
                None => match ty(target) {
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
                Some((_, class)) => {
                    self.index(class, "[]=", args, written)?;
                    Ty::Nil
                }
                None => match (ty(target), args.split_last()) {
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
                Ty::Array(_) | Ty::Range => Ty::Int,
                Ty::Int | Ty::Float | Ty::Bool | Ty::Nil | Ty::Text | Ty::Symbol => {
                    let got = self.name(ty(items));
                    return Err(Problem {
                        place: Some(*items),
                        message: format!("`for` cannot go over `{got}`"),
                    });
                }
                Ty::Never => Ty::Never,
                Ty::Struct(_) | Ty::Dynamic => later(self.span),
            },
            InstrKind::Item { items, .. } => match ty(items) {
                Ty::Array(id) => self.arrays.borrow().item(id),
                Ty::Range => Ty::Int,
                Ty::Never => Ty::Never,
                _ => later(self.span),
            },
            InstrKind::EndWalk | InstrKind::Assert { .. } => Ty::Nil,
            _ => later(self.span),
        })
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
    /// written in the code: an integer there becomes a float.
    fn fits(&self, want: Ty, value: VarId, literal: Literal) -> Result<(), Problem> {
        let got = self.ty(value);
        if want.is_known()
            && want != Ty::Nil
            && let Some((_, message)) = self.maybe_nil.get(&value)
        {
            return Err(self.wrong_place(value, message.clone()));
        }
        if want.accepts(got) {
            if got == Ty::EMPTY {
                self.empty.borrow_mut().push((value, want));
            }
            return Ok(());
        }
        let is_float = want == Ty::Float && got == Ty::Int && literal.is_int();
        if is_float && (self.int)(value).is_none_or(is_exact) {
            return Ok(());
        }
        let advice = advice(want, got);
        let (want, got) = (self.name(want), self.name(got));
        Err(Problem {
            place: Some(value),
            message: format!("expected `{want}`, but this is `{got}`{advice}"),
        })
    }

    // Arrays

    /// `[a, b]`: all elements have the same type.
    fn array(&self, items: &[VarId]) -> Outcome {
        if items.is_empty() {
            return Ok(Ty::EMPTY);
        }
        // `[1, nil]` is an array of `Int?`.
        if items.iter().any(|item| self.ty(*item) == Ty::Nil) {
            return Ok(later(self.span));
        }
        let first = &items[0];
        let types = || items.iter().map(|item| self.ty(*item));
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
                return Err(Problem {
                    place: Some(*item),
                    message: format!(
                        "elements of an array must have the same type, but here are `{want}` and \
                         `{got}`"
                    ),
                });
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
        match self.ty(*index) {
            Ty::Int => Ok(self.arrays.borrow().item(array)),
            Ty::Range => Ok(Ty::Array(array)),
            got if got.is_known() => Err(Problem {
                place: Some(*index),
                message: format!(
                    "an index of an array must be `Int`, but this is `{}`",
                    self.name(got)
                ),
            }),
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
            return Err(Problem {
                place: Some(value),
                message: format!("expected `Float`, but this is `Int`, write `{number}.0`"),
            });
        }
        self.fits(want, value, Literal::Other)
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
        if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) && left_ty.accepts(right_ty) {
            self.empty
                .borrow_mut()
                .extend([(left, right_ty), (right, left_ty)]);
            return Ok(Ty::Bool);
        }
        self.binary(op, left_ty, right_ty)
    }

    // Structs

    /// `x.name(...)`
    fn method(
        &self,
        id: ClassId,
        class: &Class,
        name: &str,
        args: &[VarId],
        written: &Written,
    ) -> Outcome {
        let misfit = |misfit: Misfit| Problem {
            place: misfit.arg.map(|arg| args[arg]),
            message: misfit.message,
        };
        let method = match class.find(id, name, self.from)? {
            Use::Method(method) => &class.methods[method],
            Use::Field(_) if !args.is_empty() => {
                let class = class.title();
                let message =
                    format!("`{name}` is a field of {class}, it takes no arguments and no block");
                return Err(message.into());
            }
            Use::Field(field) => return Ok(class.fields[field].ty),
            Use::With => {
                let fields = class.with_fields(id, args.len(), written, self.from);
                for (field, arg) in fields.map_err(misfit)? {
                    self.fits(class.fields[field].ty, args[arg], written.literal(arg))?;
                }
                return Ok(Ty::Struct(id));
            }
            Use::Common if args.is_empty() => {
                return Ok(if name == "hash" { Ty::Int } else { Ty::Text });
            }
            Use::Common => return Err(wrong_count(name, 0, 0).into()),
        };
        if method.params.iter().any(|param| param.rest) {
            return Ok(later(self.span));
        }
        let title = format!("`{name}` of {}", class.title());
        let places = arrange(&method.params, &title, args.len(), written).map_err(misfit)?;
        for (param, arg) in method.params.iter().zip(places) {
            if let Some(arg) = arg {
                self.fits(param.ty, args[arg], written.literal(arg))?;
            }
        }
        if method.block {
            return Ok(later(self.span));
        }
        Ok((self.call)(method.func))
    }

    /// `x op value`, where `x` is a struct.
    fn operator(
        &self,
        class: &Class,
        op: BinaryOp,
        left: VarId,
        right: VarId,
        literal: Literal,
    ) -> Outcome {
        let (left_ty, right_ty) = (self.ty(left), self.ty(right));
        let is_equality = matches!(op, BinaryOp::Eq | BinaryOp::NotEq);
        if is_equality && right_ty == Ty::Nil {
            return Ok(Ty::Bool);
        }
        let wrong = || {
            let (left, right) = (self.name(left_ty), self.name(right_ty));
            let op = op.text();
            format!("`{op}` does not work with `{left}` and `{right}`")
        };
        if is_equality && !left_ty.accepts(right_ty) {
            return Err(wrong().into());
        }
        let result = match own_operator(class, op) {
            Some(method) => {
                self.fits(method.params[0].ty, right, literal)?;
                (self.call)(method.func)
            }
            None if is_equality => Ty::Bool,
            None => return Err(wrong().into()),
        };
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
            self.fits(param.ty, *arg, written.literal(i))?;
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
        // `nil` can be compared with anything.
        let with_nil = left == Ty::Nil || right == Ty::Nil;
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
            Eq | NotEq if numbers || bools || texts || same || with_nil => Ok(Ty::Bool),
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
                let (op, left, right) = (op.text(), self.name(left), self.name(right));
                Err(format!("`{op}` does not work with `{left}` and `{right}`{advice}").into())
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
            Some(false) => Err(format!("method `{name}` does not take a block").into()),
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
                if got.is_known() && !got.is_number() && got != Ty::Nil {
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
                let (want, got) = (self.name(*want), self.name(got));
                let message = format!("method `{name}` expected `{want}`, got `{got}`");
                return Err(self.wrong_place(*arg, message));
            }
        }
        Ok(match gives {
            Gives::Type(ty) => ty,
            Gives::Parts => self.array_of(Ty::Text),
            Gives::Maybe => later(self.span),
        })
    }

    /// `text[args]`
    fn character(&self, args: &[VarId]) -> Outcome {
        let [index] = args else {
            let count = args.len();
            return Err(format!("a string takes one index, got: {count}").into());
        };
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
