//! How long to wait for an actor: 5 seconds, or as `acc.within(30.seconds)` says.

use std::rc::Rc;
use std::time::Duration;

use dzyga_ir::{Bang, Program, WITHIN};
use dzyga_runtime::error_kind::ErrorKind;

use crate::fault::Fault;
use crate::run::{MethodCall, no_block};
use crate::value::{Object, Value};

const USUAL: Duration = Duration::from_secs(5);

/// How long to wait, and until when if somebody already waits.
#[derive(Clone, Copy, Debug)]
pub struct Limit {
    pub time: Duration,
    pub until: Option<Duration>,
}

impl Default for Limit {
    fn default() -> Self {
        Self::new(USUAL)
    }
}

impl Limit {
    pub fn new(time: Duration) -> Self {
        Self { time, until: None }
    }

    /// The moment when it is over.
    pub fn start(&mut self, now: Duration) -> Duration {
        *self.until.get_or_insert(now.saturating_add(self.time))
    }

    /// The text about an actor that has not answered.
    pub fn text(&self, program: &Program, actor: &Object) -> String {
        let name = &program.classes[actor.class].name;
        let time = self.time.as_secs();
        let word = if time == 1 { "second" } else { "seconds" };
        format!("{name} did not answer in {time} {word}")
    }
}

/// The beginning of a message: `acc.async`, `acc.within(30.seconds)` or both.
#[derive(Debug)]
pub struct Address {
    pub actor: Rc<Object>,
    pub limit: Limit,
    pub is_async: bool,
}

/// How many seconds are in this `Duration`. `None` if it is something else.
pub fn seconds(program: &Program, time: &Value) -> Result<Option<i64>, Fault> {
    let time = match time.inner() {
        Value::Struct(time) if Some(time.class) == program.duration => time.get(0, program)?,
        _ => return Ok(None),
    };
    let Value::Int(seconds) = time else {
        unreachable!("`Duration` checks its field");
    };
    Ok(Some(seconds))
}

/// `acc.within(30.seconds)`
pub fn within(program: &Program, actor: &Rc<Object>, call: &MethodCall) -> Result<Value, Fault> {
    call.check_bang(Bang::Useless, program)?;
    if call.block.is_some() {
        return Err(Fault::new(ErrorKind::Call, no_block(WITHIN)));
    }
    let time = match &call.args[..] {
        [time] if call.written.labels.is_empty() => time.inner(),
        _ => {
            return Err(Fault::new(
                ErrorKind::Call,
                "`within` takes the time: `acc.within(30.seconds).name(...)`",
            ));
        }
    };
    let seconds = seconds(program, time)?.ok_or_else(|| {
        let ty = time.type_name();
        let text =
            format!("`within` takes `Duration`, found `{ty}`: `acc.within(30.seconds).name(...)`");
        Fault::new(ErrorKind::Type, text)
    })?;
    match u64::try_from(seconds) {
        Ok(seconds) if seconds > 0 => Ok(Value::Post(Rc::new(Address {
            actor: actor.clone(),
            limit: Limit::new(Duration::from_secs(seconds)),
            is_async: false,
        }))),
        _ => Err(Fault::new(
            ErrorKind::Call,
            format!("the time in `within` must be more than 0, found {seconds} seconds"),
        )),
    }
}
