//! Which variables with a type `T?` are certainly not `nil` in this place. There is one pass from
//! top to bottom, so what a loop, a block or a lambda changes is found in the tree in advance.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dzyga_syntax::ast::{Begin, Expr, ExprKind};
use dzyga_syntax::{Op, Span};

use super::{Builder, LocalKind};
pub use crate::names::place_of;
use crate::names::{Change, changes};
use crate::{End, FuncId, InstrKind, Ty, UnaryOp, VarId};

/// A variable of an IR function that is being built.
pub type Key = (FuncId, VarId);

/// What is known in one place of the code.
#[derive(Clone, Default)]
pub struct Flow {
    /// Variables with a type `T?` that hold `T` here.
    sure: HashSet<Key>,
    /// The code does not get here: before it there is `raise`, `panic` or another exit.
    pub dead: bool,
}

impl Flow {
    /// What is true whichever of the ways the code took.
    pub fn join(ways: Vec<Self>) -> Self {
        let dead = ways.iter().all(|way| way.dead);
        let ways = ways.into_iter().filter(|way| dead || !way.dead);
        let sure = ways.map(|way| way.sure);
        let sure = sure.reduce(|all, way| all.intersection(&way).copied().collect());
        let sure = sure.unwrap_or_default();
        Self { sure, dead }
    }

    fn never(self) -> Self {
        Self { dead: true, ..self }
    }
}

/// The value of a condition and what is known after it.
pub struct Tested {
    pub value: VarId,
    pub yes: Flow,
    pub no: Flow,
}

/// What does not depend on the place in the code.
#[derive(Default)]
pub struct Changes {
    /// All assignments of the function in file order.
    all: Rc<[Change]>,
    /// Variables a lambda can change at any moment.
    pub loose: HashSet<Key>,
    /// Variables that change in the loops and blocks around.
    moving: HashSet<Key>,
    /// The lambda whose code is being built.
    lambda: Option<Span>,
    /// Variables live longer than this code: it is an input of the console.
    pub in_console: bool,
}

impl Changes {
    pub fn of(body: &[Expr]) -> Self {
        Self {
            all: changes(body).into(),
            ..Self::default()
        }
    }
}

/// What is known about the variables a lambda takes from outside.
pub struct Outside {
    flow: Flow,
    moving: HashSet<Key>,
    lambda: Option<Span>,
    seen: HashMap<String, Seen>,
}

#[derive(Clone, Copy)]
struct Seen {
    sure: bool,
    loose: bool,
}

impl Builder<'_> {
    /// What is known right now.
    pub fn flow_now(&self) -> Flow {
        let mut flow = self.flow.clone();
        flow.dead |= !self.is_reachable();
        flow
    }

    /// The code below does not run.
    pub fn stop_flow(&mut self) {
        self.flow.dead = true;
    }

    pub fn key(&mut self, name: &str) -> Option<Key> {
        let (level, kind) = self.local(name)?;
        let LocalKind::Var { id, .. } = kind else {
            return None;
        };
        let id = *id;
        Some((self.code(level).id, id))
    }

    /// Whether the variable holds `T` here, although its type is `T?`.
    pub fn is_sure(&self, key: Key) -> bool {
        self.flow.sure.contains(&key)
    }

    /// The variable gets a new value.
    pub fn note_write(&mut self, key: Key, is_value: bool) {
        if is_value && !self.changes.loose.contains(&key) {
            self.flow.sure.insert(key);
        } else {
            self.flow.sure.remove(&key);
        }
    }

    /// The same state, and besides the variable is not `nil`.
    pub fn with_sure(&mut self, flow: Flow, name: &str) -> Flow {
        let Some(key) = self.key(name) else {
            return flow;
        };
        self.with_key(flow, key)
    }

    pub fn with_key(&self, mut flow: Flow, key: Key) -> Flow {
        if !self.changes.loose.contains(&key) {
            flow.sure.insert(key);
        }
        flow
    }

    // Changes

    /// Assignments in this place of the code: a variable that is already visible and the start of
    /// the closest lambda around.
    fn changed(&mut self, place: Span) -> Vec<(Key, Option<usize>)> {
        self.changed_from(place.start, place)
    }

    /// The same, but the names are those that are visible at `from`.
    fn changed_from(&mut self, from: usize, place: Span) -> Vec<(Key, Option<usize>)> {
        let all = self.changes.all.clone();
        let first = all.partition_point(|change| change.at < place.start);
        let inside = all[first..]
            .iter()
            .take_while(|change| change.at < place.end)
            .filter(|change| change.is_seen_at(from));
        inside
            .filter_map(|change| Some((self.key(&change.name)?, change.lambda)))
            .collect()
    }

    /// Whether the code at `place` gives this visible variable another value.
    pub fn is_changed_in(&mut self, name: &str, place: Span) -> bool {
        let key = self.key(name);
        self.changed(place).iter().any(|(one, _)| Some(*one) == key)
    }

    /// Whether the variable never gets another value after the first one.
    pub fn is_set_once(&self, name: &str) -> bool {
        let changes = self.changes.all.iter();
        changes.filter(|change| change.name == name).count() < 2
    }

    /// Forgets what was known about variables that change in this code.
    pub fn forget(&mut self, place: Span) {
        for (key, _) in self.changed(place) {
            self.flow.sure.remove(&key);
        }
    }

    /// The code at `place` can run many times or not at all. The result is for `leave_repeated`.
    pub fn enter_repeated(&mut self, place: Span) -> HashSet<Key> {
        self.enter_loop(place.start, place)
    }

    /// The same for the body of the `for` that starts at `start`: its variables are not visible yet.
    pub fn enter_loop(&mut self, start: usize, place: Span) -> HashSet<Key> {
        let around = self.changes.moving.clone();
        for (key, lambda) in self.changed_from(start, place) {
            self.flow.sure.remove(&key);
            self.changes.moving.insert(key);
            if lambda.is_some_and(|start| start >= place.start) {
                // The next pass can call the lambda from this one.
                self.changes.loose.insert(key);
            }
        }
        around
    }

    pub fn leave_repeated(&mut self, around: HashSet<Key>) {
        self.changes.moving = around;
    }

    // Lambdas

    /// Before the code of the lambda at `place`. `names` are the variables it takes from outside.
    pub fn enter_lambda(&mut self, place: Span, names: &[String]) -> Outside {
        let mut seen = HashMap::new();
        for name in names {
            let Some(key) = self.key(name) else {
                continue;
            };
            let all = self.changes.all.iter();
            let mut changes =
                all.filter(|change| change.name == *name && change.is_seen_at(place.start));
            let own = self.changes.lambda;
            let in_other = |change: &Change| match own {
                None => change.lambda.is_some(),
                Some(own) => {
                    change.lambda != Some(own.start) && (own.start..own.end).contains(&change.at)
                }
            };
            let loose = self.changes.loose.contains(&key) || changes.clone().any(in_other);
            let sure = self.is_sure(key)
                && !loose
                && !self.changes.in_console
                && !self.changes.moving.contains(&key)
                && !changes.any(|change| change.at >= place.start);
            seen.insert(name.clone(), Seen { sure, loose });
        }
        Outside {
            flow: std::mem::take(&mut self.flow),
            moving: std::mem::take(&mut self.changes.moving),
            lambda: self.changes.lambda.replace(place),
            seen,
        }
    }

    /// The names are already visible inside the lambda.
    pub fn see_outside(&mut self, outside: &Outside) {
        for (name, seen) in &outside.seen {
            if let Some(key) = self.key(name) {
                if seen.loose {
                    self.changes.loose.insert(key);
                }
                if seen.sure {
                    self.flow.sure.insert(key);
                }
            }
        }
    }

    /// After the code of the lambda. From now on it can be called at any moment.
    pub fn leave_lambda(&mut self, place: Span, outside: Outside) {
        self.flow = outside.flow;
        self.changes.moving = outside.moving;
        self.changes.lambda = outside.lambda;
        for (key, _) in self.changed(place) {
            self.flow.sure.remove(&key);
            self.changes.loose.insert(key);
        }
    }

    // Errors

    /// The code of `begin` that can stop anywhere before `finally`.
    pub fn before_finally(begin: &Begin, span: Span) -> Span {
        let body = begin.finally.as_deref().and_then(<[Expr]>::first);
        Span {
            end: body.map_or(span.end, |first| first.span.start),
            ..span
        }
    }

    /// After `finally`: `code` is what was known before it, `place` is its body.
    pub fn after_finally(&mut self, code: Flow, place: Span) {
        let end = self.flow_now();
        self.flow = code;
        self.forget(place);
        self.flow.dead |= end.dead;
        self.flow.sure.extend(end.sure);
    }

    /// `break` leaves the closest loop, and on the way the bodies of `finally` in it run.
    pub fn note_break(&mut self) {
        let before = self.flow_now();
        let depth = self.f.loops.len();
        let finals = self.f.finals.iter();
        let finals = finals.filter(|(_, loops)| *loops >= depth);
        for (place, _) in finals.copied().collect::<Vec<_>>() {
            self.forget(place);
        }
        self.flow.dead = before.dead;
        let flow = std::mem::replace(&mut self.flow, before);
        let around = self.f.loops.last_mut();
        around.expect("`break` is in a loop").breaks.push(flow);
    }

    // Conditions

    /// A condition as an ordinary value.
    pub fn joined_condition(&mut self, tested: Tested) -> VarId {
        self.flow = Flow::join(vec![tested.yes, tested.no]);
        tested.value
    }

    /// Lowers a condition and checks its type.
    pub fn condition(&mut self, expr: &Expr) -> Tested {
        let tested = self.tested(expr);
        self.f.places.insert(tested.value, expr.span);
        self.check_condition(Some(expr), tested.value, expr.span);
        tested
    }

    fn tested(&mut self, expr: &Expr) -> Tested {
        match &expr.kind {
            ExprKind::Unary { op, value } if !matches!(op, Op::Minus | Op::Tilde) => {
                return self.negation(value, expr.span);
            }
            ExprKind::Binary {
                op: op @ (Op::AndAnd | Op::OrOr),
                left,
                right,
            } => return self.logic(*op, left, right, expr.span),
            _ => {}
        }
        let value = self.value(expr);
        let same = self.flow_now();
        let (yes, no) = (same.clone(), same);
        let (yes, no) = match &expr.kind {
            ExprKind::Bool(true) => (yes, no.never()),
            ExprKind::Bool(false) => (yes.never(), no),
            ExprKind::Local(name) => (self.with_sure(yes, name), no),
            ExprKind::Binary { op, left, right } => match (op, &left.kind, &right.kind) {
                (Op::NotEq, ExprKind::Local(name), ExprKind::Nil)
                | (Op::NotEq, ExprKind::Nil, ExprKind::Local(name)) => {
                    (self.with_sure(yes, name), no)
                }
                (Op::EqEq, ExprKind::Local(name), ExprKind::Nil)
                | (Op::EqEq, ExprKind::Nil, ExprKind::Local(name)) => {
                    (yes, self.with_sure(no, name))
                }
                _ => (yes, no),
            },
            _ => (yes, no),
        };
        Tested { value, yes, no }
    }

    /// `!value`
    pub fn negation(&mut self, value: &Expr, span: Span) -> Tested {
        let Tested { value, yes, no } = self.condition(value);
        let value = self.emit(InstrKind::Unary(UnaryOp::Not, value), span);
        let (yes, no) = (no, yes);
        Tested { value, yes, no }
    }

    /// `&&` and `||`: the right part is computed only if it is needed.
    pub fn logic(&mut self, op: Op, left: &Expr, right: &Expr, span: Span) -> Tested {
        let is_and = op == Op::AndAnd;
        let result = self.var(None);
        let first = self.condition(left);
        let truth = InstrKind::Unary(UnaryOp::Truth, first.value);
        self.emit_to(result, truth, left.span);
        let more = self.block();
        let after = self.block();
        if is_and {
            self.branch(result, more, after);
        } else {
            self.branch(result, after, more);
        }
        self.f.current = more;
        let (go, skip) = if is_and {
            (first.yes, first.no)
        } else {
            (first.no, first.yes)
        };
        self.flow = go;
        let second = self.condition(right);
        let truth = InstrKind::Unary(UnaryOp::Truth, second.value);
        self.emit_to(result, truth, span);
        self.end(End::Jump(after));
        self.f.current = after;
        let (yes, no) = if is_and {
            (second.yes, Flow::join(vec![skip, second.no]))
        } else {
            (Flow::join(vec![skip, second.yes]), second.no)
        };
        let value = result;
        Tested { value, yes, no }
    }

    /// Whether the condition is a variable whose type is `T?` even if here it is already `T`.
    fn is_checked_again(&mut self, expr: &Expr) -> bool {
        let ExprKind::Local(name) = &expr.kind else {
            return false;
        };
        let Some((level, LocalKind::Var { id, .. })) = self.local(name) else {
            return false;
        };
        let id = *id;
        matches!(self.code(level).vars[id].ty, Ty::Optional(_))
    }

    /// `expr` is the condition itself. The body of a block for `select` can be empty.
    pub fn check_condition(&mut self, expr: Option<&Expr>, value: VarId, span: Span) {
        let got = self.f.vars[value].ty;
        let inner = self.cx.without_nil(got);
        if !self.is_reachable() || got == Ty::Bool || !inner.is_known() && got != Ty::Nil {
            return;
        }
        if self.needs_type(value, span) {
            return;
        }
        let name = self.cx.type_name(got);
        let message = match got {
            Ty::Optional(_) if inner == Ty::Bool => {
                let text = expr.map_or(String::new(), super::path);
                let is_long = text.is_empty() || text.contains("...") || text.contains("&:");
                let text = if is_long { "x" } else { &text };
                format!(
                    "a condition must be `Bool`, but this is `{name}`: it is not clear what to do \
                     with `false`. Write `{text} == true` or `{text} != nil`"
                )
            }
            Ty::Optional(_) if let Ty::Param(_) = inner => {
                let text = expr.map_or(String::new(), super::path);
                let is_long = text.is_empty() || text.contains("...") || text.contains("&:");
                let text = if is_long { "x" } else { &text };
                let param = self.cx.type_name(inner);
                format!(
                    "a condition must be `Bool`, but this is `{name}`: `{param}` can be any type, \
                     also `Bool`. Write `{text} != nil`"
                )
            }
            Ty::Optional(_) => return,
            Ty::Param(_) => {
                format!("a condition must be `Bool`, but this is `{name}`, it can be any type")
            }
            _ if expr.is_some_and(|expr| self.is_checked_again(expr)) => return,
            _ => format!("a condition must be `Bool`, but this is `{name}`"),
        };
        self.type_error(span, message);
    }
}
