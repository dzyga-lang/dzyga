//! `1 + 1  # => 2` in an example from a comment.

use dzyga_syntax::ast::{Expect, Expected};

use super::Builder;
use crate::{BinaryOp, InstrKind, Literal, Ty, VarId};

impl Builder<'_> {
    pub fn command_result(&mut self, expect: &Expect) {
        let span = expect.span;
        let unexpected = |expected: &str, got| InstrKind::Unexpected {
            what: "example",
            expected: expected.into(),
            got,
        };
        match &expect.result {
            Expected::Value(expected) => {
                let value = self.value_as(&expect.command, Ty::Unknown);
                let got = self.emit(InstrKind::Shown(value), span);
                let written = self.emit(InstrKind::Str(expected.as_str().into()), span);
                let same = InstrKind::Binary {
                    op: BinaryOp::Eq,
                    left: got,
                    right: written,
                    literal: Literal::Other,
                };
                let same = self.emit(same, span);
                let (after, other) = (self.block(), self.block());
                self.branch(same, after, other);
                self.f.current = other;
                let known = self.flow_now();
                self.emit(unexpected(expected, Some(got)), span);
                self.end(crate::End::Jump(after));
                self.f.current = after;
                self.flow = known;
            }
            Expected::Error(path) => {
                let Some(caught) = self.caught(path) else {
                    return;
                };
                let expected = format!("raises {}", self.error_names(&[caught]));
                let value = self.var(None);
                let command = &expect.command;
                let code = |b: &mut Self| {
                    b.scoped(|b| {
                        let result = b.value_as(command, Ty::Unknown);
                        b.emit_to(value, InstrKind::Move(result), command.span);
                    });
                };
                let failed = |b: &mut Self, raised: Option<VarId>| {
                    let got = raised.unwrap_or_else(|| b.emit(InstrKind::Shown(value), span));
                    b.emit(unexpected(&expected, Some(got)), span);
                };
                self.expect_error(&[caught], code, failed, (command.span, span));
            }
        }
    }
}
