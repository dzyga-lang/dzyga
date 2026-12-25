//! `@memoized`: a table in the object, its key is the list of arguments. Each argument is compared
//! like a key of `Hash`.

use std::rc::Rc;

use dzyga_ir::{Program, Recall, SlotId};

use crate::fault::Fault;
use crate::hash::hash;
use crate::keys::{self, Action};
use crate::run::Called;
use crate::table::{Kind, Table};
use crate::value::{Object, Value};

/// A tuple of one value or `nil`. An error if an argument cannot be a key: the method has not run
/// yet.
pub fn recall(program: &Program, vars: &[Value], recall: &Recall) -> Result<Called, Fault> {
    let object = vars[recall.object].as_object();
    let args: Vec<Value> = recall.args.iter().map(|arg| vars[*arg].clone()).collect();
    for (i, arg) in args.iter().enumerate() {
        let fits = hash(program, arg).map(drop).and_then(|()| {
            let known = object.slot(sample(recall.slot, i));
            known.map_or(Ok(()), |known| {
                keys::same_type(program, Kind::Hash, &known, arg, false)
            })
        });
        fits.map_err(|fault| {
            let (method, param) = (&recall.method, &recall.params[i]);
            fault.told(|problem| {
                format!("`@memoized` cannot compare `{param}` of `{method}`: {problem}")
            })
        })?;
    }
    match table(object, recall.slot) {
        Some(table) => keys::start(program, &table, Value::tuple(args), Action::Find),
        None => Ok(Called::Value(Value::Nil)),
    }
}

pub fn remember(
    program: &Program,
    object: &Rc<Object>,
    slot: SlotId,
    args: Vec<Value>,
    value: Value,
) -> Result<Called, Fault> {
    for (i, arg) in args.iter().enumerate() {
        let slot = sample(slot, i);
        if !matches!(arg, Value::Nil) && object.slot(slot).is_none() {
            object.set_slot(slot, arg.clone());
        }
    }
    let table = table(object, slot).unwrap_or_else(|| {
        let table = Table::new(Kind::Hash);
        object.set_slot(slot, table.clone().value());
        table
    });
    let put = Action::Put {
        value,
        rest: Vec::new(),
        result: Value::Nil,
    };
    keys::start(program, &table, Value::tuple(args), put)
}

fn table(object: &Object, slot: SlotId) -> Option<Rc<Table>> {
    match object.slot(slot)? {
        Value::Hash(table) => Some(table),
        _ => unreachable!("only `remember` writes here"),
    }
}

/// Where the first argument for the parameter `index` is.
fn sample(slot: SlotId, index: usize) -> SlotId {
    SlotId {
        index: slot.index + 1 + index,
        ..slot
    }
}
