//! Types while the tree becomes IR. A variable cannot be read above its first value, so one pass
//! from top to bottom is enough, even with loops.

use std::cell::RefCell;

use dzyga_syntax::ast::{BlockArg, Borrow, ClassKind, Def, Expr, ExprKind, Param, Type, TypeKind};
use dzyga_syntax::{Error, Span, no_borrow};

use super::classes::BUILTIN_TYPES;
use super::flow::Key;
use super::generic::find_param;
use super::lent::can_borrow;
use super::library::is_library;
use super::scopes::Missing;
use super::tables::UPDATE;
use super::type_args::NO_TYPE_HERE;
use super::{Builder, Context, LocalKind, Named, Owner, Place, ScopeId, path};
use crate::names::similar;
use crate::types::{self, Known, Mixed, Source, Unsupported, told};
use crate::{ClassId, ConstId, FieldId, Instr, InstrKind, OuterVar, ParamId, Program, Ty, VarId};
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

/// `let` of a test group or a mixin. Groups that see it can have their own value for it, but not
/// another type.
pub struct LetCode {
    pub name: String,
    pub span: Span,
    /// `Never` until it is found.
    pub ty: Ty,
    pub code: Rc<ConstCode>,
}

/// Something whose type is found when it is read for the first time.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Late {
    Const(ConstId),
    /// The group or the mixin where it first appears and its number there.
    Let(ClassId, FieldId),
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
        file > 0 && !is_library(span) && self.dynamic.contains(&self.files[file - 1])
    }

    /// The type of a value that nobody asks about.
    pub fn any_value(&self, span: Span) -> Ty {
        if self.is_dynamic(span) {
            told()
        } else {
            Ty::Dynamic
        }
    }

    /// The written type. `scope` is the body it is written in. `check_type` tells about names that
    /// do not exist.
    pub fn written(&self, scope: ScopeId, ty: &Type) -> Ty {
        self.written_with(scope, ty, &self.visible)
    }

    /// The same if these names from `class Box(T)` and `forall T` are visible.
    pub fn written_with(&self, scope: ScopeId, ty: &Type, visible: &[ParamId]) -> Ty {
        self.written_named(scope, ty, visible, false)
    }

    /// The same, but `Dynamic` in a dynamic file stays `Dynamic`.
    pub fn written_exactly(&self, scope: ScopeId, ty: &Type, visible: &[ParamId]) -> Ty {
        self.written_named(scope, ty, visible, true)
    }

    fn written_named(&self, scope: ScopeId, ty: &Type, visible: &[ParamId], is_exact: bool) -> Ty {
        let known = self.written_as(scope, ty, visible, is_exact);
        if let Some(name) = &ty.named {
            self.types.call(known, name);
        }
        known
    }

    fn written_as(&self, scope: ScopeId, ty: &Type, visible: &[ParamId], is_exact: bool) -> Ty {
        if let Some(known) = types::written(ty) {
            // Inside a dynamic file nothing is checked anyway.
            let is_unknown = !is_exact && known == Ty::Dynamic && self.is_dynamic(ty.span);
            return if is_unknown { told() } else { known };
        }
        let inner = |ty: &Type| self.written_named(scope, ty, visible, is_exact);
        let (path, args) = match &ty.kind {
            TypeKind::Nil => unreachable!("the language has `nil` by itself"),
            TypeKind::Optional(ty) => {
                let ty = inner(ty);
                return self.optional(ty);
            }
            TypeKind::Tuple(parts) => {
                let parts = parts.iter().map(inner).collect();
                return self.types.tuple(parts);
            }
            TypeKind::Function {
                params,
                result,
                raises,
            } => {
                let (params, result) = (params.iter().map(inner).collect(), inner(result));
                let raises = self.lambda_raises(scope, raises);
                return self.types.function(params, result, raises);
            }
            TypeKind::Named { path, args } => (path, args),
        };
        match (path.as_slice(), args.as_slice()) {
            ([name], [item]) if name == "Array" => {
                let item = inner(item);
                return self.types.array(item);
            }
            // Everywhere but in a parameter `check_type` tells about it.
            ([name], [item]) if name == "Type" => {
                let item = inner(item);
                return self.types.type_of(item);
            }
            ([name], [item]) if name == "Set" => {
                let item = inner(item);
                return self.types.set(item);
            }
            // The code does not say which errors `await` can give.
            ([name], [answer]) if name == "Future" => {
                return self.types.future(inner(answer), vec![None]);
            }
            ([name], [key, value]) if name == "Hash" => {
                let (key, value) = (inner(key), inner(value));
                return self.types.hash(key, value);
            }
            // `check_type` tells about it.
            ([name], _) if BUILTIN_TYPES.contains(&name.as_str()) => return told(),
            ([name], []) if let Some(param) = find_param(&self.types, visible, name) => {
                return Ty::Param(param);
            }
            _ => {}
        }
        let named = self.find_type(scope, path);
        let Some(base) = named.and_then(|named| self.base_of(named)) else {
            return told();
        };
        match self.types.params_of(base) {
            Some(params) if params.len() == args.len() => {
                self.types.with_args(base, args.iter().map(inner).collect())
            }
            // `check_type` tells about it.
            Some(_) => told(),
            None if !args.is_empty() => told(),
            None => base,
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
            TypeKind::Function {
                params,
                result,
                raises,
            } => {
                for part in params.iter().chain([&**result]) {
                    self.check_type(scope, part);
                }
                self.check_raises(scope, raises);
            }
            TypeKind::Named { path, args } => {
                if let Some(message) = self.closed_path(scope, path) {
                    self.error(ty.span, message);
                    return;
                }
                let count = args.len();
                if let Some(message) = self.wrong_type(scope, path, count) {
                    self.type_error(ty.span, message);
                    return;
                }
                for arg in args {
                    self.check_type(scope, arg);
                }
                if let ([name], Some(key)) = (path.as_slice(), args.first())
                    && matches!(name.as_str(), "Hash" | "Set")
                    && let Some(message) = self.key_problem(self.written(scope, key))
                {
                    self.type_error(key.span, message);
                }
                let named = self.find_type(scope, path);
                if let Some(base) = named.and_then(|named| self.base_of(named)) {
                    let args = args.iter().map(|arg| (self.written(scope, arg), arg.span));
                    let args: Vec<_> = args.collect();
                    self.give(base, &args);
                }
            }
        }
    }

    /// What is wrong with the name itself.
    pub fn wrong_name(&self, scope: ScopeId, path: &[String]) -> Option<String> {
        let is_known = self.find_type(scope, path).is_some();
        self.wrong_type(scope, path, 0).filter(|_| !is_known)
    }

    /// What is wrong with the name of a type that has `count` types in parentheses.
    fn wrong_type(&self, scope: ScopeId, path: &[String], count: usize) -> Option<String> {
        let full = path.join("::");
        if count == 0 && path.len() == 1 && self.visible_param(&full).is_some() {
            return None;
        }
        if let [name] = path
            && BUILTIN_TYPES.contains(&name.as_str())
        {
            let (need, example) = match name.as_str() {
                "Array" => (1, "Array(Int)"),
                "Set" => (1, "Set(Int)"),
                "Type" => (1, ""),
                "Future" => (1, "Future(Int)"),
                "Hash" => (2, "Hash(String, Int)"),
                _ if count > 0 => {
                    return Some(format!("`{name}` has no types in parentheses"));
                }
                _ => return None,
            };
            if name == "Type" {
                return Some(NO_TYPE_HERE.into());
            }
            return (count != need).then(|| {
                let what = match name.as_str() {
                    "Future" => "the type of the answer",
                    "Hash" => "the types of its keys and values",
                    _ => "the type of its elements",
                };
                format!("`{name}` needs {what}, for example `{example}`")
            });
        }
        let names: Vec<&str> = path.iter().map(String::as_str).collect();
        match self.find_path(scope, &names) {
            Ok(named @ (Named::Class(_) | Named::Enum(_))) => {
                let base = self.base_of(named).expect("it is a type");
                self.wrong_count(&full, base, count)
            }
            Ok(Named::Module(_)) => Some(format!("`{full}` is a module, not a type")),
            Ok(Named::Const(id)) if self.is_config(id) => {
                Some(format!("`{full}` is a `config`, not a type"))
            }
            Ok(Named::Const(_)) => Some(format!("`{full}` is a constant, not a type")),
            Ok(Named::Table(_)) => Some(format!("`{full}` is a shared table, not a type")),
            Ok(Named::Root) => Some(format!("`{full}` is a supervisor, not a type")),
            Ok(Named::TypeName(id)) => {
                self.wrong_number(&full, self.type_names[id].text.params.len(), count)
            }
            Err(Missing::Told | Missing::Parent(_)) => None,
            Err(Missing::Error(_)) if SIZED.contains(&full.as_str()) => {
                Some(format!("not supported yet: type `{full}`"))
            }
            Err(Missing::Error(_)) if full == "Table" => Some(super::tables::NOT_A_TYPE.into()),
            Err(Missing::Error(message)) if path.len() > 1 => Some(message),
            Err(Missing::Error(_)) if let Some(message) = self.no_param(&full, count) => {
                Some(message)
            }
            Err(Missing::Error(_)) if let Some(message) = self.hidden_param(scope, &full) => {
                Some(message)
            }
            Err(Missing::Error(_)) if full.len() == 1 && count == 0 => Some(format!(
                "there is no type `{full}`. If it can be any type, write `forall {full}` after \
                 the signature, and in a class write `class Name({full})`"
            )),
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

    /// The type of an argument. `check_signature` tells about a missing one.
    pub fn param_type(&self, scope: ScopeId, param: &Param) -> Ty {
        let ty = param.ty.as_ref();
        ty.map_or_else(told, |ty| self.written(scope, ty))
    }

    /// The type of the variable the function sees: `*parts` is an array.
    pub fn param_var_type(&self, scope: ScopeId, param: &Param) -> Ty {
        let ty = self.param_type(scope, param);
        if param.rest { self.types.array(ty) } else { ty }
    }

    pub fn key_problem(&mut self, key: Ty) -> Option<String> {
        let (classes, enums) = (&self.described, &self.described_enums);
        let mut params = Vec::new();
        let problem = types::key_problem(classes, enums, &self.types, key, false, &mut params);
        self.key_params.extend(params);
        problem
    }

    /// The same for a key of a shared table.
    pub fn table_key_problem(&mut self, key: Ty) -> Option<String> {
        let (classes, enums) = (&self.described, &self.described_enums);
        types::key_problem(classes, enums, &self.types, key, true, &mut Vec::new())
    }

    pub fn array_of(&self, item: Ty) -> Ty {
        self.types.array(item)
    }

    /// The type of a value that has these types in different places.
    pub fn common(&self, all: &[Ty]) -> Result<Ty, (usize, usize)> {
        types::common(&self.described, &self.types, all)
    }

    pub fn has_empty(&self, ty: Ty) -> bool {
        types::has_empty(&self.types, ty)
    }

    /// Finds the type of the constant if nobody has needed it before. Its value may stand below or
    /// in another file, so it is lowered here once more, only for the type.
    pub fn find_constant_type(&mut self, id: ConstId) {
        self.find_late_type(Late::Const(id));
    }

    /// The type of `let` number `field` in the group or the mixin where it first appears.
    pub fn let_type(&self, class: ClassId, field: FieldId) -> Ty {
        self.lets
            .get(&(class, field))
            .map_or_else(told, |one| one.ty)
    }

    /// The group or the mixin where this `let` first appears and its number there.
    pub fn first_let(&self, mut class: ClassId, mut field: FieldId) -> (ClassId, FieldId) {
        loop {
            while let Some(outer) = self.classes[class].parent
                && self.classes[outer].has_field(field)
            {
                class = outer;
            }
            let Some(link) = &self.classes[class].link else {
                return (class, field);
            };
            let name = self.classes[class].field_name(field);
            let mixin = &self.classes[link.mixin];
            field = mixin
                .field(name)
                .expect("the copy has only fields of the mixin");
            class = link.mixin;
        }
    }

    /// The type of `let` as a file sees it.
    fn seen_let(&self, class: ClassId, field: FieldId, is_dynamic: bool) -> Ty {
        let first = self.first_let(class, field);
        let Some(one) = self.lets.get(&first) else {
            return told();
        };
        if !is_dynamic && self.is_dynamic(one.span) {
            Ty::Dynamic
        } else {
            one.ty
        }
    }

    /// Whether this `let`, where it first appears, is written in a dynamic file.
    pub fn is_dynamic_let(&self, first: (ClassId, FieldId)) -> bool {
        let one = self.lets.get(&first);
        one.is_some_and(|one| self.is_dynamic(one.span))
    }

    fn late_type(&self, id: Late) -> Ty {
        match id {
            Late::Const(id) => self.constants[id].ty,
            Late::Let(class, field) => self.let_type(class, field),
        }
    }

    fn set_late_type(&mut self, id: Late, ty: Ty) {
        match id {
            Late::Const(id) => self.constants[id].ty = ty,
            Late::Let(class, field) => {
                if let Some(one) = self.lets.get_mut(&(class, field)) {
                    one.ty = ty;
                }
            }
        }
    }

    fn late_code(&self, id: Late) -> Option<Rc<ConstCode>> {
        match id {
            Late::Const(id) => self.constant_code.get(&id).cloned(),
            Late::Let(class, field) => Some(self.lets.get(&(class, field))?.code.clone()),
        }
    }

    pub fn find_late_type(&mut self, id: Late) {
        if !self.finding.is_empty() {
            self.try_late_type(id);
            return;
        }
        if self.late_type(id) != Ty::Never {
            return;
        }
        // Constants can read each other in a very long chain, the stack is not enough for it. So
        // after a few steps we stop, find the type of the constant we stopped at, and try again.
        self.waiting.push(id);
        while let Some(last) = self.waiting.last() {
            self.try_late_type(*last);
            match self.deeper.take() {
                Some(next) => self.waiting.push(next),
                None => {
                    self.waiting.pop();
                }
            }
        }
    }

    fn try_late_type(&mut self, id: Late) {
        if self.late_type(id) != Ty::Never || self.deeper.is_some() {
            return;
        }
        let Some(code) = self.late_code(id) else {
            return;
        };
        if let Some(ty) = &code.ty {
            let ty = self.written(code.scope, ty);
            self.set_late_type(id, ty);
            return;
        }
        // The last one is the first in `finding`.
        let waiting = self.waiting.split_last().map_or(&[][..], |(_, rest)| rest);
        if self.finding.contains(&id) || waiting.contains(&id) {
            let (name, short, span) = match id {
                Late::Const(id) => {
                    let constant = &self.constants[id];
                    let name = constant.name.to_string();
                    let short = name.rsplit("::").next().unwrap_or(&name).to_string();
                    (name, short, constant.span.unwrap_or(code.value.span))
                }
                Late::Let(class, field) => {
                    let one = &self.lets[&(class, field)];
                    (one.name.clone(), format!("let {}", one.name), one.span)
                }
            };
            let message = format!(
                "the type of `{name}` depends on `{name}` itself, write it: `{short} : Int = ...`"
            );
            self.circles.push(Error { span, message });
            self.set_late_type(id, told());
            return;
        }
        if self.finding.len() >= MAX_FINDING {
            self.deeper = Some(id);
            return;
        }
        self.finding.push(id);
        let visible = std::mem::take(&mut self.visible);
        let given = self.given.len();
        let (errors, warnings) = (self.errors.len(), self.warnings.len());
        let (type_errors, unsupported) = (self.type_errors.len(), self.unsupported.len());
        let (blocks, places) = (self.blocks.len(), self.other_places.len());

        let owner = match id {
            Late::Const(_) => Owner::scope(self, code.scope),
            Late::Let(class, _) => Owner::of_object(self, class),
        };
        let body = std::slice::from_ref(&code.value);
        let mut value = Builder::new(self, Place::Value, owner, Program::MAIN, body);
        if let Late::Let(..) = id {
            value.group_object(code.value.span);
        }
        let result = value.value(&code.value);
        let mut ty = value.f.vars[result].ty;

        // The code is lowered again in its own place, and everything is reported there.
        if self.errors.len() > errors {
            // The value uses variables of the file, nobody knows them here.
            ty = told();
        }
        self.errors.truncate(errors);
        self.warnings.truncate(warnings);
        self.type_errors.truncate(type_errors);
        self.unsupported.truncate(unsupported);
        self.blocks.truncate(blocks);
        self.other_places.truncate(places);
        self.finding.pop();
        self.visible = visible;
        self.given.truncate(given);
        if self.late_type(id) == Ty::Never && self.deeper.is_none() {
            self.set_late_type(id, ty);
        }
    }

    /// A function without a result type gives `nil`.
    pub fn result_type(&self, scope: ScopeId, def: &Def) -> Ty {
        let result = def.result.as_ref();
        result.map_or(Ty::Nil, |ty| self.written(scope, ty))
    }

    pub fn type_name(&self, ty: Ty) -> String {
        let (classes, enums) = (&self.described, &self.described_enums);
        types::type_name(classes, enums, &self.types, ty)
    }

    pub fn accepts(&self, want: Ty, got: Ty) -> bool {
        types::accepts(&self.described, &self.types, want, got)
    }

    /// Whether it is the same type, as far as we know.
    pub fn same(&self, a: Ty, b: Ty) -> bool {
        types::same(&self.types, a, b)
    }

    pub fn optional(&self, ty: Ty) -> Ty {
        self.types.optional(ty)
    }

    pub fn without_nil(&self, ty: Ty) -> Ty {
        self.types.without_nil(ty)
    }

    /// Whether a number, a symbol or a lambda from the code depends on this type.
    pub fn changes_literals(&self, ty: Ty) -> bool {
        types::changes_literals(&self.types, ty)
    }

    fn advice(&self, want: Ty, got: Ty) -> String {
        let (classes, enums) = (&self.described, &self.described_enums);
        types::advice(classes, enums, &self.types, want, got)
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

fn is_optional(ty: Ty) -> bool {
    matches!(ty, Ty::Optional(_))
}

/// Whether it is not `nil`. A type we do not know is not a reason for an error.
fn is_value(ty: Ty) -> bool {
    ty != Ty::Nil && !is_optional(ty)
}

/// The same as `Types::is_plain`, but nobody knows yet what `T` is.
fn could_be_plain(types: &crate::Types, ty: Ty) -> bool {
    match ty {
        Ty::Param(_) => true,
        Ty::Struct(_) | Ty::Class(_) | Ty::Enum(_) => {
            let args = types.args(ty).unwrap_or_default();
            args.iter().all(|arg| could_be_part(types, *arg))
        }
        Ty::Tuple(id) => {
            let parts = types.parts(id);
            parts.iter().all(|part| could_be_part(types, *part))
        }
        Ty::Array(id) => could_be_part(types, types.item(id)),
        ty => types.is_plain(ty),
    }
}

fn could_be_part(types: &crate::Types, ty: Ty) -> bool {
    match ty {
        Ty::Optional(id) => could_be_plain(types, types.item(id)),
        Ty::Nil | Ty::Never => true,
        ty => could_be_plain(types, ty),
    }
}

impl Builder<'_> {
    pub fn type_error(&mut self, span: Span, message: String) {
        self.cx.type_error(span, message);
    }

    /// Only for `dzyga build`: other commands can do it.
    pub fn cannot_build(&mut self, span: Span, what: &str) {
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
        for param in &def.params {
            if let Some(ty) = &param.ty
                && !self.takes_type(def, param, ty)
            {
                self.cx.check_type(self.scope, ty);
            }
        }
        if let Some(ty) = &def.result {
            self.cx.check_type(self.scope, ty);
        }
        // `check_method` tells about methods.
        if self.class.is_none() {
            self.cx.check_raises(self.scope, &def.raises);
        }
        self.check_question(def);
        for param in &def.params {
            if param.block {
                if param.ty.is_none() {
                    let name = &param.name;
                    let message = format!(
                        "block parameter `{name}` has no type, write it: `&{name} : Int -> nil`"
                    );
                    self.type_error(param.span, message);
                }
                continue;
            }
            if param.rest {
                let known = self.cx.param_var_type(self.scope, param);
                match &param.ty {
                    None => self.no_param_type(param),
                    Some(ty) if !self.is_compiled(known) => self.unknown_type(ty),
                    Some(_) => {}
                }
                self.set_declared(&param.name, known);
                continue;
            }
            let known = self.cx.param_type(self.scope, param);
            match &param.ty {
                None => self.no_param_type(param),
                Some(ty) => {
                    self.set_declared(&param.name, known);
                    if param.borrow.is_some() && !can_borrow(known) {
                        self.type_error(ty.span, no_borrow(&types::text(ty)));
                    }
                    if let (Some(Borrow::Mut), Ty::Struct(_), Some(default)) =
                        (param.borrow, known, &param.default)
                    {
                        let message = format!(
                            "`{}` is `borrow mut`, and the value by default is a copy: the change \
                             would be lost",
                            param.name
                        );
                        self.type_error(default.span, message);
                    }
                    if param.borrow.is_some() && matches!(known, Ty::Struct(_)) {
                        let what = format!("`borrow` with type `{}`", types::text(ty));
                        self.cannot_build(ty.span, &what);
                    } else if !self.is_compiled(known) {
                        self.unknown_type(ty);
                    }
                }
            }
        }
        if let Some(ty) = &def.result {
            let known = self.cx.written(self.scope, ty);
            if known != Ty::Nil && !self.is_compiled(known) {
                self.unknown_type(ty);
            }
        }
    }

    pub fn no_param_type(&mut self, param: &Param) {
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
        let types = &self.cx.types;
        // `T` is checked in the call that gives the type.
        let simple = |ty| match ty {
            // The call has an error about the type itself.
            Ty::Type(_) => true,
            Ty::Optional(id) => could_be_plain(types, types.item(id)),
            // Their fields and data are checked where the program uses them, and types in
            // parentheses where it makes the value.
            Ty::Struct(_) | Ty::Enum(_) => true,
            ty => could_be_plain(types, ty),
        };
        match ty {
            ty if ty.is_empty() => matches!(ty, Ty::Array(_)),
            Ty::Array(id) => simple(types.item(id)),
            ty => simple(ty),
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

    /// The first value of a variable with a written type.
    pub fn first_value(&mut self, name: &str, value: VarId) {
        if let Some((0, LocalKind::Var { id, .. })) = self.local(name) {
            let id = *id;
            self.note_value(0, id, value);
        }
    }

    /// `x = nil` without a type: later nobody knows what else can be there.
    pub fn check_not_only_nil(&mut self, name: &str, value: VarId, place: Span) {
        let instrs = self.f.blocks.iter().flat_map(|block| &block.instrs);
        let mut made = instrs.filter(|instr| instr.target == value);
        if !made.any(|instr| instr.kind == InstrKind::Nil) || self.f.vars[value].ty != Ty::Nil {
            return;
        }
        let message = format!(
            "the type of `{name}` is not known from `nil`, write it: `{name} : Int? = nil`"
        );
        self.type_error(place, message);
        self.f.vars[value].ty = told();
    }

    /// Remembers how a value that can be `nil` is written.
    pub fn note_source(&mut self, expr: &Expr, value: VarId) {
        let ty = self.f.vars[value].ty;
        if !matches!(ty, Ty::Optional(_) | Ty::Function(_) | Ty::Dynamic) {
            return;
        }
        // A field of a decorator is never known to be not `nil`.
        if matches!(self.place, Place::Around(_))
            && let ExprKind::Local(name) = &expr.kind
            && let Some(key) = self.key(name)
            && self.changes.loose.contains(&key)
        {
            return;
        }
        let text = path(expr);
        if !text.contains("...") {
            let is_var = matches!(expr.kind, ExprKind::Local(_));
            self.f.sources.insert(value, Source { text, is_var });
        }
    }

    /// Checks a value for a place where the type is written.
    pub fn expect(&mut self, want: Ty, value: VarId, span: Span) {
        self.expect_in("", want, value, span);
    }

    /// The same, `what` is the place for the error: "field `age`: ".
    pub fn expect_in(&mut self, what: &str, want: Ty, value: VarId, span: Span) {
        if want.is_known()
            && let Some(branches) = self.take_branches(value, span)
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
        let place = self.cx.without_nil(want);
        // An incomplete place comes from `==`, the type will come from the other value.
        // After an error it does not matter.
        let is_complete = self.is_dynamic
            || !self.cx.errors.is_empty()
            || !self.cx.type_errors.is_empty()
            || types::is_complete(&self.cx.types, place);
        if is_complete && self.cx.has_empty(got) && self.cx.accepts(want, got) {
            self.f.vars[value].ty = place;
        }
        if !self.cx.accepts(want, got)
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

    pub fn unexpected(&mut self, what: &str, want: Ty, got: Ty, span: Span) {
        let advice = self.cx.advice(want, got);
        let want = self
            .cx
            .types
            .with_second_name(want, self.cx.type_name(want));
        let got = self.cx.type_name(got);
        let message = format!("{what}expected {want}, but this is `{got}`{advice}");
        self.type_error(span, message);
    }

    /// The type of `self` in the text of this class. The hidden class of a test group has none.
    pub fn self_type(&self, class: ClassId, span: Span) -> Ty {
        // Code of a mixin works with an object of the type that has it.
        let class = self.cx.classes[class]
            .link
            .as_ref()
            .map_or(class, |link| link.host);
        if let Some(extension) = &self.cx.classes[class].extension {
            let ty = extension.about.ty;
            let is_known = !self.is_dynamic || ty.class().is_some();
            return if is_known { ty } else { told() };
        }
        match self.cx.described.get(class) {
            Some(about) => Ty::of_class(about.kind, class),
            None if self.cx.is_dynamic(span) => told(),
            None => Ty::Nil,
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
        if self.is_reachable()
            && let Some((place, message)) = self.object_in_literal(id, value, span)
        {
            self.type_error(place, message);
        }
    }

    /// An object of a class in this value or in the elements written in the code. What lies in
    /// other collections is seen only at run time: they can be empty.
    fn object_in_literal(&self, id: ConstId, value: VarId, span: Span) -> Option<(Span, String)> {
        let mut values = vec![(value, span)];
        while let Some((value, span)) = values.pop() {
            if let Some(message) = self.cx.object_in_constant(id, self.f.vars[value].ty) {
                return Some((span, message));
            }
            if self.f.vars[value].name.is_some() {
                continue;
            }
            let instrs = self.f.blocks.iter().flat_map(|block| &block.instrs);
            let mut written = instrs.filter(|instr| instr.target == value);
            let (Some(only), None) = (written.next(), written.next()) else {
                continue;
            };
            let parts = match &only.kind {
                InstrKind::Array(parts)
                | InstrKind::NewSet(parts)
                | InstrKind::Tuple(parts)
                | InstrKind::Join(parts) => parts.clone(),
                InstrKind::NewHash(pairs) => pairs.iter().flat_map(|(a, b)| [*a, *b]).collect(),
                InstrKind::Copy(from)
                | InstrKind::Move(from)
                | InstrKind::SetFrom(from)
                | InstrKind::Elements(from) => vec![*from],
                _ => continue,
            };
            let parts = parts.into_iter().rev();
            values.extend(parts.map(|part| (part, self.first_place(part).unwrap_or(span))));
        }
        None
    }

    pub fn expect_result(&mut self, def: &Def, value: VarId, span: Span) {
        if def.result.is_some() {
            let result = self.cx.result_type(self.scope, def);
            // `: Type(T)` has an error of its own.
            if !matches!(result, Ty::Type(_)) {
                self.expect(result, value, span);
            }
        }
    }

    /// The code after `return`, `break`, `next` and `raise` does not run.
    pub fn is_reachable(&self) -> bool {
        self.f.blocks[self.f.current].end.is_none()
    }

    /// A value for a place whose type is not known or where any type is allowed.
    pub fn give_away(&mut self, value: VarId, span: Span) {
        // Maybe nobody needs the value: `each { |n| if n > 0 then n else "no" end }`.
        self.take_branches(value, span);
        self.empty_goes_away(value, span);
    }

    pub fn empty_goes_away(&mut self, value: VarId, span: Span) {
        if self.cx.has_empty(self.f.vars[value].ty) && self.f.vars[value].name.is_none() {
            self.f.vars[value].ty = self.cx.any_value(span);
        }
    }

    /// Types of branches of this value if they have no common type. From now on it goes to a place
    /// that takes anything. A variable keeps its branches, and `settle_mixed` tells about them: it
    /// needs a type wherever its value goes, as in `each { |n| x = if n > 0 then n else "no" end }`.
    pub fn take_branches(&mut self, value: VarId, span: Span) -> Option<Mixed> {
        if self.f.vars[value].name.is_some() {
            return None;
        }
        let branches = self.f.mixed.remove(&value)?;
        self.f.vars[value].ty = self.cx.any_value(span);
        Some(branches)
    }

    /// Whether this command stands above the place where the constant gets its value: such a read
    /// is a `panic`. A lambda can be called later.
    fn is_early(&self, id: ConstId, span: Span) -> bool {
        let constant = &self.cx.constants[id];
        let in_command = matches!(self.place, Place::File) && self.outer.is_empty();
        let place = constant.span.filter(|_| constant.func.is_none());
        in_command && place.is_some_and(|place| span.start < place.end)
    }

    /// `x.hash` where the type of `x` has no own `hash` is always the built-in one. A subclass, or
    /// what stands for `T`, can have a field with this name and any type.
    pub fn ready_hash(&self, kind: InstrKind) -> InstrKind {
        let inner = match &kind {
            InstrKind::Place(read) => read,
            kind => kind,
        };
        let (receiver, name) = match inner {
            InstrKind::Method {
                receiver,
                name,
                args,
                written,
                block: None,
            } if args.is_empty() && written.labels.is_empty() => (*receiver, name),
            InstrKind::Member { object, name, .. } => (*object, name),
            _ => return kind,
        };
        if self.is_dynamic || &**name != "hash" {
            return kind;
        }
        let is_ready = match self.f.vars[receiver].ty {
            Ty::Param(_) | Ty::Error(None) => true,
            Ty::Class(id) | Ty::Mixin(id) | Ty::Error(Some(id)) => {
                let class = &self.cx.classes[id];
                class.kind != ClassKind::Actor
                    && class.field(name).is_none()
                    && class.signature(name).is_none()
            }
            _ => false,
        };
        if is_ready {
            InstrKind::Hash(receiver)
        } else {
            kind
        }
    }

    /// The class and the number of the `let` that the instruction reads.
    fn read_let(&self, kind: &InstrKind) -> Option<(ClassId, FieldId)> {
        let (class, field) = match kind {
            InstrKind::Field { class, field, .. } | InstrKind::ParentPlace { class, field, .. } => {
                (*class, *field)
            }
            InstrKind::Method { receiver, name, .. }
            | InstrKind::Member {
                object: receiver,
                name,
                ..
            } => {
                let class = self.f.vars[*receiver].ty.class()?;
                (class, self.cx.classes[class].field(name)?)
            }
            _ => return None,
        };
        self.cx.classes[class]
            .is_let(field)
            .then_some((class, field))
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
        if let Some((class, field)) = self.read_let(inner) {
            let (first, field) = self.cx.first_let(class, field);
            self.cx.find_late_type(Late::Let(first, field));
        }
        let (empty, settled) = (RefCell::default(), RefCell::default());
        // An object for the next dot of the chain comes from the chain itself.
        let chained = match inner {
            InstrKind::Method { receiver, .. } => Some(*receiver),
            InstrKind::Member { object, .. } => Some(*object),
            _ => None,
        };
        let chained = chained.filter(|object| self.after_safe_dot(*object));
        let results = &self.cx.results;
        let constants = &self.cx.constants;
        let package = self.package();
        let known = Known {
            outer: &|OuterVar { level, var }| self.outer[self.outer.len() - level].vars[var].ty,
            maybe_nil: &self.f.maybe_nil,
            classes: self.classes(),
            enums: self.enums(),
            types: &self.cx.types,
            mixed: &self.f.mixed,
            settled: &settled,
            empty: &empty,
            vars: &self.f.vars,
            from: self.text_class(),
            package: &package,
            call: &|func| {
                let known = self.f.gives.or_else(|| results.get(&func).copied());
                match func {
                    // It ends only with `break`, see `add_breaks`.
                    Program::LOOP => Ty::Never,
                    _ => known.unwrap_or_else(told),
                }
            },
            found: self
                .f
                .found
                .as_ref()
                .map(|found| (&*found.params, &*found.types)),
            constant: &|id: ConstId| {
                if self.is_early(id, span) {
                    Ty::Never
                } else if !self.is_dynamic && self.cx.is_dynamic_constant(id) {
                    Ty::Dynamic
                } else {
                    constants[id].ty
                }
            },
            let_type: &|class, field| self.cx.seen_let(class, field, self.is_dynamic),
            int: &|var| self.int_from_code(var),
            symbol: &|var| self.symbol_from_code(var),
            star: &|var| self.f.stars.get(&var).copied().unwrap_or_else(told),
            source: &|var| self.f.sources.get(&var).cloned(),
            in_chain: chained.is_some(),
            block: self.block_gives(kind),
            own_block: &|level| self.own_block(level),
            errors: &|var| self.f.errors.get(&var).cloned(),
        };
        // Nobody but the lowering knows that this `Hash` is a shared table.
        let is_update = matches!(kind, InstrKind::Method { name, .. } if &**name == UPDATE);
        let result = match self.f.gives.filter(|_| is_update) {
            Some(ty) => Ok(ty),
            None => known.result(kind),
        };
        let new = match result {
            Ok(new) => new,
            Err(problem) => {
                let place = problem.place.and_then(|var| self.f.places.get(&var));
                // In a chain the mistake is this dot: `.size` in `user?.city.size`.
                let object = chained.filter(|object| is_optional(self.f.vars[*object].ty));
                let object = object.and_then(|object| self.f.places.get(&object));
                let dot = object.map(|object| Span {
                    start: object.end,
                    ..span
                });
                let found = problem.span.or(place.copied()).or(dot);
                let span = found.unwrap_or(span);
                self.type_error(span, problem.message);
                told()
            }
        };
        if let InstrKind::Method { receiver, name, .. }
        | InstrKind::Member {
            object: receiver,
            name,
            ..
        } = inner
            && &**name == "hash"
        {
            // What stands for `T` must have it too.
            self.cx.key_problem(self.f.vars[*receiver].ty);
        }
        if let InstrKind::Hash(value) = inner
            && let ty @ Ty::Param(_) = self.f.vars[*value].ty
        {
            self.cx.key_problem(ty);
        }
        let new = match self.read_variable(inner) {
            Some(key) if self.is_sure(key) => self.cx.without_nil(new),
            _ => new,
        };
        if let Some(key) = self.read_variable(inner)
            && let Some(classes) = self
                .cx
                .notes
                .get(&key)
                .and_then(|note| note.classes.clone())
        {
            self.f.errors.insert(target, classes);
        }
        for id in settled.into_inner() {
            self.take_branches(id, span);
        }
        for (id, ty) in empty.into_inner() {
            let var = &self.f.vars[id];
            if var.name.is_none() && self.cx.has_empty(var.ty) {
                self.f.vars[id].ty = self.cx.without_nil(ty);
            }
        }
        if !new.is_known() && new != Ty::Never {
            // The type of the place that takes `[]` here is not known.
            for id in kind.uses() {
                self.empty_goes_away(id, span);
            }
        }
        match kind {
            InstrKind::Store { cell, value } => {
                let (level, var) = self.cell_owner(*cell);
                self.note_value(level, var, *value);
                self.put_value(level, var, *value, span);
            }
            InstrKind::SetOuter(OuterVar { level, var }, value) => {
                self.note_value(*level, *var, *value);
                self.put_value(*level, *var, *value, span);
            }
            InstrKind::NewCell(from) if *from == target => return,
            InstrKind::Copy(from) | InstrKind::Move(from) | InstrKind::NewCell(from)
                if self.f.vars[target].name.is_some() =>
            {
                self.note_value(0, target, *from);
            }
            _ => {}
        }
        match kind {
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

    /// The variable of the program this instruction reads.
    fn read_variable(&self, kind: &InstrKind) -> Option<Key> {
        let (level, var) = match kind {
            InstrKind::Copy(var) => (0, *var),
            InstrKind::Load(cell) => self.cell_owner(*cell),
            // The cell itself also comes this way, `cell` takes care of it.
            InstrKind::Outer(OuterVar { level, var }) => (*level, *var),
            _ => return None,
        };
        let code = match level {
            0 => &self.f,
            level => &self.outer[self.outer.len() - level],
        };
        Some((code.id, var))
    }

    /// The variable gets a value: from now on it is `T` or again `T?`.
    fn note_value(&mut self, level: usize, var: VarId, value: VarId) {
        let ty = self.f.vars[value].ty;
        let code = self.code(level);
        if matches!(code.vars[var].ty, Ty::Optional(_)) {
            let key = (code.id, var);
            self.note_write(key, is_value(ty));
        }
    }

    /// Whether the value comes from a chain with `?.` that still goes on.
    fn after_safe_dot(&self, value: VarId) -> bool {
        !self
            .f
            .sources
            .get(&value)
            .is_some_and(|source| source.is_var)
            && self.f.chains.last().is_some_and(super::Chain::is_open)
    }

    /// The type of `&block` of the code that is `level` language blocks away.
    pub fn own_block(&self, level: usize) -> Option<Rc<crate::FunctionType>> {
        let code = match level {
            0 => &self.f,
            level => &self.outer[self.outer.len() - level],
        };
        let mut locals = code.locals.iter().rev();
        locals.find_map(|local| match &local.kind {
            LocalKind::Block { ty, .. } => ty.clone(),
            LocalKind::Var { .. } | LocalKind::Call { .. } | LocalKind::Method => None,
        })
    }

    pub fn code(&mut self, level: usize) -> &mut super::Code {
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
        if is_open && let Some(branches) = self.take_branches(value, span) {
            for (ty, place) in branches {
                self.put_type(level, id, ty, place, place);
            }
            return;
        }
        // Now they are the branches of the variable, wherever this value goes next.
        if !is_open && let Some(branches) = self.f.mixed.remove(&value) {
            self.code(level).mixed.entry(id).or_insert(branches);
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
        let with_nil = types.clone().any(|ty| ty == Ty::Nil || is_optional(ty));
        let want = |ty| if with_nil { self.cx.optional(ty) } else { ty };
        let fits_all = |want: &Ty| types.clone().all(|ty| self.cx.accepts(*want, ty));
        let common = types.clone().filter(|ty| *ty != Ty::Nil);
        let common = common.map(want).find(fits_all);
        if common.is_some() {
            self.f.mixed.remove(&id);
        }
        self.f.vars[id].ty = common.unwrap_or_else(told);
    }

    /// Tells about branches without a common type whose value went to a place without a type.
    /// Called when all the code is ready.
    pub fn settle_mixed(&mut self) {
        for (_, branches) in std::mem::take(&mut self.f.mixed) {
            // `nil` fits any other type.
            let mut types = branches.iter().filter(|(ty, _)| *ty != Ty::Nil);
            let (first, _) = *types.next().expect("`nil` alone is not mixed");
            let mut other = types.clone().filter(|(ty, _)| !self.cx.accepts(first, *ty));
            let (second, span) = *other.next().unwrap_or(&branches[1]);
            let (first, second) = (self.cx.type_name(first), self.cx.type_name(second));
            let message = format!("branches have different types: `{first}` and `{second}`");
            self.type_error(span, message);
        }
    }

    /// A value of type `new` gets into the variable that is `level` language blocks away.
    /// `place` is where the value itself is.
    pub fn put_type(&mut self, level: usize, id: VarId, new: Ty, span: Span, place: Span) {
        if level == 0 && self.f.mixed.contains_key(&id) && new.is_known() {
            self.mix(id, Ty::Never, new, place);
            return;
        }
        let var = &self.code(level).vars[id];
        let (old, name) = (var.ty, var.name.clone());
        if new == Ty::Never || old == new {
            return;
        }
        if old == Ty::Never {
            self.code(level).vars[id].ty = new;
            return;
        }
        if self.cx.accepts(old, new) {
            // A written type stays, a type we do not know spreads.
            if name.is_none() && (!new.is_known() || self.cx.has_empty(old)) {
                // `ready ? [] : [1]`. For a variable `[]` is already an error, see `settle_empty`.
                let joined = self.join_types(old, new).unwrap_or(new);
                self.code(level).vars[id].ty = joined;
            }
            return;
        }
        let Some(name) = name else {
            let Some(joined) = self.join_types(old, new) else {
                return self.mix(id, old, new, place);
            };
            let shown = self.cx.type_name(self.cx.without_nil(joined));
            self.f.vars[id].ty = joined;
            if is_optional(joined) && !is_optional(old) {
                let message = format!(
                    "this can be `nil`: not every branch gives `{shown}`. Add `else` with a value"
                );
                // It is an error only in a place with a type without `?`.
                self.f.maybe_nil.insert(id, (span, message));
            }
            return;
        };
        let advice = match (old, new) {
            (_, Ty::Nil) if self.stop.is_some_and(|stop| stop.has_var(&name)) => {
                ": the code below the `debugger` does not expect it".into()
            }
            (Ty::Nil, ty) => self.with_question(&name, ty),
            (ty, Ty::Nil) => self.with_question(&name, ty),
            (old, new) => self.cx.advice(old, new),
        };
        let (old_name, new_name) = (self.cx.type_name(old), self.cx.type_name(new));
        let message =
            format!("`{name}` is `{old_name}`, but the new value is `{new_name}`{advice}");
        self.type_error(span, message);
    }

    /// How to write a variable that can also hold `nil`.
    fn with_question(&self, name: &str, ty: Ty) -> String {
        let ty = self.cx.type_name(self.cx.optional(ty));
        format!(", write the type where `{name}` is created: `{name} : {ty} = ...`")
    }

    /// The type of a value that has one type in one branch and another type in another.
    pub fn join_types(&self, a: Ty, b: Ty) -> Option<Ty> {
        types::join(&self.cx.described, &self.cx.types, a, b)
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
