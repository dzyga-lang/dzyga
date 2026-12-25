//! `enum` and `case`.

use dzyga_ir::InstrKind;

use super::Around;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    let program = around.program;
    match kind {
        InstrKind::IsClass { class, .. } if !program.classes[*class].is_struct() => {
            let name = &program.classes[*class].name;
            Some(format!("a branch with `{name}`"))
        }
        _ => None,
    }
}
