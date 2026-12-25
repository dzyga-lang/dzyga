//! `nil`. Where a `T?` with another `T` is written, its type tells about it.

use dzyga_ir::{InstrKind, Ty};

use super::Around;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    let object = match kind {
        InstrKind::Method { receiver, .. } => receiver,
        InstrKind::Member { object, .. } => object,
        _ => return None,
    };
    (around.ty(*object) == Ty::Nil).then(|| "a method of `nil`".into())
}
