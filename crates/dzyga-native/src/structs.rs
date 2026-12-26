//! Sizes of structs and of other values that consist of parts.

use std::collections::{HashMap, HashSet};

pub use dzyga_ir::changes::{
    Origins, calls, changing, class, equalities, has_self, inner, method, parts, shown, texts,
    visit, visit_value,
};
use dzyga_ir::{Function, InstrKind, Program, Ty, VarId};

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
/// deep as the file is long, so there is no recursion. `holds_itself` must be false for the type.
pub fn size_of(program: &Program, ty: Ty, sizes: &mut Sizes) -> Size {
    let types = &program.types;
    let mut path = vec![types.without_nil(ty)];
    while let Some(ty) = path.last().copied() {
        let inner = if has_parts(ty) && !sizes.contains_key(&ty) {
            parts(program, ty)
        } else {
            path.pop();
            continue;
        };
        let before = path.len();
        let next = inner.iter().map(|part| types.without_nil(*part));
        path.extend(next.filter(|part| has_parts(*part) && !sizes.contains_key(part)));
        if path.len() > before {
            continue;
        }
        path.pop();
        // The number of the variant.
        let mut size = Size::numbers(u64::from(matches!(ty, Ty::Enum(_))));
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

/// Whether a value of type `ty` can lie inside a value of type `part`, so that there is no end to
/// it.
pub fn holds_itself(program: &Program, ty: Ty, part: Ty) -> bool {
    let types = &program.types;
    let mut found = false;
    let mut seen = HashSet::new();
    visit_value(program, part, |inner| {
        found |= inner == ty;
        if types.args(inner).is_some() {
            seen.insert(inner);
        }
        !found
    });
    // It grows without an end: `node(next : Tree(Pair(T)))`.
    found || seen.len() + 1 >= dzyga_ir::changes::MAX_SEEN
}
