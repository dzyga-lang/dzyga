//! Checks of values that come from a dynamic file to an ordinary one. What is inside collections
//! is not checked: the price must not depend on the size.

use std::rc::Rc;

use dzyga_ir::{Borrow, Class, ClassId, Field, FuncId, Program, Ty, accepts, type_name};

use crate::ops::Outcome;
use crate::value::{Lambda, Object, Raised, Value};

/// "expected Int, got String "a"" if the value has another type.
pub fn misfit(program: &Program, want: Ty, value: &Value) -> Option<String> {
    (!fits(program, want, value)).then(|| {
        let want = type_name(&program.classes, &program.enums, &program.types, want);
        format!("expected {want}, got {}", describe(program, value))
    })
}

/// `x.as(T)`
pub fn cast(program: &Program, want: Ty, value: &Value) -> Outcome {
    match misfit(program, want, value) {
        None => Ok(value.clone()),
        Some(reason) => Err(reason),
    }
}

fn fits(program: &Program, want: Ty, value: &Value) -> bool {
    let types = &program.types;
    match (want, value.inner()) {
        // What stands for `T` is not known here.
        (Ty::Never | Ty::Unknown | Ty::Dynamic | Ty::Param(_), _) => true,
        (Ty::Nil | Ty::Optional(_), Value::Nil) => true,
        (Ty::Optional(id), value) => fits(program, types.item(id), value),
        (Ty::Bool, Value::Bool(_))
        | (Ty::Int, Value::Int(_))
        | (Ty::Float, Value::Float(_))
        | (Ty::Symbol, Value::Symbol(_))
        | (Ty::Text, Value::Str(_))
        | (Ty::Range, Value::Range(_))
        | (Ty::Array(_), Value::Array(_))
        | (Ty::Hash(_), Value::Hash(_))
        | (Ty::Set(_), Value::Set(_))
        | (Ty::Error(None), Value::Error(_)) => true,
        (Ty::Enum(id), Value::Variant(variant)) => types.base(id) == variant.of,
        (Ty::Struct(id), Value::Struct(object)) => types.base(id) == object.class,
        (Ty::Class(id), Value::Object(object)) => program.inherits(object.class, types.base(id)),
        (Ty::Error(Some(id)), Value::Error(error)) => id == error.object.class,
        (Ty::Tuple(id), Value::Tuple(tuple)) => {
            let known = types.parts(id);
            let mut parts = known.iter().zip(&tuple.parts);
            known.len() == tuple.parts.len() && parts.all(|(ty, value)| fits(program, *ty, value))
        }
        (Ty::Function(_), Value::Lambda(lambda)) => lambda_fits(program, want, lambda),
        _ => false,
    }
}

/// A lambda from an ordinary file has a type. With `T` in the type and for a lambda from a dynamic
/// file only the number of parameters is known.
fn lambda_fits(program: &Program, want: Ty, lambda: &Lambda) -> bool {
    let function = &program.functions[lambda.func];
    let types = &program.types;
    let has_no_params = types.walk(want, &mut |ty| !matches!(ty, Ty::Param(_)));
    match function.lambda {
        Some(got) if has_no_params => accepts(&program.classes, types, want, got),
        _ => {
            let want = types.lambda(want).expect("this is a type of a lambda");
            want.params.len() == function.params
        }
    }
}

/// "String "a"", "nil", "User", "String -> Int"
fn describe(program: &Program, value: &Value) -> String {
    let value = value.inner();
    match value {
        Value::Nil => "nil".into(),
        Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::Symbol(_) | Value::Str(_) => {
            format!("{} {}", value.type_name(), value.shown(program))
        }
        Value::Lambda(lambda) => {
            let function = &program.functions[lambda.func];
            match function.lambda {
                Some(ty) => type_name(&program.classes, &program.enums, &program.types, ty),
                None => format!("a lambda, its parameters: {}", function.params),
            }
        }
        Value::Tuple(tuple) => {
            let parts = tuple.parts.iter().map(|part| describe(program, part));
            format!("({})", parts.collect::<Vec<_>>().join(", "))
        }
        _ => value.type_name().into(),
    }
}

/// Arguments of an ordinary function that dynamic code calls. The first variables are cells of a
/// lambda, then parameters go.
pub fn check_args(program: &Program, func: FuncId, vars: &[Value]) -> Result<(), String> {
    let function = &program.functions[func];
    let params = function.cells..function.cells + function.params;
    for (id, value) in params.clone().zip(&vars[params]) {
        let var = &function.vars[id];
        let reason = match (var.ty, value.inner()) {
            // The array was made for the call, its elements are the arguments.
            (Ty::Array(item), Value::Array(array)) if function.rest == Some(id) => {
                let item = program.types.item(item);
                let items = array.items.borrow();
                items.iter().find_map(|value| misfit(program, item, value))
            }
            (ty, value) => misfit(program, ty, value),
        };
        if let Some(reason) = reason {
            let name = var.name.as_deref().unwrap_or("_");
            return Err(format!(
                "argument `{name}` of {}: {reason}",
                title(program, func)
            ));
        }
    }
    check_borrows(program, func, vars)
}

/// Nobody can use an array that is given to `borrow mut` in another parameter.
fn check_borrows(program: &Program, func: FuncId, vars: &[Value]) -> Result<(), String> {
    let function = &program.functions[func];
    for (i, (first, kind)) in function.borrows.iter().enumerate() {
        for (second, other) in &function.borrows[i + 1..] {
            let (Value::Array(a), Value::Array(b)) = (vars[*first].inner(), vars[*second].inner())
            else {
                continue;
            };
            if Rc::ptr_eq(a, b) && (*kind == Borrow::Mut || *other == Borrow::Mut) {
                let name = |id: usize| function.vars[id].name.as_deref().unwrap_or("_");
                return Err(format!(
                    "`{}` and `{}` of {} are the same array, but one of them is `borrow mut`",
                    name(*first),
                    name(*second),
                    title(program, func)
                ));
            }
        }
    }
    Ok(())
}

/// How to call the function in the text of `panic`.
pub fn title(program: &Program, func: FuncId) -> String {
    let function = &program.functions[func];
    if function.outer.is_some() {
        "the block".into()
    } else if function.name.starts_with("<lambda") {
        "the lambda".into()
    } else {
        format!("`{}`", function.name)
    }
}

/// Dynamic code writes this value to a field from an ordinary file.
pub fn check_field(
    program: &Program,
    class: &Class,
    field: &Field,
    value: &Value,
) -> Result<(), String> {
    if field.is_dynamic {
        return Ok(());
    }
    match misfit(program, field.ty, value) {
        None => Ok(()),
        Some(reason) => Err(format!(
            "field `{}` of {}: {reason}",
            field.name,
            class.title()
        )),
    }
}

/// Dynamic code creates a variant of an `enum` from an ordinary file.
pub fn check_data(
    program: &Program,
    of: usize,
    variant: usize,
    data: &[Value],
) -> Result<(), String> {
    let about = &program.enums[of];
    if about.is_dynamic {
        return Ok(());
    }
    let variant = &about.variants[variant];
    for ((ty, name), value) in variant.types.iter().zip(&variant.data).zip(data) {
        if let Some(reason) = misfit(program, *ty, value) {
            let (of, variant) = (&about.name, &variant.name);
            return Err(format!("argument `{name}` of `{of}.{variant}`: {reason}"));
        }
    }
    Ok(())
}

/// The value of a `lazy` field that dynamic code has computed.
pub fn check_lazy(program: &Program, object: &Object, id: usize, value: &Value) -> Option<String> {
    let class = &program.classes[object.class];
    check_field(program, class, &class.fields[id], value).err()
}

/// Whether the error is in this list from a type or a signature. `None` is any error.
pub fn is_among(raises: &[Option<ClassId>], error: &Raised) -> bool {
    raises.contains(&None) || raises.contains(&Some(error.object.class))
}
