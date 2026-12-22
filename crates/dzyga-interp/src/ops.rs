//! Операции и методы простых значений. Ошибка это текст для `panic`.

use std::cmp::Ordering;
use std::rc::Rc;

use dzyga_ir::{BinaryOp, UnaryOp};

use crate::value::{Array, Value, check_nesting};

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
        BinaryOp::Eq => return equal(left, right, op, 0).map(Value::Bool),
        BinaryOp::NotEq => return equal(left, right, op, 0).map(|same| Value::Bool(!same)),
        BinaryOp::Push => return push(left, right),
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

fn push(left: &Value, right: &Value) -> Outcome {
    let Value::Array(array) = left else {
        return Err(mismatch(BinaryOp::Push, left, right));
    };
    if array.is_walked() {
        return Err("`<<` меняет размер массива, а его сейчас обходят".into());
    }
    array.items.borrow_mut().push(right.clone());
    Ok(left.clone())
}

/// `depth` это сколько массивов уже вокруг этих значений.
fn equal(left: &Value, right: &Value, op: BinaryOp, depth: usize) -> Result<bool, String> {
    Ok(match (left, right) {
        (Value::Nil, Value::Nil) => true,
        (Value::Nil, _) | (_, Value::Nil) => false,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::Int(a), Value::Int(b)) => a == b,
        (Value::Float(a), Value::Float(b)) => a == b,
        (Value::Int(a), Value::Float(b)) | (Value::Float(b), Value::Int(a)) => *a as f64 == *b,
        (Value::Str(a), Value::Str(b)) | (Value::Symbol(a), Value::Symbol(b)) => a == b,
        (Value::Array(a), Value::Array(b)) => {
            check_nesting(depth)?;
            let (a, b) = (a.items.borrow(), b.items.borrow());
            if a.len() != b.len() {
                return Ok(false);
            }
            for (a, b) in a.iter().zip(b.iter()) {
                if !equal(a, b, op, depth + 1)? {
                    return Ok(false);
                }
            }
            true
        }
        (Value::Lambda(a), Value::Lambda(b)) => Rc::ptr_eq(a, b),
        (Value::Object(a), Value::Object(b)) if a.class == b.class => Rc::ptr_eq(a, b),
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

/// Методы без блока. `to_s` здесь нет: у объекта он может быть свой.
pub fn method(receiver: &Value, name: &str, args: &[Value]) -> Outcome {
    if let Value::Array(array) = receiver
        && let Some(result) = array_method(array, name, args)
    {
        return result;
    }
    let result = match (receiver, name) {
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
        (Value::Str(text), "strip") => {
            Value::Str(text.trim_matches([' ', '\t', '\n', '\r']).into())
        }
        (Value::Str(text), "downcase") => Value::Str(text.to_lowercase().into()),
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

/// Методы массива без блока. `None`, если такого метода нет.
fn array_method(array: &Rc<Array>, name: &str, args: &[Value]) -> Option<Outcome> {
    let needed = match name {
        "include?" => 1,
        "size" | "empty?" | "first" | "last" | "sum" | "sort" | "sort_in_place" => 0,
        _ => return None,
    };
    if args.len() != needed {
        let count = if needed == 0 {
            "нет аргументов"
        } else {
            "должен быть один аргумент"
        };
        return Some(Err(format!("у метода `{name}` {count}")));
    }
    let edge = |item: Option<&Value>| Ok(item.cloned().unwrap_or(Value::Nil));
    let items = array.items.borrow();
    Some(match name {
        "size" => Ok(size(&items)),
        "empty?" => Ok(Value::Bool(items.is_empty())),
        "first" => edge(items.first()),
        "last" => edge(items.last()),
        "include?" => include(&items, &args[0]),
        "sum" => items.iter().try_fold(Value::Int(0), |sum, item| {
            binary(BinaryOp::Add, &sum, item).map_err(|reason| format!("`sum`: {reason}"))
        }),
        "sort" => sorted(&items).map(Value::array),
        _ => sorted(&items).map(|sorted| {
            drop(items);
            *array.items.borrow_mut() = sorted;
            Value::Array(array.clone())
        }),
    })
}

fn size(items: &[Value]) -> Value {
    Value::Int(i64::try_from(items.len()).expect("столько элементов не поместится в память"))
}

fn include(items: &[Value], wanted: &Value) -> Outcome {
    for item in items {
        if equal(item, wanted, BinaryOp::Eq, 0)? {
            return Ok(Value::Bool(true));
        }
    }
    Ok(Value::Bool(false))
}

fn sorted(items: &[Value]) -> Result<Vec<Value>, String> {
    // Проверяем заранее: сортировка Rust может упасть, если порядок непоследовательный.
    if let Some((first, rest)) = items.split_first() {
        for item in rest {
            binary(BinaryOp::Less, first, item)?;
        }
    }
    let mut items = items.to_vec();
    items.sort_by(order);
    Ok(items)
}

/// Порядок чисел или строк для сортировки.
fn order(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Int(a), Value::Int(b)) => a.cmp(b),
        (Value::Float(a), Value::Float(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
        (Value::Int(a), Value::Float(b)) => int_with_float(*a, *b),
        (Value::Float(a), Value::Int(b)) => int_with_float(*b, *a).reverse(),
        (Value::Str(a), Value::Str(b)) => a.cmp(b),
        _ => unreachable!("остальное `sorted` не пропускает"),
    }
}

/// Большие `Int` в `Float` теряют точность, и два разных числа могут быть равны одному
/// `Float`. Поэтому равные сравниваем ещё раз, уже точно.
fn int_with_float(a: i64, b: f64) -> Ordering {
    let rough = (a as f64).partial_cmp(&b).unwrap_or(Ordering::Equal);
    rough.then_with(|| i128::from(a).cmp(&(b as i128)))
}

/// Массив для обхода через `for`.
pub fn walked(value: &Value) -> Result<&Rc<Array>, String> {
    match value {
        Value::Array(array) => Ok(array),
        _ => {
            let ty = value.type_name();
            Err(format!("`for` обходит диапазон или массив, а это `{ty}`"))
        }
    }
}

pub fn walked_size(array: &Array) -> Value {
    size(&array.items.borrow())
}

pub fn index(target: &Value, args: &[Value]) -> Outcome {
    let (array, position) = element(target, args)?;
    Ok(array.items.borrow()[position].clone())
}

pub fn set_index(target: &Value, args: &[Value], value: &Value) -> Outcome {
    let (array, position) = element(target, args)?;
    // Старое значение освобождаем, когда массив уже свободен.
    let old = std::mem::replace(&mut array.items.borrow_mut()[position], value.clone());
    drop(old);
    Ok(value.clone())
}

/// Массив и номер элемента, который в нём точно есть.
fn element<'a>(target: &'a Value, args: &[Value]) -> Result<(&'a Array, usize), String> {
    let Value::Array(array) = target else {
        let ty = target.type_name();
        return Err(format!("`[]` не подходит для `{ty}`"));
    };
    let [index] = args else {
        let given = args.len();
        return Err(format!("у массива один индекс, а здесь {given}"));
    };
    let Value::Int(index) = index else {
        let ty = index.type_name();
        return Err(format!("индекс массива это `{ty}`, а нужен `Int`"));
    };
    let size = array.items.borrow().len();
    match usize::try_from(*index) {
        Ok(position) if position < size => Ok((array, position)),
        _ => Err(format!(
            "элемента с индексом {index} нет, размер массива {size}"
        )),
    }
}

/// Целое число из кода для параметра `Float`. Если точно не перевести, остаётся целым.
pub fn exact_float(value: &Value) -> Value {
    match value {
        Value::Int(n) if (*n as f64) as i128 == i128::from(*n) => Value::Float(*n as f64),
        _ => value.clone(),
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
