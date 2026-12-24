//! `*items` в вызове и в `[ ]` и разбор с `*`: `a, *rest = items`.

use dzyga_ir::{Spread, VarId, Written};

use crate::ops::Outcome;
use crate::value::Value;

/// Сколько аргументов может быть в вызове с `*`. Без предела `f(*(1..n))` с огромным `n` забрал
/// бы всю память.
const MAX_ARGS: usize = 10_000_000;

/// Новый массив из аргументов, которые даёт коллекция. Структуры в нём это копии.
pub fn splat(value: &Value) -> Outcome {
    let size = size(value)?;
    check_size(size)?;
    collect(value, size)
}

/// То же для `*` в `[ ]`: предела для аргументов здесь нет.
pub fn elements(value: &Value) -> Outcome {
    collect(value, size(value)?)
}

/// Сколько элементов даст `*`. Ошибка, если разложить это значение нельзя.
fn size(value: &Value) -> Result<usize, String> {
    Ok(match value.inner() {
        Value::Array(array) => array.items.borrow().len(),
        Value::Tuple(tuple) => tuple.parts.len(),
        Value::Set(table) => table.size(),
        Value::Range(range) => {
            let missing = match (range.start, range.end) {
                (None, _) => "начала",
                (_, None) => "конца",
                _ => return Ok(usize::try_from(range.passes()).unwrap_or(usize::MAX)),
            };
            return Err(format!(
                "у диапазона `{range}` нет {missing}, разложить его через `*` нельзя"
            ));
        }
        other => {
            let ty = other.type_name();
            return Err(format!(
                "после `*` нужен массив, `Set`, диапазон или кортеж, а это `{ty}`"
            ));
        }
    })
}

/// `size` дала `size` для этого же значения.
fn collect(value: &Value, size: usize) -> Outcome {
    let mut items = reserved(size)?;
    match value.inner() {
        Value::Array(array) => copy_all(&array.items.borrow(), &mut items)?,
        Value::Tuple(tuple) => copy_all(&tuple.parts, &mut items)?,
        Value::Set(table) => table.each(|key, _| {
            items.push(key.copy()?);
            Ok::<(), String>(())
        })?,
        Value::Range(range) => {
            for index in 0..range.passes() {
                items.push(range.item(index)?);
            }
        }
        _ => unreachable!("размер есть только у коллекции"),
    }
    Ok(Value::array(items))
}

fn copy_all(from: &[Value], to: &mut Vec<Value>) -> Result<(), String> {
    for item in from {
        to.push(item.copy()?);
    }
    Ok(())
}

/// Пустой список, в котором уже есть место на столько элементов.
fn reserved(size: usize) -> Result<Vec<Value>, String> {
    let mut items = Vec::new();
    match items.try_reserve_exact(size) {
        Ok(()) => Ok(items),
        Err(_) => Err(format!(
            "на массив не хватает памяти, элементов в нём {size}"
        )),
    }
}

/// Один массив из нескольких. Их создали только для этого, поэтому элементы забираем без копий.
pub fn join(vars: &[Value], arrays: &[VarId]) -> Outcome {
    let parts = || {
        arrays.iter().map(|id| match &vars[*id] {
            Value::Array(array) => &array.items,
            _ => unreachable!("части массива с `*` это массивы"),
        })
    };
    let size = parts().map(|items| items.borrow().len()).sum();
    let mut joined = reserved(size)?;
    for items in parts() {
        joined.append(&mut items.borrow_mut());
    }
    Ok(Value::array(joined))
}

/// Подходит ли значение для разбора с `*`, где мест без `*` столько.
pub fn check_parts(value: &Value, count: usize) -> Outcome {
    let (what, given) = match value {
        Value::Array(array) => ("массиве", array.items.borrow().len()),
        Value::Tuple(tuple) => ("кортеже", tuple.parts.len()),
        _ => {
            let ty = value.type_name();
            return Err(format!(
                "с `*` слева от `=` разбирают массив или кортеж, а это `{ty}`"
            ));
        }
    };
    if given < count {
        return Err(format!(
            "слева от `=` нужно значений минимум {count}, а в {what} их {given}"
        ));
    }
    Ok(Value::Nil)
}

/// Копия части. Что она есть, уже проверили `check_tuple` или `check_parts`.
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

/// Новый массив из всех частей, кроме `before` первых и `after` последних.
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
        _ => unreachable!("разбирают массив или кортеж, это уже проверили"),
    }
}

/// Аргументы вызова, где вместо каждого `*items` стоят его элементы, и как они записаны.
pub fn unfold(vars: &[Value], spread: &Spread) -> Result<(Vec<Value>, Written), String> {
    let items = |id: VarId| match &vars[id] {
        Value::Array(array) => array.items.borrow(),
        _ => unreachable!("`Splat` всегда даёт массив"),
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

fn check_size(size: usize) -> Result<(), String> {
    if size <= MAX_ARGS {
        return Ok(());
    }
    Err(format!(
        "слишком много аргументов: {size}, а в вызове с `*` их не больше {MAX_ARGS}"
    ))
}
