//! When the code of `every`, `after` and `on` runs: like any other message, only where the program
//! looks at the queues.

use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use dzyga_ir::{ClassKind, FuncId, Program, VarId};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_syntax::{Error, Span, shown_method};

use super::{Exit, Frame, Stack, Stop, TOO_DEEP, leave, near, panic, send};
use crate::actors;
use crate::contracts::Guard;
use crate::fault::{Broken, Fault, What};
use crate::futures::{self, Answer, Future, Message};
use crate::input::{Input, STOPPED};
use crate::output::Output;
use crate::steps::Steps;
use crate::timeouts::Limit;
use crate::timers::{Code, Hook, Timer, TimerId};
use crate::value::{Object, Value};
use dzyga_ir::Miss;
use dzyga_runtime::MAX_CALLS;

/// How often the program that only waits looks at Ctrl+C and at the new version of its code.
const SLICE: Duration = Duration::from_millis(20);

/// `Events.publish(event)`
pub struct Publish {
    event: Value,
    /// Who has not got it yet, in reverse order: actors with the names of their hidden methods.
    left: Vec<(Rc<Object>, Rc<str>)>,
    /// How long to wait for a place in the queue of the next one.
    pub limit: Limit,
}

impl Publish {
    pub fn next(&self) -> Option<&Rc<Object>> {
        self.left.last().map(|(actor, _)| actor)
    }
}

/// Why the program does not wait any more.
pub enum Woken {
    /// There is nothing to wait for.
    Never,
    Due,
    /// There is a new version of the code.
    Renews,
}

impl Frame {
    /// The place of the instruction that is running now.
    fn place(&self, program: &Program) -> Span {
        let function = &program.functions[self.func];
        let last = self.next.checked_sub(1);
        let last = last.map(|last| function.blocks[self.block].instrs[last].span);
        last.or_else(|| near(function, self.block))
            .expect("there is an instruction that has sent this")
    }
}

impl Stack<'_> {
    /// Timers whose time has come put their messages into the queues.
    pub fn note_due(&mut self, program: &Program) {
        if self.is_stopping || self.asked.is_noted() {
            return;
        }
        while !self.timers.is_empty()
            && let Some((id, timer)) = self.timers.take(self.now())
        {
            self.add_turn(program, id, &timer.borrow());
        }
    }

    fn add_turn(&mut self, program: &Program, id: TimerId, timer: &Timer) {
        let actor = &timer.of.actor;
        let mut called = match &timer.code {
            Code::Method(name) => {
                let method = program.classes[actor.class].method(name);
                let func = method
                    .expect("an actor with other timers starts again")
                    .func;
                let object = Value::Object(actor.clone());
                Frame::new(program, func, vec![object], timer.target)
            }
            Code::Lambda(lambda) => {
                let cells = lambda.cells.clone();
                let mut called = Frame::new(program, lambda.func, cells, timer.target);
                called.env.clone_from(&lambda.env);
                called
            }
        };
        called.discard = true;
        let hook = Hook {
            timer: Some((id, timer.of.life)),
        };
        let name = timer.word.text().into();
        let place = timer.setter.place(program);
        let future = Future::of_hook(actor.clone(), name, place, hook);
        self.add_hook(called, &timer.setter, &future);
    }

    fn add_hook(&mut self, called: Frame, setter: &Frame, future: &Rc<Future>) {
        let sender = setter.sender(future.clone());
        futures::queue(&future.actor).add(Message { called, sender });
        self.mail.add(future);
    }

    /// The message has ended. If it is from `every`, the next one can come now.
    pub fn end_hook(&mut self, future: &Future) {
        if let Some((id, _)) = future.hook.as_ref().and_then(|hook| hook.timer) {
            self.timers.done(id, self.now());
        }
    }

    /// The actor has started.
    pub(super) fn listen(&mut self, program: &Program, actor: &Rc<Object>) {
        if program.classes[actor.class].events().next().is_some() {
            self.timers.listen(actor);
        }
    }
}

/// Starts the code of `after` from a method. It is a lambda, and all it needs is already in it.
pub(super) fn push_code(
    program: &Program,
    frames: &mut Stack,
    actor: &Rc<Object>,
    mut called: Frame,
) -> Result<(), Stop> {
    if frames.len() > MAX_CALLS {
        let exit = panic(program, frames, Fault::new(ErrorKind::Recursion, TOO_DEEP));
        return leave(program, frames, exit);
    }
    let guard = Guard::of_message(program, actor, called.func);
    send(frames, actor.clone(), &mut called, Limit::default())
        .expect("only the arguments of an ordinary call are copied here");
    if let Some(guard) = guard {
        let mut guard = called.check(guard, called.target);
        guard.func = called.func;
        frames.push(guard);
    }
    frames.push(called);
    Ok(())
}

/// Nobody gets an error from this code, so the actor falls.
pub(super) fn no_errors(program: &Program, actor: &Object, func: FuncId, exit: Exit) -> Exit {
    match exit {
        Exit::Raise(Value::Error(error), fall) => {
            let function = &program.functions[func];
            let name = function.name.rsplit('.').next().unwrap_or_default();
            let word = match function.lambda {
                Some(_) => "after".into(),
                None => shown_method(name),
            };
            let message = format!(
                "`{word}` of `{}` has stopped because of error `{}`",
                program.classes[actor.class].name,
                error.title(program)
            );
            let span = error.place.expect("`raise` has recorded the place");
            let what = What::Actor(Some(Value::Error(error)));
            Exit::Panic(Broken::new(what, span, message), fall)
        }
        exit => exit,
    }
}

/// Starts to send the event. `None` if nobody listens to it.
pub(super) fn publish(
    program: &Program,
    frames: &mut Stack,
    event: &Value,
    target: VarId,
) -> Result<Option<()>, Fault> {
    let object = match event.inner() {
        Value::Object(object) | Value::Struct(object)
            if object.state().is_none()
                && !object.is_config
                && matches!(
                    program.classes[object.class].kind,
                    ClassKind::Class | ClassKind::Struct
                ) =>
        {
            object
        }
        other => {
            return Err(Fault::new(
                ErrorKind::Type,
                format!(
                    "`Events.publish` takes an object of a class or a struct, found `{}`",
                    other.type_name()
                ),
            ));
        }
    };
    let mut left = frames.timers.listeners(program, object);
    left.reverse();
    let event = actors::copy(event)?;
    if left.is_empty() {
        return Ok(None);
    }
    let mut frame = Frame::steps(Steps::Publish(Publish {
        event,
        left,
        limit: Limit::default(),
    }));
    frame.target = target;
    frames.push(frame);
    Ok(Some(()))
}

/// The top call is `Steps::Publish`, and there is a place in the queue of its next actor.
pub(super) fn publish_next(program: &Program, frames: &mut Stack) {
    let top = frames.len() - 1;
    let target = frames[top].target;
    let Some(Steps::Publish(publish)) = frames[top].steps.as_deref_mut() else {
        unreachable!("this is the call that sends an event");
    };
    let Some((actor, name)) = publish.left.pop() else {
        frames.pop();
        let caller = frames.last_mut().expect("somebody sends the event");
        caller.write(program, target, Value::Nil);
        return;
    };
    publish.limit = Limit::default();
    let method = program.classes[actor.class].method(&name);
    let Some(method) = method.filter(|_| !actor.is_stopped()) else {
        return;
    };
    let event = actors::copy(&publish.event).expect("it has already been copied once");
    let args = vec![Value::Object(actor.clone()), event];
    let mut called = Frame::new(program, method.func, args, target);
    called.discard = true;
    let caller = frames[top - 1].sender_place();
    let future = event_future(program, &caller, actor, &name);
    future.is_quiet.set(frames.is_quiet());
    frames.add_hook(called, &caller, &future);
}

fn event_future(program: &Program, caller: &Frame, actor: Rc<Object>, name: &str) -> Rc<Future> {
    let name = shown_method(name).into();
    Future::of_hook(actor, name, caller.place(program), Hook { timer: None })
}

/// The next actor of `Steps::Publish` on the top has not made a place in its queue in time. The
/// others still get the event.
pub(super) fn skip_late(program: &Program, frames: &mut Stack) {
    let top = frames.len() - 1;
    let Some(Steps::Publish(publish)) = frames[top].steps.as_deref_mut() else {
        unreachable!("this is the call that sends an event");
    };
    let (actor, name) = publish.left.pop().expect("it was waiting for this one");
    let limit = std::mem::take(&mut publish.limit);
    let text = limit.text(program, &actor);
    let caller = frames[top - 1].sender_place();
    let future = event_future(program, &caller, actor, &name);
    let broken = Broken::miss(Miss::Late, future.span, text, None);
    future.is_quiet.set(frames.is_quiet());
    future.set(Answer::Miss(Miss::Late, broken));
    frames.mail.note_failed(future);
}

/// The code of the program has ended: waits for the next timer.
pub(super) fn wait(
    program: &Program,
    frames: &mut Stack,
    input: &Input,
    output: &mut Output,
) -> Result<Woken, Stop> {
    let stop = input.stop_flag();
    let renews = output.renewer.as_ref().map(|renewer| renewer.flag());
    let mut is_flushed = false;
    loop {
        if let Some(code) = input.signal().filter(|_| !frames.asked.is_noted()) {
            frames.note_signal(code);
        }
        if frames.asked.is_noted() {
            return Ok(Woken::Never);
        }
        let Some((due, timer)) = frames.timers.next() else {
            return Ok(Woken::Never);
        };
        let due = due.min(frames.living.by_key().nearest());
        if stop.swap(false, Ordering::Relaxed) {
            return Err(Stop::Panic(Error {
                span: timer.borrow().setter.place(program),
                message: STOPPED.into(),
            }));
        }
        if renews
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            if output.held.is_some() && frames.clock.is_none() {
                // The version waits for an actor, so the same one will be asked for again.
                thread::sleep(SLICE);
            }
            return Ok(Woken::Renews);
        }
        let now = frames.now();
        if due <= now {
            return Ok(Woken::Due);
        }
        if !is_flushed {
            output.out.flush()?;
            is_flushed = true;
        }
        // The clock of a test goes by itself.
        if frames.clock.is_none() {
            thread::sleep(SLICE.min(due - now));
        }
    }
}
