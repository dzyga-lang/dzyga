//! `assert`: the check and what it shows if it failed.

use dzyga_syntax::Op;
use dzyga_syntax::ast::{Expr, ExprKind};

use super::Builder;
use crate::{BinaryOp, Checked, InstrKind};

impl Builder<'_> {
    /// The place does not include a `try` before the condition, and `a && b` is two checks in a
    /// row.
    pub fn assert(&mut self, condition: &Expr) {
        let span = condition.span;
        let (op, left, right) = match &condition.kind {
            ExprKind::Try { word, value } => {
                self.may_raise();
                return self.checked_try(span, *word, |b| b.assert(value));
            }
            ExprKind::Binary {
                op: Op::AndAnd,
                left,
                right,
            } => {
                self.assert(left);
                return self.assert(right);
            }
            ExprKind::Binary { op, left, right } if comparison(*op).is_some() => {
                (comparison(*op).expect("it is a comparison"), left, right)
            }
            _ => {
                let value = self.value(condition);
                let compared = Checked::One;
                self.emit(InstrKind::Assert { value, compared }, span);
                return;
            }
        };
        let literal = self.literal(right);
        let left = self.value(left);
        let right = self.value(right);
        let binary = InstrKind::Binary {
            op,
            left,
            right,
            literal,
        };
        let value = self.emit(binary, span);
        let compared = Checked::Sides(op, left, right);
        self.emit(InstrKind::Assert { value, compared }, span);
    }
}

/// A comparison for which both sides are shown.
fn comparison(op: Op) -> Option<BinaryOp> {
    Some(match op {
        Op::EqEq => BinaryOp::Eq,
        Op::NotEq => BinaryOp::NotEq,
        Op::Less => BinaryOp::Less,
        Op::LessEq => BinaryOp::LessEq,
        Op::Greater => BinaryOp::Greater,
        Op::GreaterEq => BinaryOp::GreaterEq,
        _ => return None,
    })
}
