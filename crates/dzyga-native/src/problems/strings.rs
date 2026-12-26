//! Methods of values that are not objects.

use dzyga_ir::{InstrKind, Ty};

use super::Around;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    let (InstrKind::Method { receiver, name, .. }
    | InstrKind::Member {
        object: receiver,
        name,
        ..
    }) = kind
    else {
        return None;
    };
    let name = &**name;
    let what = format!("method `{name}`");
    match around.ty(*receiver) {
        _ if name == "to_s" => None,
        Ty::Text | Ty::Int | Ty::Float | Ty::Bool => (name == "hash").then_some(what),
        Ty::Range if matches!(name, "size" | "sum" | "include?") => None,
        Ty::Enum(_) | Ty::Tuple(_) | Ty::Symbol | Ty::Range => around.quiet(*receiver, &what),
        _ => None,
    }
}
