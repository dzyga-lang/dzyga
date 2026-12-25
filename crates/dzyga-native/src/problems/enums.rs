//! `enum` and `case`.

use dzyga_ir::InstrKind;

use super::Around;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    match kind {
        InstrKind::Variant { .. } => Some("an `enum` value".into()),
        InstrKind::NoBranch { .. } => Some("branches with `in`".into()),
        // `nil` has told about a check for `nil`.
        InstrKind::IsLiteral { value, .. }
        | InstrKind::InRange { value, .. }
        | InstrKind::IsVariant { value, .. }
        | InstrKind::IsClass { value, .. } => around.quiet(*value, "`case`"),
        _ => None,
    }
}
