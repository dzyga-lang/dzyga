//! `every`, `after` and who listens to `Events`. Nothing here interrupts the program: when the time
//! of a timer comes, its code becomes an ordinary message in the queue of its actor, see `run/due.rs`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use dzyga_ir::{Program, TimerWord, VarId};
use dzyga_runtime::error_kind::ErrorKind;

use crate::actors::State;
use crate::fault::Fault;
use crate::renew::Moved;
use crate::run::Frame;
use crate::value::{Lambda, Object, Value};

/// The number of a timer in its schedule.
pub type TimerId = u64;

/// Something that has to be done later, once or again and again.
struct Entry<T> {
    /// The time between two turns and the moment from which they are counted.
    every: Option<(Duration, Duration)>,
    what: T,
}

/// What has to be done and when. Only the one who asks knows what time it is now.
pub struct Schedule<T> {
    /// The first one here is the next one.
    waiting: BTreeMap<(Duration, TimerId), Entry<T>>,
    /// The turn has come and is not over yet. The time is when it had to be.
    busy: BTreeMap<TimerId, (Duration, Entry<T>)>,
    next: TimerId,
}

impl<T> Default for Schedule<T> {
    fn default() -> Self {
        Self {
            waiting: BTreeMap::new(),
            busy: BTreeMap::new(),
            next: 0,
        }
    }
}

impl<T> Schedule<T> {
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn len(&self) -> usize {
        self.waiting.len() + self.busy.len()
    }

    /// Once, after this time.
    pub fn after(&mut self, now: Duration, time: Duration, what: T) -> TimerId {
        self.add(now.saturating_add(time), None, what)
    }

    /// Again and again, for the first time after this time. It is not zero.
    pub fn every(&mut self, now: Duration, time: Duration, what: T) -> TimerId {
        self.add(now.saturating_add(time), Some((time, now)), what)
    }

    fn add(&mut self, due: Duration, every: Option<(Duration, Duration)>, what: T) -> TimerId {
        self.next += 1;
        self.waiting.insert((due, self.next), Entry { every, what });
        self.next
    }

    /// Forgets those that are not needed any more.
    pub fn retain(&mut self, is_needed: impl Fn(&T) -> bool) {
        self.waiting.retain(|_, entry| is_needed(&entry.what));
        self.busy.retain(|_, (_, entry)| is_needed(&entry.what));
    }

    /// The next one whose time has come. If its turn is repeated, `done` has to be called after it.
    pub fn take(&mut self, now: Duration) -> Option<(TimerId, T)>
    where
        T: Clone,
    {
        let first = self.waiting.first_entry()?;
        let (due, id) = *first.key();
        if due > now {
            return None;
        }
        let entry = first.remove();
        if entry.every.is_none() {
            return Some((id, entry.what));
        }
        let what = entry.what.clone();
        self.busy.insert(id, (due, entry));
        Some((id, what))
    }

    /// The turn is over. Those that have been missed because of it are skipped.
    pub fn done(&mut self, id: TimerId, now: Duration) {
        let Some((due, entry)) = self.busy.remove(&id) else {
            return;
        };
        let Some((time, start)) = entry.every else {
            return;
        };
        let turns = now.saturating_sub(start).as_nanos() / time.as_nanos() + 1;
        let next = u64::try_from(turns.saturating_mul(time.as_nanos()));
        let next = next.map_or(Duration::MAX, Duration::from_nanos);
        let due = due.max(start.saturating_add(next));
        self.waiting.insert((due, id), entry);
    }

    /// When the first of these will have its turn.
    pub fn next_due(&self, counts: impl Fn(&T) -> bool) -> Option<(Duration, &T)> {
        let mut waiting = self.waiting.iter();
        let first = waiting.find(|(_, entry)| counts(&entry.what));
        first.map(|((due, _), entry)| (*due, &entry.what))
    }

    fn all(&mut self) -> impl Iterator<Item = &mut T> {
        let busy = self.busy.values_mut().map(|(_, entry)| entry);
        let entries = self.waiting.values_mut().chain(busy);
        entries.map(|entry| &mut entry.what)
    }
}

/// An actor in one of its lives: after a fall it is another one.
#[derive(Clone)]
pub struct Alive {
    pub actor: Rc<Object>,
    pub life: u64,
}

impl Alive {
    pub fn new(actor: &Rc<Object>) -> Self {
        Self {
            life: actor.life(),
            actor: actor.clone(),
        }
    }

    pub fn is_alive(&self) -> bool {
        !self.actor.is_stopped() && self.actor.life() == self.life
    }
}

/// The code of a timer.
#[derive(Clone)]
pub enum Code {
    /// The name of a hidden method.
    Method(Rc<str>),
    Lambda(Rc<Lambda>),
}

/// A timer of a program.
pub struct Timer {
    pub of: Alive,
    pub word: TimerWord,
    pub code: Code,
    /// The code that has set the timer, see `Frame::sender`: the place and the types come from it.
    pub setter: Frame,
    /// The variable of the timer in that code.
    pub target: VarId,
}

/// Timers that are running and actors that listen to `Events`. They are new in each test and stay
/// between the inputs of the console.
#[derive(Clone, Default)]
pub struct Timers(Rc<All>);

#[derive(Default)]
struct All {
    schedule: RefCell<Schedule<Rc<RefCell<Timer>>>>,
    /// The size of `schedule` at which timers of actors that are down are looked for again.
    enough: Cell<usize>,
    /// In the order they have started.
    listeners: RefCell<Vec<Alive>>,
    /// How long the program stood at a `debugger`.
    paused: Cell<Duration>,
}

impl Timers {
    pub fn paused(&self) -> Duration {
        self.0.paused.get()
    }

    pub fn pause(&self, time: Duration) {
        self.0.paused.set(self.paused() + time);
    }

    pub fn is_empty(&self) -> bool {
        self.0.schedule.borrow().is_empty()
    }

    pub fn set(&self, now: Duration, time: Duration, timer: Timer) {
        let mut schedule = self.0.schedule.borrow_mut();
        let word = timer.word;
        let timer = Rc::new(RefCell::new(timer));
        match word {
            TimerWord::Every => schedule.every(now, time, timer),
            TimerWord::After => schedule.after(now, time, timer),
        };
    }

    /// The next timer whose time has come.
    pub fn take(&self, now: Duration) -> Option<(TimerId, Rc<RefCell<Timer>>)> {
        let mut schedule = self.0.schedule.borrow_mut();
        let is_alive = |timer: &Rc<RefCell<Timer>>| timer.borrow().of.is_alive();
        // Not at every look: there can be a lot of timers.
        if schedule.len() > self.0.enough.get() {
            schedule.retain(is_alive);
            self.0.enough.set(schedule.len().saturating_mul(2).max(16));
        }
        while let Some((id, timer)) = schedule.take(now) {
            if is_alive(&timer) {
                return Some((id, timer));
            }
            schedule.busy.remove(&id);
        }
        None
    }

    pub fn done(&self, id: TimerId, now: Duration) {
        self.0.schedule.borrow_mut().done(id, now);
    }

    /// The timer that the program waits for when its own code has ended. An actor that has not
    /// answered in time does not hold it.
    pub fn next(&self) -> Option<(Duration, Rc<RefCell<Timer>>)> {
        let schedule = self.0.schedule.borrow();
        let due = schedule.next_due(|timer| {
            let timer = timer.borrow();
            let of = &timer.of;
            of.is_alive() && of.actor.state() == Some(State::Idle)
        });
        due.map(|(due, timer)| (due, timer.clone()))
    }

    /// This actor has started and has `on`.
    pub fn listen(&self, actor: &Rc<Object>) {
        self.0.listeners.borrow_mut().push(Alive::new(actor));
    }

    /// Who gets this event: the actors with the names of their hidden methods.
    pub fn listeners(&self, program: &Program, event: &Object) -> Vec<(Rc<Object>, Rc<str>)> {
        let mut listeners = self.0.listeners.borrow_mut();
        listeners.retain(Alive::is_alive);
        let mut found = Vec::new();
        for Alive { actor, .. } in listeners.iter() {
            for (name, ty) in program.classes[actor.class].events() {
                if program.inherits(event.class, ty) {
                    found.push((actor.clone(), name));
                }
            }
        }
        found
    }

    /// See `Frame::stay_in_old`.
    pub fn stay_in_old(&self, moved: &Moved) {
        for timer in self.0.schedule.borrow_mut().all() {
            timer.borrow_mut().setter.stay_in_old(moved);
        }
    }
}

/// What every message from a timer and from `Events` knows about itself.
pub struct Hook {
    /// The timer, and the life of the actor that has set it.
    pub timer: Option<(TimerId, u64)>,
}

/// The time of a timer from the value of the program.
pub fn time(program: &Program, word: TimerWord, value: &Value) -> Result<Duration, Fault> {
    let text = word.text();
    let seconds = crate::timeouts::seconds(program, value)?.ok_or_else(|| {
        let ty = value.inner().type_name();
        let text = format!("`{text}` takes `Duration`, found `{ty}`: `{text} 5.seconds do`");
        Fault::new(ErrorKind::Type, text)
    })?;
    match (u64::try_from(seconds), word) {
        (Ok(0), TimerWord::Every) => Err(Fault::new(
            ErrorKind::Call,
            "the time in `every` must be more than 0, found 0 seconds",
        )),
        (Ok(seconds), _) => Ok(Duration::from_secs(seconds)),
        (Err(_), TimerWord::Every) => Err(Fault::new(
            ErrorKind::Call,
            format!("the time in `every` must be more than 0, found {seconds} seconds"),
        )),
        (Err(_), TimerWord::After) => Err(Fault::new(
            ErrorKind::Call,
            format!("the time in `after` cannot be less than 0, found {seconds} seconds"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    /// Everything whose time has come, each turn ends at once.
    fn turns(schedule: &mut Schedule<&'static str>, now: u64) -> Vec<&'static str> {
        let mut found = Vec::new();
        while let Some((id, what)) = schedule.take(at(now)) {
            schedule.done(id, at(now));
            found.push(what);
        }
        found
    }

    #[test]
    fn once_and_again() {
        let mut schedule = Schedule::default();
        schedule.every(at(10), at(2), "every");
        schedule.after(at(10), at(3), "after");
        assert_eq!(turns(&mut schedule, 11), [""; 0]);
        assert_eq!(turns(&mut schedule, 12), ["every"]);
        assert_eq!(turns(&mut schedule, 13), ["after"]);
        assert_eq!(turns(&mut schedule, 14), ["every"]);
        assert_eq!(schedule.next_due(|_| true), Some((at(16), &"every")));
        assert_eq!(schedule.next_due(|what| *what == "after"), None);
    }

    #[test]
    fn the_earlier_one_goes_first() {
        let mut schedule = Schedule::default();
        schedule.after(at(0), at(3), "late");
        schedule.after(at(0), at(1), "early");
        schedule.after(at(0), at(1), "same time");
        assert_eq!(turns(&mut schedule, 5), ["early", "same time", "late"]);
        assert!(schedule.is_empty());
    }

    #[test]
    fn missed_turns_are_one_turn() {
        let mut schedule = Schedule::default();
        schedule.every(at(0), at(2), "every");
        assert_eq!(turns(&mut schedule, 7), ["every"]);
        assert_eq!(schedule.next_due(|_| true), Some((at(8), &"every")));
    }

    #[test]
    fn a_long_turn_skips_the_next_ones() {
        let mut schedule = Schedule::default();
        schedule.every(at(0), at(2), "every");
        let (id, _) = schedule.take(at(2)).unwrap();
        assert_eq!(schedule.take(at(6)), None);
        assert_eq!(schedule.next_due(|_| true), None);
        schedule.done(id, at(7));
        assert_eq!(schedule.next_due(|_| true), Some((at(8), &"every")));
    }

    #[test]
    fn huge_time_never_comes() {
        let mut schedule = Schedule::default();
        schedule.after(at(5), Duration::MAX, "after");
        schedule.every(at(5), Duration::MAX, "every");
        assert_eq!(turns(&mut schedule, u64::MAX), [""; 0]);
    }

    #[test]
    fn forgotten() {
        let mut schedule = Schedule::default();
        let id = schedule.every(at(0), at(2), "every");
        schedule.after(at(0), at(2), "after");
        schedule.take(at(2)).unwrap();
        schedule.retain(|what| *what != "every");
        schedule.done(id, at(3));
        assert_eq!(turns(&mut schedule, 9), ["after"]);
    }
}
