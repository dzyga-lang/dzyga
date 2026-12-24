//! Types of values. For now they are known only for numbers, `Bool` and text, the rest is
//! `Dynamic`. The interpreter does not look at them.

use std::cell::RefCell;

use dzyga_syntax::Error;
use dzyga_syntax::ast::{Type, TypeKind};

use crate::structs::{Misfit, Use, arrange, is_exact};
use crate::{
    ArrayId, Arrays, BinaryOp, Class, ClassId, ConstId, FieldId, FuncId, InstrKind, Literal,
    Method, MethodParam, Ty, UnaryOp, Var, VarId, Written,
};

/// A type error, or a type that the program needs and the compiler does not know yet. `run` does
/// not show them: until types are checked everywhere, only compiled programs need them.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeError {
    /// The function with this error: it does not matter if nobody calls the function.
    pub func: FuncId,
    pub error: Error,
}

/// Methods of an array that `run` knows and a compiled program does not.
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
];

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
            Self::Struct(_) => "struct",
            Self::Array(_) => "Array",
        }
    }

    pub fn is_number(self) -> bool {
        matches!(self, Self::Int | Self::Float)
    }

    /// Whether we know enough to talk about an error.
    fn is_known(self) -> bool {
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

/// The written type if the language has it by itself, `Dynamic` if we do not know it yet.
pub fn written(ty: &Type) -> Ty {
    match &ty.kind {
        TypeKind::Nil => Ty::Nil,
        TypeKind::Named { path, args } if args.is_empty() => match path.as_slice() {
            [name] if name == "Int" => Ty::Int,
            [name] if name == "Float" => Ty::Float,
            [name] if name == "Bool" => Ty::Bool,
            _ => Ty::Dynamic,
        },
        _ => Ty::Dynamic,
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
    /// Filled here: `[]` that went to a place with this type.
    pub empty: &'a RefCell<Vec<(VarId, Ty)>>,
    /// The class in whose text the code is written.
    pub from: Option<ClassId>,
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
        class.map_or(Ty::Dynamic, |class| class.fields[field].ty)
    }

    /// The type of the result.
    pub fn result(&self, kind: &InstrKind) -> Outcome {
        let ty = |id: &VarId| self.ty(*id);
        Ok(match kind {
            InstrKind::Nil | InstrKind::Puts(_) => Ty::Nil,
            InstrKind::Bool(_) => Ty::Bool,
            InstrKind::Int(_) => Ty::Int,
            InstrKind::Float(_) => Ty::Float,
            InstrKind::Str(_) | InstrKind::Text(_) | InstrKind::Concat(_) => Ty::Text,
            InstrKind::Panic(_) => Ty::Never,
            InstrKind::Copy(from) | InstrKind::Move(from) | InstrKind::SetConst(_, from) => {
                ty(from)
            }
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
                _ => Ty::Dynamic,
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
                None => Ty::Dynamic,
            },
            InstrKind::Member { object, name, .. } => match self.class(ty(object)) {
                Some((id, class)) => self.method(id, class, name, &[], &Written::default())?,
                None => self.builtin(ty(object), name, 0)?,
            },
            InstrKind::Method {
                receiver,
                name,
                bang: false,
                args,
                written,
                block: None,
            } => match self.class(ty(receiver)) {
                Some((id, class)) => self.method(id, class, name, args, written)?,
                None => self.builtin(ty(receiver), name, args.len())?,
            },
            InstrKind::Index {
                target,
                args,
                written,
            } => match self.class(ty(target)) {
                Some((_, class)) => self.index(class, "[]", args, written)?,
                None => match ty(target) {
                    Ty::Array(id) => self.element(id, args)?,
                    _ => Ty::Dynamic,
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
                    _ => Ty::Dynamic,
                },
            },
            InstrKind::Array(items) => self.array(items)?,
            InstrKind::Walk { items, .. } => match ty(items) {
                Ty::Array(_) => Ty::Int,
                Ty::Int | Ty::Float | Ty::Bool => {
                    let got = self.name(ty(items));
                    return Err(Problem {
                        place: Some(*items),
                        message: format!("`for` cannot go over `{got}`"),
                    });
                }
                _ => Ty::Dynamic,
            },
            InstrKind::Item { items, .. } => match ty(items) {
                Ty::Array(id) => self.arrays.borrow().item(id),
                _ => Ty::Dynamic,
            },
            InstrKind::EndWalk => Ty::Nil,
            _ => Ty::Dynamic,
        })
    }

    /// The type of an instruction whose result nobody needs.
    fn nothing(&self, written: Ty) -> Ty {
        match written {
            Ty::Dynamic => Ty::Dynamic,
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
        let Some(first) = items.first() else {
            return Ok(Ty::EMPTY);
        };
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
                self.empty.borrow_mut().push((*item, Ty::Dynamic));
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
        Ok(self.arrays.borrow_mut().of(want))
    }

    /// `items[args]`
    fn element(&self, array: ArrayId, args: &[VarId]) -> Outcome {
        let [index] = args else {
            let count = args.len();
            return Err(format!("an array takes one index, got: {count}").into());
        };
        match self.ty(*index) {
            Ty::Int => Ok(self.arrays.borrow().item(array)),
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
            return Ok(Ty::Dynamic);
        };
        if right_ty == Ty::Never {
            return Ok(Ty::Never);
        }
        if op == BinaryOp::Push {
            self.put(id, right)?;
            return Ok(left_ty);
        }
        if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) && left_ty.accepts(right_ty) {
            // `run` can do it, `check` will say that we cannot yet.
            self.empty
                .borrow_mut()
                .extend([(left, right_ty), (right, left_ty)]);
            return Ok(Ty::Dynamic);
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
            Use::Common => return Ok(Ty::Dynamic),
        };
        if method.params.iter().any(|param| param.rest) {
            return Ok(Ty::Dynamic);
        }
        let title = format!("`{name}` of {}", class.title());
        let places = arrange(&method.params, &title, args.len(), written).map_err(misfit)?;
        for (param, arg) in method.params.iter().zip(places) {
            if let Some(arg) = arg {
                self.fits(param.ty, args[arg], written.literal(arg))?;
            }
        }
        // The common `to_s` and `hash` do more than their own code.
        if method.block || ["to_s", "hash"].contains(&name) {
            return Ok(Ty::Dynamic);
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
            return Ok(Ty::Dynamic);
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
            _ if right_ty == Ty::Dynamic => Ty::Dynamic,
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
            return Ok(Ty::Dynamic);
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
        let ready = !value.is_known() || value == Ty::Text;
        match op {
            // The builder checks the condition itself: it knows its place.
            UnaryOp::Not | UnaryOp::Truth => Ok(Ty::Bool),
            _ if ready => Ok(unknown(&[value])),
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
        let repeat = op == Mul && left == Ty::Text && right == Ty::Int;
        // Strings have their own rules, and `nil` can be compared with anything.
        let texts = left == Ty::Text && right == Ty::Text;
        let with_nil = matches!(op, Eq | NotEq) && (left == Ty::Nil || right == Ty::Nil);
        if !left.is_known() || !right.is_known() || texts || repeat || with_nil {
            return Ok(unknown(&[left, right]));
        }
        match op {
            Add | Sub | Mul | Div | Rem if ints => Ok(Ty::Int),
            Add | Sub | Mul | Div | Rem if numbers => Ok(Ty::Float),
            WrappingAdd | WrappingSub | WrappingMul | BitAnd | BitOr | BitXor | Push | Shr
                if ints =>
            {
                Ok(Ty::Int)
            }
            Less | LessEq | Greater | GreaterEq if numbers => Ok(Ty::Bool),
            Eq | NotEq if numbers || bools => Ok(Ty::Bool),
            Compare if numbers => Ok(Ty::Int),
            _ => {
                let (op, left, right) = (op.text(), self.name(left), self.name(right));
                Err(format!("`{op}` does not work with `{left}` and `{right}`").into())
            }
        }
    }

    /// A method of a value that is not a struct.
    fn builtin(&self, receiver: Ty, name: &str, args: usize) -> Outcome {
        let result = match (receiver, name) {
            (Ty::Never, _) => return Ok(Ty::Never),
            // Every value has these two, but we cannot compile them yet.
            (Ty::Dynamic | Ty::Text | Ty::Nil, _) | (_, "to_s" | "hash") => {
                return Ok(Ty::Dynamic);
            }
            (Ty::Int, "to_f") => Ty::Float,
            (Ty::Int | Ty::Float, "abs") => receiver,
            (Ty::Float, "to_i" | "floor" | "round") => Ty::Int,
            (Ty::Array(_), "size") => Ty::Int,
            (Ty::Array(_), "empty?") => Ty::Bool,
            (Ty::Array(_), name) if ARRAY_METHODS.contains(&name) => return Ok(Ty::Dynamic),
            _ => {
                let receiver = self.name(receiver);
                return Err(format!("`{receiver}` has no method `{name}`").into());
            }
        };
        if args > 0 {
            return Err(format!("method `{name}` takes no arguments").into());
        }
        Ok(result)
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
    if values.contains(&Ty::Never) {
        Ty::Never
    } else {
        Ty::Dynamic
    }
}
