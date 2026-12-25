//! `acc.async.name(...)`: a message whose answer nobody waits for yet. `acc.async` has the type of
//! the actor, so the call after it is checked like any other, and only its result is a `Future`.

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Arg, BlockArg, Expr, ExprKind};

use super::raises::{Fault, error_list};
use super::{Builder, split_bang};
use crate::names::ASYNC;
use crate::{InstrKind, SpreadCall, Ty, VarId};

pub const OWN_ASYNC: &str =
    "an actor already has `async`: `acc.async.name(...)` does not wait for the answer";

/// Whether this can be `acc.async`.
fn is_async(expr: &Expr) -> bool {
    matches!(
        &expr.kind,
        ExprKind::Call { receiver: Some(_), name, .. } if split_bang(name).0 == ASYNC
    )
}

impl Builder<'_> {
    /// The object before the dot of a call. Only here it can be `acc.async`.
    pub fn before_call(&mut self, receiver: &Expr, safe: bool) -> VarId {
        let place = is_async(receiver).then_some(receiver.span);
        let around = std::mem::replace(&mut self.f.async_at, place);
        let object = self.before_dot(receiver, safe);
        self.f.async_at = around;
        object
    }

    fn is_actor_value(&self, value: VarId) -> bool {
        let class = self.f.vars[value].ty.class();
        class.is_some_and(|id| self.cx.classes[id].is_actor())
    }

    /// `acc.async`, if `name` is this word and there is an actor before it.
    pub fn async_of(
        &mut self,
        actor: VarId,
        (name, args, block): (&str, &[Arg], Option<&BlockArg>),
        span: Span,
    ) -> Option<VarId> {
        if split_bang(name).0 != ASYNC || !self.is_actor_value(actor) {
            return None;
        }
        let is_first = !self.f.sent.contains(&actor);
        let is_plain = name == ASYNC && args.is_empty() && block.is_none();
        if self.f.async_at.take() != Some(span) || !is_first || !is_plain {
            let message = "after `async` there must be a call of a method: `acc.async.name(...)`";
            self.cx.error(span, message);
            self.check_rest(name, args, block);
            return Some(self.emit(InstrKind::Nil, span));
        }
        let call = self.method_call(actor, ASYNC, false, Vec::new(), &[], None);
        let ty = self.f.vars[actor].ty;
        let value = self.emit(call, span);
        self.f.vars[value].ty = ty;
        self.f.sent.insert(value);
        Some(value)
    }

    /// `acc.async.find!(1)`: there is no answer yet. And what the language itself gives to every
    /// value is not a message.
    pub fn check_sent(&mut self, receiver: VarId, written: &str, span: Span) {
        let (name, bang) = split_bang(written);
        if !self.f.sent.contains(&receiver) {
            return;
        }
        if matches!(name, "to_s" | "hash") {
            let message = format!("not supported yet: `{name}` after `async`");
            self.cx.error(span, message);
        } else if bang {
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
            Fault::Down => None,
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
