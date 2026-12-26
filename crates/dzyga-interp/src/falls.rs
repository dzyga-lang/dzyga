//! Falls of actors. An actor falls when a `panic` leaves its method. A `rescue` around the call gets
//! `ActorDown`, and before its first command the actor starts again. Without a `rescue` the one who
//! waits falls too. Who is waiting to be started again goes up the stack together with the exit.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::io;
use std::rc::{Rc, Weak};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use dzyga_ir::{FieldId, Miss, ON_START, Program};
use dzyga_syntax::{Error, START_TIMERS, Sources, Span};

use crate::actors::{Serving, State};
use crate::contracts::Guard;
use crate::fault::{Broken, Fault, What};
use crate::futures::{Mail, Queue};
use crate::json::{self, Building, Unfinished};
use crate::output::Output;
use crate::run::{Exit, Frame, Parked, Report, Stack, Step, drop_parked, miss};
use crate::supervisors::{self, Charge};
use crate::value::{Object, Raised, Value};

/// How many times an actor starts again within so many seconds, if its owner is not `Root`.
const LIMIT: (usize, u64) = (3, 5);

/// The time since some moment, always the same one. Tests have their own.
pub type Clock<'a> = Option<&'a dyn Fn() -> Duration>;

pub fn now(clock: Clock) -> Duration {
    static START: OnceLock<Instant> = OnceLock::new();
    match clock {
        Some(clock) => clock(),
        None => START.get_or_init(Instant::now).elapsed(),
    }
}

/// What an actor has besides an ordinary object.
pub struct Actor {
    pub state: Cell<State>,
    /// It will never start again.
    is_stopped: Cell<bool>,
    /// The program has stopped it, so not even `at` starts it again.
    is_over: Cell<bool>,
    /// `idle_stop` has stopped it, the next message starts it again. It is also `Down`.
    is_asleep: Cell<bool>,
    /// Its place among all actors that have started. 0 before that and in a sleep.
    number: Cell<u64>,
    /// When the last message has ended.
    touched: Cell<Duration>,
    /// Nobody looks whether its `idle_stop` has come.
    is_unwatched: Cell<bool>,
    /// `exit` has interrupted its message.
    pub is_cut: Cell<bool>,
    /// How many times it has fallen: timers live only until a fall.
    life: Cell<u64>,
    /// The actor whose code has called `spawn`. `None` for the program itself.
    /// Weak, because the owner usually has this actor in a field.
    owner: RefCell<Option<Weak<Object>>>,
    owned: RefCell<Vec<Weak<Object>>>,
    /// Set if the owner is `Root`, then there is no other one.
    charge: Cell<Option<Charge>>,
    /// Copies of what `spawn` gave for the fields.
    given: RefCell<Vec<Option<Value>>>,
    /// The call of `spawn`.
    place: Cell<Option<Span>>,
    /// The times of the last falls.
    falls: RefCell<Vec<Duration>>,
    /// Why it has fallen the last time.
    reason: RefCell<Rc<str>>,
    pub queue: Queue,
    /// The message that has not answered in time.
    pub parked: RefCell<Option<Box<Parked>>>,
}

impl Actor {
    pub fn new() -> Self {
        Self {
            state: State::Down.into(),
            is_stopped: false.into(),
            is_over: false.into(),
            is_asleep: false.into(),
            number: 0.into(),
            touched: Cell::default(),
            is_unwatched: true.into(),
            is_cut: false.into(),
            life: Cell::default(),
            owner: RefCell::default(),
            owned: RefCell::default(),
            charge: Cell::default(),
            given: RefCell::default(),
            place: Cell::new(None),
            falls: RefCell::default(),
            reason: RefCell::new("".into()),
            queue: Queue::default(),
            parked: RefCell::default(),
        }
    }

    /// Everything the actor keeps besides its fields.
    pub fn take(&mut self) -> impl Iterator<Item = Value> {
        let given = std::mem::take(self.given.get_mut());
        given.into_iter().flatten()
    }

    /// Whether it may start again after the fall at this moment.
    fn count_fall(&self, now: Duration, (limit, seconds): (usize, u64)) -> bool {
        let period = Duration::from_secs(seconds);
        let mut falls = self.falls.borrow_mut();
        falls.retain(|fall| now.saturating_sub(*fall) <= period);
        falls.push(now);
        falls.len() <= limit
    }
}

impl fmt::Debug for Actor {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Actor({:?})", self.state.get())
    }
}

impl Object {
    fn as_actor(&self) -> &Actor {
        self.actor().expect("only actors fall and start")
    }

    pub fn is_parked(&self) -> bool {
        self.state() == Some(State::Parked)
    }

    /// Whether it can take a message now or go on with the one that was put aside.
    pub fn is_free(&self) -> bool {
        matches!(self.state(), Some(State::Idle | State::Parked)) && !self.is_stopped()
    }

    pub fn is_stopped(&self) -> bool {
        self.actor().is_some_and(|actor| actor.is_stopped.get())
    }

    pub fn life(&self) -> u64 {
        self.as_actor().life.get()
    }

    pub fn is_cut(&self) -> bool {
        self.actor().is_some_and(|actor| actor.is_cut.get())
    }

    /// The call of `spawn`.
    pub fn place(&self) -> Option<Span> {
        self.actor()?.place.get()
    }

    /// See `Actor::number`. 0 if this is not an actor.
    pub fn start_number(&self) -> u64 {
        self.actor().map_or(0, |actor| actor.number.get())
    }

    pub fn set_start_number(&self, number: u64) {
        self.as_actor().number.set(number);
    }

    pub fn touched(&self) -> Duration {
        self.as_actor().touched.get()
    }

    pub fn set_touched(&self, now: Duration) {
        self.as_actor().touched.set(now);
    }

    pub fn take_unwatched(&self) -> bool {
        self.as_actor().is_unwatched.replace(false)
    }

    pub fn owned(&self) -> Vec<Rc<Self>> {
        let owned = self.as_actor().owned.borrow();
        owned.iter().filter_map(Weak::upgrade).collect()
    }

    /// The program stops, and this actor will not start any more.
    pub fn end(&self) {
        self.as_actor().is_over.set(true);
    }

    pub fn is_asleep(&self) -> bool {
        self.actor().is_some_and(|actor| actor.is_asleep.get())
    }

    /// Its `on_stop` has ended. The next message starts it again.
    pub fn fall_asleep(&self) {
        let actor = self.as_actor();
        actor.owned.take();
        actor.state.set(State::Down);
        actor.is_stopped.set(false);
        actor.is_asleep.set(true);
        actor.life.set(actor.life.get() + 1);
        actor.number.set(0);
        actor.is_unwatched.set(true);
        self.clear();
    }

    /// It is about to start again after a sleep.
    pub fn wake(&self) {
        self.as_actor().is_asleep.set(false);
    }

    /// `at` starts an actor that sleeps or has fallen too many times: gives the values of its fields.
    /// `None` if there is nothing to do.
    pub fn revive(&self) -> Option<Vec<Option<Value>>> {
        let actor = self.as_actor();
        let is_stopped = actor.is_stopped.get() && actor.state.get() == State::Down;
        if actor.is_over.get() || !(is_stopped || actor.is_asleep.get()) {
            return None;
        }
        actor.is_stopped.set(false);
        actor.is_cut.set(false);
        actor.falls.take();
        actor.life.set(actor.life.get() + 1);
        actor.number.set(0);
        actor.is_unwatched.set(true);
        self.wake();
        Some(self.start_again())
    }

    /// It takes no more messages, but the actors that it owns do.
    pub fn close(&self) {
        self.as_actor().is_stopped.set(true);
    }

    /// It will not answer any more, and neither will the actors that it owns.
    pub fn stop_actor(&self) {
        self.as_actor().is_stopped.set(true);
        self.stop_owned();
    }

    pub fn stop_owned(&self) {
        let mut left = self.as_actor().owned.take();
        while let Some(owned) = left.pop() {
            if let Some(owned) = owned.upgrade() {
                let actor = owned.as_actor();
                actor.is_stopped.set(true);
                left.append(&mut actor.owned.borrow_mut());
            }
        }
    }

    /// Remembers what is needed to start the actor again. `values` are already copies.
    pub fn note_spawn(
        self: &Rc<Self>,
        values: &[Option<Value>],
        owner: Option<Rc<Self>>,
        place: Span,
    ) {
        let actor = self.as_actor();
        if let Some(owner) = &owner {
            let mut owned = owner.as_actor().owned.borrow_mut();
            // An actor that nobody has any more cannot be called.
            if owned.len() == owned.capacity() {
                owned.retain(|one| one.strong_count() > 0);
            }
            owned.push(Rc::downgrade(self));
        }
        actor.owner.replace(owner.as_ref().map(Rc::downgrade));
        actor.place.set(Some(place));
        actor.given.replace(copies(values));
    }

    /// The class has other fields now. For each new one it is the number of the old one whose value
    /// from `spawn` fits.
    pub fn change_fields(&self, from: &[Option<FieldId>]) {
        self.clear_to(from.len());
        let actor = self.as_actor();
        let old = actor.given.take();
        let given = from.iter().map(|from| old.get((*from)?).cloned().flatten());
        actor.given.replace(given.collect());
    }

    /// `Root` is its owner.
    pub fn note_root(&self, charge: Charge) {
        self.as_actor().charge.set(Some(charge));
    }

    pub fn charge(&self) -> Option<Charge> {
        self.actor()?.charge.get()
    }

    /// The actor and those that it owns do not answer. This one can start again.
    pub fn put_down(&self, program: &Program, reason: Rc<str>, mail: &mut Mail) {
        let about = self.as_actor();
        about.reason.replace(reason);
        about.life.set(about.life.get() + 1);
        drop_parked(program, self, mail);
        about.state.set(State::Down);
        // If it has fallen in `on_stop`, the others still stop in their turn.
        if !self.is_stopped() {
            self.stop_owned();
        }
    }

    /// The fields become empty again. Gives new values for some of them.
    fn start_again(&self) -> Vec<Option<Value>> {
        self.clear();
        copies(&self.as_actor().given.borrow())
    }
}

fn copies(values: &[Option<Value>]) -> Vec<Option<Value>> {
    let given = values.iter().flatten().cloned().collect();
    let given = crate::actors::copy_all(given).expect("`spawn` has already copied it once");
    let mut given = given.into_iter();
    let copies = values
        .iter()
        .map(|value| value.as_ref().and_then(|_| given.next()));
    copies.collect()
}

/// The actors that have fallen on the way of this exit.
#[derive(Default)]
pub struct Fall {
    /// From the first one. They start again when the exit is caught.
    actors: Vec<Rc<Object>>,
    /// Set if an actor has fallen too many times: the number of the call that serves its owner. The
    /// owner has to fall too, no `rescue` before it can catch this. For the program it is 0.
    until: Option<usize>,
}

impl Fall {
    /// The whole program has to stop.
    pub fn of_program() -> Self {
        Self {
            until: Some(0),
            ..Self::default()
        }
    }

    pub fn is_held(&self) -> bool {
        self.until.is_some()
    }

    pub fn add(&mut self, other: Self) {
        self.actors.extend(other.actors);
        self.hold(other.until);
    }

    /// The call with this number falls now.
    pub fn reach(&mut self, call: usize) {
        if self.until == Some(call) {
            self.until = None;
        }
    }

    /// The call that is farther down.
    fn hold(&mut self, until: Option<usize>) {
        self.until = self.until.into_iter().chain(until).min();
    }

    pub fn into_actors(self) -> Vec<Rc<Object>> {
        self.actors
    }
}

/// A record about a fall or a lost error that is not printed yet.
pub struct Record {
    text: &'static str,
    /// The actor, or its method for a lost error.
    name: Rc<str>,
    error: Error,
    /// What `on_error` gets after it. `None` if this is not an error of the program, or if it comes
    /// from `on_error` itself.
    pub report: Option<Report>,
}

impl Record {
    pub fn new(text: &'static str, name: Rc<str>, error: Error) -> Self {
        Self {
            text,
            name,
            error,
            report: None,
        }
    }

    pub fn with(mut self, report: Option<Report>) -> Self {
        self.report = report;
        self
    }

    /// `main.dzg:3:5`
    pub fn place(sources: &Sources, span: Span) -> String {
        let (line, col) = sources.line_col(span.start);
        format!("{}:{line}:{col}", sources.file(span.start).name)
    }

    pub fn print(&self, program: &Program, output: &mut Output) -> io::Result<()> {
        let text = |text: &str| {
            let value = Value::Str(text.into());
            let shown = value.shown(program);
            (value, shown)
        };
        let at = text(&Self::place(output.sources(), self.error.span));
        let values = [
            ("name", text(&self.name)),
            ("error", text(&self.error.message)),
            ("at", at),
        ];
        let values = values.iter();
        let values = values.map(|(name, (value, shown))| (*name, value, &**shown));
        output.log("error", self.text, values)
    }
}

/// The message of this actor has ended with a `panic`, and its call is no longer on the stack.
/// Gives what its sender gets, and the actors that have fallen too, though nobody waited for them.
/// `is_quiet` is for a message that `on_error` has sent.
pub fn fell(
    program: &Program,
    stack: &mut Stack,
    serving: &Serving,
    error: Broken,
    mut fall: Fall,
    is_quiet: bool,
) -> (Exit, Vec<Rc<Object>>) {
    fall.reach(stack.len());
    // A failed check fails the test wherever it is, so nobody gets `ActorDown` instead of it.
    let is_final = error.is_final();
    if is_final {
        fall.hold(Some(0));
    }
    let name = |actor: &Object| program.classes[actor.class].name.clone();
    let first = serving.actor();
    let (mut actor, mut last) = (first.clone(), error.clone());
    let mut idle = Vec::new();
    let mut limit = None;
    // Whether the program has to fall because of the limit, and no record tells about it.
    let mut is_new = false;
    let record = |actor: &Object, broken: &Broken| {
        let report = Report {
            broken: broken.clone(),
            actor: Some(actor.class),
        };
        let record = Record::new("actor down", name(actor), record_of(broken));
        record.with(Some(report).filter(|_| !is_quiet))
    };
    loop {
        if !is_final {
            stack.records.push(record(&actor, &last));
        }
        actor.put_down(program, last.reason().into(), &mut stack.mail);
        let is_first = Rc::ptr_eq(&actor, first);
        if is_first && serving.is_new {
            actor.stop_actor();
            if actor.charge() == Some(Charge::Own) {
                // The program cannot work without it, so no `rescue` at the first call hides this.
                fall.hold(Some(0));
            }
        }
        if actor.is_stopped() {
            break;
        }
        let rules = match actor.charge() {
            Some(_) => (program.root.limit, program.root.seconds),
            None => LIMIT,
        };
        if actor.as_actor().count_fall(now(stack.clock), rules) {
            let (along, waiting) = supervisors::take_along(program, stack, &actor);
            fall.hold(waiting);
            // Those who wait below will fall too, so all of them start again after that.
            let list = if is_first || waiting.is_some() {
                &mut fall.actors
            } else {
                &mut idle
            };
            list.push(actor);
            list.extend(along);
            break;
        }
        actor.stop_actor();
        if is_final {
            break;
        }
        let (limit_of, seconds) = rules;
        let times = if limit_of == 0 { "time" } else { "times" };
        let until = match actor.charge() {
            Some(Charge::Keyed) => format!(" until the next `{}.at`", name(&actor)),
            _ => String::new(),
        };
        let text = format!(
            "`{}` has fallen {} {times} in {seconds} seconds and will not start again{until}: {}",
            name(&actor),
            limit_of.saturating_add(1),
            last.reason()
        );
        last = Broken::new(What::Actor(None), last.span, text);
        if matches!(actor.charge(), Some(Charge::Spawned | Charge::Keyed)) {
            // The program goes on, so only this fall can tell that there will be no other start.
            actor.put_down(program, last.reason().into(), &mut stack.mail);
            let known = stack.records.last_mut();
            *known.expect("it was just added") = record(&actor, &last);
            limit = Some(last);
            break;
        }
        let owner = actor.as_actor().owner.borrow().clone();
        let owner = owner.map(|owner| owner.upgrade());
        let place = match &owner {
            None => Some(0),
            // Nobody has the owner any more, so there is nobody to fall.
            Some(owner) => owner.as_ref().and_then(|owner| stack.server_of(owner)),
        };
        if place.is_some() {
            fall.hold(place);
            is_new = true;
            limit = Some(last);
            break;
        }
        match owner.flatten().filter(|owner| owner.is_free()) {
            Some(owner) => actor = owner,
            None => break,
        }
    }
    let mut error = limit.unwrap_or(error);
    error.is_told = !is_new || is_quiet;
    let exit = if fall.is_held() {
        Exit::Panic(error, fall)
    } else {
        let text = why_down(program, first);
        if stack.takes(program, first, Miss::Down) {
            Exit::Raise(self::error(program, Miss::Down, &down(&error, text)), fall)
        } else {
            Exit::Panic(down(&error, text), fall)
        }
    };
    (exit, idle)
}

/// What the one who waited for an actor gets after its fall with this error.
pub fn down(error: &Broken, text: String) -> Broken {
    let cause = Some(error.reason().into());
    Broken::miss(Miss::Down, error.span, text, cause).told(true)
}

/// What the log tells about this.
fn record_of(broken: &Broken) -> Error {
    Error {
        span: broken.span,
        message: broken.reason().into(),
    }
}

/// The text about an actor that does not answer.
pub fn why_down(program: &Program, actor: &Object) -> String {
    let name = &program.classes[actor.class].name;
    if actor.is_stopped() && !matches!(actor.state(), Some(State::Down)) {
        return format!("{name} has stopped");
    }
    format!("{name} is down: {}", actor.as_actor().reason.borrow())
}

/// `ActorDown` or `ActorTimeout` with this text.
pub fn error(program: &Program, miss: Miss, broken: &Broken) -> Value {
    let class = program.miss_class(miss).expect("the program has actors");
    let object = json::error(program, class, broken.text.clone());
    Raised::told(object, Some(broken.span), broken.is_told)
}

/// What a call of an actor that is down or has stopped gives. `span` is the call.
pub fn closed(program: &Program, stack: &Stack, actor: &Rc<Object>, span: Span) -> Exit {
    let text = if actor.is_stopped() {
        format!("{} has stopped", program.classes[actor.class].name)
    } else {
        why_down(program, actor)
    };
    let broken = Broken::miss(Miss::Down, span, text, None);
    miss(program, stack, actor, Miss::Down, broken)
}

/// Gives a new actor its values and runs `on_start`.
pub struct Start {
    actor: Rc<Object>,
    building: Building,
    stage: Stage,
    is_new: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Fields,
    OnStart,
    Timers,
    Check,
    Ready,
}

impl Start {
    pub fn new(
        program: &Program,
        actor: Rc<Object>,
        values: Vec<Option<Value>>,
        is_new: bool,
    ) -> Self {
        let fields = Unfinished::in_new(program, actor.clone(), values);
        Self {
            actor,
            building: Building::object(fields),
            stage: Stage::Fields,
            is_new,
        }
    }

    pub fn next(&mut self, program: &Program, result: Value) -> Result<Step, Fault> {
        let object = Value::Object(self.actor.clone());
        if self.stage == Stage::Fields {
            match self.building.next(program, result)? {
                Step::Done(_) => self.stage = Stage::OnStart,
                step => return Ok(step),
            }
        }
        if self.stage == Stage::OnStart {
            self.stage = Stage::Timers;
            if let Some(called) = self.own(program, ON_START) {
                return Ok(called);
            }
        }
        if self.stage == Stage::Timers {
            self.stage = Stage::Check;
            if let Some(called) = self.own(program, START_TIMERS) {
                return Ok(called);
            }
        }
        if self.stage == Stage::Check {
            self.stage = Stage::Ready;
            if let Some(guard) = Guard::of_new(program, &object) {
                return Ok(Step::Call(Box::new(Frame::guarded_by(guard))));
            }
        }
        Ok(Step::Done(object))
    }

    /// The call of a method without parameters, if there is one.
    fn own(&self, program: &Program, name: &str) -> Option<Step> {
        let method = program.classes[self.actor.class].method(name)?;
        let object = Value::Object(self.actor.clone());
        let called = Frame::new(program, method.func, vec![object], 0);
        Some(Step::Call(Box::new(called)))
    }

    /// An error from `on_start` goes to nobody, so the actor falls. An error from a value of a field
    /// goes to the one who has called `spawn`, and nobody has called it for a `single actor`.
    pub fn catch(&self, program: &Program, exit: Exit) -> Exit {
        match exit {
            Exit::Raise(Value::Error(error), fall)
                if self.stage != Stage::Fields
                    || !self.is_new
                    || self.actor.charge() == Some(Charge::Own) =>
            {
                let name = &program.classes[self.actor.class].name;
                let message = format!(
                    "`{name}` could not start because of error `{}`",
                    error.title(program)
                );
                let span = error.place.expect("`raise` has recorded the place");
                let what = What::Actor(Some(Value::Error(error)));
                Exit::Panic(Broken::new(what, span, message), fall)
            }
            exit => exit,
        }
    }
}

/// Starts fallen actors again one by one.
pub struct Restart {
    /// In reverse order.
    left: Vec<Rc<Object>>,
    /// Whether those from the lines of `Root` already go first and in its order.
    is_sorted: bool,
    /// The `spawn` of the one that is starting now.
    pub place: Option<Span>,
    /// What goes on after that. `None` if the exit is caught.
    pub then: Option<Exit>,
}

impl Restart {
    pub fn new(mut actors: Vec<Rc<Object>>, then: Option<Exit>) -> Self {
        actors.reverse();
        Self {
            left: actors,
            is_sorted: false,
            place: None,
            then,
        }
    }

    /// The next actor and values for its fields.
    pub fn next(&mut self, program: &Program) -> Option<(Rc<Object>, Vec<Option<Value>>)> {
        if !std::mem::replace(&mut self.is_sorted, true) && !program.root.lines.is_empty() {
            self.left.reverse();
            let line = |actor: &Rc<Object>| supervisors::line(program, actor);
            self.left
                .sort_by_key(|actor| line(actor).unwrap_or(usize::MAX));
            self.left.reverse();
        }
        while let Some(actor) = self.left.pop() {
            // Its owner could have fallen too.
            if actor.is_stopped() || actor.state() != Some(State::Down) {
                continue;
            }
            self.place = actor.as_actor().place.get();
            let values = actor.start_again();
            return Some((actor, values));
        }
        None
    }

    /// The actor has fallen again while it was starting.
    pub fn catch(&mut self, exit: Exit) -> Option<Exit> {
        match exit {
            Exit::Panic(_, fall) if !fall.is_held() => {
                self.left.splice(0..0, fall.actors.into_iter().rev());
                self.is_sorted = false;
                None
            }
            // The owner falls, so nobody else will catch what was here.
            Exit::Panic(error, mut fall) => {
                fall.actors.extend(self.left.drain(..).rev());
                if let Some(mut then) = self.then.take() {
                    fall.add(then.take_fall());
                }
                Some(Exit::Panic(error, fall))
            }
            exit => Some(exit),
        }
    }
}
