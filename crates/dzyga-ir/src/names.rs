//! Which names occur inside lambdas. We find out in advance: a variable with such a name needs a
//! cell from the very start.

use dzyga_syntax::ast::{Arg, BlockArg, Expr, ExprKind, Slot, StrPiece};

use crate::lower::split_bang;

/// `self` lies among the variables of a method under this name.
pub const SELF: &str = "self";
/// Instead of this name a lambda takes all parameters of the method: `super` without parentheses
/// passes them to the parent.
pub const SUPER: &str = "super";

/// Names inside the lambdas written in this code. An extra name does no harm: the variable will
/// just have a cell. `is_own` says whether it is a field or a method of the same class: such a name
/// needs `self`.
pub fn names_in_lambdas(body: &[Expr], is_own: &dyn Fn(&str) -> bool) -> Vec<String> {
    collect(body, false, is_own)
}

/// Names in the whole code, together with the blocks and lambdas in it.
pub fn names(body: &[Expr], is_own: &dyn Fn(&str) -> bool) -> Vec<String> {
    collect(body, true, is_own)
}

fn collect(body: &[Expr], in_lambda: bool, is_own: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut found = Names {
        is_own,
        in_lambda,
        names: Vec::new(),
    };
    found.body(body);
    found.names
}

struct Names<'a> {
    is_own: &'a dyn Fn(&str) -> bool,
    in_lambda: bool,
    /// Without repeats, in file order.
    names: Vec<String>,
}

impl Names<'_> {
    fn add(&mut self, name: &str) {
        if self.in_lambda && !self.names.iter().any(|known| known == name) {
            self.names.push(name.to_string());
        }
    }

    fn own(&mut self, written: &str) {
        // `city!` reads the same field, but `x!` after a variable is an error and needs `x` itself.
        let (name, bang) = split_bang(written);
        if bang {
            self.add(name);
        }
        if (self.is_own)(name) {
            self.add(SELF);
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

    fn block(&mut self, block: Option<&BlockArg>) {
        match block {
            Some(BlockArg::Code(block)) => self.body(&block.body),
            Some(BlockArg::Value { value, .. }) => self.expr(value),
            Some(BlockArg::Method(_)) | None => {}
        }
    }

    fn slots(&mut self, slots: &[Slot]) {
        for (name, _) in slots.iter().flat_map(Slot::names) {
            self.add(name);
        }
    }

    fn expr(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Local(name) => self.add(name),
            ExprKind::Name(name) => self.own(name),
            ExprKind::SelfRef => self.add(SELF),
            ExprKind::Nil
            | ExprKind::Bool(_)
            | ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Symbol(_)
            | ExprKind::Const(_)
            | ExprKind::Path { .. }
            // A function does not see outer variables.
            | ExprKind::Def(_)
            | ExprKind::Class(_)
            | ExprKind::Enum(_)
            | ExprKind::Module(_)
            | ExprKind::Test(_)
            | ExprKind::Group(_) => {}
            ExprKind::Str(pieces) => {
                for piece in pieces {
                    if let StrPiece::Value(value) = piece {
                        self.expr(value);
                    }
                }
            }
            ExprKind::Array(items) | ExprKind::Set(items) | ExprKind::Tuple(items) => {
                self.body(items);
            }
            ExprKind::Hash(pairs) => {
                for (key, value) in pairs {
                    self.expr(key);
                    self.expr(value);
                }
            }
            ExprKind::Call {
                receiver,
                name,
                args,
                block,
                ..
            } => {
                match receiver {
                    Some(receiver) => self.expr(receiver),
                    None => self.own(name),
                }
                self.args(args);
                self.block(block.as_ref());
            }
            ExprKind::Super { args, block } => {
                self.add(SELF);
                match args {
                    Some(args) => self.args(args),
                    None => self.add(SUPER),
                }
                self.block(block.as_ref());
            }
            ExprKind::Index { target, args } => {
                self.expr(target);
                self.body(args);
            }
            ExprKind::Unary { value, .. }
            | ExprKind::Try(value)
            | ExprKind::Assert(value)
            | ExprKind::Splat(value)
            | ExprKind::Chain(value) => self.expr(value),
            ExprKind::Binary { left, right, .. } => {
                self.expr(left);
                self.expr(right);
            }
            ExprKind::Range { start, end, .. } => {
                for bound in [start, end].into_iter().flatten() {
                    self.expr(bound);
                }
            }
            ExprKind::Ternary { condition, yes, no } => {
                self.expr(condition);
                self.expr(yes);
                self.expr(no);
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
            // No need to look for the parameters `def` branches check: they are in the function.
            ExprKind::Case { value, branches } => {
                if let Some(value) = value {
                    self.expr(value);
                }
                for branch in branches {
                    if let Some(condition) = &branch.condition {
                        self.expr(condition);
                    }
                    self.body(&branch.body);
                }
            }
            ExprKind::While { condition, body } => {
                self.expr(condition);
                self.body(body);
            }
            ExprKind::Unpack { slots, value } => {
                self.slots(slots);
                self.expr(value);
            }
            ExprKind::For { slots, items, body } => {
                // The name is needed here too: by it a lambda warns that it already exists outside.
                self.slots(slots);
                self.expr(items);
                self.body(body);
            }
            ExprKind::Return(value) | ExprKind::Break(value) | ExprKind::Next(value) => {
                if let Some(value) = value {
                    self.expr(value);
                }
            }
            ExprKind::Raise(value) => self.expr(value),
            ExprKind::Begin(begin) => {
                self.body(&begin.body);
                for part in &begin.rescues {
                    self.body(&part.body);
                }
                if let Some(body) = &begin.finally {
                    self.body(body);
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
