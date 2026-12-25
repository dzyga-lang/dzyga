//! `single actor` and `main actor`: one for each run of the program or of a test. The reference to
//! it is among the constants.

use std::rc::Rc;

use dzyga_ir::{ClassId, Program, Single, Ty};

use crate::renew;
use crate::supervisors::{Charge, Team};
use crate::value::{Object, Value};

fn about(program: &Program, class: ClassId) -> Single {
    let single = program.classes[class].single;
    single.expect("only a `single actor` is read by its name")
}

/// The actor, if it has already started or is starting now.
pub fn known(program: &Program, class: ClassId, constants: &[Option<Value>]) -> Option<Value> {
    constants[about(program, class).place].clone()
}

/// A new actor that has to be started now, and values for its fields: the defaults. Its own
/// `on_start` already sees it.
pub fn add(
    program: &Program,
    class: ClassId,
    constants: &mut [Option<Value>],
    team: &Team,
) -> (Rc<Object>, Vec<Option<Value>>) {
    let single = about(program, class);
    let actor = renew::note(Object::new(program, class, Ty::Class(class)));
    let values = vec![None; program.classes[class].fields.len()];
    // The owner is `Root` and not the actor that was the first to call it: then the fall of that one
    // stops nothing.
    actor.note_spawn(&values, None, single.span);
    actor.note_root(Charge::Own);
    team.add(&actor);
    constants[single.place] = Some(Value::Object(actor.clone()));
    (actor, values)
}
