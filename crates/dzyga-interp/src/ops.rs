//! Operations and methods of simple values. An error is a text for `panic`.

use std::cmp::Ordering;
use std::rc::Rc;

use dzyga_ir::{BinaryOp, ItemPart, Literal, Program, Ty, UnaryOp, Wanted};
use dzyga_runtime::{
    PUSH_IN_WALK, ZERO_DIVISION, abs_overflow, float_overflow, int_out_of_range, int_overflow,
    neg_overflow, negative_shift, no_element, shift_overflow,
};

use crate::range::{Owner, Range};
use crate::strings;
use crate::table::Table;
use crate::value::{Array, Value, Variant, Walk};

pub type Outcome = Result<Value, String>;

/// The advice for taking a part of a tuple.
const UNPACK: &str = ", get the parts of a tuple like this: `a, b = t`";

pub fn unary(op: UnaryOp, value: &Value) -> Outcome {
    match (op, value) {
        (UnaryOp::Truth, _) => Ok(Value::Bool(value.truth())),
        (UnaryOp::Not, _) => Ok(Value::Bool(!value.truth())),
        (UnaryOp::Neg, Value::Int(n)) => n
            .checked_neg()
            .map(Value::Int)
            .ok_or_else(|| neg_overflow(*n)),
        (UnaryOp::Neg, Value::Float(n)) => Ok(Value::Float(-n)),
        (UnaryOp::BitNot, Value::Int(n)) => Ok(Value::Int(!n)),
        (UnaryOp::BitNot, Value::Bool(_)) => Err("`~` does not work with `Bool`, write `!`".into()),
        (UnaryOp::BitNot, _) => Err(format!("`~` does not work with `{}`", value.type_name())),
        (UnaryOp::Neg, _) => Err(format!("`-` does not work with `{}`", value.type_name())),
    }
}

/// Without own operators. `==` and `!=` are not here, they are in `equal`.
pub fn binary(op: BinaryOp, left: &Value, right: &Value) -> Outcome {
    let left = left.inner();
    match (left, right) {
        (Value::Array(array), _) if op == BinaryOp::Push => push(array, right),
        (Value::Int(a), Value::Int(b)) => ints(op, *a, *b),
        (Value::Int(a), Value::Float(b)) => floats(op, *a as f64, *b, left, right),
        (Value::Float(a), Value::Int(b)) => floats(op, *a, *b as f64, left, right),
        (Value::Float(a), Value::Float(b)) => floats(op, *a, *b, left, right),
        (Value::Str(_), Value::Str(_)) if op == BinaryOp::Add => {
            Err("`+` does not join `String` and `String`, write `\"#{a}#{b}\"`".into())
        }
        (Value::Str(text), Value::Int(count)) if op == BinaryOp::Mul => {
            strings::repeat(text, *count)
        }
        (Value::Int(count), Value::Str(_)) if op == BinaryOp::Mul => Err(format!(
            "{}, write the string first: `\"...\" * {count}`",
            mismatch(op, left, right)
        )),
        // The order of UTF-8 bytes is the same as the order of character codes.
        (Value::Str(a), Value::Str(b)) if op.is_order() => {
            Ok(Value::Bool(compare(op, Some(a.cmp(b)))))
        }
        (Value::Str(a), Value::Str(b)) if op == BinaryOp::Compare => Ok(sign(a.cmp(b))),
        (Value::Bool(_), Value::Bool(_)) => {
            let advice = match op {
                BinaryOp::BitAnd => ", write `&&`",
                BinaryOp::BitOr => ", write `||`",
                BinaryOp::BitXor => ", write `!=`",
                _ => "",
            };
            Err(mismatch(op, left, right) + advice)
        }
        _ => Err(mismatch(op, left, right)),
    }
}

pub fn mismatch(op: BinaryOp, left: &Value, right: &Value) -> String {
    let (left, right) = (left.type_name(), right.type_name());
    format!("`{}` does not work with `{left}` and `{right}`", op.text())
}

fn push(array: &Rc<Array>, right: &Value) -> Outcome {
    if array.is_walked() {
        return Err(PUSH_IN_WALK.into());
    }
    array.items.borrow_mut().push(right.clone());
    Ok(Value::Array(array.clone()))
}

fn is_bits(op: BinaryOp) -> bool {
    use BinaryOp::{BitAnd, BitOr, BitXor, Push, Shr};
    matches!(op, BitAnd | BitOr | BitXor | Push | Shr)
}

/// `a << n` and `a >> n`.
fn shift(op: BinaryOp, a: i64, n: i64) -> Outcome {
    let text = op.text();
    let Ok(places) = u64::try_from(n) else {
        return Err(negative_shift(text, n));
    };
    let last = i64::BITS - 1;
    let places = u32::try_from(places).unwrap_or(u32::MAX);
    if op == BinaryOp::Shr {
        // Beyond that only the sign is left.
        return Ok(Value::Int(a >> places.min(last)));
    }
    let moved = a << places.min(last);
    let fits = a == 0 || places <= last && moved >> places == a;
    if fits {
        return Ok(Value::Int(moved));
    }
    Err(shift_overflow(a, n))
}

fn ints(op: BinaryOp, a: i64, b: i64) -> Outcome {
    let zero = b == 0 && matches!(op, BinaryOp::Div | BinaryOp::Rem);
    if zero {
        return Err(ZERO_DIVISION.into());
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
        .ok_or_else(|| int_overflow(a, op.text(), b))
}

/// The remainder with the sign of the divisor.
fn floor_rem(a: i64, b: i64) -> i64 {
    // `wrapping`: the smallest number and -1.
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
        return Err(ZERO_DIVISION.into());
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
            // A program cannot get `NaN`.
            return Ok(sign(a.partial_cmp(&b).unwrap_or(Ordering::Equal)));
        }
        _ => return Ok(Value::Bool(compare(op, a.partial_cmp(&b)))),
    };
    if result.is_finite() {
        Ok(Value::Float(result))
    } else {
        Err(float_overflow(a, op.text(), b))
    }
}

/// The result of `<=>`.
fn sign(order: Ordering) -> Value {
    Value::Int(order as i64)
}

/// Only `NaN` gives `None`, and a program cannot get it.
pub fn compare(op: BinaryOp, order: Option<Ordering>) -> bool {
    order.is_some_and(|order| match op {
        BinaryOp::Less => order.is_lt(),
        BinaryOp::LessEq => order.is_le(),
        BinaryOp::Greater => order.is_gt(),
        BinaryOp::GreaterEq => order.is_ge(),
        _ => unreachable!("this is not a comparison"),
    })
}

pub fn bound(value: &Value) -> Outcome {
    match value {
        Value::Int(_) => Ok(value.clone()),
        _ => {
            let ty = value.type_name();
            Err(format!("the bound of a range is `{ty}`, expected `Int`"))
        }
    }
}

/// The names of built-in methods without a block. `to_s` is not here: an object can have its own.
pub fn methods(receiver: &Value) -> &'static [&'static str] {
    match receiver {
        Value::Int(_) => &["to_f", "abs"],
        Value::Float(_) => &["to_i", "abs", "floor", "round"],
        Value::Str(_) => strings::METHODS,
        Value::Array(_) => &[
            "size",
            "empty?",
            "first",
            "last",
            "include?",
            "sum",
            "sort",
            "sort_in_place",
            "join",
        ],
        Value::Hash(_) => &["size", "empty?", "key?", "keys", "values", "delete"],
        Value::Set(_) => &["size", "empty?", "include?", "delete"],
        Value::Range(_) => &["size", "sum", "include?", "to_a"],
        _ => &[],
    }
}

/// Calls one of `methods`.
pub fn method(receiver: &Value, name: &str, args: &[Value]) -> Outcome {
    if !methods(receiver).contains(&name) {
        let ty = receiver.type_name();
        let hint = match receiver {
            Value::Variant(_) => ", get the data of a variant with an `in` branch",
            Value::Tuple(_) => UNPACK,
            _ => "",
        };
        return Err(format!("`{ty}` has no method `{name}`{hint}"));
    }
    if let Value::Str(text) = receiver {
        return strings::method(text, name, args);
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
            .ok_or_else(|| abs_overflow(*n))?,
        (Value::Float(n), "abs") => Value::Float(n.abs()),
        (Value::Float(n), "to_i") => to_int(n.trunc(), *n, name)?,
        (Value::Float(n), "floor") => to_int(n.floor(), *n, name)?,
        (Value::Float(n), "round") => to_int(n.round(), *n, name)?,
        _ => unreachable!("the name is in `methods`"),
    };
    if args.is_empty() {
        Ok(result)
    } else {
        Err(format!("method `{name}` takes no arguments"))
    }
}

/// The methods of `Hash` and `Set` without a block. The name is already checked.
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
        _ => unreachable!("methods with a key are run by `keys`"),
    }
}

fn check_args(name: &str, args: &[Value], needed: usize) -> Result<(), String> {
    if args.len() == needed {
        return Ok(());
    }
    let count = if needed == 0 {
        "takes no arguments"
    } else {
        "takes one argument"
    };
    Err(format!("method `{name}` {count}"))
}

/// The methods of an array without a block. The name is already checked.
fn array_method(array: &Rc<Array>, name: &str, args: &[Value]) -> Outcome {
    check_args(name, args, usize::from(name == "include?"))?;
    let edge = |item: Option<&Value>| item.map_or(Ok(Value::Nil), Value::copy);
    let items = array.items.borrow();
    match name {
        "size" => Ok(size(items.len())),
        "empty?" => Ok(Value::Bool(items.is_empty())),
        "first" => edge(items.first()),
        "last" => edge(items.last()),
        "include?" => unreachable!("`include?` is run by `equal`"),
        "join" => unreachable!("`join` is run by `steps`"),
        "sum" => sum(Value::Int(0), &items),
        "sort" => sorted(&items).map(Value::array),
        _ => sorted(&items).map(|sorted| {
            drop(items);
            *array.items.borrow_mut() = sorted;
            Value::Array(array.clone())
        }),
    }
}

/// The sum of `Array(Float)`: an empty one gives `0.0`.
pub fn float_sum(array: &Value) -> Outcome {
    match array.inner() {
        Value::Array(array) => sum(Value::Float(0.0), &array.items.borrow()),
        _ => unreachable!("the type is checked before the run"),
    }
}

fn sum(start: Value, items: &[Value]) -> Outcome {
    items.iter().try_fold(start, |sum, item| {
        binary(BinaryOp::Add, &sum, item).map_err(|reason| format!("`sum`: {reason}"))
    })
}

/// The longest array that is created at once. The system can agree to give more memory than it
/// has, so we do not wait for its refusal. One element takes 24 bytes, so this is 2.4 GB.
const MAX_ITEMS: usize = 100_000_000;

/// An empty list that already has room for this many elements. `None` if there is no memory.
pub fn list(size: usize) -> Option<Vec<Value>> {
    let mut items = Vec::new();
    let enough = size <= MAX_ITEMS && items.try_reserve_exact(size).is_ok();
    enough.then_some(items)
}

pub fn size(count: usize) -> Value {
    Value::Int(i64::try_from(count).expect("memory cannot hold that many elements"))
}

fn sorted(items: &[Value]) -> Result<Vec<Value>, String> {
    // We check in advance: sorting in Rust can crash if the order is inconsistent.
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

/// The order of numbers or strings for sorting.
fn order(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Int(a), Value::Int(b)) => a.cmp(b),
        (Value::Float(a), Value::Float(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
        (Value::Int(a), Value::Float(b)) => int_with_float(*a, *b),
        (Value::Float(a), Value::Int(b)) => int_with_float(*b, *a).reverse(),
        (Value::Str(a), Value::Str(b)) => a.cmp(b),
        _ => unreachable!("`sorted` does not let anything else through"),
    }
}

/// Big `Int` values lose precision in `Float`, and two different numbers can be equal to the same
/// `Float`. So we compare equal ones once more, now exactly.
pub fn int_with_float(a: i64, b: f64) -> Ordering {
    let rough = (a as f64).partial_cmp(&b).unwrap_or(Ordering::Equal);
    rough.then_with(|| i128::from(a).cmp(&(b as i128)))
}

/// Starts iterating with `for`. `pair` is two places if they are written without parentheses.
pub fn walk(value: &Value, pair: Option<&str>) -> Result<Walk, String> {
    if let Value::Range(range) = value
        && range.start.is_none()
    {
        return Err(format!(
            "range `{range}` has no start, it cannot be iterated"
        ));
    }
    match (value, pair) {
        (Value::Array(array), None) => Ok(Walk::array(array)),
        (Value::Set(table), None) | (Value::Hash(table), Some(_)) => Ok(Walk::table(table)),
        (Value::Range(range), None) => Ok(Walk::Range(range.clone())),
        (Value::Range(_), Some(_)) => {
            Err("a range gives one number at a time, the second name in `for` is extra".into())
        }
        (Value::Hash(_), None) => {
            Err("`Hash` gives a key and a value together, write `for key, value in`".into())
        }
        (Value::Set(_), Some(pair)) => Err(format!(
            "`Set` gives one value at a time, unpack a tuple in parentheses: `for ({pair}) in`"
        )),
        (Value::Array(_), Some(pair)) => Err(format!(
            "an array gives one element at a time, unpack a tuple in parentheses: \
             `for ({pair}) in`"
        )),
        _ => {
            let ty = value.type_name();
            Err(format!(
                "`for` iterates over a range, an array, `Hash` or `Set`, found `{ty}`"
            ))
        }
    }
}

/// The element or the part of a pair with this number in the iteration, without copying a struct.
pub fn item(items: &Value, index: &Value, part: ItemPart) -> Outcome {
    let Value::Int(index) = index else {
        unreachable!("the number in the iteration is always `Int`");
    };
    if let Value::Range(range) = items {
        return range.item(*index);
    }
    let index = usize::try_from(*index).expect("the number in the iteration is not negative");
    Ok(match items {
        Value::Array(array) => array.items.borrow()[index].clone(),
        Value::Hash(table) | Value::Set(table) => {
            let (key, value) = table.entry(index);
            match part {
                ItemPart::Key => key,
                ItemPart::Value => value,
            }
        }
        _ => unreachable!("the iteration has already started"),
    })
}

/// The key from `[ ]` of `Hash`.
pub fn only_key(args: Vec<Value>) -> Outcome {
    let given = args.len();
    match <[Value; 1]>::try_from(args) {
        Ok([key]) => Ok(key),
        Err(_) => Err(format!("`Hash` takes one key in `[]`, got: {given}")),
    }
}

/// The element itself, without copying a struct.
pub fn index(target: &Value, args: &[Value]) -> Outcome {
    if let Value::Str(text) = target.inner() {
        return strings::index(text, args);
    }
    let (array, position) = element(target, args, "[]")?;
    Ok(array.items.borrow()[position].clone())
}

/// A new array of the elements whose numbers are in the range.
pub fn slice(array: &Array, part: &Range) -> Outcome {
    let items = array.items.borrow();
    let items = items[part.slice(items.len(), Owner::Array)?]
        .iter()
        .map(Value::copy);
    items.collect::<Result<_, _>>().map(Value::array)
}

pub fn set_index(target: &Value, args: &[Value], value: &Value) -> Result<(), String> {
    let (array, position) = element(target, args, "[]=")?;
    let value = array.items.borrow()[position].replaced(value.clone());
    // Drop the old value when the array is already free.
    let old = std::mem::replace(&mut array.items.borrow_mut()[position], value);
    drop(old);
    Ok(())
}

/// Whether this is a tuple of `count` parts. `places` is what is written to the left of `=`.
pub fn check_tuple(value: &Value, count: usize, places: Option<&str>) -> Outcome {
    let problem = match value {
        Value::Tuple(tuple) if tuple.parts.len() == count => return Ok(Value::Nil),
        Value::Tuple(tuple) => format!("got: {}", tuple.parts.len()),
        _ => format!("found `{}`", value.type_name()),
    };
    let advice = match (value, places) {
        (Value::Array(_), Some(places)) => {
            format!(". Unpack an array with `*`: `{places}, *_ = ...`")
        }
        _ => String::new(),
    };
    Err(format!(
        "expected a tuple with parts: {count}, {problem}{advice}"
    ))
}

/// The array and the number of an element that it certainly has. `op` is `[]` or `[]=`.
fn element<'a>(target: &'a Value, args: &[Value], op: &str) -> Result<(&'a Array, usize), String> {
    let Value::Array(array) = target.inner() else {
        let ty = target.type_name();
        let hint = match target.inner() {
            Value::Tuple(_) => UNPACK,
            _ => "",
        };
        return Err(format!("`{op}` does not work with `{ty}`{hint}"));
    };
    let [index] = args else {
        let given = args.len();
        return Err(format!("an array takes one index, got: {given}"));
    };
    let Value::Int(index) = index else {
        let ty = index.type_name();
        return Err(format!("the array index is `{ty}`, expected `Int`"));
    };
    let size = array.items.borrow().len();
    match usize::try_from(*index) {
        Ok(position) if position < size => Ok((array, position)),
        _ => Err(no_element(*index, i64::try_from(size).unwrap_or(i64::MAX))),
    }
}

/// The value for a place with the written type `Float` or `enum`: an integer from the code
/// becomes a float, and a symbol becomes a variant. `literal` is what is written in the code.
pub fn typed(program: &Program, wanted: Option<Wanted>, value: Value, literal: Literal) -> Outcome {
    match (wanted, literal, &value) {
        (Some(Wanted::Float), Literal::Int, _) => Ok(exact_float(&value)),
        (Some(Wanted::Enum(id)), Literal::Symbol, Value::Symbol(name)) => {
            let variant = program.enums[id].by_symbol(name)?;
            Ok(Variant::value(
                program,
                (id, Ty::Never),
                variant,
                Vec::new(),
            ))
        }
        _ => Ok(value),
    }
}

/// If it cannot be converted exactly, it stays an integer.
fn exact_float(value: &Value) -> Value {
    match value {
        Value::Int(n) if (*n as f64) as i128 == i128::from(*n) => Value::Float(*n as f64),
        _ => value.clone(),
    }
}

fn to_int(whole: f64, source: f64, name: &str) -> Outcome {
    // The limit 2^63 is exact in `Float`, but does not fit in `Int` itself.
    let limit = -(i64::MIN as f64);
    if whole >= -limit && whole < limit {
        Ok(Value::Int(whole as i64))
    } else {
        Err(int_out_of_range(name, source))
    }
}

/// Only digits, there can be a sign before them.
pub fn parse_int(text: &str) -> Option<i64> {
    text.parse().ok()
}

/// The number is written as in a program: `42`, `1.5`, `1e5`. There can be a sign before it.
pub fn parse_float(text: &str) -> Option<f64> {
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

#[cfg(test)]
mod tests {
    use dzyga_ir::{Ty, Types, block_methods, builtin_methods};

    use super::*;
    use crate::table::Kind;

    /// The compiler has its own list of methods, and it must be the same.
    #[test]
    fn methods_are_the_same_in_the_compiler() {
        let types = Types::default();
        let (array, table) = (types.array(Ty::Int), types.hash(Ty::Int, Ty::Int));
        let (set, tuple) = (types.set(Ty::Int), types.tuple(vec![Ty::Int]));
        let range = Range {
            start: Some(1),
            end: Some(2),
            exclusive: false,
        };
        for (ty, value) in [
            (Ty::Int, Value::Int(1)),
            (Ty::Float, Value::Float(1.0)),
            (Ty::Text, Value::Str("a".into())),
            (Ty::Bool, Value::Bool(true)),
            (Ty::Symbol, Value::Symbol("a".into())),
            (array, Value::array(Vec::new())),
            (table, Value::Hash(Table::new(Kind::Hash))),
            (set, Value::Set(Table::new(Kind::Set))),
            (tuple, Value::tuple(vec![Value::Int(1)])),
            (Ty::Range, Value::Range(Rc::new(range))),
        ] {
            let mut known = builtin_methods(ty);
            let mut real = methods(&value).to_vec();
            known.sort_unstable();
            real.sort_unstable();
            assert_eq!(known, real, "{value:?}");
            let has = |name: &&str| crate::run::block_function(&value, name).is_some();
            let real = ["each", "map", "select"].into_iter().filter(has);
            assert_eq!(block_methods(ty), real.collect::<Vec<_>>(), "{value:?}");
        }
    }
}
