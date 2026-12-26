//! Puts the code of functions with a block right into the place of the call, together with the code
//! of the block. After that there are no calls with blocks: `break`, `next` and `return` are jumps.
//!
//! There is no recursion here: every piece of code waits in `queue` until its turn comes.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dzyga_syntax::Span;

use super::Copies;
use super::plan::{Argument, Count, Loaded, Plan, walks_after};
use crate::borrow::{rivals, same_twice};
use crate::changes::{after, inner};
use crate::names::SELF;
use crate::{
    BinaryOp, Block, BlockId, BlockSource, End, FuncId, Function, Inline, Inlined, Instr,
    InstrKind, Known, Program, Region, RegionId, RegionKind, Ty, Types, Var, VarId,
};

/// Code of a function can take the code of others inside, and those take others. Two calls of the
/// block in each of thirty functions would give a billion copies.
const MAX_CODE: usize = 100_000;

type FrameId = usize;
type ExitId = usize;

/// The code of one call or of one block.
struct Frame {
    loaded: Rc<Loaded>,
    known: Rc<Known>,
    /// Where its variables are now.
    vars: Vec<VarId>,
    /// Variables that disappear after the call. A parameter with an array is the array of the
    /// caller.
    own: Vec<bool>,
    /// Set for a block: the function or the block in whose text it is.
    around: Option<FrameId>,
    /// The text with the call of this function.
    caller: Option<FrameId>,
    /// The block passed to the function.
    block: Option<Bound>,
    /// Where `return` goes. `None` if it is the function itself.
    exit: Option<ExitId>,
    /// Where `break` goes.
    broken: Option<ExitId>,
    blocks: HashMap<BlockId, BlockId>,
    /// How many `for`s around the call are not over.
    walks: usize,
    /// The first of its regions and the one around.
    regions: (usize, Option<RegionId>),
    inlined: Inlined,
    /// Set for the library: nobody can see its text, so everything in it is at the call.
    site: Option<Span>,
    /// `dzyga run` does not count calls inside.
    is_free: bool,
    /// Values nobody needs.
    unread: Vec<bool>,
}

/// A block together with the variables around it.
#[derive(Clone)]
struct Bound {
    func: FuncId,
    around: FrameId,
    broken: ExitId,
    /// The call gives `nil` whatever the block gives.
    discard: bool,
}

/// The code after a call.
struct Exit {
    /// `None` if nobody needs the result.
    target: Option<VarId>,
    discard: bool,
    place: Place,
    to: Option<BlockId>,
}

/// Code of a frame that starts from this instruction.
#[derive(Clone, Copy)]
struct Place {
    frame: FrameId,
    block: BlockId,
    instr: usize,
    walks: usize,
}

struct Splice<'c, 'a> {
    copies: &'c mut Copies<'a>,
    host: FuncId,
    function: Function,
    frames: Vec<Frame>,
    exits: Vec<Exit>,
    queue: Vec<(Place, BlockId)>,
    size: usize,
    is_over: bool,
}

/// Replaces all calls in `plans` of this function.
pub fn splice(copies: &mut Copies, host: FuncId, known: Rc<Known>, loaded: Loaded) -> Function {
    let mut function = loaded.function.clone();
    function.blocks.clear();
    let count = function.vars.len();
    let mut splice = Splice {
        frames: vec![Frame {
            known,
            vars: (0..count).collect(),
            own: vec![true; count],
            around: None,
            caller: None,
            block: None,
            exit: None,
            broken: None,
            blocks: HashMap::new(),
            walks: 0,
            regions: (0, None),
            inlined: Inlined {
                func: loaded.from,
                ..Inlined::default()
            },
            site: None,
            is_free: false,
            unread: unread(&loaded.function, function.result != Ty::Nil),
            loaded: Rc::new(loaded),
        }],
        copies,
        host,
        function,
        exits: Vec::new(),
        queue: Vec::new(),
        size: 0,
        is_over: false,
    };
    splice.block(0, 0);
    while let Some((place, to)) = splice.queue.pop() {
        if splice.is_over {
            break;
        }
        splice.copy(place, to);
    }
    splice.finish()
}

impl Splice<'_, '_> {
    fn types(&self) -> &Types {
        self.copies.types()
    }

    fn ty(&self, id: VarId) -> Ty {
        self.function.vars[id].ty
    }

    fn var(&mut self, ty: Ty) -> VarId {
        self.function.vars.push(Var { name: None, ty });
        self.function.vars.len() - 1
    }

    fn new_block(&mut self, frame: FrameId) -> BlockId {
        self.function.blocks.push(Block {
            region: None,
            instrs: Vec::new(),
            end: End::Jump(0),
        });
        let inlined = self.frames[frame].inlined.clone();
        self.function.inlined.push(inlined);
        self.function.blocks.len() - 1
    }

    fn wait(&mut self, place: Place) -> BlockId {
        let id = self.new_block(place.frame);
        let frame = &self.frames[place.frame];
        let (first, around) = frame.regions;
        let region = frame.loaded.function.blocks[place.block].region;
        self.function.blocks[id].region = region.map(|region| region + first).or(around);
        self.queue.push((place, id));
        id
    }

    /// The new place of a block of this code.
    fn block(&mut self, frame: FrameId, block: BlockId) -> BlockId {
        if let Some(id) = self.frames[frame].blocks.get(&block) {
            return *id;
        }
        let of = &self.frames[frame];
        let id = self.wait(Place {
            frame,
            block,
            instr: 0,
            walks: of.walks + of.loaded.walks[block],
        });
        self.frames[frame].blocks.insert(block, id);
        id
    }

    fn after(&mut self, exit: ExitId) -> BlockId {
        if let Some(to) = self.exits[exit].to {
            return to;
        }
        let to = self.wait(self.exits[exit].place);
        self.exits[exit].to = Some(to);
        to
    }

    fn emit(&mut self, to: BlockId, target: VarId, kind: InstrKind, span: Span) {
        self.size += 1;
        let instr = Instr { target, kind, span };
        self.function.blocks[to].instrs.push(instr);
    }

    /// The text around `level` blocks.
    fn up(&self, mut frame: FrameId, level: usize) -> FrameId {
        for _ in 0..level {
            let around = self.frames[frame].around;
            frame = around.expect("the block is inside this code");
        }
        frame
    }

    /// The function whose text has this code.
    fn root(&self, mut frame: FrameId) -> FrameId {
        while let Some(around) = self.frames[frame].around {
            frame = around;
        }
        frame
    }

    /// The program never gets past the end of this block.
    fn stop(&mut self, to: BlockId) {
        let never = self.var(Ty::Never);
        self.function.blocks[to].end = End::Return(never);
    }

    fn copy(&mut self, place: Place, to: BlockId) {
        let Place { frame, block, .. } = place;
        let loaded = self.frames[frame].loaded.clone();
        let code = &loaded.function.blocks[block];
        let mut walks = place.walks;
        for (i, instr) in code.instrs.iter().enumerate().skip(place.instr) {
            let span = self.frames[frame].site.unwrap_or(instr.span);
            let next = Place {
                instr: i + 1,
                walks,
                ..place
            };
            match loaded.plans.get(&(block, i)) {
                Some(Some(plan)) => return self.call(plan, instr.target, span, next, to),
                // There is an error about it.
                Some(None) => return self.stop(to),
                None => {}
            }
            if let InstrKind::CallBlock { level, args, .. } = &instr.kind {
                return self.call_block(*level, args, instr.target, span, next, to);
            }
            self.instr(frame, instr, span, to);
            walks = walks_after(walks, instr);
            if leaves(&loaded.function, &instr.kind) {
                return self.stop(to);
            }
        }
        self.end(frame, &loaded, &code.end, walks, to);
    }

    /// An ordinary instruction with its variables in new places.
    fn instr(&mut self, frame: FrameId, instr: &Instr, span: Span, to: BlockId) {
        let is_unread = self.frames[frame].unread[instr.target];
        if is_unread && matches!(instr.kind, InstrKind::Copy(_) | InstrKind::Move(_)) {
            return;
        }
        let target = self.frames[frame].vars[instr.target];
        let mut kind = instr.kind.clone();
        let vars = &self.frames[frame].vars;
        kind.each_var(&mut |id| *id = vars[*id]);
        if let InstrKind::SetOuter(outer, value) = kind {
            let around = self.up(frame, outer.level);
            let var = self.frames[around].vars[outer.var];
            self.emit(to, var, InstrKind::Move(value), span);
            kind = InstrKind::Nil;
            if is_unread {
                return;
            }
        }
        let read = match &mut kind {
            InstrKind::Place(read) => &mut **read,
            kind => kind,
        };
        if let InstrKind::Outer(outer) = *read {
            let around = self.up(frame, outer.level);
            *read = InstrKind::Copy(self.frames[around].vars[outer.var]);
        }
        // The library says `Array(Int)`, but it can be a range.
        if let InstrKind::Copy(from) | InstrKind::Move(from) = read
            && self.function.vars[*from].ty == Ty::Range
            && matches!(self.function.vars[target].ty, Ty::Array(_))
        {
            self.function.vars[target].ty = Ty::Range;
        }
        self.emit(to, target, kind, span);
    }

    fn end(&mut self, frame: FrameId, loaded: &Loaded, end: &End, walks: usize, to: BlockId) {
        let var = |id: &VarId| self.frames[frame].vars[*id];
        let new = match end {
            End::Jump(next) => End::Jump(self.block(frame, *next)),
            End::JumpOut(next) => End::JumpOut(self.block(frame, *next)),
            End::Branch { condition, yes, no } => {
                if loaded.function.vars[*condition].ty == Ty::Never {
                    return self.stop(to);
                }
                End::Branch {
                    condition: var(condition),
                    yes: self.block(frame, *yes),
                    no: self.block(frame, *no),
                }
            }
            End::Return(value) => match self.frames[frame].exit {
                None => End::Return(var(value)),
                Some(exit) => return self.leave(exit, frame, *value, frame, walks, to),
            },
            End::Break(value) => match self.frames[frame].broken {
                None => End::Break(var(value)),
                Some(exit) => return self.leave(exit, frame, *value, frame, walks, to),
            },
            End::ReturnOuter(value) => {
                let root = self.root(frame);
                match self.frames[root].exit {
                    None => End::Return(var(value)),
                    Some(exit) => return self.leave(exit, frame, *value, root, walks, to),
                }
            }
            // Errors are not supported, and there is a message about it.
            End::ReturnOut(value) => End::ReturnOut(var(value)),
            End::Raise(value) => End::Raise(var(value)),
            End::Resume => End::Resume,
        };
        self.function.blocks[to].end = new;
    }

    /// Goes to the code after a call. `last` is the last of the texts around that ends here.
    fn leave(
        &mut self,
        exit: ExitId,
        frame: FrameId,
        value: VarId,
        last: FrameId,
        walks: usize,
        to: BlockId,
    ) {
        let instrs = self.function.blocks[to].instrs.last();
        let span = instrs.map(|instr| instr.span);
        let after = self.exits[exit].place;
        let span = span.unwrap_or_else(|| self.call_span(after));
        let from = self.frames[frame].vars[value];
        if self.ty(from) == Ty::Never {
            let never = self.var(Ty::Never);
            self.emit(to, never, InstrKind::Copy(from), span);
            return self.stop(to);
        }
        for _ in after.walks..walks {
            let nil = self.var(Ty::Nil);
            self.emit(to, nil, InstrKind::EndWalk, span);
        }
        let Exit {
            target, discard, ..
        } = self.exits[exit];
        if let Some(target) = target
            && self.ty(target) != Ty::Never
        {
            let kind = if discard || self.ty(target) == Ty::Nil {
                InstrKind::Nil
            } else if matches!(self.ty(from), Ty::Array(_))
                && let Some(var) = self.dying(frame, value, last)
            {
                InstrKind::Inline(Inline::Take(var))
            } else {
                if self.ty(from) == Ty::Range && matches!(self.ty(target), Ty::Array(_)) {
                    self.function.vars[target].ty = Ty::Range;
                }
                InstrKind::Copy(from)
            };
            self.emit(to, target, kind, span);
        }
        let next = self.after(exit);
        self.function.blocks[to].end = End::Jump(next);
    }

    /// The place of the call before this code.
    fn call_span(&self, place: Place) -> Span {
        let frame = &self.frames[place.frame];
        let code = &frame.loaded.function.blocks[place.block];
        frame.site.unwrap_or(code.instrs[place.instr - 1].span)
    }

    /// The variable with this array, if it is not needed after leaving the texts from `frame` to
    /// `last`.
    fn dying(&self, mut frame: FrameId, mut value: VarId, last: FrameId) -> Option<VarId> {
        let mut seen = HashSet::new();
        let mut is_gone = true;
        loop {
            let of = &self.frames[frame];
            let function = &of.loaded.function;
            if function.vars[value].name.is_some() {
                return (is_gone && of.own[value]).then(|| of.vars[value]);
            }
            if !seen.insert((frame, value)) {
                return None;
            }
            let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
            let mut makers = instrs.filter(|instr| instr.target == value);
            let (made, None) = (makers.next()?, makers.next()) else {
                return None;
            };
            value = match inner(&made.kind) {
                InstrKind::Copy(from) | InstrKind::Move(from) => *from,
                InstrKind::Binary {
                    op: BinaryOp::Push,
                    left,
                    ..
                } => *left,
                InstrKind::Outer(outer) => {
                    for _ in 0..outer.level {
                        is_gone &= frame != last;
                        frame = self.frames[frame].around?;
                    }
                    outer.var
                }
                _ => return None,
            };
        }
    }

    /// `next` is the code after the call.
    fn call(&mut self, plan: &Plan, target: VarId, span: Span, next: Place, to: BlockId) {
        let frame = next.frame;
        let given = plan.args.iter().filter_map(|arg| match arg {
            Argument::Given(id) => Some(self.frames[frame].vars[*id]),
            _ => None,
        });
        let given: Vec<VarId> = given.collect();
        if let Some(never) = given.iter().find(|id| self.ty(**id) == Ty::Never) {
            let nowhere = self.var(Ty::Never);
            self.emit(to, nowhere, InstrKind::Copy(*never), span);
            return self.stop(to);
        }
        if self.is_endless(plan.func, frame) {
            let name = self.copies.program.functions[plan.func].name.clone();
            let what = format!("`{name}` calls itself with a block");
            self.copies.error(span, &what);
            self.is_over = true;
            return;
        }
        if self.size > MAX_CODE {
            let what = "too many calls with blocks inside each other here";
            self.copies.error(span, what);
            self.is_over = true;
            return;
        }
        if let Some((name, items, count)) = &plan.check {
            let vars = &self.frames[frame].vars;
            let check = Inline::Check {
                name: name.clone(),
                items: vars[*items],
                count: count.map(|count| vars[count]),
            };
            let nil = self.var(Ty::Nil);
            self.emit(to, nil, InstrKind::Inline(check), span);
        }
        let site = self.copies.is_library(plan.func).then_some(span);
        let loaded = self
            .copies
            .load(plan.func, &plan.known, plan.shape, self.host, site);
        self.check_shared(plan, frame, span, to);
        let exit = self.exit(frame, target, false, next);
        let block = match &plan.block {
            Some(BlockSource::Code(func)) => Some(Bound {
                func: *func,
                around: frame,
                broken: exit,
                discard: false,
            }),
            Some(BlockSource::Own { level, discard }) => {
                let block = self.frames[self.up(frame, *level)].block.clone();
                block.map(|block| Bound {
                    discard: block.discard || *discard,
                    ..block
                })
            }
            _ => None,
        };
        let is_free = self.frames[frame].is_free || plan.count != Count::One;
        let is_counted = !is_free;
        let waits = plan.count == Count::Compares;
        let around = &self.frames[frame].inlined;
        let inlined = Inlined {
            depth: around.depth + usize::from(is_counted || waits),
            func: plan.func,
            blames: Some(span),
            start: around.start.or(Some(span)),
            method: site.and(match &*self.copies.program.functions[plan.func].name {
                "sum" => Some("sum"),
                _ => None,
            }),
        };
        let new = Frame {
            known: plan.known.clone(),
            around: None,
            caller: Some(frame),
            block,
            exit: Some(exit),
            broken: None,
            inlined,
            site,
            is_free,
            ..self.frame(loaded, exit, next.walks)
        };
        let args = &plan.args;
        self.enter(new, args, frame, is_counted, span, to);
    }

    /// Nobody calls this function any more, so its arguments are checked before its code.
    fn check_shared(&mut self, plan: &Plan, frame: FrameId, span: Span, to: BlockId) {
        let program = self.copies.program;
        let function = &program.functions[plan.func];
        for (first, second) in rivals(function) {
            let args = [first, second].map(|param| match plan.args.get(param) {
                Some(Argument::Given(arg)) => Some(self.frames[frame].vars[*arg]),
                _ => None,
            });
            let [Some(a), Some(b)] = args else { continue };
            if ![a, b].iter().all(|id| matches!(self.ty(*id), Ty::Array(_))) {
                continue;
            }
            let reason = same_twice(program, plan.func, (first, second), "the same array").into();
            let args = [a, b];
            let nil = self.var(Ty::Nil);
            let check = Inline::Apart { args, reason };
            self.emit(to, nil, InstrKind::Inline(check), span);
        }
    }

    fn call_block(
        &mut self,
        level: usize,
        args: &[VarId],
        target: VarId,
        span: Span,
        next: Place,
        to: BlockId,
    ) {
        let frame = next.frame;
        let vars = &self.frames[frame].vars;
        let never = args.iter().map(|id| vars[*id]);
        let never = never.clone().find(|id| self.ty(*id) == Ty::Never);
        if let Some(never) = never {
            let nowhere = self.var(Ty::Never);
            self.emit(to, nowhere, InstrKind::Copy(never), span);
            return self.stop(to);
        }
        let Some(block) = self.frames[self.up(frame, level)].block.clone() else {
            // The call without a block has an error.
            return self.stop(to);
        };
        let around = &self.frames[block.around];
        let (known, site) = (around.known.clone(), around.site);
        let (func, blames) = (around.inlined.func, around.inlined.blames);
        let loaded = self.copies.load(block.func, &known, None, self.host, site);
        let exit = self.exit(frame, target, block.discard, next);
        let current = &self.frames[frame];
        let (is_free, inlined) = (current.is_free, &current.inlined);
        let inlined = Inlined {
            depth: inlined.depth + usize::from(!is_free),
            func,
            blames,
            start: inlined.start,
            method: None,
        };
        let new = Frame {
            known,
            around: Some(block.around),
            caller: None,
            block: None,
            exit: Some(exit),
            broken: Some(block.broken),
            inlined,
            site,
            is_free,
            ..self.frame(loaded, exit, next.walks)
        };
        let args: Vec<_> = args.iter().map(|arg| Argument::Given(*arg)).collect();
        self.enter(new, &args, frame, !is_free, span, to);
    }

    fn exit(&mut self, frame: FrameId, target: VarId, discard: bool, place: Place) -> ExitId {
        let of = &self.frames[frame];
        self.exits.push(Exit {
            target: (!of.unread[target]).then(|| of.vars[target]),
            discard,
            place,
            to: None,
        });
        self.exits.len() - 1
    }

    /// A frame that does not know yet whose code this is.
    fn frame(&self, loaded: Rc<Loaded>, exit: ExitId, walks: usize) -> Frame {
        let Exit {
            target, discard, ..
        } = self.exits[exit];
        let is_read = target.is_some_and(|target| self.ty(target) != Ty::Nil) && !discard;
        Frame {
            unread: unread(&loaded.function, is_read),
            known: Rc::default(),
            vars: Vec::new(),
            own: Vec::new(),
            around: None,
            caller: None,
            block: None,
            exit: None,
            broken: None,
            blocks: HashMap::new(),
            walks,
            regions: (0, None),
            inlined: Inlined::default(),
            site: None,
            is_free: false,
            loaded,
        }
    }

    /// Gives parameters their values and goes to the code of the frame.
    fn enter(
        &mut self,
        mut new: Frame,
        args: &[Argument],
        caller: FrameId,
        is_counted: bool,
        span: Span,
        to: BlockId,
    ) {
        let loaded = new.loaded.clone();
        let function = &loaded.function;
        let first = self.function.regions.len();
        let around = self.function.blocks[to].region;
        new.regions = (first, around);
        // Regions are errors except for conditions of contracts, which need no places.
        let regions = function.regions.iter().map(|region| Region {
            outer: region.outer.map(|outer| outer + first).or(around),
            kind: match region.kind {
                RegionKind::Rescue { .. } => RegionKind::Rescue {
                    error: 0,
                    handler: 0,
                },
                RegionKind::Finally { .. } => RegionKind::Finally { body: 0 },
                kind => kind,
            },
            span: new.site.unwrap_or(region.span),
            ..region.clone()
        });
        self.function.regions.extend(regions);

        for (id, var) in function.vars.iter().enumerate() {
            let given = match args.get(id) {
                Some(Argument::Given(arg)) if id < function.params => {
                    let arg = self.frames[caller].vars[*arg];
                    is_shared(function, id, &loaded.assigned).then_some(arg)
                }
                _ => None,
            };
            if let Some(arg) = given {
                self.put_item(arg, var.ty);
            }
            new.own.push(given.is_none());
            new.vars.push(given.unwrap_or_else(|| {
                self.function.vars.push(var.clone());
                self.function.vars.len() - 1
            }));
        }
        let id = self.frames.len();
        self.frames.push(new);
        let start = self.new_block(id);
        self.function.blocks[start].region = around;
        self.function.blocks[to].end = End::Jump(start);
        if is_counted {
            let nil = self.var(Ty::Nil);
            self.emit(start, nil, InstrKind::Inline(Inline::Enter), span);
        }
        for (i, arg) in args.iter().enumerate().take(function.params) {
            let param = self.frames[id].vars[i];
            let kind = match arg {
                Argument::Given(arg) => {
                    let from = self.frames[caller].vars[*arg];
                    if from == param {
                        continue;
                    }
                    InstrKind::Copy(from)
                }
                Argument::Default(func) => {
                    let called = &self.copies.program.functions[*func];
                    // A copy of the function has its own type of the result.
                    let known = self.frames[id].known.clone();
                    let written = self.copies.origin(*func).unwrap_or(called);
                    let ty = known.replace(self.types(), written.result);
                    let value = self.var(ty);
                    let call = InstrKind::Call {
                        func: *func,
                        args: self.frames[id].vars[..i].to_vec(),
                        block: None,
                    };
                    self.emit(start, value, call, span);
                    InstrKind::Copy(value)
                }
                Argument::Zero(Ty::Float) => InstrKind::Float(0.0),
                Argument::Zero(_) => InstrKind::Int(0),
            };
            self.emit(start, param, kind, span);
        }
        let next = self.block(id, 0);
        self.function.blocks[start].end = End::Jump(next);
    }

    /// `[]` gets the type of the parameter.
    fn put_item(&mut self, arg: VarId, ty: Ty) {
        if let (Ty::Array(given), Ty::Array(_)) = (self.ty(arg), ty)
            && self.types().item(given) == Ty::Never
            && self.function.vars[arg].name.is_none()
        {
            self.function.vars[arg].ty = ty;
        }
    }

    /// Whether the function calls itself: its code would have no end.
    fn is_endless(&self, func: FuncId, frame: FrameId) -> bool {
        let mut frame = Some(frame);
        while let Some(caller) = frame {
            let root = &self.frames[self.root(caller)];
            if root.loaded.from == func && !Program::is_builtin(func) {
                return true;
            }
            frame = root.caller;
        }
        false
    }

    fn finish(self) -> Function {
        let mut texts: HashSet<FuncId> = HashSet::new();
        for frame in &self.frames {
            texts.insert(frame.loaded.from);
        }
        let mut function = self.function;
        // Variables that nobody writes have no value.
        let mut written = vec![false; function.vars.len()];
        written[..function.params].fill(true);
        for instr in function.blocks.iter().flat_map(|block| &block.instrs) {
            written[instr.target] = true;
        }
        for (var, written) in function.vars.iter_mut().zip(written) {
            if !written {
                var.ty = Ty::Never;
            }
        }
        self.copies.texts.push((self.host, texts));
        function
    }
}

/// Whether the parameter is the value of the caller itself and not a copy.
fn is_shared(function: &Function, param: VarId, assigned: &[VarId]) -> bool {
    if assigned.contains(&param) {
        return false;
    }
    let var = &function.vars[param];
    let is_self = param == 0 && var.name.as_deref() == Some(SELF);
    let is_borrowed = function.borrows.iter().any(|(id, _)| *id == param);
    // Nobody can change a range, and in the library its parameter is called an array.
    match var.ty {
        Ty::Array(_) => true,
        Ty::Struct(_) => is_self || is_borrowed,
        Ty::Range => function.name != "<block>" && var.name.is_none(),
        _ => false,
    }
}

/// Values of the function that nobody reads. `is_read` is about its result.
fn unread(function: &Function, is_read: bool) -> Vec<bool> {
    let mut unread: Vec<bool> = function.vars.iter().map(|var| var.name.is_none()).collect();
    for block in &function.blocks {
        match &block.end {
            End::Return(value) if !is_read => _ = value,
            End::Return(value)
            | End::ReturnOut(value)
            | End::Break(value)
            | End::ReturnOuter(value)
            | End::Raise(value)
            | End::Branch {
                condition: value, ..
            } => unread[*value] = false,
            End::Jump(_) | End::JumpOut(_) | End::Resume => {}
        }
    }
    loop {
        let mut changed = false;
        for instr in function.blocks.iter().flat_map(|block| &block.instrs) {
            let is_copy = matches!(instr.kind, InstrKind::Copy(_) | InstrKind::Move(_));
            if is_copy && unread[instr.target] {
                continue;
            }
            for id in instr.kind.uses() {
                changed |= std::mem::replace(&mut unread[id], false);
            }
        }
        if !changed {
            return unread;
        }
    }
}

/// Whether the program never goes past this instruction.
fn leaves(function: &Function, kind: &InstrKind) -> bool {
    let kind = inner(kind);
    match kind {
        InstrKind::Panic(_)
        | InstrKind::Wrong(..)
        | InstrKind::Exit(_)
        | InstrKind::Broken(_)
        | InstrKind::NoBranch { .. } => true,
        // The type here is the one after the branches.
        InstrKind::IsLiteral { .. }
        | InstrKind::InRange { .. }
        | InstrKind::IsVariant { .. }
        | InstrKind::IsClass { .. }
        | InstrKind::IsError { .. } => false,
        kind => {
            let mut uses = kind.uses().into_iter();
            uses.any(|id| function.vars[id].ty == Ty::Never)
        }
    }
}

/// How many instructions of each block the program can get to.
pub fn alive(function: &Function) -> Vec<usize> {
    let mut alive = vec![0; function.blocks.len()];
    let mut seen = vec![false; function.blocks.len()];
    let mut queue = vec![0];
    while let Some(id) = queue.pop() {
        if id >= seen.len() || std::mem::replace(&mut seen[id], true) {
            continue;
        }
        let block = &function.blocks[id];
        let mut instrs = block.instrs.iter();
        let last = instrs.position(|instr| leaves(function, &instr.kind));
        alive[id] = last.map_or(block.instrs.len(), |last| last + 1);
        if last.is_none() {
            queue.extend(after(&block.end));
        }
        // An error can go there from any place.
        let regions = function.regions.iter();
        queue.extend(regions.filter_map(|region| match region.kind {
            RegionKind::Rescue { handler, .. } => Some(handler),
            RegionKind::Finally { body } => Some(body),
            _ => None,
        }));
    }
    alive
}
