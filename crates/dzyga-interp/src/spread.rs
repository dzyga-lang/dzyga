//! `*items` в вызове: элементы коллекции становятся аргументами.

use dzyga_ir::{Spread, VarId, Written};

use crate::ops::Outcome;
use crate::value::Value;

/// Сколько аргументов может быть в вызове с `*`. Без предела `f(*(1..n))` с огромным `n` забрал
/// бы всю память.
const MAX_ARGS: usize = 10_000_000;

/// Новый массив из элементов коллекции. Структуры в нём это копии.
pub fn splat(value: &Value) -> Outcome {
    let mut items = Vec::new();
    match value.inner() {
        Value::Array(array) => {
            let array = array.items.borrow();
            check_size(array.len())?;
            items = array.iter().map(Value::copy).collect::<Result<_, _>>()?;
        }
        Value::Tuple(tuple) => {
            items = tuple
                .parts
                .iter()
                .map(Value::copy)
                .collect::<Result<_, _>>()?;
        }
        Value::Set(table) => {
            check_size(table.size())?;
            table.each(|key, _| {
                items.push(key.copy()?);
                Ok::<(), String>(())
            })?;
        }
        Value::Range(range) => {
            if range.end.is_none() {
                return Err(format!(
                    "у диапазона `{range}` нет конца, разложить его через `*` нельзя"
                ));
            }
            let size = usize::try_from(range.passes()).unwrap_or(usize::MAX);
            check_size(size)?;
            items = (0..range.passes())
                .map(|index| range.item(index))
                .collect::<Result<_, _>>()?;
        }
        other => {
            let ty = other.type_name();
            return Err(format!(
                "после `*` нужен массив, `Set`, диапазон или кортеж, а это `{ty}`"
            ));
        }
    }
    Ok(Value::array(items))
}

/// Аргументы вызова, где вместо каждого `*items` стоят его элементы, и как они записаны.
pub fn unfold(vars: &[Value], spread: &Spread) -> Result<(Vec<Value>, Written), String> {
    let elements = |id: VarId| match &vars[id] {
        Value::Array(array) => array.items.borrow(),
        _ => unreachable!("`Splat` всегда даёт массив"),
    };
    let splats = spread
        .splats
        .iter()
        .map(|i| elements(spread.args[*i]).len());
    let size = splats.sum::<usize>() + spread.args.len() - spread.splats.len();
    check_size(size)?;
    let mut args = Vec::with_capacity(size);
    let mut written = Written {
        labels: spread.written.labels.clone(),
        ..Written::default()
    };
    for (i, id) in spread.args.iter().enumerate() {
        if spread.splats.contains(&i) {
            args.extend(elements(*id).iter().cloned());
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
