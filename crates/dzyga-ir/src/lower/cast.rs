//! `x.as(Int)`: tells the type of a value from a dynamic file.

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
        Some(Type { kind, span })
    }

    /// The same value with this type, or a `panic`. `written` is how the value is written.
    pub fn cast(&mut self, written: &Expr, value: VarId, ty: &Type, span: Span) -> VarId {
        // A wrong type is an error in a dynamic file too: there is nothing to check at run time.
        let dynamic = std::mem::take(&mut self.cx.dynamic);
        let told = self.cx.type_errors.len();
        self.cx.check_type(self.scope, ty);
        let want = self.cx.written(self.scope, ty);
        if self.cx.type_errors.len() == told
            && let Some(name) = self.type_param_in(ty)
        {
            let message = format!(
                "`{name}` is not known while the program runs, `.as` needs a type like `Int`"
            );
            self.type_error(ty.span, message);
        }
        self.cx.dynamic = dynamic;

        let got = self.f.vars[value].ty;
        if !matches!(got, Ty::Dynamic | Ty::Unknown | Ty::Never) {
            let text = path(written);
            let what = if text.contains("...") {
                "this value".into()
            } else {
                format!("`{text}`")
            };
            let got = self.cx.type_name(got);
            let message = format!("{what} is already `{got}`, `.as` is only needed for `Dynamic`");
            self.type_error(written.span, message);
        }
        self.emit(InstrKind::Cast { value, ty: want }, span)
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
