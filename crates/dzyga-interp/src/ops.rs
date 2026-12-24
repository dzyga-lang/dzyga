//! Операции и методы простых значений. Ошибка это текст для `panic`.

use std::cmp::Ordering;
use std::rc::Rc;

use dzyga_ir::{BinaryOp, ItemPart, Literal, Program, UnaryOp, Wanted};

use crate::range::Range;
use crate::table::Table;
use crate::value::{Array, Value, Variant, Walk};

pub type Outcome = Result<Value, String>;

/// Совет, когда у кортежа берут часть.
const UNPACK: &str = ", части кортежа достают так: `a, b = t`";

pub fn unary(op: UnaryOp, value: &Value) -> Outcome {
    match (op, value) {
        (UnaryOp::Truth, _) => Ok(Value::Bool(value.truth())),
        (UnaryOp::Not, _) => Ok(Value::Bool(!value.truth())),
        (UnaryOp::Neg, Value::Int(n)) => n
            .checked_neg()
            .map(Value::Int)
            .ok_or_else(|| format!("переполнение `Int`: -({n})")),
        (UnaryOp::Neg, Value::Float(n)) => Ok(Value::Float(-n)),
        (UnaryOp::BitNot, Value::Int(n)) => Ok(Value::Int(!n)),
        (UnaryOp::BitNot, Value::Bool(_)) => Err("`~` не подходит для `Bool`, пиши `!`".into()),
        (UnaryOp::BitNot, _) => Err(format!("`~` не подходит для `{}`", value.type_name())),
        (UnaryOp::Neg, _) => Err(format!("`-` не подходит для `{}`", value.type_name())),
    }
}

/// Без своих операторов. `==` и `!=` здесь нет, они в `equal`.
pub fn binary(op: BinaryOp, left: &Value, right: &Value) -> Outcome {
    let left = left.inner();
    match (left, right) {
        (Value::Array(array), _) if op == BinaryOp::Push => push(array, right),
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
        (Value::Str(a), Value::Str(b)) if op == BinaryOp::Compare => Ok(sign(a.cmp(b))),
        (Value::Bool(_), Value::Bool(_)) => {
            let advice = match op {
                BinaryOp::BitAnd => ", пиши `&&`",
                BinaryOp::BitOr => ", пиши `||`",
                BinaryOp::BitXor => ", пиши `!=`",
                _ => "",
            };
            Err(mismatch(op, left, right) + advice)
        }
        _ => Err(mismatch(op, left, right)),
    }
}

pub fn is_order(op: BinaryOp) -> bool {
    use BinaryOp::{Greater, GreaterEq, Less, LessEq};
    matches!(op, Less | LessEq | Greater | GreaterEq)
}

pub fn mismatch(op: BinaryOp, left: &Value, right: &Value) -> String {
    let (left, right) = (left.type_name(), right.type_name());
    format!("`{}` не подходит для `{left}` и `{right}`", op.text())
}

fn push(array: &Rc<Array>, right: &Value) -> Outcome {
    if array.is_walked() {
        return Err("`<<` меняет размер массива, а его сейчас обходят".into());
    }
    array.items.borrow_mut().push(right.clone());
    Ok(Value::Array(array.clone()))
}

fn is_bits(op: BinaryOp) -> bool {
    use BinaryOp::{BitAnd, BitOr, BitXor, Push, Shr};
    matches!(op, BitAnd | BitOr | BitXor | Push | Shr)
}

/// `a << n` и `a >> n`.
fn shift(op: BinaryOp, a: i64, n: i64) -> Outcome {
    let text = op.text();
    let Ok(places) = u64::try_from(n) else {
        return Err(format!("сдвиг `{text}` на отрицательное число {n}"));
    };
    let last = i64::BITS - 1;
    let places = u32::try_from(places).unwrap_or(u32::MAX);
    if op == BinaryOp::Shr {
        // Дальше остаётся только знак.
        return Ok(Value::Int(a >> places.min(last)));
    }
    let moved = a << places.min(last);
    let fits = a == 0 || places <= last && moved >> places == a;
    if fits {
        return Ok(Value::Int(moved));
    }
    Err(format!(
        "переполнение `Int`: {a} << {n}. Лишние биты отбрасывает `*%`: `a *% (1 << n)`"
    ))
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
        BinaryOp::BitAnd => Some(a & b),
        BinaryOp::BitOr => Some(a | b),
        BinaryOp::BitXor => Some(a ^ b),
        BinaryOp::Push | BinaryOp::Shr => return shift(op, a, b),
        BinaryOp::Compare => return Ok(sign(a.cmp(&b))),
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
    if is_bits(op) {
        return Err(mismatch(op, left, right));
    }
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
        BinaryOp::Compare => {
            // `NaN` в программе не получить.
            return Ok(sign(a.partial_cmp(&b).unwrap_or(Ordering::Equal)));
        }
        _ => return Ok(Value::Bool(compare(op, a.partial_cmp(&b)))),
    };
    if result.is_finite() {
        Ok(Value::Float(result))
    } else {
        Err(format!("переполнение `Float`: {a:?} {} {b:?}", op.text()))
    }
}

/// Результат `<=>`.
fn sign(order: Ordering) -> Value {
    Value::Int(order as i64)
}

/// `None` бывает только у `NaN`, а его в программе не получить.
pub fn compare(op: BinaryOp, order: Option<Ordering>) -> bool {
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

/// Имена встроенных методов без блока. `to_s` здесь нет: у объекта он может быть свой.
pub fn methods(receiver: &Value) -> &'static [&'static str] {
    match receiver {
        Value::Int(_) => &["to_f", "abs"],
        Value::Float(_) => &["to_i", "abs", "floor", "round"],
        Value::Str(_) => &["to_i", "to_f", "strip", "downcase", "size"],
        Value::Array(_) => &[
            "size",
            "empty?",
            "first",
            "last",
            "include?",
            "sum",
            "sort",
            "sort_in_place",
        ],
        Value::Hash(_) => &["size", "empty?", "key?", "keys", "values", "delete"],
        Value::Set(_) => &["size", "empty?", "include?", "delete"],
        Value::Range(_) => &["size", "sum", "include?", "to_a"],
        _ => &[],
    }
}

/// Вызывает один из `methods`.
pub fn method(receiver: &Value, name: &str, args: &[Value]) -> Outcome {
    if !methods(receiver).contains(&name) {
        let ty = receiver.type_name();
        let hint = match receiver {
            Value::Variant(_) => ", данные варианта достают веткой `in`",
            Value::Tuple(_) => UNPACK,
            _ => "",
        };
        return Err(format!("у `{ty}` нет метода `{name}`{hint}"));
    }
    if let Value::Array(array) = receiver {
        return array_method(array, name, args);
    }
    if let Value::Range(range) = receiver {
        check_args(name, args, usize::from(name == "include?"))?;
        return range.method(name, args);
    }
    if let Value::Hash(table) | Value::Set(table) = receiver {
        return table_method(table, name, args);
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
        (Value::Str(text), "size") => size(text.chars().count()),
        _ => unreachable!("имя есть в `methods`"),
    };
    if args.is_empty() {
        Ok(result)
    } else {
        Err(format!("у метода `{name}` нет аргументов"))
    }
}

/// Методы `Hash` и `Set` без блока. Имя уже проверили.
fn table_method(table: &Table, name: &str, args: &[Value]) -> Outcome {
    let has_key = matches!(name, "key?" | "include?" | "delete");
    check_args(name, args, usize::from(has_key))?;
    match name {
        "size" => Ok(size(table.size())),
        "empty?" => Ok(Value::Bool(table.size() == 0)),
        "keys" | "values" => {
            let mut items = Vec::with_capacity(table.size());
            table.each(|key, value| {
                items.push(if name == "keys" { key } else { value }.copy()?);
                Ok::<(), String>(())
            })?;
            Ok(Value::array(items))
        }
        _ => unreachable!("методы с ключом выполняет `keys`"),
    }
}

fn check_args(name: &str, args: &[Value], needed: usize) -> Result<(), String> {
    if args.len() == needed {
        return Ok(());
    }
    let count = if needed == 0 {
        "нет аргументов"
    } else {
        "должен быть один аргумент"
    };
    Err(format!("у метода `{name}` {count}"))
}

/// Методы массива без блока. Имя уже проверили.
fn array_method(array: &Rc<Array>, name: &str, args: &[Value]) -> Outcome {
    check_args(name, args, usize::from(name == "include?"))?;
    let edge = |item: Option<&Value>| item.map_or(Ok(Value::Nil), Value::copy);
    let items = array.items.borrow();
    match name {
        "size" => Ok(size(items.len())),
        "empty?" => Ok(Value::Bool(items.is_empty())),
        "first" => edge(items.first()),
        "last" => edge(items.last()),
        "include?" => unreachable!("`include?` выполняет `equal`"),
        "sum" => items.iter().try_fold(Value::Int(0), |sum, item| {
            binary(BinaryOp::Add, &sum, item).map_err(|reason| format!("`sum`: {reason}"))
        }),
        "sort" => sorted(&items).map(Value::array),
        _ => sorted(&items).map(|sorted| {
            drop(items);
            *array.items.borrow_mut() = sorted;
            Value::Array(array.clone())
        }),
    }
}

pub fn size(count: usize) -> Value {
    Value::Int(i64::try_from(count).expect("столько элементов не поместится в память"))
}

fn sorted(items: &[Value]) -> Result<Vec<Value>, String> {
    // Проверяем заранее: сортировка Rust может упасть, если порядок непоследовательный.
    if let Some((first, rest)) = items.split_first() {
        for item in rest {
            binary(BinaryOp::Less, first, item)?;
        }
    }
    let mut items = items
        .iter()
        .map(Value::copy)
        .collect::<Result<Vec<_>, _>>()?;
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
pub fn int_with_float(a: i64, b: f64) -> Ordering {
    let rough = (a as f64).partial_cmp(&b).unwrap_or(Ordering::Equal);
    rough.then_with(|| i128::from(a).cmp(&(b as i128)))
}

/// Начинает обход через `for`. `pair` это два места, если их написали без скобок.
pub fn walk(value: &Value, pair: Option<&str>) -> Result<Walk, String> {
    if let Value::Range(range) = value
        && range.start.is_none()
    {
        return Err(format!(
            "у диапазона `{range}` нет начала, обойти его нельзя"
        ));
    }
    match (value, pair) {
        (Value::Array(array), None) => Ok(Walk::array(array)),
        (Value::Set(table), None) | (Value::Hash(table), Some(_)) => Ok(Walk::table(table)),
        (Value::Range(range), None) => Ok(Walk::Range(range.clone())),
        (Value::Range(_), Some(_)) => {
            Err("диапазон даёт по одному числу, второе имя в `for` лишнее".into())
        }
        (Value::Hash(_), None) => {
            Err("`Hash` даёт сразу ключ и значение, пиши `for key, value in`".into())
        }
        (Value::Set(_), Some(pair)) => Err(format!(
            "`Set` даёт по одному значению, кортеж разбирают в скобках: `for ({pair}) in`"
        )),
        (Value::Array(_), Some(pair)) => Err(format!(
            "массив даёт по одному элементу, кортеж разбирают в скобках: `for ({pair}) in`"
        )),
        _ => {
            let ty = value.type_name();
            Err(format!(
                "`for` обходит диапазон, массив, `Hash` или `Set`, а это `{ty}`"
            ))
        }
    }
}

/// Элемент или часть пары с этим номером в обходе, без копии структуры.
pub fn item(items: &Value, index: &Value, part: ItemPart) -> Outcome {
    let Value::Int(index) = index else {
        unreachable!("номер в обходе всегда `Int`");
    };
    if let Value::Range(range) = items {
        return range.item(*index);
    }
    let index = usize::try_from(*index).expect("номер в обходе не меньше нуля");
    Ok(match items {
        Value::Array(array) => array.items.borrow()[index].clone(),
        Value::Hash(table) | Value::Set(table) => {
            let (key, value) = table.entry(index);
            match part {
                ItemPart::Key => key,
                ItemPart::Value => value,
            }
        }
        _ => unreachable!("обход уже начали"),
    })
}

/// Ключ из `[ ]` у `Hash`.
pub fn only_key(args: Vec<Value>) -> Outcome {
    let given = args.len();
    match <[Value; 1]>::try_from(args) {
        Ok([key]) => Ok(key),
        Err(_) => Err(format!("у `Hash` в `[]` один ключ, а здесь {given}")),
    }
}

/// Сам элемент, без копии структуры.
pub fn index(target: &Value, args: &[Value]) -> Outcome {
    let (array, position) = element(target, args)?;
    Ok(array.items.borrow()[position].clone())
}

/// Новый массив из элементов, номера которых попали в диапазон.
pub fn slice(array: &Array, part: &Range) -> Outcome {
    let items = array.items.borrow();
    let items = items[part.slice(items.len())?].iter().map(Value::copy);
    items.collect::<Result<_, _>>().map(Value::array)
}

pub fn set_index(target: &Value, args: &[Value], value: &Value) -> Result<(), String> {
    let (array, position) = element(target, args)?;
    // Старое значение освобождаем, когда массив уже свободен.
    let old = std::mem::replace(&mut array.items.borrow_mut()[position], value.clone());
    drop(old);
    Ok(())
}

/// Кортеж ли это из `count` частей. `places` это то, что написано слева от `=`.
pub fn check_tuple(value: &Value, count: usize, places: Option<&str>) -> Outcome {
    let problem = match value {
        Value::Tuple(tuple) if tuple.parts.len() == count => return Ok(Value::Nil),
        Value::Tuple(tuple) => format!("здесь их {}", tuple.parts.len()),
        _ => format!("это `{}`", value.type_name()),
    };
    let advice = match (value, places) {
        (Value::Array(_), Some(places)) => {
            format!(". Массив разбирают с `*`: `{places}, *_ = ...`")
        }
        _ => String::new(),
    };
    Err(format!(
        "нужен кортеж, в котором частей {count}, а {problem}{advice}"
    ))
}

/// Массив и номер элемента, который в нём точно есть.
fn element<'a>(target: &'a Value, args: &[Value]) -> Result<(&'a Array, usize), String> {
    let Value::Array(array) = target.inner() else {
        let ty = target.type_name();
        let hint = match target.inner() {
            Value::Tuple(_) => UNPACK,
            _ => "",
        };
        return Err(format!("`[]` не подходит для `{ty}`{hint}"));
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

/// Значение для места, у которого написан тип `Float` или `enum`: целое число из кода
/// становится дробным, а символ вариантом. `literal` это что стоит в коде.
pub fn typed(program: &Program, wanted: Option<Wanted>, value: Value, literal: Literal) -> Outcome {
    match (wanted, literal, &value) {
        (Some(Wanted::Float), Literal::Int, _) => Ok(exact_float(&value)),
        (Some(Wanted::Enum(id)), Literal::Symbol, Value::Symbol(name)) => {
            let variant = program.enums[id].by_symbol(name)?;
            Ok(Variant::value(program, id, variant, Vec::new()))
        }
        _ => Ok(value),
    }
}

/// Если точно не перевести, остаётся целым.
fn exact_float(value: &Value) -> Value {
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
