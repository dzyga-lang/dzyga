//! `include Json`, `to_json` and `JSON.parse(text, Array(Order))`. `JSON` is only a name with this
//! method, an own declaration hides it.

use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Arg, BlockArg, ClassKind, Expr, ExprKind, Type, TypeKind};

use super::library::is_library;
use super::raises::Fault;
use super::scopes::{Missing, Named, Scope};
use super::{Builder, Context, split_bang};
use crate::json::Json;
use crate::{Access, ClassId, InstrKind, Ty, VarId};

const JSON: &str = "JSON";
const ERROR: &str = "JsonError";
const PARSE: &str = "JSON.parse";
const USE: &str = "write it like this: `JSON.parse(text, Array(Int))`";

pub const NOT_A_VALUE: &str = "`JSON` is not a value, it only has `JSON.parse(text, Type)`";

impl Context {
    /// `JsonError` of the language, even if the program has its own.
    fn json_error(&self) -> Option<ClassId> {
        let library = self.scopes[Scope::FILE].outer;
        match library.and_then(|scope| self.scopes[scope].own(ERROR)) {
            Some(Named::Class(id)) => Some(id),
            _ => {
                self.want_from_library(ERROR);
                None
            }
        }
    }

    /// Why `JSON.parse` cannot give this type.
    fn no_parse(&self, ty: Ty) -> Option<String> {
        let (classes, enums) = (&self.described, &self.described_enums);
        let json = Json {
            types: &self.types,
            has_json: &|id| classes.has_json(id),
            data: &|id| enums[id].with_data(),
            name: &|ty| self.type_name(ty),
        };
        if let Some(reason) = json.problem(ty, true) {
            return Some(reason);
        }
        for id in classes.read_from_json(&self.types, ty) {
            let class = &classes[id];
            let mut on_class = class.class_methods.iter();
            if class.kind == ClassKind::Class && on_class.any(|method| &*method.name == "new") {
                return Some(format!(
                    "not supported yet: {} has its own `new`",
                    class.title()
                ));
            }
            let closed = |field: &&crate::Field| {
                field.access == Access::Private && field.default.is_none() && field.lazy.is_none()
            };
            if let Some(field) = class.fields.iter().find(closed) {
                return Some(format!(
                    "`private` field `{}` of {} is not in JSON and has no default value",
                    field.name,
                    class.title()
                ));
            }
        }
        None
    }
}

impl Builder<'_> {
    /// Whether this is the built-in `JSON`.
    pub fn is_json(&self, receiver: &Expr) -> bool {
        matches!(&receiver.kind, ExprKind::Const(name) if name == JSON)
            && matches!(
                self.cx.find_path(self.scope, &[JSON]),
                Err(Missing::Error(_))
            )
    }

    pub fn json(
        &mut self,
        written: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let (name, bang) = split_bang(written);
        if is_library(span) {
            let value = self.value(&args[0].value);
            return self.emit(InstrKind::ToJson(value), span);
        }
        if name != "parse" {
            let message = format!("`{JSON}` has no method `{name}`, there is `{PARSE}`");
            self.cx.error(span, message);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        let told = self.told_now();
        if let Some(block) = block {
            self.method_block(name, Some(block));
            self.no_block(PARSE, block);
        }
        if args.iter().any(Arg::is_splat) {
            self.no_splats(PARSE, args);
            return self.emit(InstrKind::Nil, span);
        }
        if let Some(arg) = args.iter().find(|arg| arg.name.is_some()) {
            let message = format!("`{PARSE}` has no named arguments, {USE}");
            self.cx.error(arg.value.span, message);
        } else if args.len() != 2 {
            let message = format!("`{PARSE}` needs a text and a type, {USE}");
            let place = args.get(2).map_or(span, |extra| extra.value.span);
            self.cx.error(place, message);
        }
        if self.told_now() > told {
            for arg in args.iter().filter(|arg| !is_type(&arg.value)) {
                self.value(&arg.value);
            }
            return self.emit(InstrKind::Nil, span);
        }
        let text = self.value(&args[0].value);
        let Some(ty) = self.parsed_type(&args[1]) else {
            return self.emit(InstrKind::Nil, span);
        };
        let Some(error) = self.cx.json_error() else {
            // Everything is done once more together with `JsonError`.
            return self.emit(InstrKind::Nil, span);
        };
        self.guarded(bang, span, |b| {
            b.emit(InstrKind::ParseJson { text, ty, error }, span)
        })
    }

    /// The type from the second argument. Reports what is wrong with it.
    fn parsed_type(&mut self, arg: &Arg) -> Option<Ty> {
        let Some(ty) = self.cast_type(std::slice::from_ref(arg), None) else {
            let message = format!("the second argument of `{PARSE}` is a type, {USE}");
            self.cx.error(arg.value.span, message);
            return None;
        };
        // A wrong type is an error in a dynamic file too: there is nothing to read into.
        let dynamic = std::mem::take(&mut self.cx.dynamic);
        let told = self.told_now();
        self.cx.check_type(self.scope, &ty);
        let want = self.cx.written(self.scope, &ty);
        let is_wrong = self.told_now() > told;
        let problem = self.cx.no_parse(want).filter(|_| !is_wrong);
        let place = problem.is_some().then(|| self.wrong_part(&ty));
        self.cx.dynamic = dynamic;
        if let (Some(reason), Some(place)) = (problem, place) {
            let message = format!(
                "`{PARSE}` cannot give `{}`: {reason}",
                self.cx.type_name(want)
            );
            self.cx.error(place, message);
            return None;
        }
        (!is_wrong && want.is_known()).then_some(want)
    }

    /// The smallest part of the type that is wrong by itself.
    fn wrong_part(&self, ty: &Type) -> Span {
        let parts: Vec<&Type> = match &ty.kind {
            TypeKind::Named { args, .. } => args.iter().collect(),
            TypeKind::Optional(inner) => vec![inner],
            _ => Vec::new(),
        };
        let is_wrong = |part: &&Type| {
            let part = self.cx.written(self.scope, part);
            self.cx.no_parse(part).is_some()
        };
        let part = parts.into_iter().find(is_wrong);
        part.map_or(ty.span, |part| self.wrong_part(part))
    }

    /// What `JSON.parse` can raise.
    pub fn json_faults(&self, ty: Ty, error: ClassId) -> (Rc<str>, Vec<Fault>) {
        let mut faults = vec![Fault::Only(error)];
        for id in self.cx.described.read_from_json(&self.cx.types, ty) {
            for fault in self.new_faults(id) {
                if !faults.contains(&fault) {
                    faults.push(fault);
                }
            }
        }
        (PARSE.into(), faults)
    }
}

fn is_type(value: &Expr) -> bool {
    matches!(
        value.kind,
        ExprKind::Type(_) | ExprKind::Const(_) | ExprKind::Path { .. } | ExprKind::Nil
    )
}
