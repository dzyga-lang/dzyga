//! `key user_id : Int` and `idle_stop 10.minutes` in the body of an actor. In other places `key` and
//! `idle_stop` are ordinary names.

use super::{Op, Parsed, Parser, TokenKind, fail};
use crate::ast::{Class, ClassKind, IdleStop, Key};

const KEY: &str = "write it like this: `key user_id : Int`";
const IDLE_STOP: &str = "write it like this: `idle_stop 10.minutes` or `idle_stop 30.seconds`, with \
                         a number more than zero right here";

impl Parser<'_> {
    /// Whether the token with this number is the word before a field, maybe with an error.
    pub(super) fn at_key(&self, at: usize) -> bool {
        let is_word = matches!(self.tokens.get(at).map(|token| &token.kind),
            Some(TokenKind::Name(word)) if word == "key");
        let next = self.tokens.get(at + 1);
        is_word && next.is_some_and(|next| matches!(next.kind, TokenKind::Name(_)))
    }

    pub(super) fn at_idle_stop(&self) -> bool {
        self.at_name("idle_stop") && !self.next_is(Op::Colon)
    }

    pub(super) fn key(&mut self, class: &mut Class) -> Parsed<()> {
        let word = self.bump_span();
        if class.kind != ClassKind::Actor {
            return fail(word, "`key` is only allowed in an actor");
        }
        if class.key.is_some() {
            return fail(
                word,
                "an actor has only one `key`, it is already written above",
            );
        }
        if !self.next_is(Op::Colon) {
            return fail(self.span(), KEY);
        }
        self.field_member(None, false, class)?;
        let field = class.fields.last().expect("it was just added");
        if let Some(value) = &field.default {
            let message = "`key` has no default value: it comes from `at`";
            return fail(value.span, message);
        }
        class.key = Some(Key {
            name: field.name.clone(),
            span: word,
        });
        Ok(())
    }

    pub(super) fn idle_stop(&mut self, class: &mut Class) -> Parsed<()> {
        let word = self.bump_span();
        if class.kind != ClassKind::Actor {
            return fail(word, "`idle_stop` is only allowed in an actor with a `key`");
        }
        if class.idle_stop.is_some() {
            return fail(word, "`idle_stop` is already written above");
        }
        let start = self.here_or(word);
        let number = self.number(word, IDLE_STOP)?;
        let unit = if !self.eat_op(Op::Dot) {
            None
        } else if self.at_name("seconds") {
            Some(1)
        } else if self.at_name("minutes") {
            Some(60)
        } else {
            None
        };
        let seconds = unit.and_then(|unit| number.checked_mul(unit));
        let Some(seconds) = seconds.filter(|seconds| *seconds > 0) else {
            return fail(start, IDLE_STOP);
        };
        self.pos += 1;
        class.idle_stop = Some(IdleStop {
            seconds,
            span: word,
        });
        Ok(())
    }
}
