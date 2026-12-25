//! `every`, `after` and `on` of an actor, and `Events.publish(...)`. `Events` is not a class: the name
//! only has this method, and an own declaration with this name hides it.

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Arg, BlockArg, ClassKind, Def, Expr, ExprKind, Timer, TimerCode};
use dzyga_syntax::is_hidden;

use super::library::DURATION;
use super::scopes::{Missing, ScopeId};
use super::{Builder, Context, split_bang};
use crate::names::EVENTS;
use crate::{Bang, InstrKind, TimerSource, Ty, VarId};

pub const NOT_A_VALUE: &str =
    "`Events` is not a value, call its method: `Events.publish(RateChanged.new(rate: 42))`";

const PUBLISH: &str = "Events.publish";

const FORM: &str = "`Events.publish` takes one event: `Events.publish(RateChanged.new(rate: 42))`";

impl Context {
    /// The type after `on` has to be a class or a struct of the program.
    pub fn check_event(&mut self, scope: ScopeId, def: &Def) {
        let Some(ty) = def.params.first().and_then(|param| param.ty.as_ref()) else {
            return;
        };
        if !is_hidden(&def.name) {
            return;
        }
        let id = match self.written(scope, ty) {
            // `check_type` tells about the name.
            Ty::Unknown => return,
            Ty::Class(id) | Ty::Struct(id) => Some(id),
            _ => None,
        };
        let id = id.filter(|id| {
            let class = &self.classes[*id];
            let is_own = !class.is_config && self.known_library_class(&class.name) != Some(*id);
            is_own && matches!(class.kind, ClassKind::Class | ClassKind::Struct)
        });
        match id {
            None => {
                let message = "an event is a class or a struct of the program: \
                               `on RateChanged do |event|`";
                self.type_error(ty.span, message.into());
            }
            Some(id) if !self.classes[id].params.is_empty() => {
                let message = "not supported yet: a type with types in parentheses after `on`";
                self.error(ty.span, message);
            }
            Some(_) => {}
        }
    }
}

impl Builder<'_> {
    pub fn timer(&mut self, timer: &Timer, span: Span) -> VarId {
        let word = timer.word.text();
        let wanted = self.cx.library_class(DURATION).map(Ty::Struct);
        let time = self.value_as(&timer.time, wanted.unwrap_or_default());
        let got = self.f.vars[time].ty;
        if let Some(wanted) = wanted
            && !matches!(got, Ty::Unknown | Ty::Dynamic)
            && got != wanted
        {
            let got = self.cx.type_name(got);
            let message = format!("`{word}` takes `Duration`, found `{got}`: `5.seconds`");
            self.type_error(timer.time.span, message);
        }
        let code = match &timer.code {
            TimerCode::Method(name) => TimerSource::Method(name.as_str().into()),
            TimerCode::Lambda(code) => TimerSource::Lambda(self.value(code)),
        };
        let actor = self.self_value(timer.word_span);
        let kind = InstrKind::Timer {
            actor,
            word: timer.word,
            time,
            code,
        };
        self.emit(
            kind,
            Span {
                end: timer.word_span.end,
                ..span
            },
        )
    }

    /// Whether this is the built-in `Events`.
    pub fn is_events(&self, receiver: &Expr) -> bool {
        matches!(&receiver.kind, ExprKind::Const(name) if name == EVENTS)
            && matches!(
                self.cx.find_path(self.scope, &[EVENTS]),
                Err(Missing::Error(_))
            )
    }

    pub fn events(
        &mut self,
        written: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let (name, bang) = split_bang(written);
        let problem = if name != "publish" {
            Some(format!(
                "`Events` has no method `{name}`, there is only `Events.publish(...)`"
            ))
        } else if bang && let Err(message) = Bang::Useless.check(PUBLISH) {
            Some(message)
        } else if block.is_some() {
            Some("`Events.publish` does not take a block".into())
        } else {
            match args {
                [arg] if arg.name.is_none() && !arg.is_splat() => {
                    let value = self.value(&arg.value);
                    return self.emit(InstrKind::Publish(value), span);
                }
                _ => Some(FORM.into()),
            }
        };
        if let Some(problem) = problem {
            self.cx.error(span, problem);
        }
        let args: Vec<Arg> = args.iter().filter(|arg| !arg.is_splat()).cloned().collect();
        self.check_rest(name, &args, block);
        self.emit(InstrKind::Nil, span)
    }
}
