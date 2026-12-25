//! `requires`, `ensures` and `invariant`.

use dzyga_ir::{ContractKind, InstrKind};

use super::Around;

pub fn problem(_: Around, kind: &InstrKind) -> Option<String> {
    match kind {
        InstrKind::Broken(ContractKind::Invariant) => Some("`invariant`".into()),
        _ => None,
    }
}
