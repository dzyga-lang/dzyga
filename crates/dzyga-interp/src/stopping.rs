//! The end of the program. Actors with `on_stop` stop one by one, the last started one first. After
//! SIGTERM and Ctrl+C the messages that are already sent are processed before that.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use dzyga_ir::{ON_STOP, Program};
use dzyga_syntax::{Error, Span};

use crate::actors::State;
use crate::falls::Record;
use crate::fault::{Broken, What};
use crate::futures::queue;
use crate::keyed::ByKey;
use crate::run::{Exit, Frame, Report, Stack};
use crate::value::{Object, Value};

/// How long the whole stop can take.
const LIMIT: Duration = Duration::from_secs(30);

const TOO_LATE: &str = "30 seconds to stop are over";
const NOT_ENDED: &str = "its message has not ended";

/// The place of an `exit` that is not in the code.
const NOWHERE: Span = Span { start: 0, end: 0 };

/// All actors of the program. They are new in each test and stay between the inputs of the console.
#[derive(Clone, Default)]
pub struct Living(Rc<Actors>);

#[derive(Default)]
struct Actors {
    /// In the order they have started.
    started: RefCell<Vec<Started>>,
    /// The number of the last one.
    count: Cell<u64>,
    by_key: ByKey,
}

struct Started {
    actor: Weak<Object>,
    /// An actor that has slept and started again has a new number, then this place is empty.
    number: u64,
    /// An actor with `on_stop` lives until it stops, even if nobody has it.
    held: Option<Rc<Object>>,
}

impl Started {
    fn is_gone(&self) -> bool {
        let number = self.actor.upgrade().map(|actor| actor.start_number());
        number != Some(self.number)
    }
}

pub fn has_on_stop(program: &Program, actor: &Object) -> bool {
    program.classes[actor.class].method(ON_STOP).is_some()
}

impl Living {
    pub fn by_key(&self) -> &ByKey {
        &self.0.by_key
    }

    /// `on_start` of this actor has just ended for the first time or after a sleep.
    fn add(&self, program: &Program, actor: &Rc<Object>) {
        let mut started = self.0.started.borrow_mut();
        if started.len() == started.capacity() {
            started.retain(|one| !one.is_gone());
            // Otherwise a full list would be cleaned for every actor.
            let size = started.len().max(64);
            started.reserve(size);
        }
        let number = self.0.count.get() + 1;
        self.0.count.set(number);
        actor.set_start_number(number);
        started.push(Started {
            actor: Rc::downgrade(actor),
            number,
            held: has_on_stop(program, actor).then(|| actor.clone()),
        });
    }

    /// The new version of the program could have added `on_stop` to those that already run.
    pub fn hold(&self, program: &Program) {
        for one in self.0.started.borrow_mut().iter_mut() {
            let actor = one.actor.upgrade();
            let actor = actor.filter(|actor| actor.start_number() == one.number);
            one.held = actor.filter(|actor| has_on_stop(program, actor));
        }
    }

    /// Whether somebody has something to do before the end.
    pub fn have_on_stop(&self, program: &Program) -> bool {
        let started = self.0.started.borrow();
        let mut living = started.iter().filter(|one| !one.is_gone());
        living.any(|one| {
            let actor = one.actor.upgrade();
            actor.is_some_and(|actor| has_on_stop(program, &actor))
        })
    }

    /// The one that has to stop now. An actor that has fallen or stopped is out.
    fn next(&self, program: &Program) -> Option<Rc<Object>> {
        let mut started = self.0.started.borrow_mut();
        while let Some(one) = started.pop() {
            let Some(actor) = one.held.or_else(|| one.actor.upgrade()) else {
                continue;
            };
            if actor.start_number() == one.number && can_stop(program, &actor) {
                return Some(actor);
            }
        }
        None
    }
}

/// Whether the actor has `on_stop` and is still there to run it.
fn can_stop(program: &Program, actor: &Object) -> bool {
    has_on_stop(program, actor) && !actor.is_stopped() && actor.state() != Some(State::Down)
}

/// What a signal asks for.
#[derive(Default)]
pub struct Asked {
    /// The code of the program after this signal.
    code: Cell<Option<u8>>,
    /// The code of the file has to stop as soon as the stack is not longer than this: the message
    /// that is being processed ends first.
    until: Cell<Option<usize>>,
}

impl Asked {
    pub fn is_noted(&self) -> bool {
        self.code.get().is_some()
    }
}

/// The end of the program or of a test, or the sleep of an actor with `idle_stop`.
pub struct Stopping {
    /// Set for the sleep.
    sleep: Option<Sleep>,
    /// The actor whose `on_stop` is running now.
    current: Option<Rc<Object>>,
    /// The `spawn` of it.
    pub place: Option<Span>,
    /// What the program has ended with.
    value: Value,
    exit: Option<(u8, Span)>,
    records: Vec<Record>,
}

impl Stopping {
    pub fn new(value: Value, exit: Option<(u8, Span)>) -> Self {
        Self {
            sleep: None,
            current: None,
            place: None,
            value,
            exit,
            records: Vec::new(),
        }
    }

    pub fn sleep(sleep: Sleep) -> Self {
        Self {
            sleep: Some(sleep),
            ..Self::new(Value::Nil, None)
        }
    }

    /// The exit from a message or from `on_stop`. The rest of the actors stop anyway, unless the
    /// program has to fall.
    pub fn catch(
        &mut self,
        program: &Program,
        exit: Exit,
        caught: &mut Vec<Rc<Object>>,
    ) -> Option<Exit> {
        match exit {
            Exit::Panic(_, fall) if !fall.is_held() => caught.extend(fall.into_actors()),
            Exit::Raise(Value::Error(error), fall) => {
                caught.extend(fall.into_actors());
                let actor = self.current.as_ref();
                let actor = actor.expect("only `on_stop` gives an error to nobody");
                let name = program.classes[actor.class].name.clone();
                let message = format!(
                    "`{name}` could not stop because of error `{}`",
                    error.title(program)
                );
                let span = error.place.expect("`raise` has recorded the place");
                let what = What::Actor(Some(Value::Error(error)));
                let report = Report {
                    broken: Broken::new(what, span, message.clone()),
                    actor: Some(actor.class),
                };
                let record = Record::new("actor down", name, Error { span, message });
                self.records.push(record.with(Some(report)));
            }
            Exit::Quit { code, span } if self.sleep.is_none() => self.exit = Some((code, span)),
            exit => return Some(exit),
        }
        None
    }
}

/// What to do after one step of the stop.
pub enum Next {
    /// The call of `on_stop` of this actor.
    Stop(Rc<Object>, Frame),
    /// This actor takes the next message.
    Take(Rc<Object>),
    End(Value, Option<(u8, Span)>),
    /// The actor sleeps, and the code below goes on.
    Slept,
}

/// Who stops when an actor with a `key` falls asleep.
pub struct Sleep {
    pub actor: Rc<Object>,
    /// It and the actors that it owns, the last started one is at the end.
    pub left: Vec<Rc<Object>>,
}

fn not_stopped(program: &Program, actor: &Object, reason: &str) -> Record {
    let error = Error {
        span: actor.place().expect("it was started from the code"),
        message: reason.into(),
    };
    let name = program.classes[actor.class].name.clone();
    Record::new("actor not stopped", name, error)
}

impl Stack<'_> {
    /// The actor has just ended its message or its start.
    pub fn note_end(&mut self, program: &Program, actor: &Rc<Object>, is_timer: bool) {
        if actor.start_number() == 0 && !actor.is_stopped() {
            self.living.add(program, actor);
        }
        if !is_timer {
            self.touch(program, actor);
        }
    }

    /// Whether actors have to stop before the program ends.
    pub fn needs_stopping(&self, program: &Program) -> bool {
        !self.is_stopping && (self.asked.is_noted() || self.living.have_on_stop(program))
    }

    /// The code of the program has ended with this, and the stack is empty.
    pub fn stop_actors(&mut self, program: &Program, value: Value, exit: Option<(u8, Span)>) {
        if exit.is_some() && !self.asked.is_noted() {
            self.mail.forget(program);
        }
        self.asked.until.set(None);
        self.is_stopping = true;
        let stopping = Stopping::new(value, exit);
        self.push(Frame::stopping(stopping));
    }

    /// SIGTERM or Ctrl+C has come, the program has to end with this code.
    pub fn note_signal(&mut self, code: u8) {
        self.asked.code.set(Some(code));
        self.start_stop_clock();
        if !self.is_stopping {
            // A message and `on_error` end first.
            let ends = |frame: &Frame| frame.serving().is_some() || frame.is_reporting();
            let lowest = self.iter().position(ends);
            self.asked.until.set(Some(lowest.unwrap_or(self.len())));
        }
        if self.iter().any(Frame::is_reporting) {
            self.start_report_clock();
        }
    }

    /// The exit for the code of the file after a signal, if the message has already ended.
    pub fn interrupted(&self) -> Option<Exit> {
        let until = self.asked.until.get()?;
        // An actor that has fallen starts again first.
        if self.len() > until || self.last().is_some_and(Frame::restarts) {
            return None;
        }
        self.asked.until.set(None);
        let code = self.asked.code.get()?;
        let span = NOWHERE;
        Some(Exit::Quit { code, span })
    }

    fn start_stop_clock(&mut self) {
        if self.stop_until.is_none() {
            self.stop_until = Some(self.now() + LIMIT);
        }
    }

    pub fn is_late(&self) -> bool {
        self.stop_until.is_some_and(|until| until <= self.now())
    }

    /// The top call is `Steps::Stopping`: its last step has ended.
    pub fn note_stopped(&mut self) {
        let stopping = self.stopping();
        stopping.current = None;
        let records = std::mem::take(&mut stopping.records);
        self.records.extend(records);
    }

    /// The top call is `Steps::Stopping`.
    pub fn next_to_stop(&mut self, program: &Program) -> Next {
        if self.stopping().sleep.is_some() {
            return self.next_to_sleep(program);
        }
        if let Some(actor) = self.mail.next() {
            return Next::Take(actor);
        }
        while let Some(actor) = self.living.next(program) {
            if actor.is_cut() || actor.is_parked() {
                if actor.is_cut() {
                    actor.close();
                    actor.end();
                }
                self.records.push(not_stopped(program, &actor, NOT_ENDED));
                continue;
            }
            self.start_stop_clock();
            actor.end();
            return self.stop_one(program, actor);
        }
        let code = self.asked.code.get();
        let stopping = self.stopping();
        let value = std::mem::replace(&mut stopping.value, Value::Nil);
        let exit = stopping.exit.or(code.map(|code| (code, NOWHERE)));
        if code.is_some() {
            self.note_unanswered(program);
        }
        Next::End(value, exit)
    }

    fn stop_one(&mut self, program: &Program, actor: Rc<Object>) -> Next {
        // From now on it takes nothing.
        actor.close();
        let stopping = self.stopping();
        stopping.current = Some(actor.clone());
        stopping.place = actor.place();
        let method = program.classes[actor.class].method(ON_STOP);
        let func = method.expect("only such actors are here").func;
        let called = Frame::new(program, func, vec![Value::Object(actor.clone())], 0);
        Next::Stop(actor, called)
    }

    fn next_to_sleep(&mut self, program: &Program) -> Next {
        loop {
            let sleep = self.stopping().sleep.as_mut();
            let sleep = sleep.expect("this is a sleep");
            let Some(actor) = sleep.left.last().cloned() else {
                let actor = sleep.actor.clone();
                self.living.by_key().let_go(program, &actor);
                actor.fall_asleep();
                return Next::Slept;
            };
            // The one that has stopped before could have sent it something.
            if actor.is_free() && !queue(&actor).is_empty() {
                return Next::Take(actor);
            }
            sleep.left.pop();
            if can_stop(program, &actor) {
                return self.stop_one(program, actor);
            }
            actor.close();
        }
    }

    fn stopping(&mut self) -> &mut Stopping {
        let frame = self.last_mut().expect("it is running now");
        frame.as_stopping().expect("this is the call of the stop")
    }

    pub fn note_unanswered(&mut self, program: &Program) {
        let records = self.mail.unanswered(program);
        self.records.extend(records);
    }

    /// The time is over: records about everything that has not ended.
    pub fn give_up_stopping(&mut self, program: &Program) {
        let current = self.first_mut().and_then(Frame::as_stopping);
        let current = current.and_then(|stopping| stopping.current.take());
        let mut left = Vec::from_iter(current);
        while let Some(actor) = self.living.next(program) {
            left.push(actor);
        }
        let late = left
            .iter()
            .map(|actor| not_stopped(program, actor, TOO_LATE));
        self.records.extend(late);
        self.note_unanswered(program);
        self.is_stopping = true;
    }
}
