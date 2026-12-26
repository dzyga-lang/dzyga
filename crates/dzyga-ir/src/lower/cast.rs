//! `x.as(Int)`: tells the type of a value from a dynamic file. `x.to(Array(Int))` also checks and
//! copies what is inside.

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Arg, BlockArg, Expr, ExprKind, Type, TypeKind};

use super::scopes::{Named, path_names};
use super::{Builder, path};
use crate::{InstrKind, Ty, VarId};

impl Builder<'_> {
    /// The type in the parentheses. `None` if these are ordinary arguments.
    pub fn cast_type(&self, args: &[Arg], block: Option<&BlockArg>) -> Option<Type> {
        let [Arg { name: None, value }] = args else {
            return None;
        };
        if block.is_some() {
            return None;
        }
        let kind = match &value.kind {
            ExprKind::Type(ty) => return Some((**ty).clone()),
            ExprKind::Nil => TypeKind::Nil,
            _ if matches!(self.named(value), Some(Named::Const(_))) => return None,
            _ => TypeKind::Named {
                path: path_names(value)?.into_iter().map(String::from).collect(),
                args: Vec::new(),
            },
        };
        let span = value.span;
        Some(Type {
            kind,
            span,
            named: None,
        })
    }

    /// The value with this type, or a `panic`. `written` is how the value is written, `name` is
    /// `as` or `to`.
    pub fn cast(
        &mut self,
        written: &Expr,
        value: VarId,
        name: &str,
        ty: &Type,
        span: Span,
    ) -> VarId {
        let copy = name == "to";
        // A wrong type is an error in a dynamic file too: there is nothing to check at run time.
        let dynamic = std::mem::take(&mut self.cx.dynamic);
        let told = self.cx.type_errors.len();
        self.cx.check_type(self.scope, ty);
        let want = self.cx.written(self.scope, ty);
        if self.cx.type_errors.len() == told
            && let Some(param) = self.type_param_in(ty)
        {
            let message = format!(
                "`{param}` is not known while the program runs, `.{name}` needs a type like `Int`"
            );
            self.type_error(ty.span, message);
        }
        self.cx.dynamic = dynamic;

        let got = self.f.vars[value].ty;
        let is_useful = |ty| matches!(ty, Ty::Dynamic | Ty::Unknown | Ty::Never);
        let is_useless = if copy {
            self.cx.types.walk(got, &mut |ty| !is_useful(ty))
        } else {
            !is_useful(got)
        };
        if is_useless {
            let text = path(written);
            let what = if text.contains("...") {
                "this value".into()
            } else {
                format!("`{text}`")
            };
            let got = self.cx.type_name(got);
            let why = if copy {
                "`.to` is only needed if there is `Dynamic` in the type"
            } else {
                "`.as` is only needed for `Dynamic`"
            };
            let message = format!("{what} is already `{got}`, {why}");
            self.type_error(written.span, message);
        }
        let ty = want;
        self.emit(InstrKind::Cast { value, ty, copy }, span)
    }

    /// The first `T` in the type.
    fn type_param_in(&self, ty: &Type) -> Option<String> {
        let parts: Vec<&Type> = match &ty.kind {
            TypeKind::Nil => Vec::new(),
            TypeKind::Named { path, args } => {
                if let [name] = path.as_slice()
                    && matches!(self.cx.written(self.scope, ty), Ty::Param(_))
                {
                    return Some(name.clone());
                }
                args.iter().collect()
            }
            TypeKind::Optional(inner) => vec![inner],
            TypeKind::Tuple(parts) => parts.iter().collect(),
            TypeKind::Function { params, result, .. } => params.iter().chain([&**result]).collect(),
        };
        parts.into_iter().find_map(|part| self.type_param_in(part))
    }
}
