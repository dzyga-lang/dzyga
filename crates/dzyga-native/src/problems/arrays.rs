//! Arrays. `arrays::check` looks at their owners and at the types of the elements.

use dzyga_ir::{InstrKind, SpreadCall, Ty};

use super::Around;
use super::structs::own_to_s;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    let ty = |id| around.ty(id);
    match kind {
        InstrKind::Text(value) => {
            let Ty::Array(id) = ty(*value) else {
                return None;
            };
            let types = &around.program.types;
            match types.without_nil(types.item(id)) {
                Ty::Struct(id) => own_to_s(around.program, id),
                _ => None,
            }
        }
        InstrKind::Binary { left, right, .. } => match (ty(*left), ty(*right)) {
            (Ty::Array(_), Ty::Array(_)) => Some("comparing arrays".into()),
            _ => None,
        },
        InstrKind::Method { receiver, name, .. }
        | InstrKind::Member {
            object: receiver,
            name,
            ..
        } => {
            let known = matches!(&**name, "size" | "empty?");
            let is_array = matches!(ty(*receiver), Ty::Array(_));
            (is_array && !known).then(|| format!("method `{name}` of an array"))
        }
        InstrKind::Call { func, .. } => {
            let first = around.program.functions[*func].vars.first()?;
            let is_self = first.name.as_deref() == Some("self");
            (is_self && matches!(first.ty, Ty::Array(_)))
                .then(|| "a method from `extend Array`".into())
        }
        InstrKind::Join(_) => Some("`*` in an array".into()),
        InstrKind::Sum(_) => Some("method `sum` of an array".into()),
        InstrKind::Spread(spread) => match &spread.call {
            SpreadCall::Array => Some("an array".into()),
            _ => Some("a call with `*`".into()),
        },
        InstrKind::Splat(value) | InstrKind::Elements(value) => {
            around.quiet(*value, "`*` before a value")
        }
        InstrKind::Walk { items, pair } => match (ty(*items), pair) {
            (Ty::Array(_), None) => None,
            (Ty::Array(_), Some(_)) => Some("two names in `for` over an array".into()),
            _ => around.quiet(*items, "`for` over this value"),
        },
        InstrKind::Index { target, .. } | InstrKind::SetIndex { target, .. } => match ty(*target) {
            Ty::Struct(_) | Ty::Array(_) => None,
            _ => around.quiet(*target, "`[ ]` here"),
        },
        _ => None,
    }
}
