//! Types that values remember: an array from an ordinary file knows what can lie in it, so one look
//! is enough when it comes back from a dynamic file. A collection without a mark is `Dynamic`
//! inside.

use std::rc::Rc;

use dzyga_ir::{
    Class, ClassId, Function, InstrKind, Known, ParamId, Program, Ty, TypeId, Types, same,
};

use crate::by_name;
use crate::value::{Object, Value};

/// Whether values from ordinary files need marks. If there are no dynamic files nobody looks at
/// them, only our own tests do.
pub fn are_needed(program: &Program) -> bool {
    program.has_boundary || cfg!(debug_assertions) && program.is_checked
}

/// The type with real types instead of parameters.
pub fn resolve(program: &Program, ty: Ty, env: Option<&Known>) -> Ty {
    let types = &program.types;
    let is_ready = |ty| types.walk(ty, &mut |ty| !matches!(ty, Ty::Param(_)));
    if is_ready(ty) {
        return ty;
    }
    let ty = env.map_or(ty, |env| env.replace(types, ty));
    if is_ready(ty) {
        return ty;
    }
    debug_assert!(!program.is_checked, "nobody knows what stands for `T`");
    without_params(types, ty)
}

/// A dynamic file can leave the types out, then it is `Dynamic`.
fn without_params(types: &Types, ty: Ty) -> Ty {
    match ty {
        Ty::Param(_) | Ty::Unknown => Ty::Dynamic,
        ty => types.map(ty, &mut |ty| without_params(types, ty)),
    }
}

/// The same for a type with parentheses from the code of `function`.
fn ready(program: &Program, function: &Function, ty: Ty, env: Option<&Known>) -> Ty {
    let ty = resolve(program, ty, env);
    if function.is_dynamic {
        without_params(&program.types, ty)
    } else {
        ty
    }
}

/// The type of this value made in the code of `function`.
pub fn made(
    program: &Program,
    function: &Function,
    target: usize,
    env: Option<&Known>,
) -> Option<Ty> {
    let (_, ty) = function.made.iter().find(|(var, _)| *var == target)?;
    Some(ready(program, function, *ty, env))
}

/// The class whose `T` the code uses.
fn text_class(function: &Function) -> Option<ClassId> {
    function.wraps.or(function.class)
}

/// The call that an environment is needed for.
pub struct Call<'a> {
    pub func: &'a Function,
    /// `self` and the arguments.
    pub args: &'a [Value],
    /// The variable of the result in the code that calls.
    pub target: usize,
    /// `None` if a service call calls it.
    pub caller: Option<&'a Function>,
    pub caller_env: Option<&'a Rc<Known>>,
}

impl Call<'_> {
    /// What the code that calls says about types. For a service call it is ready: the service call
    /// will call a function of the program later.
    pub fn given(&self, program: &Program) -> Option<Rc<Known>> {
        let Some(caller) = self.caller else {
            return self.caller_env.cloned();
        };
        let (_, given) = caller.given.iter().find(|(var, _)| *var == self.target)?;
        if self.caller_env.is_none() && !caller.is_dynamic {
            return Some(given.clone());
        }
        let env = self.caller_env.map(|env| &**env);
        let of = given.of.map(|class| {
            let ty = ready(program, caller, type_of(program, class), env);
            ty.class().unwrap_or(class)
        });
        // A dynamic file knows only what values remember.
        let forall = given.forall.as_ref().filter(|_| !caller.is_dynamic);
        let forall = forall.map(|(params, args)| {
            let args = args.iter().map(|ty| resolve(program, *ty, env));
            (params.clone(), args.collect())
        });
        let class = None;
        Some(Rc::new(Known { of, class, forall }))
    }

    /// What stands for the parameters of the function and of its class. `None` if there are none.
    pub fn env(&self, program: &Program) -> Option<Rc<Known>> {
        let class = text_class(self.func).filter(|class| {
            let class = program.classes.get(*class);
            class.is_some_and(|class| !class.params.is_empty())
        });
        let forall = &self.func.forall;
        if class.is_none() && forall.is_empty() {
            return None;
        }
        let given = self.given(program);
        let is_same = |known: &&Rc<Known>| {
            let params = known.forall.as_ref().map(|(params, _)| params);
            params.is_some_and(|params| Rc::ptr_eq(params, forall))
        };
        if class.is_none()
            && let Some(given) = given.as_ref().filter(is_same)
        {
            return Some(given.clone());
        }
        let mut env = Known::default();
        if let Some(class) = class {
            let params = program.classes[class].params.clone();
            let of = given.as_ref().and_then(|given| given.of);
            let ty = self.class_type(program, class, of);
            let args = ty.and_then(|ty| program.types.args(ty));
            let args = args.unwrap_or_else(|| params.iter().map(|_| Ty::Dynamic).collect());
            env.class = Some((params, args));
        }
        if !forall.is_empty() {
            // A child can have its own names in `forall`.
            let given = given.and_then(|given| Some(given.forall.as_ref()?.1.clone()));
            let args = given.filter(|args| args.len() == forall.len());
            let args = args.unwrap_or_else(|| self.infer(program, &env));
            env.forall = Some((forall.clone(), args));
        }
        Some(Rc::new(env))
    }

    /// The class of the function together with its types.
    fn class_type(&self, program: &Program, class: ClassId, of: Option<ClassId>) -> Option<Ty> {
        let as_class = |id: ClassId| {
            let id = program.classes.as_ancestor(id, class)?;
            Some(type_of(program, id))
        };
        if let Some(ty) = of.and_then(as_class) {
            return Some(ty);
        }
        let has_self = self
            .func
            .vars
            .first()
            .is_some_and(|var| var.name.as_deref() == Some("self"));
        if has_self && let Some(object) = self.args.first().and_then(|value| value.object()) {
            return as_class(object.ty.class()?);
        }
        // One method of the class itself calls another one.
        let ty = as_class(text_class(self.caller?)?)?;
        Some(resolve(program, ty, self.caller_env.map(|env| &**env)))
    }

    /// A call from a dynamic file: `T` is what lies in the collections among the arguments.
    fn infer(&self, program: &Program, known: &Known) -> Rc<[Ty]> {
        let forall = &self.func.forall;
        let mut found = vec![None; forall.len()];
        let params = &self.func.vars[..self.func.params];
        // The type given as an argument is exactly `T`.
        for (param, value) in params.iter().zip(self.args) {
            if let (Ty::Type(id), Value::Type(ty)) = (param.ty, value) {
                compare(
                    &program.types,
                    forall,
                    &mut found,
                    program.types.item(id),
                    *ty,
                );
            }
        }
        for (param, value) in params.iter().zip(self.args) {
            let ty = known.replace(&program.types, param.ty);
            learn(program, forall, &mut found, ty, value);
        }
        found
            .into_iter()
            .map(|ty| ty.unwrap_or(Ty::Dynamic))
            .collect()
    }
}

/// `want` is the type of a place that gets `value`.
fn learn(program: &Program, forall: &[ParamId], found: &mut [Option<Ty>], want: Ty, value: &Value) {
    let types = &program.types;
    match (want, value.inner()) {
        (_, Value::Nil) => {}
        (Ty::Optional(id), value) => learn(program, forall, found, types.item(id), value),
        (Ty::Tuple(id), Value::Tuple(tuple)) => {
            for (want, value) in types.parts(id).iter().zip(&tuple.parts) {
                learn(program, forall, found, *want, value);
            }
        }
        (want, value) => {
            let Some(got) = remembered(program, value) else {
                return;
            };
            let got = match (want.class(), got.class()) {
                (Some(want), Some(got)) => {
                    let got = program.classes.as_ancestor(got, want);
                    got.map(|got| type_of(program, got))
                }
                _ => Some(got),
            };
            if let Some(got) = got {
                compare(types, forall, found, want, got);
            }
        }
    }
}

/// Puts what stands in `got` instead of `T` in `want` into `found`. The first one wins: the
/// arguments are checked later.
fn compare(types: &Types, forall: &[ParamId], found: &mut [Option<Ty>], want: Ty, got: Ty) {
    let mut all = |want: &[Ty], got: &[Ty]| {
        for (want, got) in want.iter().zip(got) {
            compare(types, forall, found, *want, *got);
        }
    };
    match (want, got) {
        (Ty::Param(id), got) => {
            if let Some(place) = forall.iter().position(|param| *param == id) {
                found[place].get_or_insert(got);
            }
        }
        (Ty::Array(a), Ty::Array(b))
        | (Ty::Set(a), Ty::Set(b))
        | (Ty::Optional(a), Ty::Optional(b)) => {
            all(&[types.item(a)], &[types.item(b)]);
        }
        (Ty::Hash(a), Ty::Hash(b)) => {
            let ((a, x), (b, y)) = (types.pair(a), types.pair(b));
            all(&[a, x], &[b, y]);
        }
        (Ty::Tuple(a), Ty::Tuple(b)) => all(&types.parts(a), &types.parts(b)),
        (Ty::Function(a), Ty::Function(b)) => {
            let (a, b) = (types.function_type(a), types.function_type(b));
            all(&a.params, &b.params);
            all(&[a.result], &[b.result]);
        }
        _ if types.base_type(want) == types.base_type(got) => {
            if let (Some(a), Some(b)) = (types.args(want), types.args(got)) {
                all(&a, &b);
            }
        }
        _ => {}
    }
}

/// The type that a collection or an object remembers.
pub fn remembered(program: &Program, value: &Value) -> Option<Ty> {
    let types = &program.types;
    let marked = |mark: Ty, dynamic: fn(&Types) -> Ty| match mark {
        Ty::Never => dynamic(types),
        mark => mark,
    };
    Some(match value.inner() {
        Value::Array(array) => marked(array.ty.get(), |types| types.array(Ty::Dynamic)),
        Value::Hash(table) => marked(table.ty.get(), |types| types.hash(Ty::Dynamic, Ty::Dynamic)),
        Value::Set(table) => marked(table.ty.get(), |types| types.set(Ty::Dynamic)),
        Value::Object(object) | Value::Struct(object) => object.ty,
        Value::Error(error) => error.object.ty,
        Value::Variant(variant) => match variant.ty {
            Ty::Never => without_params(types, Ty::Enum(variant.of)),
            ty => ty,
        },
        _ => return None,
    })
}

/// The type of objects of this class. The number can be of `Stack(Int)`.
fn type_of(program: &Program, class: ClassId) -> Ty {
    Ty::of_class(program.classes[class].kind, class)
}

/// The type of a new object if the code says nothing about types in parentheses.
pub fn usual(program: &Program, class: ClassId) -> Ty {
    let Class { params, kind, .. } = &program.classes[class];
    let ty = Ty::of_class(*kind, class);
    if params.is_empty() {
        ty
    } else {
        without_params(&program.types, ty)
    }
}

/// The type of the object or the variant that the code of `function` makes: `usual` is its type
/// without a word about types in parentheses.
pub fn of_new(
    program: &Program,
    function: &Function,
    target: usize,
    class: ClassId,
    env: Option<&Known>,
) -> Ty {
    if program.classes[class].params.is_empty() {
        return type_of(program, class);
    }
    made(program, function, target, env).unwrap_or_else(|| usual(program, class))
}

/// Marks a collection that has just been made for a place with this type.
#[inline(never)]
pub fn mark(program: &Program, ty: Ty, value: &Value, env: Option<&Known>) {
    let (place, ty) = match (value, ty) {
        (value, Ty::Optional(id)) => return mark(program, program.types.item(id), value, env),
        (Value::Array(array), Ty::Array(_)) => (&array.ty, ty),
        (Value::Hash(table), Ty::Hash(_)) | (Value::Set(table), Ty::Set(_)) => (&table.ty, ty),
        _ => return,
    };
    if place.get() == Ty::Never {
        let ty = resolve(program, ty, env);
        if dzyga_ir::is_complete(&program.types, ty) {
            place.set(ty);
        }
    }
}

/// Dynamic code has made a collection from another one: a part of it has the same type.
#[inline(never)]
pub fn mark_part(program: &Program, kind: &InstrKind, vars: &[Value], value: &Value) {
    let Value::Array(array) = value else {
        return;
    };
    let from = match kind {
        InstrKind::Method {
            receiver,
            name,
            args,
            ..
        } => match (vars[*receiver].inner(), by_name::real(name, args, vars)) {
            (
                from @ (Value::Array(_) | Value::Set(_)),
                "select" | "reject" | "sort" | "sort_by" | "to_a" | "first",
            ) => match inside(program, from) {
                Some((item, _)) => program.types.array(item),
                None => return,
            },
            (Value::Hash(table), "keys" | "values") => match table.ty.get() {
                Ty::Hash(id) => {
                    let (key, value) = program.types.pair(id);
                    let is_keys = by_name::real(name, args, vars) == "keys";
                    program.types.array(if is_keys { key } else { value })
                }
                _ => return,
            },
            _ => return,
        },
        InstrKind::Index { target, args, .. } => match (vars[*target].inner(), &args[..]) {
            (Value::Array(from), [part]) if matches!(vars[*part].inner(), Value::Range(_)) => {
                from.ty.get()
            }
            _ => return,
        },
        InstrKind::Rest { value, .. } => match vars[*value].inner() {
            Value::Array(from) => from.ty.get(),
            _ => return,
        },
        _ => return,
    };
    if array.ty.get() == Ty::Never {
        array.ty.set(from);
    }
}

/// What can lie in this collection: the key and the value of a `Hash`, or the element. `None` if
/// anything can.
pub fn inside(program: &Program, value: &Value) -> Option<(Ty, Ty)> {
    let item = |id: TypeId| (program.types.item(id), Ty::Dynamic);
    Some(match value.inner() {
        Value::Array(array) => match array.ty.get() {
            Ty::Array(id) => item(id),
            _ => return None,
        },
        Value::Hash(table) | Value::Set(table) => match table.ty.get() {
            Ty::Hash(id) => program.types.pair(id),
            Ty::Set(id) => item(id),
            _ => return None,
        },
        _ => return None,
    })
}

/// Whether the object can be where `want` is.
pub fn is_kind_of(program: &Program, want: Ty, object: &Object) -> bool {
    match want.class() {
        Some(id) if program.types.args(want).is_none() => program.inherits(object.class, id),
        _ => dzyga_ir::accepts(&program.classes, &program.types, want, object.ty),
    }
}

/// Whether the collection remembers this type.
pub fn is_same(program: &Program, want: Ty, value: &Value) -> bool {
    remembered(program, value).is_some_and(|got| same(&program.types, want, got))
}
