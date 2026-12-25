//! `dzyga run --watch`: the program gets a new version of its code while it runs. Calls that have
//! already started finish with the old one.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use dzyga_ir::reload::{Reload, Version};
use dzyga_ir::{FuncId, Program};

use crate::actors::State;
use crate::falls::{self, Restart};
use crate::output::Output;
use crate::run::{Frame, Stack};
use crate::steps::Steps;
use crate::value::Object;

/// How long the new version waits for a busy actor whose fields have changed.
const WAIT: Duration = Duration::from_secs(1);

/// Who gives new versions.
pub trait Renewer {
    /// Somebody sets it when there is a new version.
    fn flag(&self) -> Arc<AtomicBool>;

    /// The last new version, if nobody has taken it yet.
    fn next(&mut self) -> Next;

    /// The program runs this version now.
    fn done(&mut self, version: Version);

    /// The program cannot take the version: it has to start again.
    fn refuse(&mut self);
}

pub enum Next {
    /// There is nothing new.
    Nothing,
    /// The program has to start again, and the renewer has already said so.
    Refused,
    New(Box<Reload>),
}

/// A version that waits for an actor, and since when.
pub struct Held {
    reload: Box<Reload>,
    since: Duration,
}

thread_local! {
    /// All objects that have been created, if new versions can come.
    static OBJECTS: RefCell<Option<Vec<Weak<Object>>>> = const { RefCell::new(None) };
}

/// While it is here, all new objects are remembered.
pub struct Noting;

impl Noting {
    pub fn start() -> Self {
        OBJECTS.set(Some(Vec::new()));
        Self
    }
}

impl Drop for Noting {
    fn drop(&mut self) {
        OBJECTS.set(None);
    }
}

/// Every object has to go through here right after it is created.
pub fn note(object: Object) -> Rc<Object> {
    let object = Rc::new(object);
    OBJECTS.with_borrow_mut(|objects| {
        if let Some(objects) = objects {
            if objects.len() == objects.capacity() {
                objects.retain(|one| one.strong_count() > 0);
                // Otherwise a full list would be cleaned for every object.
                objects.reserve(objects.len().max(64));
            }
            objects.push(Rc::downgrade(&object));
        }
    });
    object
}

fn objects() -> Vec<Rc<Object>> {
    OBJECTS.with_borrow(|objects| {
        let objects = objects.iter().flatten();
        objects.filter_map(Weak::upgrade).collect()
    })
}

/// Between two commands of the program. Gives the new version if it can be taken now.
pub fn renew(frames: &mut Stack, output: &mut Output) -> Option<Rc<Program>> {
    let renewer = output.renewer.as_deref_mut()?;
    let flag = renewer.flag();
    // Before the question: another version can come right after it.
    flag.store(false, Ordering::Relaxed);
    let now = falls::now(frames.clock);
    match renewer.next() {
        Next::Nothing => {}
        Next::Refused => output.held = None,
        Next::New(reload) => output.held = Some(Held { reload, since: now }),
    }
    let held = output.held.take()?;
    let changed = &held.reload.actors;
    let actors = objects().into_iter();
    let actors = actors.filter(|actor| changed.contains_key(&actor.class));
    let actors: Vec<Rc<Object>> = actors.collect();
    if actors.iter().any(|actor| is_busy(actor)) {
        if now.saturating_sub(held.since) > WAIT {
            renewer.refuse();
        } else {
            output.held = Some(held);
            flag.store(true, Ordering::Relaxed);
        }
        return None;
    }
    let version = held.reload.version.clone();
    apply(*held.reload, frames, actors);
    let program = version.program.clone();
    output.newer = Some(version.sources.clone());
    renewer.done(version);
    Some(program)
}

fn is_busy(actor: &Object) -> bool {
    !actor.is_stopped() && !actor.is_asleep() && actor.state() != Some(State::Idle)
}

fn apply(reload: Reload, frames: &mut Stack, actors: Vec<Rc<Object>>) {
    let program = &*reload.version.program;
    for frame in frames.iter_mut() {
        frame.stay_in_old(&reload.moved);
    }
    frames.timers.stay_in_old(&reload.moved);
    let ancestors: HashSet<_> = reload.classes.iter().copied().collect();
    let mut is_touched: HashMap<usize, bool> = HashMap::new();
    for object in objects() {
        if let Some(actor) = object.actor() {
            actor.queue.stay_in_old(&reload.moved);
            if let Some(parked) = actor.parked.borrow_mut().as_deref_mut() {
                parked.stay_in_old(&reload.moved);
            }
        }
        let is_touched = is_touched.entry(object.class).or_insert_with(|| {
            let mut ancestors = ancestors.iter();
            ancestors.any(|ancestor| program.inherits(object.class, *ancestor))
        });
        if *is_touched {
            object.forget(&reload.memoized);
        }
    }
    frames.living.hold(program);
    for actor in &actors {
        actor.change_fields(&reload.actors[&actor.class]);
    }
    let live = actors
        .into_iter()
        .filter(|actor| !actor.is_stopped() && !actor.is_asleep());
    let live: Vec<Rc<Object>> = live.collect();
    for actor in &live {
        // It has not fallen, so nobody counts this.
        let reason = "it starts again after a change in the code";
        actor.put_down(program, reason.into(), &mut frames.mail);
    }
    if !live.is_empty() {
        frames.push(Frame::steps(Steps::Restart(Restart::new(live, None))));
    }
}

/// Where the old bodies are now.
pub type Moved = HashMap<FuncId, FuncId>;
