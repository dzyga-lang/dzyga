//! `Hash`, `Set` and tuples.

use dzyga_ir::{InstrKind, Ty, VarId};

use super::Around;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    let what = match kind {
        InstrKind::NewHash(_) => "a hash",
        InstrKind::NewSet(_) | InstrKind::SetFrom(_) => "a set",
        InstrKind::Tuple(parts) => {
            let is_array = |part: &VarId| matches!(around.ty(*part), Ty::Array(_));
            parts
                .iter()
                .any(is_array)
                .then_some("an array in a tuple")?
        }
        InstrKind::Hash(value) => return around.quiet(*value, "method `hash`"),
        InstrKind::CheckTuple { value, .. } | InstrKind::CheckParts { value, .. }
            if matches!(around.ty(*value), Ty::Tuple(_) | Ty::Never) =>
        {
            return None;
        }
        InstrKind::CheckTuple { value, .. } | InstrKind::CheckParts { value, .. } => {
            return around.quiet(*value, "unpacking");
        }
        InstrKind::Rest { value, .. } => match around.ty(*value) {
            Ty::Tuple(_) => return around.quiet(*value, "unpacking with `*`"),
            // `CheckParts` has told about it.
            _ => return None,
        },
        _ => return None,
    };
    Some(what.into())
}
