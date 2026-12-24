//! Sizes of structs.

use std::collections::HashMap;

pub use dzyga_ir::changes::{
    Origins, calls, change, changing, class, has_self, inner, method, visit,
};
use dzyga_ir::{ClassId, Program, Ty};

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
        let inner = fields.iter().filter_map(|field| match field.ty {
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
            let (values, bytes, depth) = match field.ty {
                Ty::Struct(inner) => {
                    let inner = sizes[&inner];
                    (inner.values, inner.bytes, inner.depth)
                }
                // `Bool` takes less only next to another one, but a bit more is fine here.
                _ => (1, 8, 0),
            };
            size.values = size.values.saturating_add(values);
            size.bytes = size.bytes.saturating_add(bytes);
            size.depth = size.depth.max(depth + 1);
        }
        sizes.insert(id, size);
    }
}
