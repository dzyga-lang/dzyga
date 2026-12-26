//! `enum` and `case`.

use dzyga_ir::InstrKind;
use dzyga_syntax::ast::ClassKind;

use super::Around;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    let program = around.program;
    match kind {
        InstrKind::IsClass { class, .. }
            if !matches!(
                program.classes[*class].kind,
                ClassKind::Struct | ClassKind::Class
            ) =>
        {
            let name = &program.classes[*class].name;
            Some(format!("a branch with `{name}`"))
        }
        _ => None,
    }
}
