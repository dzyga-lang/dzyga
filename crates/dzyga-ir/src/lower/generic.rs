//! Types with parameters: `T` in declarations and what it means in a call.

use std::collections::HashSet;
use std::rc::Rc;

use dzyga_syntax::Op;
use dzyga_syntax::Span;
use dzyga_syntax::ast::{Arg, Class, Def, Expr, ExprKind, Type, TypeKind, TypeParam};

use super::classes::{BUILTIN_TYPES, is_inexact};
use super::kernel::KERNEL;
use super::scopes::{Named, ScopeId};
use super::{Builder, Context, Order, ParamInfo, Signature, path_names};
use crate::types::{self, Parts, told};
use crate::{BinaryOp, ClassId, FuncId, InstrKind, Literal, ParamId, Params, Ty, Types, VarId};

/// What stands for `T` in one call.
#[derive(Clone)]
pub struct Found {
    pub params: Params,
    pub types: Vec<Ty>,
}

/// What we already know about `T` in a call.
#[derive(Clone)]
pub struct Infer {
    params: Params,
    /// The type and whether it is final: `Array(Dog)` cannot become `Array(Animal)`.
    found: Vec<Option<(Ty, bool)>>,
    /// Something is not known because of another mistake or a dynamic file.
    vague: bool,
}

/// Two arguments give different types.
struct Conflict {
    param: ParamId,
    old: Ty,
    new: Ty,
}

impl Infer {
    /// `None` for a function without `forall`.
    pub fn new(signature: &Signature) -> Option<Self> {
        (!signature.forall.is_empty()).then(|| Self {
            params: signature.forall.clone(),
            found: vec![None; signature.forall.len()],
            vague: false,
        })
    }

    pub fn types(&self) -> Vec<Ty> {
        let found = self.found.iter();
        found
            .map(|one| one.map_or_else(told, |(ty, _)| ty))
            .collect()
    }

    pub fn signature(&self, types: &Types, signature: &Signature) -> Signature {
        signature.with(types, &self.params, &self.types())
    }

    fn replace(&self, types: &Types, ty: Ty) -> Ty {
        types.replace(ty, &self.params, &self.types())
    }

    /// The same type for an example: `Int` stands where nothing is known.
    fn replace_open(&self, types: &Types, ty: Ty) -> Ty {
        let found = self.found.iter();
        let found = found.map(|one| one.map_or(Ty::Int, |(ty, _)| ty));
        types.replace(ty, &self.params, &found.collect::<Vec<_>>())
    }

    /// Whether the type has something we do not know yet.
    fn is_open(&self, types: &Types, ty: Ty) -> bool {
        let open = self.params.iter().zip(&self.found);
        let open: Vec<ParamId> = open
            .filter(|(_, found)| found.is_none())
            .map(|(param, _)| *param)
            .collect();
        types.mentions(ty, &open)
    }

    /// What a value of type `got` in the place of type `want` tells.
    pub fn learn(&mut self, cx: &Context, want: Ty, got: Ty) {
        // The first value cannot disagree with anything.
        let _ = compare(cx, self, want, got, true);
    }

    /// From now on the types found so far do not change.
    fn settle(&mut self) {
        for (_, is_final) in self.found.iter_mut().flatten() {
            *is_final = true;
        }
    }
}

impl Context {
    /// `T` in `class Stack(T)`. `base` is the type without parentheses.
    pub fn declare_params(&mut self, base: Ty, params: &[TypeParam]) -> Params {
        let names = params.iter().map(|param| param.name.as_str().into());
        let ids = self.types.new_params(names);
        self.types.declare(base, ids.clone());
        ids
    }

    /// Reports wrong names of parameters. `name` is the class or the `enum`.
    pub fn check_params(&mut self, scope: ScopeId, name: &str, params: &[TypeParam]) {
        for (i, param) in params.iter().enumerate() {
            let twice = params[..i].iter().any(|other| other.name == param.name);
            let problem = if twice {
                Some(format!("`{}` is already in the parentheses", param.name))
            } else {
                self.taken_name(scope, &param.name)
            };
            if let Some(problem) = problem {
                let message = format!("{problem}, choose another name: `{name}(T)`");
                self.error(param.span, message);
            }
        }
    }

    fn taken_name(&self, scope: ScopeId, name: &str) -> Option<String> {
        if name == KERNEL {
            return Some("`Kernel` is the built-in functions of the language".into());
        }
        let path = [name];
        let taken =
            BUILTIN_TYPES.contains(&name) || self.find_path(scope, &path).is_ok_and(is_type);
        taken.then(|| format!("there is already a type `{name}`"))
    }

    /// `forall T`: from here on the names are visible. `func` is the function.
    pub fn declare_forall(&mut self, scope: ScopeId, def: &Def, func: FuncId) -> Params {
        if def.forall.is_empty() {
            return Params::default();
        }
        for (i, param) in def.forall.iter().enumerate() {
            let name = &param.name;
            let twice = def.forall[..i].iter().any(|other| other.name == *name);
            let problem = if twice {
                Some(format!("`{name}` is already in `forall`"))
            } else if self.visible_param(name).is_some() {
                Some(format!(
                    "`{name}` is already a parameter of the class, choose another name"
                ))
            } else {
                let taken = self.taken_name(scope, name);
                taken.map(|problem| format!("{problem}, choose another name: `forall T`"))
            };
            if let Some(problem) = problem {
                self.error(param.span, problem);
            }
        }
        let names = def.forall.iter().map(|param| param.name.as_str().into());
        let params = self.types.new_params(names);
        self.visible.extend(params.iter());
        self.forall.insert(func, params.clone());
        params
    }

    /// Every `T` from `forall` must be in the types of the signature.
    pub fn check_forall(&mut self, def: &Def, signature: &Signature) {
        let params = signature.params.iter().map(|param| param.ty);
        let block = signature.block.iter().flatten();
        let block = block.flat_map(|ty| ty.params.iter().copied().chain([ty.result]));
        let all: Vec<Ty> = params.chain(block).chain([signature.gives]).collect();
        for (i, (param, id)) in def.forall.iter().zip(&*signature.forall).enumerate() {
            let twice = def.forall[i + 1..]
                .iter()
                .any(|other| other.name == param.name);
            if !twice && !all.iter().any(|ty| self.types.mentions(*ty, &[*id])) {
                let name = &param.name;
                let message = format!(
                    "`{name}` is not in the types of `{}`, nothing can tell what it is",
                    def.name
                );
                self.error(param.span, message);
            }
        }
    }

    pub fn visible_param(&self, name: &str) -> Option<ParamId> {
        find_param(&self.types, &self.visible, name)
    }

    /// The class around that has `T`, if it is not visible here: the constant is one for all the
    /// types, and a nested class has its own parameters.
    pub fn hidden_param(&self, scope: ScopeId, name: &str) -> Option<String> {
        let mut next = Some(scope);
        let mut is_own = true;
        while let Some(scope) = next {
            let around = &self.scopes[scope];
            next = around.outer;
            let Some(class) = around.class else { continue };
            let class = &self.classes[class];
            if find_param(&self.types, &class.params, name).is_some() {
                let class = &class.name;
                return Some(if is_own {
                    format!("`{name}` is not known here: the constant is one for all `{class}`")
                } else {
                    format!("`{name}` of `{class}` is not visible in a nested class")
                });
            }
            is_own = false;
        }
        None
    }

    /// What is wrong with `count` types in the parentheses of a class or an `enum`.
    pub fn wrong_count(&self, name: &str, base: Ty, count: usize) -> Option<String> {
        let need = self.types.params_of(base).map_or(0, |params| params.len());
        self.wrong_number(name, need, count)
    }

    /// The same if this many are needed.
    pub fn wrong_number(&self, name: &str, need: usize, count: usize) -> Option<String> {
        match need {
            _ if need == count => None,
            0 => Some(format!("`{name}` has no types in parentheses")),
            1 => Some(format!(
                "`{name}` needs 1 type in parentheses, for example `{}`",
                example(name, need)
            )),
            _ => Some(format!(
                "`{name}` needs {need} types in parentheses, for example `{}`",
                example(name, need)
            )),
        }
    }

    pub fn base_of(&self, named: Named) -> Option<Ty> {
        match named {
            Named::Class(id) => Some(Ty::of_class(self.classes[id].kind, id)),
            Named::Enum(id) => Some(Ty::Enum(id)),
            Named::Const(_)
            | Named::Module(_)
            | Named::Table(_)
            | Named::Root
            | Named::TypeName(_) => None,
        }
    }

    /// The type when nobody knows what stands in the parentheses.
    pub fn with_unknown(&self, base: Ty) -> Ty {
        match self.types.params_of(base) {
            Some(params) => self.types.with_args(base, vec![told(); params.len()]),
            None => base,
        }
    }

    /// Remembers what was given instead of the parameters of this type: some of them can be keys.
    pub fn give(&mut self, base: Ty, args: &[(Ty, Span)]) {
        if let Some(params) = self.types.params_of(base) {
            let given = params.iter().zip(args);
            self.given
                .extend(given.map(|(param, (ty, span))| (*param, *ty, *span)));
        }
    }

    /// `class Names < Stack(String)`: the parent together with its types.
    pub fn find_kin(&mut self, id: ClassId, class: &Class) {
        let (Some(parent), Some(written)) = (self.classes[id].parent, &class.parent) else {
            return;
        };
        let base = Ty::Class(parent);
        let name = written.path.join("::");
        let args = &class.parent_args;
        let kin = if let Some(problem) = self.wrong_count(&name, base, args.len()) {
            self.type_error(written.span, problem);
            self.with_unknown(base)
        } else if args.is_empty() {
            base
        } else {
            let scope = self.scopes[self.classes[id].scope].outer.unwrap_or(0);
            let visible = self.classes[id].params.clone();
            let args = args
                .iter()
                .map(|arg| self.written_with(scope, arg, &visible));
            self.types.with_args(base, args.collect())
        };
        self.class_mut(id).kin = Some(kin.class().unwrap_or(parent));
    }

    /// Reports wrong types after the name of the parent.
    pub fn check_kin(&mut self, id: ClassId, class: &Class) {
        let Some(parent) = self.classes[id].kin.map(|kin| self.types.base(kin)) else {
            return;
        };
        let scope = self.scopes[self.classes[id].scope].outer.unwrap_or(0);
        let args = &class.parent_args;
        for arg in args {
            self.check_type(scope, arg);
        }
        let args = args.iter().map(|arg| (self.written(scope, arg), arg.span));
        let args: Vec<_> = args.collect();
        self.give(Ty::Class(parent), &args);
    }

    /// The ancestor `base` of the class together with its types.
    pub fn ancestor(&self, class: ClassId, base: ClassId) -> Option<ClassId> {
        let next = |id: &ClassId| self.classes.get(*id)?.kin;
        std::iter::successors(Some(class), next).find(|id| self.types.base(*id) == base)
    }

    /// The type written in the text of the class `from` as the class `class` sees it.
    pub fn seen_type(&self, scope: ScopeId, ty: &Type, class: Option<ClassId>) -> Ty {
        let Some(from) = self.scopes[scope].class else {
            return self.written_with(scope, ty, &[]);
        };
        let params = self.classes[from].params.clone();
        let ty = self.written_with(scope, ty, &params);
        let kin = class.and_then(|class| self.ancestor(class, from));
        match kin.and_then(|kin| self.types.args(Ty::Class(kin))) {
            Some(args) => self.types.replace(ty, &params, &args),
            None => ty,
        }
    }

    /// Whether this is `T` of the class with this body.
    pub fn is_class_param(&self, scope: ScopeId, path: &[String], args: &[Type]) -> bool {
        let class = self.scopes[scope].class;
        let ([name], [], Some(class)) = (path, args, class) else {
            return false;
        };
        find_param(&self.types, &self.classes[class].params, name).is_some()
    }

    /// `T` is `String` for a subclass: the end of an error about the types of the ancestor.
    pub fn explain_params(&self, class: Option<ClassId>, from: ClassId) -> String {
        let kin = class.and_then(|class| self.ancestor(class, from));
        let args = kin.and_then(|kin| self.types.args(Ty::Class(kin)));
        let Some(args) = args.filter(|_| class != Some(from)) else {
            return String::new();
        };
        let parts = self.classes[from].params.iter().zip(&*args);
        let parts = parts.map(|(param, ty)| {
            let (name, ty) = (self.types.param_name(*param), self.early_name(*ty));
            format!("`{name}` is `{ty}`")
        });
        format!(". Here {}", parts.collect::<Vec<_>>().join(", "))
    }

    /// The name of a type while classes are not described yet.
    pub fn early_name(&self, ty: Ty) -> String {
        let (classes, enums) = (self.program_classes(), self.program_enums());
        types::type_name(&classes, &enums, &self.types, ty)
    }

    /// The parameters whose values lie right in this struct.
    pub fn direct_params(&self, id: ClassId) -> HashSet<ParamId> {
        self.params_inside(id, &mut HashSet::from([id]))
    }

    fn params_inside(&self, id: ClassId, seen: &mut HashSet<ClassId>) -> HashSet<ParamId> {
        let mut found = HashSet::new();
        let mut queue = self.classes[id].field_types();
        while let Some(ty) = queue.pop() {
            match ty {
                Ty::Param(param) => {
                    found.insert(param);
                }
                Ty::Optional(_) | Ty::Tuple(_) => queue.extend(self.types.inside(ty)),
                Ty::Struct(inner) => {
                    let base = self.types.base(inner);
                    let args = self.types.args(ty).unwrap_or_default();
                    if args.is_empty() || !seen.insert(base) {
                        continue;
                    }
                    let held = self.params_inside(base, seen);
                    let params = self.classes[base].params.iter().zip(&*args);
                    queue.extend(
                        params
                            .filter(|(param, _)| held.contains(param))
                            .map(|(_, ty)| *ty),
                    );
                }
                _ => {}
            }
        }
        found
    }

    /// The class from a branch with the types that a value of type `value` gives it. `Err` is the
    /// parameter they do not tell about.
    pub fn types_of_value(&self, class: ClassId, value: Ty) -> Result<ClassId, ParamId> {
        let base = Ty::of_class(self.classes[class].kind, class);
        let Some(params) = self.types.params_of(base) else {
            return Ok(class);
        };
        let unknown = self.with_unknown(base).class().unwrap_or(class);
        let kin = match value {
            Ty::Struct(id) if self.types.base(id) == class => return Ok(id),
            Ty::Class(id) => {
                if let Some(known) = self.ancestor(id, class) {
                    return Ok(known);
                }
                self.ancestor(class, self.types.base(id))
            }
            _ => None,
        };
        let Some(kin) = kin else {
            return Ok(unknown);
        };
        let mut infer = Infer {
            found: vec![None; params.len()],
            params,
            vague: false,
        };
        // A wrong type is told about when the whole classes are compared.
        let _ = compare(self, &mut infer, Ty::Class(kin), value, false);
        let mut pairs = infer.params.iter().zip(&infer.found);
        match pairs.find(|(_, found)| found.is_none()) {
            Some((param, _)) if !infer.vague => Err(*param),
            _ => {
                let ty = self.types.with_args(base, infer.types());
                Ok(ty.class().unwrap_or(unknown))
            }
        }
    }

    /// Whether every key of `Hash` and value of `Set` has `hash`, also when it is `T` that means
    /// different types in different places.
    pub fn check_keys(&mut self) {
        let given = std::mem::take(&mut self.given);
        self.check_read_types(&given);
        let mut size = usize::MAX;
        while size != self.key_params.len() {
            size = self.key_params.len();
            for (param, ty, _) in &given {
                if self.key_params.contains(param) {
                    self.key_problem(*ty);
                }
            }
        }
        let mut seen = HashSet::new();
        for (param, ty, span) in given {
            if self.key_params.contains(&param)
                && seen.insert((span.start, span.end))
                && let Some(problem) = self.key_problem(ty)
            {
                let name = self.types.param_name(param);
                let message = format!("{problem}, and `{name}` is such a key");
                self.type_error(span, message);
            }
        }
    }
}

fn is_type(named: Named) -> bool {
    matches!(named, Named::Class(_) | Named::Enum(_) | Named::TypeName(_))
}

/// `Pair(Int, String)`
pub fn example(name: &str, count: usize) -> String {
    let types = ["Int", "String", "Float", "Bool"].iter().cycle();
    let types: Vec<&str> = types.take(count).copied().collect();
    format!("{name}({})", types.join(", "))
}

pub fn find_param(types: &Types, params: &[ParamId], name: &str) -> Option<ParamId> {
    let mut params = params.iter().rev().copied();
    params.find(|param| *types.param_name(*param) == *name)
}

/// When the value is computed: a number, a symbol and an empty collection wait for the type found
/// by other arguments, and a lambda waits for them too.
fn turn(expr: &Expr, literal: Literal) -> usize {
    match &expr.kind {
        _ if literal != Literal::Other => 1,
        ExprKind::Array(items) if items.is_empty() => 1,
        ExprKind::Hash(pairs) if pairs.is_empty() => 1,
        ExprKind::Set(items) if items.is_empty() => 1,
        ExprKind::Unary {
            op: Op::Minus,
            value,
        } => turn(value, literal),
        ExprKind::Lambda(lambda) if lambda.params.iter().any(|param| param.ty.is_none()) => 2,
        _ => 0,
    }
}

/// Finds types for `T` in `want` by the type of a value. `deep` is for what is inside other types.
fn compare(cx: &Context, infer: &mut Infer, want: Ty, got: Ty, deep: bool) -> Result<(), Conflict> {
    let types = &cx.types;
    if got == Ty::Never || !types.mentions(want, &infer.params) {
        return Ok(());
    }
    if got == Ty::Unknown {
        infer.vague = true;
        return Ok(());
    }
    if let Ty::Param(param) = want {
        return meet(cx, infer, param, got, deep);
    }
    let got = types.without_nil(got);
    let pairs: Vec<(Ty, Ty, bool)> = match (want, got) {
        (Ty::Optional(id), got) => vec![(types.item(id), got, deep)],
        _ if got.is_empty() => Vec::new(),
        (Ty::Array(a), Ty::Array(b)) | (Ty::Set(a), Ty::Set(b)) | (Ty::Type(a), Ty::Type(b)) => {
            vec![(types.item(a), types.item(b), true)]
        }
        (Ty::Hash(a), Ty::Hash(b)) => {
            let ((key, value), (other_key, other)) = (types.pair(a), types.pair(b));
            vec![(key, other_key, true), (value, other, true)]
        }
        (Ty::Tuple(a), Ty::Tuple(b)) => {
            let (a, b) = (types.parts(a), types.parts(b));
            let parts = a.iter().zip(&*b);
            parts.map(|(a, b)| (*a, *b, deep)).collect()
        }
        (Ty::Function(a), Ty::Function(b)) => {
            let (a, b) = (types.function_type(a), types.function_type(b));
            let params = a.params.iter().zip(&b.params);
            let parts = params.map(|(a, b)| (*a, *b, true));
            parts.chain([(a.result, b.result, true)]).collect()
        }
        (Ty::Future(a), Ty::Future(b)) => {
            let (a, b) = (types.function_type(a), types.function_type(b));
            vec![(a.result, b.result, deep)]
        }
        (Ty::Class(_) | Ty::Struct(_) | Ty::Enum(_), _) => {
            let kin = match (want, got) {
                (Ty::Class(want), Ty::Class(got)) => {
                    let kin = cx.ancestor(got, types.base(want));
                    kin.map(Ty::Class)
                }
                _ => (types.base_type(want) == types.base_type(got)).then_some(got),
            };
            let args = kin.and_then(|kin| types.args(kin)).unwrap_or_default();
            let want = types.args(want).unwrap_or_default();
            let parts = want.iter().zip(&*args);
            parts.map(|(a, b)| (*a, *b, true)).collect()
        }
        _ => Vec::new(),
    };
    for (want, got, deep) in pairs {
        compare(cx, infer, want, got, deep)?;
    }
    Ok(())
}

fn meet(
    cx: &Context,
    infer: &mut Infer,
    param: ParamId,
    new: Ty,
    deep: bool,
) -> Result<(), Conflict> {
    let Some(place) = infer.params.iter().position(|one| *one == param) else {
        return Ok(());
    };
    let slot = &mut infer.found[place];
    *slot = match *slot {
        None => Some((new, deep)),
        Some((old, true)) if cx.has_empty(old) => Some((join(cx, old, new).unwrap_or(old), true)),
        Some((_, true)) => return Ok(()),
        Some(_) if deep => Some((new, true)),
        Some((old, false)) => match join(cx, old, new) {
            Some(ty) => Some((ty, false)),
            None => return Err(Conflict { param, old, new }),
        },
    };
    Ok(())
}

fn join(cx: &Context, a: Ty, b: Ty) -> Option<Ty> {
    types::join(&cx.described, &cx.types, a, b)
}

impl Builder<'_> {
    /// `Stack(Int)` before a dot, and `Stack` where the types are forgotten.
    pub fn receiver_type(&mut self, expr: &Expr, call: &str) -> Option<Named> {
        let ExprKind::Applied(ty) = &expr.kind else {
            let named = self.named(expr)?;
            let Some(base) = self.cx.base_of(named) else {
                return Some(named);
            };
            let Some(params) = self.cx.types.params_of(base) else {
                return Some(named);
            };
            let name = super::path(expr);
            let message = format!(
                "`{name}` needs a type in parentheses: `{}.{call}`",
                example(&name, params.len())
            );
            self.type_error(expr.span, message);
            return Some(named_by(self.cx.with_unknown(base), named));
        };
        let named = self.named(expr);
        if named.is_none() {
            let TypeKind::Named { path, .. } = &ty.kind else {
                return None;
            };
            let message = match self.cx.wrong_name(self.scope, path) {
                Some(message) => message,
                None => format!("`{}` has no method `{call}`", types::text(ty)),
            };
            self.cx.error(expr.span, message);
            return None;
        }
        self.cx.check_type(self.scope, ty);
        named
    }

    /// Values of the arguments of a function with `forall`, in the order they are written.
    pub fn generic_args(
        &mut self,
        signature: &Signature,
        args: &[Arg],
        infer: &mut Infer,
    ) -> Vec<VarId> {
        let mut order = Order::new(&signature.params);
        let places = args.iter().map(|arg| {
            let (index, known) = order.next(arg);
            signature.params.get(index).filter(|_| known)
        });
        let places: Vec<_> = places.collect();
        let mut values: Vec<Option<VarId>> = vec![None; args.len()];
        // The written type is exactly `T`, whatever the other arguments are.
        for (i, arg) in args.iter().enumerate() {
            if let Some(ty @ Ty::Type(_)) = places[i].map(|param| param.ty) {
                let value = self.type_argument(&arg.value);
                values[i] = Some(value);
                self.learn(infer, ty, self.f.vars[value].ty, arg.value.span);
            }
        }
        for now in 0..4 {
            for (i, arg) in args.iter().enumerate() {
                let place = places[i].map(|param| param.ty);
                let is_open = place.is_some_and(|ty| self.cx.types.mentions(ty, &infer.params));
                let literal = self.literal(&arg.value);
                // `:none` says nothing about `T` of `Option(T)`, so it waits for all the others.
                let symbol_of = place.map(|ty| self.cx.types.without_nil(ty)).filter(|ty| {
                    is_open && literal == Literal::Symbol && matches!(ty, Ty::Enum(_))
                });
                let turn = if symbol_of.is_some() {
                    3
                } else if is_open {
                    turn(&arg.value, literal)
                } else {
                    0
                };
                if values[i].is_some() || turn > now {
                    continue;
                }
                if arg.is_splat() {
                    let value = self.value(&arg.value);
                    values[i] = Some(value);
                    self.learn_star(signature, i, value, infer);
                    continue;
                }
                let mut written = &arg.value;
                while let Some(value) = self.inside_dbg(written) {
                    written = value;
                }
                if let (Some(ty), ExprKind::Symbol(name)) = (symbol_of, &written.kind)
                    && !infer.vague
                    && infer.is_open(&self.cx.types, ty)
                    && !self.cx.is_dynamic(arg.value.span)
                {
                    let example = self.cx.type_name(infer.replace_open(&self.cx.types, ty));
                    let message = format!(
                        "the type of `:{name}` is not known here, write it: `{example}.{name}`"
                    );
                    self.type_error(arg.value.span, message);
                    infer.vague = true;
                }
                let hint = place.map(|ty| infer.replace(&self.cx.types, ty));
                let lent = places[i].is_some_and(ParamInfo::is_lent);
                let value = self.lent_value(&arg.value, hint.unwrap_or_default(), lent);
                values[i] = Some(value);
                if let Some(place) = place.filter(|_| is_open) {
                    self.learn(infer, place, self.f.vars[value].ty, arg.value.span);
                }
            }
        }
        infer.settle();
        values.into_iter().flatten().collect()
    }

    /// `*items`: the elements may be any of the arguments from this one.
    fn learn_star(&mut self, signature: &Signature, first: usize, value: VarId, infer: &mut Infer) {
        infer.vague = true;
        let ty = self.f.vars[value].ty;
        let Some(parts) = types::parts_after_star(&self.cx.types, ty) else {
            return;
        };
        let params = signature.params.iter();
        let last = params.clone().last().filter(|param| param.rest);
        let places = params.map(|param| param.ty).skip(first);
        let pairs: Vec<(Ty, Ty)> = match parts {
            Parts::Many(ty) => places.map(|place| (place, ty)).collect(),
            Parts::Tuple(parts) => {
                let more = std::iter::repeat_n(last.map(|param| param.ty), parts.len());
                places.chain(more.flatten()).zip(parts).collect()
            }
        };
        for (place, ty) in pairs {
            let _ = compare(self.cx, infer, place, ty, false);
        }
    }

    /// Finds `T` in `want`, the type of a parameter, if the argument has the type `got`.
    fn learn(&mut self, infer: &mut Infer, want: Ty, got: Ty, span: Span) {
        if let Err(conflict) = compare(self.cx, infer, want, got, false) {
            if !infer.vague {
                let name = self.cx.types.param_name(conflict.param);
                let old = self.cx.type_name(conflict.old);
                let new = self.cx.type_name(conflict.new);
                let message = format!("`{name}` is already `{old}` here, but this is `{new}`");
                self.type_error(span, message);
            }
            infer.vague = true;
            for found in &mut infer.found {
                *found = Some((told(), true));
            }
        }
    }

    /// What the block of this call may give, if its result says what `T` is. Inside is the type the
    /// place of the call suggests.
    pub fn block_result(&self, infer: &Infer, signature: &Signature, place: Ty) -> Option<Ty> {
        let block = signature.block.as_ref()?.as_ref()?;
        if !infer.is_open(&self.cx.types, block.result) {
            return None;
        }
        let mut guess = infer.clone();
        let _ = compare(self.cx, &mut guess, signature.result, place, false);
        Some(guess.replace(&self.cx.types, block.result))
    }

    /// The arguments and the block are ready: looks at what the block gives and at the place of the
    /// call.
    pub fn finish_infer(
        &mut self,
        mut infer: Infer,
        signature: &Signature,
        place: Ty,
        span: Span,
    ) -> Found {
        if let Some(Some(block)) = &signature.block {
            match &self.f.ready {
                Some(ready) => self.learn(&mut infer, block.result, ready.gives, span),
                None => infer.vague = true,
            }
        }
        infer.settle();
        if place.is_known() {
            let _ = compare(self.cx, &mut infer, signature.result, place, false);
        }
        let types = self.cx.types.clone();
        let unknown = infer.params.iter().zip(&infer.found);
        let unknown = unknown.filter(|(_, found)| found.is_none());
        let unknown: Vec<ParamId> = unknown.map(|(param, _)| *param).collect();
        if let (Some(first), false) = (unknown.first(), infer.vague) {
            let name = types.param_name(*first);
            let ints = vec![Ty::Int; unknown.len()];
            let advice = if types.mentions(signature.result, &[*first]) {
                let ty = infer.replace(&types, types.replace(signature.result, &unknown, &ints));
                let ty = self.cx.type_name(ty);
                format!(", write the type of the variable: `x : {ty} = ...`")
            } else {
                String::new()
            };
            let message = format!("cannot tell what `{name}` is here{advice}");
            self.type_error(span, message);
        }
        let found = Found {
            params: infer.params.clone(),
            types: infer.types(),
        };
        let given = found.params.iter().zip(&found.types);
        let given = given.map(|(param, ty)| (*param, *ty, span));
        self.cx.given.extend(given);
        found
    }

    /// The beginning of an error about an argument: what `T` is in this call.
    pub fn explain_found(&self, param: Ty, infer: &Infer) -> String {
        let known = infer.params.iter().zip(&infer.found);
        let known = known.filter_map(|(param, found)| Some((param, found.as_ref()?.0)));
        let mut known = known.filter(|(id, _)| self.cx.types.mentions(param, &[**id]));
        known.next().map_or(String::new(), |(id, ty)| {
            let (name, ty) = (self.cx.types.param_name(*id), self.cx.type_name(ty));
            format!("`{name}` is `{ty}` here: ")
        })
    }

    /// A call whose type is known from the signature, not only from the function itself.
    pub fn emit_typed_call(
        &mut self,
        kind: InstrKind,
        gives: Option<Ty>,
        found: Option<Found>,
        span: Span,
    ) -> VarId {
        self.f.gives = gives;
        self.f.found = found;
        let value = self.emit(kind, span);
        self.f.gives = None;
        self.f.found = None;
        value
    }

    /// The type of the operand number `index` for an operator of `Stack(Float)`: at run time nobody
    /// knows about `Float` there. `op` is `None` for `[]` and `[]=`.
    pub fn operand_place(
        &self,
        object: VarId,
        (op, name): (Option<BinaryOp>, &str),
        index: usize,
        value: &Expr,
    ) -> Option<Ty> {
        let ty = self.cx.without_nil(self.f.vars[object].ty);
        self.cx.types.args(ty)?;
        let class = self.typed_class(object, value.span)?;
        let class = self.classes().get(class)?;
        let method = match op {
            Some(op) => types::own_operator(class, op),
            None => class.method(name),
        };
        let param = method?.params.get(index)?;
        Some(param.ty).filter(|_| !is_inexact(value))
    }

    /// Whether an own operator borrows this argument and the argument is a struct.
    pub fn is_operand_lent(
        &self,
        object: VarId,
        (op, name): (Option<BinaryOp>, &str),
        index: usize,
    ) -> bool {
        let (Ty::Struct(id) | Ty::Class(id)) = self.cx.without_nil(self.f.vars[object].ty) else {
            return false;
        };
        let method = self.classes().get(id).and_then(|class| match op {
            Some(op) => types::own_operator(class, op),
            None => class.method(name),
        });
        let param = method.and_then(|method| method.params.get(index));
        param.is_some_and(|param| param.borrow.is_some() && matches!(param.ty, Ty::Struct(_)))
    }

    /// The type of the last parameter of the own `[]=`.
    pub fn written_by_index(&self, class: ClassId, value: &Expr) -> Ty {
        let class = self.classes().get(class);
        let method = class.and_then(|class| class.method("[]="));
        let param = method.and_then(|method| method.params.last());
        let ty = param.map(|param| param.ty).filter(|_| !is_inexact(value));
        ty.unwrap_or_default()
    }

    /// `super` without arguments passes the parameters of the method.
    pub fn passed_types(&self, signature: &Signature, values: &[VarId]) -> Option<Found> {
        let mut infer = Infer::new(signature)?;
        infer.vague = true;
        for (param, value) in signature.params.iter().zip(values) {
            let _ = compare(self.cx, &mut infer, param.ty, self.f.vars[*value].ty, false);
        }
        Some(Found {
            params: infer.params.clone(),
            types: infer.types(),
        })
    }

    pub fn is_type_name(&self, expr: &Expr) -> bool {
        matches!(expr.kind, ExprKind::Applied(_)) || path_names(expr).is_some()
    }
}

pub fn named_by(ty: Ty, named: Named) -> Named {
    match ty {
        Ty::Enum(id) => Named::Enum(id),
        Ty::Class(id) | Ty::Struct(id) | Ty::Mixin(id) => Named::Class(id),
        // The type is too big.
        _ => named,
    }
}

/// The types of a signature with what was found instead of `T`.
pub fn give_types(found: Option<&Found>, types: &Rc<Types>, signature: &Signature) -> Signature {
    let found = found.map(|found| signature.with(types, &found.params, &found.types));
    found.unwrap_or_else(|| signature.clone())
}
