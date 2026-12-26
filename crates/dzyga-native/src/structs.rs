//! Sizes of structs and of other values that consist of parts.

use std::collections::HashMap;

pub use dzyga_ir::changes::{
    Origins, calls, changing, class, equalities, has_self, inner, method, parts, shown, texts,
    visit, visit_value,
};
use dzyga_ir::{EnumId, Function, InstrKind, Program, Ty, VarId};

/// How much place a value takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    /// How many numbers and `Bool`s are in it, together with the nested ones.
    pub values: u64,
    pub bytes: u64,
    /// How many structs, variants and tuples are nested, together with this one.
    pub depth: usize,
}

impl Size {
    /// So many numbers.
    fn numbers(values: u64) -> Self {
        Self {
            values,
            // `Bool` takes less only next to another one, but a bit more is fine here.
            bytes: 8 * values,
            depth: 0,
        }
    }

    fn add(&mut self, part: Size) {
        self.values = self.values.saturating_add(part.values);
        self.bytes = self.bytes.saturating_add(part.bytes);
    }
}

pub type Sizes = HashMap<Ty, Size>;

/// Whether the size is counted from the parts.
fn has_parts(ty: Ty) -> bool {
    matches!(ty, Ty::Struct(_) | Ty::Enum(_) | Ty::Tuple(_))
}

/// The size of this value and of everything in it, `sizes` remembers them. The nesting can be as
/// deep as the file is long, so there is no recursion.
pub fn size_of(program: &Program, ty: Ty, sizes: &mut Sizes) -> Size {
    let types = &program.types;
    let mut path = vec![types.without_nil(ty)];
    while let Some(ty) = path.last().copied() {
        if !has_parts(ty) || sizes.contains_key(&ty) {
            path.pop();
            continue;
        }
        let (inner, boxes) = inline_parts(program, ty);
        let before = path.len();
        let next = inner.iter().map(|part| types.without_nil(*part));
        path.extend(next.filter(|part| has_parts(*part) && !sizes.contains_key(part)));
        if path.len() > before {
            continue;
        }
        path.pop();
        // The number of the variant.
        let mut size = Size::numbers(boxes + u64::from(matches!(ty, Ty::Enum(_))));
        for part in inner {
            let part = known_size(program, part, sizes);
            size.add(part);
            size.depth = size.depth.max(part.depth);
        }
        size.depth += 1;
        sizes.insert(ty, size);
    }
    known_size(program, ty, sizes)
}

/// What lies right in the value, and how many variants keep their data in the heap.
fn inline_parts(program: &Program, ty: Ty) -> (Vec<Ty>, u64) {
    let Ty::Enum(id) = ty else {
        return (parts(program, ty), 0);
    };
    let (mut inner, mut boxes) = (Vec::new(), 0);
    for (n, variant) in program.enums[id].variants.iter().enumerate() {
        match is_boxed(program, id, n) {
            true => boxes += 1,
            false => inner.extend(&variant.types),
        }
    }
    (inner, boxes)
}

/// Whether the data of this variant lies in the heap: another value of the same `enum` can lie
/// right in it, so there would be no end to the size.
pub fn is_boxed(program: &Program, id: EnumId, variant: usize) -> bool {
    let mut found = false;
    for ty in &program.enums[id].variants[variant].types {
        visit_value(program, *ty, |inner| {
            found |= inner == Ty::Enum(id);
            !found
        });
    }
    found
}

fn known_size(program: &Program, ty: Ty, sizes: &Sizes) -> Size {
    let mut size = match program.types.without_nil(ty) {
        ty if has_parts(ty) => sizes[&ty],
        // The bounds and which of them there are.
        Ty::Range => Size::numbers(3),
        Ty::Never => Size::numbers(0),
        _ => Size::numbers(1),
    };
    if let Ty::Optional(_) = ty {
        // Whether there is a value.
        size.add(Size::numbers(1));
    }
    size
}

/// The object of a class whose field this writes, and the type of the field. `None` for an object
/// that nobody else has seen yet.
pub fn object_change(
    program: &Program,
    function: &Function,
    kind: &InstrKind,
) -> Option<(VarId, Ty)> {
    let InstrKind::SetField {
        object,
        class,
        field,
        ..
    } = kind
    else {
        return None;
    };
    if program.classes[*class].is_struct() || is_new(function, *object) {
        return None;
    }
    Some((*object, program.classes[*class].fields[*field].ty))
}

/// Whether the variable has a value that is being made right here.
pub fn is_new(function: &Function, id: VarId) -> bool {
    let mut instrs = function.blocks.iter().flat_map(|block| &block.instrs);
    instrs.any(|instr| instr.target == id && matches!(instr.kind, InstrKind::New(_)))
}

/// Whether such a value leads to more and more new types: `node(kids : Array(Tree(Pair(T))))`.
pub fn is_endless(program: &Program, ty: Ty) -> bool {
    let mut count = 0;
    visit(program, ty, |inner| {
        count += usize::from(program.types.args(inner).is_some());
        true
    });
    count + 1 >= dzyga_ir::changes::MAX_SEEN
}
