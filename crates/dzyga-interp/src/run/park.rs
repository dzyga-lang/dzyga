//! What happens when the time to wait for an actor is over. The one who waits goes on, and the calls
//! above it leave the stack: each actor keeps its own ones and continues from the same place when
//! somebody needs it again.

use std::rc::Rc;
use std::time::Duration;

use dzyga_ir::{Bang, Miss, Program};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_runtime::{MAX_CALLS, TOO_DEEP};

use super::due;
use super::{Exit, Frame, Passed, PassedCode, Stack, Stop, leave, panic, place};
use crate::actors::State;
use crate::falls;
use crate::fault::{Broken, Fault};
use crate::futures::{self, Answer, Future, Message};
use crate::lazy::Pending;
use crate::renew::Moved;
use crate::steps::Steps;
use crate::timeouts::Limit;
use crate::value::{Object, Value};

/// How many blocks of code run between two looks at the clock.
const PASSES: u32 = 1024;

/// A message of an actor that is not on the stack now.
pub struct Parked {
    /// The first one stands for the sender.
    frames: Vec<Frame>,
    /// The number of the first call when all of them were on the stack.
    first: usize,
    /// What the actor was doing.
    state: State,
}

impl Parked {
    /// See `Frame::stay_in_old`.
    pub fn stay_in_old(&mut self, moved: &Moved) {
        for frame in &mut self.frames {
            frame.stay_in_old(moved);
        }
    }

    fn future(&self) -> &Rc<Future> {
        let reply = self.frames[0].reply();
        reply.expect("the first call stands for the sender")
    }
}

impl Stack<'_> {
    pub fn now(&self) -> Duration {
        falls::now(self.clock).saturating_sub(self.timers.paused())
    }

    /// The top call waits for an actor not longer than its limit says.
    pub(super) fn start_waiting(&mut self) {
        let now = self.now();
        let top = self.len() - 1;
        if let Some(limit) = self[top].limit_mut() {
            let until = limit.start(now);
            self.note_limit(top, until);
        }
    }

    fn note_limit(&mut self, call: usize, until: Duration) {
        while self.limits.last().is_some_and(|(known, _)| *known >= call) {
            self.limits.pop();
        }
        self.limits.push((call, until));
    }

    pub(super) fn has_limits(&self) -> bool {
        !self.limits.is_empty()
    }

    /// Whether it is time to look at the clock.
    pub(super) fn looks_at_clock(&mut self) -> bool {
        if self.limits.is_empty() && self.stop_until.is_none() && !self.reports.has_limit() {
            return false;
        }
        self.passes = self.passes.wrapping_add(1);
        // The clock of a test does not go by itself.
        self.clock.is_some() || self.passes.is_multiple_of(PASSES)
    }

    /// The lowest call that has waited for too long and can go on now.
    pub(super) fn expired(&mut self) -> Option<usize> {
        let mut limits = std::mem::take(&mut self.limits);
        limits.retain(|(call, until)| {
            let limit = self.get(*call).and_then(Frame::limit);
            limit.is_some_and(|limit| limit.until == Some(*until))
        });
        self.limits = limits;
        if self.limits.is_empty() {
            return None;
        }
        let now = self.now();
        let mut late = self.limits.iter().filter(|(_, until)| *until <= now);
        let found = late.find(|(call, _)| self[*call..].iter().all(Frame::can_park));
        found.map(|(call, _)| *call)
    }
}

impl Frame {
    fn limit(&self) -> Option<&Limit> {
        match self.as_steps()? {
            Steps::Serve(serving) => serving.limit.as_ref(),
            Steps::Turn(turn) => Some(&turn.limit),
            Steps::Wait(wait) => Some(&wait.limit),
            Steps::Post(post) => Some(&post.limit),
            Steps::Publish(publish) => Some(&publish.limit),
            _ => None,
        }
    }

    fn limit_mut(&mut self) -> Option<&mut Limit> {
        match self.steps.as_deref_mut()? {
            Steps::Serve(serving) => serving.limit.as_mut(),
            Steps::Turn(turn) => Some(&mut turn.limit),
            Steps::Wait(wait) => Some(&mut wait.limit),
            Steps::Post(post) => Some(&mut post.limit),
            Steps::Publish(publish) => Some(&mut publish.limit),
            _ => None,
        }
    }

    /// Whether this call can be put aside. An actor that is only starting cannot, and neither can an
    /// exit on its way: it knows its place on the stack.
    pub(super) fn can_park(&self) -> bool {
        let is_constant = matches!(self.pending(), Some(Pending::Constant(_)));
        let is_free = match self.as_steps() {
            Some(
                Steps::Start(_)
                | Steps::Restart(_)
                | Steps::Debug(_)
                | Steps::Finish(_)
                | Steps::Stopping(_)
                | Steps::Report(_),
            ) => false,
            Some(Steps::Guard(guard)) => !guard.holds_exit(),
            // Whoever waits would see the table before the write, and then lose its own one.
            Some(Steps::Keys(keys)) => !keys.is_updating(),
            _ => true,
        };
        is_free
            && !is_constant
            && self
                .rare
                .as_ref()
                .is_none_or(|rare| rare.waiting.is_empty())
    }

    /// The call moves from one place of the stack to another together with those around it.
    fn shift(&mut self, from: usize, to: usize) {
        let moved = |place: &mut usize| *place = *place - from + to;
        let passed = |passed: &mut Option<Passed>| {
            if let Some(Passed {
                code: PassedCode::Block { home, .. },
                ..
            }) = passed
            {
                moved(home);
            }
        };
        self.home.iter_mut().for_each(moved);
        passed(&mut self.passed);
        // A call that a queue has not taken yet has no block: methods of actors take none.
        if let Some(Steps::Method { passed: block, .. }) = self.steps.as_deref_mut() {
            passed(block);
        }
    }
}

/// The call with this number does not wait any more.
#[inline(never)]
pub(super) fn time_out(program: &Program, frames: &mut Stack, call: usize) -> Result<(), Stop> {
    let limit = *frames[call].limit().expect("it is the one that waits");
    if let Some(serving) = frames[call].serving() {
        let actor = serving.actor().clone();
        let above = frames.split_off(call);
        park(program, frames, above);
        return give_up(program, frames, &actor, limit);
    }
    let above = frames.split_off(call + 1);
    park(program, frames, above);
    if matches!(frames[call].as_steps(), Some(Steps::Publish(_))) {
        due::skip_late(program, frames);
        return Ok(());
    }
    let mut waiting = frames.pop().expect("it is the one that waits");
    let target = waiting.target;
    let actor = match waiting.steps.as_deref_mut() {
        Some(Steps::Wait(wait)) => wait.future.actor.clone(),
        Some(Steps::Turn(turn)) => {
            let mut called = turn.called.take().expect("it has not started");
            let actor = turn.actor.clone();
            if let Err(reason) = called.copy_args() {
                let exit = panic(program, frames, reason);
                return leave(program, frames, exit);
            }
            let (sender, _) = stand_in(program, frames, &actor, called.func_name(program));
            let called = *called;
            futures::queue(&actor).add(Message { called, sender });
            actor
        }
        Some(Steps::Post(post)) => {
            // The message is not sent, and `await` tells about it.
            let text = limit.text(program, &post.actor);
            let span = place(program, frames);
            let future = Future::new(post, span);
            let broken = Broken::miss(Miss::Late, span, text, None);
            future.is_quiet.set(frames.is_quiet());
            future.set(Answer::Miss(Miss::Late, broken));
            frames.mail.note_failed(future.clone());
            let caller = frames.last_mut().expect("somebody sends the message");
            caller.write(program, target, Value::Future(future));
            return Ok(());
        }
        _ => unreachable!("other calls have no limit"),
    };
    give_up(program, frames, &actor, limit)
}

/// The code on the top gets an error instead of the answer.
fn give_up(
    program: &Program,
    frames: &mut Stack,
    actor: &Rc<Object>,
    limit: Limit,
) -> Result<(), Stop> {
    let text = limit.text(program, actor);
    let broken = Broken::miss(Miss::Late, place(program, frames), text, None);
    let exit = miss(program, frames, actor, Miss::Late, broken);
    leave(program, frames, exit)
}

/// What the code on the top gets if there is no answer. If it says that it can have this error, the
/// error goes on like any that was raised.
pub fn miss(
    program: &Program,
    frames: &Stack,
    actor: &Rc<Object>,
    miss: Miss,
    broken: Broken,
) -> Exit {
    if frames.takes(program, actor, miss) {
        Exit::raise(falls::error(program, miss, &broken))
    } else {
        Exit::panic(broken)
    }
}

/// Stands under a message of the code on the top instead of this code: nobody waits for the answer.
fn stand_in(
    program: &Program,
    frames: &mut Stack,
    actor: &Rc<Object>,
    name: Rc<str>,
) -> (Frame, Rc<Future>) {
    let span = place(program, frames);
    let future = Future::of(actor.clone(), name, Bang::Useless, Limit::default(), span);
    future.is_quiet.set(frames.is_quiet());
    frames.mail.add(&future);
    let top = frames.len() - 1;
    let place = frames.iter().rposition(Frame::is_own_code).unwrap_or(top);
    let mut sender = frames[place].sender(future.clone());
    // A service call checks the results itself.
    sender.is_dynamic |= place < top;
    (sender, future)
}

/// Puts these calls aside. The lowest one serves an actor, and the code that has called it is on the
/// top of the stack.
pub(super) fn park(program: &Program, frames: &mut Stack, above: Vec<Frame>) {
    // The messages from the lowest one, each with the number of its first call.
    let mut parts: Vec<(usize, Vec<Frame>)> = Vec::new();
    let bottom = frames.len();
    for (at, mut frame) in (bottom..).zip(above) {
        if frame.reply().is_some() {
            parts.push((at, vec![frame]));
            continue;
        }
        let is_first = match parts.last() {
            Some((_, part)) => part.len() > 1 || part[0].reply().is_none(),
            None => true,
        };
        if let Some(Steps::Serve(serving)) = frame.steps.as_deref_mut()
            && is_first
        {
            // The sender waited right here, now it waits for a `Future`.
            let limit = serving.limit.take();
            let actor = serving.actor().clone();
            let name = frame.func_name(program);
            let target = frame.target;
            let below = parts.last_mut().map(|(_, part)| part);
            let (sender, future) = match below {
                None => stand_in(program, frames, &actor, name),
                Some(part) => {
                    // The place of the call is found on a whole stack.
                    let count = part.len();
                    frames.append(part);
                    let made = stand_in(program, frames, &actor, name);
                    let start = frames.len() - count;
                    *part = frames.split_off(start);
                    let mut wait = Frame::steps(Steps::Wait(futures::Wait {
                        future: made.1.clone(),
                        limit: limit.unwrap_or_default(),
                    }));
                    wait.target = target;
                    part.push(wait);
                    made
                }
            };
            drop(future);
            // The new first call takes the place of the sender.
            parts.push((at - 1, vec![sender, frame]));
            continue;
        }
        let (_, part) = parts.last_mut().expect("the lowest call serves an actor");
        part.push(frame);
    }
    // The upper ones give their senders back what they were doing.
    while let Some((first, mut part)) = parts.pop() {
        let is_over = part.len() == 2;
        let served = &mut part[1];
        let result = std::mem::replace(&mut served.vars[0], Value::Nil);
        let Some(Steps::Serve(serving)) = served.steps.as_deref_mut() else {
            unreachable!("the call after the sender serves an actor");
        };
        let actor = serving.actor().clone();
        if is_over {
            let answer = serving.answer(result);
            let future = part[0].reply().cloned().expect("it stands for the sender");
            match answer {
                Ok(value) => {
                    future.set(Answer::Value(value));
                    frames.end_hook(&future);
                }
                Err(fault) => {
                    future.set(Answer::Panic(fault.at(future.span)));
                    frames.mail.note_failed(future);
                }
            }
            continue;
        }
        serving.detach();
        let about = actor.actor().expect("only actors serve messages");
        let state = about.state.replace(State::Parked);
        let parked = Parked {
            frames: part,
            first,
            state,
        };
        about.parked.replace(Some(Box::new(parked)));
    }
}

/// The actor goes on with the message that was put aside. `false` if there is none.
pub(super) fn go_on_with(
    program: &Program,
    frames: &mut Stack,
    actor: &Rc<Object>,
) -> Result<bool, Stop> {
    if !actor.is_parked() {
        return Ok(false);
    }
    if actor.is_stopped() {
        drop_parked(program, actor, &mut frames.mail);
        return Ok(true);
    }
    let about = actor.actor().expect("only actors are put aside");
    let count = about
        .parked
        .borrow()
        .as_ref()
        .map_or(0, |parked| parked.frames.len());
    if frames.len() + count > MAX_CALLS {
        let exit = panic(program, frames, Fault::new(ErrorKind::Recursion, TOO_DEEP));
        return leave(program, frames, exit).map(|()| true);
    }
    let parked = about.parked.take().expect("it is there");
    let to = frames.len();
    about.state.set(parked.state);
    for (i, mut frame) in parked.frames.into_iter().enumerate() {
        frame.shift(parked.first, to);
        if i == 1
            && let Some(Steps::Serve(serving)) = frame.steps.as_deref_mut()
        {
            serving.attach(frames.server());
        }
        let until = frame.limit().and_then(|limit| limit.until);
        frames.push(frame);
        if let Some(until) = until {
            frames.note_limit(to + i, until);
        }
    }
    Ok(true)
}

/// The actor falls or stops, so its message will never end.
pub fn drop_parked(program: &Program, actor: &Object, mail: &mut futures::Mail) {
    let Some(about) = actor.actor() else {
        return;
    };
    let Some(parked) = about.parked.take() else {
        return;
    };
    let future = parked.future().clone();
    drop(parked);
    about.state.set(State::Idle);
    if future.is_ready() {
        return;
    }
    let text = falls::why_down(program, actor);
    future.set(futures::missed(&future, text));
    if actor.is_stopped() {
        mail.note_failed(future);
    }
}
