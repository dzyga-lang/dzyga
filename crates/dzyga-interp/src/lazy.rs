//! `lazy` fields. Reading an empty field pushes a call of its expression on the stack, and when the
//! value is written, the read runs again. `let` in a group of tests and the constants of project
//! files that were not run work the same way.

use std::rc::Rc;

use dzyga_ir::{ConstId, FieldId, Program};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_runtime::no_constant;
use dzyga_syntax::{Sources, Span};

use crate::boundary;
use crate::fault::{Broken, Fault};
use crate::run::Frame;
use crate::value::{Object, Raised, Value};

/// What the call computes. The read that needed it will be repeated later.
pub enum Pending {
    Field(Lazy),
    /// The function of the constant writes the value itself.
    Constant(ConstId),
}

impl Pending {
    pub fn store(self, value: Value) {
        match self {
            Self::Field(lazy) => lazy.store(value),
            Self::Constant(_) => {}
        }
    }

    /// Why the value that dynamic code has computed does not fit the field.
    pub fn misfit(&self, program: &Program, value: &Value) -> Option<Fault> {
        match self {
            Self::Field(lazy) => boundary::check_lazy(program, &lazy.object, lazy.field, value),
            Self::Constant(_) => None,
        }
    }

    /// What the read gets instead of the error that left the call. Nobody has told the reader that
    /// this error can come.
    pub fn escaped(&self, program: &Program, error: Value) -> Broken {
        match (self, &error) {
            (Self::Field(lazy), Value::Error(raised)) => {
                let span = raised.place.expect("`raise` has recorded the place");
                let fault = Fault::new(ErrorKind::Panic, lazy.escaped(program, raised));
                fault.at(span).told(raised.is_told)
            }
            // The program ends the same way as with an uncaught error.
            _ => Broken::raised(program, error),
        }
    }
}

/// The field that the call of the expression is computing now. If it was destroyed together with
/// the call and there is no value, the field is empty again.
pub struct Lazy {
    object: Rc<Object>,
    field: FieldId,
}

impl Lazy {
    fn store(self, value: Value) {
        self.object.set_computed(self.field, value);
    }

    /// The text about an error that left the expression.
    fn escaped(&self, program: &Program, error: &Raised) -> String {
        let class = &program.classes[self.object.class];
        if class.group {
            return format!(
                "`let {}` raised error `{}`. Catch it in the expression itself",
                class.fields[self.field].name,
                error.title(program)
            );
        }
        format!(
            "`lazy` field `{}` of {} raised error `{}`. Catch it in the expression itself \
             or make the field a method",
            class.fields[self.field].name,
            class.title(),
            error.title(program)
        )
    }
}

impl Drop for Lazy {
    fn drop(&mut self) {
        self.object.stop(self.field);
    }
}

/// A field without a value: the call that will compute it, or an error.
#[cold]
pub fn start(program: &Program, object: &Rc<Object>, field: FieldId) -> Result<Frame, Fault> {
    let class = &program.classes[object.class];
    let Some(func) = class.fields[field].lazy else {
        return Err(Fault::new(
            ErrorKind::NoValue,
            object.no_value(field, program),
        ));
    };
    if !object.start(field) {
        let name = &class.fields[field].name;
        if class.group {
            return Err(Fault::new(
                ErrorKind::NoValue,
                format!(
                    "`let {name}` is still being computed, but its expression reads `{name}` again"
                ),
            ));
        }
        let class = class.title();
        return Err(Fault::new(
            ErrorKind::NoValue,
            format!(
                "field `{name}` of {class} is still being computed, but its expression reads the same \
             field again"
            ),
        ));
    }
    let lazy = Lazy {
        object: object.clone(),
        field,
    };
    let args = vec![Value::Object(object.clone())];
    Ok(Frame::new(program, func, args, 0).with_pending(Pending::Field(lazy)))
}

/// A constant without a value: the call that will compute it, or an error. `span` is the
/// read, `computing` is the constants that are already being computed, in the order of the calls.
#[cold]
pub fn start_constant(
    program: &Program,
    sources: &Sources,
    id: ConstId,
    span: Span,
    computing: impl Iterator<Item = ConstId>,
) -> Result<Frame, Fault> {
    let constant = &program.constants[id];
    let name = &constant.name;
    let Some(func) = constant.func else {
        return Err(Fault::new(
            ErrorKind::NoValue,
            no_constant(name, constant.other_place(sources, span)),
        ));
    };
    let circle: Vec<ConstId> = computing.skip_while(|known| *known != id).collect();
    if circle.is_empty() {
        let called = Frame::new(program, func, Vec::new(), 0);
        return Ok(called.with_pending(Pending::Constant(id)));
    }
    let names = circle.into_iter().chain([id]);
    let names = names.map(|id| format!("`{}`", program.constants[id].name));
    let names = names.collect::<Vec<_>>().join(" → ");
    Err(Fault::new(
        ErrorKind::NoValue,
        format!("the value of constant `{name}` depends on itself: {names}"),
    ))
}
