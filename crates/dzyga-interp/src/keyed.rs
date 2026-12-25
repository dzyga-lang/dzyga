//! Actors with a `key`: `Wallet.at(5)` is always the same one. `idle_stop` puts it to sleep, and the
//! next message or `at` starts it again.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

use dzyga_ir::{ClassId, Program};
use dzyga_runtime::error_kind::ErrorKind;

use crate::actors::State;
use crate::boundary::misfit;
use crate::falls::Restart;
use crate::fault::Fault;
use crate::futures::queue;
use crate::run::{Frame, Stack};
use crate::steps::Steps;
use crate::stopping::{Sleep, Stopping};
use crate::timers::Schedule;
use crate::value::{Object, Value};

/// When to look again at an actor that is busy after its time.
const LATER: Duration = Duration::from_secs(1);

#[derive(PartialEq, Eq, Hash)]
enum Key {
    Int(i64),
    Text(Rc<str>),
}

impl Key {
    fn new(value: &Value) -> Self {
        match value.inner() {
            Value::Int(number) => Self::Int(*number),
            Value::Str(text) => Self::Text(text.clone()),
            _ => unreachable!("the type of a `key` is checked"),
        }
    }
}

struct Known {
    actor: Weak<Object>,
    /// Empty for an actor that sleeps: somebody can still have a reference to it.
    held: Option<Rc<Object>>,
}

#[derive(Default)]
pub struct ByKey {
    actors: RefCell<HashMap<(ClassId, Key), Known>>,
    /// When to look whether an actor has to sleep.
    idle: RefCell<Schedule<Watch>>,
    /// The nearest time there. `None` if there is nothing to look at.
    nearest: Cell<Option<Duration>>,
}

/// An actor that will have to sleep.
#[derive(Clone)]
struct Watch {
    /// See `Object::start_number`.
    number: u64,
    actor: Weak<Object>,
}

/// What `at` gives.
pub enum At {
    /// It is already there, maybe down after a fall.
    Known(Rc<Object>),
    /// It has to be started now.
    Start(Rc<Object>, Vec<Option<Value>>),
}

fn idle(program: &Program, actor: &Object) -> Option<Duration> {
    let idle = program.classes[actor.class].keyed?.idle?;
    Some(Duration::from_secs(idle))
}

impl ByKey {
    /// `new` is an actor of the same class with nothing but the key in `values`.
    pub fn at(
        &self,
        program: &Program,
        new: Rc<Object>,
        values: Vec<Option<Value>>,
    ) -> Result<At, Fault> {
        let keyed = program.classes[new.class].keyed;
        let place = keyed.expect("only an actor with a `key` has `at`").key;
        let key = values[place].as_ref().expect("`at` always gives it");
        let class = &program.classes[new.class];
        let field = &class.fields[place];
        // Nothing has checked the types if the actor itself is in a dynamic file.
        if let Some(reason) = misfit(program, field.ty, key) {
            let title = class.title();
            let text = format!("key `{}` of {title}: {reason}", field.name);
            return Err(Fault::new(ErrorKind::Type, text));
        }
        let mut actors = self.actors.borrow_mut();
        if actors.len() == actors.capacity() {
            actors.retain(|_, known| known.actor.strong_count() > 0);
        }
        let known = actors.entry((new.class, Key::new(key)));
        let known = known.or_insert_with(|| Known {
            actor: Weak::new(),
            held: None,
        });
        let Some(actor) = known.actor.upgrade() else {
            known.actor = Rc::downgrade(&new);
            known.held = Some(new.clone());
            return Ok(At::Start(new, values));
        };
        known.held = Some(actor.clone());
        Ok(match actor.revive() {
            Some(values) => At::Start(actor, values),
            None => At::Known(actor),
        })
    }

    /// From now on it lives only while somebody has a reference.
    pub fn let_go(&self, program: &Program, actor: &Object) {
        let Some(keyed) = program.classes[actor.class].keyed else {
            return;
        };
        let key = actor.value(keyed.key).expect("the actor is running");
        let key = (actor.class, Key::new(&key));
        if let Some(known) = self.actors.borrow_mut().get_mut(&key) {
            known.held = None;
        }
    }

    /// When the program has to look here, if it only waits.
    pub fn nearest(&self) -> Duration {
        self.nearest.get().unwrap_or(Duration::MAX)
    }

    fn has_idle(&self) -> bool {
        self.nearest.get().is_some()
    }

    fn watch(&self, actor: &Rc<Object>, now: Duration, time: Duration) {
        let watch = Watch {
            number: actor.start_number(),
            actor: Rc::downgrade(actor),
        };
        self.idle.borrow_mut().after(now, time, watch);
        let at = now.saturating_add(time);
        self.nearest.set(Some(self.nearest().min(at)));
    }

    /// An actor that nobody has called for too long and that is not busy now.
    fn next_idle(&self, program: &Program, now: Duration) -> Option<Sleep> {
        if self.nearest() > now {
            return None;
        }
        loop {
            let watch = self.idle.borrow_mut().take(now);
            let Some((_, watch)) = watch else {
                let idle = self.idle.borrow();
                let next = idle.next_due(|_| true);
                self.nearest.set(next.map(|(due, _)| due));
                return None;
            };
            let Some(actor) = watch.actor.upgrade() else {
                continue;
            };
            // It has slept since then, and there is another record about it.
            if actor.start_number() != watch.number {
                continue;
            }
            let Some(limit) = self::idle(program, &actor) else {
                continue;
            };
            let left = (actor.touched() + limit).saturating_sub(now);
            if !left.is_zero() {
                self.watch(&actor, now, left);
                continue;
            }
            match sleep(&actor) {
                Some(sleep) => return Some(sleep),
                None if actor.is_stopped() => {}
                None => self.watch(&actor, now, LATER),
            }
        }
    }
}

/// `None` if the actor or one of those that it owns is busy.
fn sleep(actor: &Rc<Object>) -> Option<Sleep> {
    if actor.is_stopped() {
        return None;
    }
    let mut left = vec![actor.clone()];
    let mut place = 0;
    while let Some(one) = left.get(place) {
        let owned = one.owned();
        left.extend(owned.into_iter().filter(|one| !one.is_stopped()));
        place += 1;
    }
    let is_busy = |one: &Rc<Object>| one.state() != Some(State::Idle) || !queue(one).is_empty();
    if left.iter().any(is_busy) {
        return None;
    }
    left.sort_by_key(|one| one.start_number());
    let actor = actor.clone();
    Some(Sleep { actor, left })
}

impl Stack<'_> {
    /// Somebody needed the actor right now.
    pub fn touch(&mut self, program: &Program, actor: &Rc<Object>) {
        let Some(limit) = idle(program, actor) else {
            return;
        };
        let now = self.now();
        actor.set_touched(now);
        if actor.take_unwatched() {
            self.living.by_key().watch(actor, now, limit);
        }
    }

    /// Whether something has to be done before a message to this actor: it sleeps or its time is
    /// over, or somebody else has to sleep now.
    pub fn has_to_look(&self, actor: &Object) -> bool {
        actor.is_asleep() || self.living.by_key().has_idle()
    }

    /// Before the top call takes its turn: puts to sleep those whose time is over and wakes the actor
    /// that the call is for. `true` if there is something to run first.
    pub fn looks_after_idle(&mut self, program: &Program) -> bool {
        let actor = match self.last().and_then(Frame::as_steps) {
            Some(Steps::Post(post)) => Some(post.actor.clone()),
            Some(Steps::Turn(turn)) => Some(turn.actor.clone()),
            _ => None,
        };
        if self.puts_to_sleep(program, actor.as_ref()) {
            return true;
        }
        let Some(actor) = actor.filter(|actor| actor.is_asleep()) else {
            return false;
        };
        actor.wake();
        let restart = Restart::new(vec![actor], None);
        self.push(Frame::steps(Steps::Restart(restart)));
        true
    }

    /// Code of an actor puts to sleep only the one that it calls: `on_stop` of the others could need
    /// this very actor.
    pub fn puts_to_sleep(&mut self, program: &Program, called: Option<&Rc<Object>>) -> bool {
        if !self.living.by_key().has_idle() || self.is_stopping {
            return false;
        }
        let sleep = if self.server().is_none() {
            let now = self.now();
            self.living.by_key().next_idle(program, now)
        } else {
            called.and_then(|actor| {
                let limit = idle(program, actor)?;
                let is_over = actor.touched() + limit <= self.now();
                sleep(actor).filter(|_| is_over && !actor.is_asleep())
            })
        };
        let Some(sleep) = sleep else {
            return false;
        };
        self.push(Frame::stopping(Stopping::sleep(sleep)));
        true
    }
}
