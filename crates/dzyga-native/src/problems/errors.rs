//! Errors and leaving the program.

use dzyga_ir::InstrKind;

use super::Around;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    match kind {
        InstrKind::Method {
            receiver,
            bang: true,
            name,
            ..
        } => around.quiet(*receiver, &format!("`{name}!`")),
        InstrKind::Raised(_) => Some("`raise`".into()),
        InstrKind::Exit(_) => Some("`exit`".into()),
        _ => None,
    }
}
