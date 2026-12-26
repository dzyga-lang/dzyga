//! `borrow` in calls from dynamic files. Nobody has checked them, so it is done here, and a struct
//! must come as the place where it lies and not as a copy.

use std::rc::Rc;

use dzyga_ir::{Borrow, FuncId, InstrKind, MethodParam, Program, Ty, VarId, Written};
use dzyga_runtime::error_kind::ErrorKind;

use crate::boundary::title;
use crate::extensions;
use crate::fault::Fault;
use crate::run::Frame;
use crate::value::Value;

/// Nobody can use a value that is given to `borrow mut` in another parameter, and a struct given
/// there must have a place.
pub fn check(program: &Program, func: FuncId, vars: &[Value]) -> Result<(), Fault> {
    let function = &program.functions[func];
    let name = |id: usize| function.vars[id].name.as_deref().unwrap_or("_");
    for (i, (first, kind)) in function.borrows.iter().enumerate() {
        if *kind == Borrow::Mut
            && matches!(vars[*first].inner(), Value::Struct(_))
            && let Some(lock) = vars[*first].lock()
        {
            return Err(Fault::new(
                ErrorKind::ReadOnly,
                format!(
                    "`{}` of {} is `borrow mut`, but the struct cannot be changed: {}",
                    name(*first),
                    title(program, func),
                    lock.reason(program)
                ),
            ));
        }
        for (second, other) in &function.borrows[i + 1..] {
            if *kind != Borrow::Mut && *other != Borrow::Mut {
                continue;
            }
            let Some(how) = same(&vars[*first], &vars[*second]) else {
                continue;
            };
            return Err(Fault::new(
                ErrorKind::Call,
                format!(
                    "`{}` and `{}` of {} are {how}, but one of them is `borrow mut`",
                    name(*first),
                    name(*second),
                    title(program, func)
                ),
            ));
        }
    }
    Ok(())
}

/// What two arguments have in common, if they are one value or one of them lies in the other.
fn same(first: &Value, second: &Value) -> Option<&'static str> {
    match (first.inner(), second.inner()) {
        (Value::Array(a), Value::Array(b)) if Rc::ptr_eq(a, b) => Some("the same array"),
        (Value::Hash(a), Value::Hash(b)) if Rc::ptr_eq(a, b) => Some("the same hash"),
        (Value::Set(a), Value::Set(b)) if Rc::ptr_eq(a, b) => Some("the same set"),
        (Value::Struct(a), Value::Struct(b)) if Rc::ptr_eq(a, b) => Some("the same struct"),
        (a, b) if has_struct(a, b) || has_struct(b, a) => Some("a value and a part of it"),
        _ => None,
    }
}

/// Whether this struct lies in the struct or in the collection.
fn has_struct(whole: &Value, part: &Value) -> bool {
    if !matches!(part, Value::Struct(_)) {
        return false;
    }
    match whole {
        Value::Struct(_) => whole.has(part),
        Value::Array(array) => array.items.borrow().iter().any(|item| item.has(part)),
        Value::Hash(table) => {
            let found = table.each(|_, value| if value.has(part) { Err(()) } else { Ok(()) });
            found.is_err()
        }
        _ => false,
    }
}

/// The place for the only argument of an operator or a setter in a dynamic file.
pub fn lend_one(
    program: &Program,
    frame: &Frame,
    method: (&Value, &str),
    arg: VarId,
) -> Option<Value> {
    if !frame.is_dynamic || !matches!(frame.vars[arg], Value::Struct(_)) {
        return None;
    }
    let mut value = [frame.vars[arg].clone()];
    let written = Written::default();
    lend(program, frame, method, &[arg], &written, &mut value);
    let [value] = value;
    Some(value)
}

/// Gives the places of structs to a method that borrows them. Before the call the method is not
/// known, so its arguments are copies, and the code reads each one from the place.
pub fn lend(
    program: &Program,
    frame: &Frame,
    (receiver, name): (&Value, &str),
    args: &[VarId],
    written: &Written,
    values: &mut [Value],
) {
    if !values.iter().any(|value| matches!(value, Value::Struct(_))) {
        return;
    }
    let function = &program.functions[frame.func];
    let own = receiver.object();
    let own = own.and_then(|object| program.classes[object.class].method(name));
    let place = (function.class, function.file, &function.package);
    let method = own.or_else(|| extensions::find(program, receiver, name, place));
    let Some(method) = method.filter(|method| method.params.iter().any(is_lent)) else {
        return;
    };
    let unnamed = args.len() - written.labels.len();
    for (i, arg) in args.iter().enumerate() {
        let param = match i.checked_sub(unnamed) {
            Some(label) => {
                let label = &written.labels[label];
                method.params.iter().find(|param| param.name == *label)
            }
            None => method.params.get(i),
        };
        if !param.is_some_and(is_lent) {
            continue;
        }
        let mut instrs = function.blocks.iter().flat_map(|block| &block.instrs);
        let made = instrs.find(|instr| instr.target == *arg);
        if let Some(InstrKind::Copy(from)) = made.map(|instr| &instr.kind)
            && let place @ Value::Place(_) = &frame.vars[*from]
        {
            values[i] = place.clone();
        }
    }
}

fn is_lent(param: &MethodParam) -> bool {
    param.borrow.is_some() && matches!(param.ty, Ty::Struct(_))
}
