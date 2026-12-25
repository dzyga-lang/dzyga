//! `nil` and values that can be `nil`.

use dzyga_ir::{InstrKind, Ty};

use super::Around;
use crate::check::is_unknown;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    let ty = |id| around.ty(id);
    let is_nil = match kind {
        InstrKind::Text(value) => ty(*value) == Ty::Nil,
        InstrKind::Binary { left, right, .. } => {
            let sides = [ty(*left), ty(*right)];
            sides.contains(&Ty::Nil) && !sides.into_iter().any(is_unknown)
        }
        InstrKind::Method { receiver, .. } => ty(*receiver) == Ty::Nil,
        InstrKind::Member { object, .. } => ty(*object) == Ty::Nil,
        InstrKind::SetConst(id, _) => around.program.constants[*id].ty == Ty::Nil,
        InstrKind::NotNil { value, .. } => return around.quiet(*value, "`!` after a call"),
        InstrKind::IsLiteral { value, literal } if ty(*literal) == Ty::Nil => {
            return around.quiet(*value, "a check for `nil`");
        }
        _ => false,
    };
    is_nil.then(|| "`nil`".into())
}
