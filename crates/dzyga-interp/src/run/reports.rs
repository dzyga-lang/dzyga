//! `on_error`: gets the errors that nobody has caught. It runs where the log is printed, between two
//! commands of the program, on the same stack. What breaks because of it goes only to the log.

use std::collections::VecDeque;
use std::io;
use std::rc::Rc;
use std::time::Duration;

use dzyga_ir::{ClassId, Program};
use dzyga_syntax::{Error, Span};

use super::park::park;
use super::{Exit, Frame, Stack, Stop, place, push};
use crate::actors::State;
use crate::falls::Record;
use crate::fault::Broken;
use crate::output::Output;
use crate::steps::Steps;
use crate::stopping::Asked;
use crate::value::{Object, Value};

/// How many errors can wait.
const SIZE: usize = 100;

/// How long it can work in a program that stops, for all errors together.
const LIMIT: Duration = Duration::from_secs(5);

const TOO_LATE: &str = "`on_error` did not end in 5 seconds";

/// An error for `on_error`.
#[derive(Clone)]
pub struct Report {
    pub broken: Broken,
    /// The actor that has fallen or has not answered.
    pub actor: Option<ClassId>,
}

/// The errors that wait for `on_error`.
#[derive(Default)]
pub struct Reports {
    waiting: VecDeque<Report>,
    /// How many did not fit or came too late.
    skipped: usize,
    /// How much time of a program that stops is already spent.
    spent: Duration,
    /// When this time is over, if it goes now.
    until: Option<Duration>,
}

impl Reports {
    pub fn add(&mut self, report: Report) {
        if self.waiting.len() < SIZE {
            self.waiting.push_back(report);
        } else {
            self.skipped += 1;
        }
    }

    pub fn are_waiting(&self) -> bool {
        !self.waiting.is_empty() || self.skipped > 0
    }

    fn skip_all(&mut self) {
        self.skipped += self.waiting.len();
        self.waiting.clear();
    }

    pub fn has_limit(&self) -> bool {
        self.until.is_some()
    }
}

/// Runs `on_error` for one error after another.
#[derive(Default)]
pub struct Reporting {
    /// The place of the error that it works with now.
    pub place: Option<Span>,
    /// How it has ended the last time, if this was an error.
    failed: Option<Error>,
    /// The program stops already, so `exit` does not change its code.
    is_ending: bool,
    /// The actor that waits below and what it was doing.
    below: Option<(Rc<Object>, State)>,
}

impl Reporting {
    pub fn catch(
        &mut self,
        program: &Program,
        exit: Exit,
        caught: &mut Vec<Rc<Object>>,
    ) -> Option<Exit> {
        match exit {
            Exit::Panic(mut broken, fall) => {
                if fall.is_held() || broken.is_final() {
                    broken.is_told = true;
                    return Some(Exit::Panic(broken, fall));
                }
                caught.extend(fall.into_actors());
                self.failed = Some(broken.error(program));
            }
            Exit::Raise(Value::Error(error), fall) => {
                caught.extend(fall.into_actors());
                self.failed = Some(Error {
                    span: error.place.expect("`raise` has recorded the place"),
                    message: error.title(program),
                });
            }
            Exit::Quit { .. } if self.is_ending => {}
            exit => return Some(exit),
        }
        None
    }
}

impl Drop for Reporting {
    fn drop(&mut self) {
        if let Some((actor, state)) = self.below.take()
            && actor.state() == Some(State::Waiting)
        {
            actor.set_state(state);
        }
    }
}

impl Frame {
    pub fn is_reporting(&self) -> bool {
        matches!(self.as_steps(), Some(Steps::Report(_)))
    }
}

impl Stack<'_> {
    pub(super) fn print_records(
        &mut self,
        program: &Program,
        output: &mut Output,
    ) -> io::Result<()> {
        for mut record in self.records.drain(..) {
            record.print(program, output)?;
            // A random test of a contract looks only for its own error.
            let is_whole = output.watch.is_none();
            let is_wanted = |report: &Report| is_whole && program.handler(report.actor).is_some();
            if let Some(report) = record.report.take().filter(is_wanted) {
                self.reports.add(report);
            }
        }
        Ok(())
    }

    /// Puts `on_error` on the top if it has something to do. `false` if it has nothing.
    pub(super) fn report(&mut self) -> bool {
        if !self.reports.are_waiting() || self.iter().any(Frame::is_reporting) {
            return false;
        }
        let mut reporting = Reporting::default();
        if let Some(actor) = self.server() {
            let state = actor.state().expect("only actors serve messages");
            actor.set_state(State::Waiting);
            reporting.below = Some((actor, state));
        }
        self.push(Frame::steps(Steps::Report(reporting)));
        true
    }

    /// Whether the code that runs now works for `on_error`. Then its errors go only to the log.
    pub fn is_quiet(&self) -> bool {
        let mut frames = self.iter().rev();
        let found = frames.find_map(|frame| match frame.reply() {
            Some(future) => Some(future.is_quiet.get()),
            None => frame.is_reporting().then_some(true),
        });
        found.unwrap_or(false)
    }

    fn stops(&self) -> bool {
        self.is_stopping || self.asked.is_noted()
    }

    /// The time of `on_error` goes only while the program stops.
    pub fn start_report_clock(&mut self) {
        if self.reports.until.is_none() && self.stops() {
            let left = LIMIT.saturating_sub(self.reports.spent);
            self.reports.until = Some(self.now() + left);
        }
    }

    pub(super) fn stop_report_clock(&mut self) {
        if self.is_ending {
            return;
        }
        if let Some(until) = self.reports.until.take() {
            let left = until.saturating_sub(self.now());
            self.reports.spent = LIMIT.saturating_sub(left);
        }
    }

    pub(super) fn is_report_late(&self) -> bool {
        self.reports.until.is_some_and(|until| until <= self.now())
    }

    /// The time is over. `false` if `on_error` has already ended and only its messages are left.
    pub(super) fn give_up_report(&mut self, program: &Program) -> bool {
        let Some(top) = self.iter().position(Frame::is_reporting) else {
            return false;
        };
        let error = Error {
            span: place(program, self),
            message: TOO_LATE.into(),
        };
        // Its actors have not ended their messages, and the program will tell about them.
        let served = self
            .iter()
            .skip(top)
            .position(|one| one.serving().is_some());
        if let Some(served) = served.map(|served| top + served)
            && self[served..].iter().all(Frame::can_park)
        {
            let above = self.split_off(served);
            park(program, self, above);
        }
        self.truncate(top + 1);
        self.reports.skip_all();
        if let Some(Steps::Report(reporting)) = self[top].steps.as_deref_mut() {
            reporting.failed = Some(error);
        }
        true
    }

    /// The program has stopped with this. If `on_error` has to know, shows it first.
    pub(super) fn report_stop(
        &mut self,
        program: &Program,
        output: &mut Output,
        stop: Stop,
    ) -> io::Result<Stop> {
        let broken = self.broken.take();
        if !program.has_handlers() || !output.is_whole {
            return Ok(stop);
        }
        if let Some(broken) = broken.filter(|_| program.on_error.is_some()) {
            let actor = None;
            self.reports.add(Report { broken, actor });
        }
        if !self.has_reports(true) {
            return Ok(stop);
        }
        output.show_stop(program, stop)
    }

    /// Whether `on_error` or a message from it still has something to do.
    pub(super) fn has_reports(&self, is_whole: bool) -> bool {
        self.reports.are_waiting() || is_whole && self.mail.has_quiet()
    }

    /// Nothing of the program runs any more, except for `on_error` and the messages from it. The next
    /// part of a test still needs its messages.
    pub(super) fn start_ending(&mut self, program: &Program, is_whole: bool) {
        self.clear();
        self.limits.clear();
        self.asked = Asked::default();
        self.is_stopping = true;
        self.is_ending = true;
        self.start_report_clock();
        if is_whole {
            self.mail.forget(program);
            self.push(Frame::steps(Steps::Finish(Some(Value::Nil))));
        } else {
            self.report();
        }
    }

    /// The program ends right now, so nobody gets the rest.
    pub(super) fn skip_reports(&mut self, output: &mut Output) -> io::Result<()> {
        self.reports.skip_all();
        self.print_skipped(output)
    }

    fn print_skipped(&mut self, output: &mut Output) -> io::Result<()> {
        let skipped = std::mem::take(&mut self.reports.skipped);
        if skipped == 0 {
            return Ok(());
        }
        let (value, shown) = (Value::Int(skipped as i64), skipped.to_string());
        let values = [("count", &value, &*shown)];
        output.log("error", "on_error skipped", values.into_iter())
    }
}

/// The top call is `Steps::Report`: the next error, or the end.
pub(super) fn go_on(
    program: &Program,
    frames: &mut Stack,
    output: &mut Output,
) -> Result<(), Stop> {
    frames.print_records(program, output)?;
    let is_ending = frames.stops();
    if is_ending && frames.is_report_late() {
        frames.reports.skip_all();
    }
    let next = frames.reports.waiting.pop_front();
    let func = next
        .as_ref()
        .and_then(|report| program.handler(report.actor));
    let frame = frames.last_mut().expect("it is running now");
    frame.vars[0] = Value::Nil;
    let Some(Steps::Report(reporting)) = frame.steps.as_deref_mut() else {
        unreachable!("this is the call that runs `on_error`");
    };
    let failed = reporting.failed.take();
    if let Some(error) = &failed {
        let at = Record::place(output.sources(), error.span);
        let texts = [("error", error.message.clone()), ("at", at)];
        let values = texts.map(|(name, text)| (name, Value::Str(text.into())));
        let values = values.map(|(name, value)| (name, value.shown(program), value));
        let values = values
            .iter()
            .map(|(name, shown, value)| (*name, value, &**shown));
        output.log("error", "on_error failed", values)?;
    }
    let (Some(report), Some(func)) = (next, func) else {
        frames.print_skipped(output)?;
        frames.pop();
        frames.stop_report_clock();
        return Ok(());
    };
    reporting.place = Some(report.broken.span);
    reporting.is_ending = is_ending;
    let at = Record::place(output.sources(), report.broken.span);
    let actor = report
        .actor
        .map(|class| program.classes[class].name.clone());
    let mut args = vec![
        report.broken.value(program),
        Value::Str(at.into()),
        actor.map_or(Value::Nil, Value::Str),
    ];
    args.truncate(program.functions[func].params);
    let mut called = Frame::new(program, func, args, 0);
    called.discard = true;
    frames.start_report_clock();
    push(program, frames, called)
}
