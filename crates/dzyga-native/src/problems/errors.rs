//! Errors and leaving the program.

use dzyga_ir::InstrKind;

use super::Around;

pub fn problem(_: Around, kind: &InstrKind) -> Option<String> {
    match kind {
        InstrKind::Raised(_) => Some("`raise`".into()),
        InstrKind::Exit(_) => Some("`exit`".into()),
        _ => None,
    }
}
