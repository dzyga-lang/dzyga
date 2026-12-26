//! `patch Http::Client`: a new method stands in place of the old one before anything is collected,
//! and the old one is next to it under a name that a program cannot write. The rest of the compiler
//! sees an ordinary class.

use std::collections::HashMap;

use dzyga_syntax::ast::{Arg, BlockArg, Class, Def, Expr, ExprKind, Method, Patch};
use dzyga_syntax::{Span, original_name};

use super::{Builder, Context, super_params};
use crate::{InstrKind, VarId};

/// The files where patches are already in their types and modules.
#[derive(Default)]
pub struct Patched {
    pub files: Vec<Vec<Expr>>,
    /// See `Context::originals`.
    pub originals: HashMap<usize, String>,
}

/// `None` if there are no patches.
pub fn merge(files: &[&[Expr]]) -> Option<Patched> {
    let is_patch = |expr: &Expr| matches!(expr.kind, ExprKind::Patch(_));
    if !files.iter().any(|body| body.iter().any(is_patch)) {
        return None;
    }
    let mut merged = Patched::default();
    let mut patches: Vec<Patch> = Vec::new();
    for body in files {
        let mut own = body.to_vec();
        own.retain(|expr| match &expr.kind {
            ExprKind::Patch(patch) => {
                patches.push((**patch).clone());
                false
            }
            _ => true,
        });
        merged.files.push(own);
    }
    for patch in patches {
        let ty = patch.class.name;
        for method in patch.class.methods {
            let name = original_name(&method.def.name, &ty);
            let place = method.def.name_span.start;
            let mut method = Some(method);
            for body in &mut merged.files {
                replace(body, &patch.ty.path, &mut method, &name);
            }
            merged.originals.insert(place, name);
        }
    }
    Some(merged)
}

/// Puts the method into the type or the module with this path. It is taken when that is done.
fn replace(body: &mut Vec<Expr>, path: &[String], method: &mut Option<Method>, name: &str) {
    let Some((first, rest)) = path.split_first() else {
        return replace_function(body, method, name);
    };
    for expr in body {
        match &mut expr.kind {
            ExprKind::Module(module) if module.name == *first => {
                replace(&mut module.body, rest, method, name);
            }
            ExprKind::Class(class) if class.name == *first => {
                if rest.is_empty() {
                    replace_method(class, method, name);
                } else {
                    replace(&mut class.items, rest, method, name);
                }
            }
            _ => {}
        }
    }
}

fn replace_method(class: &mut Class, new: &mut Option<Method>, name: &str) {
    let Some(method) = new else { return };
    let mut methods = class.methods.iter();
    let old =
        methods.position(|old| old.def.name == method.def.name && old.on_class == method.on_class);
    if let (Some(at), Some(method)) = (old, old.and_then(|_| new.take())) {
        class.methods[at].def.name = name.into();
        class.methods.insert(at, method);
    }
}

fn replace_function(body: &mut Vec<Expr>, new: &mut Option<Method>, name: &str) {
    let Some(method) = new else { return };
    let old = body
        .iter()
        .position(|expr| matches!(&expr.kind, ExprKind::Def(def) if def.name == method.def.name));
    if let (Some(at), Some(method)) = (old, old.and_then(|_| new.take())) {
        if let ExprKind::Def(def) = &mut body[at].kind {
            def.name = name.into();
        }
        let def = Expr {
            kind: ExprKind::Def(Box::new(method.def)),
            span: method.span,
        };
        body.insert(at, def);
    }
}

impl Context {
    /// The name of the method that this one stands instead of.
    pub fn original_of(&self, def: &Def) -> Option<&String> {
        self.originals.get(&def.name_span.start)
    }
}

impl Builder<'_> {
    /// `original` and `original(...)` in a method of a patch: a direct call of the old method.
    pub fn original_call(
        &mut self,
        args: Option<&[Arg]>,
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let name = self.def.and_then(|def| self.cx.original_of(def)).cloned();
        let (Some(def), Some(name), false) = (self.def, name, self.in_param) else {
            let message = "`original` is only allowed in the body of a method";
            self.cx.error(span, message);
            self.check_rest("original", args.unwrap_or_default(), block);
            return self.emit(InstrKind::Nil, span);
        };
        let signature = match self.class {
            Some(class) => self.cx.classes[class].signature_of(&name, self.object),
            None => self.cx.function(self.scope, &name),
        };
        // An error has been told about the class.
        let Some(signature) = signature else {
            self.check_rest("original", args.unwrap_or_default(), block);
            return self.emit(InstrKind::Nil, span);
        };
        let signature = self.seen(&name, &signature);
        let object = self.object.then(|| self.object(span));
        if let Some(args) = args {
            return self.call_function(&name, &signature, object, args, block, span);
        }
        let mut args = Vec::new();
        let mut block = None;
        for (param, local) in def.params.iter().zip(super_params(def)) {
            let kind = ExprKind::Local(local);
            let mut value = Expr { kind, span };
            if param.block {
                let value = Box::new(value);
                block = Some(BlockArg::Value { value, span });
                continue;
            }
            // The old method makes its own array.
            if param.rest {
                value = Expr {
                    kind: ExprKind::Splat(Box::new(value)),
                    span,
                };
            }
            args.push(Arg { name: None, value });
        }
        self.call_function(&name, &signature, object, &args, block.as_ref(), span)
    }
}
