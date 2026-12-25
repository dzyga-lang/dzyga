//! `supervisor Root`: whose falls it counts, who starts again together with a fallen actor, and the
//! actors of a `pool`. It has no code of its own, so it is not on the stack and not in the log: when
//! it falls, the program stops.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use dzyga_ir::{ClassId, Pool, Program, Restart, Ty};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_syntax::Span;

use crate::actors::State;
use crate::fault::Fault;
use crate::futures::queue;
use crate::renew;
use crate::run::Stack;
use crate::value::{Object, Value};

/// Why `Root` owns the actor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Charge {
    /// The program needs it: a `single actor` or an actor of a `pool`.
    Own,
    /// `Root.spawn`
    Spawned,
    /// `Wallet.at(5)`
    Keyed,
}

/// Actors that the program has started itself. They are new in each test and stay between the inputs
/// of the console, like the constants.
#[derive(Clone, Default)]
pub struct Team(Rc<RefCell<Vec<Weak<Object>>>>);

impl Team {
    pub fn add(&self, actor: &Rc<Object>) {
        self.0.borrow_mut().push(Rc::downgrade(actor));
    }
}

/// The number of the line of `Root` that this actor stands in.
pub fn line(program: &Program, actor: &Object) -> Option<usize> {
    let is_own = actor.charge() == Some(Charge::Own);
    is_own.then(|| program.root.line_of(actor.class)).flatten()
}

/// The actor has fallen and will start again. Those that start again together with it stop now.
/// Gives them, and the number of the lowest call that serves one of them: it has to fall too.
pub fn take_along(
    program: &Program,
    stack: &mut Stack,
    fallen: &Rc<Object>,
) -> (Vec<Rc<Object>>, Option<usize>) {
    let (mut stopped, mut lowest) = (Vec::new(), None);
    let Some(own) = line(program, fallen) else {
        return (stopped, lowest);
    };
    let name = &program.classes[fallen.class].name;
    let goes_along = |line: usize| match program.root.restart {
        Restart::One => false,
        Restart::All => true,
        Restart::Rest => line > own,
    };
    let team: Vec<_> = stack.team.0.borrow().iter().cloned().collect();
    for actor in team.iter().filter_map(Weak::upgrade) {
        if Rc::ptr_eq(&actor, fallen)
            || actor.is_stopped()
            || actor.state() == Some(State::Down)
            || !line(program, &actor).is_some_and(goes_along)
        {
            continue;
        }
        if let Some(call) = stack.server_of(&actor) {
            lowest = lowest.into_iter().chain([call]).min();
            continue;
        }
        let reason = format!("it starts again together with `{name}`");
        actor.put_down(program, reason.into(), &mut stack.mail);
        stopped.push(actor);
    }
    (stopped, lowest)
}

/// What the name of a `pool` gives.
pub enum Picked {
    Actor(Value),
    /// A new one, it has to be started now.
    New(Rc<Object>, Vec<Option<Value>>),
}

fn about(program: &Program, class: ClassId) -> Pool {
    let pool = program.root.pool(class);
    pool.expect("only an actor of a `pool` is called by the name of its type")
}

fn actors(constants: &[Option<Value>], pool: Pool) -> Vec<Rc<Object>> {
    let Some(Value::Array(array)) = &constants[pool.place] else {
        return Vec::new();
    };
    let actors = array.items.borrow();
    // After a new `supervisor Root` in the console the pool can be smaller.
    let actors = actors.iter().take(pool.size);
    actors.map(|actor| actor.as_object().clone()).collect()
}

/// The free actor with the shortest queue. An error if all of them wait for this very call.
pub fn pick(
    program: &Program,
    class: ClassId,
    constants: &mut [Option<Value>],
    team: &Team,
    span: Span,
) -> Result<Picked, Fault> {
    let pool = about(program, class);
    let mut actors = actors(constants, pool);
    let with_shortest = |state: State| {
        let there = |actor: &&Rc<Object>| !actor.is_stopped() && actor.state() == Some(state);
        let shortest = actors.iter().filter(there);
        let shortest = shortest.min_by_key(|actor| queue(actor).len());
        shortest.map(|actor| Picked::Actor(Value::Object(actor.clone())))
    };
    if let Some(free) = with_shortest(State::Idle) {
        return Ok(free);
    }
    if actors.len() < pool.size {
        return Ok(add(program, class, constants, team, span));
    }
    // It has not ended an earlier message yet, but it will.
    if let Some(late) = with_shortest(State::Parked) {
        return Ok(late);
    }
    // The call of such an actor says what is wrong.
    let is_down = |actor: &Rc<Object>| actor.is_stopped() || actor.state() == Some(State::Down);
    match actors.iter().position(is_down) {
        Some(down) => Ok(Picked::Actor(Value::Object(actors.swap_remove(down)))),
        None => Err(Fault::new(
            ErrorKind::Deadlock,
            format!(
                "`pool {}` is busy: all its actors ({}) wait for the answer to this very call",
                program.classes[class].name, pool.size
            ),
        )),
    }
}

/// One more actor for this `pool`. The last one if they all have started.
pub fn fill(
    program: &Program,
    class: ClassId,
    constants: &mut [Option<Value>],
    team: &Team,
    span: Span,
) -> Picked {
    let pool = about(program, class);
    match actors(constants, pool).get(pool.size - 1) {
        Some(last) => Picked::Actor(Value::Object(last.clone())),
        None => add(program, class, constants, team, span),
    }
}

fn add(
    program: &Program,
    class: ClassId,
    constants: &mut [Option<Value>],
    team: &Team,
    span: Span,
) -> Picked {
    let place = about(program, class).place;
    let actor = renew::note(Object::new(program, class, Ty::Class(class)));
    let values = vec![None; program.classes[class].fields.len()];
    actor.note_spawn(&values, None, span);
    actor.note_root(Charge::Own);
    team.add(&actor);
    let actors = constants[place].get_or_insert_with(|| Value::array(Vec::new()));
    let Value::Array(actors) = actors else {
        unreachable!("only the actors of the pool are here");
    };
    actors.items.borrow_mut().push(Value::Object(actor.clone()));
    Picked::New(actor, values)
}
