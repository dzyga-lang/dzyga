//! `x.send(:name, ...)` and `x.respond_to?(:name)` in dynamic files.

use dzyga_ir::{Program, SEND, VarId, is_by_name};
use dzyga_runtime::error_kind::ErrorKind;

use crate::extensions;
use crate::fault::Fault;
use crate::run::{Called, MethodCall, is_builtin, no_block};
use crate::steps::has_name;
use crate::value::Value;

/// Whether this is a call of `send` or `respond_to?` and the object has nothing own with this name.
pub fn is_call(program: &Program, receiver: &Value, name: &str) -> bool {
    is_by_name(name)
        && receiver.object().is_none_or(|object| {
            let class = &program.classes[object.class];
            class.method(name).is_none() && class.field(name).is_none()
        })
}

/// The name of the method that a call of something built-in has run.
pub fn real<'a>(name: &'a str, args: &[VarId], vars: &'a [Value]) -> &'a str {
    let names = args.iter().map_while(|arg| name_in(Some(&vars[*arg])).ok());
    [name]
        .into_iter()
        .chain(names)
        .find(|name| *name != SEND)
        .unwrap_or(name)
}

/// Runs a call for which `is_call` is true.
pub fn call(program: &Program, call: MethodCall) -> Result<Called, Fault> {
    let mut args = call.args.into_iter();
    let (mut written, mut taken) = (call.written.clone(), 0);
    let mut name = call.name.to_string();
    // `x.send(:send, :size)` is allowed too.
    while is_call(program, call.receiver, &name) && name == SEND {
        let first = args.len() > written.labels.len();
        let first = if first { args.next() } else { None };
        let text = name_in(first.as_ref())?;
        if !is_plain(text) {
            let ty = call.receiver.type_name();
            return Err(Fault::new(
                ErrorKind::NoMethod,
                format!("`{ty}` has no method `{text}`"),
            ));
        }
        name = text.into();
        taken += 1;
    }
    let shift = |places: &mut Vec<usize>| {
        places.retain_mut(|place| {
            let is_left = *place >= taken;
            *place = place.saturating_sub(taken);
            is_left
        });
    };
    shift(&mut written.ints);
    shift(&mut written.symbols);
    let real = MethodCall {
        name: &name,
        args: args.collect(),
        written: &written,
        ..call
    };
    if is_call(program, real.receiver, &name) {
        return responds(program, &real).map(Called::Value);
    }
    real.call(program)
}

/// The text of the first argument.
fn name_in(first: Option<&Value>) -> Result<&str, Fault> {
    let need = "the first argument of `send` must be the name of a method: `x.send(:name)`";
    match first.map(Value::inner) {
        Some(Value::Symbol(name)) => Ok(name),
        Some(Value::Str(name)) => Ok(name),
        Some(other) => Err(Fault::new(
            ErrorKind::Type,
            format!("{need}, found `{}`", other.type_name()),
        )),
        None => Err(Fault::new(ErrorKind::Call, need)),
    }
}

/// Operators and setters are methods too, but they are not called through a dot.
fn is_plain(name: &str) -> bool {
    let name = name.strip_suffix(['?', '!']).unwrap_or(name);
    !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// The result of `x.respond_to?(:name)`.
fn responds(program: &Program, call: &MethodCall) -> Result<Value, Fault> {
    let title = call.name;
    if call.block.is_some() {
        return Err(Fault::new(ErrorKind::Call, no_block(title)));
    }
    let name = match (&call.args[..], &call.written.labels[..]) {
        ([Value::Symbol(name)], []) => name,
        ([Value::Str(name)], []) => name,
        _ => {
            return Err(Fault::new(
                ErrorKind::Call,
                format!("`{title}` needs one argument, the name of a method: `x.{title}(:name)`"),
            ));
        }
    };
    let has_it = if !is_plain(name) {
        false
    } else if is_call(program, call.receiver, name) {
        true
    } else if let Some(object) = call.receiver.object() {
        has_name(program, object, name, (call.class, call.package))
    } else {
        let receiver = call.receiver.inner();
        matches!((receiver, &**name), (Value::Lambda(_), "call")) || is_builtin(receiver, name)
    };
    let has_it = has_it || extensions::find(program, call.receiver, name, call.place()).is_some();
    Ok(Value::Bool(has_it))
}
