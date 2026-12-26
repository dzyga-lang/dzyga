//! Where arrays lie. What a function does with an array it only borrowed is checked in
//! `dzyga_ir::borrow`, for `run` too.
//!
//! An array lies on the stack of the function that makes it if nobody else can own it: it has one
//! variable of the program, and the other values of this type are views, which are only read,
//! changed in place or lent to a parameter with `borrow`. All other arrays lie in the heap. If we
//! do not understand something, the array goes to the heap too.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

use dzyga_ir::borrow::passed;
use dzyga_ir::changes::{Place, ended_walks};
use dzyga_ir::{
    BinaryOp, BlockId, End, FuncId, Function, Inline, Instr, InstrKind, Program, Ty, Use, VarId,
    type_name,
};
use dzyga_syntax::{Error, Span};

use crate::check::{is_item, unsupported};
use crate::{optional, structs};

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

/// Elements that an array cannot have yet.
pub fn check(program: &Program, id: FuncId, errors: &mut Vec<Error>) {
    let arrays = Arrays::new(program, &program.functions[id]);
    for (_, instr) in instrs(arrays.function) {
        arrays.check_elements(instr, errors);
    }
}

/// The arrays of this function that lie on its stack, and all the ways to them: numbers of their
/// variables. Parameters with `borrow` are not here, the caller knows where their arrays lie.
pub fn on_stack(program: &Program, id: FuncId) -> HashSet<VarId> {
    // For tests: every array lies in the heap.
    if cfg!(debug_assertions) && std::env::var_os("DZYGA_SHARED").is_some() {
        return HashSet::new();
    }
    let function = &program.functions[id];
    let arrays = Arrays::new(program, function);
    let mut groups = Groups::new(function.vars.len());
    let mut shared = BTreeSet::new();
    let stored = optional::stored(program, function);
    for (var, ty) in stored.into_iter().enumerate() {
        let is_param = var < function.params && !arrays.has_borrow(var);
        if arrays.is_array(var) && (is_param || ty != arrays.ty(var)) {
            shared.insert(var);
        }
    }
    for (place, instr) in instrs(function) {
        arrays.join_groups(instr, &mut groups);
        arrays.find_shared(place, instr, &mut shared);
    }
    for block in &function.blocks {
        if let End::Return(value) = block.end {
            shared.insert(value);
        }
    }
    arrays.find_assigned(&mut shared);
    let shared: HashSet<VarId> = shared.iter().map(|var| groups.of(*var)).collect();
    let vars = 0..function.vars.len();
    let own = vars.filter(|var| arrays.is_array(*var) && !arrays.has_borrow(*var));
    own.filter(|var| !shared.contains(&groups.of(*var)))
        .collect()
}

/// The variables that can hold an array of the caller: parameters with `borrow` and other ways to the
/// same arrays.
pub fn borrowed(program: &Program, id: FuncId) -> HashSet<VarId> {
    let arrays = Arrays::new(program, &program.functions[id]);
    let vars = 0..arrays.function.vars.len();
    let mut groups = Groups::new(vars.len());
    for (_, instr) in instrs(arrays.function) {
        arrays.join_groups(instr, &mut groups);
    }
    let params = vars.clone().filter(|var| arrays.has_borrow(*var));
    let given: HashSet<VarId> = params.map(|var| groups.of(var)).collect();
    vars.filter(|var| given.contains(&groups.of(*var)))
        .collect()
}

/// Variables that can hold the same array.
struct Groups(Vec<VarId>);

impl Groups {
    fn new(count: usize) -> Self {
        Self((0..count).collect())
    }

    /// One variable that stands for the whole group.
    fn of(&mut self, mut var: VarId) -> VarId {
        while self.0[var] != var {
            self.0[var] = self.0[self.0[var]];
            var = self.0[var];
        }
        var
    }

    fn join(&mut self, a: VarId, b: VarId) {
        let (a, b) = (self.of(a), self.of(b));
        self.0[a] = b;
    }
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

    // Checks

    /// `[a, b]`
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

    // Arrays with other owners

    /// Joins the variables between which this instruction passes an array.
    fn join_groups(&self, instr: &Instr, groups: &mut Groups) {
        let from = match structs::inner(&instr.kind) {
            InstrKind::Copy(from)
            | InstrKind::Move(from)
            | InstrKind::Bound(from)
            | InstrKind::Old(from)
            | InstrKind::Ready(from)
            | InstrKind::NotNil { value: from, .. }
            | InstrKind::Inline(Inline::Take(from))
            | InstrKind::Binary {
                op: BinaryOp::Push,
                left: from,
                ..
            } => *from,
            _ => return,
        };
        if self.is_array(from) && self.is_array(instr.target) {
            groups.join(from, instr.target);
        }
    }

    /// Finds the arrays that this instruction gives to somebody else or takes from there.
    fn find_shared(&self, place: Place, instr: &Instr, shared: &mut BTreeSet<VarId>) {
        let kind = structs::inner(&instr.kind);
        if self.is_array(instr.target) && !self.is_own(kind) {
            shared.insert(instr.target);
        }
        let views = self.views(instr.target, kind);
        for id in kind.uses() {
            if self.is_array(id) && (!views.contains(&id) || self.roots(id).unknown) {
                shared.insert(id);
            }
        }
        // `items << items`
        if let InstrKind::Binary { right, .. } = kind
            && self.is_array(*right)
            && self.is_push(kind)
        {
            shared.insert(*right);
        }
        if let InstrKind::SetIndex { args, .. } = kind {
            shared.extend(args.last().filter(|value| self.is_array(**value)));
        }
        let (InstrKind::Copy(value) | InstrKind::Move(value)) = instr.kind else {
            return;
        };
        if self.is_array(value)
            && (self.has_second_owner(place, instr, value) || self.has_other_branch(instr, value))
        {
            shared.extend([value, instr.target]);
        }
    }

    fn is_push(&self, kind: &InstrKind) -> bool {
        matches!(kind, InstrKind::Binary { op: BinaryOp::Push, left, .. } if self.is_array(*left))
    }

    /// Whether the instruction makes a new array or passes the one that the function has.
    fn is_own(&self, kind: &InstrKind) -> bool {
        match kind {
            InstrKind::Array(_)
            | InstrKind::Copy(_)
            | InstrKind::Move(_)
            | InstrKind::Inline(Inline::Take(_)) => true,
            // `text.split(",")`
            InstrKind::Method { receiver, .. }
            | InstrKind::Member {
                object: receiver, ..
            } => self.ty(*receiver) == Ty::Text,
            kind => self.is_push(kind),
        }
    }

    /// The operands of the instruction that it only looks at or changes in place.
    fn views(&self, target: VarId, kind: &InstrKind) -> Vec<VarId> {
        match kind {
            InstrKind::Copy(from) | InstrKind::Move(from) if self.is_array(target) => vec![*from],
            InstrKind::Text(_)
            | InstrKind::Inline(_)
            | InstrKind::Walk { .. }
            | InstrKind::Item { .. }
            | InstrKind::Splat(_)
            | InstrKind::Elements(_)
            | InstrKind::Join(_)
            | InstrKind::CheckParts { .. }
            | InstrKind::Part { .. }
            | InstrKind::Rest { .. } => kind.uses(),
            // `items.find! { ... }`: only the error of a wrong call needs the array itself.
            InstrKind::NotNil { receiver, .. } => receiver.iter().copied().collect(),
            InstrKind::Binary {
                op: BinaryOp::Eq | BinaryOp::NotEq,
                left,
                right,
                ..
            } => vec![*left, *right],
            InstrKind::Binary { left: object, .. }
            | InstrKind::Index { target: object, .. }
            | InstrKind::SetIndex { target: object, .. }
            | InstrKind::Method {
                receiver: object, ..
            }
            | InstrKind::Member { object, .. }
                if self.is_array(*object) =>
            {
                vec![*object]
            }
            _ => {
                let args = passed(self.program, self.function, kind).map(|passed| passed.args);
                let args = args.unwrap_or_default().into_iter();
                let lent = args.filter(|arg| arg.borrow.is_some());
                lent.map(|arg| arg.var).collect()
            }
        }
    }

    /// Whether a variable of the program takes an array that is not new.
    fn has_second_owner(&self, place: Place, instr: &Instr, value: VarId) -> bool {
        if !self.has_name(instr.target) || self.has_borrow(instr.target) {
            return false;
        }
        let made = self.made_from(value);
        let first = self.named.get(&value).is_some_and(|(at, _)| *at == place);
        made.unknown || !(made.fresh && first)
    }

    /// `ready ? a : [3]`: the value must have the same owner in every branch.
    fn has_other_branch(&self, instr: &Instr, value: VarId) -> bool {
        !self.has_name(instr.target)
            && self.makers(instr.target).count() > 1
            && self.roots(value).read
    }

    // New values of variables

    /// Finds variables that get another array while the old one is still needed. On the stack the old
    /// one would be already gone.
    fn find_assigned(&self, shared: &mut BTreeSet<VarId>) {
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
        let instrs = wrong
            .into_iter()
            .map(|(block, i)| &self.function.blocks[block].instrs[i]);
        shared.extend(instrs.map(|instr| instr.target));
    }

    /// A new array for a variable of the program.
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
