//! Code that must change nothing: a condition after `if` in an `in` branch, a contract and everything
//! they call.
//! It does not matter whether the program gets to a change.
//!
//! The same walk finds what the block of `update` of a shared table cannot do, see `updates`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use dzyga_syntax::ast::ClassKind;
use dzyga_syntax::{Error, Span};

use crate::changes::inner;
use crate::contracts::shown_name;
use crate::ir::extended_types;
use crate::lower::{UPDATE, split_bang};
use crate::methods::without_super;
use crate::names::{ASYNC, AWAIT, ON_START, SELF, WITHIN};
use crate::types::{SEND, own_operator};
use crate::{
    BinaryOp, BlockSource, ClassId, FuncId, Function, Instr, InstrKind, OuterVar, Program,
    SpreadCall, Ty, VarId, inherits,
};

/// How many types to look at inside one type.
const MAX_TYPES: usize = 1000;

/// A function, and whether its `self` is a new object nobody has seen yet.
type Node = (FuncId, bool);

/// A function that does something and what it does: "prints".
type Blame = (FuncId, String);

/// What one instruction does.
#[derive(Default)]
struct Step {
    does: Option<String>,
    calls: Vec<Node>,
}

/// The functions that the code calls.
#[derive(Default)]
struct Calls {
    does: HashMap<Node, Blame>,
    /// Who calls each function.
    callers: HashMap<Node, Vec<Node>>,
}

struct Purity<'a> {
    program: &'a Program,
    rule: Rule,
    /// The instructions that write each variable of each function.
    made: Vec<HashMap<VarId, Vec<&'a Instr>>>,
    /// Where each language block and lambda is created.
    created: HashMap<FuncId, Vec<Span>>,
    /// Variables that language blocks inside a function change.
    outer_writes: HashSet<(FuncId, VarId)>,
    /// The language blocks that are given right to `update`.
    updates: HashSet<FuncId>,
}

// Every `match` below that asks what an instruction does names all of them, without `_`: a new one
// has to be put somewhere and is not safe by accident.

/// What to look for.
#[derive(Clone, Copy, PartialEq)]
enum Rule {
    /// Any change. If it is not known what is called, that is also an answer.
    Pure,
    /// Something the block of `update` cannot do. Only what is known for sure: the interpreter
    /// checks the rest.
    Update,
}

/// Which of its own methods an object can be asked for without a call in the code.
#[derive(Clone, Copy, PartialEq)]
enum Asked {
    Text,
    Equal,
    Hash,
}

/// Errors in the conditions and in the getters that patterns read, in the functions from `first`.
pub fn check(
    program: &Program,
    first: FuncId,
    conditions: &[(Span, Rc<str>)],
    getters: &[Span],
) -> Vec<Error> {
    if conditions.is_empty() && getters.is_empty() {
        return Vec::new();
    }
    let purity = Purity::new(program, Rule::Pure);
    let mut found = Vec::new();
    for id in first..program.functions.len() {
        for instr in instrs(&program.functions[id]) {
            let around = |(span, _): &&(Span, Rc<str>)| contains(*span, instr.span);
            if let Some(condition) = conditions.iter().find(around) {
                found.push((id, instr, Some(condition)));
            } else if getters.contains(&instr.span) {
                found.push((id, instr, None));
            }
        }
    }
    let mut steps = Vec::new();
    for (id, instr, condition) in found {
        // What a language block does is known from the call it is given to.
        let mut step = match condition {
            Some((condition, _)) if purity.is_inside(id, *condition) => Step::default(),
            _ => purity.step((id, false), instr),
        };
        if let Some((condition, _)) = condition {
            step.does = step
                .does
                .or_else(|| purity.write_outside(id, instr, *condition));
        }
        steps.push((id, instr.span, step, condition.map(|(_, what)| &**what)));
    }
    let calls = purity.follow(steps.iter().flat_map(|(_, _, step, ..)| step.calls.clone()));

    let mut errors = Vec::new();
    for (id, span, step, condition) in steps {
        let getter = "a branch reads this field through its getter, and it must change nothing";
        let what = condition.unwrap_or(getter);
        if let Some(reason) = purity.reason(id, step, &calls) {
            let message = format!("{what}, but {reason}");
            errors.push(Error { span, message });
        }
    }
    errors
}

/// Errors in the blocks of `update` of shared tables, in the functions from `first`.
pub fn check_updates(program: &Program, first: FuncId) -> Vec<Error> {
    let functions = &program.functions[first..];
    let has_updates = program.constants.iter().any(|known| known.is_shared)
        && functions.iter().flat_map(instrs).any(is_update);
    if !has_updates {
        return Vec::new();
    }
    let purity = Purity::new(program, Rule::Update);
    let mut steps = Vec::new();
    for id in first..program.functions.len() {
        for instr in instrs(&program.functions[id]).filter(|instr| is_update(instr)) {
            if purity.updated(id, &instr.kind).is_some()
                && let Some(block) = purity.block_code(id, &instr.kind)
            {
                purity.steps_in(block, &mut steps);
            }
        }
    }
    let calls = purity.follow(steps.iter().flat_map(|(_, _, step)| step.calls.clone()));
    let found = steps.into_iter().filter_map(|(id, span, step)| {
        let message = in_update(&purity.reason(id, step, &calls)?);
        Some(Error { span, message })
    });
    found.collect()
}

/// The error about the block of `update`. `reason` is what is wrong: "it reads input".
pub fn in_update(reason: &str) -> String {
    format!(
        "the block of `update` cannot do this: {reason}. Everyone else waits for the table until the \
         block ends, so it cannot use shared tables and other actors or call `gets`. Do it before \
         or after `update`"
    )
}

/// What code does when it uses this table.
pub fn uses_table(name: &str) -> String {
    format!("uses shared table `{name}`")
}

fn is_update(instr: &Instr) -> bool {
    matches!(&instr.kind, InstrKind::Method { name, .. } if &**name == UPDATE)
}

/// Looks for code that talks to the world outside or to actors.
pub struct Outside<'a>(Purity<'a>);

impl<'a> Outside<'a> {
    pub fn new(program: &'a Program) -> Self {
        Self(Purity::new(program, Rule::Pure))
    }

    /// What these functions do outside, themselves or through others: "it prints". What an unknown
    /// lambda does is not known. `dbg` does not count, it is only for looking.
    pub fn find(&self, first: impl IntoIterator<Item = FuncId>) -> Option<&'static str> {
        let mut queue: VecDeque<Node> = first.into_iter().map(|func| (func, false)).collect();
        let mut seen = HashSet::new();
        while let Some(node) = queue.pop_front() {
            if !seen.insert(node) {
                continue;
            }
            for instr in instrs(&self.0.program.functions[node.0]) {
                if let Some(what) = self.does(node.0, instr) {
                    return Some(what);
                }
                if let InstrKind::Lambda { func, .. } = inner(&instr.kind) {
                    queue.push_back((*func, false));
                }
                queue.extend(self.0.step(node, instr).calls);
            }
        }
        None
    }

    fn does(&self, id: FuncId, instr: &Instr) -> Option<&'static str> {
        let actor = "it uses an actor";
        let receiver = match inner(&instr.kind) {
            InstrKind::Puts(_) => return Some("it prints"),
            InstrKind::Log { .. } => return Some("it writes to the log"),
            InstrKind::Gets { .. } => return Some("it reads input"),
            InstrKind::Exit(_) => return Some("it ends the program"),
            InstrKind::Rust { .. } => return Some("it calls Rust"),
            InstrKind::Debugger { .. } => return Some("it stops at `debugger`"),
            InstrKind::Timer { .. }
            | InstrKind::Publish(_)
            | InstrKind::Spawn { .. }
            | InstrKind::Single(_)
            | InstrKind::Pool(_)
            | InstrKind::StartPool(_) => return Some(actor),
            InstrKind::Method { receiver, .. } => *receiver,
            InstrKind::Member { object, .. } => *object,
            InstrKind::Spread(spread) => match &spread.call {
                SpreadCall::Method { receiver, .. } => *receiver,
                _ => return None,
            },
            InstrKind::Nil
            | InstrKind::Bool(..)
            | InstrKind::Int(..)
            | InstrKind::Float(..)
            | InstrKind::Symbol(..)
            | InstrKind::Str(..)
            | InstrKind::Copy(..)
            | InstrKind::Move(..)
            | InstrKind::Outer(..)
            | InstrKind::Place(..)
            | InstrKind::Cast { .. }
            | InstrKind::Snapshot(..)
            | InstrKind::Message(..)
            | InstrKind::SetOuter(..)
            | InstrKind::NewCell(..)
            | InstrKind::HasSlot { .. }
            | InstrKind::Slot { .. }
            | InstrKind::SetSlot { .. }
            | InstrKind::Recall(..)
            | InstrKind::Remember { .. }
            | InstrKind::Load(..)
            | InstrKind::Store { .. }
            | InstrKind::Lambda { .. }
            | InstrKind::Const(..)
            | InstrKind::SetConst(..)
            | InstrKind::Unary(..)
            | InstrKind::WithInt { .. }
            | InstrKind::Binary { .. }
            | InstrKind::Text(..)
            | InstrKind::Shown(..)
            | InstrKind::Plain(..)
            | InstrKind::Hash(..)
            | InstrKind::PlainHash(..)
            | InstrKind::Same(..)
            | InstrKind::Concat(..)
            | InstrKind::Bound(..)
            | InstrKind::Range { .. }
            | InstrKind::Array(..)
            | InstrKind::NewHash(..)
            | InstrKind::NewSet(..)
            | InstrKind::Join(..)
            | InstrKind::SetFrom(..)
            | InstrKind::Sum(..)
            | InstrKind::Tuple(..)
            | InstrKind::CheckTuple { .. }
            | InstrKind::CheckParts { .. }
            | InstrKind::Part { .. }
            | InstrKind::Rest { .. }
            | InstrKind::Index { .. }
            | InstrKind::SetIndex { .. }
            | InstrKind::Walk { .. }
            | InstrKind::Item { .. }
            | InstrKind::EndWalk
            | InstrKind::Call { .. }
            | InstrKind::CallBlock { .. }
            | InstrKind::Splat(..)
            | InstrKind::Elements(..)
            | InstrKind::CheckWith(..)
            | InstrKind::Variant { .. }
            | InstrKind::IsLiteral { .. }
            | InstrKind::InRange { .. }
            | InstrKind::IsVariant { .. }
            | InstrKind::IsClass { .. }
            | InstrKind::IsError { .. }
            | InstrKind::Data { .. }
            | InstrKind::NoBranch { .. }
            | InstrKind::New(..)
            | InstrKind::Ready(..)
            | InstrKind::Build { .. }
            | InstrKind::Seed { .. }
            | InstrKind::Field { .. }
            | InstrKind::ParentPlace { .. }
            | InstrKind::SetField { .. }
            | InstrKind::SetName { .. }
            | InstrKind::NotNil { .. }
            | InstrKind::Raised(..)
            | InstrKind::Assert { .. }
            | InstrKind::Unexpected { .. }
            | InstrKind::Panic(..)
            | InstrKind::Wrong(..)
            | InstrKind::Broken(..)
            | InstrKind::Accept
            | InstrKind::Inline(..)
            | InstrKind::Object(..)
            | InstrKind::Old(..)
            | InstrKind::Quote { .. }
            | InstrKind::Dbg { .. }
            | InstrKind::EnvVar(..)
            | InstrKind::Environment
            | InstrKind::Sequence(..)
            | InstrKind::Marks { .. }
            | InstrKind::OnlyMarks { .. }
            | InstrKind::ReadFile(..)
            | InstrKind::RunExample(..)
            | InstrKind::Stub { .. }
            | InstrKind::Type(..)
            | InstrKind::ToJson(..)
            | InstrKind::ParseJson { .. } => return None,
        };
        let ty = self.0.program.functions[id].vars[receiver].ty;
        let is_actor = match self.0.program.types.without_nil(ty) {
            Ty::Class(class) => self.0.program.classes[class].is_actor(),
            Ty::Future(_) => true,
            _ => false,
        };
        is_actor.then_some(actor)
    }
}

fn contains(outer: Span, inner: Span) -> bool {
    outer.start <= inner.start && inner.end <= outer.end
}

fn instrs(function: &Function) -> impl Iterator<Item = &Instr> {
    function.blocks.iter().flat_map(|block| &block.instrs)
}

impl<'a> Purity<'a> {
    fn new(program: &'a Program, rule: Rule) -> Self {
        let mut made = Vec::new();
        let mut outer_writes = HashSet::new();
        let mut updates = HashSet::new();
        let mut created: HashMap<FuncId, Vec<Span>> = HashMap::new();
        for (id, function) in program.functions.iter().enumerate() {
            let mut own: HashMap<VarId, Vec<&Instr>> = HashMap::new();
            for instr in instrs(function) {
                own.entry(instr.target).or_default().push(instr);
                if let InstrKind::SetOuter(var, _) = &instr.kind {
                    outer_writes.insert(owner(program, id, *var));
                }
                let func = match (&instr.kind, instr.kind.block()) {
                    (InstrKind::Lambda { func, .. }, _) => func,
                    (_, Some(BlockSource::Code(func))) => func,
                    _ => continue,
                };
                if is_update(instr) {
                    updates.insert(*func);
                }
                created.entry(*func).or_default().push(instr.span);
            }
            made.push(own);
        }
        Self {
            program,
            rule,
            made,
            created,
            outer_writes,
            updates,
        }
    }

    /// What is wrong with a step of the code in `id`, if something is.
    fn reason(&self, id: FuncId, step: Step, calls: &Calls) -> Option<String> {
        if let Some(does) = step.does {
            return Some(format!("it {does}"));
        }
        step.calls.iter().find_map(|node| {
            let (guilty, does) = calls.does.get(node)?;
            let (first, last) = (self.around(node.0), self.around(*guilty));
            let name = |id: FuncId| shown_name(self.program, id).replace('@', "");
            let (own, first, last) = (last == self.around(id), name(first), name(last));
            Some(if own {
                format!("it {does}")
            } else if first == last {
                format!("`{last}` {does}")
            } else {
                format!("`{first}` calls `{last}`, and it {does}")
            })
        })
    }

    /// The name of the shared table that this call of `update` changes.
    fn updated(&self, id: FuncId, kind: &InstrKind) -> Option<&'a str> {
        let InstrKind::Method { receiver, name, .. } = kind else {
            return None;
        };
        match self.maker(id, *receiver).map(inner) {
            Some(InstrKind::Const(table)) if &**name == UPDATE => {
                let table = &self.program.constants[*table];
                table.is_shared.then_some(&*table.name)
            }
            _ => None,
        }
    }

    /// The code of the block or of the lambda that is written right in the call.
    fn block_code(&self, id: FuncId, kind: &InstrKind) -> Option<FuncId> {
        match kind.block()? {
            BlockSource::Code(func) => Some(*func),
            BlockSource::Value { value, .. } => match self.maker(id, *value).map(inner) {
                Some(InstrKind::Lambda { func, .. }) => Some(*func),
                _ => None,
            },
            BlockSource::Own { .. } => None,
        }
    }

    /// The steps of this block and of the blocks inside it, each with its own place.
    fn steps_in(&self, block: FuncId, steps: &mut Vec<(FuncId, Span, Step)>) {
        for instr in instrs(&self.program.functions[block]) {
            let mut step = self.step((block, false), instr);
            if let Some(BlockSource::Code(inside)) = instr.kind.block() {
                step.calls.retain(|(func, _)| func != inside);
                self.steps_in(*inside, steps);
            }
            steps.push((block, instr.span, step));
        }
    }

    /// What the block of `update` cannot do itself.
    fn waits(&self, id: FuncId, kind: &InstrKind) -> Option<String> {
        let vars = &self.program.functions[id].vars;
        let (receiver, name) = match kind {
            InstrKind::Const(table) => {
                let table = &self.program.constants[*table];
                return table.is_shared.then(|| uses_table(&table.name));
            }
            InstrKind::Gets { .. } => return Some("calls `gets`".into()),
            InstrKind::Publish(_) => return Some("publishes an event".into()),
            InstrKind::Spawn { class, .. } => {
                return Some(format!("starts {}", self.program.classes[*class].title()));
            }
            InstrKind::Call { func, args, .. } => {
                let first = self.program.functions[*func].vars.first();
                let is_method = first.is_some_and(|first| first.name.as_deref() == Some(SELF));
                (*args.first().filter(|_| is_method)?, "")
            }
            InstrKind::Method { receiver, name, .. } => (*receiver, &**name),
            InstrKind::Member { object, name, .. } => (*object, &**name),
            InstrKind::Spread(spread) => match &spread.call {
                SpreadCall::Method { receiver, name, .. } => (*receiver, &**name),
                SpreadCall::Function { object, .. } => ((*object)?, ""),
                _ => return None,
            },
            InstrKind::Nil
            | InstrKind::Bool(..)
            | InstrKind::Int(..)
            | InstrKind::Float(..)
            | InstrKind::Symbol(..)
            | InstrKind::Str(..)
            | InstrKind::Copy(..)
            | InstrKind::Move(..)
            | InstrKind::Outer(..)
            | InstrKind::Place(..)
            | InstrKind::Cast { .. }
            | InstrKind::Snapshot(..)
            | InstrKind::Message(..)
            | InstrKind::SetOuter(..)
            | InstrKind::NewCell(..)
            | InstrKind::HasSlot { .. }
            | InstrKind::Slot { .. }
            | InstrKind::SetSlot { .. }
            | InstrKind::Recall(..)
            | InstrKind::Remember { .. }
            | InstrKind::Load(..)
            | InstrKind::Store { .. }
            | InstrKind::Lambda { .. }
            | InstrKind::SetConst(..)
            | InstrKind::Unary(..)
            | InstrKind::WithInt { .. }
            | InstrKind::Binary { .. }
            | InstrKind::Text(..)
            | InstrKind::Shown(..)
            | InstrKind::Plain(..)
            | InstrKind::Hash(..)
            | InstrKind::PlainHash(..)
            | InstrKind::Same(..)
            | InstrKind::Concat(..)
            | InstrKind::Bound(..)
            | InstrKind::Range { .. }
            | InstrKind::Array(..)
            | InstrKind::NewHash(..)
            | InstrKind::NewSet(..)
            | InstrKind::Join(..)
            | InstrKind::SetFrom(..)
            | InstrKind::Sum(..)
            | InstrKind::Tuple(..)
            | InstrKind::CheckTuple { .. }
            | InstrKind::CheckParts { .. }
            | InstrKind::Part { .. }
            | InstrKind::Rest { .. }
            | InstrKind::Index { .. }
            | InstrKind::SetIndex { .. }
            | InstrKind::Walk { .. }
            | InstrKind::Item { .. }
            | InstrKind::EndWalk
            | InstrKind::CallBlock { .. }
            | InstrKind::Splat(..)
            | InstrKind::Elements(..)
            | InstrKind::CheckWith(..)
            | InstrKind::Variant { .. }
            | InstrKind::IsLiteral { .. }
            | InstrKind::InRange { .. }
            | InstrKind::IsVariant { .. }
            | InstrKind::IsClass { .. }
            | InstrKind::IsError { .. }
            | InstrKind::Data { .. }
            | InstrKind::NoBranch { .. }
            | InstrKind::New(..)
            | InstrKind::Ready(..)
            | InstrKind::Build { .. }
            | InstrKind::Single(..)
            | InstrKind::Pool(..)
            | InstrKind::StartPool(..)
            | InstrKind::Seed { .. }
            | InstrKind::Field { .. }
            | InstrKind::ParentPlace { .. }
            | InstrKind::SetField { .. }
            | InstrKind::SetName { .. }
            | InstrKind::NotNil { .. }
            | InstrKind::Puts(..)
            | InstrKind::Raised(..)
            | InstrKind::Assert { .. }
            | InstrKind::Unexpected { .. }
            | InstrKind::Panic(..)
            | InstrKind::Wrong(..)
            | InstrKind::Broken(..)
            | InstrKind::Accept
            | InstrKind::Inline(..)
            | InstrKind::Object(..)
            | InstrKind::Old(..)
            | InstrKind::Quote { .. }
            | InstrKind::Exit(..)
            | InstrKind::Dbg { .. }
            | InstrKind::Debugger { .. }
            | InstrKind::Log { .. }
            | InstrKind::Timer { .. }
            | InstrKind::EnvVar(..)
            | InstrKind::Environment
            | InstrKind::Sequence(..)
            | InstrKind::Marks { .. }
            | InstrKind::OnlyMarks { .. }
            | InstrKind::ReadFile(..)
            | InstrKind::RunExample(..)
            | InstrKind::Stub { .. }
            | InstrKind::Type(..)
            | InstrKind::ToJson(..)
            | InstrKind::Rust { .. }
            | InstrKind::ParseJson { .. } => return None,
        };
        let ty = self.program.types.without_nil(vars[receiver].ty);
        if name == AWAIT && matches!(ty, Ty::Future(_)) {
            return Some("waits for an actor".into());
        }
        // `actor.async` alone sends nothing.
        if name == ASYNC || name == WITHIN {
            return None;
        }
        let class = &self.program.classes[ty.class()?];
        let is_message = class.kind == ClassKind::Actor && !self.is_self(id, receiver);
        is_message.then(|| format!("calls {}", class.title()))
    }

    /// Whether this is `self` of the method that the code is written in.
    fn is_self(&self, id: FuncId, var: VarId) -> bool {
        if let Some(name) = &self.program.functions[id].vars[var].name {
            return **name == *SELF;
        }
        match self.maker(id, var).map(inner) {
            Some(InstrKind::Copy(from) | InstrKind::Move(from) | InstrKind::Load(from)) => {
                self.is_self(id, *from)
            }
            Some(InstrKind::Outer(var)) => {
                let (id, var) = owner(self.program, id, *var);
                self.is_self(id, var)
            }
            _ => false,
        }
    }

    /// The function in whose text this code is.
    fn around(&self, mut id: FuncId) -> FuncId {
        while let Some(outer) = self.program.functions[id].outer {
            id = outer;
        }
        id
    }

    /// Whether this is the code of a language block or a lambda that starts inside the condition.
    fn is_inside(&self, id: FuncId, condition: Span) -> bool {
        let mut created = self.created.get(&id).into_iter().flatten();
        created.any(|span| contains(condition, *span))
    }

    /// Everything these functions call, together with those who do something.
    fn follow(&self, first: impl Iterator<Item = Node>) -> Calls {
        let mut calls = Calls::default();
        let mut queue: VecDeque<Node> = first.collect();
        let mut seen = HashSet::new();
        let mut doing = VecDeque::new();
        while let Some(node) = queue.pop_front() {
            if !seen.insert(node) {
                continue;
            }
            for instr in instrs(&self.program.functions[node.0]) {
                let step = self.step(node, instr);
                if let Some(does) = step.does {
                    doing.push_back((node, (node.0, does)));
                }
                for next in step.calls {
                    calls.callers.entry(next).or_default().push(node);
                    queue.push_back(next);
                }
            }
        }
        while let Some((node, blame)) = doing.pop_front() {
            if calls.does.contains_key(&node) {
                continue;
            }
            for caller in calls.callers.get(&node).into_iter().flatten() {
                doing.push_back((*caller, blame.clone()));
            }
            calls.does.insert(node, blame);
        }
        calls
    }

    /// The condition writes a variable that is declared outside of it.
    fn write_outside(&self, id: FuncId, instr: &Instr, condition: Span) -> Option<String> {
        let (func, var) = match &instr.kind {
            InstrKind::SetOuter(var, _) => owner(self.program, id, *var),
            InstrKind::Store { cell, .. } => self.cell(id, *cell),
            _ => (id, instr.target),
        };
        let function = &self.program.functions[func];
        let name = function.vars[var].name.as_ref()?;
        let writes = self.made[func].get(&var).into_iter().flatten();
        let is_param = var < function.cells + function.params;
        let is_outside = is_param && !self.is_inside(func, condition)
            || writes.clone().any(|write| !contains(condition, write.span));
        is_outside.then(|| format!("changes variable `{name}`"))
    }

    /// The variable of this function or of a function around whose cell this is.
    fn cell(&self, id: FuncId, cell: VarId) -> (FuncId, VarId) {
        match self.maker(id, cell).map(inner) {
            Some(InstrKind::Outer(var)) => owner(self.program, id, *var),
            _ => (id, cell),
        }
    }

    /// The instruction that gives a value without a name.
    fn maker(&self, id: FuncId, var: VarId) -> Option<&'a InstrKind> {
        if self.program.functions[id].vars[var].name.is_some() {
            return None;
        }
        self.only_write(id, var)
    }

    fn only_write(&self, id: FuncId, var: VarId) -> Option<&'a InstrKind> {
        match self.made[id].get(&var).map(Vec::as_slice) {
            Some([instr]) => Some(&instr.kind),
            _ => None,
        }
    }

    /// Whether this is a new object that nobody has seen yet.
    fn is_fresh(&self, (id, fresh): Node, var: VarId) -> bool {
        if self.program.functions[id].vars[var].name.as_deref() == Some(SELF) {
            return fresh && self.program.functions[id].cells == 0;
        }
        match self.maker(id, var).map(inner) {
            Some(InstrKind::New(_) | InstrKind::Build { .. }) => true,
            Some(InstrKind::Copy(from) | InstrKind::Move(from)) => {
                self.is_fresh((id, fresh), *from)
            }
            _ => false,
        }
    }

    /// Whether this collection is created here by `[ ]`, `{ }` or `Set[ ]`, and nothing else can
    /// be in its variable.
    fn is_own(&self, id: FuncId, var: VarId) -> bool {
        let function = &self.program.functions[id];
        if var < function.cells + function.params || self.outer_writes.contains(&(id, var)) {
            return false;
        }
        match self.only_write(id, var).map(inner) {
            Some(
                InstrKind::Array(_)
                | InstrKind::NewHash(_)
                | InstrKind::NewSet(_)
                | InstrKind::Join(_)
                | InstrKind::SetFrom(_),
            ) => true,
            Some(InstrKind::Copy(from) | InstrKind::Move(from)) => self.is_own(id, *from),
            Some(InstrKind::Outer(var)) => {
                let (id, var) = owner(self.program, id, *var);
                self.is_own(id, var)
            }
            _ => false,
        }
    }

    fn step(&self, node: Node, instr: &Instr) -> Step {
        let id = node.0;
        let function = &self.program.functions[id];
        let ty = |var: &VarId| function.vars[*var].ty;
        let mut step = Step::default();
        let kind = inner(&instr.kind);
        match kind {
            InstrKind::Puts(_) | InstrKind::Dbg { .. } => step.does = Some("prints".into()),
            InstrKind::Log { .. } => step.does = Some("writes to the log".into()),
            InstrKind::Debugger { .. } => step.does = Some("stops the program".into()),
            InstrKind::Timer { word, .. } => {
                step.does = Some(format!("starts `{}`", word.text()));
            }
            InstrKind::Publish(_) => step.does = Some("publishes an event".into()),
            InstrKind::Gets { .. } => step.does = Some("reads input".into()),
            InstrKind::Sequence(_) => {
                step.does = Some("takes the next number of `sequence`".into())
            }
            InstrKind::Rust { .. } => step.does = Some("calls Rust".into()),
            InstrKind::Marks { .. } => step.does = Some("runs `mark` of decorators".into()),
            InstrKind::OnlyMarks { .. } => {}
            // Fields get their values as in `new`.
            InstrKind::ParseJson { ty, .. } => {
                let (classes, types) = (&self.program.classes, &self.program.types);
                if !types.walk(*ty, &mut |ty| !matches!(ty, Ty::Param(_))) {
                    step.does = Some("reads a type that is known only in the call".into());
                }
                for id in classes.read_from_json(types, *ty) {
                    self.fill(&mut step, id);
                }
            }
            // An own `new` of an ancestor will create an object of this class.
            InstrKind::Build { class, .. } | InstrKind::Seed { class, .. } => {
                self.fill(&mut step, *class);
            }
            InstrKind::Spawn { class, .. } => {
                self.fill(&mut step, *class);
                let on_start = self.program.classes[*class].method(ON_START);
                step.calls
                    .extend(on_start.map(|method| (method.func, true)));
            }
            // It starts once and by itself, even if no contract reads it.
            InstrKind::Single(_) | InstrKind::Pool(_) | InstrKind::StartPool(_) => {}
            InstrKind::Stub { .. } => step.does = Some("replaces a function".into()),
            InstrKind::RunExample(_) => step.does = Some("runs a test".into()),
            InstrKind::ReadFile(_) => step.does = Some("reads a file".into()),
            InstrKind::Exit(_) => step.does = Some("ends the program".into()),
            InstrKind::CallBlock { .. } => step.does = Some(calls_unknown("a block")),
            InstrKind::SetField {
                object,
                class,
                field,
                ..
            } => {
                if !self.is_fresh(node, *object) {
                    let name = &self.program.classes[*class].fields[*field].name;
                    step.does = Some(format!("changes field `{name}`"));
                }
            }
            InstrKind::SetName { name, .. } => {
                step.does = Some(format!("changes field `{name}`"));
            }
            // Nobody sees what `@memoized` has remembered, as with `lazy`.
            InstrKind::Recall(recall) => {
                for arg in &recall.args {
                    self.ask_key(&mut step, ty(arg));
                }
            }
            InstrKind::Field { object, field, .. }
            | InstrKind::ParentPlace { object, field, .. } => {
                if self.rule == Rule::Pure {
                    for id in self.classes(ty(object)) {
                        let lazy = self.program.classes[id].fields[*field].lazy;
                        step.calls.extend(lazy.map(|func| (func, false)));
                    }
                }
            }
            // The next call will see this field of a decorator.
            InstrKind::SetSlot { cell, .. } => {
                let name = function.vars[*cell].name.as_deref().unwrap_or_default();
                step.does = Some(format!("changes field `{name}`"));
            }
            InstrKind::Store { cell, .. } => {
                let (func, var) = self.cell(id, *cell);
                let owner = &self.program.functions[func];
                if var < owner.cells {
                    let name = owner.vars[var].name.as_deref().unwrap_or("?");
                    step.does = Some(format!("changes variable `{name}`"));
                }
            }
            // Its value can be ready long before the block of `update`.
            InstrKind::Const(_) if self.rule == Rule::Update => {}
            InstrKind::Const(id) => {
                let func = self.program.constants[*id].func;
                step.calls.extend(func.map(|func| (func, false)));
            }
            InstrKind::Text(value) | InstrKind::Shown(value) => {
                self.ask(&mut step, ty(value), Asked::Text);
            }
            InstrKind::Plain(value) => {
                for id in self.classes(ty(value)) {
                    for field in &self.program.classes[id].fields {
                        self.ask(&mut step, field.ty, Asked::Text);
                    }
                }
            }
            InstrKind::Hash(value) => self.ask(&mut step, ty(value), Asked::Hash),
            InstrKind::Same(value, _) => {
                for id in self.classes(ty(value)) {
                    for field in &self.program.classes[id].fields {
                        self.ask(&mut step, field.ty, Asked::Equal);
                    }
                }
            }
            InstrKind::PlainHash(value) => {
                for id in self.classes(ty(value)) {
                    for field in &self.program.classes[id].fields {
                        self.ask(&mut step, field.ty, Asked::Hash);
                    }
                }
            }
            InstrKind::NewHash(pairs) => {
                for (key, _) in pairs {
                    self.ask_key(&mut step, ty(key));
                }
            }
            InstrKind::NewSet(items) => {
                for item in items {
                    self.ask_key(&mut step, ty(item));
                }
            }
            InstrKind::SetFrom(items) => self.ask_key(&mut step, self.item(ty(items))),
            InstrKind::Binary {
                op, left, right, ..
            } => self.binary(&mut step, node, *op, *left, *right),
            InstrKind::Index { target, args, .. } => {
                self.method(&mut step, ty(target), "[]");
                self.look_up(&mut step, ty(target), args.first().map(ty));
            }
            InstrKind::SetIndex { target, args, .. } => {
                let target_ty = ty(target);
                self.method(&mut step, target_ty, "[]=");
                self.look_up(&mut step, target_ty, args.first().map(ty));
                self.change(&mut step, id, *target);
            }
            InstrKind::Call { func, args, .. } => {
                if !Program::is_builtin(*func) {
                    let fresh = args
                        .first()
                        .is_some_and(|first| self.is_fresh(node, *first));
                    step.calls.push((*func, fresh));
                }
            }
            InstrKind::Method {
                receiver,
                name,
                args,
                ..
            } => {
                self.by_name(&mut step, id, *receiver, name, args);
                self.dotted(&mut step, id, *receiver, name, args.first().map(ty));
                if let Some(table) = self.updated(id, kind) {
                    self.look_up(&mut step, ty(receiver), args.first().map(ty));
                    step.does = Some(format!("changes shared table `{table}`"));
                }
            }
            InstrKind::Member { object, name, .. } => {
                self.dotted(&mut step, id, *object, name, None);
            }
            InstrKind::Spread(spread) => match &spread.call {
                SpreadCall::Function { func, params, .. } => {
                    step.calls.push((*func, false));
                    let defaults = params.iter().filter_map(|param| param.default);
                    step.calls.extend(defaults.map(|func| (func, false)));
                }
                SpreadCall::Method { receiver, name, .. } => {
                    self.by_name(&mut step, id, *receiver, name, &[]);
                    let arg = spread.args.first().map(ty);
                    self.dotted(&mut step, id, *receiver, name, arg);
                }
                SpreadCall::Block { .. } => step.does = Some(calls_unknown("a block")),
                SpreadCall::Array => {}
            },
            InstrKind::Nil
            | InstrKind::Bool(..)
            | InstrKind::Int(..)
            | InstrKind::Float(..)
            | InstrKind::Symbol(..)
            | InstrKind::Str(..)
            | InstrKind::Copy(..)
            | InstrKind::Move(..)
            | InstrKind::Outer(..)
            | InstrKind::Place(..)
            | InstrKind::Cast { .. }
            | InstrKind::Snapshot(..)
            | InstrKind::Message(..)
            | InstrKind::SetOuter(..)
            | InstrKind::NewCell(..)
            | InstrKind::HasSlot { .. }
            | InstrKind::Slot { .. }
            | InstrKind::Remember { .. }
            | InstrKind::Load(..)
            | InstrKind::Lambda { .. }
            | InstrKind::SetConst(..)
            | InstrKind::Unary(..)
            | InstrKind::WithInt { .. }
            | InstrKind::Concat(..)
            | InstrKind::Bound(..)
            | InstrKind::Range { .. }
            | InstrKind::Array(..)
            | InstrKind::Join(..)
            | InstrKind::Sum(..)
            | InstrKind::Tuple(..)
            | InstrKind::CheckTuple { .. }
            | InstrKind::CheckParts { .. }
            | InstrKind::Part { .. }
            | InstrKind::Rest { .. }
            | InstrKind::Walk { .. }
            | InstrKind::Item { .. }
            | InstrKind::EndWalk
            | InstrKind::Splat(..)
            | InstrKind::Elements(..)
            | InstrKind::CheckWith(..)
            | InstrKind::Variant { .. }
            | InstrKind::IsLiteral { .. }
            | InstrKind::InRange { .. }
            | InstrKind::IsVariant { .. }
            | InstrKind::IsClass { .. }
            | InstrKind::IsError { .. }
            | InstrKind::Data { .. }
            | InstrKind::NoBranch { .. }
            | InstrKind::New(..)
            | InstrKind::Ready(..)
            | InstrKind::NotNil { .. }
            | InstrKind::Raised(..)
            | InstrKind::Assert { .. }
            | InstrKind::Unexpected { .. }
            | InstrKind::Panic(..)
            | InstrKind::Wrong(..)
            | InstrKind::Broken(..)
            | InstrKind::Accept
            | InstrKind::Inline(..)
            | InstrKind::Object(..)
            | InstrKind::Old(..)
            | InstrKind::Quote { .. }
            | InstrKind::EnvVar(..)
            | InstrKind::Environment
            | InstrKind::Type(..)
            | InstrKind::ToJson(..) => {}
        }
        self.keys_of_block(&mut step, id, kind);
        match kind.block() {
            Some(BlockSource::Code(func)) => step.calls.push((*func, false)),
            Some(BlockSource::Value { value, .. }) => match self.maker(id, *value).map(inner) {
                Some(InstrKind::Lambda { func, .. }) => step.calls.push((*func, false)),
                _ => step.does = Some(calls_unknown("a lambda")),
            },
            Some(BlockSource::Own { .. }) => step.does = Some(calls_unknown("a block")),
            None => {}
        }
        if self.rule == Rule::Update {
            step.does = self.waits(id, kind);
            let checks = self.checked_class(id, kind).into_iter();
            let checks = checks.flat_map(|class| &self.program.classes[class].invariants);
            step.calls.extend(checks.map(|func| (*func, false)));
        }
        step
    }

    /// The class whose `invariant` is certainly checked after this: a new object of it is ready, or
    /// its method or its field is used from outside. While a method of an object is running, nobody
    /// checks the object, so it must be known that none is.
    fn checked_class(&self, id: FuncId, kind: &InstrKind) -> Option<ClassId> {
        let (object, name) = match kind {
            InstrKind::New(class) | InstrKind::Build { class, .. } => return Some(*class),
            InstrKind::Method { receiver, name, .. } => (*receiver, name),
            InstrKind::Member { object, name, .. } => (*object, name),
            InstrKind::SetName { object, .. } => return self.made_here(id, *object),
            _ => return None,
        };
        let class = self.made_here(id, object)?;
        let about = &self.program.classes[class];
        let method = about.method(about.runs(name))?;
        (!method.private).then_some(class)
    }

    /// The class of an object that this call of the function has created and that is always in the
    /// variable. The block of `update` sees variables around it: no method of the object calls it.
    fn made_here(&self, id: FuncId, var: VarId) -> Option<ClassId> {
        let function = &self.program.functions[id];
        if var < function.cells + function.params || self.outer_writes.contains(&(id, var)) {
            return None;
        }
        match inner(self.only_write(id, var)?) {
            InstrKind::Ready(object) => function.vars[*object].ty.class(),
            InstrKind::Copy(from) | InstrKind::Move(from) => self.made_here(id, *from),
            InstrKind::Outer(var) if self.updates.contains(&id) && var.level == 1 => {
                let (id, var) = owner(self.program, id, *var);
                self.made_here(id, var)
            }
            _ => None,
        }
    }

    /// What gives values to the fields of a new object.
    fn fill(&self, step: &mut Step, class: ClassId) {
        let class = &self.program.classes[class];
        let setters = class.fields.iter().filter_map(|f| class.setter(&f.name));
        step.calls.extend(setters.map(|setter| (setter.func, true)));
        let defaults = class.fields.iter().filter_map(|field| field.default);
        step.calls.extend(defaults.map(|default| (default, true)));
    }

    /// `sort_by` compares what the block gives, and `group_by` makes keys of it.
    fn keys_of_block(&self, step: &mut Step, id: FuncId, kind: &InstrKind) {
        let InstrKind::Method { name, .. } = kind else {
            return;
        };
        let name = without_super(name);
        if !matches!(name, "sort_by" | "max_by" | "min_by" | "group_by") {
            return;
        }
        let functions = &self.program.functions;
        let key = match kind.block() {
            Some(BlockSource::Code(func)) => functions[*func].result,
            Some(BlockSource::Value { value, .. }) => {
                let ty = self.program.types.lambda(functions[id].vars[*value].ty);
                ty.map_or(Ty::Unknown, |ty| ty.result)
            }
            _ => return,
        };
        if name == "group_by" {
            self.ask_key(step, key);
            return;
        }
        for id in self.classes(key) {
            let own = self.program.classes[id].method("<=>");
            step.calls.extend(own.map(|method| (method.func, false)));
        }
    }

    fn binary(&self, step: &mut Step, node: Node, op: BinaryOp, left: VarId, right: VarId) {
        let vars = &self.program.functions[node.0].vars;
        let (first, second) = (vars[left].ty, vars[right].ty);
        if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) {
            self.ask(step, first, Asked::Equal);
            self.ask(step, second, Asked::Equal);
            return;
        }
        for id in self.classes(first) {
            let own = own_operator(&self.program.classes[id], op);
            step.calls.extend(own.map(|method| (method.func, false)));
        }
        if op == BinaryOp::Push {
            self.look_up(step, first, Some(second));
            self.change(step, node.0, left);
        }
    }

    /// `x.name(...)`, `arg` is the type of the first argument.
    /// `x.send(:name, ...)` in a dynamic file.
    fn by_name(&self, step: &mut Step, id: FuncId, value: VarId, name: &str, args: &[VarId]) {
        let function = &self.program.functions[id];
        let mut classes = self.classes(function.vars[value].ty).into_iter();
        let is_own = function.vars[value].ty.is_known()
            && classes.any(|id| self.program.classes[id].method(name).is_some());
        if name != SEND || !function.is_dynamic || is_own {
            return;
        }
        let first = args.first().and_then(|first| self.maker(id, *first));
        match first.map(inner) {
            Some(InstrKind::Symbol(name)) if &**name != SEND => {
                let arg = args.get(1).map(|arg| function.vars[*arg].ty);
                self.dotted(step, id, value, split_bang(name).0, arg);
            }
            _ => step.does = Some("calls a method whose name is not known in advance".into()),
        }
    }

    fn dotted(&self, step: &mut Step, id: FuncId, value: VarId, name: &str, arg: Option<Ty>) {
        let ty = self.program.functions[id].vars[value].ty;
        let ty = self.program.types.without_nil(ty);
        if name == "call" && matches!(ty, Ty::Function(_) | Ty::Unknown) {
            step.does = Some(calls_unknown("a lambda"));
        }
        if name == AWAIT && matches!(ty, Ty::Future(_) | Ty::Unknown) {
            step.does = Some("waits for an actor".into());
        }
        self.method(step, ty, name);
        let name = without_super(name);
        if matches!(name, "sort" | "sort_in_place" | "max" | "min") {
            for id in self.classes(self.item(ty)) {
                let own = self.program.classes[id].method("<=>");
                step.calls.extend(own.map(|method| (method.func, false)));
            }
        }
        match name {
            "delete" | "sort_in_place" => {
                self.look_up(step, ty, arg);
                self.change(step, id, value);
            }
            "include?" | "key?" => self.look_up(step, ty, arg),
            "to_s" | "join" => self.ask(step, ty, Asked::Text),
            "hash" => self.ask(step, ty, Asked::Hash),
            // A copy of a struct gets its fields through setters.
            "with" => {
                for id in self.classes(ty) {
                    let methods = self.program.classes[id].methods.iter();
                    let is_setter = |name: &str| {
                        let field = name.strip_suffix('=');
                        field.is_some_and(|name| self.program.classes[id].field(name).is_some())
                    };
                    let setters = methods.filter(|method| is_setter(&method.name));
                    step.calls.extend(setters.map(|method| (method.func, true)));
                }
            }
            _ => {}
        }
    }

    /// A change of this value, if it is a collection.
    fn change(&self, step: &mut Step, id: FuncId, value: VarId) {
        let ty = self.program.functions[id].vars[value].ty;
        let what = match self.program.types.without_nil(ty) {
            Ty::Array(_) => "an array",
            Ty::Hash(_) => "a `Hash`",
            Ty::Set(_) => "a `Set`",
            Ty::Unknown => "a collection",
            _ => return,
        };
        if !self.is_own(id, value) {
            step.does = Some(format!("changes {what} that it did not create"));
        }
    }

    /// Everything `x.name` can call: a method of the class or of any subclass, default values of its
    /// parameters, a `lazy` field.
    fn method(&self, step: &mut Step, ty: Ty, name: &str) {
        for id in self.classes(ty) {
            let class = &self.program.classes[id];
            if let Some(method) = class.method(class.runs(name)) {
                let defaults = method.params.iter().filter_map(|param| param.default);
                let funcs = defaults.chain([method.func]);
                step.calls.extend(funcs.map(|func| (func, false)));
            } else if let Some(field) = class.field(name).filter(|_| self.rule == Rule::Pure) {
                let lazy = class.fields[field].lazy;
                step.calls.extend(lazy.map(|func| (func, false)));
            }
        }
    }

    /// The classes a value of this type can have. If the type is not known, it can be any class.
    fn classes(&self, ty: Ty) -> Vec<ClassId> {
        let classes = &self.program.classes;
        let is_real = |id: &ClassId| classes[*id].has_objects() || classes[*id].extension.is_some();
        let all = (0..classes.len()).filter(is_real);
        match self.program.types.without_nil(ty) {
            Ty::Struct(id) => vec![id],
            Ty::Class(id) | Ty::Mixin(id) | Ty::Error(Some(id)) => {
                all.filter(|class| inherits(classes, *class, id)).collect()
            }
            Ty::Error(None) => {
                let is_error = |class: &ClassId| classes[*class].kind == ClassKind::Error;
                all.filter(is_error).collect()
            }
            Ty::Unknown | Ty::Param(_) if self.rule == Rule::Update => Vec::new(),
            Ty::Unknown | Ty::Param(_) => all.collect(),
            _ => Vec::new(),
        }
    }

    /// Looks for a value of type `arg` in a collection.
    fn look_up(&self, step: &mut Step, collection: Ty, arg: Option<Ty>) {
        let Some(arg) = arg else { return };
        match self.program.types.without_nil(collection) {
            Ty::Hash(_) | Ty::Set(_) | Ty::Unknown => self.ask_key(step, arg),
            Ty::Array(_) => self.ask(step, arg, Asked::Equal),
            ty if ty.class().is_some() => self.ask(step, arg, Asked::Equal),
            _ => {}
        }
    }

    fn ask_key(&self, step: &mut Step, ty: Ty) {
        self.ask(step, ty, Asked::Hash);
        self.ask(step, ty, Asked::Equal);
    }

    fn item(&self, ty: Ty) -> Ty {
        match ty {
            Ty::Array(id) | Ty::Set(id) => self.program.types.item(id),
            Ty::Range => Ty::Int,
            _ => {
                let class = ty.class().and_then(|id| self.program.classes.get(id));
                class.and_then(|class| class.items).unwrap_or_default()
            }
        }
    }

    /// The own methods that are called when a value of this type is shown, compared or hashed.
    fn ask(&self, step: &mut Step, ty: Ty, asked: Asked) {
        let name = match asked {
            Asked::Text => "to_s",
            Asked::Equal => "==",
            Asked::Hash => "hash",
        };
        let mut seen = HashSet::new();
        let mut queue = vec![ty];
        while let Some(ty) = queue.pop() {
            if !seen.insert(ty) {
                continue;
            }
            // `Node(Array(T))` inside `Node(T)` never ends: then it can be anything.
            if seen.len() > MAX_TYPES {
                let methods = self.program.classes.iter();
                let methods = methods.filter_map(|class| class.method(name));
                step.calls
                    .extend(methods.map(|method| (method.func, false)));
                return;
            }
            match ty {
                Ty::Enum(id) => {
                    let variants = self.program.enums[id].variants.iter();
                    queue.extend(variants.flat_map(|variant| &variant.types));
                }
                Ty::Struct(_)
                | Ty::Class(_)
                | Ty::Mixin(_)
                | Ty::Error(_)
                | Ty::Unknown
                | Ty::Param(_) => {
                    if let Ty::Mixin(mixin) = ty {
                        queue.extend(extended_types(&self.program.classes, mixin));
                    }
                    for id in self.classes(ty) {
                        let class = &self.program.classes[id];
                        if let Some(method) = class.method(name) {
                            step.calls.push((method.func, false));
                        } else if asked == Asked::Text || class.is_struct() {
                            queue.extend(class.fields.iter().map(|field| field.ty));
                        }
                    }
                }
                ty => queue.extend(self.program.types.inside(ty)),
            }
        }
    }
}

fn calls_unknown(what: &str) -> String {
    format!("calls {what}, and what is inside is not known")
}

/// The function whose variable a language block sees, and this variable.
fn owner(program: &Program, mut id: FuncId, var: OuterVar) -> (FuncId, VarId) {
    for _ in 0..var.level {
        id = program.functions[id]
            .outer
            .expect("the block is inside this code");
    }
    (id, var.var)
}
