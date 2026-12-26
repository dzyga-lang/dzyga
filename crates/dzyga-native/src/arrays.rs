//! What arrays add to the checks: who owns each array. What a function does with an array it only
//! borrowed is checked for `run` too, in `dzyga_ir::borrow`.
//!
//! An array has one owner, a variable of the program or an intermediate value. The other values of
//! this type are views: they lead to the same array and are only read, changed in place or passed
//! on. If we cannot find the owner, the program is not compiled.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

use dzyga_ir::borrow::passed;
use dzyga_ir::changes::{Place, ended_walks};
use dzyga_ir::{
    BinaryOp, BlockId, Borrow, End, FuncId, Function, Inline, Instr, InstrKind, Program, Ty, Use,
    VarId, type_name,
};
use dzyga_syntax::{Error, Span};

use crate::check::{is_item, unsupported};
use crate::structs;

/// Where the arrays that can lie in a value come from.
#[derive(Clone, Default)]
struct Roots {
    /// The owners: variables of the program and new arrays without a name.
    owners: BTreeSet<VarId>,
    /// It is always a new array that has no other owner yet.
    fresh: bool,
    /// Somebody read a variable or got the result of `<<` for it. It is not set for the value of
    /// `items = [1]`: that array has just been created.
    read: bool,
    unknown: bool,
}

struct Arrays<'a> {
    program: &'a Program,
    function: &'a Function,
    /// Instructions that write each unnamed value.
    made: HashMap<VarId, Vec<&'a Instr>>,
    /// New arrays that got a name: where and which variable has it.
    named: HashMap<VarId, (Place, VarId)>,
    known: RefCell<HashMap<VarId, Roots>>,
}

/// Everything that is wrong with arrays in this function. The second list is for the case when
/// nothing else is wrong in the whole program: something unknown slipped through.
pub fn check(
    program: &Program,
    id: FuncId,
    type_errors: &[Error],
    errors: &mut Vec<Error>,
    rest: &mut Vec<Error>,
) {
    let function = &program.functions[id];
    let arrays = Arrays::new(program, function);
    for (place, instr) in instrs(function) {
        arrays.check_elements(instr, errors);
        arrays.check_owner(place, instr, errors);
        // `other = ready ? items : [1]` with a borrowed `items` and `x[0].grow(x)` are wrong
        // already.
        let mut found = Vec::new();
        arrays.check_branch(instr, &mut found);
        arrays.check_moving(instr, &mut found);
        found.retain(|error| type_errors.iter().all(|told| told.span != error.span));
        errors.append(&mut found);
        arrays.check_known(instr, rest);
    }
    arrays.check_assignments(errors);
}

fn instrs(function: &Function) -> impl Iterator<Item = (Place, &Instr)> {
    let blocks = function.blocks.iter().enumerate();
    blocks.flat_map(|(id, block)| {
        let instrs = block.instrs.iter().enumerate();
        instrs.map(move |(i, instr)| ((id, i), instr))
    })
}

impl<'a> Arrays<'a> {
    fn new(program: &'a Program, function: &'a Function) -> Self {
        let mut made: HashMap<VarId, Vec<&Instr>> = HashMap::new();
        let mut named = HashMap::new();
        for (place, instr) in instrs(function) {
            if function.vars[instr.target].name.is_none() {
                made.entry(instr.target).or_default().push(instr);
            } else if let InstrKind::Copy(from) | InstrKind::Move(from) = instr.kind
                && function.vars[from].name.is_none()
            {
                named.entry(from).or_insert((place, instr.target));
            }
        }
        Self {
            program,
            function,
            made,
            named,
            known: RefCell::default(),
        }
    }

    fn ty(&self, id: VarId) -> Ty {
        self.function.vars[id].ty
    }

    fn is_array(&self, id: VarId) -> bool {
        matches!(self.ty(id), Ty::Array(_))
    }

    fn has_name(&self, id: VarId) -> bool {
        self.function.vars[id].name.is_some()
    }

    fn name(&self, id: VarId) -> &str {
        self.function.vars[id].name.as_deref().unwrap_or("[ ]")
    }

    fn has_borrow(&self, id: VarId) -> bool {
        let mut borrows = self.function.borrows.iter();
        borrows.any(|(param, _)| *param == id)
    }

    /// The instructions that write this value and really give something.
    fn makers(&self, id: VarId) -> impl Iterator<Item = &'a Instr> {
        let made = self.made.get(&id).into_iter().flatten().copied();
        made.filter(|instr| match instr.kind {
            InstrKind::Copy(from) | InstrKind::Move(from) => self.ty(from) != Ty::Never,
            _ => true,
        })
    }

    /// Where the value is written in the code.
    fn span(&self, id: VarId, instr: &Instr) -> Span {
        self.makers(id).last().map_or(instr.span, |made| made.span)
    }

    // Owners

    /// Owners right after the value appears.
    fn made_from(&self, id: VarId) -> Roots {
        if self.has_name(id) {
            return Roots {
                owners: BTreeSet::from([id]),
                read: true,
                ..Roots::default()
            };
        }
        if let Some(known) = self.known.borrow().get(&id) {
            return known.clone();
        }
        // If the value depends on itself, we do not understand it.
        let unknown = Roots {
            unknown: true,
            ..Roots::default()
        };
        self.known.borrow_mut().insert(id, unknown.clone());
        let mut roots = Roots {
            fresh: true,
            ..Roots::default()
        };
        let mut makers = self.makers(id).peekable();
        roots.unknown = makers.peek().is_none();
        for instr in makers {
            let from = match structs::inner(&instr.kind) {
                InstrKind::Array(_) | InstrKind::Inline(Inline::Take(_)) => {
                    roots.owners.insert(id);
                    continue;
                }
                // `text.split(",")`
                InstrKind::Method { receiver, .. }
                | InstrKind::Member {
                    object: receiver, ..
                } if self.ty(*receiver) == Ty::Text => {
                    roots.owners.insert(id);
                    continue;
                }
                InstrKind::Copy(from) | InstrKind::Move(from) => self.roots(*from),
                InstrKind::Binary {
                    op: BinaryOp::Push,
                    left,
                    ..
                } => Roots {
                    fresh: false,
                    read: true,
                    ..self.roots(*left)
                },
                _ => unknown.clone(),
            };
            roots.owners.extend(from.owners);
            roots.fresh &= from.fresh;
            roots.read |= from.read;
            roots.unknown |= from.unknown;
        }
        roots.fresh &= !roots.unknown;
        self.known.borrow_mut().insert(id, roots.clone());
        roots
    }

    /// Owners when somebody uses the value. A new array that got a name belongs to that variable.
    fn roots(&self, id: VarId) -> Roots {
        let mut roots = self.made_from(id);
        if let Some((_, owner)) = self.named.get(&id) {
            if roots.fresh {
                roots.owners.clear();
            }
            roots.owners.insert(*owner);
            roots.fresh = false;
        }
        roots
    }

    /// Owners of the arrays in which this struct lies: `items[0]` and `items[0].from`.
    fn element_of(&self, id: VarId) -> BTreeSet<VarId> {
        let mut owners = BTreeSet::new();
        let mut seen = HashSet::new();
        let mut queue = vec![id];
        while let Some(id) = queue.pop() {
            if self.has_name(id) || !seen.insert(id) {
                continue;
            }
            for instr in self.makers(id) {
                let kind = structs::inner(&instr.kind);
                match kind {
                    InstrKind::Index { target, .. } if self.is_array(*target) => {
                        owners.extend(self.roots(*target).owners);
                    }
                    InstrKind::Copy(from) | InstrKind::Move(from) => queue.push(*from),
                    InstrKind::Field { object, .. } => queue.push(*object),
                    InstrKind::Member { object, .. }
                    | InstrKind::Method {
                        receiver: object, ..
                    } => {
                        let found = structs::method(self.program, self.function, kind);
                        if let Some((_, _, Use::Field(_))) = found {
                            queue.push(*object);
                        }
                    }
                    _ => {}
                }
            }
        }
        owners
    }

    /// Whether one of the owners is a parameter with `borrow`: `dzyga_ir::borrow` has told about
    /// everything that is wrong with it.
    fn is_borrowed(&self, owners: &BTreeSet<VarId>) -> bool {
        owners.iter().any(|owner| self.has_borrow(*owner))
    }

    // Checks

    /// `[a, b]`: another array cannot lie in an array yet.
    fn check_elements(&self, instr: &Instr, errors: &mut Vec<Error>) {
        let InstrKind::Array(items) = &instr.kind else {
            return;
        };
        let types = &self.program.types;
        let wanted = match self.ty(instr.target) {
            Ty::Array(id) => types.item(id),
            _ => return,
        };
        for item in items {
            let error = match self.ty(*item) {
                Ty::Nil if matches!(wanted, Ty::Optional(_)) => continue,
                Ty::Nil => unsupported(self.span(*item, instr), "`nil` in an array"),
                Ty::Array(_) if self.is_borrowed(&self.roots(*item).owners) => return,
                Ty::Array(_) => unsupported(instr.span, "an array inside an array"),
                _ => continue,
            };
            errors.push(error);
            return;
        }
        // Elements of other types have told about themselves.
        if items.iter().all(|item| self.ty(*item) == Ty::Nil) && !is_item(types, wanted) {
            let program = self.program;
            let ty = type_name(&program.classes, &program.enums, types, wanted);
            let what = format!("elements of type `{ty}` in an array");
            errors.push(unsupported(instr.span, &what));
        }
    }

    /// An array that is written to a variable must be a new one.
    fn check_owner(&self, place: Place, instr: &Instr, errors: &mut Vec<Error>) {
        let value = match &instr.kind {
            InstrKind::Copy(from) | InstrKind::Move(from) if self.has_name(instr.target) => *from,
            _ => return,
        };
        if !self.is_array(value) {
            return;
        }
        if self.has_borrow(instr.target) {
            return;
        }
        let made = self.made_from(value);
        let first = self.named.get(&value).is_some_and(|(at, _)| *at == place);
        if made.unknown || self.has_two_owners(value) || made.fresh && first {
            return;
        }
        let owners = if first {
            made.owners
        } else {
            self.roots(value).owners
        };
        let span = self.span(value, instr);
        if !self.is_borrowed(&owners) {
            errors.push(self.second_owner(&owners, span));
        }
    }

    /// `x[0].grow(y)` with one array under both names: when it grows, the element moves to another
    /// place, and the method would go on with the old one. `dzyga_ir::borrow` tells about one name.
    fn check_moving(&self, instr: &Instr, errors: &mut Vec<Error>) {
        let Some(passed) = passed(self.program, self.function, &instr.kind) else {
            return;
        };
        let around = passed.object.map(|object| self.view_of(object));
        let Some(around) = around.filter(|around| !around.is_empty()) else {
            return;
        };
        let changed = passed.args.iter();
        let changed =
            changed.filter(|arg| arg.borrow == Some(Borrow::Mut) && self.is_array(arg.var));
        for arg in changed {
            let owners = self.roots(arg.var).owners;
            if let Some(owner) = around.intersection(&owners).next() {
                let what = format!(
                    "a method of an element that gets its array `{}` as `borrow mut`",
                    self.name(*owner)
                );
                errors.push(unsupported(instr.span, &what));
                return;
            }
        }
    }

    /// `check_branch` has told about the branches this value comes from.
    fn has_two_owners(&self, id: VarId) -> bool {
        !self.has_name(id) && self.makers(id).count() > 1 && self.made_from(id).read
    }

    fn second_owner(&self, owners: &BTreeSet<VarId>, span: Span) -> Error {
        let name = owners.first().map_or("[ ]", |owner| self.name(*owner));
        let what = format!("a second owner of array `{name}`, only a new array can be here");
        unsupported(span, &what)
    }

    /// `ready ? a : [3]`: the value must have the same owner in every branch.
    fn check_branch(&self, instr: &Instr, errors: &mut Vec<Error>) {
        let (InstrKind::Copy(value) | InstrKind::Move(value)) = instr.kind else {
            return;
        };
        if !self.is_array(value)
            || self.has_name(instr.target)
            || self.makers(instr.target).count() < 2
        {
            return;
        }
        let roots = self.roots(value);
        if roots.read && !self.has_two_owners(value) {
            errors.push(self.second_owner(&roots.owners, self.span(value, instr)));
        }
    }

    /// Uses of arrays that nobody has thought about.
    fn check_known(&self, instr: &Instr, rest: &mut Vec<Error>) {
        let kind = structs::inner(&instr.kind);
        let mut used: Vec<VarId> = kind.uses();
        used.retain(|id| self.is_array(*id));
        let allowed = match kind {
            InstrKind::Copy(_)
            | InstrKind::Move(_)
            | InstrKind::Text(_)
            | InstrKind::Inline(_)
            // `items.find! { ... }`: only the error of a wrong call needs the array itself.
            | InstrKind::NotNil { .. }
            | InstrKind::Walk { .. }
            | InstrKind::Item { .. } => used.len(),
            InstrKind::Binary {
                op: BinaryOp::Push,
                left: object,
                ..
            }
            | InstrKind::Index { target: object, .. }
            | InstrKind::SetIndex { target: object, .. }
            | InstrKind::Method {
                receiver: object, ..
            }
            | InstrKind::Member { object, .. }
                if self.is_array(*object) =>
            {
                1
            }
            _ => {
                let args = passed(self.program, self.function, kind).map(|passed| passed.args);
                let args = args.unwrap_or_default().into_iter();
                args.filter(|arg| arg.borrow.is_some() && self.is_array(arg.var))
                    .count()
            }
        };
        let unknown = used.iter().any(|id| self.roots(*id).unknown);
        if used.len() > allowed || unknown {
            rest.push(unsupported(instr.span, "an array here"));
        }
    }

    // New values of variables

    /// A variable cannot get another array while the old one is still needed: `run` goes on with
    /// the old one, and here it would be already gone.
    fn check_assignments(&self, errors: &mut Vec<Error>) {
        let mut assigned = HashSet::new();
        for (_, instr) in instrs(self.function) {
            if self.is_assignment(instr) {
                assigned.insert(instr.target);
            }
        }
        if assigned.is_empty() {
            return;
        }
        let before = self.blocks_before();
        let mut wrong = BTreeSet::new();
        let mut see = |place: Place, id: VarId| {
            let mut owners = self.view_of(id);
            owners.retain(|owner| assigned.contains(owner));
            if !owners.is_empty() {
                self.look_back(place, id, &owners, &before, &mut wrong);
            }
        };
        for (place, instr) in instrs(self.function) {
            for id in instr.kind.uses() {
                if self.named.get(&id).is_none_or(|(at, _)| *at != place) {
                    see(place, id);
                }
            }
        }
        for (id, block) in self.function.blocks.iter().enumerate() {
            if let End::Return(value) = block.end {
                see((id, block.instrs.len()), value);
            }
        }
        let ended = ended_walks(self.function);
        for (place, instr) in instrs(self.function) {
            if let InstrKind::Walk { items, .. } = &instr.kind
                && self.is_array(*items)
            {
                let mut owners = self.roots(*items).owners;
                owners.retain(|owner| assigned.contains(owner));
                if !owners.is_empty() {
                    self.look_in_loop(place, &ended, &owners, &mut wrong);
                }
            }
        }
        for (block, instr) in wrong {
            let instr = &self.function.blocks[block].instrs[instr];
            let name = self.name(instr.target);
            let what = format!("a new array for `{name}` while the old one is still needed");
            errors.push(unsupported(instr.span, &what));
        }
    }

    /// A new array for a variable of the program. The error about a parameter is another one.
    fn is_assignment(&self, instr: &Instr) -> bool {
        matches!(instr.kind, InstrKind::Copy(_) | InstrKind::Move(_))
            && self.has_name(instr.target)
            && self.is_array(instr.target)
            && !self.has_borrow(instr.target)
    }

    /// Owners of the array if this is not a value of its own but a way to the array or to its
    /// element.
    fn view_of(&self, id: VarId) -> BTreeSet<VarId> {
        if self.has_name(id) {
            return BTreeSet::new();
        }
        match self.ty(id) {
            Ty::Array(_) => self.roots(id).owners,
            Ty::Struct(_) => {
                let is_place = self.makers(id).any(|instr| {
                    matches!(instr.kind, InstrKind::Place(_) | InstrKind::Member { .. })
                });
                if is_place {
                    self.element_of(id)
                } else {
                    BTreeSet::new()
                }
            }
            _ => BTreeSet::new(),
        }
    }

    fn blocks_before(&self) -> Vec<Vec<BlockId>> {
        let mut before = vec![Vec::new(); self.function.blocks.len()];
        for id in 0..before.len() {
            for next in self.blocks_after(id) {
                before[next].push(id);
            }
        }
        before
    }

    fn blocks_after(&self, id: BlockId) -> Vec<BlockId> {
        match self.function.blocks[id].end {
            End::Jump(next) => vec![next],
            End::Branch { yes, no, .. } => vec![yes, no],
            // Code with other ends is not supported.
            _ => Vec::new(),
        }
    }

    /// Goes from a use of the view `id` back to where it was taken and collects the assignments to
    /// its owners.
    fn look_back(
        &self,
        (block, end): Place,
        id: VarId,
        owners: &BTreeSet<VarId>,
        before: &[Vec<BlockId>],
        wrong: &mut BTreeSet<Place>,
    ) {
        let taken = self.named.get(&id).map(|(place, _)| *place);
        let mut seen = HashSet::new();
        let mut queue = vec![(block, end)];
        while let Some((block, end)) = queue.pop() {
            let instrs = self.function.blocks[block].instrs[..end].iter().enumerate();
            let mut found = false;
            for (i, instr) in instrs.rev() {
                if instr.target == id || taken == Some((block, i)) {
                    found = true;
                    break;
                }
                if owners.contains(&instr.target) && self.is_assignment(instr) {
                    wrong.insert((block, i));
                }
            }
            if !found {
                for before in &before[block] {
                    if seen.insert(*before) {
                        queue.push((*before, self.function.blocks[*before].instrs.len()));
                    }
                }
            }
        }
    }

    /// The same for the whole loop that starts at this `Walk`.
    fn look_in_loop(
        &self,
        walk: Place,
        ends: &HashMap<Place, Place>,
        owners: &BTreeSet<VarId>,
        wrong: &mut BTreeSet<Place>,
    ) {
        let mut seen = HashSet::new();
        let mut queue = vec![(walk.0, walk.1 + 1)];
        while let Some((block, start)) = queue.pop() {
            let mut ended = false;
            let instrs = self.function.blocks[block].instrs.iter().enumerate();
            for (i, instr) in instrs.skip(start) {
                if ends.get(&(block, i)) == Some(&walk) {
                    ended = true;
                    break;
                }
                if owners.contains(&instr.target) && self.is_assignment(instr) {
                    wrong.insert((block, i));
                }
            }
            if !ended {
                let after = self.blocks_after(block).into_iter();
                queue.extend(
                    after
                        .filter(|next| seen.insert(*next))
                        .map(|next| (next, 0)),
                );
            }
        }
    }
}
