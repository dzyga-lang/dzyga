//! What only tests and the author of the program use.

use dzyga_ir::InstrKind;

use super::Around;

pub fn problem(_: Around, kind: &InstrKind) -> Option<String> {
    let what = match kind {
        InstrKind::Sequence(_) => "`sequence`",
        InstrKind::Stub { .. } => "`stub`",
        InstrKind::RunExample(_) => "`example.run`",
        InstrKind::Assert { .. } => "`assert`",
        InstrKind::Debugger { .. } => "`debugger`",
        InstrKind::Dbg { .. } => "`dbg`",
        _ => return None,
    };
    Some(what.into())
}
