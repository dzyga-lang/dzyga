//! Messages that wait in the queue of an actor, and their answers. `acc.async.name(...)` puts a
//! message into the queue and gives a `Future`. There is one stack, so an actor takes its messages
//! when somebody needs it: at `await`, before an ordinary call, when the queue is full, before `gets`
//! and at the end of the code. The one who waits is always under the actor on the stack.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fmt;
use std::rc::{Rc, Weak};

use dzyga_ir::{ASYNC, AWAIT, Bang, Miss, Program, WITHIN};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_syntax::{Error, Span};

use crate::actors::{self, State};
use crate::falls::Record;
use crate::fault::{Broken, Fault, What};
use crate::renew::Moved;
use crate::run::{Called, Exit, Frame, MethodCall, Report, no_args, no_block};
use crate::steps::Steps;
use crate::timeouts::{Address, Limit};
use crate::timers::Hook;
use crate::value::{Object, Value};

/// How many messages can wait in one queue.
pub const LIMIT: usize = 1000;

/// What the message has ended with.
#[derive(Clone)]
pub enum Answer {
    Value(Value),
    /// An error of the program.
    Raise(Value),
    /// The message was wrong: the actor has not fallen.
    Panic(Broken),
    /// There is no answer.
    Miss(Miss, Broken),
}

/// `Future(T)`
pub struct Future {
    pub actor: Rc<Object>,
    /// The name of the method.
    pub name: Rc<str>,
    /// What `!` can do for the method.
    pub bang: Bang,
    /// How long `await` waits.
    pub limit: Limit,
    /// The call with `async`.
    pub span: Span,
    answer: RefCell<Option<Answer>>,
    /// Somebody has got the answer from `await`.
    is_seen: Cell<bool>,
    /// The message comes from `on_error`, so its error goes only to the log.
    pub is_quiet: Cell<bool>,
    /// Set for a message from a timer or from `Events`: no code has its `Future`.
    pub hook: Option<Hook>,
}

impl fmt::Debug for Future {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Future({})", self.name)
    }
}

impl Future {
    pub fn is_ready(&self) -> bool {
        self.answer.borrow().is_some()
    }

    pub fn set(&self, answer: Answer) {
        self.answer.replace(Some(answer));
    }

    pub fn see(&self) -> Option<Answer> {
        let answer = self.answer.borrow().clone();
        self.is_seen.set(self.is_seen.get() || answer.is_some());
        answer
    }

    fn is_timer(&self) -> bool {
        self.hook.as_ref().is_some_and(|hook| hook.timer.is_some())
    }

    pub fn mark_seen(&self) {
        self.is_seen.set(true);
    }

    /// The value inside the answer: it can be of any depth, so `release` frees it.
    pub fn into_value(self) -> Option<Value> {
        match self.answer.into_inner()? {
            Answer::Value(value) | Answer::Raise(value) => Some(value),
            Answer::Panic(_) | Answer::Miss(..) => None,
        }
    }

    /// A record for the log about an answer that nobody has asked for.
    fn record(&self, program: &Program) -> Option<Record> {
        let broken = match &*self.answer.borrow() {
            Some(Answer::Raise(error)) => Broken::raised(program, error.clone()),
            Some(Answer::Panic(broken) | Answer::Miss(_, broken)) => broken.clone(),
            _ => return None,
        };
        let error = Error {
            span: broken.span,
            message: match &broken.what {
                What::Raised(Value::Error(error)) => error.title(program),
                _ => broken.reason().into(),
            },
        };
        let is_wanted = !self.is_quiet.get() && !broken.is_told && !broken.is_final();
        let report = is_wanted.then_some(Report {
            broken,
            actor: Some(self.actor.class),
        });
        Some(Record::new("async failed", self.title(program), error).with(report))
    }

    /// `Account.withdraw`
    fn title(&self, program: &Program) -> Rc<str> {
        format!("{}.{}", program.classes[self.actor.class].name, self.name).into()
    }
}

/// A message in a queue.
pub struct Message {
    /// The call of the method, its arguments are already copies.
    pub called: Frame,
    /// Stands under the call instead of the code that has sent it, see `Frame::sender`.
    pub sender: Frame,
}

/// The queue of one actor.
#[derive(Default)]
pub struct Queue {
    messages: RefCell<VecDeque<Message>>,
    /// How many messages have left the queue.
    taken: Cell<u64>,
}

impl fmt::Debug for Queue {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Queue({})", self.messages.borrow().len())
    }
}

impl Queue {
    pub fn is_empty(&self) -> bool {
        self.messages.borrow().is_empty()
    }

    pub fn len(&self) -> usize {
        self.messages.borrow().len()
    }

    pub fn is_full(&self) -> bool {
        self.len() >= LIMIT
    }

    pub fn add(&self, message: Message) {
        self.messages.borrow_mut().push_back(message);
    }

    pub fn take(&self) -> Option<Message> {
        let message = self.messages.borrow_mut().pop_front()?;
        self.taken.set(self.taken.get() + 1);
        Some(message)
    }

    /// Only messages from `on_error` stay.
    fn forget(&self) {
        let mut messages = self.messages.borrow_mut();
        let count = messages.len();
        messages.retain(|message| {
            let reply = message.sender.reply();
            reply.is_some_and(|future| future.is_quiet.get())
        });
        let gone = count - messages.len();
        self.taken.set(self.taken.get() + gone as u64);
    }

    /// See `Frame::stay_in_old`.
    pub fn stay_in_old(&self, moved: &Moved) {
        for message in self.messages.borrow_mut().iter_mut() {
            message.sender.stay_in_old(moved);
        }
    }

    /// The number of the last message that is here now.
    fn last(&self) -> u64 {
        self.taken.get() + self.messages.borrow().len() as u64
    }
}

/// An ordinary call that goes after the messages that are already in the queue.
pub struct Turn {
    pub actor: Rc<Object>,
    after: u64,
    pub called: Option<Box<Frame>>,
    pub limit: Limit,
}

/// `await`
pub struct Wait {
    pub future: Rc<Future>,
    pub limit: Limit,
}

/// An ordinary call after `acc.within(...)`.
pub struct Limited {
    pub called: Option<Box<Frame>>,
    pub limit: Limit,
}

impl Turn {
    pub fn new(actor: Rc<Object>, called: Frame, limit: Limit) -> Self {
        Self {
            after: queue(&actor).last(),
            actor,
            called: Some(Box::new(called)),
            limit,
        }
    }

    /// Whether some of those messages are still in the queue and the actor can take them.
    pub fn waits(&self) -> bool {
        self.actor.is_free()
            && (self.actor.is_parked() || queue(&self.actor).taken.get() < self.after)
    }
}

pub fn queue(actor: &Object) -> &Queue {
    &actor.actor().expect("only actors have a queue").queue
}

/// `acc.async.name(...)` that is not in the queue yet.
pub struct Post {
    pub actor: Rc<Object>,
    pub name: Rc<str>,
    pub bang: Bang,
    pub called: Option<Box<Frame>>,
    pub limit: Limit,
}

/// A call of a method of `acc.within(...)`.
fn limited(program: &Program, address: &Address, call: MethodCall) -> Result<Called, Fault> {
    let actor = &address.actor;
    if call.name == WITHIN {
        return Err(Fault::new(
            ErrorKind::Call,
            "there is already a `within` before it",
        ));
    }
    if call.name == ASYNC {
        let address = Address {
            actor: actor.clone(),
            limit: address.limit,
            is_async: true,
        };
        call.check_async(program)?;
        return Ok(Called::Value(Value::Post(Rc::new(address))));
    }
    if actor.state() == Some(State::Running) {
        return Err(Fault::new(
            ErrorKind::Deadlock,
            actors::busy(program, actor),
        ));
    }
    let receiver = Value::Object(actor.clone());
    let call = MethodCall {
        receiver: &receiver,
        ..call
    };
    Ok(match call.call(program)? {
        Called::Frame(called) => {
            let limited = Limited {
                called: Some(called),
                limit: address.limit,
            };
            Called::Frame(Box::new(Frame::steps(Steps::Limited(limited))))
        }
        value => value,
    })
}

/// A call of a method of `acc.async` or `acc.within(...)`.
pub fn post(program: &Program, address: &Address, call: MethodCall) -> Result<Called, Fault> {
    if !address.is_async {
        return limited(program, address, call);
    }
    let actor = &address.actor;
    let name: Rc<str> = call.name.into();
    if call.bang {
        return Err(Fault::new(
            ErrorKind::Call,
            format!(
                "there is no answer yet, `!` goes after `await`: `acc.async.{name}(...).await!`"
            ),
        ));
    }
    if matches!(&*name, ASYNC | WITHIN) {
        return Err(Fault::new(
            ErrorKind::Call,
            "there must be a method after `async`: `acc.async.name(...)`",
        ));
    }
    let receiver = Value::Object(actor.clone());
    let call = MethodCall {
        receiver: &receiver,
        ..call
    };
    let method = program.classes[actor.class].method(&name);
    let bang = method.map_or(Bang::Useless, |method| method.bang);
    match call.call(program)? {
        Called::Frame(called) if matches!(called.as_steps(), Some(Steps::Method { .. })) => {
            let post = Post {
                actor: actor.clone(),
                name,
                bang,
                called: Some(called),
                limit: address.limit,
            };
            Ok(Called::Frame(Box::new(Frame::steps(Steps::Post(post)))))
        }
        _ => Err(Fault::new(
            ErrorKind::NoMethod,
            format!("not supported yet: `{name}` after `async`"),
        )),
    }
}

/// A call of a method of `Future`.
pub fn on_future(
    program: &Program,
    future: &Rc<Future>,
    call: MethodCall,
) -> Result<Called, Fault> {
    match call.name {
        AWAIT => {
            call.check_bang(future.bang, program)?;
            if !call.args.is_empty() {
                return Err(Fault::new(ErrorKind::Call, no_args(AWAIT)));
            }
            if call.block.is_some() {
                return Err(Fault::new(ErrorKind::Call, no_block(AWAIT)));
            }
            let wait = Steps::Wait(Wait {
                future: future.clone(),
                limit: future.limit,
            });
            Ok(Called::Frame(Box::new(Frame::steps(wait))))
        }
        "to_s" => call.into_text(program),
        name => Err(Fault::new(
            ErrorKind::NoMethod,
            format!("`Future` has no method `{name}`, wait for the answer first: `f.await.{name}`"),
        )),
    }
}

/// The messages of all actors.
#[derive(Default)]
pub struct Mail {
    /// In the order they were sent. Only the queue holds a message that nobody waits for.
    sent: VecDeque<Weak<Future>>,
    /// Answers with an error that somebody can still ask for.
    failed: Vec<Rc<Future>>,
}

impl Mail {
    pub fn add(&mut self, future: &Rc<Future>) {
        if self.sent.len() == self.sent.capacity() {
            self.sent.retain(is_waiting);
        }
        self.sent.push_back(Rc::downgrade(future));
    }

    /// The actor that has to take the next message. An actor that is down cannot.
    pub fn next(&mut self) -> Option<Rc<Object>> {
        while self.sent.front().is_some_and(|sent| !is_waiting(sent)) {
            self.sent.pop_front();
        }
        let waiting = self.sent.iter().filter_map(Weak::upgrade);
        let mut waiting = waiting.filter(|future| !future.is_ready());
        let ready = waiting
            .find(|future| future.actor.is_stopped() || future.actor.state() == Some(State::Idle));
        ready.map(|future| future.actor.clone())
    }

    pub fn is_over(&mut self) -> bool {
        self.failed.is_empty() && self.next().is_none()
    }

    /// The message has ended with an error, and nobody waits for it now.
    pub fn note_failed(&mut self, future: Rc<Future>) {
        self.failed.push(future);
    }

    /// The program has ended before the end of its code: nobody will take the messages that wait in
    /// queues, except for those from `on_error`.
    pub fn forget(&mut self, program: &Program) {
        self.sent.retain(|sent| {
            let Some(future) = sent.upgrade().filter(|future| !future.is_ready()) else {
                return false;
            };
            if future.actor.is_parked() || future.is_quiet.get() {
                return true;
            }
            queue(&future.actor).forget();
            let name = &program.classes[future.actor.class].name;
            let text = format!("{name} takes no messages after `exit`");
            future.set(missed(&future, text));
            false
        });
    }

    /// Whether a message from `on_error` waits.
    pub fn has_quiet(&self) -> bool {
        let mut sent = self.sent.iter().filter_map(Weak::upgrade);
        sent.any(|future| future.is_quiet.get() && !future.is_ready())
    }

    /// Records about the messages that did not end before the program. The actors have not answered in
    /// time, so nobody waits for them.
    pub fn unanswered(&mut self, program: &Program) -> Vec<Record> {
        let sent = self.sent.drain(..).filter_map(|sent| sent.upgrade());
        let left = sent.filter(|future| !future.is_ready() && !future.is_timer());
        let error = |span| Error {
            span,
            message: "the program has ended before the answer".into(),
        };
        let records = left.map(|future| {
            let name = future.title(program);
            Record::new("async failed", name, error(future.span))
        });
        records.collect()
    }

    /// Records about the errors that nobody will ask for. `all` is for the end of the program.
    pub fn records(&mut self, program: &Program, all: bool) -> Vec<Record> {
        let mut records = Vec::new();
        self.failed.retain(|future| {
            let is_lost = all || Rc::strong_count(future) == 1;
            if is_lost && !future.is_seen.get() {
                records.extend(future.record(program));
            }
            !is_lost && !future.is_seen.get()
        });
        records
    }
}

fn is_waiting(sent: &Weak<Future>) -> bool {
    sent.upgrade().is_some_and(|future| !future.is_ready())
}

/// The answer to a message of an actor that has stopped.
pub fn stopped(program: &Program, future: &Future) -> Answer {
    let text = format!("{} has stopped", program.classes[future.actor.class].name);
    missed(future, text)
}

/// The answer to a message that the actor will not take.
pub fn missed(future: &Future, text: String) -> Answer {
    let broken = Broken::miss(Miss::Down, future.span, text, None);
    Answer::Miss(Miss::Down, broken)
}

impl Future {
    pub fn new(post: &Post, span: Span) -> Rc<Self> {
        let (actor, name) = (post.actor.clone(), post.name.clone());
        Self::of(actor, name, post.bang, Limit::new(post.limit.time), span)
    }

    pub fn of(actor: Rc<Object>, name: Rc<str>, bang: Bang, limit: Limit, span: Span) -> Rc<Self> {
        Rc::new(Self::plain(actor, name, bang, limit, span))
    }

    /// For a message that the language itself sends.
    pub fn of_hook(actor: Rc<Object>, name: Rc<str>, span: Span, hook: Hook) -> Rc<Self> {
        let plain = Self::plain(actor, name, Bang::Useless, Limit::default(), span);
        Rc::new(Self {
            hook: Some(hook),
            ..plain
        })
    }

    fn plain(actor: Rc<Object>, name: Rc<str>, bang: Bang, limit: Limit, span: Span) -> Self {
        Self {
            actor,
            name,
            bang,
            limit,
            span,
            answer: RefCell::default(),
            is_seen: Cell::default(),
            is_quiet: Cell::default(),
            hook: None,
        }
    }

    /// The actor has started a new life, and this message is from a timer of the old one.
    pub fn is_outdated(&self) -> bool {
        let timer = self.hook.as_ref().and_then(|hook| hook.timer);
        timer.is_some_and(|(_, life)| self.actor.is_stopped() || self.actor.life() != life)
    }
}

/// What the exit of a message leaves in its `Future`. This is a copy: the one who catches the exit
/// can change the error, and `await` gives it again.
pub fn answer_of(exit: &Exit) -> Option<Answer> {
    match exit {
        Exit::Raise(error, _) => {
            let error = actors::copy(error).expect("the actor has already copied it once");
            Some(Answer::Raise(error))
        }
        Exit::Panic(broken, _) => Some(Answer::Panic(broken.clone().copied())),
        _ => None,
    }
}
