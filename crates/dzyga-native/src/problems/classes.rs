//! Objects of classes, actors and decorators with fields.

use dzyga_ir::{InstrKind, Ty};

use super::Around;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    let classes = &around.program.classes;
    match kind {
        // `structs` tells about structs.
        InstrKind::New(id) if classes[*id].is_struct() => None,
        InstrKind::Spawn { class, .. }
        | InstrKind::Single(class)
        | InstrKind::Pool(class)
        | InstrKind::StartPool(class) => Some(classes[*class].title()),
        InstrKind::New(id)
        | InstrKind::Build { class: id, .. }
        | InstrKind::Seed { class: id, .. } => {
            Some(format!("an object of `{}`", classes[*id].name))
        }
        InstrKind::SetField { class, .. } if classes[*class].is_struct() => None,
        InstrKind::SetName { object, .. } if matches!(around.ty(*object), Ty::Struct(_)) => None,
        InstrKind::SetField { .. } | InstrKind::SetName { .. } => Some("changing a field".into()),
        InstrKind::HasSlot { .. } | InstrKind::Slot { .. } | InstrKind::SetSlot { .. } => {
            Some("a field of a decorator".into())
        }
        InstrKind::Recall(_) | InstrKind::Remember { .. } => Some("`@memoized`".into()),
        _ => None,
    }
}
