//! The end of the program. Actors with `on_stop` stop one by one, the last started one first. After
//! SIGTERM and Ctrl+C the messages that are already sent are processed before that.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use dzyga_ir::{ON_STOP, Program};
use dzyga_syntax::{Error, Span};

use crate::actors::State;
use crate::falls::Record;
use crate::run::{Exit, Frame, Stack};
use crate::value::{Object, Value};

/// How long the whole stop can take.
const LIMIT: Duration = Duration::from_secs(30);

const TOO_LATE: &str = "30 seconds to stop are over";
const NOT_ENDED: &str = "its message has not ended";

/// The place of an `exit` that is not in the code.
const NOWHERE: Span = Span { start: 0, end: 0 };

/// All actors in the order they have started. They are new in each test and stay between the inputs
/// of the console.
#[derive(Clone, Default)]
pub struct Living(Rc<RefCell<Vec<Alive>>>);

struct Alive {
    actor: Weak<Object>,
    /// An actor with `on_stop` lives until it stops, even if nobody has it.
    _held: Option<Rc<Object>>,
}

fn has_on_stop(program: &Program, actor: &Object) -> bool {
    program.classes[actor.class].method(ON_STOP).is_some()
}

impl Living {
    /// `on_start` of this new actor has just ended.
    pub fn add(&self, program: &Program, actor: &Rc<Object>) {
        let mut living = self.0.borrow_mut();
        if living.len() == living.capacity() {
            living.retain(|one| one.actor.strong_count() > 0);
            // Otherwise a full list would be cleaned for every actor.
            let size = living.len().max(64);
            living.reserve(size);
        }
        living.push(Alive {
            actor: Rc::downgrade(actor),
            _held: has_on_stop(program, actor).then(|| actor.clone()),
        });
    }

    /// Whether somebody has something to do before the end.
    pub fn have_on_stop(&self, program: &Program) -> bool {
        let living = self.0.borrow();
        let mut living = living.iter().filter_map(|one| one.actor.upgrade());
        living.any(|actor| has_on_stop(program, &actor))
    }

    /// The one that has to stop now. An actor that has fallen or stopped is out.
    fn next(&self, program: &Program) -> Option<Rc<Object>> {
        let mut living = self.0.borrow_mut();
        while let Some(one) = living.pop() {
            if let Some(actor) = one.actor.upgrade()
                && has_on_stop(program, &actor)
                && !actor.is_stopped()
                && actor.state() != Some(State::Down)
            {
                return Some(actor);
            }
        }
        None
    }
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

/// The end of the program or of a test.
pub struct Stopping {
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
            current: None,
            place: None,
            value,
            exit,
            records: Vec::new(),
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
                self.records
                    .push(Record::new("actor down", name, Error { span, message }));
            }
            Exit::Quit { code, span } => self.exit = Some((code, span)),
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
            let lowest = self.iter().position(|frame| frame.serving().is_some());
            self.asked.until.set(Some(lowest.unwrap_or(self.len())));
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

    /// The top call is `Steps::Stopping`.
    pub fn next_to_stop(&mut self, program: &Program) -> Next {
        let stopping = self.stopping();
        stopping.current = None;
        let records = std::mem::take(&mut stopping.records);
        self.records.extend(records);
        if let Some(actor) = self.mail.next() {
            return Next::Take(actor);
        }
        while let Some(actor) = self.living.next(program) {
            if actor.is_cut() || actor.is_parked() {
                if actor.is_cut() {
                    actor.close();
                }
                self.records.push(not_stopped(program, &actor, NOT_ENDED));
                continue;
            }
            self.start_stop_clock();
            // From now on it takes nothing.
            actor.close();
            let stopping = self.stopping();
            stopping.current = Some(actor.clone());
            stopping.place = actor.place();
            let method = program.classes[actor.class].method(ON_STOP);
            let func = method.expect("only such actors are here").func;
            let called = Frame::new(program, func, vec![Value::Object(actor.clone())], 0);
            return Next::Stop(actor, called);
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

    fn stopping(&mut self) -> &mut Stopping {
        let frame = self.last_mut().expect("it is running now");
        frame.as_stopping().expect("this is the call of the stop")
    }

    fn note_unanswered(&mut self, program: &Program) {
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
