//! Methods that everything with `each` has. They are written in Dzyga, see `std/methods.dzg`, and
//! here is what happens around them: arguments, the result and what is taken from Rust.

use dzyga_ir::parallel::PARALLEL_MAP;
use dzyga_ir::{
    Bang, FuncId, Known, LibraryMethod, Program, SUPER_LIBRARY, Ty, library_method, without_super,
};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_runtime::range;

use crate::boundary;
use crate::fault::Fault;
use crate::parallel;
use crate::run::{Called, Frame, MethodCall, accept, items_hint, needs_block, no_args, no_block};
use crate::sort;
use crate::tags;
use crate::value::Value;

/// Adds all elements of the argument.
const APPEND: &str = "append in Rust";
/// Sorts by keys that lie in another array.
const SORT_BY: &str = "sort_by in Rust";

/// The method of the library that this call runs, if the value has none of its own.
pub fn find(program: &Program, receiver: &Value, name: &str, args: usize) -> Option<LibraryMethod> {
    let has_it = match receiver.object() {
        Some(object) => {
            name.starts_with(SUPER_LIBRARY) || program.classes[object.class].has_library(name)
        }
        None => has_methods(receiver.inner()),
    };
    if has_it {
        library_method(name, args)
    } else {
        None
    }
}

/// Whether this is a collection that has all these methods.
pub fn has_methods(receiver: &Value) -> bool {
    matches!(receiver, Value::Array(_) | Value::Set(_) | Value::Range(_))
}

/// What `!` does after such a method.
pub fn bang(name: &str, args: usize) -> Bang {
    match without_super(name) {
        "first" if args == 0 => Bang::Optional,
        "find" | "max" | "min" | "max_by" | "min_by" => Bang::Optional,
        _ => Bang::Useless,
    }
}

/// Starts the method. `!` is already checked.
pub fn call(program: &Program, method: &LibraryMethod, call: MethodCall) -> Result<Called, Fault> {
    let name = without_super(call.name);
    if name == PARALLEL_MAP {
        parallel::check_call(program, &call)?;
    } else if !call.written.labels.is_empty() {
        return Err(Fault::new(
            ErrorKind::Call,
            format!("`{name}` cannot have named arguments"),
        ));
    }
    if method.needs_block && call.block.is_none() {
        return Err(Fault::new(ErrorKind::Call, needs_block(name)));
    }
    if !method.needs_block && call.block.is_some() {
        return Err(Fault::new(ErrorKind::Call, no_block(name)));
    }
    match (method.args, call.args.len()) {
        (need, given) if need == given => {}
        (0, _) => return Err(Fault::new(ErrorKind::Call, no_args(name))),
        (_, 0) if name == "reduce" => {
            return Err(Fault::new(
                ErrorKind::Call,
                "`reduce` needs a value to start with, for example \
                        `items.reduce(0) { |sum, n| sum + n }`",
            ));
        }
        _ => {
            return Err(Fault::new(
                ErrorKind::Call,
                format!("method `{name}` takes one argument"),
            ));
        }
    }
    if let ("first" | "each_slice", [count]) = (name, &call.args[..]) {
        check_number(name, count)?;
    }
    let receiver = call.receiver;
    if let Value::Range(range) = receiver.inner() {
        range.check_start(name)?;
        if matches!(name, "sort" | "max" | "min") {
            return range.best(name).map(Called::Value);
        }
    }
    let hint = match &call.block {
        Some(block) if !matches!(name, "reduce" | "each_with_index" | "each_slice") => {
            items_hint(program, block, receiver.inner())
        }
        _ => String::new(),
    };
    let block = accept(program, method.func, call.block)
        .map_err(|fault| fault.told(|text| format!("{text}{hint}")))?;
    let args = [receiver.clone()].into_iter().chain(call.args).collect();
    let called = Frame::new(program, method.func, args, 0).with_block(block);
    Ok(Called::Frame(Box::new(called)))
}

fn check_number(name: &str, count: &Value) -> Result<(), Fault> {
    match count {
        Value::Int(count) => {
            let checked = range::check_count(name, *count);
            checked.map_err(Fault::of(ErrorKind::Call))
        }
        other => {
            let ty = other.type_name();
            Err(Fault::new(
                ErrorKind::Type,
                format!("method `{name}` expected `Int`, got `{ty}`"),
            ))
        }
    }
}

/// Methods that only the library itself can call.
pub fn from_rust(program: &Program, call: &MethodCall) -> Option<Result<Called, Fault>> {
    let (Value::Array(array), [arg]) = (call.receiver.inner(), &call.args[..]) else {
        return None;
    };
    match (call.name, arg.inner()) {
        (APPEND, Value::Array(added)) => {
            let copies = added.items.borrow().iter().map(Value::copy).collect();
            let copies: Result<Vec<_>, _> = copies;
            Some(copies.map(|copies| {
                array.items.borrow_mut().extend(copies);
                Called::Value(Value::Nil)
            }))
        }
        (APPEND, other) => Some(Err(Fault::new(
            ErrorKind::Type,
            format!(
                "the block for `flat_map` must give an array, but this one gives `{}`",
                other.type_name()
            ),
        ))),
        (SORT_BY, Value::Array(keys)) => Some(sort::by_keys(program, array, keys)),
        _ => None,
    }
}

/// Whether the elements come from a dynamic file: then the types of the program promise nothing.
pub fn is_dynamic(program: &Program, func: FuncId, args: &[Value]) -> bool {
    if !is_method(program, func) {
        return false;
    }
    let object = args.first().and_then(Value::object);
    object.is_some_and(|object| {
        let each = program.classes[object.class].method("each");
        each.is_some_and(|each| program.functions[each.func].is_dynamic)
    })
}

/// Whether the function is one of the methods, not a block inside.
fn is_method(program: &Program, func: FuncId) -> bool {
    func >= Program::FIRST_METHOD
        && Program::is_builtin(func)
        && program.functions[func].outer.is_none()
}

/// The collections a method has just made get the type that ordinary code knows. `check` tells
/// whether to look at the elements.
pub fn claim(
    program: &Program,
    func: FuncId,
    want: Ty,
    value: &Value,
    check: bool,
) -> Result<bool, Fault> {
    if !is_method(program, func) {
        return Ok(false);
    }
    let types = &program.types;
    let want = types.without_nil(want);
    match (&*program.functions[func].name, value, want) {
        (
            "map" | "select" | "reject" | "first" | "to_a" | "flat_map" | "sort" | "sort_by"
            | PARALLEL_MAP,
            Value::Array(_),
            Ty::Array(_),
        ) => claim_array(program, want, value, check).map(|()| true),
        ("partition", Value::Tuple(tuple), Ty::Tuple(id)) => {
            for (part, want) in tuple.parts.iter().zip(&*types.parts(id)) {
                claim_array(program, *want, part, check)?;
            }
            Ok(true)
        }
        ("group_by", Value::Hash(table), Ty::Hash(id)) => {
            let (key, group) = types.pair(id);
            table.each(|found, value| {
                if check && let Some(reason) = boundary::misfit(program, key, found) {
                    return Err(Fault::new(ErrorKind::Type, reason));
                }
                claim_array(program, group, value, check)
            })?;
            tags::mark(program, want, value, None);
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn claim_array(program: &Program, want: Ty, value: &Value, check: bool) -> Result<(), Fault> {
    let (Value::Array(array), Ty::Array(id)) = (value, want) else {
        return Ok(());
    };
    if array.ty.get() != Ty::Never {
        return Ok(());
    }
    if check {
        let item = program.types.item(id);
        for value in &*array.items.borrow() {
            if let Some(reason) = boundary::misfit(program, item, value) {
                return Err(Fault::new(ErrorKind::Type, reason));
            }
        }
    }
    tags::mark(program, want, value, None);
    Ok(())
}

/// The parts of `each_slice` are new arrays too, and the block gets them.
pub fn claim_part(
    program: &Program,
    caller: FuncId,
    called: FuncId,
    args: &[Value],
    env: Option<&Known>,
    check: bool,
) -> Result<(), Fault> {
    let outer = program.functions[caller].outer.unwrap_or(caller);
    if !is_method(program, outer) || &*program.functions[outer].name != "each_slice" {
        return Ok(());
    }
    let function = &program.functions[called];
    // The first variables of a lambda are cells.
    let place = function.cells;
    let (Some(var), Some(part)) = (function.vars.get(place), args.get(place)) else {
        return Ok(());
    };
    let want = tags::resolve(program, var.ty, env);
    claim_array(program, want, part, check).map_err(|fault| {
        let name = var.name.as_deref().unwrap_or("_");
        fault.told(|text| format!("argument `{name}` of the block: {text}"))
    })
}
