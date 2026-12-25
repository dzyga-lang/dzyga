//! `shared Sessions : Table(String, User)`

use super::{Parsed, Parser, fail};
use crate::ast::{Expr, ExprKind, SharedTable, TypeKind};
use crate::{Op, TokenKind};

const EXAMPLE: &str = "`shared Sessions : Table(String, User)`";
pub(super) const ONLY_IN_FILE: &str = "`shared` is only allowed directly in a file or a module: \
                                       the table is one for the whole program";

impl Parser<'_> {
    /// Whether a shared table is declared here. In other places `shared` is an ordinary name.
    pub(super) fn at_shared(&self) -> bool {
        let kind = |at: usize| self.tokens.get(self.pos + at).map(|t| &t.kind);
        // Not a call of the function `shared`: a small name is a mistake only before a type.
        let small = matches!(kind(0), Some(TokenKind::Name(word)) if word == "shared")
            && matches!(kind(1), Some(TokenKind::Name(_)))
            && kind(2) == Some(&TokenKind::Op(Op::Colon));
        self.declares(self.pos, "shared") || small
    }

    pub(super) fn shared_table(&mut self) -> Parsed<Expr> {
        let word = self.span();
        if self.in_def || self.depth > self.level || self.class_fields.is_some() {
            return fail(word, ONLY_IN_FILE);
        }
        self.pos += 1;
        let name_span = self.span();
        let Some(TokenKind::Const(name)) = self.peek().cloned() else {
            let message =
                format!("the name of a shared table starts with a capital letter: {EXAMPLE}");
            return fail(name_span, message);
        };
        self.pos += 1;
        self.no_path("shared", &name)?;
        if !self.eat_op(Op::Colon) {
            let place = if self.at_line_end() {
                name_span
            } else {
                self.span()
            };
            let message =
                format!("a shared table needs the types of its keys and values: {EXAMPLE}");
            return fail(place, message);
        }
        let ty = self.ty()?;
        let span = ty.span;
        let parts = match ty.kind {
            TypeKind::Named { path, args } if path == ["Table"] => <[_; 2]>::try_from(args).ok(),
            _ => None,
        };
        let Some([key, value]) = parts else {
            let message = format!(
                "the type of a shared table is `Table` with the types of its keys and values: \
                 {EXAMPLE}"
            );
            return fail(span, message);
        };
        if self.at_op(Op::Assign) {
            let message = "a shared table has no first value: it is empty when the program starts";
            return fail(self.span(), message);
        }
        let table = SharedTable {
            name,
            name_span,
            key,
            value,
            ty: span,
        };
        Ok(self.expr(word.start, ExprKind::Table(Box::new(table))))
    }

    fn at_line_end(&self) -> bool {
        matches!(self.peek(), None | Some(TokenKind::Newline))
    }
}
