//! Checks of `in` branches. `nil` matches only `in nil`, the other branches skip it.

use dzyga_runtime::error_kind::ErrorKind;
use dzyga_syntax::ast::ClassKind;

use dzyga_ir::{BinaryOp, Class, ClassId, Program};

use crate::equal::equal;
use crate::extensions;
use crate::fault::Fault;
use crate::ops::Outcome;
use crate::run::Called;
use crate::value::Value;

/// Whether the value equals the literal by the rules of `==`.
pub fn is_literal(program: &Program, value: &Value, literal: &Value) -> Outcome {
    let same = match (value, literal) {
        (Value::Nil, Value::Nil) => true,
        (Value::Nil, _) | (_, Value::Nil) => false,
        (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_))
        | (Value::Str(_), Value::Str(_))
        | (Value::Bool(_), Value::Bool(_)) => {
            return match equal(program, BinaryOp::Eq, value, literal)? {
                Called::Value(same) => Ok(same),
                Called::Frame(_) => unreachable!("only an object has its own `==`"),
            };
        }
        _ => return Err(wrong_type(&format!("`{}`", literal.type_name()), value)),
    };
    Ok(Value::Bool(same))
}

/// Whether the value fits the range from the branch.
pub fn in_range(value: &Value, range: &Value) -> Outcome {
    let Value::Range(range) = range else {
        unreachable!("the branch has a range");
    };
    match value {
        Value::Nil | Value::Int(_) | Value::Float(_) => range.include(value),
        _ => Err(wrong_type(&format!("a number from `{range}`"), value)),
    }
}

/// `count` is how much data is written in the branch.
pub fn is_variant(program: &Program, value: &Value, name: &str, count: usize) -> Outcome {
    Ok(Value::Bool(match value {
        Value::Nil => false,
        Value::Variant(variant) => {
            program.enums[variant.of]
                .matched(name, count)
                .map_err(Fault::of(ErrorKind::Type))?
                == variant.variant
        }
        Value::Symbol(symbol) if **symbol != *name => false,
        Value::Symbol(_) if count > 0 => {
            return Err(Fault::new(
                ErrorKind::Type,
                format!(
                    "`:{name}` is a plain symbol here, it has no data, but the branch has data: {count}"
                ),
            ));
        }
        Value::Symbol(_) => true,
        _ => return Err(wrong_type(&format!("variant `:{name}`"), value)),
    }))
}

pub fn is_class(program: &Program, value: &Value, class: ClassId) -> Outcome {
    let need = &program.classes[class];
    Ok(Value::Bool(match value {
        Value::Nil => false,
        Value::Struct(object) | Value::Object(object)
            if program.related(object.class, class) || need.kind == ClassKind::Mixin =>
        {
            program.inherits(object.class, class)
        }
        Value::Int(_) | Value::Float(_) | Value::Str(_) if need.is_comparable() => true,
        Value::Array(_) | Value::Set(_) | Value::Range(_) if need.is_enumerable() => true,
        _ if extensions::has_mixin(program, value, class) => true,
        _ if need.kind == ClassKind::Mixin => false,
        // A value of type `Comparable` can be a number too.
        Value::Int(_) | Value::Float(_) | Value::Str(_)
            if has_mixin(program, class, Class::is_comparable) =>
        {
            false
        }
        Value::Array(_) | Value::Set(_) | Value::Range(_)
            if has_mixin(program, class, Class::is_enumerable) =>
        {
            false
        }
        // The value can have a mixin of this class from an `extend`.
        _ if program.classes.iter().enumerate().any(|(id, about)| {
            about.kind == ClassKind::Mixin
                && program.inherits(class, id)
                && extensions::has_mixin(program, value, id)
        }) =>
        {
            false
        }
        _ => return Err(wrong_type(&format!("`{}`", need.name), value)),
    }))
}

/// Whether the class has the mixin that built-in values have too.
fn has_mixin(program: &Program, class: ClassId, is_it: fn(&Class) -> bool) -> bool {
    let mut classes = program.classes.iter().enumerate();
    classes.any(|(id, about)| is_it(about) && program.inherits(class, id))
}

fn wrong_type(need: &str, value: &Value) -> Fault {
    Fault::new(
        ErrorKind::Type,
        format!(
            "the `in` branch expects {need}, found `{}`",
            value.type_name()
        ),
    )
}

/// The error when no branches are left. `def` is the name of the function with branches.
pub fn no_branch(program: &Program, def: Option<&str>, values: &[Value]) -> Fault {
    let values: Vec<String> = values.iter().map(|value| value.shown(program)).collect();
    let owner = def.map_or("`case`".into(), |name| format!("`{name}`"));
    let text = format!("no `in` branch matched in {owner}: {}", values.join(", "));
    Fault::new(ErrorKind::Match, text)
}
