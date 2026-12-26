//! Objects of classes, `copies/objects.rs` of `dzyga-ir` has made ordinary code of them. Actors and decorators with fields.

use dzyga_ir::{InstrKind, Ty};
use dzyga_syntax::ast::ClassKind;

use super::Around;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    let classes = &around.program.classes;
    let is_object = |id: usize| {
        let class = &classes[id];
        class.kind == ClassKind::Class && !class.is_config && !class.group
    };
    match kind {
        // `structs` tells about structs.
        InstrKind::New(id) if classes[*id].is_struct() || is_object(*id) => None,
        InstrKind::Spawn { class, .. }
        | InstrKind::Single(class)
        | InstrKind::Pool(class)
        | InstrKind::StartPool(class) => Some(classes[*class].title()),
        InstrKind::New(id)
        | InstrKind::Build { class: id, .. }
        | InstrKind::Seed { class: id, .. } => {
            Some(format!("an object of `{}`", classes[*id].name))
        }
        InstrKind::SetField { class, .. } if classes[*class].is_struct() || is_object(*class) => {
            None
        }
        InstrKind::SetName { object, .. } if matches!(around.ty(*object), Ty::Struct(_)) => None,
        InstrKind::SetField { .. } | InstrKind::SetName { .. } => Some("changing a field".into()),
        InstrKind::Method {
            receiver: object,
            name,
            bang,
            ..
        } if let Ty::Class(id) = around.ty(*object) => match &**name {
            "to_s" => None,
            _ if *bang => Some(format!("`{name}!`")),
            _ => Some(format!("method `{name}` of {}", classes[id].title())),
        },
        InstrKind::Member { object, name, .. } if let Ty::Class(id) = around.ty(*object) => {
            (&**name != "to_s").then(|| format!("method `{name}` of {}", classes[id].title()))
        }
        InstrKind::HasSlot { .. } | InstrKind::Slot { .. } | InstrKind::SetSlot { .. } => {
            Some("a field of a decorator".into())
        }
        InstrKind::Recall(_) | InstrKind::Remember { .. } => Some("`@memoized`".into()),
        _ => None,
    }
}
