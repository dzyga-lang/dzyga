//! `on_error do |e, place, actor| ... end`: what to do with an error that nobody has caught. In
//! `supervisor` it has the name of an actor. In other places `on_error` is an ordinary name.

use super::timers::hidden;
use super::{Keyword, Op, Parsed, Parser, TokenKind, fail};
use crate::Span;
use crate::ast::{Def, Expr, ExprKind, Handler, Param, Type, TypeKind};

const ON_ERROR: &str = "on_error";

/// The name of its function.
const ON_ERROR_CODE: &str = "on_error#";

pub const ONLY_IN_FILE: &str = "`on_error` is only allowed directly in a file";
const FORM: &str = "write it like this: `on_error do |e, place, actor|`";
const ACTOR_FORM: &str = "write it like this: `on_error Billing do |e, place, actor|`";

/// The most parameters it can have, with the names of their types.
const PARAMS: [&str; 3] = ["Error", "String", "String"];

impl Parser<'_> {
    /// Whether `on_error do` starts here, maybe with an error.
    pub(super) fn at_on_error(&self) -> bool {
        let next = self.tokens.get(self.pos + 1);
        let opens = next.is_some_and(|next| {
            next.kind == TokenKind::Keyword(Keyword::Do)
                || matches!(next.kind, TokenKind::Const(_)) && next.space_before
        });
        // In a `def` it is a call of an own function with a block.
        opens
            && !self.in_def
            && self.at_name(ON_ERROR)
            && !self.locals.iter().any(|name| name == ON_ERROR)
    }

    pub(super) fn on_error(&mut self) -> Parsed<Expr> {
        let word = self.bump_span();
        if self.in_module || self.class_fields.is_some() || self.depth > self.level {
            return fail(word, ONLY_IN_FILE);
        }
        if !self.at_keyword(Keyword::Do) {
            let message = format!(
                "this `on_error` is for all errors, {FORM}. For one actor it is in `supervisor Root`"
            );
            return fail(self.span(), message);
        }
        let (def, span) = self.error_code(word, ON_ERROR_CODE.into(), FORM)?;
        Ok(Expr {
            kind: ExprKind::OnError(Box::new(def)),
            span,
        })
    }

    /// `on_error Billing do |e|` in `supervisor`.
    pub(super) fn actor_on_error(&mut self) -> Parsed<Handler> {
        let word = self.bump_span();
        if !matches!(self.peek(), Some(TokenKind::Const(_))) && !self.at_op(Op::ColonColon) {
            let message = format!("`on_error` in `supervisor` is for one actor, {ACTOR_FORM}");
            return fail(self.here_or(word), message);
        }
        let actor = self
            .declared_path("the name of an actor", ACTOR_FORM)?
            .in_file();
        if !self.at_keyword(Keyword::Do) {
            return fail(self.here_or(actor.span), ACTOR_FORM);
        }
        let name = format!("{ON_ERROR_CODE}{}", actor.path.join("::"));
        let (def, _) = self.error_code(word, name, ACTOR_FORM)?;
        Ok(Handler { actor, def })
    }

    /// From `do` to `end`.
    fn error_code(&mut self, word: Span, name: String, form: &str) -> Parsed<(Def, Span)> {
        let (params, body, span) = self.as_method(|p| {
            p.pos += 1;
            let params = p.error_params(form)?;
            p.macros.params.clone_from(&p.locals);
            let body = p.handler_body(word, "`on_error`")?;
            Ok((params, body, p.span_from(word.start)))
        })?;
        let code = hidden(name, word, params, body, span);
        Ok((code.def, span))
    }

    fn error_params(&mut self, form: &str) -> Parsed<Vec<Param>> {
        let mut params = Vec::new();
        if !self.eat_op(Op::Pipe) {
            return Ok(params);
        }
        for ty in PARAMS {
            let span = self.span();
            if !matches!(self.peek(), Some(TokenKind::Name(_))) {
                return fail(span, form);
            }
            let name = self.new_param("block")?;
            let is_actor = params.len() == 2;
            params.push(error_param(name, span, ty, is_actor));
            if self.eat_op(Op::Pipe) {
                return Ok(params);
            }
            if !self.at_op(Op::Comma) {
                break;
            }
            self.pos += 1;
        }
        fail(self.span(), form)
    }
}

fn error_param(name: String, span: Span, ty: &str, is_optional: bool) -> Param {
    let kind = TypeKind::Named {
        path: vec![ty.into()],
        args: Vec::new(),
    };
    let mut ty = Type {
        kind,
        span,
        named: None,
    };
    if is_optional {
        let kind = TypeKind::Optional(Box::new(ty));
        ty = Type {
            kind,
            span,
            named: None,
        };
    }
    Param {
        name,
        block: false,
        rest: false,
        borrow: None,
        borrow_span: span,
        ty: Some(ty),
        default: None,
        span,
    }
}
