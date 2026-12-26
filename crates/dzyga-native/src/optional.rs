//! `T?`: which variables can hold `nil`, and structs in such places.
//!
//! The type of a variable in the IR is the one after the check: in `find(1)?.x` the result of
//! `find(1)` is already `Point`, although the check itself still sees `nil` there.

use std::collections::{HashMap, HashSet};

use dzyga_ir::changes::{calls_on, field_change};
use dzyga_ir::{BinaryOp, own_operator};
use dzyga_ir::{BlockId, ClassId, End, FuncId, Function, InstrKind, Program, Ty, Use, VarId};
use dzyga_syntax::Error;

use crate::arrays::{borrowed, on_stack};
use crate::check::unsupported;
use crate::structs::{
    calls, has_self, inner, is_new, method, object_change, parts, visit_value,
};

/// What lies in each variable: `T?` also where the IR says `T`, if `nil` gets there.
pub fn stored(program: &Program, function: &Function) -> Vec<Ty> {
    let mut stored: Vec<Ty> = function.vars.iter().map(|var| var.ty).collect();
    let instrs = || function.blocks.iter().flat_map(|block| &block.instrs);
    loop {
        let mut changed = false;
        for instr in instrs() {
            let target = instr.target;
            // The type of a variable of the program is its own type.
            let never = stored[target] == Ty::Never;
            if function.vars[target].name.is_some()
                || !never && !program.types.is_plain(stored[target])
            {
                continue;
            }
            let given = given(program, function, &instr.kind, &stored);
            // After `in nil` nothing is left of `nil` for the type, but it lies there.
            if never && given == Some(Ty::Nil) {
                stored[target] = Ty::Nil;
                changed = true;
            } else if !never && matches!(given, Some(Ty::Nil | Ty::Optional(_))) {
                stored[target] = program.types.optional(stored[target]);
                changed = true;
            }
        }
        if !changed {
            return stored;
        }
    }
}

/// The type of the data with this number in a variant.
pub fn data(program: &Program, ty: Ty, name: &str, index: usize) -> Option<Ty> {
    let Ty::Enum(id) = program.types.without_nil(ty) else {
        return None;
    };
    let about = &program.enums[id];
    let variant = about.variant(name).ok()?;
    about.variants[variant].types.get(index).copied()
}

/// The type of a part of a tuple.
fn part(program: &Program, ty: Ty, index: usize, from_end: bool) -> Option<Ty> {
    let Ty::Tuple(id) = program.types.without_nil(ty) else {
        return None;
    };
    let parts = program.types.parts(id);
    let index = part_number(parts.len(), index, from_end)?;
    parts.get(index).copied()
}

/// The number of a part from the start.
pub fn part_number(count: usize, index: usize, from_end: bool) -> Option<usize> {
    if from_end {
        count.checked_sub(index + 1)
    } else {
        Some(index)
    }
}

/// The type of what the instruction gives, if it can be `T?`.
fn given(program: &Program, function: &Function, kind: &InstrKind, stored: &[Ty]) -> Option<Ty> {
    let ty = |id: &VarId| function.vars[*id].ty;
    let operator = |ty: Ty, name: &str| match ty {
        Ty::Array(id) => Some(program.types.item(id)),
        Ty::Struct(id) => Some(program.classes[id].method(name)?.result),
        _ => None,
    };
    match inner(kind) {
        InstrKind::Nil => Some(Ty::Nil),
        InstrKind::Copy(from)
        | InstrKind::Move(from)
        | InstrKind::Ready(from)
        | InstrKind::Old(from)
        | InstrKind::SetConst(_, from) => Some(stored[*from]),
        InstrKind::Call { func, .. } => Some(program.functions[*func].result),
        InstrKind::Const(id) => Some(program.constants[*id].ty),
        InstrKind::Field { class, field, .. } => Some(program.classes[*class].fields[*field].ty),
        InstrKind::Index { target, .. } => operator(ty(target), "[]"),
        InstrKind::Item { items, .. } => operator(ty(items), ""),
        InstrKind::Data { value, name, index } => data(program, stored[*value], name, *index),
        InstrKind::Part {
            value,
            index,
            from_end,
        } => part(program, stored[*value], *index, *from_end),
        InstrKind::Binary { op, left, .. } => {
            let Ty::Struct(id) = ty(left) else {
                return None;
            };
            // Comparisons give `Bool`, whatever the operator returns.
            if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) || op.is_order() {
                return None;
            }
            own_operator(&program.classes[id], *op).map(|method| method.result)
        }
        InstrKind::Method { receiver, name, .. }
        | InstrKind::Member {
            object: receiver,
            name,
            ..
        } if ty(receiver) == Ty::Text => match &**name {
            "to_i" | "index" => Some(program.types.optional(Ty::Int)),
            "to_f" => Some(program.types.optional(Ty::Float)),
            _ => None,
        },
        // The only methods of an array here that give its element.
        InstrKind::Method { receiver, name, .. }
        | InstrKind::Member {
            object: receiver,
            name,
            ..
        } if let Ty::Array(id) = ty(receiver)
            && matches!(&**name, "first" | "last") =>
        {
            Some(program.types.optional(program.types.item(id)))
        }
        kind @ (InstrKind::Method { .. } | InstrKind::Member { .. }) => {
            let (_, class, found) = method(program, function, kind)?;
            match found {
                Use::Method(id) => Some(class.methods[id].result),
                Use::Field(id) => Some(class.fields[id].ty),
                Use::With | Use::Common => None,
            }
        }
        _ => None,
    }
}

/// For each function: structs for which it, or a function it calls, can write `nil` or another
/// value into a place of type `T?`.
pub type Clearing = HashMap<FuncId, HashSet<ClassId>>;

/// Structs in places of type `T?` that the machine code would see in another way than `run`.
///
/// If a place gets `nil` and then a new struct, `run` goes on with the old one, and here the new one
/// lies where the old one was. `(a?.b)` is a copy here, and in `run` it is a place.
pub fn check(
    program: &Program,
    id: FuncId,
    changing: &HashSet<FuncId>,
    clearing: &mut Option<Clearing>,
    errors: &mut Vec<Error>,
) {
    let function = &program.functions[id];
    let mut places = None;
    for (block, code) in function.blocks.iter().enumerate() {
        for (i, instr) in code.instrs.iter().enumerate() {
            let changed = field_change(program, function, &instr.kind);
            let called = calls_on(program, function, &instr.kind);
            // Nothing happens between reading the struct and a call that only reads it.
            let mut only_reads = changed.is_none() && !has_args(&instr.kind);
            let object = match (changed, called) {
                (Some((object, ..)), _) => object,
                (_, Some((object, funcs, _))) => {
                    only_reads &= !funcs.iter().any(|func| changing.contains(func));
                    object
                }
                _ => continue,
            };
            let places = places.get_or_insert_with(|| Places::new(program, id));
            let Some(path) = places.path(object) else {
                if only_reads {
                    continue;
                }
                let what = "a call after `(a?.b)`, write it without parentheses: `a?.b?.call`";
                errors.push(unsupported(instr.span, what));
                continue;
            };
            for (place, class) in path {
                let clearing = clearing.get_or_insert_with(|| find_clearing(program));
                if places.is_cleared((block, i), place, class, clearing) {
                    let name = &program.classes[class].name;
                    let what = format!(
                        "a new value in the place of this `{name}?` before the call gets its \
                         arguments"
                    );
                    errors.push(unsupported(instr.span, &what));
                    break;
                }
            }
        }
    }
}

fn has_args(kind: &InstrKind) -> bool {
    match kind {
        InstrKind::Method { args, .. } => !args.is_empty(),
        InstrKind::Member { .. } => false,
        _ => true,
    }
}

/// Whose the struct or the array of a variable is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Root {
    /// Only this function sees it.
    Own,
    /// `self` or a part of it.
    Itself,
    Shared,
}

pub struct Places<'a> {
    program: &'a Program,
    function: &'a Function,
    stored: Vec<Ty>,
    /// Instructions that write each unnamed variable.
    made: HashMap<VarId, Vec<&'a InstrKind>>,
    before: Vec<Vec<BlockId>>,
    /// Arrays that lie on the stack of this function, and those that it got with `borrow`.
    own: HashSet<VarId>,
    borrowed: HashSet<VarId>,
}

impl<'a> Places<'a> {
    pub fn new(program: &'a Program, id: FuncId) -> Self {
        let function = &program.functions[id];
        let mut made: HashMap<VarId, Vec<&InstrKind>> = HashMap::new();
        for instr in function.blocks.iter().flat_map(|block| &block.instrs) {
            if function.vars[instr.target].name.is_none() {
                made.entry(instr.target).or_default().push(&instr.kind);
            }
        }
        Self {
            program,
            function,
            stored: stored(program, function),
            made,
            before: blocks_before(function),
            own: on_stack(program, id),
            borrowed: borrowed(program, id),
        }
    }

    /// Whether the variable is a way to a struct that lies somewhere else.
    fn is_place(&self, id: VarId) -> bool {
        let ty = self.program.types.without_nil(self.function.vars[id].ty);
        let mut made = self.made.get(&id).into_iter().flatten();
        matches!(ty, Ty::Struct(_))
            && made.any(|kind| match kind {
                InstrKind::Place(_) => true,
                InstrKind::Member { .. } => {
                    let found = method(self.program, self.function, kind);
                    matches!(found, Some((_, _, Use::Field(_))))
                }
                _ => false,
            })
    }

    /// Whether a change of this struct or array stays inside the function.
    fn is_local(&self, id: VarId) -> bool {
        self.root(id) == Root::Own
    }

    pub fn root(&self, mut id: VarId) -> Root {
        loop {
            // Others can have the same object.
            if let Ty::Class(_) = self.function.vars[id].ty {
                return Root::Shared;
            }
            if let Ty::Array(_) = self.function.vars[id].ty {
                return match self.own.contains(&id) && !self.borrowed.contains(&id) {
                    true => Root::Own,
                    false => Root::Shared,
                };
            }
            if id == 0 && has_self(self.function) {
                return Root::Itself;
            }
            if id < self.function.params {
                return match self.function.vars[id].ty {
                    Ty::Struct(_) => Root::Own,
                    _ => Root::Shared,
                };
            }
            if self.function.vars[id].name.is_some() {
                return Root::Own;
            }
            let Some([kind]) = self.made.get(&id).map(Vec::as_slice) else {
                return Root::Shared;
            };
            id = match inner(kind) {
                InstrKind::Copy(from) | InstrKind::Move(from) => *from,
                InstrKind::Field { object, .. } | InstrKind::Member { object, .. } => *object,
                InstrKind::Index { target, .. } => *target,
                InstrKind::New(_) => return Root::Own,
                _ => return Root::Shared,
            };
        }
    }

    /// Places of type `T?` on the way to this struct. `None` if the way goes through `(a?.b)`.
    fn path(&self, mut id: VarId) -> Option<Vec<(VarId, ClassId)>> {
        let mut found = Vec::new();
        loop {
            let made = self.made.get(&id).map_or(&[][..], Vec::as_slice);
            let moved = made.iter().any(|kind| match kind {
                InstrKind::Move(from) => self.is_place(*from),
                _ => false,
            });
            if moved {
                return None;
            }
            if !self.is_place(id) {
                return Some(found);
            }
            if let Ty::Optional(ty) = self.stored[id]
                && let Ty::Struct(class) = self.program.types.item(ty)
            {
                found.push((id, class));
            }
            id = match made {
                [kind] => match inner(kind) {
                    InstrKind::Field { object, .. } | InstrKind::Member { object, .. } => *object,
                    _ => return Some(found),
                },
                _ => return Some(found),
            };
        }
    }

    /// Whether something can write another value for a struct `class` after `id` was read and before
    /// the instruction at `end`.
    fn is_cleared(
        &self,
        end: (BlockId, usize),
        id: VarId,
        class: ClassId,
        clearing: &Clearing,
    ) -> bool {
        let mut seen = HashSet::new();
        let mut queue = vec![end];
        while let Some((block, end)) = queue.pop() {
            let mut found = false;
            for instr in self.function.blocks[block].instrs[..end].iter().rev() {
                if instr.target == id {
                    found = true;
                    break;
                }
                let kind = &instr.kind;
                let written = written(self.program, self.function, kind, instr.target);
                let mut called = calls(self.program, self.function, kind).into_iter();
                if written.is_some_and(|ty| holds(self.program, ty, class))
                    || called.any(|func| clearing[&func].contains(&class))
                {
                    return true;
                }
            }
            if !found {
                for before in &self.before[block] {
                    if seen.insert(*before) {
                        queue.push((*before, self.function.blocks[*before].instrs.len()));
                    }
                }
            }
        }
        false
    }
}

fn blocks_before(function: &Function) -> Vec<Vec<BlockId>> {
    let mut before = vec![Vec::new(); function.blocks.len()];
    for (id, block) in function.blocks.iter().enumerate() {
        match block.end {
            End::Jump(next) => before[next].push(id),
            End::Branch { yes, no, .. } => {
                before[yes].push(id);
                before[no].push(id);
            }
            // Code with other ends is not supported.
            _ => {}
        }
    }
    before
}

/// The type of the place where the instruction writes a new value.
fn written(program: &Program, function: &Function, kind: &InstrKind, target: VarId) -> Option<Ty> {
    match kind {
        InstrKind::Copy(_) | InstrKind::Move(_) | InstrKind::Item { .. } => {
            let var = &function.vars[target];
            var.name.is_some().then_some(var.ty)
        }
        InstrKind::SetIndex { target, .. } => match function.vars[*target].ty {
            Ty::Array(id) => Some(program.types.item(id)),
            _ => None,
        },
        kind => {
            if let Some((_, ty)) = object_change(program, function, kind) {
                return Some(ty);
            }
            let (object, class, field) = field_change(program, function, kind)?;
            // `new` writes the fields of a struct that nobody has seen yet.
            (!is_new(function, object)).then(|| program.classes[class].fields[field].ty)
        }
    }
}

/// Whether a value of type `ty` has a place for `class` with `?` in it.
fn holds(program: &Program, ty: Ty, class: ClassId) -> bool {
    let types = &program.types;
    let is_place = |ty| matches!(ty, Ty::Optional(_)) && types.without_nil(ty) == Ty::Struct(class);
    let mut found = is_place(ty);
    visit_value(program, ty, |ty| {
        found |= parts(program, ty).into_iter().any(is_place);
        !found
    });
    found
}

fn find_clearing(program: &Program) -> Clearing {
    let structs = program.classes.numbered();
    let structs = structs.filter(|(_, class)| class.is_struct());
    let structs: Vec<ClassId> = structs.map(|(id, _)| id).collect();
    let mut found = Clearing::new();
    let mut callers: HashMap<FuncId, Vec<FuncId>> = HashMap::new();
    for (id, function) in program.functions.iter().enumerate() {
        let own = found.entry(id).or_default();
        let places = Places::new(program, id);
        for instr in function.blocks.iter().flat_map(|block| &block.instrs) {
            // The caller does not see variables of this function.
            let called = calls_on(program, function, &instr.kind);
            if !called.is_some_and(|(object, ..)| places.is_local(object)) {
                for func in calls(program, function, &instr.kind) {
                    callers.entry(func).or_default().push(id);
                }
            }
            let is_local = match &instr.kind {
                InstrKind::SetIndex { target, .. } => places.is_local(*target),
                kind => match field_change(program, function, kind) {
                    Some((object, ..)) => places.is_local(object),
                    None => object_change(program, function, kind).is_none(),
                },
            };
            if !is_local && let Some(ty) = written(program, function, &instr.kind, instr.target) {
                let mut all = structs.iter().copied();
                own.extend(all.by_ref().filter(|class| holds(program, ty, *class)));
            }
        }
    }
    let mut queue: Vec<FuncId> = (0..program.functions.len()).collect();
    while let Some(id) = queue.pop() {
        let classes = found[&id].clone();
        for caller in callers.get(&id).into_iter().flatten() {
            let of_caller = found.get_mut(caller).expect("every function is here");
            let before = of_caller.len();
            of_caller.extend(&classes);
            if of_caller.len() > before {
                queue.push(*caller);
            }
        }
    }
    found
}
