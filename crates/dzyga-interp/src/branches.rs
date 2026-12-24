//! Проверки веток `in`. `nil` подходит только `in nil`, остальные ветки его пропускают.

use dzyga_ir::{BinaryOp, ClassId, Program};

use crate::equal::equal;
use crate::ops::Outcome;
use crate::run::Called;
use crate::value::Value;

/// Равно ли значение литералу по правилам `==`.
pub fn is_literal(program: &Program, value: &Value, literal: &Value) -> Outcome {
    let same = match (value, literal) {
        (Value::Nil, Value::Nil) => true,
        (Value::Nil, _) | (_, Value::Nil) => false,
        (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_))
        | (Value::Str(_), Value::Str(_))
        | (Value::Bool(_), Value::Bool(_)) => {
            return match equal(program, BinaryOp::Eq, value, literal)? {
                Called::Value(same) => Ok(same),
                Called::Frame(_) => unreachable!("свой `==` есть только у объекта"),
            };
        }
        _ => return Err(wrong_type(&format!("`{}`", literal.type_name()), value)),
    };
    Ok(Value::Bool(same))
}

/// Подходит ли значение диапазону из ветки.
pub fn in_range(value: &Value, range: &Value) -> Outcome {
    let Value::Range(range) = range else {
        unreachable!("в ветке написан диапазон");
    };
    match value {
        Value::Nil | Value::Int(_) | Value::Float(_) => range.include(value),
        _ => Err(wrong_type(&format!("число из `{range}`"), value)),
    }
}

/// `count` это сколько данных написано в ветке.
pub fn is_variant(program: &Program, value: &Value, name: &str, count: usize) -> Outcome {
    Ok(Value::Bool(match value {
        Value::Nil => false,
        Value::Variant(variant) => {
            program.enums[variant.of].matched(name, count)? == variant.variant
        }
        Value::Symbol(symbol) if **symbol != *name => false,
        Value::Symbol(_) if count > 0 => {
            return Err(format!(
                "`:{name}` здесь обычный символ, данных у него нет, а в ветке их {count}"
            ));
        }
        Value::Symbol(_) => true,
        _ => return Err(wrong_type(&format!("вариант `:{name}`"), value)),
    }))
}

pub fn is_class(program: &Program, value: &Value, class: ClassId) -> Outcome {
    let need = &program.classes[class];
    Ok(Value::Bool(match value {
        Value::Nil => false,
        Value::Struct(object) if object.class == class => true,
        Value::Object(object) if program.related(object.class, class) => {
            program.inherits(object.class, class)
        }
        _ => return Err(wrong_type(&format!("`{}`", need.name), value)),
    }))
}

fn wrong_type(need: &str, value: &Value) -> String {
    format!("ветка `in` ждёт {need}, а здесь `{}`", value.type_name())
}

/// Текст `panic`, когда ветки кончились. `def` это имя функции с ветками.
pub fn no_branch(program: &Program, def: Option<&str>, values: &[Value]) -> String {
    let values: Vec<String> = values.iter().map(|value| value.shown(program)).collect();
    let owner = def.map_or("`case`".into(), |name| format!("`{name}`"));
    format!(
        "в {owner} ни одна ветка `in` не подошла: {}",
        values.join(", ")
    )
}
