//! Arguments for parameters with `borrow`. An array, a hash and a set are shared anyway, but a struct
//! would be copied, so the function gets the place where it lies.

use dzyga_syntax::ast::{Expr, ExprKind};

use super::{Builder, ParamInfo, Signature};
use crate::{BinaryOp, InstrKind, Ty, VarId};

impl ParamInfo {
    /// Whether the function works with the struct of the caller.
    pub fn is_lent(&self) -> bool {
        self.borrow.is_some() && matches!(self.ty, Ty::Struct(_))
    }
}

impl Signature {
    /// The same for the only parameter of a setter.
    pub fn lends_first(&self) -> bool {
        self.params.first().is_some_and(ParamInfo::is_lent)
    }
}

/// Whether a parameter with `borrow` can have this type. An unknown type has its own error.
pub fn can_borrow(ty: Ty) -> bool {
    matches!(
        ty,
        Ty::Array(_) | Ty::Hash(_) | Ty::Set(_) | Ty::Struct(_) | Ty::Unknown | Ty::Never
    )
}

/// Whether this can be more than a new value.
fn has_place(value: &Expr) -> bool {
    matches!(
        value.kind,
        ExprKind::Local(_)
            | ExprKind::SelfRef
            | ExprKind::Const(_)
            | ExprKind::Path { .. }
            | ExprKind::Name(_)
            | ExprKind::Index { .. }
            | ExprKind::Call { .. }
            | ExprKind::Chain(_)
            | ExprKind::Try { .. }
    )
}

impl Builder<'_> {
    /// The value for this parameter.
    pub fn param_value(&mut self, value: &Expr, param: Option<&ParamInfo>) -> VarId {
        let hint = param.map(|param| param.ty).unwrap_or_default();
        self.lent_value(value, hint, param.is_some_and(ParamInfo::is_lent))
    }

    /// The value for a method that a dynamic file looks up at run time. If its parameter turns out
    /// to have `borrow`, the place is taken from the value that was copied here.
    pub fn looked_up_value(&mut self, value: &Expr, hint: Ty, name: &str) -> VarId {
        if !self.is_dynamic || !self.cx.lending.contains(name) || !has_place(value) {
            return self.value_as(value, hint);
        }
        let place = self.place_as(value, hint);
        self.emit(InstrKind::Copy(place), value.span)
    }

    /// The argument of an operator, of `[]` and of `[]=`. `op` is `None` for the last two.
    pub fn operand_value(
        &mut self,
        object: VarId,
        (op, name): (Option<BinaryOp>, &str),
        index: usize,
        (value, hint): (&Expr, Ty),
    ) -> VarId {
        if self.is_operand_lent(object, (op, name), index) {
            return self.lent_value(value, hint, true);
        }
        let name = match op {
            Some(op) if op.is_order() => "<=>",
            Some(op) => op.text(),
            None => name,
        };
        self.looked_up_value(value, hint, name)
    }

    /// The place of a struct if it is lent, and the value otherwise.
    pub fn lent_value(&mut self, value: &Expr, hint: Ty, is_lent: bool) -> VarId {
        if let Ty::Type(_) = hint {
            return self.type_argument(value);
        }
        if is_lent && has_place(value) {
            self.place_as(value, hint)
        } else {
            self.value_as(value, hint)
        }
    }
}
