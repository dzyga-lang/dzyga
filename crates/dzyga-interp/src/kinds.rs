//! A check for our own tests: a value has the type the compiler knows for its variable. A ready
//! program does not have it.

use std::convert::Infallible;

use dzyga_ir::{FuncId, Known, Program, Ty, VarId, is_complete, type_name};

use crate::boundary;
use crate::tags;
use crate::value::Value;

/// How deep we look into collections: every instruction does this.
const DEPTH: usize = 3;

/// Stops the test if a value of another kind gets into the variable.
pub fn check(program: &Program, func: FuncId, env: Option<&Known>, var: VarId, value: &Value) {
    // In a program with dynamic files only the kinds of values are checked, and only in the others.
    let depth = if program.is_checked {
        DEPTH
    } else if program.has_boundary && !program.functions[func].is_dynamic {
        1
    } else {
        return;
    };
    let var_of = &program.functions[func].vars[var];
    let ty = tags::resolve(program, var_of.ty, env);
    // `x?.name` reads `x` first, and the type says what is there after the check for `nil`.
    if matches!(value.inner(), Value::Nil) && var_of.name.is_none() {
        return;
    }
    if !fits(program, ty, value, depth) {
        let function = &program.functions[func];
        let ty = type_name(&program.classes, &program.enums, &program.types, ty);
        panic!(
            "a value of another type: variable {var} of `{}` has type `{ty}`, but there is \
             {value:?}",
            function.name
        );
    }
}

fn fits(program: &Program, ty: Ty, value: &Value, depth: usize) -> bool {
    if depth == 0 {
        return true;
    }
    let types = &program.types;
    let inside = |ty, value: &Value| fits(program, ty, value, depth - 1);
    match (ty, value) {
        (ty, Value::Place(_)) => fits(program, ty, value.inner(), depth),
        // A write to a field gives the value here, but nobody reads it.
        (Ty::Never | Ty::Unknown | Ty::Dynamic | Ty::Nil | Ty::Param(_), _)
        | (_, Value::Cell(_)) => true,
        // A type of a lambda does not say yet whether there can be `nil`.
        (Ty::Optional(_) | Ty::Function(_), Value::Nil) => true,
        (Ty::Optional(id), value) => fits(program, types.item(id), value, depth),
        (Ty::Bool, Value::Bool(_))
        | (Ty::Int, Value::Int(_))
        | (Ty::Float, Value::Float(_))
        | (Ty::Symbol, Value::Symbol(_))
        | (Ty::Text, Value::Str(_))
        | (Ty::Range, Value::Range(_))
        | (Ty::Function(_), Value::Lambda(_))
        | (Ty::Future(_), Value::Future(_))
        | (Ty::Type(_), Value::Type(_))
        | (Ty::Class(_), Value::Post(_))
        | (Ty::Error(None), Value::Error(_)) => true,
        (Ty::Enum(id), Value::Variant(variant)) => {
            let known = &program.enums[id].variants[variant.variant].types;
            let mut data = known.iter().zip(&variant.data);
            fits_mark(program, ty, value) && data.all(|(ty, value)| inside(*ty, value))
        }
        (Ty::Struct(_), Value::Struct(_)) | (Ty::Class(_), Value::Object(_)) => {
            fits_mark(program, ty, value)
        }
        (Ty::Mixin(_), value) => boundary::misfit(program, ty, value).is_none(),
        (Ty::Error(Some(id)), Value::Error(error)) => program.inherits(error.object.class, id),
        (Ty::Array(_), Value::Array(_))
        | (Ty::Hash(_), Value::Hash(_))
        | (Ty::Set(_), Value::Set(_))
            if is_complete(types, ty) && !tags::is_same(program, ty, value) =>
        {
            false
        }
        (Ty::Array(id), Value::Array(array)) => {
            // The first and the last one: going over all of them would be too slow.
            let Ok(items) = array.items.try_borrow() else {
                return true;
            };
            let mut edges = items.first().into_iter().chain(items.last());
            edges.all(|item| inside(types.item(id), item))
        }
        (Ty::Tuple(id), Value::Tuple(tuple)) => {
            let known = types.parts(id);
            let mut parts = known.iter().zip(&tuple.parts);
            known.len() == tuple.parts.len() && parts.all(|(ty, value)| inside(*ty, value))
        }
        (Ty::Hash(id), Value::Hash(table)) => {
            let (key, value) = types.pair(id);
            all(table, |a, b| inside(key, a) && inside(value, b))
        }
        (Ty::Set(id), Value::Set(table)) => all(table, |item, _| inside(types.item(id), item)),
        _ => false,
    }
}

/// The same check that values from a dynamic file go through.
fn fits_mark(program: &Program, ty: Ty, value: &Value) -> bool {
    boundary::misfit(program, ty, value).is_none()
}

/// Goes over a table that is not too big.
fn all(table: &crate::table::Table, fits: impl Fn(&Value, &Value) -> bool) -> bool {
    if table.size() > 20 {
        return true;
    }
    let mut all = true;
    let Ok(()) = table.each(|key, value| {
        all = all && fits(key, value);
        Ok::<(), Infallible>(())
    });
    all
}
