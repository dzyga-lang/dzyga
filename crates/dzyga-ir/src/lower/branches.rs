//! `in` branches. Each becomes checks from left to right: no match, go to the next one.

use dzyga_syntax::Span;
use dzyga_syntax::ast::{
    Branch, ClassKind, Expr, ExprKind, FieldPattern, Pattern, PatternKind, TypePath,
};

use super::classes::BUILTIN_TYPES;
use super::flow::Flow;
use super::scopes::{Missing, Named};
use super::{Builder, LocalKind, Place};
use crate::{BlockId, ClassId, End, InstrKind, Ty, VarId, Written};

/// The number of the value whose `nil` always goes to this branch.
fn takes_nil(branch: &Branch) -> Option<usize> {
    if branch.condition.is_some() {
        return None;
    }
    let is_nil = |pattern: &Pattern| match &pattern.kind {
        PatternKind::Literal(literal) => literal.kind == ExprKind::Nil,
        _ => false,
    };
    let takes = |pattern: &Pattern| match &pattern.kind {
        PatternKind::Either(patterns) => patterns.iter().any(is_nil),
        _ => is_nil(pattern),
    };
    let any = |pattern: &Pattern| matches!(pattern.kind, PatternKind::Any | PatternKind::Name(_));
    let taken = branch.patterns.iter().position(takes)?;
    let mut others = branch.patterns.iter().enumerate();
    others
        .all(|(i, pattern)| i == taken || any(pattern))
        .then_some(taken)
}

/// The value being checked and what is known from its type.
type Checked = (VarId, Ty);

impl Builder<'_> {
    /// Branches right in a `def` have no `value`: they check its parameters. `result` is the
    /// variable for the value, if it is needed.
    pub fn case(
        &mut self,
        value: Option<&Expr>,
        branches: &[Branch],
        result: Option<VarId>,
        hint: Ty,
        span: Span,
    ) {
        let (values, def, place) = match value {
            Some(value) => {
                let known = self.known(value);
                let end = span.start + "case".len();
                let place = Span { end, ..span };
                (vec![(self.value(value), known)], None, place)
            }
            None => {
                let Place::Def(def) = self.place else {
                    unreachable!("branches without a value are only allowed in `def`");
                };
                (self.params_now(span), Some(def.name.as_str().into()), span)
            }
        };
        let after = self.block();
        let mut ways = Vec::new();
        for branch in branches {
            let next = self.block();
            // A pattern changes nothing, but the condition after it can.
            let mut others = vec![self.flow_now()];
            self.scoped(|b| {
                for (pattern, value) in branch.patterns.iter().zip(&values) {
                    b.pattern(pattern, value, next);
                }
                if let Some(condition) = &branch.condition {
                    let condition = b.value(condition);
                    b.check(condition, next);
                    others.push(b.flow_now());
                }
                b.branch_body(&branch.body, result, hint, place);
            });
            ways.push(self.flow_now());
            self.end(End::Jump(after));
            self.f.current = next;
            self.flow = Flow::join(others);
            if let Some(taken) = takes_nil(branch) {
                self.nil_is_taken(value, &values, taken);
            }
        }
        let values = values.into_iter().map(|(value, _)| value).collect();
        self.emit(InstrKind::NoBranch { def, values }, place);
        self.end(End::Jump(after));
        self.f.current = after;
        self.flow = Flow::join(ways);
    }

    /// Below the branch `in nil` the value with this number is not `nil`.
    fn nil_is_taken(&mut self, value: Option<&Expr>, values: &[Checked], taken: usize) {
        let (checked, _) = values[taken];
        self.f.vars[checked].ty = self.cx.without_nil(self.f.vars[checked].ty);
        let name = match value {
            Some(value) => match &value.kind {
                ExprKind::Local(name) => Some(name.clone()),
                _ => None,
            },
            None => {
                let params = self.def.iter().flat_map(|def| &def.params);
                let mut params = params.filter(|param| !param.block);
                params.nth(taken).map(|param| param.name.clone())
            }
        };
        if let Some(name) = name {
            let flow = self.flow.clone();
            self.flow = self.with_sure(flow, &name);
        }
    }

    /// Values of the `def` parameters before the first branch. Taken by number: `_` may repeat.
    fn params_now(&mut self, span: Span) -> Vec<Checked> {
        let first = usize::from(self.object);
        let params = self.def.iter().flat_map(|def| &def.params);
        let count = params.filter(|param| !param.block).count();
        let mut values = Vec::new();
        for i in first..first + count {
            let LocalKind::Var { id, cell, hint } = self.f.locals[i].kind.clone() else {
                unreachable!("the block is the last parameter");
            };
            let read = self.read(0, id, cell, span);
            values.push((self.emit(read, span), hint));
        }
        values
    }

    /// What is known about the type of the value: it is written for a variable, a parameter, an
    /// own field or an own method, also after `self.`.
    pub fn known(&mut self, value: &Expr) -> Ty {
        if let Some(value) = self.inside_dbg(value) {
            return self.known(value);
        }
        match &value.kind {
            ExprKind::Local(name) => match self.local(name) {
                Some((_, LocalKind::Var { hint, .. })) => *hint,
                _ => Ty::Dynamic,
            },
            ExprKind::Name(name) => self
                .own_field(name)
                .map(|field| field.hint)
                .or_else(|| self.own_method(name).map(|method| method.result))
                .unwrap_or_default(),
            ExprKind::Call {
                receiver: Some(receiver),
                name,
                ..
            } if receiver.kind == ExprKind::SelfRef => self.self_hint(name).unwrap_or_default(),
            _ => Ty::Dynamic,
        }
    }

    /// We go on if the condition is true, otherwise to the next branch.
    pub fn check(&mut self, condition: VarId, next: BlockId) {
        let yes = self.block();
        self.branch(condition, yes, next);
        self.f.current = yes;
    }

    /// Checks a value against a pattern. Names are created after an error too, so that they are not
    /// reported below.
    fn pattern(&mut self, pattern: &Pattern, checked: &Checked, next: BlockId) {
        let span = pattern.span;
        let (value, hint) = checked;
        let mut value = *value;
        match &pattern.kind {
            PatternKind::Any => {}
            PatternKind::Name(name) => self.branch_name(name, value, span),
            PatternKind::Literal(literal) => {
                let literal = self.value(literal);
                let same = self.emit(InstrKind::IsLiteral { value, literal }, span);
                self.check(same, next);
            }
            PatternKind::Range {
                start,
                end,
                exclusive,
            } => {
                let range = InstrKind::Range {
                    start: start.as_ref().map(|start| self.value(start)),
                    end: end.as_ref().map(|end| self.value(end)),
                    exclusive: *exclusive,
                };
                let range = self.emit(range, span);
                let inside = self.emit(InstrKind::InRange { value, range }, span);
                self.check(inside, next);
            }
            // One matched: the others are not checked.
            PatternKind::Either(patterns) => {
                let found = self.block();
                let (last, before) = patterns
                    .split_last()
                    .expect("there are two or more patterns");
                for pattern in before {
                    let other = self.block();
                    self.pattern(pattern, checked, other);
                    self.end(End::Jump(found));
                    self.f.current = other;
                }
                self.pattern(last, checked, next);
                self.end(End::Jump(found));
                self.f.current = found;
            }
            PatternKind::Variant { name, data } => {
                let known = match self.cx.without_nil(*hint) {
                    Ty::Enum(id) => Some(self.cx.enums[id].clone()),
                    _ => None,
                };
                let variant = known.as_ref().map(|e| e.about.matched(name, data.len()));
                let variant = match variant.transpose() {
                    Ok(variant) => variant,
                    Err(problem) => {
                        let end = span.start + 1 + name.len();
                        self.cx.error(Span { end, ..span }, problem);
                        None
                    }
                };
                let is_variant = InstrKind::IsVariant {
                    value,
                    name: name.as_str().into(),
                    count: data.len(),
                };
                let same = self.emit(is_variant, span);
                self.check(same, next);
                for (index, pattern) in data.iter().enumerate() {
                    if pattern.kind == PatternKind::Any {
                        continue;
                    }
                    let hint = known.as_ref().zip(variant);
                    let hint = hint.map(|(known, id)| known.data[id].params[index].ty);
                    let part = self.emit(InstrKind::Data { value, index }, pattern.span);
                    self.pattern(pattern, &(part, hint.unwrap_or_default()), next);
                }
            }
            PatternKind::Struct { path, fields } => {
                let class = self.branch_struct(path);
                if let Some(class) = class {
                    let same = self.emit(InstrKind::IsClass { value, class }, span);
                    self.check(same, next);
                    value = self.narrowed(value, class, span);
                }
                for field in fields {
                    let hint = class.and_then(|class| self.branch_field(class, field));
                    // Like `point.x`: through the getter, if there is one.
                    let read = InstrKind::Method {
                        receiver: value,
                        name: field.name.as_str().into(),
                        bang: false,
                        args: Vec::new(),
                        written: Written::default(),
                        block: None,
                    };
                    let part = self.emit(read, field.name_span);
                    self.pattern(&field.pattern, &(part, hint.unwrap_or_default()), next);
                }
            }
            PatternKind::Const(path) => self.lone_name(path),
            PatternKind::Class { name, path } => {
                if let Some(class) = self.branch_class(path) {
                    let same = self.emit(InstrKind::IsClass { value, class }, span);
                    self.check(same, next);
                    value = self.narrowed(value, class, span);
                }
                if let Some(name) = name {
                    let end = span.start + name.len();
                    self.branch_name(name, value, Span { end, ..span });
                }
            }
        }
    }

    /// The same value, but we know that it is an object of this class.
    fn narrowed(&mut self, value: VarId, class: ClassId, span: Span) -> VarId {
        let ty = self.self_type(class, span);
        if self.cx.accepts(ty, self.f.vars[value].ty) && self.f.vars[value].ty.is_known() {
            return value;
        }
        let same = self.emit(InstrKind::Move(value), span);
        self.f.vars[same].ty = ty;
        same
    }

    /// A new variable of the branch. It gets a struct as a copy.
    fn branch_name(&mut self, name: &str, value: VarId, span: Span) {
        self.check_name(name, span, "the variable");
        self.declare(name, Ty::Dynamic, InstrKind::Copy(value), span);
    }

    /// `in Timeout`: only a name with a capital letter.
    fn lone_name(&mut self, path: &TypePath) {
        let names: Vec<&str> = path.path.iter().map(String::as_str).collect();
        let name = path.path.join("::");
        let kind = match self.cx.find_path(self.scope, &names) {
            Ok(Named::Class(id)) => Some(self.cx.classes[id].kind),
            _ if names == ["Error"] => Some(ClassKind::Error),
            _ => None,
        };
        let message = match kind {
            Some(ClassKind::Error) => {
                self.unsupported(path.span, "checking an error in an `in` branch");
                return;
            }
            Some(ClassKind::Class) => {
                format!("a class is checked in a branch like this: `in _ : {name}`")
            }
            Some(ClassKind::Struct) => {
                format!("a struct is checked in a branch like this: `in {name}(field: ...)`")
            }
            None => format!(
                "a constant is not allowed in a branch, compare in a condition: `in n if n == \
                 {name}`"
            ),
        };
        self.cx.error(path.span, message);
    }

    /// What is named in the branch. `what` is what must be there.
    fn branch_type(&mut self, path: &TypePath, what: &str) -> Option<Named> {
        let names: Vec<&str> = path.path.iter().map(String::as_str).collect();
        let is_error = match self.cx.find_path(self.scope, &names) {
            Ok(Named::Class(id)) => self.cx.classes[id].kind == ClassKind::Error,
            _ => names == ["Error"],
        };
        if is_error {
            self.unsupported(path.span, "checking an error in an `in` branch");
            return None;
        }
        self.named_type(path, what)
    }

    /// The class, struct or `error` with this name. `what` is what must be in this place.
    pub fn named_type(&mut self, path: &TypePath, what: &str) -> Option<Named> {
        let name = path.path.join("::");
        let names: Vec<&str> = path.path.iter().map(String::as_str).collect();
        let message = if BUILTIN_TYPES.contains(&name.as_str()) {
            format!("`{name}` is a built-in type, but a valid {what} name is needed here")
        } else {
            match self.cx.find_path(self.scope, &names) {
                Ok(found @ Named::Class(_)) => return Some(found),
                Ok(Named::Enum(_)) => {
                    format!("`{name}` is an `enum`, but a valid {what} name is needed here")
                }
                Ok(Named::Module(_)) => {
                    format!("`{name}` is a module, but a valid {what} name is needed here")
                }
                Ok(Named::Const(_)) => {
                    format!("`{name}` is a constant, but a valid {what} name is needed here")
                }
                Err(Missing::Error(_)) if names.len() == 1 => {
                    format!("there is no {what} `{name}`")
                }
                Err(Missing::Error(message)) => message,
                Err(Missing::Told | Missing::Parent(_)) => return None,
            }
        };
        self.cx.error(path.span, message);
        None
    }

    fn branch_class(&mut self, path: &TypePath) -> Option<ClassId> {
        let Some(Named::Class(id)) = self.branch_type(path, "class") else {
            return None;
        };
        if self.cx.classes[id].kind == ClassKind::Struct {
            let name = path.path.join("::");
            let message = format!(
                "`{name}` is a struct, but a valid class name is needed here. Unpack fields of a \
                 struct like this: `in {name}(field: ...)`"
            );
            self.cx.error(path.span, message);
            return None;
        }
        Some(id)
    }

    fn branch_struct(&mut self, path: &TypePath) -> Option<ClassId> {
        let Some(Named::Class(id)) = self.branch_type(path, "struct") else {
            return None;
        };
        if self.cx.classes[id].kind == ClassKind::Class {
            let name = path.path.join("::");
            let last = path.path.last().expect("a path has at least one name");
            let short = last.chars().next().map(|c| c.to_lowercase().to_string());
            let short = short.unwrap_or_default();
            let message = format!(
                "`{name}` is a class, but only a struct has its fields unpacked in a branch. \
                 Write `in {short} : {name}`"
            );
            self.cx.error(path.span, message);
            return None;
        }
        Some(id)
    }

    /// Checks that this field is visible here. The result is what is known from its type.
    fn branch_field(&mut self, class: ClassId, field: &FieldPattern) -> Option<Ty> {
        match self.cx.classes[class].readable(&field.name, self.class) {
            Ok(hint) => Some(hint),
            Err(problem) => {
                self.cx.error(field.name_span, problem);
                None
            }
        }
    }
}
