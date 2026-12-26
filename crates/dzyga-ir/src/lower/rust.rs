//! The body of a `rust def`: one call of a function in Rust.

use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Def, Type, TypeKind};

use super::library::is_library;
use super::{Builder, Context, LocalKind, ScopeId};
use crate::rust::{RUST_TYPES, RustFunction, RustType};
use crate::{InstrKind, Ty, VarId, types};

/// What a function in Rust raises.
pub const ERROR: &str = "RustError";

impl Context {
    /// Nobody else can have this name: `raises RustError` always means the error of the language.
    pub fn check_rust_error(&mut self, name: &str, span: Span) {
        if name == ERROR && !is_library(span) {
            let message =
                format!("`{ERROR}` is the error of functions in Rust, choose another name");
            self.error(span, message);
        }
    }

    /// What is written in the first line, or `None` if something is wrong with it.
    fn rust_type(&mut self, scope: ScopeId, ty: &Type) -> Option<RustType> {
        let told = self.errors.len() + self.type_errors.len();
        if self.is_dynamic(ty.span) {
            // Rust needs exact types in a dynamic file too.
            let dynamic = std::mem::take(&mut self.dynamic);
            self.check_type(scope, ty);
            let known = self.known_rust_type(scope, ty);
            self.dynamic = dynamic;
            let is_wrong = self.errors.len() + self.type_errors.len() > told;
            return known.filter(|_| !is_wrong);
        }
        self.known_rust_type(scope, ty)
    }

    fn known_rust_type(&mut self, scope: ScopeId, ty: &Type) -> Option<RustType> {
        let want = self.written(scope, ty);
        let known = RustType::of(&self.types, want);
        if known.is_none() && want != Ty::Unknown {
            let place = self.not_in_rust(scope, ty);
            let message = format!(
                "`{}` cannot be passed to Rust, there are only {RUST_TYPES}",
                types::text(place)
            );
            self.error(place.span, message);
        }
        known
    }

    /// The smallest part of the type that is wrong by itself.
    fn not_in_rust<'t>(&self, scope: ScopeId, ty: &'t Type) -> &'t Type {
        let parts: Vec<&Type> = match &ty.kind {
            TypeKind::Named { path, args } if path.len() == 1 && path[0] == "Array" => {
                args.iter().collect()
            }
            TypeKind::Optional(inner) => vec![inner],
            TypeKind::Tuple(parts) => parts.iter().collect(),
            _ => Vec::new(),
        };
        let is_wrong =
            |part: &&Type| RustType::of(&self.types, self.written(scope, part)).is_none();
        let part = parts.into_iter().find(is_wrong);
        part.map_or(ty, |part| self.not_in_rust(scope, part))
    }
}

impl Builder<'_> {
    /// `word` is where `rust` is.
    pub fn rust_call(&mut self, def: &Def, word: Span) -> VarId {
        let place = Span {
            start: word.start,
            end: def.name_span.end,
        };
        if self.cx.input > 0 && word.start >= self.cx.input && !is_library(word) {
            let message = "`rust def` is only allowed in files: the crate is built before the \
                           program starts";
            self.cx.error(place, message);
            return self.emit(InstrKind::Nil, place);
        }
        let told = self.told_now();
        let mut params = Vec::new();
        for param in &def.params {
            let ty = param.ty.as_ref().expect("the parser asks for a type");
            let known = self.cx.rust_type(self.scope, ty);
            params.extend(known.map(|known| (param.name.as_str().into(), known)));
        }
        let result = match &def.result {
            Some(ty) if ty.kind != TypeKind::Nil => self.cx.rust_type(self.scope, ty),
            _ => None,
        };
        for ty in &def.raises {
            let is_own = matches!(&ty.kind, TypeKind::Named { path, args }
                if path.len() == 1 && path[0] == ERROR && args.is_empty());
            if !is_own {
                let message =
                    format!("a function in Rust can only raise `{ERROR}`: write `raises {ERROR}`");
                self.cx.error(ty.span, message);
            }
        }
        let is_wrong = self.told_now() > told || params.len() < def.params.len();
        let error = match def.raises.is_empty() {
            true => None,
            // Without the class everything is done once more together with it.
            false => self.cx.library_class(ERROR),
        };
        if is_wrong {
            return self.emit(InstrKind::Nil, place);
        }
        let args = def.params.iter().map(|param| self.param_var(&param.name));
        let args = args.collect();
        let function = RustFunction {
            spin: self.cx.spin_at(word),
            name: def.name.as_str().into(),
            params,
            result,
            raises: !def.raises.is_empty(),
            signature: "".into(),
            place,
        };
        if error.is_some() {
            self.may_raise();
        }
        let ty = self.cx.result_type(self.scope, def);
        let function = Rc::new(function.signed());
        let kind = InstrKind::Rust {
            function,
            args,
            ty,
            error,
        };
        self.emit(kind, place)
    }

    fn param_var(&self, name: &str) -> VarId {
        let mut locals = self.f.locals.iter();
        let known = locals.find_map(|local| match &local.kind {
            LocalKind::Var { id, .. } if local.name == name => Some(*id),
            _ => None,
        });
        known.expect("every parameter has a variable")
    }
}
