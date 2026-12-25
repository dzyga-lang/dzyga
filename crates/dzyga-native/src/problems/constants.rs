//! Constants.

use dzyga_ir::{ConstId, InstrKind, Program, Ty};

use super::Around;
use crate::check::is_unknown;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    let constants = &around.program.constants;
    let named = |id: ConstId| match id {
        Program::ARGS => "`ARGS`".to_string(),
        id if around.program.is_config(id) => format!("`config {}`", constants[id].name),
        id => format!("constant `{}`", constants[id].name),
    };
    match kind {
        // The file being run gives values to its own constants, and `SetConst` is checked there.
        InstrKind::Const(id) if constants[*id].is_shared => {
            Some(format!("shared table `{}`", constants[*id].name))
        }
        InstrKind::Const(id) => {
            let is_own = *id != Program::ARGS
                && constants[*id].func.is_none()
                && !around.program.is_config(*id);
            (!is_own).then(|| named(*id))
        }
        InstrKind::SetConst(id, _) => {
            let ty = constants[*id].ty;
            let is_kept = match ty {
                Ty::Text | Ty::Array(_) => false,
                Ty::Optional(_) => !is_unknown(&around.program.types, ty),
                _ => true,
            };
            (!is_kept).then(|| named(*id))
        }
        _ => None,
    }
}
