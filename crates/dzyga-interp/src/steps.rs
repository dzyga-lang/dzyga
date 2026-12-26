//! Names after a dot and operators of objects and structs, and the text of values. They may need
//! several calls of program code: a service call on the interpreter stack runs them one by one.

use std::rc::Rc;

use dzyga_ir::{
    ASYNC, Access, Bang, BinaryOp, Class, ClassId, Field, FieldId, FuncId, Function, Literal,
    Method, MethodParam, Program, WITHIN, Written, closed_hook, is_hook, missing_argument,
    rest_by_name,
};
use dzyga_runtime::error_kind::ErrorKind;

use crate::actors::Serving;
use crate::assert::Failed;
use crate::boundary;
use crate::contracts::Guard;
use crate::debugger::Asking;
use crate::equal::{Search, equal};
use crate::extensions;
use crate::falls::{Restart, Start};
use crate::fault::Fault;
use crate::futures::{Limited, Post, Turn, Wait};
use crate::hash::Mixer;
use crate::json::Building;
use crate::keys::{self, Action, Keys};
use crate::lazy;
use crate::ops;
use crate::ready;
use crate::run::Publish;
use crate::run::{Called, Frame, MethodCall, Passed, Step, accept, needs_block, no_block, read};
use crate::sort::Sorting;
use crate::stopping::Stopping;
use crate::strings;
use crate::timeouts::{self, Address, Limit};
use crate::value::{Array, Lock, Object, Piece, Printing, Value};

/// A service call: what is ready and what is left.
pub enum Steps {
    /// Computes the default values of parameters and calls the method.
    Method {
        func: FuncId,
        /// `self` and the ready arguments.
        ready: Vec<Value>,
        /// The other parameters in reverse order.
        rest: Vec<Param>,
        passed: Option<Passed>,
        /// Whether we are waiting for a default value.
        waits: bool,
    },
    /// Calls the own `to_s` methods and joins the text.
    Text {
        text: String,
        rest: std::vec::IntoIter<Piece>,
        /// The class whose `to_s` is running now, and the objects around it.
        waits: Option<(ClassId, Printing)>,
    },
    /// Calls the own `==` methods.
    Equal(Search),
    /// Calls the own `hash` methods.
    Hash(Mixer),
    /// Looks up a key in `Hash` or `Set`.
    Keys(Keys),
    /// Calls the own `<=>` and turns its result into the result of `<` and other comparisons.
    Order {
        /// `None` when it has already been called.
        call: Option<Box<Frame>>,
        class: ClassId,
        op: BinaryOp,
    },
    /// Calls the own `<=>` methods to put elements in order.
    Sort {
        /// The first call, until it is made.
        first: Option<Box<Frame>>,
        sorting: Sorting,
    },
    /// Writes the fields of the copy for `with`.
    With {
        copy: Rc<Object>,
        /// In reverse order.
        rest: Vec<(FieldId, Value)>,
    },
    /// Calls a method with `!` whose name is known only now.
    Bang {
        /// `None` when it has already been called.
        call: Option<Box<Frame>>,
        name: String,
        /// Whether `nil` is allowed.
        keeps_nil: bool,
    },
    /// An actor processes a message.
    Serve(Serving),
    /// The program is stopped at a `debugger`: runs what is typed there.
    Debug(Asking),
    /// Builds the text of a failed `assert`.
    Assert(Failed),
    /// Checks `invariant` after the method above it.
    Guard(Guard),
    /// Creates an actor.
    Start(Start),
    /// Starts fallen actors again.
    Restart(Restart),
    /// Sends a message that nobody waits for yet.
    Post(Post),
    /// Sends an event to those who listen to it.
    Publish(Publish),
    /// Waits for the answer: `await`.
    Wait(Wait),
    /// Calls a method with its own time to wait.
    Limited(Limited),
    /// Waits until an actor has taken its earlier messages.
    Turn(Turn),
    /// Waits until all actors have taken all messages. Has the value of the code that has ended.
    Finish(Option<Value>),
    /// Stops the actors.
    Stopping(Stopping),
    /// Creates what `JSON.parse` has read.
    Json {
        /// The first call, until it is made.
        first: Option<Box<Frame>>,
        building: Box<Building>,
    },
}

/// Where to take the value of a parameter from.
pub enum Param {
    Given(Value),
    /// The function of the default value.
    Default(FuncId),
}

impl Steps {
    /// `result` is the result of the previous step.
    pub fn next(&mut self, program: &Program, result: Value) -> Result<Step, Fault> {
        match self {
            Self::Debug(_) => unreachable!("`ask` drives it"),
            Self::Serve(_) => unreachable!("`go_on` sends the answer itself"),
            Self::Guard(_) => unreachable!("`go_on` starts the checks itself"),
            Self::Restart(_) => unreachable!("`go_on` starts the actors itself"),
            Self::Stopping(_) => unreachable!("`go_on` stops the actors itself"),
            Self::Publish(_)
            | Self::Post(_)
            | Self::Wait(_)
            | Self::Limited(_)
            | Self::Turn(_)
            | Self::Finish(_) => {
                unreachable!("`go_on` looks at the queues itself")
            }
            Self::Start(start) => start.next(program, result),
            Self::Method {
                func,
                ready,
                rest,
                passed,
                waits,
            } => {
                if std::mem::take(waits) {
                    ready.push(result);
                }
                while let Some(param) = rest.pop() {
                    match param {
                        Param::Given(value) => ready.push(value),
                        Param::Default(default) => {
                            *waits = true;
                            let called = Frame::new(program, default, ready.clone(), 0);
                            return Ok(Step::Call(Box::new(called)));
                        }
                    }
                }
                let called = Frame::new(program, *func, std::mem::take(ready), 0);
                Ok(Step::Last(Box::new(called.with_block(passed.take()))))
            }
            Self::Text { text, rest, waits } => {
                if let Some((class, _)) = waits.take() {
                    let Value::Str(part) = result else {
                        return Err(not_text(&program.classes[class], &result));
                    };
                    text.push_str(&part);
                }
                for piece in rest.by_ref() {
                    match piece {
                        Piece::Text(part) => text.push_str(&part),
                        Piece::Object(object, around) => {
                            let class = object.as_object().class;
                            let to_s = program.classes[class].method("to_s");
                            let to_s = to_s.expect("there is an own `to_s` here");
                            *waits = Some((class, Printing::new(around)));
                            let args = vec![object];
                            let called = Frame::new(program, to_s.func, args, 0);
                            return Ok(Step::Call(Box::new(called)));
                        }
                    }
                }
                Ok(Step::Done(Value::Str(std::mem::take(text).into())))
            }
            Self::Equal(search) => search.next(program, &result),
            Self::Hash(mixer) => mixer.next(program, &result),
            Self::Keys(keys) => keys.next(program, result),
            Self::Order { call, class, op } => {
                if let Some(call) = call.take() {
                    return Ok(Step::Call(call));
                }
                let Value::Int(order) = result else {
                    let (class, ty) = (program.classes[*class].title(), result.type_name());
                    return Err(Fault::new(
                        ErrorKind::Type,
                        format!("`<=>` of {class} returned `{ty}`, expected `Int`"),
                    ));
                };
                Ok(Step::Done(if *op == BinaryOp::Compare {
                    result
                } else {
                    Value::Bool(ops::compare(*op, Some(order.cmp(&0))))
                }))
            }
            Self::Sort { first, sorting } => match first.take() {
                Some(call) => Ok(Step::Call(call)),
                None => sorting.next(program, &result),
            },
            Self::With { copy, rest } => {
                let class = &program.classes[copy.class];
                while let Some((field, value)) = rest.pop() {
                    let Some(setter) = class.setter(&class.fields[field].name) else {
                        copy.set(field, value);
                        continue;
                    };
                    let args = vec![Value::Struct(copy.clone()).at(None), value];
                    let called = Frame::new(program, setter.func, args, 0);
                    return Ok(Step::Call(Box::new(called)));
                }
                Ok(Step::Done(Value::Struct(copy.clone())))
            }
            Self::Bang {
                call,
                name,
                keeps_nil,
            } => match (call.take(), result) {
                (Some(call), _) => Ok(Step::Call(call)),
                (None, Value::Nil) if !*keeps_nil => Err(Fault::got_nil(name, true)),
                (None, value) => Ok(Step::Done(value)),
            },
            Self::Assert(failed) => failed.next(program, result),
            Self::Json { first, building } => match first.take() {
                Some(call) => Ok(Step::Call(call)),
                None => building.next(program, result),
            },
        }
    }
}

/// The value as a string for output.
pub fn text(program: &Program, value: &Value) -> Result<Called, Fault> {
    if let Value::Str(_) = value {
        return Ok(Called::Value(value.clone()));
    }
    into_text(value.text(program)?)
}

/// The value as it looks inside an array.
pub fn shown(program: &Program, value: &Value) -> Result<Called, Fault> {
    into_text(value.code_text(program)?)
}

/// The usual look of an object, even if it has its own `to_s`.
pub fn plain(program: &Program, value: &Value) -> Result<Called, Fault> {
    into_text(value.plain_text(program)?)
}

/// `items.join(separator)`. The elements look as in `#{}`. All the pieces are ready before the
/// first own `to_s` runs, so it can change the array.
pub fn join(program: &Program, array: &Array, args: &[Value]) -> Result<Called, Fault> {
    strings::check_count("join", args.len(), 0, 1)?;
    let separator = match args {
        [separator] => strings::string("join", separator)?,
        _ => "",
    };
    let items = array.items.borrow();
    if items.iter().any(|item| matches!(item, Value::Array(_))) {
        return Err(Fault::new(ErrorKind::Type, dzyga_runtime::ARRAY_IN_JOIN));
    }
    let mut pieces = Vec::new();
    let mut text = String::new();
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            text.push_str(separator);
        }
        for piece in item.text(program)? {
            match piece {
                Piece::Text(part) => text.push_str(&part),
                Piece::Object(..) => {
                    pieces.push(Piece::Text(std::mem::take(&mut text)));
                    pieces.push(piece);
                }
            }
        }
    }
    pieces.push(Piece::Text(text));
    into_text(pieces)
}

fn into_text(mut pieces: Vec<Piece>) -> Result<Called, Fault> {
    if let [Piece::Text(text)] = pieces.as_mut_slice() {
        return Ok(Called::Value(Value::Str(std::mem::take(text).into())));
    }
    let steps = Steps::Text {
        text: String::new(),
        rest: pieces.into_iter(),
        waits: None,
    };
    Ok(Called::Frame(Box::new(Frame::steps(steps))))
}

/// `object.name(...)`: a method, a getter or the field itself.
pub fn call_method(
    program: &Program,
    object: &Rc<Object>,
    call: MethodCall,
) -> Result<Called, Fault> {
    let class = &program.classes[object.class];
    let name = call.name;
    if let Some(ready) = ready::find(program, call.receiver, name, call.args.len()) {
        call.check_bang(ready::bang(name, call.args.len()), program)?;
        return ready::call(program, &ready, call);
    }
    if class.is_actor() && name == ASYNC {
        call.check_async(program)?;
        let address = Address {
            actor: object.clone(),
            limit: Limit::default(),
            is_async: true,
        };
        return Ok(Called::Value(Value::Post(Rc::new(address))));
    }
    if class.is_actor() && name == WITHIN {
        return timeouts::within(program, object, &call).map(Called::Value);
    }
    if let Some(method) = class.method(name) {
        if class.is_actor() && is_hook(name) {
            return Err(Fault::new(
                ErrorKind::NoMethod,
                closed_hook(&class.name, name),
            ));
        }
        check_method(program, method, (call.class, call.package))?;
        call.check_bang(method.bang, program)?;
        if name == "to_s" {
            return call.into_text(program);
        }
        if name == "hash" {
            return call.into_hash(program);
        }
        let title = format!("`{name}` of {}", class.title());
        let rest = arrange(program, &method.params, &title, call.args, call.written)?;
        if method.block && call.block.is_none() {
            return Err(Fault::new(
                ErrorKind::Call,
                needs_block(&format!("{}.{name}", class.name)),
            ));
        }
        if !method.block && call.block.is_some() {
            return Err(Fault::new(
                ErrorKind::Call,
                no_block(&format!("{}.{name}", class.name)),
            ));
        }
        let steps = Steps::Method {
            func: method.func,
            ready: vec![as_self(call.receiver)],
            rest,
            passed: accept(program, method.func, call.block)?,
            waits: false,
        };
        return Ok(Called::Frame(Box::new(Frame::steps(steps))));
    }
    if let Some(id) = class.field(name) {
        check_read(program, &class.fields[id], call.class)?;
        call.check_bang(class.fields[id].bang, program)?;
        if !call.args.is_empty() || call.block.is_some() {
            let class = class.title();
            return Err(Fault::new(
                ErrorKind::Call,
                format!("`{name}` is a field of {class}, it takes no arguments and no block"),
            ));
        }
        return match object.value(id) {
            Some(value) => read_text(class, id, value)?.copy().map(Called::Value),
            None => compute(program, object, id),
        };
    }
    if name == "to_s" {
        call.check_bang(Bang::Useless, program)?;
        return call.into_text(program);
    }
    if name == "hash" {
        call.check_bang(Bang::Useless, program)?;
        return call.into_hash(program);
    }
    if name == "with" && class.is_struct() {
        call.check_bang(Bang::Useless, program)?;
        return with(program, call, class);
    }
    if let Some(method) = extensions::find(program, call.receiver, name, call.place()) {
        return extensions::call(program, method, call);
    }
    if let Some(reason) = extensions::closed(program, &call) {
        return Err(Fault::new(ErrorKind::NoMethod, reason));
    }
    let hint = class
        .class_methods
        .iter()
        .find(|method| {
            &*method.name == name && (!method.private || call.class == Some(method.owner))
        })
        .map_or(String::new(), |_| {
            format!(
                ", it is a method of the class itself: `{}.{name}`",
                class.name
            )
        });
    Err(Fault::new(
        ErrorKind::NoMethod,
        format!("`{}` has no method `{name}`{hint}", class.name),
    ))
}

/// `to_s` is a string for everybody, but in a dynamic file its field can hold anything.
fn read_text(class: &Class, field: FieldId, value: Value) -> Result<Value, Fault> {
    if &*class.fields[field].name == "to_s" && !matches!(value.inner(), Value::Str(_)) {
        return Err(not_text(class, &value));
    }
    Ok(value)
}

fn not_text(class: &Class, value: &Value) -> Fault {
    let (class, ty) = (class.title(), value.type_name());
    let message = format!("`to_s` of {class} returned `{ty}`, expected `String`");
    Fault::new(ErrorKind::Type, message)
}

/// The call that will compute `lazy`. Then the read will be repeated.
fn compute(program: &Program, object: &Rc<Object>, field: FieldId) -> Result<Called, Fault> {
    let called = lazy::start(program, object, field)?;
    Ok(Called::Frame(Box::new(called)))
}

/// `self` for a method: a struct stays where it is stored.
pub fn as_self(receiver: &Value) -> Value {
    receiver.clone().at(receiver.lock())
}

/// `point.with(x: 5)`: a copy where the named fields have new values.
fn with(program: &Program, call: MethodCall, class: &Class) -> Result<Called, Fault> {
    if call.block.is_some() {
        return Err(Fault::new(ErrorKind::Call, no_block("with")));
    }
    if call.args.len() > call.written.labels.len() {
        return Err(Fault::new(
            ErrorKind::Call,
            "`with` needs the name of a field: `name: value`",
        ));
    }
    let mut values: Vec<Option<Value>> = vec![None; class.fields.len()];
    for (i, (name, value)) in call.written.labels.iter().zip(call.args).enumerate() {
        let Some(id) = class.field(name) else {
            return Err(Fault::new(
                ErrorKind::NoMethod,
                format!("{} has no field `{name}`", class.title()),
            ));
        };
        let field = &class.fields[id];
        check_read(program, field, call.class)?;
        if values[id].is_some() {
            return Err(Fault::new(
                ErrorKind::Call,
                format!("field `{name}` is given twice in the call to `with`"),
            ));
        }
        let literal = call.written.literal(i);
        let value = ops::typed(program, field.wanted, value, literal)?;
        if program.has_boundary && call.is_dynamic && class.setter(name).is_none() {
            let object = call.receiver.as_object();
            boundary::check_field(program, object, id, &value)?;
        }
        values[id] = Some(value);
    }
    let Value::Struct(copy) = call.receiver.copy()? else {
        unreachable!("only a struct has `with`");
    };
    let rest = values.into_iter().enumerate().rev();
    let rest = rest.filter_map(|(id, value)| Some((id, value?)));
    let rest = rest.collect();
    let steps = Steps::With { copy, rest };
    Ok(Called::Frame(Box::new(Frame::steps(steps))))
}

/// `object.name` before a dot, `[ ]` or `<<`: the field itself without a copy. If the name is a
/// method or a getter, we call it, and a struct from it is already a copy.
pub fn member(
    program: &Program,
    target: &Value,
    name: &str,
    path: &Rc<str>,
    (code, is_dynamic): (&Function, bool),
) -> Result<Called, Fault> {
    let from = code.class;
    if let Some(object) = target.object() {
        let class = &program.classes[object.class];
        let field = class.field(name).filter(|_| class.method(name).is_none());
        if let Some(id) = field {
            let field = &class.fields[id];
            check_read(program, field, from)?;
            let lock = target.lock().or_else(|| {
                if class.setter(name).is_some() {
                    Some(Lock::Setter(path.clone()))
                } else if field.access == Access::Read && !in_family(program, field, from) {
                    let class = object.class;
                    Some(Lock::Closed { class, field: id })
                } else {
                    None
                }
            });
            return match object.value(id) {
                Some(value) => {
                    let value = read_text(class, id, value)?;
                    Ok(Called::Value(value.at(lock)))
                }
                None => compute(program, object, id),
            };
        }
    }
    let call = MethodCall {
        receiver: target,
        name,
        bang: false,
        is_dynamic,
        args: Vec::new(),
        written: &Written::default(),
        block: None,
        class: from,
        file: code.file,
        package: &code.package,
    };
    call.call(program)
}

// Operators

/// The own operator of the left value.
pub fn own_operator<'a>(program: &'a Program, target: &Value, name: &str) -> Option<&'a Method> {
    program.classes[target.object()?.class].method(name)
}

/// `left op right`. `literal` is what the code has on the right.
pub fn binary(
    program: &Program,
    op: BinaryOp,
    left: &Value,
    right: &Value,
    literal: Literal,
) -> Result<Called, Fault> {
    if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) {
        return equal(program, op, left, right);
    }
    let order = op == BinaryOp::Compare || op.is_order();
    let name = if order { "<=>" } else { op.text() };
    if let (BinaryOp::Push, Value::Set(table)) = (op, left.inner()) {
        let action = Action::Put {
            value: Value::Nil,
            rest: Vec::new(),
            result: left.inner().clone(),
        };
        return keys::start(program, table, right.clone(), action);
    }
    let Some(method) = own_operator(program, left, name) else {
        return ops::binary(op, left, right).map(Called::Value);
    };
    let receiver = if op == BinaryOp::Push {
        as_self(left)
    } else {
        left.inner().clone().at(Some(Lock::Operator(name.into())))
    };
    let right = for_param(program, &method.params[0], right.clone(), literal)?;
    if order {
        check_other(program, method, left, &right)?;
    }
    let called = Box::new(Frame::new(program, method.func, vec![receiver, right], 0));
    if !order {
        return Ok(Called::Frame(called));
    }
    let steps = Steps::Order {
        call: Some(called),
        class: left.as_object().class,
        op,
    };
    Ok(Called::Frame(Box::new(Frame::steps(steps))))
}

/// `a < b` with `a : Comparable` can get two different types.
fn check_other(
    program: &Program,
    method: &Method,
    left: &Value,
    right: &Value,
) -> Result<(), Fault> {
    let ty = |value: &Value| value.object().map(|object| object.ty);
    if ty(left) == ty(right) || program.functions[method.func].is_dynamic {
        return Ok(());
    }
    // `T` is known only from the object.
    let known = ty(left).and_then(|ty| program.classes[ty.class()?].method(&method.name));
    let param = &known.unwrap_or(method).params[0];
    match boundary::misfit(program, param.ty, right) {
        Some(reason) => {
            let class = program.classes[left.as_object().class].title();
            Err(Fault::new(
                ErrorKind::Type,
                format!("argument `{}` of `<=>` of {class}: {reason}", param.name),
            ))
        }
        None => Ok(()),
    }
}

/// `target[args]`. When the result is not from an own `[]`, a struct is copied, or stays in
/// place if `place` is needed.
pub fn index(
    program: &Program,
    target: &Value,
    args: Vec<Value>,
    written: &Written,
    place: bool,
) -> Result<Called, Fault> {
    if let Some(method) = own_operator(program, target, "[]") {
        check_indexes(program, target, method, method.params.len(), args.len())?;
        return call_index(program, target, method, args, written);
    }
    let lock = target.lock();
    if let Value::Hash(table) = target.inner() {
        let action = Action::Get { place, lock };
        return keys::start(program, table, ops::only_key(args)?, action);
    }
    // A slice is a new array: where the old one was stored no longer matters to it.
    if let (Value::Array(array), [Value::Range(part)]) = (target.inner(), &args[..]) {
        return ops::slice(array, part).map(Called::Value);
    }
    read(ops::index(target, &args)?, place, lock).map(Called::Value)
}

/// `target[args] = value`, the value is the last one in `args`.
pub fn set_index(
    program: &Program,
    target: &Value,
    mut args: Vec<Value>,
    written: &Written,
) -> Result<Called, Fault> {
    if let Some(method) = own_operator(program, target, "[]=") {
        let (need, given) = (method.params.len() - 1, args.len() - 1);
        check_indexes(program, target, method, need, given)?;
        return call_index(program, target, method, args, written);
    }
    let value = args.pop().expect("there is always a value");
    if let Value::Hash(table) = target.inner() {
        let action = Action::Put {
            value,
            rest: Vec::new(),
            result: Value::Nil,
        };
        return keys::start(program, table, ops::only_key(args)?, action);
    }
    ops::set_index(target, &args, &value)?;
    Ok(Called::Value(Value::Nil))
}

fn check_indexes(
    program: &Program,
    target: &Value,
    method: &Method,
    need: usize,
    given: usize,
) -> Result<(), Fault> {
    if need == given {
        return Ok(());
    }
    let class = program.classes[target.as_object().class].title();
    let name = &method.name;
    Err(Fault::new(
        ErrorKind::Call,
        format!("`{name}` of {class} expects indexes: {need}, got: {given}"),
    ))
}

fn call_index(
    program: &Program,
    target: &Value,
    method: &Method,
    args: Vec<Value>,
    written: &Written,
) -> Result<Called, Fault> {
    let params = method.params.iter().zip(args).enumerate();
    let args = params.map(|(i, (param, value))| {
        let literal = written.literal(i);
        for_param(program, param, value, literal)
    });
    let args = std::iter::once(Ok(as_self(target))).chain(args);
    let args = args.collect::<Result<_, Fault>>()?;
    let called = Frame::new(program, method.func, args, 0);
    Ok(Called::Frame(Box::new(called)))
}

/// Matches arguments with the parameters of a function or a method, the result is in reverse order.
pub fn arrange(
    program: &Program,
    params: &[MethodParam],
    title: &str,
    args: Vec<Value>,
    written: &Written,
) -> Result<Vec<Param>, Fault> {
    let rest = params.iter().position(|param| param.rest);
    // This many parameters are filled in order, the other arguments go to `*parts`.
    let places = rest.unwrap_or(params.len());
    let mut items = Vec::new();
    let mut values: Vec<Option<Value>> = vec![None; params.len()];
    let unnamed = args.len() - written.labels.len();
    for (i, value) in args.into_iter().enumerate() {
        let index = if i < unnamed {
            if let Some(rest) = rest.filter(|_| i >= places) {
                let literal = written.literal(i);
                items.push(for_param(program, &params[rest], value, literal)?);
                continue;
            }
            if i >= places {
                let (need, given) = (params.len(), unnamed);
                return Err(Fault::new(
                    ErrorKind::Call,
                    format!("extra argument: {title} expects arguments: {need}, got: {given}"),
                ));
            }
            i
        } else {
            let label = &written.labels[i - unnamed];
            let found = params.iter().position(|param| param.name == *label);
            found.ok_or_else(|| {
                let text = format!("{title} has no parameter `{label}`");
                Fault::new(ErrorKind::Call, text)
            })?
        };
        if params[index].rest {
            let reason = rest_by_name(&params[index].name);
            return Err(Fault::new(
                ErrorKind::Call,
                format!("in the call to {title}: {reason}"),
            ));
        }
        if values[index].is_some() {
            let name = &params[index].name;
            return Err(Fault::new(
                ErrorKind::Call,
                format!("argument `{name}` is given twice in the call to {title}"),
            ));
        }
        let literal = written.literal(i);
        values[index] = Some(for_param(program, &params[index], value, literal)?);
    }
    if let Some(rest) = rest {
        values[rest] = Some(Value::array(items));
    }
    let ready = params.iter().zip(values).enumerate();
    let ready = ready.map(|(i, (param, value))| {
        let default = param.default.map(Param::Default);
        let ready = value.map(Param::Given).or(default);
        ready.ok_or_else(|| {
            let text = missing_argument(title, &param.name, i > places);
            Fault::new(ErrorKind::Call, text)
        })
    });
    let mut ready = ready.collect::<Result<Vec<Param>, Fault>>()?;
    ready.reverse();
    Ok(ready)
}

fn for_param(
    program: &Program,
    param: &MethodParam,
    value: Value,
    literal: Literal,
) -> ops::Outcome {
    ops::typed(program, param.wanted, value, literal)
}

/// `object.name = value`: a setter or the field itself.
pub fn set_name(
    program: &Program,
    target: &Value,
    name: &str,
    value: &Value,
    literal: Literal,
    (from, package, is_dynamic): (Option<ClassId>, &dzyga_ir::Package, bool),
) -> Result<Called, Fault> {
    let Some(object) = target.object() else {
        let ty = target.type_name();
        return Err(Fault::new(
            ErrorKind::NoMethod,
            match target.inner() {
                Value::Variant(_) => {
                    format!("`{ty}` has no field `{name}`: it is an `enum`, it cannot be changed")
                }
                _ => format!("`{ty}` has no field `{name}`"),
            },
        ));
    };
    let class = &program.classes[object.class];
    if let Some(setter) = class.setter(name) {
        check_method(program, setter, (from, package))?;
        let value = for_param(program, &setter.params[0], value.clone(), literal)?;
        let args = vec![as_self(target), value];
        let called = Frame::new(program, setter.func, args, 0);
        return Ok(Called::Frame(Box::new(called)));
    }
    let Some(id) = class.field(name) else {
        let class = &class.name;
        return Err(Fault::new(
            ErrorKind::NoMethod,
            format!("`{class}` has no field or setter `{name}`"),
        ));
    };
    if let Value::Error(_) = target.inner() {
        return Err(Fault::new(
            ErrorKind::ReadOnly,
            Lock::Error.message(program, object.class, id),
        ));
    }
    let field = &class.fields[id];
    check_read(program, field, from)?;
    if field.access == Access::Read && !in_family(program, field, from) {
        let (class, why) = (&class.name, field.closed());
        return Err(Fault::new(
            ErrorKind::NoMethod,
            format!(
                "field `{name}` of class `{class}` cannot be changed from outside: it is {why}"
            ),
        ));
    }
    if let Some(lock) = target.lock() {
        return Err(Fault::new(
            ErrorKind::ReadOnly,
            lock.message(program, object.class, id),
        ));
    }
    let value = ops::typed(program, field.wanted, value.clone(), literal)?;
    if program.has_boundary && is_dynamic {
        boundary::check_field(program, object, id, &value)?;
    }
    object.set(id, value.clone());
    Ok(Called::Value(value))
}

// Access. What matters is the class where the name is declared, not the class of the object. `from`
// is the class whose text contains the code.

/// A `private` method is called only from the text of its class, an `internal` one only from its
/// package.
pub fn check_method(
    program: &Program,
    method: &Method,
    (from, package): (Option<ClassId>, &dzyga_ir::Package),
) -> Result<(), Fault> {
    if let Some(message) = method.closed(&program.classes, package) {
        return Err(Fault::new(ErrorKind::NoMethod, message));
    }
    if !method.private || from == Some(method.owner) {
        return Ok(());
    }
    let (name, class) = (&method.name, program.classes[method.owner].title());
    Err(Fault::new(
        ErrorKind::NoMethod,
        format!("`{name}` is a `private` method of {class}, it cannot be called from outside"),
    ))
}

/// What `!` does after `object.name`, if there is such a method or a field for the class `from`.
pub fn find_name(
    program: &Program,
    object: &Object,
    name: &str,
    (from, package): (Option<ClassId>, &dzyga_ir::Package),
) -> Option<Bang> {
    let class = &program.classes[object.class];
    if let Some(method) = class.method(name) {
        let is_open = check_method(program, method, (from, package)).is_ok()
            && !(class.is_actor() && is_hook(name));
        return is_open.then_some(method.bang);
    }
    if let Some(id) = class.field(name) {
        let field = &class.fields[id];
        return check_read(program, field, from)
            .is_ok()
            .then_some(field.bang);
    }
    if class.has_library(name) {
        return Some(ready::bang(name, 0));
    }
    let is_common = matches!(name, "to_s" | "hash") || name == "with" && class.is_struct();
    is_common.then_some(Bang::Useless)
}

/// A `private` field is visible only in the text of its class.
fn check_read(program: &Program, field: &Field, from: Option<ClassId>) -> Result<(), Fault> {
    // The code of the actor itself reads its fields without a name after a dot.
    if let Some(message) = program.classes[field.owner].closed_field(&field.name) {
        return Err(Fault::new(ErrorKind::NoMethod, message));
    }
    if field.access != Access::Private || from == Some(field.owner) {
        return Ok(());
    }
    let (name, class) = (&field.name, program.classes[field.owner].title());
    Err(Fault::new(
        ErrorKind::NoMethod,
        format!("`{name}` is a `private` field of {class}, it is not visible from outside"),
    ))
}

/// Whether the code is written in the class of this field or in its subclass.
fn in_family(program: &Program, field: &Field, from: Option<ClassId>) -> bool {
    from.is_some_and(|from| program.inherits(from, field.owner))
}
