//! Errors and leaving the program.

use dzyga_ir::{Bang, InstrKind, Use};

use super::Around;
use crate::structs;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    match kind {
        // Without `raises` there is only a check for `nil` after the call.
        InstrKind::Method {
            bang: true, name, ..
        } => {
            let (_, class, found) = structs::method(around.program, around.function, kind)?;
            let Use::Method(method) = found else {
                return None;
            };
            let raises = matches!(class.methods[method].bang, Bang::Raises { .. });
            raises.then(|| format!("`{name}!`"))
        }
        InstrKind::Raised(_) => Some("`raise`".into()),
        InstrKind::Exit(_) => Some("`exit`".into()),
        _ => None,
    }
}
