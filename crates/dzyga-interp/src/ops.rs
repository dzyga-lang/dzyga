//! Операции и методы простых значений. Ошибка это текст для `panic`.

use std::cmp::Ordering;

use dzyga_ir::{BinaryOp, UnaryOp};

use crate::value::Value;

pub type Outcome = Result<Value, String>;

pub fn unary(op: UnaryOp, value: &Value) -> Outcome {
    match (op, value) {
        (UnaryOp::Truth, _) => Ok(Value::Bool(value.truth())),
        (UnaryOp::Not, _) => Ok(Value::Bool(!value.truth())),
        (UnaryOp::Neg, Value::Int(n)) => n
            .checked_neg()
            .map(Value::Int)
            .ok_or_else(|| format!("переполнение `Int`: -({n})")),
        (UnaryOp::Neg, Value::Float(n)) => Ok(Value::Float(-n)),
        (UnaryOp::Neg, _) => Err(format!("`-` не подходит для `{}`", value.type_name())),
    }
}

pub fn binary(op: BinaryOp, left: &Value, right: &Value) -> Outcome {
    match op {
        BinaryOp::Eq => return equal(left, right, op).map(Value::Bool),
        BinaryOp::NotEq => return equal(left, right, op).map(|same| Value::Bool(!same)),
        _ => {}
    }
    match (left, right) {
        (Value::Int(a), Value::Int(b)) => ints(op, *a, *b),
        (Value::Int(a), Value::Float(b)) => floats(op, *a as f64, *b, left, right),
        (Value::Float(a), Value::Int(b)) => floats(op, *a, *b as f64, left, right),
        (Value::Float(a), Value::Float(b)) => floats(op, *a, *b, left, right),
        (Value::Str(_), Value::Str(_)) if op == BinaryOp::Add => {
            Err("`+` не складывает `String` и `String`, пиши `\"#{a}#{b}\"`".into())
        }
        // Порядок байтов UTF-8 совпадает с порядком кодов символов.
        (Value::Str(a), Value::Str(b)) if is_order(op) => {
            Ok(Value::Bool(compare(op, Some(a.cmp(b)))))
        }
        _ => Err(mismatch(op, left, right)),
    }
}

fn is_order(op: BinaryOp) -> bool {
    use BinaryOp::{Greater, GreaterEq, Less, LessEq};
    matches!(op, Less | LessEq | Greater | GreaterEq)
}

fn mismatch(op: BinaryOp, left: &Value, right: &Value) -> String {
    let (left, right) = (left.type_name(), right.type_name());
    format!("`{}` не подходит для `{left}` и `{right}`", op.text())
}

fn equal(left: &Value, right: &Value, op: BinaryOp) -> Result<bool, String> {
    Ok(match (left, right) {
        (Value::Nil, Value::Nil) => true,
        (Value::Nil, _) | (_, Value::Nil) => false,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::Int(a), Value::Int(b)) => a == b,
        (Value::Float(a), Value::Float(b)) => a == b,
        (Value::Int(a), Value::Float(b)) | (Value::Float(b), Value::Int(a)) => *a as f64 == *b,
        (Value::Str(a), Value::Str(b)) | (Value::Symbol(a), Value::Symbol(b)) => a == b,
        _ => return Err(mismatch(op, left, right)),
    })
}

fn ints(op: BinaryOp, a: i64, b: i64) -> Outcome {
    let zero = b == 0 && matches!(op, BinaryOp::Div | BinaryOp::Rem);
    if zero {
        return Err("деление на ноль".into());
    }
    let result = match op {
        BinaryOp::Add => a.checked_add(b),
        BinaryOp::Sub => a.checked_sub(b),
        BinaryOp::Mul => a.checked_mul(b),
        BinaryOp::Div => a
            .checked_div(b)
            .map(|q| if floor_rem(a, b) == a % b { q } else { q - 1 }),
        BinaryOp::Rem => Some(floor_rem(a, b)),
        BinaryOp::WrappingAdd => Some(a.wrapping_add(b)),
        BinaryOp::WrappingSub => Some(a.wrapping_sub(b)),
        BinaryOp::WrappingMul => Some(a.wrapping_mul(b)),
        _ => return Ok(Value::Bool(compare(op, a.partial_cmp(&b)))),
    };
    result
        .map(Value::Int)
        .ok_or_else(|| format!("переполнение `Int`: {a} {} {b}", op.text()))
}

/// Остаток со знаком делителя.
fn floor_rem(a: i64, b: i64) -> i64 {
    // `wrapping`: самое маленькое число и -1.
    let rem = a.wrapping_rem(b);
    if rem != 0 && (rem < 0) != (b < 0) {
        rem + b
    } else {
        rem
    }
}

fn floats(op: BinaryOp, a: f64, b: f64, left: &Value, right: &Value) -> Outcome {
    if b == 0.0 && matches!(op, BinaryOp::Div | BinaryOp::Rem) {
        return Err("деление на ноль".into());
    }
    let result = match op {
        BinaryOp::Add => a + b,
        BinaryOp::Sub => a - b,
        BinaryOp::Mul => a * b,
        BinaryOp::Div => a / b,
        BinaryOp::Rem => {
            let rem = a % b;
            if rem != 0.0 && (rem < 0.0) != (b < 0.0) {
                rem + b
            } else {
                rem
            }
        }
        BinaryOp::WrappingAdd | BinaryOp::WrappingSub | BinaryOp::WrappingMul => {
            return Err(mismatch(op, left, right));
        }
        _ => return Ok(Value::Bool(compare(op, a.partial_cmp(&b)))),
    };
    if result.is_finite() {
        Ok(Value::Float(result))
    } else {
        Err(format!("переполнение `Float`: {a:?} {} {b:?}", op.text()))
    }
}

/// `None` бывает только у `NaN`, а его в программе не получить.
fn compare(op: BinaryOp, order: Option<Ordering>) -> bool {
    order.is_some_and(|order| match op {
        BinaryOp::Less => order.is_lt(),
        BinaryOp::LessEq => order.is_le(),
        BinaryOp::Greater => order.is_gt(),
        BinaryOp::GreaterEq => order.is_ge(),
        _ => unreachable!("это не сравнение"),
    })
}

pub fn bound(value: &Value) -> Outcome {
    match value {
        Value::Int(_) => Ok(value.clone()),
        _ => {
            let ty = value.type_name();
            Err(format!("граница диапазона это `{ty}`, а нужен `Int`"))
        }
    }
}

pub fn method(receiver: &Value, name: &str, args: &[Value]) -> Outcome {
    let result = match (receiver, name) {
        (_, "to_s") => Value::Str(receiver.to_string().into()),
        (Value::Int(n), "to_f") => Value::Float(*n as f64),
        (Value::Int(n), "abs") => n
            .checked_abs()
            .map(Value::Int)
            .ok_or_else(|| format!("переполнение `Int`: ({n}).abs"))?,
        (Value::Float(n), "abs") => Value::Float(n.abs()),
        (Value::Float(n), "to_i") => to_int(n.trunc(), *n, name)?,
        (Value::Float(n), "floor") => to_int(n.floor(), *n, name)?,
        (Value::Float(n), "round") => to_int(n.round(), *n, name)?,
        (Value::Str(text), "to_i") => parse_int(text).map_or(Value::Nil, Value::Int),
        (Value::Str(text), "to_f") => parse_float(text).map_or(Value::Nil, Value::Float),
        _ => {
            let ty = receiver.type_name();
            return Err(format!("у `{ty}` нет метода `{name}`"));
        }
    };
    if args.is_empty() {
        Ok(result)
    } else {
        Err(format!("у метода `{name}` нет аргументов"))
    }
}

fn to_int(whole: f64, source: f64, name: &str) -> Outcome {
    // Предел 2^63, он в `Float` точный, а сам в `Int` уже не помещается.
    let limit = -(i64::MIN as f64);
    if whole >= -limit && whole < limit {
        Ok(Value::Int(whole as i64))
    } else {
        Err(format!("`{name}`: {source:?} не помещается в `Int`"))
    }
}

/// Только цифры, перед ними может быть знак.
fn parse_int(text: &str) -> Option<i64> {
    text.parse().ok()
}

/// Число записано как в программе: `42`, `1.5`, `1e5`. Перед ним может быть знак.
fn parse_float(text: &str) -> Option<f64> {
    let number = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (number, power) = match number.split_once(['e', 'E']) {
        Some((number, power)) => (number, power.strip_prefix(['+', '-']).unwrap_or(power)),
        None => (number, "0"),
    };
    let (whole, fraction) = number.split_once('.').unwrap_or((number, "0"));
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    if !(digits(whole) && digits(fraction) && digits(power)) {
        return None;
    }
    text.parse().ok().filter(|value: &f64| value.is_finite())
}
