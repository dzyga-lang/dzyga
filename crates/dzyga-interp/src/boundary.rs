//! Checks of values that come from a dynamic file to an ordinary one. A collection remembers its
//! type, and only this type is checked: the price must not depend on the size.

use dzyga_ir::{ClassId, EnumId, FieldId, FuncId, Known, Program, Ty, accepts, type_name};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_syntax::plain_names;

use crate::extensions;
use crate::fault::Fault;
use crate::lent;
use crate::ops::Outcome;
use crate::table::Kind;
use crate::tags;
use crate::value::{Lambda, Object, Raised, Value};

/// "expected Int, got String "a"" if the value has another type.
pub fn misfit(program: &Program, want: Ty, value: &Value) -> Option<String> {
    (!fits(program, want, value)).then(|| {
        let advice = advice(program, want, value);
        let want = name(program, want);
        format!("expected {want}, got {}{advice}", describe(program, value))
    })
}

fn name(program: &Program, ty: Ty) -> String {
    type_name(&program.classes, &program.enums, &program.types, ty)
}

/// How to get the wanted type if there is only `Dynamic` inside the value.
fn advice(program: &Program, want: Ty, value: &Value) -> String {
    let types = &program.types;
    let want = match want {
        Ty::Optional(id) => types.item(id),
        want => want,
    };
    let Some(got) = tags::remembered(program, value) else {
        return String::new();
    };
    if types.walk(got, &mut |ty| ty != Ty::Dynamic) {
        return String::new();
    }
    match (want, got) {
        (Ty::Array(_), Ty::Array(_)) | (Ty::Hash(_), Ty::Hash(_)) | (Ty::Set(_), Ty::Set(_)) => {
            format!(". Convert it: `.to({})`", name(program, want))
        }
        _ if types.base_type(want) == types.base_type(got) => {
            let how = match value.inner() {
                Value::Variant(variant) => {
                    &program.enums[variant.of].variants[variant.variant].name
                }
                _ => "new",
            };
            format!(". Create it as `{}.{how}`", name(program, want))
        }
        _ => String::new(),
    }
}

/// `x.as(T)`, and with `copy` it is `x.to(T)`.
pub fn cast(program: &Program, want: Ty, value: &Value, copy: bool) -> Outcome {
    if copy {
        return convert(program, want, value).map_err(|misfit| {
            let place = misfit
                .place
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join(", ");
            let colon = if place.is_empty() { "" } else { ": " };
            let text = format!("{place}{colon}{}", misfit.reason);
            Fault::new(misfit.kind, text)
        });
    }
    match misfit(program, want, value) {
        None => Ok(value.clone()),
        Some(reason) => Err(Fault::new(ErrorKind::Type, reason)),
    }
}

/// Why `.to` has failed.
struct Misfit {
    /// Where the element is, from the inside out.
    place: Vec<String>,
    kind: ErrorKind,
    reason: String,
}

impl Misfit {
    fn inside(mut self, place: String) -> Self {
        self.place.push(place);
        self
    }
}

/// A copy where everything has the type from `want`. The type ends somewhere, so an array inside
/// itself does not go on forever.
fn convert(program: &Program, want: Ty, value: &Value) -> Result<Value, Misfit> {
    let types = &program.types;
    let convert = |want, value: &Value| convert(program, want, value);
    let fail = |reason| Misfit {
        place: Vec::new(),
        kind: ErrorKind::Type,
        reason,
    };
    match (want, value.inner()) {
        (Ty::Optional(_), Value::Nil) => Ok(Value::Nil),
        (Ty::Optional(id), value) => convert(types.item(id), value),
        (Ty::Array(id), Value::Array(array)) => {
            let item = types.item(id);
            let items = array.items.borrow();
            let items = items.iter().enumerate().map(|(i, value)| {
                let value = convert(item, value);
                value.map_err(|misfit| misfit.inside(format!("element {i}")))
            });
            let array = Value::array(items.collect::<Result<_, _>>()?);
            tags::mark(program, want, &array, None);
            Ok(array)
        }
        (Ty::Hash(id), Value::Hash(table)) => {
            let (key_type, value_type) = types.pair(id);
            let table = table.converted(want, |key, value| {
                let place = |misfit: Misfit| misfit.inside(format!("key {}", key.shown(program)));
                if let Some(reason) = misfit(program, key_type, key) {
                    return Err(place(fail(reason)));
                }
                convert(value_type, value).map_err(place)
            });
            Ok(table?.value())
        }
        (Ty::Set(id), Value::Set(table)) => {
            let mut index = 0;
            let table = table.converted(want, |item, _| {
                if let Some(reason) = misfit(program, types.item(id), item) {
                    return Err(fail(reason).inside(format!("element {index}")));
                }
                index += 1;
                Ok(Value::Nil)
            });
            Ok(table?.value())
        }
        (Ty::Tuple(id), Value::Tuple(tuple)) if types.parts(id).len() == tuple.parts.len() => {
            let parts = types.parts(id);
            let parts = parts.iter().zip(&tuple.parts).enumerate();
            let parts = parts.map(|(i, (want, value))| {
                let value = convert(*want, value);
                value.map_err(|misfit| misfit.inside(format!("part {i}")))
            });
            Ok(Value::tuple(parts.collect::<Result<_, _>>()?))
        }
        (_, value) => match misfit(program, want, value) {
            // A struct in two places is two structs.
            None => value.copy().map_err(|fault| Misfit {
                kind: ErrorKind::Recursion,
                ..fail(fault.to_string())
            }),
            Some(reason) => Err(fail(reason)),
        },
    }
}

fn collection_name(program: &Program, target: &Value) -> String {
    let ty = tags::remembered(program, target).unwrap_or_default();
    let name = name(program, ty);
    match target.inner() {
        Value::Hash(table) if table.kind == Kind::Table => name.replacen("Hash", "Table", 1),
        _ => name,
    }
}

/// Dynamic code writes by this key.
pub fn check_key(program: &Program, target: &Value, key: &Value) -> Result<(), Fault> {
    let Some((want, _)) = tags::inside(program, target) else {
        return Ok(());
    };
    match misfit(program, want, key) {
        None => Ok(()),
        Some(reason) => {
            let name = collection_name(program, target);
            Err(Fault::new(
                ErrorKind::Type,
                format!("a key of `{name}`: {reason}"),
            ))
        }
    }
}

/// Dynamic code puts `value` into a collection: `key` is present for `[]=`.
pub fn check_write(
    program: &Program,
    target: &Value,
    key: Option<&Value>,
    value: &Value,
) -> Result<(), Fault> {
    let Some((first, second)) = tags::inside(program, target) else {
        return Ok(());
    };
    let of = || collection_name(program, target);
    if let (Value::Hash(_), Some(key)) = (target.inner(), key) {
        check_key(program, target, key)?;
        return match misfit(program, second, value) {
            None => Ok(()),
            Some(reason) => Err(Fault::new(
                ErrorKind::Type,
                format!("a value of `{}`: {reason}", of()),
            )),
        };
    }
    match misfit(program, first, value) {
        None => Ok(()),
        Some(reason) => Err(Fault::new(
            ErrorKind::Type,
            format!("an element of `{}`: {reason}", of()),
        )),
    }
}

pub fn fits(program: &Program, want: Ty, value: &Value) -> bool {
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
        | (Ty::Error(None), Value::Error(_)) => true,
        (Ty::Array(_), Value::Array(_))
        | (Ty::Hash(_), Value::Hash(_))
        | (Ty::Set(_), Value::Set(_)) => tags::is_same(program, want, value),
        // A symbol has become this variant, there is nothing in it.
        (Ty::Enum(id), Value::Variant(variant)) if variant.ty == Ty::Never => {
            types.base(id) == variant.of
        }
        (Ty::Enum(_), Value::Variant(_)) => tags::is_same(program, want, value),
        (Ty::Struct(_), Value::Struct(_)) => tags::is_same(program, want, value),
        (Ty::Class(_), Value::Object(object))
        | (Ty::Mixin(_), Value::Object(object) | Value::Struct(object)) => {
            tags::is_kind_of(program, want, object)
        }
        (Ty::Mixin(id), Value::Int(_) | Value::Float(_) | Value::Str(_))
            if program.classes[id].is_comparable() =>
        {
            true
        }
        (Ty::Mixin(id), Value::Array(_) | Value::Set(_) | Value::Range(_))
            if program.classes[id].is_enumerable() =>
        {
            true
        }
        (Ty::Mixin(id), _) => extensions::has_mixin(program, value, id),
        (Ty::Error(Some(id)), Value::Error(error)) => program.inherits(error.object.class, id),
        (Ty::Tuple(id), Value::Tuple(tuple)) => {
            let known = types.parts(id);
            let mut parts = known.iter().zip(&tuple.parts);
            known.len() == tuple.parts.len() && parts.all(|(ty, value)| fits(program, *ty, value))
        }
        // `await` checks the answer itself.
        (Ty::Future(_), Value::Future(_)) => true,
        // `T` was found by this type.
        (Ty::Type(_), Value::Type(_)) => true,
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
        Some(got) if has_no_params => {
            let got = tags::resolve(program, got, lambda.env.as_deref());
            accepts(&program.classes, types, want, got)
        }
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
                Some(ty) => name(program, tags::resolve(program, ty, lambda.env.as_deref())),
                None => format!("a lambda, its parameters: {}", function.params),
            }
        }
        Value::Tuple(tuple) => {
            let parts = tuple.parts.iter().map(|part| describe(program, part));
            format!("({})", parts.collect::<Vec<_>>().join(", "))
        }
        value => match tags::remembered(program, value) {
            Some(ty) => name(program, ty),
            None => value.type_name().into(),
        },
    }
}

/// Arguments of an ordinary function that dynamic code calls. The first variables are cells of a
/// lambda, then parameters go.
pub fn check_args(
    program: &Program,
    func: FuncId,
    vars: &[Value],
    env: Option<&Known>,
) -> Result<(), Fault> {
    let function = &program.functions[func];
    let params = function.cells..function.cells + function.params;
    for (id, value) in params.clone().zip(&vars[params]) {
        let var = &function.vars[id];
        let reason = match (tags::resolve(program, var.ty, env), value.inner()) {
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
            return Err(Fault::new(
                ErrorKind::Type,
                format!("argument `{name}` of {}: {reason}", title(program, func)),
            ));
        }
    }
    lent::check(program, func, vars)
}

/// How to call the function in the text of `panic`.
pub fn title(program: &Program, func: FuncId) -> String {
    let function = &program.functions[func];
    if function.outer.is_some() {
        "the block".into()
    } else if function.name.starts_with("<lambda") {
        "the lambda".into()
    } else {
        format!("`{}`", plain_names(&function.name))
    }
}

/// Dynamic code writes this value to a field from an ordinary file.
pub fn check_field(
    program: &Program,
    object: &Object,
    field: FieldId,
    value: &Value,
) -> Result<(), Fault> {
    // Here the types of the fields are ready: `Int` and not `T`.
    let class = &program.classes[object.ty.class().unwrap_or(object.class)];
    let field = &class.fields[field];
    if field.is_dynamic {
        return Ok(());
    }
    match misfit(program, field.ty, value) {
        None => Ok(()),
        Some(reason) if field.is_let => Err(Fault::new(
            ErrorKind::Type,
            format!("`let {}`: {reason}", field.name),
        )),
        Some(reason) => Err(Fault::new(
            ErrorKind::Type,
            format!("field `{}` of {}: {reason}", field.name, class.title()),
        )),
    }
}

/// Dynamic code creates a variant of an `enum` from an ordinary file.
pub fn check_data(
    program: &Program,
    (of, ty): (EnumId, Ty),
    variant: usize,
    data: &[Value],
) -> Result<(), Fault> {
    let about = match ty {
        Ty::Enum(id) => &program.enums[id],
        _ => &program.enums[of],
    };
    if about.is_dynamic {
        return Ok(());
    }
    let variant = &about.variants[variant];
    for ((ty, name), value) in variant.types.iter().zip(&variant.data).zip(data) {
        if let Some(reason) = misfit(program, *ty, value) {
            let (of, variant) = (&about.name, &variant.name);
            return Err(Fault::new(
                ErrorKind::Type,
                format!("argument `{name}` of `{of}.{variant}`: {reason}"),
            ));
        }
    }
    Ok(())
}

/// The value of a `lazy` field that dynamic code has computed.
pub fn check_lazy(program: &Program, object: &Object, id: usize, value: &Value) -> Option<Fault> {
    check_field(program, object, id, value).err()
}

/// Whether the error is in this list from a type or a signature. `None` is any error.
pub fn is_among(program: &Program, raises: &[Option<ClassId>], error: &Raised) -> bool {
    let is_it = |id: &ClassId| program.inherits(error.object.class, *id);
    raises.iter().any(|id| id.as_ref().is_none_or(is_it))
}
