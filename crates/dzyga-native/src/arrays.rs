//! What arrays add to the checks: who owns each array, and what a function does with an array it
//! only borrowed.
//!
//! An array has one owner, a variable of the program or an intermediate value. The other values of
//! this type are views: they lead to the same array and are only read, changed in place or passed
//! on. If we cannot find the owner, the program is not compiled.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

use dzyga_ir::{
    BinaryOp, BlockId, Borrow, End, FuncId, Function, Instr, InstrKind, MethodParam, Program, Ty,
    Use, VarId, Written, arrange, own_operator, type_name,
};
use dzyga_syntax::{Error, Span};

use crate::check::{is_item, unsupported};
use crate::structs;

/// A block and an instruction in it.
type Place = (BlockId, usize);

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

/// What a call gets.
struct Passed {
    /// The struct before the dot.
    object: Option<VarId>,
    args: Vec<(VarId, Option<Borrow>)>,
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
    changing: &HashSet<FuncId>,
    errors: &mut Vec<Error>,
    rest: &mut Vec<Error>,
) {
    let function = &program.functions[id];
    let arrays = Arrays::new(program, function);
    for (place, instr) in instrs(function) {
        arrays.check_elements(instr, errors);
        arrays.check_owner(place, instr, errors);
        arrays.check_branch(instr, errors);
        arrays.check_changes(instr, changing, errors);
        arrays.check_call(instr, changing, errors);
        arrays.check_known(instr, rest);
    }
    arrays.check_results(errors);
    arrays.check_assignments(errors);
}

fn instrs(function: &Function) -> impl Iterator<Item = (Place, &Instr)> {
    let blocks = function.blocks.iter().enumerate();
    blocks.flat_map(|(id, block)| {
        let instrs = block.instrs.iter().enumerate();
        instrs.map(move |(i, instr)| ((id, i), instr))
    })
}

fn saved(name: &str) -> String {
    format!("`{name}` is borrowed, it cannot be saved: the array belongs to the caller")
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

    fn borrow(&self, id: VarId) -> Option<Borrow> {
        let mut borrows = self.function.borrows.iter();
        borrows
            .find(|(param, _)| *param == id)
            .map(|(_, kind)| *kind)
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
                InstrKind::Array(_) => {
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

    /// The borrowed parameter among the owners. `only_read` skips `borrow mut`.
    fn borrowed(&self, owners: &BTreeSet<VarId>, only_read: bool) -> Option<&str> {
        let mut owners = owners.iter();
        let found = owners.find(|owner| match self.borrow(**owner) {
            Some(Borrow::Read) => true,
            Some(Borrow::Mut) => !only_read,
            None => false,
        });
        found.map(|owner| self.name(*owner))
    }

    // Checks

    /// `[a, b]`: only numbers, `Bool` and structs can lie in an array.
    fn check_elements(&self, instr: &Instr, errors: &mut Vec<Error>) {
        let InstrKind::Array(items) = &instr.kind else {
            return;
        };
        for item in items {
            let error = match self.ty(*item) {
                Ty::Text => unsupported(self.span(*item, instr), "a string in an array"),
                Ty::Symbol => unsupported(self.span(*item, instr), "a symbol in an array"),
                Ty::Range => unsupported(self.span(*item, instr), "a range in an array"),
                Ty::Nil => unsupported(self.span(*item, instr), "`nil` in an array"),
                Ty::Array(_) => match self.borrowed(&self.roots(*item).owners, false) {
                    Some(name) => Error {
                        span: self.span(*item, instr),
                        message: saved(name),
                    },
                    None => unsupported(instr.span, "an array inside an array"),
                },
                _ => continue,
            };
            errors.push(error);
            return;
        }
        if let (true, Ty::Array(id)) = (items.is_empty(), self.ty(instr.target)) {
            let item = self.program.types.item(id);
            if !is_item(item) {
                let program = self.program;
                let ty = type_name(&program.classes, &program.enums, &program.types, item);
                let what = format!("elements of type `{ty}` in an array");
                errors.push(unsupported(instr.span, &what));
            }
        }
    }

    /// An array that is written to a variable must be a new one.
    fn check_owner(&self, place: Place, instr: &Instr, errors: &mut Vec<Error>) {
        let value = match &instr.kind {
            InstrKind::Copy(from) | InstrKind::Move(from) if self.has_name(instr.target) => *from,
            // What takes the value away for good. A field and a constant with an array are not
            // supported yet, there is an error about it already.
            InstrKind::SetField { value, .. }
            | InstrKind::SetName { value, .. }
            | InstrKind::SetConst(_, value) => {
                if self.is_array(*value)
                    && let Some(name) = self.borrowed(&self.roots(*value).owners, false)
                {
                    errors.push(Error {
                        span: self.span(*value, instr),
                        message: saved(name),
                    });
                }
                return;
            }
            _ => return,
        };
        if !self.is_array(value) {
            return;
        }
        if self.borrow(instr.target).is_some() {
            let name = self.name(instr.target);
            errors.push(Error {
                span: instr.span,
                message: format!("`{name}` is borrowed, another array cannot be assigned to it"),
            });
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
        if let Some(name) = self.borrowed(&owners, false) {
            let message = saved(name);
            errors.push(Error { span, message });
        } else {
            errors.push(self.second_owner(&owners, span));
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

    /// The array that `return` gives or that is the last line of a function with a result.
    fn check_results(&self, errors: &mut Vec<Error>) {
        for block in &self.function.blocks {
            let End::Return(value) = block.end else {
                continue;
            };
            if !self.is_array(value) || self.function.is_default {
                continue;
            }
            // Others are not supported at all: the signature tells about it.
            if let Some(name) = self.borrowed(&self.roots(value).owners, false)
                && let Some(made) = self.makers(value).last()
            {
                errors.push(Error {
                    span: made.span,
                    message: saved(name),
                });
            }
        }
    }

    /// Changes through `borrow` without `mut`.
    fn check_changes(&self, instr: &Instr, changing: &HashSet<FuncId>, errors: &mut Vec<Error>) {
        let mut owners = BTreeSet::new();
        match structs::inner(&instr.kind) {
            InstrKind::Binary {
                op: BinaryOp::Push,
                left: array,
                ..
            }
            | InstrKind::SetIndex { target: array, .. }
                if self.is_array(*array) =>
            {
                owners.extend(self.roots(*array).owners);
            }
            _ => {}
        }
        let change = structs::change(self.program, self.function, &instr.kind, changing);
        if let Some(change) = change {
            owners.extend(self.element_of(change.object));
        }
        if let Some(passed) = self.passed(&instr.kind) {
            for (arg, kind) in passed.args {
                if kind == Some(Borrow::Mut) && self.is_array(arg) {
                    owners.extend(self.roots(arg).owners);
                }
            }
        }
        let Some(name) = self.borrowed(&owners, true) else {
            return;
        };
        let owner = owners.iter().find(|owner| self.name(**owner) == name);
        let ty = owner.map_or(Ty::EMPTY, |owner| self.ty(*owner));
        let program = self.program;
        let ty = type_name(&program.classes, &program.enums, &program.types, ty);
        errors.push(Error {
            span: instr.span,
            message: format!(
                "`{name}` is borrowed only for reading, it cannot be changed here. To change it, \
                 write `{name} : borrow mut {ty}`"
            ),
        });
    }

    /// What a function of the program gets in this instruction.
    fn passed(&self, kind: &InstrKind) -> Option<Passed> {
        let zip = |params: &[MethodParam], args: &[VarId]| {
            let kinds = params.iter().map(|param| param.borrow);
            args.iter().copied().zip(kinds).collect()
        };
        let kind = structs::inner(kind);
        let class = |id: VarId| structs::class(self.program, self.ty(id));
        Some(match kind {
            InstrKind::Call { func, args, .. } if !Program::is_builtin(*func) => {
                let called = &self.program.functions[*func];
                let kind = |id| {
                    let mut borrows = called.borrows.iter();
                    borrows
                        .find(|(param, _)| *param == id)
                        .map(|(_, kind)| *kind)
                };
                Passed {
                    object: args.first().copied().filter(|_| structs::has_self(called)),
                    args: args
                        .iter()
                        .enumerate()
                        .map(|(i, arg)| (*arg, kind(i)))
                        .collect(),
                }
            }
            InstrKind::Method {
                receiver,
                args,
                written,
                ..
            } => {
                let found = structs::method(self.program, self.function, kind)?;
                let (_, class, Use::Method(method)) = found else {
                    return None;
                };
                Passed {
                    object: Some(*receiver),
                    args: self.arranged(&class.methods[method].params, args, written),
                }
            }
            InstrKind::Binary {
                op, left, right, ..
            } => {
                let (_, class) = class(*left)?;
                let method = own_operator(class, *op)?;
                Passed {
                    object: Some(*left),
                    args: zip(&method.params, &[*right]),
                }
            }
            InstrKind::Index { target, args, .. } => {
                let (_, class) = class(*target)?;
                Passed {
                    object: Some(*target),
                    args: zip(&class.method("[]")?.params, args),
                }
            }
            InstrKind::SetIndex { target, args, .. } => {
                let (_, class) = class(*target)?;
                Passed {
                    object: Some(*target),
                    args: zip(&class.method("[]=")?.params, args),
                }
            }
            _ => return None,
        })
    }

    fn arranged(
        &self,
        params: &[MethodParam],
        args: &[VarId],
        written: &Written,
    ) -> Vec<(VarId, Option<Borrow>)> {
        // If the arguments are wrong, there is an error about it already.
        let places = arrange(params, "", args.len(), written).unwrap_or_default();
        let given = params.iter().zip(places);
        let given = given.filter_map(|(param, arg)| Some((args[arg?], param.borrow)));
        given.collect()
    }

    /// One call cannot get an array twice if it changes it at least once. A method of an element
    /// uses the whole array.
    fn check_call(&self, instr: &Instr, changing: &HashSet<FuncId>, errors: &mut Vec<Error>) {
        let Some(passed) = self.passed(&instr.kind) else {
            return;
        };
        let mut used: Vec<(BTreeSet<VarId>, bool)> = Vec::new();
        if let Some(object) = passed.object {
            let change = structs::change(self.program, self.function, &instr.kind, changing);
            used.push((self.element_of(object), change.is_some()));
        }
        for (arg, kind) in passed.args {
            if self.is_array(arg) {
                used.push((self.roots(arg).owners, kind == Some(Borrow::Mut)));
            }
        }
        // The first use of each array and whether any of them changes it.
        let mut seen: HashMap<VarId, bool> = HashMap::new();
        for (owners, changes) in used {
            for owner in owners {
                let Some(before) = seen.get_mut(&owner) else {
                    seen.insert(owner, changes);
                    continue;
                };
                *before |= changes;
                if *before {
                    let name = self.name(owner);
                    errors.push(Error {
                        span: instr.span,
                        message: format!(
                            "this call uses `{name}` twice and changes it: an array that is \
                             being changed cannot be used in another way at the same time"
                        ),
                    });
                    return;
                }
            }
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
                let args = self.passed(kind).map(|passed| passed.args);
                let args = args.unwrap_or_default().into_iter();
                args.filter(|(arg, kind)| kind.is_some() && self.is_array(*arg))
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
        for (place, instr) in instrs(self.function) {
            if let InstrKind::Walk { items, .. } = &instr.kind
                && self.is_array(*items)
            {
                let mut owners = self.roots(*items).owners;
                owners.retain(|owner| assigned.contains(owner));
                if !owners.is_empty() {
                    self.look_in_loop(place, &owners, &mut wrong);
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
            && self.borrow(instr.target).is_none()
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
        (block, start): Place,
        owners: &BTreeSet<VarId>,
        wrong: &mut BTreeSet<Place>,
    ) {
        // `Walk` and `EndWalk` of one loop have the same place in the code.
        let span = self.function.blocks[block].instrs[start].span;
        let mut seen = HashSet::new();
        let mut queue = vec![(block, start + 1)];
        while let Some((block, start)) = queue.pop() {
            let mut ended = false;
            let instrs = self.function.blocks[block].instrs.iter().enumerate();
            for (i, instr) in instrs.skip(start) {
                if matches!(instr.kind, InstrKind::EndWalk) && instr.span == span {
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
