//! `single actor Metrics` and `main actor Ui`: a word before an ordinary `actor`. In other places
//! `single` and `main` are ordinary names.

use super::{Keyword, Parsed, Parser, TokenKind, fail};
use crate::Span;
use crate::ast::{ClassKind, Expr, ExprKind, Single};

impl Parser<'_> {
    /// The word at this token, if an actor is declared after it, maybe with an error.
    pub(super) fn single(&self, at: usize) -> Option<Single> {
        let single = self.single_word(at)?;
        let next = self.after_space(at + 1)?;
        let declares = match next {
            TokenKind::Name(word) if word == "actor" => matches!(
                self.after_space(at + 2),
                Some(TokenKind::Const(_) | TokenKind::Name(_))
            ),
            TokenKind::Name(_) => {
                self.single_word(at + 1).is_some()
                    && matches!(self.after_space(at + 2), Some(TokenKind::Name(word)) if word == "actor")
            }
            TokenKind::Keyword(
                Keyword::Class
                | Keyword::Struct
                | Keyword::Enum
                | Keyword::Module
                | Keyword::Mixin
                | Keyword::Def,
            ) => true,
            _ => false,
        };
        declares.then_some(single)
    }

    fn single_word(&self, at: usize) -> Option<Single> {
        match &self.tokens.get(at)?.kind {
            TokenKind::Name(word) if word == "single" => Some(Single::Single),
            TokenKind::Name(word) if word == "main" => Some(Single::Main),
            _ => None,
        }
    }

    fn after_space(&self, at: usize) -> Option<&TokenKind> {
        let token = self.tokens.get(at).filter(|token| token.space_before);
        token.map(|token| &token.kind)
    }

    /// We are at the word before `actor`.
    pub(super) fn single_actor(&mut self, single: Single) -> Parsed<Expr> {
        let (start, word) = (self.span(), single.word());
        if self.in_def || self.depth > self.level || self.class_fields.is_some() {
            let message = format!("`{word} actor` is only allowed directly in a file or a module");
            return fail(start, message);
        }
        if let Some(second) = self.single_word(self.pos + 1) {
            let message = format!(
                "write only one of these words before `actor`: `{word}` or `{}`",
                second.word()
            );
            return fail(self.tokens[self.pos + 1].span, message);
        }
        self.pos += 1;
        if !matches!(self.peek(), Some(TokenKind::Name(_))) {
            let message = format!("`{word}` is only allowed before `actor`: `{word} actor Cache`");
            return fail(start, message);
        }
        let mut actor = self.class(ClassKind::Actor)?;
        actor.span = Span {
            start: start.start,
            end: actor.span.end,
        };
        if let ExprKind::Class(class) = &mut actor.kind {
            class.single = Some(single);
        }
        Ok(actor)
    }
}
