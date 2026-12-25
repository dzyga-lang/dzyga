//! What the block of `parallel_map` cannot do. Each call of the block works with copies, so a change
//! of something outside would be lost, and there is nobody to give a `break` or a `return` to.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dzyga_syntax::ast::ClassKind;
use dzyga_syntax::{Error, Span};

use crate::borrow::passed;
use crate::changes::{change, inner};
use crate::methods::without_super;
use crate::names::SELF;
use crate::{
    BinaryOp, BlockSource, End, FuncId, Function, Instr, InstrKind, OuterVar, Program, SpreadCall,
    Ty, VarId,
};

/// The name of the method.
pub const PARALLEL_MAP: &str = "parallel_map";
/// The name of its only argument.
pub const LIMIT: &str = "limit";

/// What the call must look like.
pub const NEEDS_LIMIT: &str = "`parallel_map` needs to know how many blocks can run at once, \
                               write `parallel_map(limit: 10) { ... }`";

/// The error about `break` and `return` in the block.
pub fn no_leaving(word: &str) -> String {
    format!(
        "`{word}` is not allowed in the block of `parallel_map`: other calls of the block may be \
         running. To end only this call, write `next`"
    )
}

/// Something that the block cannot do.
pub struct Fault {
    /// `None` for `break` and `return`: the errors before the run know the place themselves.
    pub span: Option<Span>,
    pub message: String,
    /// Set if the type of an outer variable is not known: it is a fault only if this value is there.
    pub only_if: Option<(OuterVar, Suspect)>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Suspect {
    /// `x << 2` changes anything except a number.
    NotNumber,
    /// `x.name = 2` changes the variable itself only if a struct lies there.
    Struct,
}

/// What a value without a name is, if it comes from outside.
#[derive(Clone)]
struct Outside {
    /// How the program calls it.
    name: Rc<str>,
    is_self: bool,
    var: Option<OuterVar>,
}

/// One function on the way from the block to the code inside it.
struct Level {
    func: FuncId,
    outside: HashMap<VarId, Outside>,
}

struct Search<'a> {
    program: &'a Program,
    /// The functions that change their `self`, if there is somebody to ask.
    changing: Option<&'a HashSet<FuncId>>,
    faults: Vec<Fault>,
}

/// Everything wrong with this block, or with a lambda that stands in its place or is called in it.
pub fn faults(program: &Program, func: FuncId, changing: Option<&HashSet<FuncId>>) -> Vec<Fault> {
    let mut search = Search {
        program,
        changing,
        faults: Vec::new(),
    };
    let function = &program.functions[func];
    if function.outer.is_some() {
        search.walk(&mut Vec::new(), func, HashMap::new());
        return search.faults;
    }
    let cells = 0..function.cells;
    let cells = cells.map(|cell| (cell, search.named(function, cell, None)));
    let cells: HashMap<_, _> = cells.collect();
    if is_of_actor(program, function) && cells.values().any(|cell| cell.is_self) {
        let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
        let span = instrs.map(|instr| instr.span).next();
        search.tell(span, own_actor());
    }
    search.walk(&mut Vec::new(), func, cells);
    search.faults
}

/// The variables around the block that it reads itself or in the blocks inside it.
pub fn reads(program: &Program, func: FuncId) -> Vec<OuterVar> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut queue = vec![(func, 0)];
    while let Some((func, depth)) = queue.pop() {
        for instr in instrs(&program.functions[func]) {
            if let InstrKind::Outer(from) = inner(&instr.kind)
                && let Some(level) = from.level.checked_sub(depth).filter(|level| *level > 0)
                && seen.insert((level, from.var))
            {
                let var = from.var;
                found.push(OuterVar { level, var });
            }
            if let Some(BlockSource::Code(inside)) = instr.kind.block() {
                queue.push((*inside, depth + 1));
            }
        }
    }
    found
}

/// Errors in the blocks of all calls of `parallel_map`, in the functions from this number.
pub fn check(program: &Program, first: FuncId, changing: &HashSet<FuncId>) -> Vec<Error> {
    let mut errors = Vec::new();
    for function in &program.functions[first..] {
        for instr in instrs(function) {
            let Some(block) = parallel_block(program, function, &instr.kind) else {
                continue;
            };
            let func = match block {
                BlockSource::Code(func) => Some(*func),
                BlockSource::Value { value, .. } => {
                    // `&->(x : Int) { ... }`
                    let mut made = instrs(function).filter(|instr| instr.target == *value);
                    made.find_map(|instr| match &instr.kind {
                        InstrKind::Lambda { func, .. } => Some(*func),
                        _ => None,
                    })
                }
                BlockSource::Own { .. } => None,
            };
            let found = func.map(|func| faults(program, func, Some(changing)));
            errors.extend(found.into_iter().flatten().filter_map(|fault| {
                let is_sure = fault.only_if.is_none();
                let (span, message) = (fault.span.filter(|_| is_sure)?, fault.message);
                Some(Error { span, message })
            }));
        }
    }
    errors
}

/// The block of this call, if it is `parallel_map` of a collection.
fn parallel_block<'a>(
    program: &Program,
    function: &Function,
    kind: &'a InstrKind,
) -> Option<&'a BlockSource> {
    let (receiver, name) = match kind {
        InstrKind::Method { receiver, name, .. } => (*receiver, name),
        InstrKind::Spread(spread) => match &spread.call {
            SpreadCall::Method { receiver, name, .. } => (*receiver, name),
            _ => return None,
        },
        _ => return None,
    };
    if without_super(name) != PARALLEL_MAP {
        return None;
    }
    let ty = function.vars[receiver].ty;
    let is_ready = match ty.class() {
        Some(id) => **name != *PARALLEL_MAP || program.classes[id].has_library(name),
        None => matches!(ty, Ty::Array(_) | Ty::Set(_) | Ty::Range),
    };
    kind.block().filter(|_| is_ready)
}

fn instrs(function: &Function) -> impl Iterator<Item = &Instr> {
    function.blocks.iter().flat_map(|block| &block.instrs)
}

fn is_of_actor(program: &Program, function: &Function) -> bool {
    let class = function.class.map(|id| &program.classes[id]);
    class.is_some_and(|class| class.kind == ClassKind::Actor)
}

fn own_actor() -> String {
    "the block of `parallel_map` cannot use `self` of an actor, its fields and methods: the actor \
     waits for the block. Put what the block needs into a variable before the call"
        .into()
}

fn lost(name: &str) -> String {
    format!(
        "the block of `parallel_map` works with copies, so it cannot change `{name}` outside of it. \
         Return the value from the block"
    )
}

fn foreign() -> String {
    "the block of `parallel_map` cannot use the block of the function around: `return` and `break` \
     in it have nowhere to go. Take a lambda instead of a block"
        .into()
}

impl Search<'_> {
    fn tell(&mut self, span: Option<Span>, message: String) {
        self.faults.push(Fault {
            span,
            message,
            only_if: None,
        });
    }

    fn suspect(&mut self, span: Option<Span>, to: &Outside, what: Suspect) {
        // A field of `self` has no variable to look at.
        if let Some(var) = to.var {
            self.faults.push(Fault {
                span,
                message: lost(&to.name),
                only_if: Some((var, what)),
            });
        }
    }

    fn named(&self, function: &Function, id: VarId, var: Option<OuterVar>) -> Outside {
        let name = function.vars[id].name.as_deref();
        let name: Rc<str> = name.unwrap_or("a value").into();
        Outside {
            is_self: *name == *SELF,
            name,
            var,
        }
    }

    /// `around` are the functions from the block to the one that has `func` inside.
    fn walk(&mut self, around: &mut Vec<Level>, func: FuncId, outside: HashMap<VarId, Outside>) {
        let program = self.program;
        let function = &program.functions[func];
        around.push(Level { func, outside });
        for block in &function.blocks {
            for instr in &block.instrs {
                self.instr(around, function, instr);
            }
            let is_block = program.functions[around[0].func].outer.is_some();
            let word = match block.end {
                End::Break(_) if is_block && around.len() == 1 => "break",
                End::ReturnOuter(_) if is_block => "return",
                _ => continue,
            };
            self.tell(None, no_leaving(word));
        }
        around.pop();
    }

    fn instr(&mut self, around: &mut Vec<Level>, function: &Function, instr: &Instr) {
        let program = self.program;
        let span = Some(instr.span);
        let kind = inner(&instr.kind);
        let known = |id: VarId| around[around.len() - 1].outside.get(&id).cloned();
        let is_struct = |id: VarId| matches!(function.vars[id].ty, Ty::Struct(_));

        // What is read here.
        let read = match kind {
            InstrKind::Outer(from) => {
                let read = self.outer(around, *from);
                let is_actor = from.level >= around.len()
                    && read.as_ref().is_some_and(|read| read.is_self)
                    && is_of_actor(program, function);
                if is_actor {
                    self.tell(span, own_actor());
                }
                read.filter(|_| !is_actor)
            }
            InstrKind::Copy(from) | InstrKind::Load(from) => known(*from),
            InstrKind::Field { object, .. }
            | InstrKind::ParentPlace { object, .. }
            | InstrKind::Member { object, .. } => known(*object).and_then(|from| {
                let name = match kind {
                    _ if !from.is_self => return Some(from).filter(|_| is_struct(*object)),
                    InstrKind::Field { class, field, .. }
                    | InstrKind::ParentPlace { class, field, .. } => {
                        program.classes[*class].fields[*field].name.clone()
                    }
                    InstrKind::Member { name, .. } => name.clone(),
                    _ => return None,
                };
                Some(Outside {
                    name,
                    is_self: false,
                    var: None,
                })
            }),
            _ => None,
        };
        if let Some(read) = read
            && function.vars[instr.target].name.is_none()
        {
            let last = around.last_mut().expect("the function is there");
            last.outside.insert(instr.target, read);
        }

        // What is changed.
        let known = |id: VarId| around[around.len() - 1].outside.get(&id).cloned();
        let changed = match kind {
            InstrKind::SetOuter(to, _) => self.outer(around, *to).map(|to| to.name),
            InstrKind::Store { cell, .. } => known(*cell).map(|to| to.name),
            InstrKind::SetField {
                object,
                class,
                field,
                ..
            } => known(*object).and_then(|to| {
                let field = &program.classes[*class].fields[*field].name;
                if to.is_self {
                    Some(field.clone())
                } else {
                    if !function.vars[*object].ty.is_known() {
                        self.suspect(span, &to, Suspect::Struct);
                    }
                    Some(to.name).filter(|_| is_struct(*object))
                }
            }),
            InstrKind::SetName { object, name, .. } => known(*object).and_then(|to| {
                if to.is_self {
                    Some(name.clone())
                } else {
                    if !function.vars[*object].ty.is_known() {
                        self.suspect(span, &to, Suspect::Struct);
                    }
                    Some(to.name).filter(|_| is_struct(*object))
                }
            }),
            InstrKind::SetIndex { target, .. } => known(*target).map(|to| to.name),
            InstrKind::Binary {
                op: BinaryOp::Push,
                left,
                ..
            } => match (known(*left), function.vars[*left].ty) {
                (Some(to), Ty::Unknown | Ty::Dynamic) => {
                    self.suspect(span, &to, Suspect::NotNumber);
                    None
                }
                (_, Ty::Int) => None,
                (to, _) => to.map(|to| to.name),
            },
            _ => {
                let found = self
                    .changing
                    .and_then(|changing| change(program, function, &instr.kind, changing));
                let found = found.filter(|found| is_struct(found.object));
                let to = found.and_then(|found| known(found.object));
                to.filter(|to| !to.is_self).map(|to| to.name)
            }
        };
        if let Some(name) = changed {
            self.tell(span, lost(&name));
        }

        let args = passed(program, function, kind).unwrap_or_default().args;
        for arg in args.iter().filter(|arg| arg.is_lent()) {
            if let Some(to) = known(arg.var).filter(|to| !to.is_self) {
                self.tell(span, lost(&to.name));
            }
        }

        // What is run.
        let calls = match kind {
            InstrKind::CallBlock { level, .. } => Some(*level),
            InstrKind::Spread(spread) => match spread.call {
                SpreadCall::Block { level } => Some(level),
                _ => None,
            },
            _ => None,
        };
        let passes = match kind.block() {
            Some(BlockSource::Own { level, .. }) => Some(*level),
            _ => None,
        };
        if [calls, passes].iter().flatten().any(|level| {
            *level >= around.len() && program.functions[around[0].func].outer.is_some()
        }) {
            self.tell(span, foreign());
        }
        if let InstrKind::Lambda { func, cells } = kind {
            let cells = cells.iter().enumerate();
            let cells = cells.filter_map(|(i, cell)| Some((i, known(*cell)?)));
            let cells = cells.collect();
            self.lambda(*func, cells);
        }
        if let Some(BlockSource::Code(inside)) = kind.block() {
            self.walk(around, *inside, HashMap::new());
        }
    }

    /// A lambda does not see the blocks around it, only its cells.
    fn lambda(&mut self, func: FuncId, cells: HashMap<VarId, Outside>) {
        self.walk(&mut Vec::new(), func, cells);
    }

    /// The variable around a language block, if it is outside of `parallel_map`.
    fn outer(&self, around: &[Level], from: OuterVar) -> Option<Outside> {
        let last = around.len() - 1;
        if let Some(place) = last.checked_sub(from.level) {
            return around[place].outside.get(&from.var).cloned();
        }
        let program = self.program;
        let mut func = around[last].func;
        for _ in 0..from.level {
            let outer = program.functions[func].outer;
            func = outer.expect("the block is inside this code");
        }
        let var = OuterVar {
            level: from.level - last,
            var: from.var,
        };
        Some(self.named(&program.functions[func], from.var, Some(var)))
    }
}
