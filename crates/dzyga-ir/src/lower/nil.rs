//! Working with `nil`: chains with `?.`, `??`, `??=` and calls with `!`.

use dzyga_syntax::ast::{Expr, ExprKind};
use dzyga_syntax::{Op, Span};

use super::classes::ClassRule;
use super::flow::{Flow, Key};
use super::scopes::Named;
use super::{Builder, LocalKind};
use crate::names::SELF;
use crate::types::{needs_as, told};
use crate::{Bang, BlockId, End, InstrKind, RegionKind, Ty, VarId};

/// The chain with `?.` that is being lowered now.
pub struct Chain {
    result: VarId,
    after: BlockId,
    /// What is known at each `?.` that skips the rest.
    skips: Vec<Flow>,
}

impl Chain {
    /// Whether there was a `?.` that can skip the rest.
    pub fn is_open(&self) -> bool {
        !self.skips.is_empty()
    }
}

/// The name without `!` at the end and whether it was there.
pub fn split_bang(written: &str) -> (&str, bool) {
    match written.strip_suffix('!') {
        Some(name) => (name, true),
        None => (written, false),
    }
}

impl Builder<'_> {
    // `?.`

    /// The whole chain. `read` lowers what is inside: as a value or as a place.
    pub fn chain(
        &mut self,
        inner: &Expr,
        read: impl FnOnce(&mut Self, &Expr) -> VarId,
        span: Span,
    ) -> VarId {
        let result = self.var(None);
        let after = self.block();
        let skips = Vec::new();
        self.f.chains.push(Chain {
            result,
            after,
            skips,
        });
        let value = read(self, inner);
        let mut ways = self.f.chains.pop().expect("the chain is still open").skips;
        self.emit_to(result, InstrKind::Move(value), span);
        // It is `nil` because of `?.`, there is nowhere to add `else`.
        self.f.maybe_nil.remove(&result);
        ways.push(self.flow_now());
        self.end(End::Jump(after));
        self.f.current = after;
        self.flow = Flow::join(ways);
        result
    }

    /// The object before a dot. If it is `?.` and the object is `nil`, the rest of the chain is
    /// skipped.
    pub fn before_dot(&mut self, receiver: &Expr, safe: bool) -> VarId {
        let object = self.place(receiver);
        // There is always an object in a method.
        if !safe || matches!(receiver.kind, ExprKind::SelfRef) {
            return object;
        }
        self.needs_type(object, receiver.span);
        let chain = self.f.chains.last();
        let chain = chain.expect("there is always a chain around `?.`");
        let (result, after) = (chain.result, chain.after);
        self.emit_to(result, InstrKind::Nil, receiver.span);
        let is_nil = self.is_nil(object, receiver.span);
        let more = self.block();
        let known = self.flow_now();
        self.branch(is_nil, after, more);
        let chain = self.f.chains.last_mut();
        chain.expect("the chain is still open").skips.push(known);
        self.f.current = more;
        if self.f.vars[object].name.is_none() {
            self.f.vars[object].ty = self.cx.without_nil(self.f.vars[object].ty);
        }
        object
    }

    /// An error if the name of a type or a module stands before `?.`.
    pub fn safe_after_type(&mut self, receiver: &Expr, name: &str, span: Span) -> bool {
        let (what, owner) = match self.named(receiver) {
            Some(Named::Class(id)) if self.cx.classes[id].single.is_some() => {
                ("a `single actor`", self.cx.classes[id].name.clone())
            }
            Some(Named::Class(id)) if self.cx.pool(id).is_some() => {
                ("a `pool` of actors", self.cx.classes[id].name.clone())
            }
            Some(Named::Root) => ("a supervisor", "Root".into()),
            Some(Named::Class(id)) => ("a type", self.cx.classes[id].name.clone()),
            Some(Named::Enum(id)) => ("a type", self.cx.enums[id].about.name.clone()),
            Some(Named::Module(id)) => ("a module", self.cx.scopes[id].name.clone()),
            Some(Named::Table(id)) => ("a shared table", self.cx.constants[id].name.clone().into()),
            Some(Named::Const(_)) | None => return false,
        };
        let message = format!(
            "`{owner}` is {what}, it cannot be `nil`. Write it with a dot: `{owner}.{name}`"
        );
        self.cx.error(span, message);
        true
    }

    fn is_nil(&mut self, value: VarId, span: Span) -> VarId {
        let literal = self.emit(InstrKind::Nil, span);
        self.emit(InstrKind::IsLiteral { value, literal }, span)
    }

    // `??` and `??=`

    /// `old`, or the value `other` gives if it is `nil`. `var` is the variable `other` writes to.
    pub fn or_else(
        &mut self,
        old: VarId,
        place: Span,
        var: Option<Key>,
        other: impl FnOnce(&mut Self) -> VarId,
    ) -> VarId {
        self.needs_type(old, place);
        let result = self.var(None);
        self.emit_to(result, InstrKind::Move(old), place);
        let old_ty = self.f.vars[result].ty;
        let is_nil = self.is_nil(result, place);
        let empty = self.block();
        let after = self.block();
        self.branch(is_nil, empty, after);
        self.f.current = empty;
        let mut full = self.flow_now();
        if let Some(var) = var {
            full = self.with_key(full, var);
        }
        let value = other(self);
        self.f.vars[result].ty = self.cx.without_nil(old_ty);
        self.f.maybe_nil.remove(&result);
        let whole = self.cx.optional(old_ty);
        if old_ty != Ty::Nil && !self.cx.accepts(whole, self.f.vars[value].ty) {
            // It has already been told, or the code never runs.
            let never_runs = old_ty == Ty::Never;
            self.f.vars[result].ty = if never_runs { Ty::Never } else { told() };
        }
        self.emit_to(result, InstrKind::Move(value), place);
        self.f.maybe_nil.remove(&result);
        self.flow = Flow::join(vec![full, self.flow_now()]);
        self.end(End::Jump(after));
        self.f.current = after;
        result
    }

    /// `left ?? right`. The type of the right part comes from the place, or from the left if the
    /// place has no written type.
    pub fn coalesce(&mut self, left: &Expr, right: &Expr, hint: Ty) -> VarId {
        let old = self.value_as(left, hint);
        let ty = self.cx.without_nil(self.f.vars[old].ty);
        let is_checked = !self.cx.is_dynamic(left.span);
        let mut hint = hint;
        if is_checked {
            if hint == Ty::Unknown {
                hint = ty;
            }
        } else if !self.cx.changes_literals(hint) {
            hint = self.left_hint(left);
        }
        // `x : Float = n ?? 2` with `n : Int?`: the whole value is `Int`, and `2` is not to blame.
        if is_checked && matches!(ty, Ty::Int | Ty::Symbol) {
            hint = Ty::Unknown;
        }
        self.or_else(old, left.span, None, |b| {
            let value = b.value_as(right, hint);
            if ty.is_known() {
                let whole = b.cx.optional(ty);
                // In the error the type is without `?`: a value for `nil` is needed.
                let fits =
                    b.f.mixed.contains_key(&value) || b.cx.accepts(whole, b.f.vars[value].ty);
                let want = if fits { whole } else { ty };
                b.expect_in("after `??`: ", want, value, right.span);
            }
            value
        })
    }

    /// The error if this value is `Dynamic`: nobody can work with it before `.as`.
    pub fn needs_type(&mut self, value: VarId, span: Span) -> bool {
        let is_wrong = self.f.vars[value].ty == Ty::Dynamic && self.is_reachable();
        if is_wrong {
            let message = needs_as(self.f.sources.get(&value));
            self.type_error(span, message);
            if self.f.vars[value].name.is_none() {
                self.f.vars[value].ty = told();
            }
        }
        is_wrong
    }

    /// What is known about the type of the value to the left of `??`: it is written for a variable,
    /// a parameter, an own field or the result of a function.
    fn left_hint(&mut self, left: &Expr) -> Ty {
        if let Some(left) = self.inside_dbg(left) {
            return self.left_hint(left);
        }
        let found = match &left.kind {
            ExprKind::Local(_) => return self.known(left),
            ExprKind::Name(name) => match self.own_field(name) {
                Some(field) => Some(field.hint),
                None => self.called_hint(name),
            },
            ExprKind::Call {
                receiver: None,
                name,
                ..
            } => self.called_hint(name),
            ExprKind::Call {
                receiver: Some(receiver),
                name,
                ..
            } => match (&receiver.kind, self.named(receiver)) {
                (ExprKind::SelfRef, _) => self.self_hint(name),
                (_, Some(Named::Class(id))) => self.cx.classes[id].class_result(name),
                (_, Some(Named::Module(scope))) => {
                    let function = self.cx.scopes[scope].functions.get(name);
                    function.map(|function| function.result)
                }
                _ => None,
            },
            ExprKind::Binary {
                op: Op::Coalesce,
                left,
                ..
            } => return self.left_hint(left),
            // `self?.speed` is the same as `self.speed`.
            ExprKind::Chain(inner) | ExprKind::Try { value: inner, .. } => {
                return self.left_hint(inner);
            }
            ExprKind::Rescue { value, .. } => return self.left_hint(value),
            _ => None,
        };
        found.unwrap_or_default()
    }

    /// What is known about `self.name`: the result of the method or getter, or the field.
    pub fn self_hint(&self, name: &str) -> Option<Ty> {
        match self.own_method(name) {
            Some(getter) => Some(getter.result),
            None => {
                let field = self.own_field(name).map(|field| field.hint);
                field.or_else(|| self.extended_hint(name))
            }
        }
    }

    /// The result of the method or function called by this name.
    fn called_hint(&self, name: &str) -> Option<Ty> {
        if let Some(method) = self.own_method(name) {
            return Some(method.result);
        }
        match self.class_rule(name) {
            Some(ClassRule::Call(id)) => self.cx.classes[id].class_result(name),
            Some(ClassRule::Wrong(_)) => None,
            None => {
                let function = self.cx.function(self.scope, name)?;
                Some(function.result)
            }
        }
    }

    // `!`

    /// The result of the call `written`. If the name ends with `!`, there will be a `panic` instead
    /// of `nil`, and a `!` that changes nothing is an error.
    pub fn banged(&mut self, written: &str, bang: Bang, value: VarId, span: Span) -> VarId {
        let (name, true) = split_bang(written) else {
            return value;
        };
        if let Bang::Raises { .. } = bang {
            self.cannot_build(span, "handling errors here");
        }
        match bang.check(name) {
            Ok(()) if bang.keeps_nil() => value,
            Ok(()) => self.not_nil(written, value, None, span),
            Err(message) => {
                self.cx.error(span, message);
                value
            }
        }
    }

    /// The same value, or a `panic` with the name `written` if it is `nil`. `receiver` is the
    /// object if the method is chosen at run time.
    pub fn not_nil(
        &mut self,
        written: &str,
        value: VarId,
        receiver: Option<VarId>,
        span: Span,
    ) -> VarId {
        let check = InstrKind::NotNil {
            value,
            name: written.into(),
            receiver,
        };
        self.emit(check, span)
    }

    /// The code of the call itself, without its arguments. If the call has `!`, an error from it
    /// becomes a `panic`.
    pub fn guarded<T>(&mut self, bang: bool, span: Span, code: impl FnOnce(&mut Self) -> T) -> T {
        if !bang {
            return code(self);
        }
        let outer = self.f.region;
        self.f.region = Some(self.region(RegionKind::Bang, span));
        let inside = self.block();
        self.end(End::Jump(inside));
        self.f.current = inside;
        let thrown = self.thrown_now();
        self.f.tries += 1;
        let result = code(self);
        self.f.tries -= 1;
        self.thrown_since(thrown);
        self.f.region = outer;
        let after = self.block();
        self.end(End::Jump(after));
        self.f.current = after;
        result
    }

    /// The error if `name!` stands after something that is not called.
    pub fn bang_after_name(&mut self, name: &str) -> Option<String> {
        if name == SELF {
            return Some(
                Bang::Useless
                    .check(name)
                    .expect_err("`self` is never `nil`"),
            );
        }
        let value = match self.local(name)?.1 {
            LocalKind::Var { .. } => name.to_string(),
            LocalKind::Block { .. } => format!("{name}.call(...)"),
            LocalKind::Call { .. } => format!("{name}.run"),
        };
        Some(format!(
            "`!` is only allowed in a call, write `{value} ?? panic(\"...\")`"
        ))
    }
}
