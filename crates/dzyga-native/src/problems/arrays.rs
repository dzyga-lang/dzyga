//! Arrays. `arrays::check` looks at the types of the elements.

use dzyga_ir::{InstrKind, SpreadCall, Ty};

use super::Around;

pub fn problem(around: Around, kind: &InstrKind) -> Option<String> {
    let ty = |id| around.ty(id);
    match kind {
        InstrKind::Method { receiver, name, .. }
        | InstrKind::Member {
            object: receiver,
            name,
            ..
        } => {
            let known = matches!(
                &**name,
                "size" | "empty?" | "to_s" | "join" | "first" | "last" | "last!"
            );
            let is_array = matches!(ty(*receiver), Ty::Array(_));
            (is_array && !known).then(|| format!("method `{name}` of an array"))
        }
        InstrKind::Call { func, .. } => {
            let first = around.program.functions[*func].vars.first()?;
            let is_self = first.name.as_deref() == Some("self");
            (is_self && matches!(first.ty, Ty::Array(_)))
                .then(|| "a method from `extend Array`".into())
        }
        InstrKind::Sum(_) => Some("method `sum` of an array".into()),
        InstrKind::Spread(spread) => match &spread.call {
            // All arguments go to one array.
            SpreadCall::Array => {
                let args = spread.args.iter().enumerate();
                let types = args.map(|(i, arg)| match ty(*arg) {
                    Ty::Array(id) if spread.splats.contains(&i) => around.program.types.item(id),
                    ty => ty,
                });
                let mut types: Vec<Ty> = types.filter(|ty| *ty != Ty::Never).collect();
                types.dedup();
                (types.len() > 1).then(|| "arguments of different types with `*`".into())
            }
            _ => Some("a call with `*`".into()),
        },
        InstrKind::Splat(value) | InstrKind::Elements(value) => match ty(*value) {
            Ty::Array(_) | Ty::Range | Ty::Tuple(_) | Ty::Never => None,
            _ => around.quiet(*value, "`*` before a value"),
        },
        InstrKind::Walk { items, pair } => match (ty(*items), pair) {
            (Ty::Array(_) | Ty::Range, None) | (Ty::Never, _) => None,
            (Ty::Array(_), Some(_)) => Some("two names in `for` over an array".into()),
            _ => around.quiet(*items, "`for` over this value"),
        },
        InstrKind::Index { target, .. } if ty(*target) == Ty::Text => None,
        InstrKind::Index { target, .. } | InstrKind::SetIndex { target, .. } => match ty(*target) {
            Ty::Struct(_) | Ty::Array(_) => None,
            _ => around.quiet(*target, "`[ ]` here"),
        },
        _ => None,
    }
}
