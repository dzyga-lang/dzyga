//! `Hash`, `Set`, tuples and ranges.

use dzyga_ir::InstrKind;

use super::Around;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    let what = match kind {
        InstrKind::Range { .. } => "a range outside `for`",
        InstrKind::NewHash(_) => "a hash",
        InstrKind::NewSet(_) | InstrKind::SetFrom(_) => "a set",
        InstrKind::Tuple(_) => "a tuple",
        InstrKind::Hash(value) => return around.quiet(*value, "method `hash`"),
        InstrKind::CheckTuple { value, .. } | InstrKind::CheckParts { value, .. } => {
            return around.quiet(*value, "unpacking");
        }
        _ => return None,
    };
    Some(what.into())
}
