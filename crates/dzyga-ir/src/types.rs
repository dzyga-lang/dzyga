//! Types of values. For now they are known only for numbers, `Bool` and text, the rest is
//! `Dynamic`. The interpreter does not look at them.

use dzyga_syntax::Error;
use dzyga_syntax::ast::{Type, TypeKind};

use crate::{BinaryOp, ConstId, FuncId, InstrKind, Ty, UnaryOp, Var, VarId};

/// A type error, or a type that the program needs and the compiler does not know yet. `run` does
/// not show them: until types are checked everywhere, only compiled programs need them.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeError {
    /// The function with this error: it does not matter if nobody calls the function.
    pub func: FuncId,
    pub error: Error,
}

impl Ty {
    /// As it is written in a program.
    pub fn name(self) -> &'static str {
        match self {
            Self::Never => "no value",
            Self::Dynamic => "Dynamic",
            Self::Int => "Int",
            Self::Float => "Float",
            Self::Bool => "Bool",
            Self::Nil => "nil",
            Self::Text => "String",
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
        self == got || !self.is_known() || !got.is_known()
    }
}

/// The written type, `Dynamic` if we do not know it yet.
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

/// The type of the result. `Err` is the text of a type error.
pub fn result(
    kind: &InstrKind,
    vars: &[Var],
    call: impl Fn(FuncId) -> Ty,
    constant: impl Fn(ConstId) -> Ty,
) -> Result<Ty, String> {
    let ty = |id: &VarId| vars[*id].ty;
    Ok(match kind {
        InstrKind::Nil | InstrKind::Puts(_) => Ty::Nil,
        InstrKind::Bool(_) => Ty::Bool,
        InstrKind::Int(_) => Ty::Int,
        InstrKind::Float(_) => Ty::Float,
        InstrKind::Str(_) | InstrKind::Text(_) | InstrKind::Concat(_) => Ty::Text,
        InstrKind::Panic(_) => Ty::Never,
        InstrKind::Copy(from) | InstrKind::Move(from) | InstrKind::SetConst(_, from) => ty(from),
        InstrKind::Const(id) => constant(*id),
        InstrKind::Place(read) => result(read, vars, call, constant)?,
        InstrKind::Unary(op, value) => unary(*op, ty(value))?,
        InstrKind::Binary {
            op, left, right, ..
        } => binary(*op, ty(left), ty(right))?,
        InstrKind::Bound(value) => match ty(value) {
            got if Ty::Int.accepts(got) => got,
            got => {
                return Err(format!(
                    "a range bound must be `Int`, but this is `{}`",
                    got.name()
                ));
            }
        },
        InstrKind::Call { func, .. } => call(*func),
        InstrKind::Member { object, name, .. } => method(ty(object), name, 0)?,
        InstrKind::Method {
            receiver,
            name,
            bang: false,
            args,
            block: None,
            ..
        } => method(ty(receiver), name, args.len())?,
        _ => Ty::Dynamic,
    })
}

fn unary(op: UnaryOp, value: Ty) -> Result<Ty, String> {
    let ready = !value.is_known() || value == Ty::Text;
    match op {
        // The builder checks the condition itself: it knows its place.
        UnaryOp::Not | UnaryOp::Truth => Ok(Ty::Bool),
        _ if ready => Ok(unknown(&[value])),
        UnaryOp::Neg if value.is_number() => Ok(value),
        UnaryOp::BitNot if value == Ty::Int => Ok(Ty::Int),
        UnaryOp::Neg | UnaryOp::BitNot => {
            let op = if op == UnaryOp::Neg { "-" } else { "~" };
            Err(format!("`{op}` does not work with `{}`", value.name()))
        }
    }
}

/// The type when we do not know the operands: a value that never exists gives nothing.
fn unknown(values: &[Ty]) -> Ty {
    if values.contains(&Ty::Never) {
        Ty::Never
    } else {
        Ty::Dynamic
    }
}

fn binary(op: BinaryOp, left: Ty, right: Ty) -> Result<Ty, String> {
    use BinaryOp::{
        Add, BitAnd, BitOr, BitXor, Compare, Div, Eq, Greater, GreaterEq, Less, LessEq, Mul, NotEq,
        Push, Rem, Shr, Sub, WrappingAdd, WrappingMul, WrappingSub,
    };
    let numbers = left.is_number() && right.is_number();
    let ints = left == Ty::Int && right == Ty::Int;
    let bools = left == Ty::Bool && right == Ty::Bool;
    // Strings have their own rules, and `nil` can be compared with anything.
    let texts = left == Ty::Text && right == Ty::Text;
    let with_nil = matches!(op, Eq | NotEq) && (left == Ty::Nil || right == Ty::Nil);
    if !left.is_known() || !right.is_known() || texts || with_nil {
        return Ok(unknown(&[left, right]));
    }
    match op {
        Add | Sub | Mul | Div | Rem if ints => Ok(Ty::Int),
        Add | Sub | Mul | Div | Rem if numbers => Ok(Ty::Float),
        WrappingAdd | WrappingSub | WrappingMul | BitAnd | BitOr | BitXor | Push | Shr if ints => {
            Ok(Ty::Int)
        }
        Less | LessEq | Greater | GreaterEq if numbers => Ok(Ty::Bool),
        Eq | NotEq if numbers || bools => Ok(Ty::Bool),
        Compare if numbers => Ok(Ty::Int),
        _ => Err(format!(
            "`{}` does not work with `{}` and `{}`",
            op.text(),
            left.name(),
            right.name()
        )),
    }
}

fn method(receiver: Ty, name: &str, args: usize) -> Result<Ty, String> {
    let result = match (receiver, name) {
        (Ty::Never, _) => return Ok(Ty::Never),
        // Every value has these two, but we cannot compile them yet.
        (Ty::Dynamic | Ty::Text | Ty::Nil, _) | (_, "to_s" | "hash") => return Ok(Ty::Dynamic),
        (Ty::Int, "to_f") => Ty::Float,
        (Ty::Int | Ty::Float, "abs") => receiver,
        (Ty::Float, "to_i" | "floor" | "round") => Ty::Int,
        _ => return Err(format!("`{}` has no method `{name}`", receiver.name())),
    };
    if args > 0 {
        return Err(format!("method `{name}` takes no arguments"));
    }
    Ok(result)
}
