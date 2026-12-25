//! Blocks and lambdas.

use dzyga_ir::{InstrKind, Program};

use super::Around;

pub fn problem(_: Around, kind: &InstrKind) -> Option<String> {
    let what = match kind {
        InstrKind::Call { func, block, .. } if block.is_some() || Program::is_builtin(*func) => {
            "a call with a block"
        }
        InstrKind::Method { block: Some(_), .. } => "a call with a block",
        InstrKind::Lambda { .. } => "a lambda",
        InstrKind::NewCell(_) => "a variable that a lambda uses",
        InstrKind::CallBlock { .. } => "a block",
        _ => return None,
    };
    Some(what.into())
}
