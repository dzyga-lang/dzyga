//! Sizes of structs.

use std::collections::HashMap;

pub use dzyga_ir::changes::{Origins, calls, changing, class, has_self, inner, method, visit};
use dzyga_ir::{ClassId, Program, Ty, Types};

/// How much place a struct takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    /// How many numbers and `Bool`s are in it, together with the nested ones.
    pub values: u64,
    pub bytes: u64,
    /// How many structs are nested, together with this one.
    pub depth: usize,
}

/// Sizes of this struct and of everything in it. The nesting can be as deep as the file is long, so
/// there is no recursion.
pub fn measure(program: &Program, id: ClassId, sizes: &mut HashMap<ClassId, Size>) {
    let mut path = vec![id];
    while let Some(id) = path.last().copied() {
        let fields = &program.classes[id].fields;
        let types = &program.types;
        let inner = fields.iter();
        let inner = inner.filter_map(|field| match types.without_nil(field.ty) {
            Ty::Struct(inner) => Some(inner),
            _ => None,
        });
        let before = path.len();
        path.extend(inner.filter(|inner| !sizes.contains_key(inner)));
        if path.len() > before {
            continue;
        }
        path.pop();
        let mut size = Size {
            values: 0,
            bytes: 0,
            depth: 1,
        };
        for field in fields {
            let inner = size_of(&program.types, field.ty, |id| sizes[&id]);
            size.values = size.values.saturating_add(inner.values);
            size.bytes = size.bytes.saturating_add(inner.bytes);
            size.depth = size.depth.max(inner.depth + 1);
        }
        sizes.insert(id, size);
    }
}

/// The size of a value of this type, `size` knows it for structs.
pub fn size_of(types: &Types, ty: Ty, size: impl FnOnce(ClassId) -> Size) -> Size {
    let mut found = match types.without_nil(ty) {
        Ty::Struct(id) => size(id),
        // `Bool` takes less only next to another one, but a bit more is fine here.
        _ => Size {
            values: 1,
            bytes: 8,
            depth: 0,
        },
    };
    if let Ty::Optional(_) = ty {
        // Whether there is a value.
        found.values = found.values.saturating_add(1);
        found.bytes = found.bytes.saturating_add(8);
    }
    found
}
