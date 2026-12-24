//! Types while the tree becomes IR. A variable cannot be read above its first value, so one pass
//! from top to bottom is enough, even with loops.

use std::cell::RefCell;

use dzyga_syntax::ast::{BlockArg, Def, Expr, ExprKind, Param, Type, TypeKind};
use dzyga_syntax::{Error, Span};

use super::classes::BUILTIN_TYPES;
use super::scopes::Missing;
use super::{Builder, Context, Hint, LocalKind, Named, Owner, Place, ScopeId};
use crate::names::similar;
use crate::types::{self, Known, Unsupported, later, told};
use crate::{BinaryOp, ClassId, ConstId, Instr, InstrKind, OuterVar, Program, Ty, VarId};
use std::rc::Rc;

/// Numbers with a size. They are in the plans, `run` does not have them yet.
const SIZED: &[&str] = &[
    "Int8", "Int16", "Int32", "Int64", "UInt8", "UInt16", "UInt32", "UInt64", "Float32", "Float64",
];

/// How many constants can wait for each other at once.
const MAX_FINDING: usize = 16;

/// What a constant is made from, while its type is not known.
pub struct ConstCode {
    pub scope: ScopeId,
    pub ty: Option<Type>,
    pub value: Expr,
}

impl Context {
    /// An error in a file whose types are checked.
    pub fn type_error(&mut self, span: Span, message: String) {
        if !self.is_dynamic(span) {
            self.type_errors.push(Error { span, message });
        }
    }

    pub fn is_dynamic(&self, span: Span) -> bool {
        let file = self.file(span);
        file > 0 && self.dynamic.contains(&self.files[file - 1])
    }

    /// The written type. `scope` is the body it is written in. `check_type` tells about names that
    /// do not exist.
    pub fn written(&self, scope: ScopeId, ty: &Type) -> Ty {
        if let Some(known) = types::written(ty) {
            return known;
        }
        let TypeKind::Named { path, args } = &ty.kind else {
            return later(ty.span);
        };
        match (path.as_slice(), args.as_slice()) {
            ([name], [item]) if name == "Array" => {
                let item = self.written(scope, item);
                return types::array_of(&self.arrays, item, ty.span);
            }
            ([name], _) if BUILTIN_TYPES.contains(&name.as_str()) => return later(ty.span),
            _ => {}
        }
        match self.find_type(scope, path) {
            Some(Named::Class(id)) => Ty::of_class(self.classes[id].kind, id),
            Some(Named::Enum(id)) => Ty::Enum(id),
            Some(_) | None => told(),
        }
    }

    /// Reports names of types that do not exist, also inside other types.
    pub fn check_type(&mut self, scope: ScopeId, ty: &Type) {
        match &ty.kind {
            TypeKind::Nil => {}
            TypeKind::Optional(ty) => self.check_type(scope, ty),
            TypeKind::Tuple(parts) => {
                for part in parts {
                    self.check_type(scope, part);
                }
            }
            TypeKind::Function { params, result, .. } => {
                for part in params.iter().chain([&**result]) {
                    self.check_type(scope, part);
                }
            }
            TypeKind::Named { path, args } => {
                let count = args.len();
                if let Some(message) = self.wrong_type(scope, path, count) {
                    self.type_error(ty.span, message);
                    return;
                }
                for arg in args {
                    self.check_type(scope, arg);
                }
            }
        }
    }

    /// What is wrong with the name of a type that has `count` types in parentheses.
    fn wrong_type(&self, scope: ScopeId, path: &[String], count: usize) -> Option<String> {
        let full = path.join("::");
        if count == 0 && self.forall.contains(&full) {
            return None;
        }
        if let [name] = path
            && BUILTIN_TYPES.contains(&name.as_str())
        {
            let (need, example) = match name.as_str() {
                "Array" => (1, "Array(Int)"),
                "Set" => (1, "Set(Int)"),
                "Hash" => (2, "Hash(String, Int)"),
                _ if count > 0 => {
                    return Some(format!("`{name}` has no types in parentheses"));
                }
                _ => return None,
            };
            return (count != need).then(|| {
                let what = if need == 1 {
                    "the type of its elements"
                } else {
                    "the types of its keys and values"
                };
                format!("`{name}` needs {what}, for example `{example}`")
            });
        }
        let names: Vec<&str> = path.iter().map(String::as_str).collect();
        match self.find_path(scope, &names) {
            Ok(Named::Class(_) | Named::Enum(_)) => {
                (count > 0).then(|| format!("`{full}` has no types in parentheses"))
            }
            Ok(Named::Module(_)) => Some(format!("`{full}` is a module, not a type")),
            Ok(Named::Const(_)) => Some(format!("`{full}` is a constant, not a type")),
            Err(Missing::Told | Missing::Parent(_)) => None,
            Err(Missing::Error(_)) if SIZED.contains(&full.as_str()) => {
                Some(format!("not supported yet: type `{full}`"))
            }
            Err(Missing::Error(message)) if path.len() > 1 => Some(message),
            Err(Missing::Error(_)) => {
                let own = self.type_names(scope);
                let known = BUILTIN_TYPES.iter().map(|name| name.to_string());
                let advice = match similar(&full, known.chain(own)) {
                    Some(name) => format!(", maybe you meant `{name}`"),
                    None => String::new(),
                };
                Some(format!("there is no type `{full}`{advice}"))
            }
        }
    }

    /// `later` if the type is missing or not checked yet, `check_signature` tells about it.
    pub fn param_type(&self, scope: ScopeId, param: &Param) -> Ty {
        match &param.ty {
            Some(ty) if !param.rest => self.written(scope, ty),
            Some(ty) => later(ty.span),
            None => told(),
        }
    }

    /// Finds the type of the constant if nobody has needed it before. Its value may stand below or
    /// in another file, so it is lowered here once more, only for the type.
    pub fn find_constant_type(&mut self, id: ConstId) {
        if !self.finding.is_empty() {
            self.try_constant_type(id);
            return;
        }
        if self.constants[id].ty != Ty::Never {
            return;
        }
        // Constants can read each other in a very long chain, the stack is not enough for it. So
        // after a few steps we stop, find the type of the constant we stopped at, and try again.
        self.waiting.push(id);
        while let Some(last) = self.waiting.last() {
            self.try_constant_type(*last);
            match self.deeper.take() {
                Some(next) => self.waiting.push(next),
                None => {
                    self.waiting.pop();
                }
            }
        }
    }

    fn try_constant_type(&mut self, id: ConstId) {
        if self.constants[id].ty != Ty::Never || self.deeper.is_some() {
            return;
        }
        let Some(code) = self.constant_code.get(&id).cloned() else {
            return;
        };
        if let Some(ty) = &code.ty {
            self.constants[id].ty = self.written(code.scope, ty);
            return;
        }
        // The last one is the first in `finding`.
        let waiting = self.waiting.split_last().map_or(&[][..], |(_, rest)| rest);
        if self.finding.contains(&id) || waiting.contains(&id) {
            let name = &self.constants[id].name;
            let span = self.constants[id].span.unwrap_or(code.value.span);
            let short = name.rsplit("::").next().unwrap_or(name);
            let message = format!(
                "the type of `{name}` depends on `{name}` itself, write it: `{short} : Int = ...`"
            );
            self.circles.push(Error { span, message });
            self.constants[id].ty = told();
            return;
        }
        if self.finding.len() >= MAX_FINDING {
            self.deeper = Some(id);
            return;
        }
        self.finding.push(id);
        let forall = std::mem::take(&mut self.forall);
        let (errors, warnings) = (self.errors.len(), self.warnings.len());
        let (type_errors, unsupported) = (self.type_errors.len(), self.unsupported.len());
        let (blocks, places) = (self.blocks.len(), self.other_places.len());

        let owner = Owner::scope(self, code.scope);
        let body = std::slice::from_ref(&code.value);
        let mut value = Builder::new(self, Place::Value, owner, Program::MAIN, body);
        let result = value.value(&code.value);
        let mut ty = value.f.vars[result].ty;

        // The code is lowered again in its own place, and everything is reported there.
        if self.errors.len() > errors {
            // The value uses variables of the file, nobody knows them here.
            ty = later(code.value.span);
        }
        self.errors.truncate(errors);
        self.warnings.truncate(warnings);
        self.type_errors.truncate(type_errors);
        self.unsupported.truncate(unsupported);
        self.blocks.truncate(blocks);
        self.other_places.truncate(places);
        self.finding.pop();
        self.forall = forall;
        if self.constants[id].ty == Ty::Never && self.deeper.is_none() {
            self.constants[id].ty = ty;
        }
    }

    /// A function without a result type gives `nil`.
    pub fn result_type(&self, scope: ScopeId, def: &Def) -> Ty {
        let result = def.result.as_ref();
        result.map_or(Ty::Nil, |ty| self.written(scope, ty))
    }

    pub fn type_name(&self, ty: Ty) -> String {
        let (classes, enums) = (&self.described, &self.described_enums);
        types::type_name(classes, enums, &self.arrays.borrow(), ty)
    }

    pub fn accepts(&self, want: Ty, got: Ty) -> bool {
        types::accepts(&self.described, want, got)
    }

    fn advice(&self, want: Ty, got: Ty) -> String {
        types::advice(&self.described, &self.described_enums, want, got)
    }

    /// The error about an object of a class in a constant.
    fn object_in_constant(&self, id: ConstId, ty: Ty) -> Option<String> {
        let (object, place) = types::object_inside(&self.described, ty)?;
        let (name, object) = (&self.constants[id].name, &self.described[object].name);
        let place = place.map_or(String::new(), |(class, field)| {
            let class = &self.described[class];
            let (field, class) = (&class.fields[field].name, class.title());
            format!(", it is in field `{field}` of {class}")
        });
        Some(format!(
            "constant `{name}` cannot hold an object of class `{object}`{place}"
        ))
    }
}

impl Builder<'_> {
    pub fn type_error(&mut self, span: Span, message: String) {
        self.cx.type_error(span, message);
    }

    /// Only for `dzyga build`: other commands can do it.
    fn cannot_build(&mut self, span: Span, what: &str) {
        let func = self.f.id;
        let message = format!("not supported yet: {what}");
        let error = Error { span, message };
        self.cx.unsupported.push(Unsupported { func, error });
    }

    fn unknown_type(&mut self, ty: &Type) {
        self.cannot_build(ty.span, &format!("type `{}`", types::text(ty)));
    }

    /// Sets types of parameters and tells what is wrong with the signature.
    pub fn check_signature(&mut self, def: &Def) {
        for ty in def.params.iter().filter_map(|param| param.ty.as_ref()) {
            self.cx.check_type(self.scope, ty);
        }
        if let Some(ty) = &def.result {
            self.cx.check_type(self.scope, ty);
        }
        self.check_question(def);
        for param in &def.params {
            if param.block {
                self.cannot_build(param.span, &format!("block parameter `&{}`", param.name));
                continue;
            }
            if param.rest {
                self.cannot_build(param.span, &format!("parameter `*{}`", param.name));
                if param.ty.is_none() {
                    self.no_param_type(param);
                }
                continue;
            }
            let known = self.cx.param_type(self.scope, param);
            match &param.ty {
                None => self.no_param_type(param),
                Some(ty) => {
                    self.set_declared(&param.name, known);
                    if !self.is_compiled(known) {
                        self.unknown_type(ty);
                    } else if let Ty::Array(_) = known {
                        self.check_array_param(param, ty);
                    }
                }
            }
        }
        if let Some(ty) = &def.result {
            let known = self.cx.written(self.scope, ty);
            let is_nil = known == Ty::Nil;
            if !is_nil && (!self.is_compiled(known) || matches!(known, Ty::Array(_))) {
                self.unknown_type(ty);
            }
        }
    }

    fn no_param_type(&mut self, param: &Param) {
        let name = &param.name;
        let message = format!("parameter `{name}` has no type, write it: `{name} : Int`");
        self.type_error(param.span, message);
    }

    /// `def empty?` answers a question.
    fn check_question(&mut self, def: &Def) {
        let name = &def.name;
        if !name.ends_with('?') {
            return;
        }
        let result = def.result.as_ref();
        if result.is_some_and(|ty| self.cx.written(self.scope, ty) == Ty::Bool) {
            return;
        }
        let message = match result {
            Some(ty) => format!(
                "`{name}` must return `Bool` because of `?` in its name, but here is `{}`",
                types::text(ty)
            ),
            None => format!(
                "`{name}` must return `Bool` because of `?` in its name, write `: Bool` after it"
            ),
        };
        self.type_error(def.name_span, message);
    }

    /// Whether `dzyga build` can have such a variable.
    fn is_compiled(&self, ty: Ty) -> bool {
        let simple = |ty| matches!(ty, Ty::Int | Ty::Float | Ty::Bool | Ty::Struct(_));
        match ty {
            Ty::EMPTY => true,
            Ty::Array(id) => simple(self.cx.arrays.borrow().item(id)),
            ty => simple(ty),
        }
    }

    /// An array belongs to one function, so for now it can only be borrowed.
    fn check_array_param(&mut self, param: &Param, ty: &Type) {
        if param.borrow.is_none() {
            let ty_text = types::text(ty);
            let what =
                format!("parameter of type `{ty_text}` without `borrow`, write `borrow {ty_text}`");
            self.cannot_build(ty.span, &what);
        }
        if let Some(default) = &param.default {
            self.cannot_build(default.span, "an array as a default value");
        }
    }

    /// The type written for a variable.
    pub fn local_type(&mut self, ty: &Type) -> Ty {
        self.cx.check_type(self.scope, ty);
        let known = self.cx.written(self.scope, ty);
        if known != Ty::Nil && !self.is_compiled(known) {
            self.unknown_type(ty);
        }
        known
    }

    /// The variable has this type from now on, whatever its first value is.
    pub fn set_declared(&mut self, name: &str, ty: Ty) {
        if let Some((0, LocalKind::Var { id, .. })) = self.local(name) {
            let id = *id;
            self.f.vars[id].ty = ty;
        }
    }

    /// Checks a value for a place where the type is written.
    pub fn expect(&mut self, want: Ty, value: VarId, span: Span) {
        self.expect_in("", want, value, span);
    }

    /// The same, `what` is the place for the error: "field `age`: ".
    pub fn expect_in(&mut self, what: &str, want: Ty, value: VarId, span: Span) {
        if want.is_known()
            && let Some(branches) = self.f.mixed.remove(&value)
        {
            let wrong = branches
                .iter()
                .find(|(got, _)| !self.cx.accepts(want, *got));
            if let Some((got, place)) = wrong {
                self.unexpected(what, want, *got, *place);
            }
            return;
        }
        let got = self.f.vars[value].ty;
        if got == Ty::EMPTY && matches!(want, Ty::Array(_) | Ty::Dynamic) {
            self.f.vars[value].ty = want;
        }
        if want.is_known()
            && want != Ty::Nil
            && let Some((place, message)) = self.f.maybe_nil.remove(&value)
        {
            // It is an error, not something the build cannot do.
            self.cx
                .unsupported
                .retain(|known| known.error.span != place);
            self.type_error(place, message);
            return;
        }
        if self.is_reachable() && !self.cx.accepts(want, got) {
            self.unexpected(what, want, got, span);
            // One error about this value is enough.
            if self.f.vars[value].name.is_none() {
                self.f.vars[value].ty = told();
            }
        }
    }

    fn unexpected(&mut self, what: &str, want: Ty, got: Ty, span: Span) {
        let advice = self.cx.advice(want, got);
        let (want, got) = (self.cx.type_name(want), self.cx.type_name(got));
        let message = format!("{what}expected `{want}`, but this is `{got}`{advice}");
        self.type_error(span, message);
    }

    /// The type of `self` in the text of this class. The hidden class of a test group has none.
    pub fn self_type(&self, class: ClassId, span: Span) -> Ty {
        match self.cx.described.get(class) {
            Some(about) => Ty::of_class(about.kind, class),
            None => later(span),
        }
    }

    /// The class of the value if its methods are known before the run. In a dynamic file arguments
    /// stay as they are.
    pub fn typed_class(&self, value: VarId, span: Span) -> Option<ClassId> {
        let class = self.f.vars[value].ty.class()?;
        (!self.cx.is_dynamic(span)).then_some(class)
    }

    /// Checks how many parameters the block for a method of another object has. `need` is how many
    /// there must be.
    pub fn check_block_params(&mut self, name: &str, need: usize, block: &BlockArg) {
        let (given, span) = match block {
            BlockArg::Code(block) => (block.params.len(), block.span),
            BlockArg::Method(method) => (1, method.span),
            BlockArg::Value { value, .. } => match &value.kind {
                ExprKind::Lambda(lambda) => (lambda.params.len(), value.span),
                _ => return,
            },
        };
        if need != given {
            let message =
                format!("the block for `{name}` must have parameters: {need}, got: {given}");
            self.type_error(span, message);
        }
    }

    /// The constant gets this value.
    pub fn constant_type(&mut self, id: ConstId, ty: Option<&Type>, value: VarId, span: Span) {
        let ty = match ty {
            Some(ty) => {
                let ty = self.local_type(ty);
                self.expect(ty, value, span);
                ty
            }
            None => self.f.vars[value].ty,
        };
        self.cx.constants[id].ty = ty;
        self.check_constant(id, value, span);
    }

    /// The constant must not get an object of a class.
    pub fn check_constant(&mut self, id: ConstId, value: VarId, span: Span) {
        let found = self.cx.object_in_constant(id, self.f.vars[value].ty);
        if let Some(message) = found.filter(|_| self.is_reachable()) {
            self.type_error(span, message);
        }
    }

    pub fn expect_result(&mut self, def: &Def, value: VarId, span: Span) {
        if def.result.is_some() {
            let result = self.cx.result_type(self.scope, def);
            self.expect(result, value, span);
        }
    }

    /// The code after `return`, `break`, `next` and `raise` does not run.
    fn is_reachable(&self) -> bool {
        self.f.blocks[self.f.current].end.is_none()
    }

    /// The value of a condition.
    pub fn condition(&mut self, expr: &Expr) -> VarId {
        let value = self.value(expr);
        let got = self.f.vars[value].ty;
        if self.is_reachable() && !Ty::Bool.accepts(got) {
            let got = self.cx.type_name(got);
            let message = format!("a condition must be `Bool`, but this is `{got}`");
            self.type_error(expr.span, message);
        }
        value
    }

    /// A value for a place whose type is not checked yet: a block or a lambda.
    pub fn give_away(&mut self, value: VarId, span: Span) {
        if self.f.vars[value].ty == Ty::EMPTY && self.f.vars[value].name.is_none() {
            self.f.vars[value].ty = later(span);
        }
    }

    /// Whether this command stands above the place where the constant gets its value: such a read
    /// is a `panic`. A lambda can be called later.
    fn is_early(&self, id: ConstId, span: Span) -> bool {
        let constant = &self.cx.constants[id];
        let in_command = matches!(self.place, Place::File) && self.outer.is_empty();
        let place = constant.span.filter(|_| constant.func.is_none());
        in_command && place.is_some_and(|place| span.start < place.end)
    }

    /// Finds the type of a new value and compares it with what is already in the variable.
    pub fn set_type(&mut self, target: VarId, kind: &InstrKind, span: Span) {
        let inner = match kind {
            InstrKind::Place(read) => read,
            kind => kind,
        };
        if let InstrKind::Const(id) = inner {
            self.cx.find_constant_type(*id);
        }
        let (empty, settled) = (RefCell::default(), RefCell::default());
        let results = &self.cx.results;
        let constants = &self.cx.constants;
        let known = Known {
            span,
            outer: &|OuterVar { level, var }| self.outer[self.outer.len() - level].vars[var].ty,
            maybe_nil: &self.f.maybe_nil,
            classes: &self.cx.described,
            enums: &self.cx.described_enums,
            arrays: &self.cx.arrays,
            mixed: &self.f.mixed,
            settled: &settled,
            empty: &empty,
            vars: &self.f.vars,
            from: self.class,
            call: &|func| results.get(&func).copied().unwrap_or_else(|| later(span)),
            constant: &|id: ConstId| {
                if self.is_early(id, span) {
                    Ty::Never
                } else {
                    constants[id].ty
                }
            },
            int: &|var| self.int_from_code(var),
            symbol: &|var| self.symbol_from_code(var),
        };
        let new = match known.result(kind) {
            Ok(new) => new,
            Err(problem) => {
                let place = problem.place.and_then(|var| self.f.places.get(&var));
                let span = problem.span.or(place.copied()).unwrap_or(span);
                self.type_error(span, problem.message);
                told()
            }
        };
        for id in settled.into_inner() {
            self.f.mixed.remove(&id);
        }
        for (id, ty) in empty.into_inner() {
            let var = &mut self.f.vars[id];
            if var.ty == Ty::EMPTY && var.name.is_none() {
                var.ty = ty;
            }
        }
        if new == Ty::Dynamic {
            // Who takes `[]` here is not checked yet.
            for id in kind.uses() {
                self.give_away(id, span);
            }
        }
        match kind {
            InstrKind::Store { cell, value } => {
                let (level, var) = self.cell_owner(*cell);
                self.put_value(level, var, *value, span);
            }
            InstrKind::SetOuter(OuterVar { level, var }, value) => {
                self.put_value(*level, *var, *value, span);
            }
            InstrKind::Copy(from) | InstrKind::Move(from) if self.f.mixed.contains_key(from) => {
                self.put_value(0, target, *from, span);
                return;
            }
            _ => {}
        }
        if let InstrKind::Copy(from) | InstrKind::Move(from) = kind
            && self.f.vars[target].name.is_none()
            && let Some(found) = self.f.maybe_nil.get(from).cloned()
        {
            self.f.maybe_nil.insert(target, found);
        }
        let place = self.value_place(kind, span);
        self.put_type(0, target, new, span, place);
    }

    /// The variable whose cell lies in this variable, and how many language blocks away it is.
    fn cell_owner(&self, cell: VarId) -> (usize, VarId) {
        let mut instrs = self.f.blocks[self.f.current].instrs.iter().rev();
        match instrs.find(|instr| instr.target == cell) {
            Some(Instr {
                kind: InstrKind::Outer(OuterVar { level, var }),
                ..
            }) => (*level, *var),
            _ => (0, cell),
        }
    }

    fn code(&mut self, level: usize) -> &mut super::Code {
        let around = self.outer.len() - level.min(self.outer.len());
        if level == 0 {
            &mut self.f
        } else {
            &mut self.outer[around]
        }
    }

    /// The value from this variable gets into the variable that is `level` language blocks away.
    fn put_value(&mut self, level: usize, id: VarId, value: VarId, span: Span) {
        let var = &self.code(level).vars[id];
        // Branches are checked one by one if we know where they go.
        let is_open = var.name.is_none() || var.ty.is_known();
        if is_open && let Some(branches) = self.f.mixed.remove(&value) {
            for (ty, place) in branches {
                self.put_type(level, id, ty, place, place);
            }
            return;
        }
        let place = self.f.places.get(&value).copied().unwrap_or(span);
        self.put_type(level, id, self.f.vars[value].ty, span, place);
    }

    /// Where the first value of this variable is.
    fn first_place(&self, id: VarId) -> Option<Span> {
        let mut instrs = self.f.blocks.iter().flat_map(|block| &block.instrs);
        let first = instrs.find(|instr| instr.target == id)?;
        Some(self.value_place(&first.kind, first.span))
    }

    /// The place of the value this instruction copies.
    fn value_place(&self, kind: &InstrKind, span: Span) -> Span {
        match kind {
            InstrKind::Copy(from) | InstrKind::Move(from) => {
                self.f.places.get(from).copied().unwrap_or(span)
            }
            _ => span,
        }
    }

    /// Branches gave values of types that do not fit each other.
    fn mix(&mut self, id: VarId, old: Ty, new: Ty, span: Span) {
        let first = self.first_place(id).unwrap_or(span);
        let mixed = self.f.mixed.entry(id).or_insert_with(|| vec![(old, first)]);
        mixed.push((new, span));
        let types = mixed.iter().map(|(ty, _)| *ty);
        let fits_all = |want: &Ty| types.clone().all(|ty| self.cx.accepts(*want, ty));
        let common = types.clone().find(fits_all);
        if common.is_some() {
            self.f.mixed.remove(&id);
        }
        self.f.vars[id].ty = common.unwrap_or_else(told);
    }

    /// Tells about branches without a common type whose value went to a place without a type.
    /// Called when all the code is ready.
    pub fn settle_mixed(&mut self) {
        for (_, branches) in std::mem::take(&mut self.f.mixed) {
            let (first, _) = branches[0];
            let other = branches[1..].iter();
            let mut other = other.filter(|(ty, _)| !self.cx.accepts(first, *ty));
            let (second, span) = *other.next().unwrap_or(&branches[1]);
            let (first, second) = (self.cx.type_name(first), self.cx.type_name(second));
            let message = format!("branches have different types: `{first}` and `{second}`");
            self.type_error(span, message);
        }
    }

    /// A value of type `new` gets into the variable that is `level` language blocks away.
    /// `place` is where the value itself is.
    fn put_type(&mut self, level: usize, id: VarId, new: Ty, span: Span, place: Span) {
        if level == 0 && self.f.mixed.contains_key(&id) && new.is_known() {
            self.mix(id, Ty::Never, new, place);
            return;
        }
        let classes = self.cx.described.clone();
        let code = self.code(level);
        let var = &mut code.vars[id];
        let old = var.ty;
        if new == Ty::Never || old == new {
            return;
        }
        if old == Ty::EMPTY && matches!(new, Ty::Array(_) | Ty::Dynamic) {
            // `ready ? [] : [1]`. For a variable `[]` is already an error, see `settle_empty`.
            if var.name.is_none() {
                var.ty = new;
            }
            return;
        }
        // A variable that starts with `nil` is `T?`.
        let starts_with_nil = old == Ty::Nil && var.name.is_some();
        if old == Ty::Never {
            var.ty = new;
            return;
        }
        if types::accepts(&classes, old, new) {
            // A written type stays, a type we do not know spreads.
            if new == Ty::Dynamic && (var.name.is_none() || starts_with_nil) {
                var.ty = new;
            }
            return;
        }
        let name = var.name.clone();
        let with_nil = name.is_none() && (old == Ty::Nil || new == Ty::Nil);
        if starts_with_nil || with_nil {
            var.ty = later(span);
            self.cannot_build(span, "a value that can be `nil`");
            if starts_with_nil {
                return;
            }
        }
        let advice = self.cx.advice(old, new);
        let (old_name, new_name) = (self.cx.type_name(old), self.cx.type_name(new));
        let message = match &name {
            Some(name) => {
                format!("`{name}` is `{old_name}`, but the new value is `{new_name}`{advice}")
            }
            None if with_nil => {
                let ty = if old == Ty::Nil { new_name } else { old_name };
                let message = format!(
                    "this can be `nil`: not every branch gives `{ty}`. Add `else` with a value"
                );
                // It is an error only in a place with a type without `?`.
                self.f.maybe_nil.insert(id, (span, message));
                return;
            }
            None => return self.mix(id, old, new, place),
        };
        self.type_error(span, message);
    }

    /// An array for `*parts`. Its elements are not checked yet.
    pub fn rest_array(&mut self, items: Vec<VarId>, span: Span) -> VarId {
        self.array_as(items, later(span), span)
    }

    fn array_as(&mut self, items: Vec<VarId>, ty: Ty, span: Span) -> VarId {
        let target = self.var(None);
        self.f.vars[target].ty = ty;
        if self.is_reachable() {
            let kind = InstrKind::Array(items);
            let block = &mut self.f.blocks[self.f.current];
            block.instrs.push(Instr { target, kind, span });
        }
        target
    }

    /// The instruction for `[a, b]`. `hint` is about the elements.
    pub fn array(&mut self, items: &[Expr], values: Vec<VarId>, hint: &Hint, span: Span) -> VarId {
        let mut told = false;
        if matches!(hint, Hint::Float) {
            for (item, value) in items.iter().zip(&values) {
                if self.f.vars[*value].ty == Ty::Int {
                    self.expect(Ty::Float, *value, item.span);
                    told = true;
                }
            }
        }
        if !told {
            return self.emit(InstrKind::Array(values), span);
        }
        let ty = types::array_of(&self.cx.arrays, Ty::Float, span);
        self.array_as(values, ty, span)
    }

    /// Gives a type to every `[]` whose value went to a place with a type, and tells about the
    /// others. Called when all the code is ready.
    pub fn settle_empty(&mut self) {
        let is_empty = |ty: Ty| ty == Ty::EMPTY;
        if !self.f.vars.iter().any(|var| is_empty(var.ty)) {
            return;
        }
        let mut changed = true;
        while changed {
            changed = false;
            let instrs = self
                .f
                .blocks
                .iter()
                .rev()
                .flat_map(|b| b.instrs.iter().rev());
            for instr in instrs {
                let from = match instr.kind {
                    InstrKind::Copy(from) | InstrKind::Move(from) => from,
                    InstrKind::Binary {
                        op: BinaryOp::Push,
                        left,
                        ..
                    } => left,
                    _ => continue,
                };
                let ty = self.f.vars[instr.target].ty;
                let from = &mut self.f.vars[from];
                if !is_empty(ty) && is_empty(from.ty) && from.name.is_none() {
                    from.ty = ty;
                    changed = true;
                }
            }
        }
        let instrs = self.f.blocks.iter().flat_map(|block| &block.instrs);
        let unknown = instrs.filter(|instr| {
            matches!(&instr.kind, InstrKind::Array(items) if items.is_empty())
                && is_empty(self.f.vars[instr.target].ty)
        });
        let unknown: Vec<Span> = unknown.map(|instr| instr.span).collect();
        for span in unknown {
            let message =
                "the type of `[]` is not known here, write it: `items : Array(Int) = []`".into();
            self.type_error(span, message);
        }
    }

    /// The integer written in the code whose value lies in this variable.
    fn int_from_code(&self, var: VarId) -> Option<i64> {
        let instrs = self.f.blocks[self.f.current].instrs.iter().rev();
        let mut written = instrs.filter(|instr| instr.target == var);
        match written.next()?.kind {
            InstrKind::Int(value) => Some(value),
            _ => None,
        }
    }

    /// The same for a symbol.
    fn symbol_from_code(&self, var: VarId) -> Option<Rc<str>> {
        let mut instrs = self.f.blocks.iter().flat_map(|block| &block.instrs);
        match &instrs.find(|instr| instr.target == var)?.kind {
            InstrKind::Symbol(name) => Some(name.clone()),
            _ => None,
        }
    }
}
