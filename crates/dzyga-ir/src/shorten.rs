//! Makes the code of a ready program shorter before the interpreter runs it. `n - 1` is a copy of
//! `n`, the number 1 and the operator: here one instruction stays of the three. LLVM does this
//! itself, so for `dzyga build` it is not needed.
//!
//! Only numbers and `Bool` are touched: a copy of them is the value itself. Named variables and the
//! numbers of all variables stay as they are.

use std::collections::{HashMap, HashSet};

use crate::ir::{BinaryOp, Block, End, FuncId, Function, Instr, InstrKind, Program, Ty, VarId};

/// Nobody may look at the instructions after this: neither a check nor a new version of the program.
pub fn shorten(program: &mut Program) {
    // Types are known only here.
    if !program.is_checked {
        return;
    }
    let seen = seen_from_blocks(program);
    for (id, function) in program.functions.iter_mut().enumerate() {
        let single = singles(id, function, &seen);
        let types: Vec<Ty> = function.vars.iter().map(|var| var.ty).collect();
        for block in &mut function.blocks {
            Shortening {
                types: &types,
                single: &single,
                ready: HashMap::new(),
                gone: HashSet::new(),
            }
            .block(block);
            write_at_once(block, &types, &single);
        }
    }
}

/// The variables that blocks of the language read or change from inside, by the function where they
/// are.
fn seen_from_blocks(program: &Program) -> HashSet<(FuncId, VarId)> {
    let mut seen = HashSet::new();
    for (id, function) in program.functions.iter().enumerate() {
        for instr in function.blocks.iter().flat_map(|block| &block.instrs) {
            let kind = match &instr.kind {
                InstrKind::Place(read) => read,
                kind => kind,
            };
            if let InstrKind::Outer(from) | InstrKind::SetOuter(from, _) = kind {
                let owner = (0..from.level).fold(id, |id, _| {
                    let outer = program.functions[id].outer;
                    outer.expect("a block is always written in some function")
                });
                seen.insert((owner, from.var));
            }
        }
    }
    seen
}

/// Intermediate values that are written in one place and read in one place.
fn singles(id: FuncId, function: &Function, seen: &HashSet<(FuncId, VarId)>) -> HashSet<VarId> {
    let mut written = vec![0; function.vars.len()];
    let mut read = vec![0; function.vars.len()];
    for block in &function.blocks {
        for instr in &block.instrs {
            written[instr.target] += 1;
            for id in instr.kind.uses() {
                read[id] += 1;
            }
        }
        match block.end {
            End::Branch { condition: id, .. }
            | End::Return(id)
            | End::ReturnOut(id)
            | End::Break(id)
            | End::ReturnOuter(id)
            | End::Raise(id) => read[id] += 1,
            End::Jump(_) | End::JumpOut(_) | End::Resume => {}
        }
    }
    let first = function.cells + function.params;
    let vars = (first..function.vars.len()).filter(|var| {
        let is_hidden = function.vars[*var].name.is_none() && !seen.contains(&(id, *var));
        is_hidden && written[*var] == 1 && read[*var] == 1
    });
    vars.collect()
}

fn is_plain(ty: Ty) -> bool {
    matches!(ty, Ty::Int | Ty::Float | Ty::Bool)
}

/// What an intermediate value is.
#[derive(Clone, Copy)]
enum Ready {
    Copy(VarId),
    Int(i64),
}

struct Shortening<'a> {
    types: &'a [Ty],
    single: &'a HashSet<VarId>,
    /// The values that can still be read from their source.
    ready: HashMap<VarId, Ready>,
    /// Nobody reads them any more.
    gone: HashSet<VarId>,
}

impl Shortening<'_> {
    fn block(mut self, block: &mut Block) {
        for instr in &mut block.instrs {
            self.instr(instr);
        }
        match &mut block.end {
            End::Branch { condition: id, .. } | End::Return(id) => self.read(id),
            _ => {}
        }
        block
            .instrs
            .retain(|instr| !self.gone.contains(&instr.target));
    }

    fn instr(&mut self, instr: &mut Instr) {
        // The arguments are read before the call starts.
        match &mut instr.kind {
            InstrKind::Binary {
                op, left, right, ..
            } => {
                self.read(left);
                if let Some(Ready::Int(number)) = self.ready.get(right).copied()
                    && self.types[*left] == Ty::Int
                    && takes_int(*op)
                {
                    self.gone.insert(*right);
                    instr.kind = InstrKind::WithInt {
                        op: *op,
                        left: *left,
                        right: number,
                    };
                } else {
                    self.read(right);
                }
            }
            InstrKind::Call {
                args, block: None, ..
            }
            | InstrKind::Method {
                args, block: None, ..
            }
            | InstrKind::Index { args, .. } => args.iter_mut().for_each(|arg| self.read(arg)),
            _ => {}
        }
        if !self.is_quiet(&instr.kind) {
            self.ready.clear();
        }
        let target = instr.target;
        self.ready
            .retain(|_, ready| !matches!(ready, Ready::Copy(from) if *from == target));
        if !self.single.contains(&target) {
            return;
        }
        let ready = match instr.kind {
            InstrKind::Copy(from) if self.is_same(from, target) => Ready::Copy(from),
            InstrKind::Int(number) if self.types[target] == Ty::Int => Ready::Int(number),
            _ => return,
        };
        self.ready.insert(target, ready);
    }

    /// Takes the source of a copy and not the copy.
    fn read(&mut self, id: &mut VarId) {
        if let Some(Ready::Copy(from)) = self.ready.get(id) {
            self.gone.insert(*id);
            *id = *from;
        }
    }

    fn is_same(&self, from: VarId, to: VarId) -> bool {
        is_plain(self.types[from]) && self.types[from] == self.types[to]
    }

    /// Whether the instruction changes nothing but its target: no other code runs in it.
    fn is_quiet(&self, kind: &InstrKind) -> bool {
        match kind {
            InstrKind::Copy(_)
            | InstrKind::Move(_)
            | InstrKind::Int(_)
            | InstrKind::Float(_)
            | InstrKind::Bool(_)
            | InstrKind::WithInt { .. } => true,
            InstrKind::Binary { left, right, .. } => {
                is_plain(self.types[*left]) && is_plain(self.types[*right])
            }
            _ => false,
        }
    }
}

/// Whether `quick` in the interpreter knows the operator.
fn takes_int(op: BinaryOp) -> bool {
    use BinaryOp::*;
    matches!(
        op,
        Add | Sub | Mul | Div | Rem | Eq | NotEq | Less | LessEq | Greater | GreaterEq
    )
}

/// `n = n - 1` writes the result into `n` and not into an intermediate value first.
fn write_at_once(block: &mut Block, types: &[Ty], single: &HashSet<VarId>) {
    let mut i = 1;
    while i < block.instrs.len() {
        let to = block.instrs[i].target;
        if let InstrKind::Copy(from) | InstrKind::Move(from) = block.instrs[i].kind
            && single.contains(&from)
            && block.instrs[i - 1].target == from
            && is_plain(types[from])
            && types[from] == types[to]
            && is_operator(&block.instrs[i - 1].kind, types)
        {
            block.instrs[i - 1].target = to;
            block.instrs.remove(i);
        } else {
            i += 1;
        }
    }
}

/// An operator between numbers: if it stops the program, nothing is written.
fn is_operator(kind: &InstrKind, types: &[Ty]) -> bool {
    match kind {
        InstrKind::WithInt { .. } => true,
        InstrKind::Binary { left, right, .. } => is_plain(types[*left]) && is_plain(types[*right]),
        _ => false,
    }
}
