//! `marks(object, Type)`: the marks of all methods of an object.

use std::rc::Rc;

use dzyga_ir::{ClassKind, Program, Ty, accepts};
use dzyga_runtime::error_kind::ErrorKind;

use crate::fault::Fault;
use crate::ops::Outcome;
use crate::value::{Lambda, Value};
use crate::{boundary, tags};

pub fn wanted(ty: &Value) -> Ty {
    match ty {
        Value::Type(ty) => *ty,
        _ => unreachable!("the second argument of `marks` is always a type"),
    }
}

/// The lambdas that create the marks. A mark whose type is known and is not `want` is left out.
pub fn lambdas(program: &Program, object: &Value, want: Ty) -> Outcome {
    let object = object.inner();
    let class = match object {
        Value::Object(found) if program.classes[found.class].kind == ClassKind::Class => {
            found.class
        }
        other => {
            let ty = other.type_name();
            return Err(Fault::new(
                ErrorKind::Type,
                format!("`marks` needs an object of a class, not `{ty}`"),
            ));
        }
    };
    let found = program.marks_of(class).filter(|mark| {
        !mark.ty.is_known()
            || mark.ty == Ty::Dynamic
            || accepts(&program.classes, &program.types, want, mark.ty)
    });
    let found = found.map(|mark| {
        Value::Lambda(Rc::new(Lambda {
            func: mark.func,
            cells: vec![object.clone()],
            env: None,
        }))
    });
    Ok(Value::array(found.collect()))
}

/// The ready marks that have this type.
pub fn only(program: &Program, marks: &Value, want: Ty) -> Value {
    let Value::Array(marks) = marks.inner() else {
        unreachable!("the marks lie in an array");
    };
    let marks = marks.items.borrow();
    let marks = marks
        .iter()
        .filter(|mark| boundary::fits(program, want, mark));
    let array = Value::array(marks.cloned().collect());
    tags::mark(program, program.types.array(want), &array, None);
    array
}
