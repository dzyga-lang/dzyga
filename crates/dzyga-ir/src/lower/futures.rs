//! `acc.async.name(...)`: a message whose answer nobody waits for yet. `acc.async` has the type of
//! the actor, so the call after it is checked like any other, and only its result is a `Future`.
//! `acc.within(30.seconds)` is the same kind of a beginning, it says how long to wait.

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Arg, BlockArg, Expr, ExprKind};

use super::library::DURATION;
use super::raises::{Fault, error_list};
use super::{Builder, split_bang};
use crate::names::{AFTER, ASYNC, WITHIN};
use crate::{InstrKind, SpreadCall, Ty, VarId};

const OWN_ASYNC: &str =
    "an actor already has `async`: `acc.async.name(...)` does not wait for the answer";

const OWN_WITHIN: &str =
    "an actor already has `within`: `acc.within(30.seconds).name(...)` says how long to wait";

const OWN_AFTER: &str =
    "an actor already has `after`: `after 5.seconds do ... end` runs the code later";

const WITHIN_FORM: &str = "`within` takes the time, and after it there must be a call: `acc.within(30.seconds).name(...)`";

/// The text about an own name of an actor that the language already has.
pub fn taken(name: &str) -> Option<&'static str> {
    match name {
        ASYNC => Some(OWN_ASYNC),
        WITHIN => Some(OWN_WITHIN),
        AFTER => Some(OWN_AFTER),
        _ => None,
    }
}

/// Whether a call with this name can be only the beginning of a message.
pub fn is_beginning(written: &str) -> bool {
    matches!(split_bang(written).0, ASYNC | WITHIN)
}

impl Builder<'_> {
    /// The object before the dot of a call. Only here it can be `acc.async` or
    /// `acc.within(...)`.
    pub fn before_call(&mut self, receiver: &Expr, safe: bool) -> VarId {
        let is_begun = matches!(
            &receiver.kind,
            ExprKind::Call { receiver: Some(_), name, .. } if is_beginning(name)
        );
        let place = is_begun.then_some(receiver.span);
        let around = std::mem::replace(&mut self.f.async_at, place);
        let object = self.before_dot(receiver, safe);
        self.f.async_at = around;
        object
    }

    fn is_actor_value(&self, value: VarId) -> bool {
        let class = self.f.vars[value].ty.class();
        class.is_some_and(|id| self.cx.classes[id].is_actor())
    }

    /// `acc.async` or `acc.within(...)`, if `name` is this word and there is an actor before it.
    pub fn beginning(
        &mut self,
        actor: VarId,
        call: (&str, &[Arg], Option<&BlockArg>),
        span: Span,
    ) -> Option<VarId> {
        if !is_beginning(call.0) || !self.is_actor_value(actor) {
            return None;
        }
        Some(match split_bang(call.0).0 {
            WITHIN => self.within(actor, call, span),
            _ => self.async_of(actor, call, span),
        })
    }

    fn within(
        &mut self,
        actor: VarId,
        (name, args, block): (&str, &[Arg], Option<&BlockArg>),
        span: Span,
    ) -> VarId {
        let is_first = !self.f.sent.contains(&actor) && !self.f.limited.contains(&actor);
        let arg = match args {
            [arg] if arg.name.is_none() && !arg.is_splat() => Some(arg),
            _ => None,
        };
        let is_plain = name == WITHIN && block.is_none() && is_first;
        let is_here = self.f.async_at.take() == Some(span);
        let Some(arg) = arg.filter(|_| is_plain && is_here) else {
            self.cx.error(span, WITHIN_FORM);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        };
        let wanted = self.cx.library_class(DURATION).map(Ty::Struct);
        let time = self.value_as(&arg.value, wanted.unwrap_or_default());
        let got = self.f.vars[time].ty;
        if let Some(wanted) = wanted
            && got != Ty::Unknown
            && got != wanted
        {
            let got = self.cx.type_name(got);
            let message = format!("`within` takes `Duration`, found `{got}`: `30.seconds`");
            self.type_error(arg.value.span, message);
        }
        let call = self.method_call(actor, WITHIN, false, vec![time], &[], None);
        let ty = self.f.vars[actor].ty;
        let value = self.emit(call, span);
        self.f.vars[value].ty = ty;
        self.f.limited.insert(value);
        value
    }

    fn async_of(
        &mut self,
        actor: VarId,
        (name, args, block): (&str, &[Arg], Option<&BlockArg>),
        span: Span,
    ) -> VarId {
        let is_first = !self.f.sent.contains(&actor);
        let is_plain = name == ASYNC && args.is_empty() && block.is_none();
        if self.f.async_at.take() != Some(span) || !is_first || !is_plain {
            let message = "after `async` there must be a call of a method: `acc.async.name(...)`";
            self.cx.error(span, message);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        let call = self.method_call(actor, ASYNC, false, Vec::new(), &[], None);
        let ty = self.f.vars[actor].ty;
        let value = self.emit(call, span);
        self.f.vars[value].ty = ty;
        self.f.sent.insert(value);
        value
    }

    /// `acc.async.find!(1)`: there is no answer yet. And what the language itself gives to every
    /// value is not a message.
    pub fn check_sent(&mut self, receiver: VarId, written: &str, span: Span) {
        let (name, bang) = split_bang(written);
        let is_sent = self.f.sent.contains(&receiver);
        if !is_sent && !self.f.limited.contains(&receiver) {
            return;
        }
        if matches!(name, "to_s" | "hash") {
            let after = if is_sent { ASYNC } else { WITHIN };
            let message = format!("not supported yet: `{name}` after `{after}`");
            self.cx.error(span, message);
        } else if bang && is_sent {
            let message = format!(
                "there is no answer yet, `!` goes after `await`: `acc.async.{name}(...).await!`"
            );
            self.cx.error(span, message);
        }
    }

    /// Whether this is the call after `acc.async`.
    pub fn is_sent(&self, kind: &InstrKind) -> bool {
        let receiver = match kind {
            InstrKind::Method { receiver, .. } => receiver,
            InstrKind::Member { object, .. } => object,
            InstrKind::Spread(spread) => match &spread.call {
                SpreadCall::Method { receiver, .. } => receiver,
                _ => return false,
            },
            _ => return false,
        };
        self.f.sent.contains(receiver)
    }

    /// The call gives a `Future`, and everything that goes wrong comes to its `await`.
    pub fn note_sent(&mut self, target: VarId, kind: &InstrKind) {
        let (_, faults) = self.faults_of(kind);
        let raises = faults.iter().filter_map(|fault| match fault {
            Fault::Only(id) => Some(Some(*id)),
            Fault::Any | Fault::Unknown | Fault::Block => Some(None),
            Fault::Miss(_) => None,
        });
        let raises = error_list(raises.collect());
        if !raises.is_empty() && !self.cx.dynamic.is_empty() {
            self.f.raises_of.push((target, raises.clone()));
        }
        let result = self.f.vars[target].ty;
        // There is already an error message about this call.
        if result != Ty::Unknown {
            self.f.vars[target].ty = self.cx.types.future(result, raises);
        }
    }
}
