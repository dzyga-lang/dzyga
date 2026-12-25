//! `x.send(:name, ...)` and `x.respond_to?(:name)` in dynamic files.

use dzyga_ir::{Bang, Program, SEND, VarId, is_by_name, split_bang};

use crate::extensions;
use crate::run::{Called, Exit, Frame, MethodCall, is_builtin, no_block, usual_bang};
use crate::steps::{Steps, find_name};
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
pub fn call(program: &Program, call: MethodCall) -> Result<Called, String> {
    let mut args = call.args.into_iter();
    let (mut written, mut taken) = (call.written.clone(), 0);
    let mut name = call.name.to_string();
    let mut bang = call.bang;
    let mut is_guarded = false;
    // `x.send(:send, :size)` is allowed too.
    while is_call(program, call.receiver, &name) && name == SEND {
        let first = args.len() > written.labels.len();
        let first = if first { args.next() } else { None };
        let text = name_in(first.as_ref())?;
        let (plain, has_bang) = split_bang(text);
        if !is_plain(plain) {
            let ty = call.receiver.type_name();
            return Err(format!("`{ty}` has no method `{text}`"));
        }
        (name, bang) = (plain.into(), has_bang);
        is_guarded |= bang;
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
        bang,
        args: args.collect(),
        written: &written,
        ..call
    };
    if is_call(program, real.receiver, &name) {
        return responds(program, &real).map(Called::Value);
    }
    if !is_guarded {
        return real.call(program);
    }
    let class = real.receiver.object().map(|object| object.class);
    let method = class.and_then(|class| program.classes[class].method(&name));
    let method = method.or_else(|| extensions::find(program, real.receiver, &name, real.place()));
    let keeps_nil = method.is_some_and(|method| method.bang.keeps_nil());
    let called = match real.call(program)? {
        Called::Frame(called) => called,
        Called::Value(Value::Nil) if !keeps_nil => return Err(got_nil(&name)),
        value => return Ok(value),
    };
    let steps = Steps::Bang {
        call: Some(called),
        name,
        keeps_nil,
    };
    Ok(Called::Frame(Box::new(Frame::steps(steps))))
}

/// Why an exit from a call with `!` stops the program. `call` is the number of this call.
pub fn stopped(program: &Program, steps: &Steps, exit: &Exit, call: usize) -> Option<String> {
    let Steps::Bang {
        name, keeps_nil, ..
    } = steps
    else {
        return None;
    };
    match exit {
        Exit::Raise(Value::Error(error), _) => Some(error.title(program)),
        // `break` from the block of this call.
        Exit::Result {
            last,
            value: Value::Nil,
        } if *last == call && !keeps_nil => Some(got_nil(name)),
        _ => None,
    }
}

/// The error of `name!` that has given `nil`.
pub fn got_nil(name: &str) -> String {
    dzyga_runtime::got_nil(&format!("{name}!"))
}

/// The text of the first argument.
fn name_in(first: Option<&Value>) -> Result<&str, String> {
    let need = "the first argument of `send` must be the name of a method: `x.send(:name)`";
    match first.map(Value::inner) {
        Some(Value::Symbol(name)) => Ok(name),
        Some(Value::Str(name)) => Ok(name),
        Some(other) => Err(format!("{need}, found `{}`", other.type_name())),
        None => Err(need.into()),
    }
}

/// Operators and setters are methods too, but they are not called through a dot.
fn is_plain(name: &str) -> bool {
    let name = name.strip_suffix('?').unwrap_or(name);
    !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// The result of `x.respond_to?(:name)`.
fn responds(program: &Program, call: &MethodCall) -> Result<Value, String> {
    let title = call.name;
    if call.bang {
        Bang::Useless.check(title)?;
    }
    if call.block.is_some() {
        return Err(no_block(title));
    }
    let name = match (&call.args[..], &call.written.labels[..]) {
        ([Value::Symbol(name)], []) => name,
        ([Value::Str(name)], []) => name,
        _ => {
            return Err(format!(
                "`{title}` needs one argument, the name of a method: `x.{title}(:name)`"
            ));
        }
    };
    let (name, has_bang) = split_bang(name);
    let bang = if !is_plain(name) {
        None
    } else if is_call(program, call.receiver, name) {
        // The result can be anything, so `!` has a meaning.
        Some(if name == SEND {
            Bang::Optional
        } else {
            Bang::Useless
        })
    } else if let Some(object) = call.receiver.object() {
        find_name(program, object, name, (call.class, call.package))
    } else {
        let receiver = call.receiver.inner();
        let is_lambda = matches!((receiver, name), (Value::Lambda(_), "call"));
        let is_known = is_lambda || is_builtin(receiver, name);
        is_known.then(|| usual_bang(receiver, name, 0))
    };
    let bang = bang.or_else(|| {
        let method = extensions::find(program, call.receiver, name, call.place())?;
        Some(method.bang)
    });
    Ok(Value::Bool(
        bang.is_some_and(|bang| !has_bang || bang != Bang::Useless),
    ))
}
