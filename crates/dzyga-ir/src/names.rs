//! Какие имена встречаются внутри лямбд. Узнаём заранее: переменной с таким именем
//! нужна ячейка с самого начала.

use dzyga_syntax::ast::{Arg, BlockArg, Expr, ExprKind, StrPiece};

/// Имена внутри лямбд, написанных в этом коде. Лишнее имя не мешает: у переменной просто
/// будет ячейка.
pub fn names_in_lambdas(body: &[Expr]) -> Vec<String> {
    collect(body, false)
}

/// Имена во всём коде, вместе с блоками и лямбдами в нём.
pub fn names(body: &[Expr]) -> Vec<String> {
    collect(body, true)
}

fn collect(body: &[Expr], in_lambda: bool) -> Vec<String> {
    let mut found = Names {
        in_lambda,
        names: Vec::new(),
    };
    found.body(body);
    found.names
}

struct Names {
    in_lambda: bool,
    /// Без повторов, по порядку в файле.
    names: Vec<String>,
}

impl Names {
    fn add(&mut self, name: &str) {
        if self.in_lambda && !self.names.iter().any(|known| known == name) {
            self.names.push(name.to_string());
        }
    }

    fn body(&mut self, body: &[Expr]) {
        for expr in body {
            self.expr(expr);
        }
    }

    fn args(&mut self, args: &[Arg]) {
        for arg in args {
            self.expr(&arg.value);
        }
    }

    fn expr(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Local(name) => self.add(name),
            ExprKind::Nil
            | ExprKind::SelfRef
            | ExprKind::Bool(_)
            | ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Symbol(_)
            | ExprKind::Name(_)
            | ExprKind::Const(_)
            | ExprKind::Path { .. }
            // Функция внешних переменных не видит.
            | ExprKind::Def(_) => {}
            ExprKind::Str(pieces) => {
                for piece in pieces {
                    if let StrPiece::Value(value) = piece {
                        self.expr(value);
                    }
                }
            }
            ExprKind::Array(items) => self.body(items),
            ExprKind::Call {
                receiver,
                args,
                block,
                ..
            } => {
                if let Some(receiver) = receiver {
                    self.expr(receiver);
                }
                self.args(args);
                match block {
                    Some(BlockArg::Code(block)) => self.body(&block.body),
                    Some(BlockArg::Value { value, .. }) => self.expr(value),
                    None => {}
                }
            }
            ExprKind::Index { target, args } => {
                self.expr(target);
                self.body(args);
            }
            ExprKind::Unary { value, .. } | ExprKind::Try(value) => self.expr(value),
            ExprKind::Binary { left, right, .. } => {
                self.expr(left);
                self.expr(right);
            }
            ExprKind::Range { start, end, .. } => {
                self.expr(start);
                if let Some(end) = end {
                    self.expr(end);
                }
            }
            ExprKind::Rescue { value, fallback } => {
                self.expr(value);
                self.expr(fallback);
            }
            ExprKind::Assign { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            ExprKind::If {
                branches,
                otherwise,
            } => {
                for (condition, body) in branches {
                    self.expr(condition);
                    self.body(body);
                }
                if let Some(body) = otherwise {
                    self.body(body);
                }
            }
            ExprKind::While { condition, body } => {
                self.expr(condition);
                self.body(body);
            }
            ExprKind::For { name, items, body } => {
                // Имя нужно и здесь: по нему лямбда предупредит, что снаружи такое уже есть.
                self.add(name);
                self.expr(items);
                self.body(body);
            }
            ExprKind::Return(value) | ExprKind::Break(value) | ExprKind::Next(value) => {
                if let Some(value) = value {
                    self.expr(value);
                }
            }
            ExprKind::Lambda(lambda) => {
                let outer = std::mem::replace(&mut self.in_lambda, true);
                self.body(&lambda.body);
                self.in_lambda = outer;
            }
        }
    }
}
