//! What the arguments for `borrow` are checked for when a call starts. In a dynamic file nobody has
//! checked them before, and a struct must come from there as the place where it lies and not as a
//! copy.

use std::rc::Rc;

use dzyga_ir::borrow::{rivals, same_twice};
use dzyga_ir::{Borrow, FuncId, Function, InstrKind, MethodParam, Program, Ty, VarId, Written};
use dzyga_runtime::error_kind::ErrorKind;

use crate::boundary::title;
use crate::extensions;
use crate::fault::Fault;
use crate::run::Frame;
use crate::value::Value;

/// One array, hash or set cannot come to two parameters with `borrow` if one of them can change it.
/// Types cannot see that two variables have the same one.
#[inline(always)]
pub fn check_shared(program: &Program, func: FuncId, vars: &[Value]) -> Result<(), Fault> {
    if program.functions[func].borrows.len() < 2 {
        return Ok(());
    }
    check_pairs(program, func, vars, same_collection)
}

/// Whether `check_shared` has something to say.
#[inline(always)]
pub fn are_shared(function: &Function, vars: &[Value]) -> bool {
    function.borrows.len() > 1
        && rivals(function).any(|(a, b)| same_collection(&vars[a], &vars[b]).is_some())
}

#[inline(never)]
fn check_pairs(
    program: &Program,
    func: FuncId,
    vars: &[Value],
    same: fn(&Value, &Value) -> Option<&'static str>,
) -> Result<(), Fault> {
    let function = &program.functions[func];
    // The code of a default value gets the arguments before it, and the call itself is still ahead.
    if function.is_default {
        return Ok(());
    }
    for (first, second) in rivals(function) {
        if let Some(how) = same(&vars[first], &vars[second]) {
            let text = same_twice(program, func, (first, second), how);
            return Err(Fault::new(ErrorKind::Borrow, text));
        }
    }
    Ok(())
}

/// Structs that come from a dynamic file: one given to `borrow mut` must have a place, and nobody
/// can use it in another parameter.
pub fn check(program: &Program, func: FuncId, vars: &[Value]) -> Result<(), Fault> {
    let function = &program.functions[func];
    for (id, kind) in &function.borrows {
        if *kind == Borrow::Mut
            && matches!(vars[*id].inner(), Value::Struct(_))
            && let Some(lock) = vars[*id].lock()
        {
            return Err(Fault::new(
                ErrorKind::ReadOnly,
                format!(
                    "`{}` of {} is `borrow mut`, but the struct cannot be changed: {}",
                    function.vars[*id].name.as_deref().unwrap_or("_"),
                    title(program, func),
                    lock.reason(program)
                ),
            ));
        }
    }
    check_pairs(program, func, vars, same_struct)
}

fn same_collection(first: &Value, second: &Value) -> Option<&'static str> {
    match (first.inner(), second.inner()) {
        (Value::Array(a), Value::Array(b)) if Rc::ptr_eq(a, b) => Some("the same array"),
        (Value::Hash(a), Value::Hash(b)) if Rc::ptr_eq(a, b) => Some("the same hash"),
        (Value::Set(a), Value::Set(b)) if Rc::ptr_eq(a, b) => Some("the same set"),
        _ => None,
    }
}

/// One struct twice, or a struct and something it lies in.
fn same_struct(first: &Value, second: &Value) -> Option<&'static str> {
    match (first.inner(), second.inner()) {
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
