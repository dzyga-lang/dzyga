//! `enum` and `case`.

use dzyga_ir::{InstrKind, Ty};

use super::Around;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    let program = around.program;
    match kind {
        InstrKind::IsLiteral { value, literal } if around.ty(*literal) == Ty::Text => {
            around.quiet(*value, "a string in a branch")
        }
        InstrKind::IsClass { class, .. } if !program.classes[*class].is_struct() => {
            let name = &program.classes[*class].name;
            Some(format!("a branch with `{name}`"))
        }
        _ => None,
    }
}
