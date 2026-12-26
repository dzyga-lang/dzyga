//! Which errors can leave each piece of the code: `raises`, `try` and what is left for `rescue`.

use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{ClassKind, Def, Type, TypeKind};

use super::classes::BUILTIN_TYPES;
use super::flow::Key;
use super::library::{ACTOR_ERRORS, CODE_ERRORS};
use super::outside::is_silent;
use super::rescue::Caught;
use super::scopes::{Missing, Named, ScopeId, with_article};
use super::{Builder, Code, Context};
use crate::names::{AWAIT, SELF, SUPER};
use crate::types::own_operator;
use crate::{
    BinaryOp, BlockSource, ClassId, FuncId, FunctionType, InstrKind, Miss, Misses, Program,
    SpreadCall, Ty, VarId,
};

/// An error that can leave some code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fault {
    /// Any error: `raises Error`.
    Any,
    Only(ClassId),
    /// Whatever the `&block` of this function raises. It is known only where the block is written.
    Block,
    /// Maybe there is an error, but we know nothing about it: the code is in a dynamic file or its
    /// types are not known. It can be caught, but this is not required.
    Unknown,
    /// The actor that is called here can fall or be late with its answer. A `rescue` around gets an
    /// error, and without it the one who waits falls too, so nobody has to name this error.
    Miss(Miss),
}

impl Fault {
    /// Whether we know that there can be an error.
    pub fn is_sure(self) -> bool {
        !matches!(self, Self::Unknown | Self::Miss(_))
    }
}

/// An error and the place it comes from.
#[derive(Clone)]
pub struct Thrown {
    fault: Fault,
    /// The call or the `raise`.
    span: Span,
    /// The name of what is called. `None` for `raise`.
    name: Option<Rc<str>>,
    /// Whether there is already an error message about it.
    told: bool,
}

/// What a function can raise and its name.
#[derive(Clone)]
pub struct Raises {
    name: Rc<str>,
    faults: Rc<[Fault]>,
    /// Whether the code is in a dynamic file: for ordinary code any error can come from there.
    is_dynamic: bool,
}

/// What is known about an error in a variable besides its type.
#[derive(Clone, Default)]
pub struct Note {
    /// The error is one of these.
    pub classes: Option<Rc<[ClassId]>>,
    /// What came to `rescue`: `raise e` raises only this.
    faults: Option<Rc<[Fault]>>,
}

impl Note {
    pub fn of(classes: Rc<[ClassId]>) -> Self {
        Self {
            classes: Some(classes),
            faults: None,
        }
    }
}

/// What has been caught by the `rescue` parts above.
#[derive(Default)]
pub struct CaughtAbove {
    all: bool,
    classes: Vec<ClassId>,
}

/// The same errors always give the same list. `None` is any error.
pub fn error_list(mut raises: Vec<Option<ClassId>>) -> Vec<Option<ClassId>> {
    if raises.contains(&None) {
        return vec![None];
    }
    raises.sort_unstable();
    raises.dedup();
    raises
}

impl Context {
    /// The error with this name in `raises`, `None` is any error.
    fn raised_type(&self, scope: ScopeId, ty: &Type) -> Result<Option<ClassId>, Option<String>> {
        let TypeKind::Named { path, args } = &ty.kind else {
            let message = "after `raises` there must be a name of an error: `raises NotFound`";
            return Err(Some(message.into()));
        };
        let name = path.join("::");
        if !args.is_empty() {
            return Err(Some(format!("`{name}` has no types in parentheses")));
        }
        if name == "Error" {
            return Ok(None);
        }
        let what = if BUILTIN_TYPES.contains(&name.as_str()) {
            "a built-in type"
        } else {
            let names: Vec<&str> = path.iter().map(String::as_str).collect();
            match self.find_path(scope, &names) {
                Ok(Named::Class(id)) => match self.classes[id].kind {
                    ClassKind::Error => return Ok(Some(id)),
                    kind => with_article(kind),
                },
                Ok(Named::Enum(_)) => "an `enum`",
                Ok(Named::Module(_)) => "a module",
                Ok(Named::Const(_)) => "a constant",
                Ok(Named::Table(_)) => "a shared table",
                Ok(Named::Root) => "a supervisor",
                Err(Missing::Error(_)) if names.len() == 1 => {
                    return Err(Some(format!("there is no error `{name}`")));
                }
                Err(Missing::Error(message)) => return Err(Some(message)),
                Err(Missing::Told | Missing::Parent(_)) => return Err(None),
            }
        };
        let message = format!("`{name}` is {what}, but a valid error name is needed here");
        Err(Some(message))
    }

    /// Reports wrong names after `raises`.
    pub fn check_raises(&mut self, scope: ScopeId, raises: &[Type]) {
        for ty in raises {
            if let TypeKind::Named { path, .. } = &ty.kind
                && let Some(message) = self.closed_path(scope, path)
            {
                self.error(ty.span, message);
            } else if let Err(Some(message)) = self.raised_type(scope, ty) {
                self.type_error(ty.span, message);
            }
        }
    }

    /// The errors in the type of a lambda. `check_raises` tells about wrong names.
    pub fn lambda_raises(&self, scope: ScopeId, raises: &[Type]) -> Vec<Option<ClassId>> {
        let raises = raises
            .iter()
            .filter_map(|ty| self.raised_type(scope, ty).ok())
            .filter(|class| !class.is_some_and(|class| self.is_code_error(class)));
        error_list(raises.collect())
    }

    /// The errors after `raises` in the signature.
    pub fn declared(&self, scope: ScopeId, raises: &[Type]) -> Vec<Fault> {
        let raises = raises.iter().map(|ty| match self.raised_type(scope, ty) {
            Ok(None) => Some(Fault::Any),
            // Nobody has to name or catch an error in the code.
            Ok(Some(id)) => (!self.is_code_error(id)).then_some(Fault::Only(id)),
            // It has been reported, there is no need to report everything that follows from it.
            Err(_) => Some(Fault::Unknown),
        });
        raises.flatten().collect()
    }

    /// What calls of this function can raise by its first line.
    pub fn known_faults(&self, func: FuncId) -> Vec<Fault> {
        let known = self.raises.get(&func);
        known.map_or(Vec::new(), |known| known.faults.to_vec())
    }

    pub fn note_raises(&mut self, scope: ScopeId, def: &Def, func: FuncId) {
        let mut faults = self.declared(scope, &def.raises);
        let is_dynamic = self.is_dynamic(def.name_span);
        if is_dynamic {
            faults.push(Fault::Unknown);
        }
        let raises = Raises {
            name: def.name.as_str().into(),
            faults: faults.into(),
            is_dynamic,
        };
        self.raises.insert(func, raises);
    }

    /// Default values of parameters and fields from a dynamic file. `name` is what is called.
    pub fn note_dynamic_default(&mut self, name: &str, func: FuncId) {
        let raises = Raises {
            name: name.into(),
            faults: [Fault::Unknown].into(),
            is_dynamic: true,
        };
        self.raises.insert(func, raises);
    }

    /// The first error of `raises` that the parent method does not have, and where it is written.
    pub fn extra_error(
        &self,
        (scope, raises): (ScopeId, &[Type]),
        (known_scope, known): (ScopeId, &[Type]),
    ) -> Option<(Span, String)> {
        let known = self.declared(known_scope, known);
        if known.contains(&Fault::Any) || known.contains(&Fault::Unknown) {
            return None;
        }
        let faults = self.declared(scope, raises).into_iter().zip(raises);
        let mut extra = faults.filter(|(fault, _)| fault.is_sure() && !self.allows(&known, *fault));
        let (fault, ty) = extra.next()?;
        Some((ty.span, self.fault_names(&[fault])))
    }

    /// Whether these errors include `got`: the error itself or its ancestor.
    pub fn allows(&self, known: &[Fault], got: Fault) -> bool {
        known.iter().any(|known| match (*known, got) {
            (Fault::Only(want), Fault::Only(got)) => self.is_heir(got, want),
            (known, got) => known == got,
        })
    }

    /// Whether this is the error `ancestor` itself or its heir.
    pub fn is_heir(&self, error: ClassId, ancestor: ClassId) -> bool {
        let next = |id: &ClassId| self.classes[*id].parent;
        std::iter::successors(Some(error), next).any(|id| id == ancestor)
    }

    /// Whether these errors of a block include `got`. `None` is any error.
    pub fn expects(&self, want: &[Option<ClassId>], got: Option<ClassId>) -> bool {
        want.iter().any(|want| match (want, got) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(want), Some(got)) => self.is_heir(got, *want),
        })
    }

    /// "`NotFound`, `Invalid`"
    pub fn fault_names(&self, faults: &[Fault]) -> String {
        let mut names = Vec::new();
        for fault in faults {
            let name = match fault {
                Fault::Any => "`Error`".to_string(),
                Fault::Only(id) => format!("`{}`", self.classes[*id].name),
                Fault::Block | Fault::Unknown | Fault::Miss(_) => continue,
            };
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names.join(", ")
    }
}

impl Context {
    /// The error of the language about a call of an actor without an answer, if there are actors.
    pub fn miss_class(&self, miss: Miss) -> Option<ClassId> {
        self.known_library_class(miss.name())
    }

    /// Whether this is `ActorError` of the language or its heir.
    pub fn is_miss(&self, class: ClassId) -> bool {
        // A program cannot have its own heirs.
        let mut all = ACTOR_ERRORS.iter();
        all.any(|name| self.known_library_class(name) == Some(class))
    }

    /// Whether this is an error in the code itself: `CodeError` of the language or its heir.
    pub fn is_code_error(&self, class: ClassId) -> bool {
        let parent = self.known_library_class(CODE_ERRORS[0]);
        parent.is_some_and(|parent| self.is_heir(class, parent))
    }

    /// `CodeError` is the first one. Empty if the program cannot catch them.
    pub fn code_errors(&self) -> Vec<ClassId> {
        let all = CODE_ERRORS.iter();
        all.filter_map(|name| self.known_library_class(name))
            .collect()
    }

    /// The program can catch an error in the code without naming it.
    pub fn want_code_errors(&self) {
        self.library_class(CODE_ERRORS[0]);
    }

    pub fn miss_classes(&self) -> [Option<ClassId>; 2] {
        Miss::ALL.map(|miss| self.miss_class(miss))
    }

    /// The program gets these errors even if it does not name them.
    pub fn want_misses(&self) {
        if self.classes.iter().any(|class| class.is_actor()) {
            self.library_class(Miss::Down.name());
        }
    }

    /// Which errors about actors are among these. `None` is `Error`.
    pub fn misses_in(&self, classes: &[Option<ClassId>]) -> Misses {
        Misses::of(|miss| {
            let class = self.miss_class(miss);
            class.is_some_and(|class| self.expects(classes, Some(class)))
        })
    }

    pub fn def_misses(&self, scope: ScopeId, def: &Def) -> Misses {
        self.misses_in(&self.lambda_raises(scope, &def.raises))
    }
}

fn in_type(ty: &FunctionType) -> Vec<Fault> {
    let raises = ty.raises.iter();
    raises
        .map(|raised| raised.map_or(Fault::Any, Fault::Only))
        .collect()
}

impl Builder<'_> {
    /// How many errors can already leave this code: for `thrown_since`.
    pub fn thrown_now(&self) -> usize {
        self.f.thrown.len()
    }

    /// Takes away everything that was added after `thrown_now`.
    pub fn thrown_since(&mut self, start: usize) -> Vec<Thrown> {
        self.f.thrown.split_off(start)
    }

    /// How many error messages there are: after a new one we do not know everything about the code.
    pub fn told_now(&self) -> usize {
        self.cx.errors.len() + self.cx.type_errors.len()
    }

    // Calls

    /// What `kind` itself can raise, without its block, and the name of what it calls. All
    /// instructions are named, so that a new one does not count as safe by accident.
    pub fn faults_of(&self, kind: &InstrKind) -> (Rc<str>, Vec<Fault>) {
        let nothing = || ("".into(), Vec::new());
        let ty = |var: &VarId| self.f.vars[*var].ty;
        match kind {
            InstrKind::Place(read) => self.faults_of(read),
            InstrKind::Call { func, .. } => self.function_faults(*func).unwrap_or_else(nothing),
            InstrKind::Method { receiver, name, .. } => self.method_faults(ty(receiver), name),
            InstrKind::Member { object, name, .. } => self.method_faults(ty(object), name),
            InstrKind::Index { target, .. } => match self.cx.without_nil(ty(target)).class() {
                Some(_) => self.method_faults(ty(target), "[]"),
                None => nothing(),
            },
            InstrKind::Binary { op, left, .. } => self.operator_faults(*op, ty(left)),
            InstrKind::CallBlock { level, .. } => ("call".into(), self.own_block_faults(*level)),
            InstrKind::RunExample(_) => ("run".into(), vec![Fault::Unknown]),
            InstrKind::Gets { error } => ("gets".into(), vec![Fault::Only(*error)]),
            InstrKind::ParseJson { ty, error, .. } => self.json_faults(*ty, *error),
            InstrKind::New(class) => {
                let maker = self.classes()[*class].maker();
                (maker.into(), self.new_faults(*class))
            }
            InstrKind::Build { class, .. } => (SUPER.into(), self.new_faults(*class)),
            InstrKind::Spawn { class, .. } => {
                let maker = self.classes()[*class].maker();
                (maker.into(), self.new_faults(*class))
            }
            InstrKind::Spread(spread) => match &spread.call {
                SpreadCall::Function { func, .. } => {
                    self.function_faults(*func).unwrap_or_else(nothing)
                }
                SpreadCall::Method { receiver, name, .. } => self.method_faults(ty(receiver), name),
                SpreadCall::Block { level } => ("call".into(), self.own_block_faults(*level)),
                SpreadCall::Array => nothing(),
            },
            // It raises only what its `rust def` names, see `rust_call`.
            InstrKind::Rust { .. } => nothing(),
            InstrKind::Nil
            | InstrKind::Bool(..)
            | InstrKind::Int(..)
            | InstrKind::Float(..)
            | InstrKind::Symbol(..)
            | InstrKind::Str(..)
            | InstrKind::Copy(..)
            | InstrKind::Move(..)
            | InstrKind::Outer(..)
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
            | InstrKind::SetIndex { .. }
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
            | InstrKind::Ready(..)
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
            | InstrKind::Old(..)
            | InstrKind::Quote { .. }
            | InstrKind::Exit(..)
            | InstrKind::Dbg { .. }
            | InstrKind::Debugger { .. }
            | InstrKind::Log { .. }
            | InstrKind::Timer { .. }
            | InstrKind::Publish(..)
            | InstrKind::EnvVar(..)
            | InstrKind::Environment
            | InstrKind::Sequence(..)
            | InstrKind::ReadFile(..)
            | InstrKind::Stub { .. }
            | InstrKind::Type(..)
            | InstrKind::ToJson(..) => nothing(),
        }
    }

    /// The name of the method of another actor that `kind` calls.
    fn message_of(&self, kind: &InstrKind) -> Option<Rc<str>> {
        let actor = |var: &VarId| {
            let id = self.cx.without_nil(self.f.vars[*var].ty).class()?;
            let class = self.cx.described.get(id).filter(|class| class.is_actor());
            class.filter(|_| !self.is_self(*var))
        };
        let method = |var: &VarId, name: &str| {
            if name == AWAIT && self.cx.types.answer(self.f.vars[*var].ty).is_some() {
                return Some(AWAIT.into());
            }
            Some(actor(var)?.method(name)?.name.clone())
        };
        match kind {
            InstrKind::Place(read) => self.message_of(read),
            InstrKind::Spawn { class, .. } => {
                let class = &self.classes()[*class];
                let is_keyed = class.keyed.is_some();
                Some(if is_keyed { "at" } else { class.maker() }.into())
            }
            InstrKind::Method { receiver, name, .. }
            | InstrKind::Member {
                object: receiver,
                name,
                ..
            } => method(receiver, name),
            InstrKind::Spread(spread) => match &spread.call {
                SpreadCall::Method { receiver, name, .. } => method(receiver, name),
                _ => None,
            },
            InstrKind::Index { target, .. } => method(target, "[]"),
            InstrKind::SetIndex { target, .. } => method(target, "[]="),
            InstrKind::SetName { object, name, .. } => method(object, &format!("{name}=")),
            InstrKind::Binary { op, left, .. } => {
                Some(own_operator(actor(left)?, *op)?.name.clone())
            }
            InstrKind::Text(value) | InstrKind::Shown(value) => method(value, "to_s"),
            InstrKind::Hash(value) => method(value, "hash"),
            InstrKind::Nil
            | InstrKind::Bool(..)
            | InstrKind::Int(..)
            | InstrKind::Float(..)
            | InstrKind::Symbol(..)
            | InstrKind::Str(..)
            | InstrKind::Copy(..)
            | InstrKind::Move(..)
            | InstrKind::Outer(..)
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
            | InstrKind::Plain(..)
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
            | InstrKind::Single(..)
            | InstrKind::Pool(..)
            | InstrKind::StartPool(..)
            | InstrKind::Seed { .. }
            | InstrKind::Field { .. }
            | InstrKind::ParentPlace { .. }
            | InstrKind::SetField { .. }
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
            | InstrKind::Old(..)
            | InstrKind::Quote { .. }
            | InstrKind::Exit(..)
            | InstrKind::Dbg { .. }
            | InstrKind::Debugger { .. }
            | InstrKind::Log { .. }
            | InstrKind::Timer { .. }
            | InstrKind::Publish(..)
            | InstrKind::Gets { .. }
            | InstrKind::EnvVar(..)
            | InstrKind::Environment
            | InstrKind::Sequence(..)
            | InstrKind::ReadFile(..)
            | InstrKind::RunExample(..)
            | InstrKind::Stub { .. }
            | InstrKind::Type(..)
            | InstrKind::ToJson(..)
            | InstrKind::Rust { .. }
            | InstrKind::ParseJson { .. } => None,
        }
    }

    /// Whether this is `self`, maybe read from a cell of a lambda or from the code around a block.
    fn is_self(&self, var: VarId) -> bool {
        let is_named = |code: &Code, var: VarId| code.vars[var].name.as_deref() == Some(SELF);
        if is_named(&self.f, var) {
            return true;
        }
        let blocks = self.f.blocks.iter().rev();
        let mut instrs = blocks.flat_map(|block| block.instrs.iter().rev());
        let made = instrs.find(|instr| instr.target == var);
        made.is_some_and(|instr| match &instr.kind {
            InstrKind::Load(from) => is_named(&self.f, *from),
            InstrKind::Outer(from) => {
                is_named(&self.outer[self.outer.len() - from.level], from.var)
            }
            _ => false,
        })
    }

    /// Whether a `rescue` around this place catches this. A block is a part of the function it is
    /// written in.
    fn catches(&self, miss: Miss) -> bool {
        let mut codes = self.outer.iter().chain([&self.f]);
        codes.any(|code| code.caught_misses.iter().any(|caught| caught.has(miss)))
    }

    /// Whether this error is in `raises` of the function around this place.
    fn passes(&self, miss: Miss) -> bool {
        self.outer.first().unwrap_or(&self.f).passes.has(miss)
    }

    fn function_faults(&self, func: FuncId) -> Option<(Rc<str>, Vec<Fault>)> {
        let raises = self.cx.raises.get(&func)?;
        let faults = if !raises.is_dynamic || self.is_dynamic {
            raises.faults.to_vec()
        } else if is_silent(&raises.name) {
            // There is no place for `try`: an error becomes a `panic`.
            Vec::new()
        } else {
            vec![Fault::Any]
        };
        Some((raises.name.clone(), faults))
    }

    pub fn new_faults(&self, class: ClassId) -> Vec<Fault> {
        let is_error = self.cx.classes[class].kind == ClassKind::Error;
        if !self.cx.has_dynamic_code(class) || is_error && !self.is_dynamic {
            Vec::new()
        } else if self.is_dynamic {
            vec![Fault::Unknown]
        } else {
            vec![Fault::Any]
        }
    }

    fn method_faults(&self, receiver: Ty, name: &str) -> (Rc<str>, Vec<Fault>) {
        let receiver = self.cx.without_nil(receiver);
        let faults = match (receiver.class(), receiver) {
            // Nobody knows what kind of collection it is.
            (Some(id), _) if self.cx.classes[id].is_library_enumerable() => vec![Fault::Unknown],
            (Some(id), _) => {
                let class = self.cx.described.get(id);
                let method = class.and_then(|class| class.method(class.runs(name)));
                let found = method.and_then(|method| self.function_faults(method.func));
                found.map_or_else(Vec::new, |(_, faults)| faults)
            }
            (None, Ty::Function(id)) if name == "call" => in_type(&self.cx.types.function_type(id)),
            (None, Ty::Future(id)) if name == AWAIT => in_type(&self.cx.types.function_type(id)),
            (None, Ty::Unknown) => vec![Fault::Unknown],
            _ => Vec::new(),
        };
        (name.into(), faults)
    }

    fn operator_faults(&self, op: BinaryOp, left: Ty) -> (Rc<str>, Vec<Fault>) {
        let left = self.cx.without_nil(left);
        let class = left.class().and_then(|id| self.cx.described.get(id));
        let method = class.and_then(|class| own_operator(class, op));
        let found = method.and_then(|method| self.function_faults(method.func));
        let faults = match found {
            Some((_, faults)) => faults,
            None if left == Ty::Unknown => vec![Fault::Unknown],
            None => Vec::new(),
        };
        (op.text().into(), faults)
    }

    /// What the `&block` of the function `level` language blocks above can raise.
    fn own_block_faults(&self, level: usize) -> Vec<Fault> {
        match self.own_block(level) {
            Some(ty) if !ty.raises.is_empty() => in_type(&ty),
            _ => vec![Fault::Block],
        }
    }

    /// What `&f` or `&block` with this type can raise.
    pub fn passed_faults(&self, source: &BlockSource, ty: Option<&FunctionType>) -> Vec<Fault> {
        match (source, ty) {
            (BlockSource::Own { level, .. }, _) => self.own_block_faults(*level),
            (_, Some(ty)) => in_type(ty),
            (_, None) => vec![Fault::Unknown],
        }
    }

    /// The call is about to get into the IR: remembers what it can raise and checks that there is a
    /// `try`.
    pub fn note_faults(&mut self, target: VarId, kind: &InstrKind, span: Span) {
        let (mut name, mut faults) = self.faults_of(kind);
        if let Some(called) = self.message_of(kind) {
            // Nobody waits for the end of `spawn` with a clock.
            let is_spawn = matches!(kind, InstrKind::Spawn { .. });
            for miss in Misses::of(|miss| miss == Miss::Down || !is_spawn).iter() {
                let leaves = self.passes(miss) && !self.catches(miss) && !is_silent(&called);
                faults.push(match self.cx.miss_class(miss).filter(|_| leaves) {
                    Some(class) => Fault::Only(class),
                    None => Fault::Miss(miss),
                });
            }
            name = called;
        }
        if self.f.is_making {
            // A setter inside `new` of a dynamic class: the error goes through `new`.
            self.f.raises_of.push((target, vec![None]));
        } else if !self.is_dynamic && !self.cx.dynamic.is_empty() && !faults.is_empty() {
            let raises = faults.iter().map(|fault| match fault {
                Fault::Only(id) => Some(*id),
                Fault::Miss(miss) => self.cx.miss_class(*miss),
                Fault::Any | Fault::Block | Fault::Unknown => None,
            });
            self.f
                .raises_of
                .push((target, error_list(raises.collect())));
        }
        let mut inside = Vec::new();
        // There is no place for `try` before a call with `&`.
        let mut is_free = true;
        if let Some(source) = kind.block() {
            let ready = self.f.ready.as_mut();
            match ready.filter(|ready| ready.source == *source) {
                Some(ready) => {
                    is_free = ready.is_free;
                    inside = std::mem::take(&mut ready.thrown);
                }
                None => {
                    inside = Self::thrown_by(self.passed_faults(source, None), &name);
                }
            }
            for thrown in inside.iter_mut().filter(|_| is_free) {
                thrown.span = span;
            }
        }
        if faults.is_empty() && inside.is_empty() {
            return;
        }
        let is_sure = faults.iter().any(|fault| fault.is_sure());
        if is_sure && let Some(why) = &self.f.no_try {
            let names = self.cx.fault_names(&faults);
            let message = format!("`{name}` can raise {names}, {why}");
            self.type_error(span, message);
            return;
        }
        let mut told = false;
        if self.f.tries == 0 && is_sure {
            told = true;
            // `call_block` tells about the block itself.
            let is_block = matches!(kind, InstrKind::CallBlock { .. })
                || matches!(kind, InstrKind::Spread(spread)
                    if matches!(spread.call, SpreadCall::Block { .. }));
            if !is_block {
                let names = self.cx.fault_names(&faults);
                let advice = match kind {
                    InstrKind::Gets { .. } if self.f.by_full_name => {
                        "`try Kernel.gets` or `rescue` after it"
                    }
                    InstrKind::Gets { .. } => "`try gets` or `rescue` after it",
                    _ => "`try` before the call or `rescue` after it",
                };
                let message = format!("`{name}` can raise {names}: write {advice}");
                self.type_error(span, message);
            }
        } else if self.f.tries == 0
            && !is_free
            && inside.iter().any(|one| one.fault.is_sure() && !one.told)
        {
            told = true;
            let inside: Vec<Fault> = inside.iter().map(|one| one.fault).collect();
            let names = self.cx.fault_names(&inside);
            let names = if names.is_empty() {
                names
            } else {
                format!(" ({names})")
            };
            let called = self.called(kind).unwrap_or(name.clone());
            let message = format!(
                "an error from the block{names} interrupts `{called}` too, `try` is needed before \
                 the call"
            );
            self.type_error(span, message);
        }
        let own = faults.into_iter().map(|fault| Thrown {
            fault,
            span,
            name: Some(name.clone()),
            told: false,
        });
        let new = own.chain(inside).map(|mut one| {
            one.told |= told;
            one
        });
        self.f.thrown.extend(new);
    }

    /// The name of the function with a block, also if it raises nothing itself.
    fn called(&self, kind: &InstrKind) -> Option<Rc<str>> {
        match kind {
            InstrKind::Call { func, .. } if *func == Program::LOOP => Some("loop".into()),
            InstrKind::Call { func, .. } => Some(self.cx.raises.get(func)?.name.clone()),
            InstrKind::Method { name, .. } => Some(name.clone()),
            InstrKind::Spread(spread) => match &spread.call {
                SpreadCall::Function { name, .. } | SpreadCall::Method { name, .. } => {
                    Some(name.clone())
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// Instructions of `code` stand where `try` cannot be written. `why` is the end of the error.
    pub fn without_try<T>(&mut self, why: String, code: impl FnOnce(&mut Self) -> T) -> T {
        let around = self.f.no_try.replace(why);
        let result = code(self);
        self.f.no_try = around;
        result
    }

    /// `call.run` of a decorator that is checked without a method: it can raise anything.
    pub fn note_any_fault(&mut self, name: &str, span: Span) {
        self.f.thrown.push(Thrown {
            fault: Fault::Any,
            span,
            name: Some(name.into()),
            told: false,
        });
    }

    // `raise`

    /// `raise` of this value. `note` is what is known about the variable it is read from.
    pub fn note_raise(&mut self, value: VarId, note: Option<Note>, span: Span) {
        if !self.is_reachable() {
            return;
        }
        let note = note.unwrap_or_default();
        let faults = match (note.faults, note.classes, self.f.vars[value].ty) {
            (Some(faults), ..) => faults.to_vec(),
            (None, Some(classes), _) => classes.iter().map(|id| Fault::Only(*id)).collect(),
            (None, None, Ty::Error(Some(id))) => vec![Fault::Only(id)],
            (None, None, Ty::Error(None)) => vec![Fault::Any],
            _ => vec![Fault::Unknown],
        };
        let faults = faults.into_iter().filter(|fault| match fault {
            Fault::Only(id) => !self.cx.is_code_error(*id),
            _ => true,
        });
        let faults: Vec<Fault> = faults.collect();
        self.f.thrown.extend(faults.into_iter().map(|fault| Thrown {
            fault,
            span,
            name: None,
            told: false,
        }));
    }

    // `rescue`

    /// Takes the errors that a `rescue` with these types catches. `left` is what has not been
    /// caught above. `is_known` is whether we know everything about the code.
    pub fn catch(
        &mut self,
        left: &mut Vec<Thrown>,
        above: &mut CaughtAbove,
        types: &[(Caught, Span)],
        whole: Span,
        is_known: bool,
    ) -> Vec<Thrown> {
        let mut found = Vec::new();
        let misses = self.cx.miss_classes();
        let any = types
            .iter()
            .any(|(caught, _)| matches!(caught, Caught::Any));
        let mut here: Vec<Option<ClassId>> = Vec::new();
        for (caught, span) in types {
            let span = if types.len() == 1 { whole } else { *span };
            let id = match caught {
                Caught::Any => None,
                Caught::Only(id) => Some(*id),
            };
            let name = id.map_or("Error".into(), |id| self.cx.classes[id].name.to_string());
            let problem = if here.contains(&id) {
                Some(format!("`{name}` is already in this list"))
            } else if any && id.is_some() {
                Some(format!(
                    "`Error` catches any error, so `{name}` is not needed here"
                ))
            } else if let Some(other) = id.and_then(|id| self.caught_with(id, types)) {
                let other = &self.cx.classes[other].name;
                Some(format!(
                    "`{other}` catches `{name}` too, so `{name}` is not needed here"
                ))
            } else if above.all || id.is_some_and(|id| above.classes.contains(&id)) {
                Some(format!("`{name}` has already been caught above"))
            } else if let Some(other) = id.and_then(|id| {
                let mut above = above.classes.iter();
                above.find(|other| self.cx.is_heir(id, **other))
            }) {
                let other = &self.cx.classes[*other].name;
                Some(format!(
                    "`{name}` has already been caught above: `rescue {other}` catches it too"
                ))
            } else if id.is_none_or(|id| self.cx.is_code_error(id) || self.cx.is_miss(id)) {
                // Almost any line can raise an error in the code, and any call can wait for an
                // actor.
                None
            } else {
                let fits = |one: &Thrown| match (one.fault, id) {
                    // `raises HttpError` can turn out to be its heir.
                    (Fault::Only(got), Some(id)) => {
                        self.cx.is_heir(got, id) || self.cx.is_heir(id, got)
                    }
                    (Fault::Miss(_), Some(_)) => false,
                    _ => true,
                };
                (!left.iter().any(fits))
                    .then(|| format!("there is nothing to catch: `{name}` cannot come from here"))
            };
            here.push(id);
            if let Some(message) = problem.filter(|_| is_known) {
                self.type_error(span, message);
            }
        }
        for id in here {
            let Some(id) = id else {
                above.all = true;
                found.append(left);
                continue;
            };
            above.classes.push(id);
            let mut may_be = false;
            left.retain(|one| {
                let fits = match one.fault {
                    Fault::Only(got) => self.cx.is_heir(got, id),
                    Fault::Miss(miss) => {
                        misses[miss as usize].is_some_and(|class| self.cx.is_heir(class, id))
                    }
                    _ => false,
                };
                if fits {
                    found.push(one.clone());
                }
                // Any error may be this one too, and so may its ancestor.
                may_be |= match one.fault {
                    Fault::Only(got) => !fits && self.cx.is_heir(id, got),
                    Fault::Miss(_) => false,
                    _ => true,
                };
                !fits
            });
            may_be &= !self.cx.is_code_error(id);
            if may_be && !found.iter().any(|one| one.fault == Fault::Only(id)) {
                found.push(Thrown {
                    fault: Fault::Only(id),
                    span: whole,
                    name: None,
                    told: false,
                });
            }
        }
        // `raise e` will raise it as any other error.
        for one in &mut found {
            if let Fault::Miss(miss) = one.fault {
                one.fault = misses[miss as usize].map_or(Fault::Unknown, Fault::Only);
            }
        }
        found
    }

    /// The ancestor of this error in the same list of `rescue`.
    fn caught_with(&self, id: ClassId, types: &[(Caught, Span)]) -> Option<ClassId> {
        types.iter().find_map(|(caught, _)| match caught {
            Caught::Only(other) if *other != id && self.cx.is_heir(id, *other) => Some(*other),
            _ => None,
        })
    }

    /// What is known about the variable after `rescue`.
    pub fn caught_note(types: &[(Caught, Span)], found: &[Thrown]) -> Note {
        let classes = types.iter().map(|(caught, _)| match caught {
            Caught::Any => None,
            Caught::Only(id) => Some(*id),
        });
        let classes: Option<Rc<[ClassId]>> = classes.collect();
        let mut faults: Vec<Fault> = Vec::new();
        for one in found {
            if !faults.contains(&one.fault) {
                faults.push(one.fault);
            }
        }
        Note {
            classes: classes.filter(|classes| classes.len() > 1),
            faults: Some(faults.into()),
        }
    }

    /// Errors that were not caught go on.
    pub fn throw_again(&mut self, left: Vec<Thrown>) {
        self.f.thrown.extend(left);
    }

    /// Whether there is nothing to the right of `try` that could raise an error.
    pub fn check_useless_try(&mut self, start: usize, told: usize, word: Span) {
        // Without a `rescue` or `raises` the fall of an actor goes past any `try`.
        let mut thrown = self.f.thrown[start..].iter();
        let is_needed = thrown.any(|one| match one.fault {
            Fault::Miss(miss) => self.catches(miss),
            _ => true,
        });
        if !is_needed && self.told_now() == told && self.is_reachable() {
            let message = "nothing here can raise an error, `try` is not needed";
            self.type_error(word, message.into());
        }
    }

    // Variables

    pub fn set_note(&mut self, key: Key, note: Note) {
        self.cx.notes.insert(key, note);
    }

    /// What is known about the error in this variable.
    pub fn note_of(&mut self, name: &str) -> Option<Note> {
        let key = self.key(name)?;
        self.cx.notes.get(&key).cloned()
    }

    // The end of the code

    /// Errors of `def` must be in its `raises`.
    pub fn check_declared(&mut self, def: &Def) {
        // An error of a dynamic function can be any.
        if self.cx.is_dynamic(def.name_span) {
            return;
        }
        let declared = self.cx.declared(self.scope, &def.raises);
        if declared.contains(&Fault::Any) || declared.contains(&Fault::Unknown) {
            return;
        }
        let name = &def.name;
        self.tell_thrown(&declared, |cx, extra| {
            // Nothing else is needed next to `Error`, and no heirs next to their ancestor.
            let all: Vec<Fault> = if extra.contains(&Fault::Any) {
                vec![Fault::Any]
            } else {
                let all: Vec<Fault> = declared.iter().chain(extra).copied().collect();
                let is_needed = |one: &Fault| {
                    let mut others = all.iter().filter(|other| *other != one);
                    !others.any(|other| cx.allows(&[*other], *one))
                };
                all.iter().copied().filter(is_needed).collect()
            };
            let all = cx.fault_names(&all).replace('`', "");
            format!(
                "but `{name}` does not say so. Catch the error with `rescue` or add it to the \
                 first line: `raises {all}`"
            )
        });
    }

    /// No error can leave this code: `why` tells what it is.
    pub fn check_no_errors(&mut self, why: &str) {
        self.tell_thrown(&[], |_, _| format!("{why}. Catch it: `(... rescue ...)`"));
    }

    /// Errors of a language block whose type has `raises`.
    pub fn check_block_raises(&mut self, allowed: &[Option<ClassId>]) {
        if allowed.is_empty() || allowed.contains(&None) {
            return;
        }
        let allowed: Vec<Fault> = allowed
            .iter()
            .flatten()
            .map(|id| Fault::Only(*id))
            .collect();
        self.tell_thrown(&allowed, |cx, _| {
            let may = cx.fault_names(&allowed);
            format!("but this block can only raise {may}")
        });
    }

    /// Reports all errors that are not in `allowed`, once for each place they come from. `why` is
    /// the end of the message.
    fn tell_thrown(&mut self, allowed: &[Fault], why: impl Fn(&Context, &[Fault]) -> String) {
        let mut places: Vec<(Span, Option<Rc<str>>, Vec<Fault>)> = Vec::new();
        for one in &mut self.f.thrown {
            let is_fine = matches!(one.fault, Fault::Block | Fault::Unknown | Fault::Miss(_));
            if one.told || is_fine || self.cx.allows(allowed, one.fault) {
                continue;
            }
            match places.iter_mut().find(|(span, ..)| *span == one.span) {
                Some((_, _, faults)) if faults.contains(&one.fault) => {}
                Some((_, _, faults)) => faults.push(one.fault),
                None => places.push((one.span, one.name.clone(), vec![one.fault])),
            }
            one.told = true;
        }
        for (span, name, faults) in places {
            let names = self.cx.fault_names(&faults);
            let why = why(self.cx, &faults);
            let message = match name {
                Some(name) => format!("`{name}` can raise {names}, {why}"),
                None => format!("{names} is raised here, {why}"),
            };
            self.type_error(span, message);
        }
    }

    /// The errors for the type of a lambda that ends here.
    pub fn raises_here(&self) -> Vec<Option<ClassId>> {
        let raises = self.f.thrown.iter().filter_map(|one| match one.fault {
            Fault::Any => Some(None),
            Fault::Only(id) => Some(Some(id)),
            Fault::Block | Fault::Unknown | Fault::Miss(_) => None,
        });
        error_list(raises.collect())
    }

    /// An error in the condition of an `in` branch: where it comes from and the text about it.
    pub fn thrown_in_condition(&self, start: usize) -> Option<(Span, String)> {
        let mut thrown = self.f.thrown[start..].iter();
        let one = thrown.find(|one| !one.told && !matches!(one.fault, Fault::Miss(_)))?;
        let what = match (one.fault, &one.name) {
            (Fault::Only(_) | Fault::Any, Some(name)) => {
                format!("`{name}` can raise {}", self.cx.fault_names(&[one.fault]))
            }
            (Fault::Only(_) | Fault::Any, None) => {
                format!("it raises {}", self.cx.fault_names(&[one.fault]))
            }
            _ => return None,
        };
        Some((one.span, what))
    }

    /// Errors of the block that is passed after `&` to a call of `name`.
    pub fn thrown_by(faults: Vec<Fault>, name: &str) -> Vec<Thrown> {
        let faults = faults.into_iter().map(|fault| Thrown {
            fault,
            // The call itself, see `note_faults`.
            span: Span { start: 0, end: 0 },
            name: Some(name.into()),
            told: false,
        });
        faults.collect()
    }
}
