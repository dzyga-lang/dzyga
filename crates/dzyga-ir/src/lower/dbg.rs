//! `dbg(x)`: prints `x` and returns it. The place around sees what stands inside `dbg`: the program
//! works with it the same way as without it.

use std::rc::Rc;

use dzyga_syntax::ast::{Arg, Expr, ExprKind};
use dzyga_syntax::{Op, Span};

use super::Builder;
use super::kernel::is_kernel;
use crate::{InstrKind, Literal, Ty, VarId, Written};

impl Builder<'_> {
    /// `x` from `dbg(x)`. `None` if it is another expression, a wrong call or an own `dbg` method.
    pub fn inside_dbg<'e>(&self, expr: &'e Expr) -> Option<&'e Expr> {
        let ExprKind::Call {
            receiver,
            safe: false,
            name,
            args,
            block: None,
            ..
        } = &expr.kind
        else {
            return None;
        };
        let [arg] = args.as_slice() else {
            return None;
        };
        if name != "dbg" || arg.name.is_some() || arg.is_splat() {
            return None;
        }
        if let Some(receiver) = receiver {
            return is_kernel(receiver).then_some(&arg.value);
        }
        let own = self.own_method(name).is_some()
            || self.class_rule(name).is_some()
            || self.cx.function(self.scope, name).is_some();
        (!own).then_some(&arg.value)
    }

    pub fn dbg(&mut self, value: &Expr, hint: Ty, span: Span) -> VarId {
        let result = self.value_as(value, hint);
        let text = self.emit(InstrKind::Shown(result), span);
        let expr = value.span;
        self.emit(InstrKind::Dbg { expr, text }, span);
        result
    }

    /// Whether an integer or a symbol stands in the code.
    pub fn literal(&self, expr: &Expr) -> Literal {
        if let Some(value) = self.inside_dbg(expr) {
            return self.literal(value);
        }
        match &expr.kind {
            ExprKind::Int(_) => Literal::Int,
            ExprKind::Symbol(_) => Literal::Symbol,
            ExprKind::Unary { op, value } if *op == Op::Minus && self.is_int(value) => Literal::Int,
            _ => Literal::Other,
        }
    }

    fn is_int(&self, expr: &Expr) -> bool {
        match self.inside_dbg(expr) {
            Some(value) => self.is_int(value),
            None => matches!(expr.kind, ExprKind::Int(_)),
        }
    }

    pub fn indexes(&self, args: &[Expr]) -> Written {
        let mut written = Written::default();
        for (i, arg) in args.iter().enumerate() {
            written.add(i, self.literal(arg));
        }
        written
    }

    pub fn written(&self, args: &[Arg]) -> Written {
        let labels = args.iter().filter_map(|arg| arg.name.as_ref());
        let mut written = Written {
            labels: labels.map(|label| Rc::from(&*label.name)).collect(),
            ..Written::default()
        };
        for (i, arg) in args.iter().enumerate() {
            written.add(i, self.literal(&arg.value));
        }
        written
    }
}
