//! What a function does with an array, a hash, a set or a struct it borrowed: a parameter with
//! `borrow` is only read, with `borrow mut` it is changed too, and neither can be saved.
//!
//! We follow a value by the path to it: a variable and fields after it. Another variable with the
//! same array is not seen here: the call itself checks its arguments, see `rivals`. A struct lies
//! right inside another struct or a collection, so what is around it counts too.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use dzyga_syntax::{Error, Span};

use crate::changes::{change, has_self, inner};
use crate::contracts::shown_name;
use crate::lower::PARAM;
use crate::names::SELF;
use crate::{
    BinaryOp, BlockSource, Borrow, Class, ClassId, ConstId, End, FuncId, Function, Instr,
    InstrKind, Kept, MethodParam, OuterVar, Program, Spread, SpreadCall, Ty, Use, VarId, Written,
    arrange, own_operator, type_name,
};

/// Where a path starts.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Start {
    /// A variable of the program and the function it is in: a block sees the ones around it.
    Var(FuncId, VarId),
    Const(ConstId),
    /// A value without a name: a new array or the result of a call. A block has its own numbers.
    Value(FuncId, VarId),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Step {
    /// `in_struct` is set if a struct has this field, and not an object.
    Field { name: Rc<str>, in_struct: bool },
    /// Any element: indexes are not compared.
    Item,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Path {
    start: Start,
    steps: Vec<Step>,
}

/// `ready ? a : b` can be any of them.
type Paths = BTreeSet<Path>;

/// What can be borrowed.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Array,
    Hash,
    Set,
    Struct,
}

impl Kind {
    fn of(ty: Ty) -> Option<Self> {
        Some(match ty {
            Ty::Array(_) => Self::Array,
            Ty::Hash(_) => Self::Hash,
            Ty::Set(_) => Self::Set,
            Ty::Struct(_) => Self::Struct,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Array => "array",
            Self::Hash => "hash",
            Self::Set => "set",
            Self::Struct => "struct",
        }
    }
}

/// A value that can be borrowed and where it lies.
#[derive(Clone)]
struct Lying {
    kind: Kind,
    path: Path,
    /// What a struct lies right in: another struct, a collection.
    around: Vec<Path>,
}

impl Lying {
    fn new(kind: Kind, path: Path) -> Self {
        let mut around = Vec::new();
        let mut rest = path.clone();
        while kind == Kind::Struct
            && let Some(step) = rest.steps.pop()
        {
            match step {
                Step::Field { in_struct, .. } if !in_struct => break,
                Step::Field { .. } => around.push(rest.clone()),
                Step::Item => {
                    around.push(rest);
                    break;
                }
            }
        }
        Self { kind, path, around }
    }

    fn is_in(&self, path: &Path) -> bool {
        self.around.contains(path)
    }

    /// Whether these are the same value or one of them lies in the other.
    fn meets(&self, other: &Self) -> bool {
        self.path == other.path || self.is_in(&other.path) || other.is_in(&self.path)
    }

    fn paths(&self) -> impl Iterator<Item = &Path> {
        self.around.iter().chain([&self.path])
    }
}

/// What a call gets.
#[derive(Default)]
pub struct Passed {
    /// The struct before the dot.
    pub object: Option<VarId>,
    pub args: Vec<Given>,
}

/// An argument and what is known about its parameter.
pub struct Given {
    pub var: VarId,
    pub borrow: Option<Borrow>,
    ty: Ty,
}

impl Given {
    fn new(var: VarId, param: Option<&MethodParam>) -> Self {
        Self {
            var,
            borrow: param.and_then(|param| param.borrow),
            ty: param.map(|param| param.ty).unwrap_or_default(),
        }
    }

    /// Whether the function can change the struct of the caller.
    pub fn is_lent(&self) -> bool {
        self.borrow == Some(Borrow::Mut) && matches!(self.ty, Ty::Struct(_))
    }
}

impl Path {
    fn var(function: FuncId, var: VarId) -> Self {
        Self {
            start: Start::Var(function, var),
            steps: Vec::new(),
        }
    }
}

/// These paths and one more step in each.
fn deeper(mut paths: Paths, step: &Step) -> Paths {
    std::mem::take(&mut paths)
        .into_iter()
        .map(|mut path| {
            path.steps.push(step.clone());
            path
        })
        .collect()
}

/// Pairs of parameters that cannot get the same value in one call: both have `borrow`, and at least
/// one of them has `mut`.
pub fn rivals(function: &Function) -> impl Iterator<Item = (VarId, VarId)> {
    let borrows = &function.borrows;
    borrows.iter().enumerate().flat_map(|(i, (first, kind))| {
        let others = borrows[i + 1..].iter();
        let others = others.filter(|(_, other)| [*kind, *other].contains(&Borrow::Mut));
        others.map(|(second, _)| (*first, *second))
    })
}

/// The text of `BorrowError`. `how` is "the same array".
pub fn same_twice(
    program: &Program,
    func: FuncId,
    (first, second): (VarId, VarId),
    how: &str,
) -> String {
    let name = |id: VarId| {
        // The code of a decorator calls them `call.0`, and the method itself goes after it.
        let mut functions = program.functions[func..].iter();
        let names = functions.find_map(|function| {
            let name = function.vars.get(id)?.name.as_deref().unwrap_or("_");
            (!name.starts_with(PARAM)).then_some(name)
        });
        names.unwrap_or("_")
    };
    format!(
        "`{}` and `{}` of `{}` are {how}, but one of them is `borrow mut`",
        name(first),
        name(second),
        shown_name(program, func)
    )
}

/// Everything that breaks the rules of `borrow` in the functions from this number. `changing` are
/// the functions that change the struct they are called on.
pub fn check(program: &Program, first: FuncId, changing: &HashSet<FuncId>) -> Vec<Error> {
    let mut functions = program.functions.iter();
    if functions.all(|function| function.borrows.is_empty()) {
        return Vec::new();
    }
    let mut blocks: HashMap<FuncId, Vec<FuncId>> = HashMap::new();
    for (id, function) in program.functions.iter().enumerate() {
        if let Some(outer) = function.outer {
            blocks.entry(outer).or_default().push(id);
        }
    }
    let views = (0..program.functions.len()).map(|id| View::new(program, id));
    let mut check = Check {
        program,
        changing,
        views: views.collect(),
        blocks,
        errors: Vec::new(),
    };
    for id in first..program.functions.len() {
        check.function(id);
    }
    check.errors
}

fn class(program: &Program, ty: Ty) -> Option<(ClassId, &Class)> {
    let id = program.types.without_nil(ty).class()?;
    Some((id, &program.classes[id]))
}

/// What `x.name` is, if the class of `x` is known.
fn found(program: &Program, function: &Function, object: VarId, name: &str) -> Option<Use> {
    let (id, _) = class(program, function.vars[object].ty)?;
    let from = function.sees(&program.classes, id, name);
    Class::find(&program.classes, id, name, from).ok()
}

/// What a function of the program gets in this instruction, `None` if it calls nothing.
pub fn passed(program: &Program, function: &Function, kind: &InstrKind) -> Option<Passed> {
    let class = |id: VarId| class(program, function.vars[id].ty);
    let method = |object: VarId, name: &str| match found(program, function, object, name) {
        Some(Use::Method(method)) => Some(&class(object)?.1.methods[method].params),
        _ => None,
    };
    let zip = |params: &[MethodParam], args: &[VarId]| {
        let args = args.iter().zip(params);
        args.map(|(arg, param)| Given::new(*arg, Some(param)))
            .collect()
    };
    let (object, args) = match inner(kind) {
        InstrKind::Call { func, args, .. } if !Program::is_builtin(*func) => {
            let called = &program.functions[*func];
            let borrow = |id: VarId| {
                let mut borrows = called.borrows.iter();
                let found = borrows.find(|(param, _)| *param == id);
                found.map(|(_, kind)| *kind)
            };
            let object = args.first().copied().filter(|_| has_self(called));
            let args = args.iter().enumerate().map(|(i, arg)| Given {
                var: *arg,
                borrow: borrow(i),
                ty: called.vars[i].ty,
            });
            (object, args.collect())
        }
        InstrKind::Method {
            receiver,
            name,
            args,
            written,
            ..
        } => (
            Some(*receiver),
            arranged(method(*receiver, name)?, args, written),
        ),
        InstrKind::Binary {
            op, left, right, ..
        } => {
            let method = own_operator(class(*left)?.1, *op)?;
            (Some(*left), zip(&method.params, &[*right]))
        }
        InstrKind::Index { target, args, .. } => {
            let method = class(*target)?.1.method("[]")?;
            (Some(*target), zip(&method.params, args))
        }
        InstrKind::SetIndex { target, args, .. } => {
            let method = class(*target)?.1.method("[]=")?;
            (Some(*target), zip(&method.params, args))
        }
        InstrKind::SetName {
            object,
            name,
            value,
            ..
        } => {
            let (id, class) = class(*object)?;
            let from = function.sees(&program.classes, id, name);
            match Class::find_write(&program.classes, id, name, from) {
                Ok(Use::Method(method)) => {
                    let params = &class.methods[method].params;
                    (Some(*object), zip(params, &[*value]))
                }
                _ => return None,
            }
        }
        InstrKind::Spread(spread) => match &spread.call {
            SpreadCall::Function { object, params, .. } => (*object, unpacked(params, spread)),
            SpreadCall::Method { receiver, name, .. } => {
                (Some(*receiver), unpacked(method(*receiver, name)?, spread))
            }
            SpreadCall::Block { .. } | SpreadCall::Array => return None,
        },
        _ => return None,
    };
    let object = object.filter(|id| matches!(function.vars[*id].ty, Ty::Struct(_)));
    Some(Passed { object, args })
}

fn arranged(params: &[MethodParam], args: &[VarId], written: &Written) -> Vec<Given> {
    // If the arguments are wrong, there is an error about it already.
    let places = arrange(params, "", args.len(), written).unwrap_or_default();
    let mut found: Vec<_> = args.iter().map(|arg| Given::new(*arg, None)).collect();
    for (param, arg) in params.iter().zip(places) {
        if let Some(arg) = arg {
            found[arg] = Given::new(args[arg], Some(param));
        }
    }
    found
}

/// The same for `f(items, *others, n: 1)`: which parameters come after `*` is not known.
fn unpacked(params: &[MethodParam], spread: &Spread) -> Vec<Given> {
    let named = spread.args.len() - spread.written.labels.len();
    let first = spread.splats.first().copied().unwrap_or(named);
    let args = spread.args.iter().enumerate();
    let args = args.filter(|(i, _)| !spread.splats.contains(i));
    args.map(|(i, arg)| {
        let param = match i.checked_sub(named) {
            Some(label) => {
                let label = &spread.written.labels[label];
                params.iter().find(|param| param.name == *label)
            }
            None => params.get(i).filter(|_| i < first),
        };
        Given::new(*arg, param)
    })
    .collect()
}

/// The parameter with `borrow mut` and a struct that only `*items` can fill. It would get a copy.
pub fn filled_by_star<'a>(
    program: &'a Program,
    function: &Function,
    kind: &'a InstrKind,
) -> Option<&'a str> {
    let InstrKind::Spread(spread) = kind else {
        return None;
    };
    let params = match &spread.call {
        SpreadCall::Function { params, .. } => params,
        SpreadCall::Method { receiver, name, .. } => {
            let (_, class) = class(program, function.vars[*receiver].ty)?;
            let Some(Use::Method(method)) = found(program, function, *receiver, name) else {
                return None;
            };
            &class.methods[method].params
        }
        SpreadCall::Block { .. } | SpreadCall::Array => return None,
    };
    let first = spread.splats.first().copied().unwrap_or(params.len());
    let mut params = params.iter().enumerate();
    let found = params.find(|(i, param)| {
        param.borrow == Some(Borrow::Mut)
            && matches!(param.ty, Ty::Struct(_))
            && *i >= first
            && !spread.written.labels.contains(&param.name)
    });
    found.map(|(_, param)| &*param.name)
}

fn instrs(function: &Function) -> impl Iterator<Item = &Instr> {
    function.blocks.iter().flat_map(|block| &block.instrs)
}

/// Where the values of a function come from.
struct View<'a> {
    program: &'a Program,
    id: FuncId,
    function: &'a Function,
    /// Instructions that write each unnamed value.
    made: HashMap<VarId, Vec<&'a Instr>>,
    /// Variables that got each unnamed value.
    named: HashMap<VarId, Vec<VarId>>,
    known: RefCell<HashMap<VarId, Paths>>,
}

impl<'a> View<'a> {
    fn new(program: &'a Program, id: FuncId) -> Self {
        let function = &program.functions[id];
        let mut made: HashMap<VarId, Vec<&Instr>> = HashMap::new();
        let mut named: HashMap<VarId, Vec<VarId>> = HashMap::new();
        for instr in instrs(function) {
            if function.vars[instr.target].name.is_none() {
                made.entry(instr.target).or_default().push(instr);
            } else if let InstrKind::Copy(from) | InstrKind::Move(from) = instr.kind {
                named.entry(from).or_default().push(instr.target);
            }
        }
        Self {
            program,
            id,
            function,
            made,
            named,
            known: RefCell::default(),
        }
    }

    fn ty(&self, id: VarId) -> Ty {
        self.program.types.without_nil(self.function.vars[id].ty)
    }

    fn kind(&self, id: VarId) -> Option<Kind> {
        Kind::of(self.ty(id))
    }

    fn is_struct(&self, id: VarId) -> bool {
        self.kind(id) == Some(Kind::Struct)
    }

    /// An array, a hash or a set: it is shared and not copied.
    fn is_collection(&self, id: VarId) -> bool {
        self.kind(id).is_some_and(|kind| kind != Kind::Struct)
    }

    /// Where this value can lie, if it can be borrowed.
    fn lying(&self, id: VarId) -> Vec<Lying> {
        let Some(kind) = self.kind(id) else {
            return Vec::new();
        };
        let paths = self.paths(id).into_iter();
        paths.map(|path| Lying::new(kind, path)).collect()
    }

    fn has_name(&self, id: VarId) -> bool {
        self.function.vars[id].name.is_some()
    }

    fn makers(&self, id: VarId) -> impl Iterator<Item = &'a Instr> {
        self.made.get(&id).into_iter().flatten().copied()
    }

    /// Where the array from this path is written in the code: in `ready ? a : b` it is `a`.
    fn span(&self, mut id: VarId, path: &Path, around: Span) -> Span {
        let mut span = around;
        let mut seen = HashSet::new();
        while seen.insert(id) {
            let gives = |instr: &&Instr| {
                let paths = self.made_by(&instr.kind);
                paths.is_some_and(|paths| paths.contains(path))
            };
            let Some(made) = self.makers(id).find(gives) else {
                break;
            };
            span = made.span;
            match made.kind {
                InstrKind::Copy(from) | InstrKind::Move(from) => id = from,
                _ => break,
            }
        }
        span
    }

    fn outer(&self, var: OuterVar) -> Path {
        let mut id = self.id;
        for _ in 0..var.level {
            let outer = self.program.functions[id].outer;
            id = outer.expect("the block is inside this code");
        }
        Path::var(id, var.var)
    }

    /// The field `x.name` reads, if it is not a method.
    fn field(&self, object: VarId, name: &str) -> Option<Paths> {
        let Some(Use::Field(_)) = found(self.program, self.function, object, name) else {
            return None;
        };
        Some(self.field_of(object, name))
    }

    fn field_of(&self, object: VarId, name: &str) -> Paths {
        let name = name.into();
        let in_struct = self.is_struct(object);
        deeper(self.paths(object), &Step::Field { name, in_struct })
    }

    /// Whether `first` and others give a copy of the element.
    fn gives_copies(&self, items: VarId) -> bool {
        match self.ty(items) {
            Ty::Array(id) | Ty::Set(id) => {
                let item = self.program.types.item(id);
                matches!(self.program.types.without_nil(item), Ty::Struct(_))
            }
            _ => false,
        }
    }

    /// Where this value can lie.
    fn paths(&self, id: VarId) -> Paths {
        if self.has_name(id) {
            return Paths::from([Path::var(self.id, id)]);
        }
        if let Some(known) = self.known.borrow().get(&id) {
            return known.clone();
        }
        // The value can depend on itself in a loop: this adds nothing.
        self.known.borrow_mut().insert(id, Paths::new());
        let mut paths = Paths::new();
        for instr in self.makers(id) {
            let own = self.made_by(&instr.kind);
            paths.extend(own.unwrap_or_else(|| {
                Paths::from([Path {
                    start: Start::Value(self.id, id),
                    steps: Vec::new(),
                }])
            }));
        }
        let named = self.named.get(&id).into_iter().flatten();
        paths.extend(named.map(|var| Path::var(self.id, *var)));
        self.known.borrow_mut().insert(id, paths.clone());
        paths
    }

    /// `None` if it is a new value.
    fn made_by(&self, kind: &InstrKind) -> Option<Paths> {
        Some(match inner(kind) {
            InstrKind::Copy(from) | InstrKind::Move(from)
                if self.function.vars[*from].ty == Ty::Never =>
            {
                Paths::new()
            }
            InstrKind::Copy(from)
            | InstrKind::Move(from)
            | InstrKind::Snapshot(from)
            | InstrKind::Cast {
                value: from,
                copy: false,
                ..
            }
            | InstrKind::Load(from)
            | InstrKind::NotNil { value: from, .. }
            | InstrKind::SetOuter(_, from)
            | InstrKind::SetConst(_, from)
            | InstrKind::Store { value: from, .. }
            | InstrKind::SetField { value: from, .. } => self.paths(*from),
            InstrKind::Outer(var) => Paths::from([self.outer(*var)]),
            InstrKind::Const(id) => Paths::from([Path {
                start: Start::Const(*id),
                steps: Vec::new(),
            }]),
            InstrKind::Binary {
                op: BinaryOp::Push,
                left,
                ..
            } if self.is_collection(*left) => self.paths(*left),
            InstrKind::Index { target, .. }
                if matches!(self.ty(*target), Ty::Array(_) | Ty::Hash(_)) =>
            {
                deeper(self.paths(*target), &Step::Item)
            }
            InstrKind::Method { receiver, name, .. }
            | InstrKind::Member {
                object: receiver,
                name,
                ..
            } if self.is_collection(*receiver) => match &**name {
                "each" | "each_with_index" | "each_slice" | "sort_in_place" => {
                    self.paths(*receiver)
                }
                "first" if has_args(inner(kind)) => return None,
                _ if self.gives_copies(*receiver) => return None,
                "first" | "last" | "max" | "min" | "find" | "max_by" | "min_by" => {
                    deeper(self.paths(*receiver), &Step::Item)
                }
                _ => return None,
            },
            InstrKind::Method { receiver, name, .. } => self.field(*receiver, name)?,
            InstrKind::Member { object, name, .. } => self.field(*object, name)?,
            InstrKind::Field {
                object,
                class,
                field,
            }
            | InstrKind::ParentPlace {
                object,
                class,
                field,
            } => {
                let name = &self.program.classes[*class].fields[*field].name;
                self.field_of(*object, name)
            }
            _ => return None,
        })
    }

    /// What this instruction changes.
    fn changed(&self, kind: &InstrKind, changing: &HashSet<FuncId>) -> Vec<Lying> {
        let mut found = match inner(kind) {
            InstrKind::Binary {
                op: BinaryOp::Push,
                left: items,
                ..
            }
            | InstrKind::SetIndex { target: items, .. }
                if self.is_collection(*items) =>
            {
                self.lying(*items)
            }
            InstrKind::Method { receiver, name, .. }
            | InstrKind::Member {
                object: receiver,
                name,
                ..
            } if ["sort_in_place", "delete"].contains(&&**name)
                && self.is_collection(*receiver) =>
            {
                self.lying(*receiver)
            }
            _ => Vec::new(),
        };
        if let Some(change) = change(self.program, self.function, kind, changing) {
            found.extend(self.lying(change.object));
        }
        if let Some(passed) = passed(self.program, self.function, kind) {
            for arg in passed.args {
                if arg.borrow == Some(Borrow::Mut) {
                    found.extend(self.lying(arg.var));
                }
            }
        }
        found
    }

    /// Whether this instruction uses the value or something that lies in it.
    fn is_used(&self, instr: &Instr, value: &Lying) -> bool {
        if self.has_name(instr.target) {
            return false;
        }
        // `line` before `.to` is only a step on the way, but a copy of `line` is a use of all it
        // has.
        let is_step = self.is_struct(instr.target)
            && matches!(instr.kind, InstrKind::Place(_) | InstrKind::Member { .. });
        let paths = self.paths(instr.target);
        let is_read = paths
            .iter()
            .any(|path| *path == value.path || !is_step && value.is_in(path));
        is_read
            || passed(self.program, self.function, &instr.kind).is_some_and(|passed| {
                let args = passed.args.iter().map(|arg| arg.var);
                let mut all = passed.object.into_iter().chain(args);
                all.any(|id| self.lying(id).iter().any(|used| value.is_in(&used.path)))
            })
    }

    /// The values that somebody can still have after this instruction. Arguments of functions of
    /// the program are not here.
    fn kept(&self, instr: &Instr) -> Vec<VarId> {
        let kind = inner(&instr.kind);
        let is_own = passed(self.program, self.function, kind).is_some();
        match kind {
            InstrKind::Copy(value) | InstrKind::Move(value) if self.has_name(instr.target) => {
                vec![*value]
            }
            InstrKind::SetOuter(_, value) | InstrKind::Store { value, .. } => vec![*value],
            InstrKind::SetField { value, .. } => vec![*value],
            InstrKind::SetName { value, .. } if !is_own => vec![*value],
            InstrKind::Binary {
                op: BinaryOp::Push,
                right,
                ..
            } if !is_own => vec![*right],
            InstrKind::SetIndex { args, .. } if !is_own => args.clone(),
            // A built-in method only looks at its arguments, but a lambda and `with` keep them.
            InstrKind::Method {
                receiver,
                name,
                args,
                ..
            } if !is_own => match self.ty(*receiver) {
                Ty::Function(_) | Ty::Struct(_) | Ty::Class(_) | Ty::Mixin(_) => args.clone(),
                _ if &**name == "call" => args.clone(),
                _ => Vec::new(),
            },
            InstrKind::Spread(spread) if !is_own => {
                let args = spread.args.iter().enumerate();
                let args = args.filter(|(i, _)| !spread.splats.contains(i));
                args.map(|(_, arg)| *arg).collect()
            }
            InstrKind::Copy(_)
            | InstrKind::Move(_)
            | InstrKind::Load(_)
            | InstrKind::NewCell(_)
            | InstrKind::HasSlot { .. }
            | InstrKind::Slot { .. }
            | InstrKind::SetSlot { .. }
            | InstrKind::Recall(_)
            | InstrKind::Sequence(_)
            | InstrKind::Marks { .. }
            | InstrKind::OnlyMarks { .. }
            | InstrKind::Quote { .. }
            | InstrKind::Remember { .. }
            | InstrKind::Lambda { .. }
            | InstrKind::NotNil { .. }
            | InstrKind::Cast { .. }
            | InstrKind::Unary(..)
            | InstrKind::Binary { .. }
            | InstrKind::Text(_)
            | InstrKind::Shown(_)
            | InstrKind::Plain(_)
            | InstrKind::Hash(_)
            | InstrKind::PlainHash(_)
            | InstrKind::Same(..)
            | InstrKind::Join(_)
            | InstrKind::SetFrom(_)
            | InstrKind::Sum(_)
            | InstrKind::CheckTuple { .. }
            | InstrKind::CheckParts { .. }
            | InstrKind::Part { .. }
            | InstrKind::Rest { .. }
            | InstrKind::Splat(_)
            | InstrKind::Elements(_)
            | InstrKind::Index { .. }
            | InstrKind::SetIndex { .. }
            | InstrKind::SetName { .. }
            | InstrKind::Walk { .. }
            | InstrKind::Item { .. }
            | InstrKind::IsLiteral { .. }
            | InstrKind::InRange { .. }
            | InstrKind::IsVariant { .. }
            | InstrKind::IsClass { .. }
            | InstrKind::NoBranch { .. }
            | InstrKind::Broken(_)
            | InstrKind::Accept
            | InstrKind::Inline(_)
            | InstrKind::Object(_)
            | InstrKind::Old(_)
            | InstrKind::Assert { .. }
            | InstrKind::Dbg { .. }
            | InstrKind::Debugger { .. }
            | InstrKind::Log { .. }
            | InstrKind::Publish(_)
            | InstrKind::EnvVar(_)
            | InstrKind::ToJson(_)
            | InstrKind::ParseJson { .. }
            | InstrKind::Rust { .. }
            | InstrKind::Call { .. }
            | InstrKind::Method { .. }
            | InstrKind::Member { .. }
            | InstrKind::Field { .. }
            | InstrKind::ParentPlace { .. }
            | InstrKind::Spread(_) => Vec::new(),
            kind => kind.uses(),
        }
    }
}

struct Check<'a> {
    program: &'a Program,
    changing: &'a HashSet<FuncId>,
    views: Vec<View<'a>>,
    /// Bodies of language blocks right in each function.
    blocks: HashMap<FuncId, Vec<FuncId>>,
    errors: Vec<Error>,
}

impl Check<'_> {
    fn error(&mut self, span: Span, message: String) {
        self.errors.push(Error { span, message });
    }

    /// The kind of `borrow`, if this is a parameter with it.
    fn borrow(&self, path: &Path) -> Option<Borrow> {
        let Start::Var(function, var) = path.start else {
            return None;
        };
        let mut borrows = self.program.functions[function].borrows.iter();
        let found = borrows.find(|(param, _)| *param == var && path.steps.is_empty());
        found.map(|(_, kind)| *kind)
    }

    /// The borrowed parameter among these. `only_read` skips `borrow mut`.
    fn borrowed<'p>(
        &self,
        paths: impl IntoIterator<Item = &'p Path>,
        only_read: bool,
    ) -> Option<&'p Path> {
        paths.into_iter().find(|path| match self.borrow(path) {
            Some(Borrow::Read) => true,
            Some(Borrow::Mut) => !only_read,
            None => false,
        })
    }

    /// `box.items`, without what goes after an element.
    fn name(&self, path: &Path) -> String {
        let start = match path.start {
            Start::Var(function, var) => self.program.functions[function].vars[var].name.clone(),
            Start::Const(id) => Some(self.program.constants[id].name.clone()),
            Start::Value(..) => None,
        };
        let fields = path.steps.iter().map_while(|step| match step {
            Step::Field { name, .. } => Some(name.to_string()),
            Step::Item => None,
        });
        let start = start.filter(|name| name != SELF || path.steps.is_empty());
        let names: Vec<String> = start.into_iter().chain(fields).collect();
        if names.is_empty() {
            return "[ ]".into();
        }
        names.join(".")
    }

    fn function(&mut self, id: FuncId) {
        let function = &self.program.functions[id];
        for block in &function.blocks {
            for instr in &block.instrs {
                self.check_change(id, instr);
                self.check_kept(id, instr);
                self.check_assignment(id, instr);
                self.check_call(id, instr);
                self.check_lambda(id, instr);
            }
            let (value, kept) = match block.end {
                End::Return(value) | End::ReturnOut(value) => (value, function.kept),
                End::ReturnOuter(value) => {
                    let mut around = function;
                    while let Some(outer) = around.outer {
                        around = &self.program.functions[outer];
                    }
                    (value, around.kept)
                }
                End::Break(value) => (value, Kept::Always),
                _ => continue,
            };
            let last = block.instrs.last().map(|instr| instr.span);
            self.check_result(id, value, kept, last);
        }
    }

    /// Changes through `borrow` without `mut`.
    fn check_change(&mut self, id: FuncId, instr: &Instr) {
        let changed = self.views[id].changed(&instr.kind, self.changing);
        let Some(path) = self.borrowed(changed.iter().flat_map(Lying::paths), true) else {
            return;
        };
        let Start::Var(function, var) = path.start else {
            return;
        };
        let program = self.program;
        let ty = program.functions[function].vars[var].ty;
        let ty = type_name(&program.classes, &program.enums, &program.types, ty);
        let name = self.name(path);
        let message = format!(
            "`{name}` is borrowed only for reading, it cannot be changed here. To change it, \
             write `{name} : borrow mut {ty}`"
        );
        self.error(instr.span, message);
    }

    /// The parameter with `borrow` that this value is, and the place of the value in the code.
    fn borrowed_value(
        &self,
        id: FuncId,
        value: VarId,
        around: Span,
    ) -> Option<(String, Kind, Span)> {
        let view = &self.views[id];
        let kind = view.kind(value)?;
        let paths = view.paths(value);
        let path = self.borrowed(&paths, false)?;
        Some((self.name(path), kind, view.span(value, path, around)))
    }

    fn check_kept(&mut self, id: FuncId, instr: &Instr) {
        if self.assigned(id, instr).is_some() {
            return;
        }
        for value in self.views[id].kept(instr) {
            if let Some((name, kind, span)) = self.borrowed_value(id, value, instr.span) {
                self.error(span, saved(&name, kind));
            }
        }
        let function = &self.program.functions[id];
        let passed = passed(self.program, function, &instr.kind).unwrap_or_default();
        for arg in passed.args {
            if arg.borrow.is_none()
                && let Some((name, kind, span)) = self.borrowed_value(id, arg.var, instr.span)
            {
                let message = format!(
                    "`{name}` is borrowed, it cannot be saved: only a parameter with `borrow` can \
                     take it{}",
                    copy_hint(&name, kind)
                );
                self.error(span, message);
            }
        }
    }

    fn check_result(&mut self, id: FuncId, value: VarId, kept: Kept, last: Option<Span>) {
        if kept == Kept::Never {
            return;
        }
        // A block without instructions only gives a value made before it.
        let around = last.or_else(|| self.views[id].makers(value).last().map(|made| made.span));
        let Some(around) = around else { return };
        let Some((name, value_kind, span)) = self.borrowed_value(id, value, around) else {
            return;
        };
        let message = match kept {
            Kept::Borrowed(kind) => {
                let paths = self.views[id].paths(value);
                let kinds = paths.iter().filter_map(|path| self.borrow(path));
                if !kinds.chain([kind]).any(|kind| kind == Borrow::Mut) {
                    return;
                }
                twice(&name, value_kind, false)
            }
            _ => saved(&name, value_kind),
        };
        self.error(span, message);
    }

    /// The parameter with `borrow` that gets a new value here.
    fn assigned(&self, id: FuncId, instr: &Instr) -> Option<Path> {
        let path = match &instr.kind {
            InstrKind::Copy(_) | InstrKind::Move(_) => Path::var(id, instr.target),
            InstrKind::SetOuter(var, _) => self.views[id].outer(*var),
            InstrKind::Store { cell, .. } => self.views[id].paths(*cell).into_iter().next()?,
            _ => return None,
        };
        self.borrow(&path).map(|_| path)
    }

    fn check_assignment(&mut self, id: FuncId, instr: &Instr) {
        if let Some(path) = self.assigned(id, instr) {
            let name = self.name(&path);
            let kind = self.views[id].kind(instr.target).unwrap_or(Kind::Array);
            let kind = kind.name();
            let message = format!("`{name}` is borrowed, another {kind} cannot be assigned to it");
            self.error(instr.span, message);
        }
    }

    /// One call cannot get a value twice if it changes it at least once. A method of an element
    /// uses the whole array, and the block of the call works at the same time.
    fn check_call(&mut self, id: FuncId, instr: &Instr) {
        let view = &self.views[id];
        let Some(passed) = passed(self.program, view.function, &instr.kind) else {
            return;
        };
        let mut used: Vec<(Vec<Lying>, bool)> = Vec::new();
        if let Some(object) = passed.object {
            let change = change(self.program, view.function, &instr.kind, self.changing);
            used.push((view.lying(object), change.is_some()));
        }
        for arg in passed.args {
            // Without `borrow` the function gets its own copy of a struct.
            if arg.borrow.is_some() || view.is_collection(arg.var) {
                used.push((view.lying(arg.var), arg.borrow == Some(Borrow::Mut)));
            }
        }
        for (i, (values, changes)) in used.iter().enumerate() {
            for value in values {
                let mut before = used[..i].iter().flat_map(|(known, changes)| {
                    let known = known.iter();
                    known.map(|known| (known, *changes))
                });
                let met =
                    before.find(|(known, before)| (*changes || *before) && known.meets(value));
                let Some((known, _)) = met else { continue };
                // The one that has the other inside.
                let whole = if known.is_in(&value.path) {
                    value
                } else {
                    known
                };
                let is_element = whole.path.steps.contains(&Step::Item);
                let message = twice(&self.name(&whole.path), whole.kind, is_element);
                self.error(instr.span, message);
                return;
            }
        }
        if let Some(BlockSource::Code(block)) = instr.kind.block() {
            let mut seen: Vec<(Lying, bool)> = Vec::new();
            for (values, changes) in used {
                for value in values {
                    let same = seen.iter_mut().find(|(known, _)| known.path == value.path);
                    match same {
                        Some((_, before)) => *before |= changes,
                        None => seen.push((value, changes)),
                    }
                }
            }
            for (value, changes) in seen {
                self.check_block(*block, &value, changes);
            }
        }
    }

    /// The block of a call that got this value.
    fn check_block(&mut self, block: FuncId, value: &Lying, changes: bool) {
        let mut queue = vec![block];
        let mut wrong: Option<Span> = None;
        while let Some(id) = queue.pop() {
            queue.extend(self.blocks.get(&id).into_iter().flatten());
            let view = &self.views[id];
            for instr in instrs(view.function) {
                let is_used = if changes {
                    view.is_used(instr, value)
                } else {
                    let changed = view.changed(&instr.kind, self.changing);
                    changed.iter().any(|changed| changed.meets(value))
                };
                if is_used && wrong.is_none_or(|known| instr.span.start < known.start) {
                    wrong = Some(instr.span);
                }
            }
        }
        let Some(span) = wrong else { return };
        let name = self.name(&value.path);
        let message = if changes {
            format!("the call of this block changes `{name}`, the block cannot use it")
        } else {
            format!("the call of this block reads `{name}`, the block cannot change it")
        };
        self.error(span, message);
    }

    /// A lambda can live longer than the call, so it does not see borrowed parameters.
    fn check_lambda(&mut self, id: FuncId, instr: &Instr) {
        let InstrKind::Lambda { func, cells } = &instr.kind else {
            return;
        };
        for (cell, var) in cells.iter().enumerate() {
            let paths = self.views[id].paths(*var);
            let Some(path) = self.borrowed(&paths, false) else {
                continue;
            };
            let name = self.name(path);
            let span = self.seen_in(*func, cell).unwrap_or(instr.span);
            let message = format!(
                "`{name}` is borrowed, a lambda cannot see it: the lambda can live longer than \
                 the call"
            );
            self.error(span, message);
        }
    }

    /// The first place in the lambda with the variable from this cell.
    fn seen_in(&self, lambda: FuncId, cell: VarId) -> Option<Span> {
        let path = Path::var(lambda, cell);
        let mut found: Option<Span> = None;
        let mut queue = vec![lambda];
        while let Some(id) = queue.pop() {
            queue.extend(self.blocks.get(&id).into_iter().flatten());
            let view = &self.views[id];
            for instr in instrs(view.function) {
                if view.paths(instr.target).contains(&path)
                    && !view.has_name(instr.target)
                    && found.is_none_or(|known| instr.span.start < known.start)
                {
                    found = Some(instr.span);
                }
                // A lambda in this lambda gets the variable from it.
                if let InstrKind::Lambda { func, cells } = &instr.kind {
                    for (inner, var) in cells.iter().enumerate() {
                        if view.paths(*var).contains(&path)
                            && let Some(span) = self.seen_in(*func, inner)
                            && found.is_none_or(|known| span.start < known.start)
                        {
                            found = Some(span);
                        }
                    }
                }
            }
        }
        found
    }
}

fn saved(name: &str, kind: Kind) -> String {
    let (what, hint) = (kind.name(), copy_hint(name, kind));
    format!("`{name}` is borrowed, it cannot be saved: the {what} belongs to the caller{hint}")
}

fn copy_hint(name: &str, kind: Kind) -> String {
    match kind {
        Kind::Struct => format!(". For a copy write `{name}.with`"),
        _ => String::new(),
    }
}

fn twice(name: &str, kind: Kind, is_element: bool) -> String {
    let (what, note) = if is_element {
        ("elements of ", ", and indexes are not compared")
    } else {
        ("", "")
    };
    let kind = match kind {
        Kind::Array => "an array",
        Kind::Hash => "a hash",
        Kind::Set => "a set",
        Kind::Struct => "a struct",
    };
    format!(
        "this call uses {what}`{name}` twice and changes it: {kind} that is being changed cannot \
         be used in another way at the same time{note}"
    )
}

fn has_args(kind: &InstrKind) -> bool {
    matches!(kind, InstrKind::Method { args, .. } if !args.is_empty())
}
