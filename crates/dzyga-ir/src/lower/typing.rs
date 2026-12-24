//! Types while the tree becomes IR. A variable cannot be read above its first value, so one pass
//! from top to bottom is enough, even with loops.

use std::cell::RefCell;

use dzyga_syntax::ast::{ClassKind, Def, Expr, Param, Type, TypeKind};
use dzyga_syntax::{Error, Span};

use super::{Builder, Context, Hint, LocalKind, Named, ScopeId};
use crate::types::{self, Known, TypeError};
use crate::{BinaryOp, ConstId, Instr, InstrKind, Ty, VarId};

impl Context {
    /// The written type, `Dynamic` if we do not know it yet. `scope` is the body it is written in.
    pub fn written(&self, scope: ScopeId, ty: &Type) -> Ty {
        let known = types::written(ty);
        let TypeKind::Named { path, args } = &ty.kind else {
            return known;
        };
        if let ([name], [item]) = (path.as_slice(), args.as_slice())
            && name == "Array"
        {
            let item = self.written(scope, item);
            return self.arrays.borrow_mut().of(item);
        }
        if known != Ty::Dynamic || !args.is_empty() {
            return known;
        }
        match self.find_type(scope, path) {
            Some(Named::Class(id)) if self.classes[id].kind == ClassKind::Struct => Ty::Struct(id),
            _ => Ty::Dynamic,
        }
    }

    /// `Dynamic` if the type is missing or not known yet, `check_signature` tells about it.
    pub fn param_type(&self, scope: ScopeId, param: &Param) -> Ty {
        match &param.ty {
            Some(ty) if !param.rest => self.written(scope, ty),
            _ => Ty::Dynamic,
        }
    }

    /// A function without a result type gives `nil`.
    pub fn result_type(&self, scope: ScopeId, def: &Def) -> Ty {
        let result = def.result.as_ref();
        result.map_or(Ty::Nil, |ty| self.written(scope, ty))
    }

    fn type_name(&self, ty: Ty) -> String {
        types::type_name(&self.described, &self.arrays.borrow(), ty)
    }
}

impl Builder<'_> {
    pub fn type_error(&mut self, span: Span, message: String) {
        let func = self.f.id;
        let error = Error { span, message };
        self.cx.type_errors.push(TypeError { func, error });
    }

    fn unknown_type(&mut self, ty: &Type) {
        let message = format!("not supported yet: type `{}`", types::text(ty));
        self.type_error(ty.span, message);
    }

    /// Sets types of parameters and tells what is wrong with the signature.
    pub fn check_signature(&mut self, def: &Def) {
        for param in &def.params {
            if param.block {
                let message = format!("not supported yet: block parameter `&{}`", param.name);
                self.type_error(param.span, message);
                continue;
            }
            if param.rest {
                let message = format!("not supported yet: parameter `*{}`", param.name);
                self.type_error(param.span, message);
                continue;
            }
            let known = self.cx.param_type(self.scope, param);
            match &param.ty {
                None => {
                    let name = &param.name;
                    let message =
                        format!("parameter `{name}` has no type, write it: `{name} : Int`");
                    self.type_error(param.span, message);
                }
                Some(ty) if matches!(known, Ty::Dynamic | Ty::Nil) => self.unknown_type(ty),
                Some(ty) => {
                    self.set_declared(&param.name, known);
                    if let Ty::Array(_) = known {
                        self.check_array_param(param, ty);
                    }
                }
            }
        }
        if let Some(ty) = &def.result
            && matches!(self.cx.written(self.scope, ty), Ty::Dynamic | Ty::Array(_))
        {
            self.unknown_type(ty);
        }
    }

    /// An array belongs to one function, so for now it can only be borrowed.
    fn check_array_param(&mut self, param: &Param, ty: &Type) {
        if param.borrow.is_none() {
            let ty_text = types::text(ty);
            let message = format!(
                "not supported yet: parameter of type `{ty_text}` without `borrow`, write \
                 `borrow {ty_text}`"
            );
            self.type_error(ty.span, message);
        }
        if let Some(default) = &param.default {
            let message = "not supported yet: an array as a default value".into();
            self.type_error(default.span, message);
        }
    }

    /// The type written for a variable.
    pub fn local_type(&mut self, ty: &Type) -> Ty {
        let known = self.cx.written(self.scope, ty);
        if known == Ty::Dynamic {
            self.unknown_type(ty);
        }
        known
    }

    /// The variable has this type from now on, whatever its first value is.
    pub fn set_declared(&mut self, name: &str, ty: Ty) {
        if let Some((
            0,
            LocalKind::Var {
                id, cell: false, ..
            },
        )) = self.local(name)
        {
            let id = *id;
            self.f.vars[id].ty = ty;
        }
    }

    /// Checks a value for a place where the type is written.
    pub fn expect(&mut self, want: Ty, value: VarId, span: Span) {
        let got = self.f.vars[value].ty;
        if got == Ty::EMPTY && matches!(want, Ty::Array(_) | Ty::Dynamic) {
            self.f.vars[value].ty = want;
        }
        if self.is_reachable() && !want.accepts(got) {
            let advice = types::advice(want, got);
            let (want, got) = (self.cx.type_name(want), self.cx.type_name(got));
            let message = format!("expected `{want}`, but this is `{got}`{advice}");
            self.type_error(span, message);
        }
    }

    /// The constant gets this value.
    pub fn constant_type(&mut self, id: ConstId, ty: Option<&Type>, value: VarId, span: Span) {
        let ty = match ty {
            Some(ty) => {
                let ty = self.local_type(ty);
                self.expect(ty, value, span);
                ty
            }
            None => self.f.vars[value].ty,
        };
        self.cx.constants[id].ty = ty;
    }

    pub fn expect_result(&mut self, def: &Def, value: VarId, span: Span) {
        if def.result.is_some() {
            let result = self.cx.result_type(self.scope, def);
            self.expect(result, value, span);
        }
    }

    /// The code after `return`, `break`, `next` and `raise` does not run.
    fn is_reachable(&self) -> bool {
        self.f.blocks[self.f.current].end.is_none()
    }

    /// The value of a condition.
    pub fn condition(&mut self, expr: &Expr) -> VarId {
        let value = self.value(expr);
        let got = self.f.vars[value].ty;
        if self.is_reachable() && !Ty::Bool.accepts(got) {
            let got = self.cx.type_name(got);
            let message = format!("a condition must be `Bool`, but this is `{got}`");
            self.type_error(expr.span, message);
        }
        value
    }

    /// Finds the type of a new value and compares it with what is already in the variable.
    pub fn set_type(&mut self, target: VarId, kind: &InstrKind, span: Span) {
        let empty = RefCell::default();
        let results = &self.cx.results;
        let constants = &self.cx.constants;
        // A command cannot read a constant that is given a value below: it panics. A lambda can.
        let in_lambda = !self.outer.is_empty();
        let known = Known {
            classes: &self.cx.described,
            arrays: &self.cx.arrays,
            empty: &empty,
            vars: &self.f.vars,
            from: self.class,
            call: &|func| results.get(&func).copied().unwrap_or(Ty::Dynamic),
            constant: &|id: ConstId| match constants[id].ty {
                Ty::Never if in_lambda => Ty::Dynamic,
                ty => ty,
            },
            int: &|var| self.int_from_code(var),
        };
        let new = match known.result(kind) {
            Ok(new) => new,
            Err(problem) => {
                let place = problem.place.and_then(|var| self.f.places.get(&var));
                let span = place.copied().unwrap_or(span);
                self.type_error(span, problem.message);
                Ty::Dynamic
            }
        };
        for (id, ty) in empty.into_inner() {
            let var = &mut self.f.vars[id];
            if var.ty == Ty::EMPTY && var.name.is_none() {
                var.ty = ty;
            }
        }
        let var = &self.f.vars[target];
        let old = var.ty;
        if new == Ty::Never || old == new {
            return;
        }
        if old == Ty::EMPTY && matches!(new, Ty::Array(_) | Ty::Dynamic) {
            // `ready ? [] : [1]`. For a variable `[]` is already an error, see `settle_empty`.
            if var.name.is_none() {
                self.f.vars[target].ty = new;
            }
            return;
        }
        if old == Ty::Never {
            self.f.vars[target].ty = new;
            return;
        }
        if old.accepts(new) {
            // A written type stays, a type we do not know spreads.
            if new == Ty::Dynamic && var.name.is_none() {
                self.f.vars[target].ty = Ty::Dynamic;
            }
            return;
        }
        let advice = types::advice(old, new);
        let (old_name, new_name) = (self.cx.type_name(old), self.cx.type_name(new));
        let message = match &var.name {
            Some(name) => {
                format!("`{name}` is `{old_name}`, but the new value is `{new_name}`{advice}")
            }
            None if old == Ty::Nil || new == Ty::Nil => {
                let ty = if old == Ty::Nil { new_name } else { old_name };
                format!("this can be `nil`: not every branch gives `{ty}`. Add `else` with a value")
            }
            None => {
                format!("branches have different types: `{old_name}` and `{new_name}`")
            }
        };
        self.type_error(span, message);
        if self.f.vars[target].name.is_none() {
            self.f.vars[target].ty = Ty::Dynamic;
        }
    }

    /// The instruction for `[a, b]`. `hint` is about the elements.
    pub fn array(&mut self, items: &[Expr], values: Vec<VarId>, hint: &Hint, span: Span) -> VarId {
        let mut told = false;
        if matches!(hint, Hint::Float) {
            for (item, value) in items.iter().zip(&values) {
                if self.f.vars[*value].ty == Ty::Int {
                    self.expect(Ty::Float, *value, item.span);
                    told = true;
                }
            }
        }
        let kind = InstrKind::Array(values);
        if !told {
            return self.emit(kind, span);
        }
        let target = self.var(None);
        self.f.vars[target].ty = self.cx.arrays.borrow_mut().of(Ty::Float);
        if self.is_reachable() {
            let block = &mut self.f.blocks[self.f.current];
            block.instrs.push(Instr { target, kind, span });
        }
        target
    }

    /// Gives a type to every `[]` whose value went to a place with a type, and tells about the
    /// others. Called when all the code is ready.
    pub fn settle_empty(&mut self) {
        let is_empty = |ty: Ty| ty == Ty::EMPTY;
        if !self.f.vars.iter().any(|var| is_empty(var.ty)) {
            return;
        }
        let mut changed = true;
        while changed {
            changed = false;
            let instrs = self
                .f
                .blocks
                .iter()
                .rev()
                .flat_map(|b| b.instrs.iter().rev());
            for instr in instrs {
                let from = match instr.kind {
                    InstrKind::Copy(from) | InstrKind::Move(from) => from,
                    InstrKind::Binary {
                        op: BinaryOp::Push,
                        left,
                        ..
                    } => left,
                    _ => continue,
                };
                let ty = self.f.vars[instr.target].ty;
                let from = &mut self.f.vars[from];
                if !is_empty(ty) && is_empty(from.ty) && from.name.is_none() {
                    from.ty = ty;
                    changed = true;
                }
            }
        }
        let instrs = self.f.blocks.iter().flat_map(|block| &block.instrs);
        let unknown = instrs.filter(|instr| {
            matches!(&instr.kind, InstrKind::Array(items) if items.is_empty())
                && is_empty(self.f.vars[instr.target].ty)
        });
        let unknown: Vec<Span> = unknown.map(|instr| instr.span).collect();
        for span in unknown {
            let message =
                "the type of `[]` is not known here, write it: `items : Array(Int) = []`".into();
            self.type_error(span, message);
        }
    }

    /// The integer written in the code whose value lies in this variable.
    fn int_from_code(&self, var: VarId) -> Option<i64> {
        let instrs = self.f.blocks[self.f.current].instrs.iter().rev();
        let mut written = instrs.filter(|instr| instr.target == var);
        match written.next()?.kind {
            InstrKind::Int(value) => Some(value),
            _ => None,
        }
    }
}
