//! `requires`, `ensures` and `invariant`.

use dzyga_ir::{ContractKind, InstrKind, Ty};

use super::Around;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    match kind {
        InstrKind::Broken(ContractKind::Invariant) => Some("`invariant`".into()),
        InstrKind::Old(value) if around.ty(*value) == Ty::Text => {
            Some("a string outside `puts` and `panic`".into())
        }
        _ => None,
    }
}
