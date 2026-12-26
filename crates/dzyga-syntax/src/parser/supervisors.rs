//! `supervisor Root ... end`: which actors the program starts and what happens when they fall. In
//! other places `supervisor`, `restart`, `limit`, `child` and `pool` are ordinary names.

use super::{Keyword, Op, Parsed, Parser, TokenKind, fail};
use crate::Span;
use crate::ast::{Expr, ExprKind, Limit, Restart, Supervised, Supervisor};

const LINES: &str = "in `supervisor` there can only be `restart :one`, `limit 3, within: \
                     5.seconds`, `child Metrics`, `pool Mailer, size: 4` and `on_error Metrics do |e|`";
const RESTART: &str = "write `restart :one`, `restart :all` or `restart :rest`";
const LIMIT: &str = "write it like this: `limit 3, within: 5.seconds`, with numbers right here";
const POOL: &str = "write it like this: `pool Mailer, size: 4`, with a number more than zero";
pub(super) const ONLY_IN_FILE: &str = "`supervisor` is only allowed directly in a file";

impl Parser<'_> {
    /// Whether `supervisor Root` starts here, maybe with an error.
    pub(super) fn at_supervisor(&self) -> bool {
        // `supervisor x` is a call of an own function.
        self.declares(self.pos, "supervisor")
            && !self.locals.iter().any(|name| name == "supervisor")
    }

    pub(super) fn supervisor(&mut self) -> Parsed<Expr> {
        let word = self.span();
        if self.in_def || self.in_module || self.class_fields.is_some() || self.depth > self.level {
            return fail(word, ONLY_IN_FILE);
        }
        self.pos += 1;
        let small = "the name of a supervisor starts with a capital letter: `supervisor Root`";
        let name = self.declared_path("the name `Root`", small)?;
        if name.path != ["Root"] {
            let message = "not supported yet: a supervisor with another name, for now there is \
                           only `supervisor Root`";
            return fail(name.span, message);
        }
        self.newline_after_header()?;
        self.skip_newlines();
        let mut supervisor = Supervisor {
            name_span: name.span,
            restart: None,
            limit: None,
            lines: Vec::new(),
            handlers: Vec::new(),
        };
        while self.peek().is_some() && !self.at_keyword(Keyword::End) {
            self.supervisor_line(&mut supervisor)?;
            self.end_of_line()?;
            self.skip_newlines();
        }
        self.close(word)?;
        Ok(self.expr(word.start, ExprKind::Supervisor(Box::new(supervisor))))
    }

    fn supervisor_line(&mut self, supervisor: &mut Supervisor) -> Parsed<()> {
        let word = self.span();
        let once = |is_new: bool| {
            if is_new {
                return Ok(());
            }
            let message = format!("`{}` is already written above", self.text(word));
            fail(word, message)
        };
        match self.peek() {
            Some(TokenKind::Name(name)) if name == "restart" => {
                once(supervisor.restart.is_none())?;
                self.pos += 1;
                supervisor.restart = Some(self.restart(word)?);
            }
            Some(TokenKind::Name(name)) if name == "limit" => {
                once(supervisor.limit.is_none())?;
                self.pos += 1;
                supervisor.limit = Some(self.limit(word)?);
            }
            Some(TokenKind::Name(name)) if name == "child" || name == "pool" => {
                let is_pool = name == "pool";
                self.pos += 1;
                let small = "the name of an actor starts with a capital letter: `child Metrics`";
                let name = self.declared_path("the name of an actor", small)?.in_file();
                let size = if is_pool {
                    Some(self.pool_size(name.span)?)
                } else {
                    None
                };
                supervisor.lines.push(Supervised { name, size });
            }
            Some(TokenKind::Name(name)) if name == "on_error" => {
                supervisor.handlers.push(self.actor_on_error()?);
            }
            _ => return fail(word, LINES),
        }
        Ok(())
    }

    fn restart(&mut self, word: Span) -> Parsed<Restart> {
        let restart = match self.peek() {
            Some(TokenKind::Symbol(name)) => match name.as_str() {
                "one" => Restart::One,
                "all" => Restart::All,
                "rest" => Restart::Rest,
                _ => return fail(self.span(), RESTART),
            },
            _ => return fail(self.here_or(word), RESTART),
        };
        self.pos += 1;
        Ok(restart)
    }

    /// `3, within: 5.seconds`. The part with seconds is the same as an ordinary `5.seconds`, but the
    /// limit is known before the program starts, so there can be only a number.
    fn limit(&mut self, word: Span) -> Parsed<Limit> {
        let restarts = self.number(word, LIMIT)?;
        let last = self.tokens[self.pos - 1].span;
        self.option("within", last, LIMIT)?;
        let start = self.here_or(last);
        let seconds = self.number(last, LIMIT)?;
        if !(self.eat_op(Op::Dot) && self.at_name("seconds")) || seconds == 0 {
            return fail(start, LIMIT);
        }
        self.pos += 1;
        Ok(Limit { restarts, seconds })
    }

    fn pool_size(&mut self, name: Span) -> Parsed<usize> {
        self.option("size", name, POOL)?;
        let start = self.here_or(name);
        match usize::try_from(self.number(name, POOL)?) {
            Ok(size) if size > 0 => Ok(size),
            _ => fail(start, POOL),
        }
    }

    /// `, name:`
    fn option(&mut self, name: &str, before: Span, message: &str) -> Parsed<()> {
        if !self.eat_op(Op::Comma) {
            return fail(self.here_or(before), message);
        }
        self.skip_newlines();
        if !(self.at_name(name) && self.next_is(Op::Colon)) {
            return fail(self.here_or(before), message);
        }
        self.pos += 2;
        Ok(())
    }

    pub(super) fn number(&mut self, before: Span, message: &str) -> Parsed<u64> {
        let Some(TokenKind::Int(number)) = self.peek() else {
            return fail(self.here_or(before), message);
        };
        let number = *number;
        self.pos += 1;
        Ok(number)
    }

    /// This place, or the word before it if the line has ended.
    pub(super) fn here_or(&self, before: Span) -> Span {
        match self.peek() {
            None | Some(TokenKind::Newline) => before,
            Some(_) => self.span(),
        }
    }
}
