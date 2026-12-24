//! Types while the tree becomes IR. A variable cannot be read above its first value, so one pass
//! from top to bottom is enough, even with loops.

use dzyga_syntax::ast::{Def, Expr, Param, Type};
use dzyga_syntax::{Error, Span};

use super::{Builder, LocalKind};
use crate::types::{self, TypeError};
use crate::{ConstId, InstrKind, Ty, VarId};

/// `Dynamic` if the type is missing or not known yet, `check_signature` tells about it.
pub fn param_type(param: &Param) -> Ty {
    match &param.ty {
        Some(ty) if !param.rest => types::written(ty),
        _ => Ty::Dynamic,
    }
}

/// A function without a result type gives `nil`.
pub fn result_type(def: &Def) -> Ty {
    def.result.as_ref().map_or(Ty::Nil, types::written)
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
            let known = param_type(param);
            match &param.ty {
                None => {
                    let name = &param.name;
                    let message =
                        format!("parameter `{name}` has no type, write it: `{name} : Int`");
                    self.type_error(param.span, message);
                }
                Some(ty) if known == Ty::Dynamic => self.unknown_type(ty),
                Some(_) => self.set_declared(&param.name, known),
            }
        }
        if let Some(ty) = &def.result
            && types::written(ty) == Ty::Dynamic
        {
            self.unknown_type(ty);
        }
    }

    /// The type written for a variable.
    pub fn local_type(&mut self, ty: &Type) -> Ty {
        let known = types::written(ty);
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
        if self.is_reachable() && !want.accepts(got) {
            let advice = types::advice(want, got);
            let (want, got) = (want.name(), got.name());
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
            self.expect(result_type(def), value, span);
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
            let message = format!("a condition must be `Bool`, but this is `{}`", got.name());
            self.type_error(expr.span, message);
        }
        value
    }

    /// Finds the type of a new value and compares it with what is already in the variable.
    pub fn set_type(&mut self, target: VarId, kind: &InstrKind, span: Span) {
        let results = &self.cx.results;
        let call = |func| results.get(&func).copied().unwrap_or(Ty::Dynamic);
        let constants = &self.cx.constants;
        // A command cannot read a constant that is given a value below: it panics. A lambda can.
        let constant = |id: ConstId| match constants[id].ty {
            Ty::Never if !self.outer.is_empty() => Ty::Dynamic,
            ty => ty,
        };
        let new = match types::result(kind, &self.f.vars, call, constant) {
            Ok(new) => new,
            Err(message) => {
                self.type_error(span, message);
                Ty::Dynamic
            }
        };
        let var = &self.f.vars[target];
        let old = var.ty;
        if new == Ty::Never || old == new {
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
        let message = match &var.name {
            Some(name) => format!(
                "`{name}` is `{}`, but the new value is `{}`{advice}",
                old.name(),
                new.name()
            ),
            None if old == Ty::Nil || new == Ty::Nil => {
                let ty = if old == Ty::Nil { new } else { old };
                format!(
                    "this can be `nil`: not every branch gives `{}`. Add `else` with a value",
                    ty.name()
                )
            }
            None => format!(
                "branches have different types: `{}` and `{}`",
                old.name(),
                new.name()
            ),
        };
        self.type_error(span, message);
        if self.f.vars[target].name.is_none() {
            self.f.vars[target].ty = Ty::Dynamic;
        }
    }
}
