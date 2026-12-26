//! Which names occur inside lambdas. We find out in advance: a variable with such a name needs a
//! cell from the very start.

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Arg, BlockArg, Expr, ExprKind, Slot, StrPiece, TimerCode};
pub use dzyga_syntax::similar;

use crate::lower::{old_name, split_bang};

/// `self` lies among the variables of a method under this name.
pub const SELF: &str = "self";
/// Instead of this name a lambda takes all parameters of the method: `super` without parentheses
/// passes them to the parent.
pub const SUPER: &str = "super";
/// The language itself calls these methods of an actor.
pub const ON_START: &str = "on_start";
pub const ON_STOP: &str = "on_stop";

pub const AFTER: &str = "after";

pub const EVENTS: &str = "Events";
/// `acc.async.name(...)` sends a message and does not wait for the answer.
pub const ASYNC: &str = "async";
/// `acc.within(30.seconds).name(...)` waits for the answer for so long.
pub const WITHIN: &str = "within";
/// `f.await` waits for the answer.
pub const AWAIT: &str = "await";

/// Whether only the language calls this method of an actor.
pub fn is_hook(name: &str) -> bool {
    matches!(name, ON_START | ON_STOP)
}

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

/// Each `old(...)` in this code: its place and the value to remember.
pub fn olds(body: &[Expr]) -> Vec<(Span, Expr)> {
    let mut found = Names::new(&|_| false, false);
    found.body(body);
    found.olds
}

/// Whether the program can stop in this code, together with its blocks and lambdas.
pub fn has_debugger(body: &[Expr]) -> bool {
    let mut found = Names::new(&|_| false, false);
    found.body(body);
    found.has_debugger
}

/// What an own `new` cannot have just anywhere.
pub struct Leaving {
    /// Each `super`, also in blocks and lambdas.
    pub supers: Vec<Span>,
    /// Each `return` that leaves the function itself and not a lambda.
    pub returns: Vec<Span>,
}

/// In file order.
pub fn leaving(body: &[Expr]) -> Leaving {
    let mut found = Names::new(&|_| false, false);
    found.body(body);
    found.leaving.supers.sort_by_key(|span| span.start);
    found.leaving
}

fn collect(body: &[Expr], in_lambda: bool, is_own: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut found = Names::new(is_own, in_lambda);
    found.body(body);
    found.names
}

/// The place of the code together with everything in it. Empty code takes no place.
pub fn place_of(body: &[Expr]) -> Span {
    match (body.first(), body.last()) {
        (Some(first), Some(last)) => Span {
            start: first.span.start,
            end: last.span.end,
        },
        _ => Span { start: 0, end: 0 },
    }
}

/// An assignment to a variable.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub name: String,
    pub at: usize,
    /// The start of the closest lambda it is written in.
    pub lambda: Option<usize>,
    /// The body of the `for` whose own variable this is. Outside of it a variable with the same name
    /// is another one.
    pub in_loop: Option<Span>,
}

impl Change {
    /// Whether code at this place that uses the name means the same variable.
    pub fn is_seen_at(&self, place: usize) -> bool {
        self.in_loop
            .is_none_or(|body| (body.start..body.end).contains(&place))
    }
}

/// All assignments in this code, also in its blocks and lambdas, in file order.
pub fn changes(body: &[Expr]) -> Vec<Change> {
    let mut found = Names::new(&|_| false, false);
    found.body(body);
    found.changes.sort_by_key(|change| change.at);
    found.changes
}

struct Names<'a> {
    is_own: &'a dyn Fn(&str) -> bool,
    in_lambda: bool,
    /// Without repeats, in file order.
    names: Vec<String>,
    /// The start of the closest lambda around.
    lambda: Option<usize>,
    /// The bodies of `for` around and the names of their variables.
    loops: Vec<(Vec<String>, Span)>,
    changes: Vec<Change>,
    has_debugger: bool,
    olds: Vec<(Span, Expr)>,
    leaving: Leaving,
}

impl<'a> Names<'a> {
    fn new(is_own: &'a dyn Fn(&str) -> bool, in_lambda: bool) -> Self {
        Self {
            is_own,
            in_lambda,
            names: Vec::new(),
            lambda: None,
            loops: Vec::new(),
            changes: Vec::new(),
            has_debugger: false,
            olds: Vec::new(),
            leaving: Leaving {
                supers: Vec::new(),
                returns: Vec::new(),
            },
        }
    }
}

impl Names<'_> {
    fn add(&mut self, name: &str) {
        if self.in_lambda && !self.names.iter().any(|known| known == name) {
            self.names.push(name.to_string());
        }
    }

    fn change(&mut self, name: &str, span: Span) {
        let mut loops = self.loops.iter().rev();
        let own = loops.find(|(names, _)| names.iter().any(|known| known == name));
        self.changes.push(Change {
            name: name.to_string(),
            at: span.start,
            lambda: self.lambda,
            in_loop: own.map(|(_, body)| *body),
        });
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
            | ExprKind::Applied(_)
            | ExprKind::Type(_)
            | ExprKind::Path { .. }
            // A function does not see outer variables.
            | ExprKind::Def(_)
            | ExprKind::Class(_)
            | ExprKind::Enum(_)
            | ExprKind::Module(_)
            | ExprKind::Extend(_)
            | ExprKind::Patch(_)
            | ExprKind::Use(_)
            | ExprKind::Decorator(_)
            | ExprKind::Macro(_)
            | ExprKind::Test(_)
            | ExprKind::TestSetup(_)
            | ExprKind::Shared(_)
            | ExprKind::Matcher(_)
            | ExprKind::Factory(_)
            | ExprKind::Config(_)
            | ExprKind::Table(_)
            | ExprKind::Supervisor(_)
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
            ExprKind::Super { args, block, .. } => {
                self.leaving.supers.push(expr.span);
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
            | ExprKind::Try { value, .. }
            | ExprKind::Assert(value)
            | ExprKind::Splat(value)
            | ExprKind::Chain(value) => self.expr(value),
            ExprKind::Expect(expect) => self.expr(&expect.command),
            ExprKind::Debugger(_) => self.has_debugger = true,
            ExprKind::RustCode => {}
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
            // Its value is computed before the method, outside all lambdas.
            ExprKind::Old(value) => {
                self.add(&old_name(expr.span));
                self.olds.push((expr.span, (**value).clone()));
                let outer = std::mem::replace(&mut self.in_lambda, false);
                let around = self.lambda.take();
                self.expr(value);
                self.in_lambda = outer;
                self.lambda = around;
            }
            ExprKind::Rescue { value, fallback } => {
                self.expr(value);
                self.expr(fallback);
            }
            ExprKind::Assign { target, value, .. } => {
                if let ExprKind::Local(name) | ExprKind::Name(name) = &target.kind {
                    self.change(name, target.span);
                }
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
                for (name, span) in slots.iter().flat_map(Slot::names) {
                    self.change(name, span);
                }
                self.slots(slots);
                self.expr(value);
            }
            ExprKind::For { slots, items, body } => {
                // The name is needed here too: by it a lambda warns that it already exists outside.
                self.slots(slots);
                self.expr(items);
                let names = slots.iter().flat_map(Slot::names);
                let names = names.map(|(name, _)| name.to_string());
                self.loops.push((names.collect(), place_of(body)));
                self.body(body);
                self.loops.pop();
            }
            ExprKind::Return(value) | ExprKind::Break(value) | ExprKind::Next(value) => {
                if matches!(expr.kind, ExprKind::Return(_)) && self.lambda.is_none() {
                    self.leaving.returns.push(expr.span);
                }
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
            ExprKind::Quote(quote) => {
                for hole in &quote.holes {
                    self.expr(&hole.value);
                }
            }
            ExprKind::Stub(stub) => {
                let outer = std::mem::replace(&mut self.in_lambda, true);
                let around = self.lambda.replace(expr.span.start);
                self.body(&stub.def.body);
                self.in_lambda = outer;
                self.lambda = around;
            }
            ExprKind::Timer(timer) => {
                self.add(SELF);
                self.expr(&timer.time);
                if let TimerCode::Lambda(code) = &timer.code {
                    self.expr(code);
                }
            }
            ExprKind::Lambda(lambda) => {
                let outer = std::mem::replace(&mut self.in_lambda, true);
                let around = self.lambda.replace(expr.span.start);
                self.body(&lambda.body);
                self.in_lambda = outer;
                self.lambda = around;
            }
        }
    }
}
