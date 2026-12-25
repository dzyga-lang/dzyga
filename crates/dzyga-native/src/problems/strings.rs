//! Strings, and methods of values that are not objects.

use dzyga_ir::{InstrKind, Ty};

use super::Around;
use crate::check::is_unknown;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    let ty = |id| around.ty(id);
    match kind {
        InstrKind::Copy(from) | InstrKind::Move(from) => {
            (ty(*from) == Ty::Text).then(|| "a string outside `puts` and `panic`".into())
        }
        InstrKind::Unary(_, value) => {
            (ty(*value) == Ty::Text).then(|| "an operation with a string".into())
        }
        InstrKind::Binary { left, right, .. } => {
            let sides = [ty(*left), ty(*right)];
            let is_text = sides.contains(&Ty::Text)
                && !sides
                    .iter()
                    .any(|ty| is_unknown(&around.program.types, *ty));
            is_text.then(|| "an operation with a string".into())
        }
        InstrKind::Method { receiver, name, .. }
        | InstrKind::Member {
            object: receiver,
            name,
            ..
        } => match ty(*receiver) {
            Ty::Text => Some(format!("method `{name}` of a string")),
            Ty::Int | Ty::Float | Ty::Bool if matches!(&**name, "to_s" | "hash") => {
                Some(format!("method `{name}`"))
            }
            Ty::Range if matches!(&**name, "size" | "sum" | "include?") => None,
            Ty::Enum(_) | Ty::Tuple(_) | Ty::Symbol | Ty::Range => {
                around.quiet(*receiver, &format!("method `{name}`"))
            }
            _ => None,
        },
        _ => None,
    }
}
