//! `nil`. Where a `T?` with another `T` is written, its type tells about it.

use dzyga_ir::{InstrKind, Ty};

use super::Around;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    let (object, name) = match kind {
        InstrKind::Method { receiver, name, .. } => (receiver, name),
        InstrKind::Member { object, name, .. } => (object, name),
        _ => return None,
    };
    (around.ty(*object) == Ty::Nil && &**name != "to_s").then(|| "a method of `nil`".into())
}
