//! Structs. `check_values` looks at the types of their fields.

use dzyga_ir::{Class, InstrKind, Ty, Use};

use super::Around;
use crate::structs;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    let Around { program, function } = around;
    match kind {
        InstrKind::Method { name, .. } | InstrKind::Member { name, .. } => {
            let (_, class, found) = structs::method(program, function, kind)?;
            let common = match found {
                Use::Common => true,
                Use::Method(_) => &**name == "hash",
                Use::Field(_) | Use::With => false,
            };
            (common && &**name != "to_s").then(|| format!("method `{name}` of {}", class.title()))
        }
        InstrKind::New(id) if program.types.params_of(Ty::Struct(*id)).is_some() => {
            let name = &program.classes[*id].name;
            Some(format!("an object of `{name}` with types in parentheses"))
        }
        InstrKind::New(id) if program.classes[*id].is_struct() => {
            let class = &program.classes[*id];
            let mut setters = class.methods.iter();
            let setter = setters.find(|method| {
                method.name.ends_with('=') && {
                    let field = method.name.strip_suffix('=').unwrap_or_default();
                    class.field(field).is_some()
                }
            });
            setter.map(|setter| own_setter(class, &setter.name))
        }
        InstrKind::SetName { object, name, .. } => {
            let (id, class) = structs::class(program, around.ty(*object))?;
            let from = function.sees(&program.classes, id, name);
            match Class::find_write(&program.classes, id, name, from) {
                Ok(Use::Method(_)) => Some(own_setter(class, &format!("{name}="))),
                _ => None,
            }
        }
        _ => None,
    }
}

/// `name` is the name of the setter: `x=`.
fn own_setter(class: &Class, name: &str) -> String {
    format!("own setter `{name}` of {}", class.title())
}
