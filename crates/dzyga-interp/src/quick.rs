//! The short way for the instructions that ordinary code has most: reads of numbers, also from
//! arrays and fields, and operators between them. Everything else, errors too, goes the usual way, so texts are written only there.

use dzyga_ir::{BinaryOp, InstrKind};

use crate::value::Value;

/// The result of the instruction, if it is one of these.
#[inline(always)]
pub fn value(kind: &InstrKind, vars: &[Value]) -> Option<Value> {
    match kind {
        InstrKind::Int(value) => Some(Value::Int(*value)),
        InstrKind::Copy(from) | InstrKind::Move(from) => number(&vars[*from]),
        InstrKind::Binary {
            op, left, right, ..
        } => match (&vars[*left], &vars[*right]) {
            (Value::Int(a), Value::Int(b)) => ints(*op, *a, *b),
            (Value::Float(a), Value::Float(b)) => floats(*op, *a, *b),
            _ => None,
        },
        InstrKind::WithInt { op, left, right } => match &vars[*left] {
            Value::Int(left) => ints(*op, *left, *right),
            _ => None,
        },
        InstrKind::Field { object, field, .. } => vars[*object].object()?.plain_value(*field),
        InstrKind::Index { target, args, .. } => match (&vars[*target], &args[..]) {
            (Value::Array(array), [index]) => {
                let Value::Int(index) = vars[*index] else {
                    return None;
                };
                let items = array.items.borrow();
                number(items.get(usize::try_from(index).ok()?)?)
            }
            _ => None,
        },
        _ => None,
    }
}

/// A copy, if nothing has to be counted for it.
#[inline(always)]
pub fn number(value: &Value) -> Option<Value> {
    match value {
        Value::Int(value) => Some(Value::Int(*value)),
        Value::Float(value) => Some(Value::Float(*value)),
        Value::Bool(value) => Some(Value::Bool(*value)),
        _ => None,
    }
}

/// Writes a number or a `Bool`. If there was one before, nothing has to be freed, and this is most
/// of the time.
#[inline(always)]
pub fn put(place: &mut Value, value: Value) {
    let old = std::mem::replace(place, value);
    if matches!(
        old,
        Value::Nil | Value::Bool(_) | Value::Int(_) | Value::Float(_)
    ) {
        std::mem::forget(old);
    }
}

#[inline(always)]
fn ints(op: BinaryOp, a: i64, b: i64) -> Option<Value> {
    let result = match op {
        BinaryOp::Add => a.checked_add(b)?,
        BinaryOp::Sub => a.checked_sub(b)?,
        BinaryOp::Mul => a.checked_mul(b)?,
        // For other signs the result is not the one that the processor gives.
        BinaryOp::Div if a >= 0 && b > 0 => a / b,
        BinaryOp::Rem if a >= 0 && b > 0 => a % b,
        BinaryOp::Eq => return Some(Value::Bool(a == b)),
        BinaryOp::NotEq => return Some(Value::Bool(a != b)),
        BinaryOp::Less => return Some(Value::Bool(a < b)),
        BinaryOp::LessEq => return Some(Value::Bool(a <= b)),
        BinaryOp::Greater => return Some(Value::Bool(a > b)),
        BinaryOp::GreaterEq => return Some(Value::Bool(a >= b)),
        _ => return None,
    };
    Some(Value::Int(result))
}

#[inline(always)]
fn floats(op: BinaryOp, a: f64, b: f64) -> Option<Value> {
    let result = match op {
        BinaryOp::Add => a + b,
        BinaryOp::Sub => a - b,
        BinaryOp::Mul => a * b,
        // Division by zero gives an infinity or `NaN` here.
        BinaryOp::Div => a / b,
        BinaryOp::Less => return Some(Value::Bool(a < b)),
        BinaryOp::LessEq => return Some(Value::Bool(a <= b)),
        BinaryOp::Greater => return Some(Value::Bool(a > b)),
        BinaryOp::GreaterEq => return Some(Value::Bool(a >= b)),
        _ => return None,
    };
    result.is_finite().then_some(Value::Float(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops;

    const OPS: [BinaryOp; 11] = [
        BinaryOp::Add,
        BinaryOp::Sub,
        BinaryOp::Mul,
        BinaryOp::Div,
        BinaryOp::Rem,
        BinaryOp::Less,
        BinaryOp::LessEq,
        BinaryOp::Greater,
        BinaryOp::GreaterEq,
        BinaryOp::Shr,
        BinaryOp::Compare,
    ];

    /// The short way either says nothing or gives the same as the usual one.
    fn check(left: Value, right: Value) {
        for op in OPS {
            let vars = [left.clone(), right.clone()];
            let Some(quick) = value(&InstrKind::binary(op, 0, 1), &vars) else {
                continue;
            };
            let usual = ops::binary(op, &left, &right);
            let usual = usual.unwrap_or_else(|text| panic!("{left:?} {op:?} {right:?}: {text}"));
            assert_eq!(
                format!("{quick:?}"),
                format!("{usual:?}"),
                "{left:?} {op:?} {right:?}"
            );
        }
    }

    #[test]
    fn the_short_way_gives_the_same_numbers() {
        let ints = [0, 1, -1, 2, 7, -7, i64::MAX, i64::MIN];
        let floats = [0.0, -0.0, 1.5, -2.5, f64::MAX, f64::MIN, f64::MIN_POSITIVE];
        for a in ints {
            for b in ints {
                check(Value::Int(a), Value::Int(b));
            }
        }
        for a in floats {
            for b in floats {
                check(Value::Float(a), Value::Float(b));
            }
        }
    }
}
