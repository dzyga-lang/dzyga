//! Errors: `begin`, `rescue`, `finally` and `try`. `begin` with `rescue` is an IR region: an error
//! from it goes to its handler, and the handler chooses a `rescue` with ordinary branches.

use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Begin, BlockArg, Body, ClassKind, Expr, ExprKind, TypePath};

use super::classes::BUILTIN_TYPES;
use super::flow::{Flow, place_of};
use super::raises::{CaughtAbove, Thrown};
use super::scopes::{Named, path_names, with_article};
use super::{Builder, path, split_bang};
use crate::{BlockId, ClassId, End, InstrKind, Misses, Region, RegionId, RegionKind, Ty, VarId};

/// What `rescue` catches.
#[derive(Clone, Copy)]
pub enum Caught {
    Any,
    Only(ClassId),
}

impl Builder<'_> {
    /// `result` is the variable for the value, if it is needed.
    pub fn begin(&mut self, begin: &Begin, result: Option<VarId>, hint: Ty, span: Span) {
        match &begin.finally {
            None => self.rescues(begin, result, hint, span),
            Some(body) => {
                let place = Self::before_finally(begin, span);
                self.finally(body, place, span, |b| b.rescues(begin, result, hint, span));
            }
        }
    }

    /// The `begin` body and its `rescue` parts, without `finally`.
    fn rescues(&mut self, begin: &Begin, result: Option<VarId>, hint: Ty, span: Span) {
        if begin.rescues.is_empty() {
            return self.branch_body(&begin.body, result, hint, span);
        }
        let after = self.block();
        let place = place_of(&begin.body);
        let told = self.told_now();
        let was_reachable = self.is_reachable();
        let types = begin.rescues.iter().flat_map(|part| &part.types);
        let types = types.filter_map(|path| self.named_error(path));
        let catches: Option<Vec<ClassId>> = types.collect();
        let (error, end, mut left) = self.rescued(after, catches, place, span, |b| {
            b.branch_body(&begin.body, result, hint, span);
        });
        // After an error in the body or in dead code we do not know what it raises.
        let is_known = was_reachable && self.told_now() == told;
        let mut above = CaughtAbove::default();
        let mut ways = vec![end];
        let known = self.flow_now();
        for part in &begin.rescues {
            let next = self.block();
            let types = part.types.iter();
            let types: Vec<(Caught, Span)> = types
                .filter_map(|path| Some((self.caught(path)?, path.span)))
                .collect();
            self.check_error(
                error,
                types.iter().map(|(caught, _)| *caught),
                part.span,
                next,
            );
            let is_known = is_known && types.len() == part.types.len();
            let found = self.catch(&mut left, &mut above, &types, part.span, is_known);
            self.scoped(|b| {
                if let Some((name, span)) = &part.name {
                    b.check_name(name, *span, "the variable");
                    b.f.vars[error].ty = Self::error_type(&types);
                    b.declare(name, Ty::Unknown, InstrKind::Move(error), *span);
                    b.f.vars[error].ty = Ty::Error(None);
                    let is_changed = b.is_changed_in(name, place_of(&part.body));
                    if let Some(key) = b.key(name).filter(|_| !is_changed) {
                        b.set_note(key, Self::caught_note(&types, &found));
                    }
                }
                b.branch_body(&part.body, result, hint, part.span);
            });
            ways.push(self.flow_now());
            self.end(End::Jump(after));
            self.f.current = next;
            self.flow = known.clone();
        }
        // None matched: the same error goes on.
        self.end(End::Raise(error));
        self.throw_again(left);
        self.f.current = after;
        self.flow = Flow::join(ways);
    }

    /// The type of the variable after `rescue`.
    fn error_type(types: &[(Caught, Span)]) -> Ty {
        match types {
            [(Caught::Only(id), _)] => Ty::Error(Some(*id)),
            _ => Ty::Error(None),
        }
    }

    /// We go on if the error matches at least one type, otherwise to the next `rescue`.
    pub fn check_error(
        &mut self,
        value: VarId,
        caught: impl Iterator<Item = Caught>,
        span: Span,
        next: BlockId,
    ) {
        let classes = caught.map(|caught| match caught {
            Caught::Any => None,
            Caught::Only(class) => Some(class),
        });
        // `Error` catches everything, and wrong types have already been reported.
        let classes: Option<Vec<ClassId>> = classes.collect();
        let Some((last, before)) = classes.as_deref().and_then(<[_]>::split_last) else {
            return;
        };
        let found = self.block();
        for class in before {
            let same = self.emit(
                InstrKind::IsError {
                    value,
                    class: *class,
                },
                span,
            );
            let other = self.block();
            self.branch(same, found, other);
            self.f.current = other;
        }
        let same = self.emit(
            InstrKind::IsError {
                value,
                class: *last,
            },
            span,
        );
        self.branch(same, found, next);
        self.f.current = found;
    }

    /// `raise value`
    pub fn raise(&mut self, value: &Expr, span: Span) {
        self.may_raise();
        let note = match &value.kind {
            ExprKind::Local(name) => self.note_of(name),
            _ => None,
        };
        let value = self.raised_value(value);
        let error = self.emit(InstrKind::Raised(value), span);
        self.note_raise(value, note, span);
        self.end(End::Raise(error));
    }

    /// What is raised. `NotFound` without `new` means `NotFound.new` here.
    fn raised_value(&mut self, value: &Expr) -> VarId {
        let what = match self.named(value) {
            Some(Named::Const(_)) => return self.value(value),
            Some(Named::Class(id)) => match self.cx.classes[id].kind {
                ClassKind::Error => return self.new_error(id, value),
                kind => with_article(kind),
            },
            Some(Named::Enum(_)) => "an `enum`",
            Some(Named::Module(_)) => "a module",
            Some(Named::Table(_)) => "a shared table",
            Some(Named::Root) => "a supervisor",
            None => match path_names(value).as_deref() {
                Some(["Error"]) => "any error, not a specific one",
                Some([name]) if BUILTIN_TYPES.contains(name) => "a built-in type",
                _ => return self.value(value),
            },
        };
        let name = path(value);
        let message = format!(
            "`{name}` is {what}, only your own error can be raised: declare `error NotFound` and \
             write `raise NotFound`"
        );
        self.cx.error(value.span, message);
        self.emit(InstrKind::Nil, value.span)
    }

    /// `NotFound.new` where `new` is not written: all fields must have values.
    fn new_error(&mut self, id: ClassId, name: &Expr) -> VarId {
        let empty = self.cx.classes[id].fields_without_default();
        if empty.is_empty() {
            return self.class_call(id, None, ("new", &[], None), name.span);
        }
        let written = path(name);
        let fields: Vec<String> = empty.iter().map(|name| format!("{name}: ...")).collect();
        let message = format!(
            "not all fields of `{written}` have values, write `raise {written}.new({})`",
            fields.join(", ")
        );
        self.cx.error(name.span, message);
        self.emit(InstrKind::Nil, name.span)
    }

    /// `code`, and after it `body`, however `code` ends. The IR has one `finally` body: the call
    /// remembers where to go after it. `place` is where `code` is written.
    fn finally(&mut self, body: &Body, place: Span, span: Span, code: impl FnOnce(&mut Self)) {
        let after = self.block();
        let outer = self.f.region;
        let finally_region = self.region(RegionKind::FinallyBody, span);
        self.f.region = Some(finally_region);
        let finally_body = self.block();
        self.f.region = outer;

        let kind = RegionKind::Finally { body: finally_body };
        self.f.region = Some(self.region(kind, span));
        let inside = self.block();
        self.end(End::Jump(inside));
        self.f.current = inside;
        let known = self.flow_now();
        self.f.finals.push((place_of(body), self.f.loops.len()));
        code(self);
        self.f.finals.pop();
        let end = self.flow_now();
        self.end(End::JumpOut(after));
        // The code can stop anywhere.
        self.flow = known;
        self.forget(place);

        self.f.region = Some(finally_region);
        self.f.current = finally_body;
        self.body(body);
        self.after_finally(end, place_of(body));
        self.end(End::Resume);
        self.f.region = outer;
        self.f.current = after;
    }

    /// A new region inside the current one.
    pub fn region(&mut self, kind: RegionKind, span: Span) -> RegionId {
        self.f.regions.push(Region {
            outer: self.f.region,
            kind,
            span,
            walks: self.f.walks,
            catches: Some([].into()),
        });
        self.f.regions.len() - 1
    }

    /// `break` and `next` of a loop: a jump to its block `to`.
    pub fn jump(&self, to: BlockId) -> End {
        if self.leaves_finally(self.f.blocks[to].region) {
            End::JumpOut(to)
        } else {
            End::Jump(to)
        }
    }

    /// `return` and `next` from the function itself, a block or a lambda.
    pub fn leave(&self, value: VarId) -> End {
        if self.leaves_finally(None) {
            End::ReturnOut(value)
        } else {
            End::Return(value)
        }
    }

    /// Whether there is a `finally` between this place and the region `to` around it.
    fn leaves_finally(&self, to: Option<RegionId>) -> bool {
        let outer = |id: &RegionId| self.f.regions[*id].outer;
        std::iter::successors(self.f.region, outer)
            .take_while(|id| Some(*id) != to)
            .any(|id| match self.f.regions[id].kind {
                RegionKind::Finally { .. } | RegionKind::FinallyBody => true,
                RegionKind::Rescue { .. } | RegionKind::Bang => false,
            })
    }

    /// `value rescue fallback`
    pub fn rescue_in_line(&mut self, value: &Expr, fallback: &Expr, hint: Ty, span: Span) -> VarId {
        let result = self.var(None);
        let after = self.block();
        let around = self.f.try_with_rescue.replace(value.span);
        let (_, end, _) = self.rescued(after, None, value.span, span, |b| {
            let value = b.tried(|b| b.value_as(value, hint));
            b.emit_to(result, InstrKind::Move(value), span);
        });
        self.f.try_with_rescue = around;
        let hint = match self.f.vars[result].ty {
            ty if hint == Ty::Unknown && !self.cx.is_dynamic(span) && ty != Ty::Never => {
                self.cx.without_nil(ty)
            }
            _ => hint,
        };
        let value = self.value_as(fallback, hint);
        let is_nil = self.f.vars[value].ty == Ty::Nil;
        self.emit_to(result, InstrKind::Move(value), fallback.span);
        if is_nil && let Some((place, message)) = self.f.maybe_nil.get_mut(&result) {
            *place = fallback.span;
            *message = "this is `nil`: write a value of the same type after `rescue`".into();
        }
        self.flow = Flow::join(vec![end, self.flow_now()]);
        self.end(End::Jump(after));
        self.f.current = after;
        result
    }

    /// The code whose errors are caught. Without an error it goes to `after`. Next we build the
    /// handler, the result is the variable with the caught error, what is known if there was no
    /// error, and the errors that come here. `catches` are the errors that are caught, `None` is any.
    /// `place` is the code itself, `span` is the whole construct.
    pub fn rescued(
        &mut self,
        after: BlockId,
        catches: Option<Vec<ClassId>>,
        place: Span,
        span: Span,
        code: impl FnOnce(&mut Self),
    ) -> (VarId, Flow, Vec<Thrown>) {
        if catches.is_none() {
            self.cx.want_code_errors();
        }
        let misses = match &catches {
            None => Misses::ALL,
            Some(classes) => {
                let classes: Vec<_> = classes.iter().copied().map(Some).collect();
                self.cx.misses_in(&classes)
            }
        };
        let error = self.var(None);
        self.f.vars[error].ty = Ty::Error(None);
        let thrown = self.thrown_now();
        let handler = self.block();
        let outer = self.f.region;
        let region = self.region(RegionKind::Rescue { error, handler }, span);
        self.f.regions[region].catches = catches.map(Rc::from);
        self.f.region = Some(region);
        let inside = self.block();
        self.end(End::Jump(inside));
        self.f.current = inside;
        self.f.rescues += 1;
        self.f.caught_misses.push(misses);
        let known = self.flow_now();
        code(self);
        self.f.rescues -= 1;
        self.f.caught_misses.pop();
        let end = self.flow_now();
        self.end(End::Jump(after));
        self.f.region = outer;
        self.f.current = handler;
        // The error can come from any place of the code.
        self.flow = known;
        self.forget(place);
        (error, end, self.thrown_since(thrown))
    }

    /// The code to the right of `try`. It does nothing by itself: an error goes the same way with
    /// it and without it.
    pub fn tried<T>(&mut self, code: impl FnOnce(&mut Self) -> T) -> T {
        self.f.tries += 1;
        let result = code(self);
        self.f.tries -= 1;
        result
    }

    /// The same, and besides there must be something to try. `span` is the whole expression, `word`
    /// is only the `try`.
    pub fn checked_try<T>(
        &mut self,
        span: Span,
        word: Span,
        code: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let with_rescue = self.f.try_with_rescue.take() == Some(span);
        let (thrown, told) = (self.thrown_now(), self.told_now());
        let runs = self.runs;
        let result = self.tried(code);
        if !with_rescue && self.runs == runs {
            self.check_useless_try(thrown, told, word);
        }
        result
    }

    /// There is a `try` or a `raise` here. If there is no `rescue` nearby, the error leaves this
    /// code.
    pub fn may_raise(&mut self) {
        self.f.raises |= self.f.rescues == 0;
    }

    /// Checks `try` before a call with a block: if an error leaves the block, it interrupts the
    /// call too.
    pub fn check_outer_try(&mut self, call: &Expr) {
        let (receiver, name, block) = match &call.kind {
            ExprKind::Call {
                receiver,
                safe,
                name,
                block: Some(BlockArg::Code(block)),
                ..
            } => {
                let dot = if *safe { "?." } else { "." };
                (receiver.as_ref().map(|r| (path(r), dot)), &**name, block)
            }
            ExprKind::Super {
                block: Some(BlockArg::Code(block)),
                ..
            } => (None, "super", block),
            _ => return,
        };
        let raises = self.f.raising_block.take() == Some(block.span);
        // An error does not leave a call with `!`.
        if !raises || self.f.tries > 0 || split_bang(name).1 {
            return;
        }
        let written = match receiver {
            None => format!(": `try {name}`"),
            Some((receiver, dot)) if !receiver.starts_with("...") => {
                format!(": `try {receiver}{dot}{name}`")
            }
            Some(_) => String::new(),
        };
        let message = format!(
            "an error from the block interrupts `{name}` too, `try` is needed before the \
             call{written}"
        );
        self.cx.error(call.span, message);
    }

    /// The class with this name after `rescue`. `Some(None)` is `Error`, and `None` is a wrong name.
    fn named_error(&self, path: &TypePath) -> Option<Option<ClassId>> {
        let names: Vec<&str> = path.path.iter().map(String::as_str).collect();
        if names == ["Error"] {
            return Some(None);
        }
        match self.cx.find_path(self.scope, &names) {
            Ok(Named::Class(id)) => Some(Some(id)),
            _ => None,
        }
    }

    /// The name after `rescue`. Reports a wrong one itself.
    pub fn caught(&mut self, path: &TypePath) -> Option<Caught> {
        if path.path == ["Error"] {
            return Some(Caught::Any);
        }
        let Some(Named::Class(id)) = self.named_type(path, "error") else {
            return None;
        };
        let what = match self.cx.classes[id].kind {
            ClassKind::Error => return Some(Caught::Only(id)),
            kind => with_article(kind),
        };
        let name = path.path.join("::");
        let message = format!("`{name}` is {what}, but a valid error name is needed here");
        self.cx.error(path.span, message);
        None
    }
}
