//! `*items` in a call and in `[ ]`, and unpacking with `*`: `a, *rest = items`.

use dzyga_ir::{Spread, VarId, Written};
use dzyga_runtime::error_kind::ErrorKind;

use crate::fault::Fault;
use crate::ops::{self, Outcome};
use crate::value::Value;

/// How many arguments a call with `*` can have. Without a limit `f(*(1..n))` with a huge `n` would
/// take all the memory.
const MAX_ARGS: usize = 10_000_000;

/// A new array of the arguments that the collection gives. Structs in it are copies.
pub fn splat(value: &Value) -> Outcome {
    let size = size(value)?;
    check_size(size)?;
    collect(value, size)
}

/// The same for `*` in `[ ]`: the limit for arguments does not apply here.
pub fn elements(value: &Value) -> Outcome {
    collect(value, size(value)?)
}

/// How many elements `*` will give. An error if this value cannot be spread.
fn size(value: &Value) -> Result<usize, Fault> {
    Ok(match value.inner() {
        Value::Array(array) => array.items.borrow().len(),
        Value::Tuple(tuple) => tuple.parts.len(),
        Value::Set(table) => table.size(),
        Value::Range(range) => {
            let missing = match (range.start, range.end) {
                (None, _) => "start",
                (_, None) => "end",
                _ => return Ok(usize::try_from(range.passes()).unwrap_or(usize::MAX)),
            };
            return Err(Fault::new(
                ErrorKind::Call,
                format!("range `{range}` has no {missing}, it cannot be spread with `*`"),
            ));
        }
        other => {
            let ty = other.type_name();
            return Err(Fault::new(
                ErrorKind::Type,
                format!("expected an array, `Set`, a range or a tuple after `*`, found `{ty}`"),
            ));
        }
    })
}

/// `size` gave `size` for this same value.
fn collect(value: &Value, size: usize) -> Outcome {
    let mut items = reserved(size)?;
    match value.inner() {
        Value::Array(array) => copy_all(&array.items.borrow(), &mut items)?,
        Value::Tuple(tuple) => copy_all(&tuple.parts, &mut items)?,
        Value::Set(table) => table.each(|key, _| {
            items.push(key.copy()?);
            Ok::<(), Fault>(())
        })?,
        Value::Range(range) => {
            for index in 0..range.passes() {
                items.push(range.item(index)?);
            }
        }
        _ => unreachable!("only a collection has a size"),
    }
    Ok(Value::array(items))
}

fn copy_all(from: &[Value], to: &mut Vec<Value>) -> Result<(), Fault> {
    for item in from {
        to.push(item.copy()?);
    }
    Ok(())
}

/// An empty list that already has room for this many elements.
fn reserved(size: usize) -> Result<Vec<Value>, Fault> {
    ops::list(size).ok_or_else(|| {
        let text = format!("not enough memory for an array, its size is {size}");
        Fault::last(text)
    })
}

/// One array out of several. They were created only for this, so we take the elements without
/// copying.
pub fn join(vars: &[Value], arrays: &[VarId]) -> Outcome {
    let parts = || {
        arrays.iter().map(|id| match &vars[*id] {
            Value::Array(array) => &array.items,
            _ => unreachable!("the parts of an array with `*` are arrays"),
        })
    };
    let size = parts().map(|items| items.borrow().len()).sum();
    let mut joined = reserved(size)?;
    for items in parts() {
        joined.append(&mut items.borrow_mut());
    }
    Ok(Value::array(joined))
}

/// Whether the value fits unpacking with `*` where this many places have no `*`.
pub fn check_parts(value: &Value, count: usize) -> Outcome {
    let (what, given) = match value {
        Value::Array(array) => ("array", array.items.borrow().len()),
        Value::Tuple(tuple) => ("tuple", tuple.parts.len()),
        _ => {
            let ty = value.type_name();
            return Err(Fault::new(
                ErrorKind::Type,
                format!(
                    "expected an array or a tuple to unpack with `*` on the left of `=`, found `{ty}`"
                ),
            ));
        }
    };
    if given < count {
        return Err(Fault::new(
            ErrorKind::Type,
            format!(
                "the left side of `=` needs at least this many values: {count}, the {what} has: {given}"
            ),
        ));
    }
    Ok(Value::Nil)
}

/// A copy of a part. `check_tuple` or `check_parts` has already checked that it exists.
pub fn part(value: &Value, index: usize, from_end: bool) -> Outcome {
    with_parts(value, |parts| {
        let index = if from_end {
            parts.len() - 1 - index
        } else {
            index
        };
        parts[index].copy()
    })
}

/// A new array of all parts except the `before` first and the `after` last ones.
pub fn rest(value: &Value, before: usize, after: usize) -> Outcome {
    with_parts(value, |parts| {
        let parts = &parts[before..parts.len() - after];
        let mut items = reserved(parts.len())?;
        copy_all(parts, &mut items)?;
        Ok(Value::array(items))
    })
}

fn with_parts(value: &Value, read: impl FnOnce(&[Value]) -> Outcome) -> Outcome {
    match value {
        Value::Array(array) => read(&array.items.borrow()),
        Value::Tuple(tuple) => read(&tuple.parts),
        _ => unreachable!("only an array or a tuple is unpacked, this is already checked"),
    }
}

/// The arguments of a call where each `*items` is replaced with its elements, and how they are
/// written.
pub fn unfold(vars: &[Value], spread: &Spread) -> Result<(Vec<Value>, Written), Fault> {
    let items = |id: VarId| match &vars[id] {
        Value::Array(array) => array.items.borrow(),
        _ => unreachable!("`Splat` always gives an array"),
    };
    let splats = spread.splats.iter().map(|i| items(spread.args[*i]).len());
    let size = splats.sum::<usize>() + spread.args.len() - spread.splats.len();
    check_size(size)?;
    let mut args = Vec::with_capacity(size);
    let mut written = Written {
        labels: spread.written.labels.clone(),
        ..Written::default()
    };
    for (i, id) in spread.args.iter().enumerate() {
        if spread.splats.contains(&i) {
            args.extend(items(*id).iter().cloned());
        } else {
            written.add(args.len(), spread.written.literal(i));
            args.push(vars[*id].clone());
        }
    }
    Ok((args, written))
}

fn check_size(size: usize) -> Result<(), Fault> {
    if size <= MAX_ARGS {
        return Ok(());
    }
    Err(Fault::new(
        ErrorKind::Call,
        format!("too many arguments: {size}, a call with `*` can have at most {MAX_ARGS}"),
    ))
}
