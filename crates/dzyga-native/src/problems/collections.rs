//! `Hash`, `Set` and tuples.

use dzyga_ir::{InstrKind, Ty};

use super::Around;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    let what = match kind {
        InstrKind::NewHash(_) => "a hash",
        InstrKind::NewSet(_) | InstrKind::SetFrom(_) => "a set",
        InstrKind::Hash(value) if let Ty::Class(id) = around.ty(*value) => {
            let title = around.program.classes[id].title();
            return Some(format!("method `hash` of {title}"));
        }
        InstrKind::Hash(value) => return around.quiet(*value, "method `hash`"),
        InstrKind::CheckTuple { value, .. }
            if matches!(around.ty(*value), Ty::Tuple(_) | Ty::Never) =>
        {
            return None;
        }
        InstrKind::CheckParts { value, .. }
            if matches!(around.ty(*value), Ty::Tuple(_) | Ty::Array(_) | Ty::Never) =>
        {
            return None;
        }
        InstrKind::CheckTuple { value, .. } | InstrKind::CheckParts { value, .. } => {
            return around.quiet(*value, "unpacking");
        }
        _ => return None,
    };
    Some(what.into())
}
