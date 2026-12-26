//! `type Rows = Hash(String, Array(Row))`: a second name for a type.

use super::{Parsed, Parser, fail};
use crate::ast::{Expr, ExprKind, TypeName};
use crate::{Op, TokenKind};

const EXAMPLE: &str = "`type Rows = Array(Int)`";

impl Parser<'_> {
    /// Whether `type Rows =` or `type Pairs(T) =` starts at this token. In other places `type` is
    /// an ordinary name: it is how a parameter `type : Type(T)` is usually called.
    pub(super) fn is_type_name(&self, at: usize) -> bool {
        let kind = |at: usize| self.tokens.get(at).map(|t| &t.kind);
        if !matches!(kind(at), Some(TokenKind::Name(word)) if word == "type")
            || !matches!(kind(at + 1), Some(TokenKind::Const(_) | TokenKind::Name(_)))
            || !self.tokens[at + 1].space_before
        {
            return false;
        }
        let mut next = at + 2;
        if kind(next) == Some(&TokenKind::Op(Op::LParen)) {
            let mut depth = 0_usize;
            loop {
                match kind(next) {
                    Some(TokenKind::Op(Op::LParen)) => depth += 1,
                    Some(TokenKind::Op(Op::RParen)) => depth -= 1,
                    None => return false,
                    _ => {}
                }
                next += 1;
                if depth == 0 {
                    break;
                }
            }
        }
        kind(next) == Some(&TokenKind::Op(Op::Assign))
    }

    /// We are at `type`.
    pub(super) fn type_name(&mut self) -> Parsed<Expr> {
        let word = self.span();
        if self.in_def || self.depth > self.level {
            return self.nested_declaration();
        }
        self.pos += 1;
        let name_span = self.span();
        let Some(TokenKind::Const(name)) = self.peek().cloned() else {
            let message =
                format!("the name of a type starts with a capital letter, for example {EXAMPLE}");
            return fail(name_span, message);
        };
        self.pos += 1;
        let params = self.type_params(&name)?;
        self.pos += 1;
        self.skip_newlines();
        let ty = self.ty()?;
        if self.at_op(Op::Pipe) {
            let message = format!(
                "a value of several types is an `enum`: write `enum {name}` with a variant for \
                 each of them"
            );
            return fail(self.span(), message);
        }
        let named = TypeName {
            name,
            name_span,
            params,
            ty,
        };
        Ok(self.expr(word.start, ExprKind::TypeName(Box::new(named))))
    }
}
