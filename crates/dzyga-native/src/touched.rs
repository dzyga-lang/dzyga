//! What a function, or a function it calls, can do with arrays and structs that others see too.
//!
//! A method works with the struct it is called on right where the struct lies. If that is an array
//! and the array grows, its elements move, and the method must find its struct again. And if
//! somebody writes to the same struct in another way, the method must see it.

use std::collections::{HashMap, HashSet};

use dzyga_ir::changes::{calls_on, copying_operator, field_change};
use dzyga_ir::{BinaryOp, ClassId, FuncId, InstrKind, Program, Ty, VarId};

use crate::optional::{Places, Root};
use crate::structs::{calls, object_change, visit_value};

#[derive(Default)]
pub struct Touched {
    /// Types of the elements of the arrays that get new ones.
    grown: HashMap<FuncId, HashSet<Ty>>,
    /// Types of the values that get written over.
    written: HashMap<FuncId, HashSet<Ty>>,
    /// Operators that work with a copy of their struct.
    copying: HashSet<FuncId>,
}

/// Whether a value of the type `part` can lie right in a value of the type `whole`.
fn holds(program: &Program, whole: Ty, part: Ty) -> bool {
    let mut found = false;
    visit_value(program, whole, |ty| {
        found |= ty == part;
        !found
    });
    found
}

impl Touched {
    /// `changing` are the methods that change their struct.
    pub fn new(program: &Program, functions: &[FuncId], changing: &HashSet<FuncId>) -> Self {
        let mut found = Self::default();
        let mut callers: HashMap<FuncId, HashSet<FuncId>> = HashMap::new();
        for id in functions {
            let function = &program.functions[*id];
            if copying_operator(program, *id, function).is_some() {
                found.copying.insert(*id);
            }
            let mut places = None;
            let mut root = |var: VarId| {
                let places = places.get_or_insert_with(|| Places::new(program, *id));
                places.root(var)
            };
            let ty = |var: VarId| function.vars[var].ty;
            let grown = found.grown.entry(*id).or_default();
            let written = found.written.entry(*id).or_default();
            for instr in function.blocks.iter().flat_map(|block| &block.instrs) {
                match &instr.kind {
                    InstrKind::Binary {
                        op: BinaryOp::Push,
                        left: array,
                        ..
                    }
                    | InstrKind::SetIndex { target: array, .. } => {
                        if let Ty::Array(item) = ty(*array)
                            && root(*array) != Root::Own
                        {
                            let item = program.types.item(item);
                            match instr.kind {
                                InstrKind::SetIndex { .. } => written.insert(item),
                                _ => grown.insert(item),
                            };
                        }
                    }
                    kind => {
                        if let Some((object, ..)) = field_change(program, function, kind)
                            && root(object) == Root::Shared
                        {
                            written.insert(ty(object));
                        }
                        // The object itself does not move, but a method can work with a struct in
                        // its field.
                        let field = object_change(program, function, kind);
                        written.extend(field.map(|(_, ty)| ty));
                    }
                }
                if let Some((object, funcs, _)) = calls_on(program, function, &instr.kind)
                    && funcs.iter().any(|func| changing.contains(func))
                    && root(object) == Root::Shared
                {
                    written.insert(ty(object));
                }
                for func in calls(program, function, &instr.kind) {
                    callers.entry(func).or_default().insert(*id);
                }
            }
        }
        spread(&mut found.grown, functions, &callers);
        spread(&mut found.written, functions, &callers);
        found
    }

    /// Whether an array with such elements can grow while the function runs.
    pub fn grows(&self, func: FuncId, item: Ty) -> bool {
        self.grown.get(&func).is_some_and(|all| all.contains(&item))
    }

    /// Whether an array can grow that has this struct in its elements.
    pub fn moves(&self, program: &Program, func: FuncId, class: ClassId) -> bool {
        let mut grown = self.grown.get(&func).into_iter().flatten();
        grown.any(|item| holds(program, *item, Ty::Struct(class)))
    }

    /// Whether this struct or a part of it can be written over, not by its own method.
    pub fn writes(&self, program: &Program, func: FuncId, class: ClassId) -> bool {
        let own = Ty::Struct(class);
        let mut written = self.written.get(&func).into_iter().flatten();
        written.any(|ty| holds(program, *ty, own) || holds(program, own, *ty))
    }

    pub fn is_copying(&self, func: FuncId) -> bool {
        self.copying.contains(&func)
    }
}

/// A function does everything that the functions it calls do.
fn spread(
    found: &mut HashMap<FuncId, HashSet<Ty>>,
    functions: &[FuncId],
    callers: &HashMap<FuncId, HashSet<FuncId>>,
) {
    let mut queue: Vec<FuncId> = functions.to_vec();
    while let Some(id) = queue.pop() {
        let types = found.get(&id).cloned().unwrap_or_default();
        if types.is_empty() {
            continue;
        }
        for caller in callers.get(&id).into_iter().flatten() {
            let of_caller = found.entry(*caller).or_default();
            let before = of_caller.len();
            of_caller.extend(&types);
            if of_caller.len() > before {
                queue.push(*caller);
            }
        }
    }
}
