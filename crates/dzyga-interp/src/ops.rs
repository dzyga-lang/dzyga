//! Operations and methods of simple values. An error has no place yet.

use std::cmp::Ordering;
use std::rc::Rc;

use dzyga_ir::{BinaryOp, ItemPart, Literal, Program, Ty, UnaryOp, Wanted};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_runtime::{
    PUSH_IN_WALK, ZERO_DIVISION, abs_overflow, float_overflow, int_out_of_range, int_overflow,
    neg_overflow, negative_shift, no_element, shift_overflow,
};
use dzyga_syntax::bang_hint;

use crate::fault::Fault;
use crate::range::Range;
use crate::strings;
use crate::table::Table;
use crate::value::{Array, Value, Variant, Walk};

pub type Outcome = Result<Value, Fault>;

/// The advice for taking a part of a tuple.
const UNPACK: &str = ", get the parts of a tuple like this: `a, b = t`";

pub fn unary(op: UnaryOp, value: &Value) -> Outcome {
    match (op, value) {
        (UnaryOp::Truth, _) => Ok(Value::Bool(value.truth())),
        (UnaryOp::Not, _) => Ok(Value::Bool(!value.truth())),
        (UnaryOp::Neg, Value::Int(n)) => n
            .checked_neg()
            .map(Value::Int)
            .ok_or_else(|| Fault::new(ErrorKind::Overflow, neg_overflow(*n))),
        (UnaryOp::Neg, Value::Float(n)) => Ok(Value::Float(-n)),
        (UnaryOp::BitNot, Value::Int(n)) => Ok(Value::Int(!n)),
        (UnaryOp::BitNot, Value::Bool(_)) => Err(Fault::new(
            ErrorKind::Type,
            "`~` does not work with `Bool`, write `!`",
        )),
        (UnaryOp::BitNot, _) => Err(Fault::new(
            ErrorKind::Type,
            format!("`~` does not work with `{}`", value.type_name()),
        )),
        (UnaryOp::Neg, _) => Err(Fault::new(
            ErrorKind::Type,
            format!("`-` does not work with `{}`", value.type_name()),
        )),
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
        (Value::Str(_), Value::Str(_)) if op == BinaryOp::Add => Err(Fault::new(
            ErrorKind::Type,
            "`+` does not join `String` and `String`, write `\"#{a}#{b}\"`",
        )),
        (Value::Str(text), Value::Int(count)) if op == BinaryOp::Mul => {
            let text = dzyga_runtime::strings::repeat(text, *count);
            let text = text.map_err(Fault::of(ErrorKind::Call))?;
            Ok(Value::Str(text.into()))
        }
        (Value::Int(count), Value::Str(_)) if op == BinaryOp::Mul => Err(Fault::new(
            ErrorKind::Type,
            format!(
                "{}, write the string first: `\"...\" * {count}`",
                mismatch(op, left, right)
            ),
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
            Err(Fault::new(
                ErrorKind::Type,
                mismatch(op, left, right) + advice,
            ))
        }
        _ => Err(Fault::new(ErrorKind::Type, mismatch(op, left, right))),
    }
}

pub fn mismatch(op: BinaryOp, left: &Value, right: &Value) -> String {
    let (left, right) = (left.type_name(), right.type_name());
    format!("`{}` does not work with `{left}` and `{right}`", op.text())
}

fn push(array: &Rc<Array>, right: &Value) -> Outcome {
    if array.is_walked() {
        return Err(Fault::new(ErrorKind::ChangedWhileRead, PUSH_IN_WALK));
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
        return Err(Fault::new(ErrorKind::Math, negative_shift(text, n)));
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
    Err(Fault::new(ErrorKind::Overflow, shift_overflow(a, n)))
}

fn ints(op: BinaryOp, a: i64, b: i64) -> Outcome {
    let zero = b == 0 && matches!(op, BinaryOp::Div | BinaryOp::Rem);
    if zero {
        return Err(Fault::new(ErrorKind::ZeroDivision, ZERO_DIVISION));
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
        .ok_or_else(|| Fault::new(ErrorKind::Overflow, int_overflow(a, op.text(), b)))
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
        return Err(Fault::new(ErrorKind::Type, mismatch(op, left, right)));
    }
    if b == 0.0 && matches!(op, BinaryOp::Div | BinaryOp::Rem) {
        return Err(Fault::new(ErrorKind::ZeroDivision, ZERO_DIVISION));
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
            return Err(Fault::new(ErrorKind::Type, mismatch(op, left, right)));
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
        Err(Fault::new(
            ErrorKind::Overflow,
            float_overflow(a, op.text(), b),
        ))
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
            Err(Fault::new(
                ErrorKind::Type,
                format!("the bound of a range is `{ty}`, expected `Int`"),
            ))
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
            "first!",
            "last!",
            "include?",
            "sum",
            "sort",
            "sort_in_place",
            "max",
            "min",
            "max!",
            "min!",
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
        return Err(Fault::new(
            ErrorKind::NoMethod,
            format!("`{ty}` has no method `{name}`{hint}{}", bang_hint(name)),
        ));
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
            .ok_or_else(|| Fault::new(ErrorKind::Overflow, abs_overflow(*n)))?,
        (Value::Float(n), "abs") => Value::Float(n.abs()),
        (Value::Float(n), "to_i") => to_int(n.trunc(), *n, name)?,
        (Value::Float(n), "floor") => to_int(n.floor(), *n, name)?,
        (Value::Float(n), "round") => to_int(n.round(), *n, name)?,
        _ => unreachable!("the name is in `methods`"),
    };
    if args.is_empty() {
        Ok(result)
    } else {
        Err(Fault::new(
            ErrorKind::Call,
            format!("method `{name}` takes no arguments"),
        ))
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
                Ok::<(), Fault>(())
            })?;
            Ok(Value::array(items))
        }
        _ => unreachable!("methods with a key are run by `keys`"),
    }
}

fn check_args(name: &str, args: &[Value], needed: usize) -> Result<(), Fault> {
    if args.len() == needed {
        return Ok(());
    }
    let count = if needed == 0 {
        "takes no arguments"
    } else {
        "takes one argument"
    };
    Err(Fault::new(
        ErrorKind::Call,
        format!("method `{name}` {count}"),
    ))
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
        "first!" | "last!" if items.is_empty() => Err(Fault::no_elements(name)),
        "first!" => edge(items.first()),
        "last!" => edge(items.last()),
        "include?" => unreachable!("`include?` is run by `equal`"),
        "join" => unreachable!("`join` is run by `steps`"),
        "sum" => sum(Value::Int(0), &items),
        _ => unreachable!("the rest is run by `sort`"),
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
        binary(BinaryOp::Add, &sum, item)
            .map_err(|fault| fault.told(|text| format!("`sum`: {text}")))
    })
}

/// An empty list that already has room for this many elements. `None` if there is no memory.
pub fn list(size: usize) -> Option<Vec<Value>> {
    let mut items = Vec::new();
    let enough = size <= MAX_ITEMS && items.try_reserve_exact(size).is_ok();
    enough.then_some(items)
}

pub fn size(count: usize) -> Value {
    Value::Int(i64::try_from(count).expect("memory cannot hold that many elements"))
}

use dzyga_runtime::range::MAX_ITEMS;
/// Big `Int` values lose precision in `Float`, and two different numbers can be equal to the same
/// `Float`. So we compare equal ones once more, now exactly.
pub use dzyga_runtime::range::int_with_float;

/// Starts iterating with `for`. `pair` is two places if they are written without parentheses.
pub fn walk(value: &Value, pair: Option<&str>) -> Result<Walk, Fault> {
    if let Value::Range(range) = value {
        range.check_walk()?;
    }
    match (value, pair) {
        (Value::Array(array), None) => Ok(Walk::array(array)),
        (Value::Set(table), None) | (Value::Hash(table), Some(_)) => Ok(Walk::table(table)),
        (Value::Range(range), None) => Ok(Walk::Range(range.clone())),
        (Value::Range(_), Some(_)) => Err(Fault::new(
            ErrorKind::Type,
            "a range gives one number at a time, the second name in `for` is extra",
        )),
        (Value::Hash(_), None) => Err(Fault::new(
            ErrorKind::Type,
            "`Hash` gives a key and a value together, write `for key, value in`",
        )),
        (Value::Set(_), Some(pair)) => Err(Fault::new(
            ErrorKind::Type,
            format!(
                "`Set` gives one value at a time, unpack a tuple in parentheses: `for ({pair}) in`"
            ),
        )),
        (Value::Array(_), Some(pair)) => Err(Fault::new(
            ErrorKind::Type,
            format!(
                "an array gives one element at a time, unpack a tuple in parentheses: \
             `for ({pair}) in`"
            ),
        )),
        _ => {
            let ty = value.type_name();
            Err(Fault::new(
                ErrorKind::Type,
                format!("`for` iterates over a range, an array, `Hash` or `Set`, found `{ty}`"),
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
        Err(_) => Err(Fault::new(
            ErrorKind::Call,
            format!("`Hash` takes one key in `[]`, got: {given}"),
        )),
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
    let items = items[part.slice(items.len())?].iter().map(Value::copy);
    items.collect::<Result<_, _>>().map(Value::array)
}

pub fn set_index(target: &Value, args: &[Value], value: &Value) -> Result<(), Fault> {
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
    Err(Fault::new(
        ErrorKind::Type,
        format!("expected a tuple with parts: {count}, {problem}{advice}"),
    ))
}

/// The array and the number of an element that it certainly has. `op` is `[]` or `[]=`.
fn element<'a>(target: &'a Value, args: &[Value], op: &str) -> Result<(&'a Array, usize), Fault> {
    let Value::Array(array) = target.inner() else {
        let ty = target.type_name();
        let hint = match target.inner() {
            Value::Tuple(_) => UNPACK,
            _ => "",
        };
        return Err(Fault::new(
            ErrorKind::Type,
            format!("`{op}` does not work with `{ty}`{hint}"),
        ));
    };
    let [index] = args else {
        let given = args.len();
        return Err(Fault::new(
            ErrorKind::Call,
            format!("an array takes one index, got: {given}"),
        ));
    };
    let Value::Int(index) = index else {
        let ty = index.type_name();
        return Err(Fault::new(
            ErrorKind::Type,
            format!("the array index is `{ty}`, expected `Int`"),
        ));
    };
    let size = array.items.borrow().len();
    match usize::try_from(*index) {
        Ok(position) if position < size => Ok((array, position)),
        _ => Err(Fault::new(
            ErrorKind::Index,
            no_element(*index, i64::try_from(size).unwrap_or(i64::MAX)),
        )),
    }
}

/// The value for a place with the written type `Float` or `enum`: an integer from the code
/// becomes a float, and a symbol becomes a variant. `literal` is what is written in the code.
pub fn typed(program: &Program, wanted: Option<Wanted>, value: Value, literal: Literal) -> Outcome {
    match (wanted, literal, &value) {
        (Some(Wanted::Float), Literal::Int, _) => Ok(exact_float(&value)),
        (Some(Wanted::Enum(id)), Literal::Symbol, Value::Symbol(name)) => {
            let variant = program.enums[id]
                .by_symbol(name)
                .map_err(Fault::of(ErrorKind::Type))?;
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
        Err(Fault::new(
            ErrorKind::Overflow,
            int_out_of_range(name, source),
        ))
    }
}

#[cfg(test)]
mod tests {
    use dzyga_ir::{Ty, Types, block_methods, builtin_methods, library_names};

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
            let ready = |with_block| {
                let names = library_names().filter(|_| crate::ready::has_methods(&value));
                names.filter(move |(_, needs)| *needs == with_block)
            };
            let ready = |with_block| ready(with_block).map(|(name, _)| name);
            let mut known = builtin_methods(ty);
            let mut real = methods(&value).to_vec();
            real.extend(ready(false));
            known.sort_unstable();
            real.sort_unstable();
            real.dedup();
            assert_eq!(known, real, "{value:?}");
            let has = |name: &&str| crate::run::block_function(&value, name).is_some();
            let real = ["each", "map", "select"].into_iter().filter(has);
            let mut real: Vec<_> = real.chain(ready(true)).collect();
            let mut known = block_methods(ty);
            known.sort_unstable();
            real.sort_unstable();
            real.dedup();
            assert_eq!(known, real, "{value:?}");
        }
    }
}
