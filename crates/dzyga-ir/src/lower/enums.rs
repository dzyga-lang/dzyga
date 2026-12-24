//! `enum`: its description and creating a variant.

use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Arg, BlockArg, Enum};

use super::{Builder, Context, Hint, ParamInfo, ScopeId, Signature, split_bang};
use crate::{Bang, EnumId, InstrKind, Ty, VarId, Variant};

pub struct EnumInfo {
    /// The body it is declared in.
    scope: ScopeId,
    pub about: crate::Enum,
    /// The data of each variant as function parameters. The function number means nothing here.
    pub data: Vec<Signature>,
}

impl EnumInfo {
    /// `name` is the full name.
    pub fn new(declared: &Enum, name: String, scope: ScopeId) -> Self {
        let variants = declared.variants.iter().map(|variant| Variant {
            name: variant.name.as_str().into(),
            data: variant
                .data
                .iter()
                .map(|d| d.name.as_str().into())
                .collect(),
        });
        let data = declared.variants.iter().map(|variant| {
            let params = variant.data.iter().map(|data| ParamInfo {
                ty: Ty::Never,
                name: data.name.clone(),
                rest: false,
                hint: Hint::default(),
                default: None,
                borrow: None,
            });
            Signature {
                id: 0,
                params: params.collect(),
                result: Hint::default(),
                bang: Bang::Useless,
                block: None,
            }
        });
        Self {
            scope,
            about: crate::Enum {
                name: name.into(),
                variants: variants.collect(),
            },
            data: data.collect(),
        }
    }

    /// The error when the name of an `enum` is written as a value.
    pub fn not_a_value(&self) -> String {
        let (name, first) = (&self.about.name, &self.about.variants[0].name);
        format!("`{name}` is an `enum`, not a value. Write a variant like this: `{name}.{first}`")
    }
}

impl Context {
    pub fn fill_enum(&mut self, id: EnumId, declared: &Enum) {
        let scope = self.enums[id].scope;
        let variants = declared.variants.iter();
        let types: Vec<Vec<(Hint, Ty)>> = variants
            .map(|variant| {
                let data = variant.data.iter();
                data.map(|data| {
                    (
                        self.hint(scope, Some(&data.ty)),
                        self.written(scope, &data.ty),
                    )
                })
                .collect()
            })
            .collect();
        let info = Rc::get_mut(&mut self.enums[id]).expect("nobody has the description yet");
        for (signature, types) in info.data.iter_mut().zip(types) {
            for (param, (hint, ty)) in signature.params.iter_mut().zip(types) {
                param.hint = hint;
                param.ty = ty;
            }
        }
    }

    pub fn check_enum_types(&mut self, id: EnumId, declared: &Enum) {
        let scope = self.enums[id].scope;
        for data in declared.variants.iter().flat_map(|variant| &variant.data) {
            self.check_type(scope, &data.ty);
        }
    }
}

impl Builder<'_> {
    /// `Payment.pending` and `Payment.paid(100)`
    pub fn variant_call(
        &mut self,
        id: EnumId,
        written: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let (name, _) = split_bang(written);
        let info = self.cx.enums[id].clone();
        let full_name = format!("{}.{name}", info.about.name);
        if info.about.variant(name).is_ok() && args.iter().any(Arg::is_splat) {
            self.no_splats(&full_name, args);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        let problem = match info.about.variant(name) {
            Ok(variant) if args.is_empty() || !info.data[variant].params.is_empty() => {
                let values = self.arguments(&full_name, &info.data[variant], args, span);
                if let Some(block) = block {
                    self.method_block(name, Some(block));
                    self.no_block(&full_name, block);
                }
                // What is missing has already been reported.
                let data = values.params.into_iter().flatten().collect();
                let of = id;
                let value = self.emit(InstrKind::Variant { of, variant, data }, span);
                return self.banged(written, Bang::Useless, value, span);
            }
            Ok(_) => format!("variant `{name}` has no data, write `{full_name}`"),
            Err(problem) => problem,
        };
        self.cx.error(span, problem);
        self.check_rest(name, args, block);
        self.emit(InstrKind::Nil, span)
    }

    /// `:pending` where this `enum` is expected.
    pub fn symbol_variant(&mut self, of: EnumId, name: &str, span: Span) -> InstrKind {
        match self.cx.enums[of].about.by_symbol(name) {
            Ok(variant) => InstrKind::Variant {
                of,
                variant,
                data: Vec::new(),
            },
            Err(problem) => {
                self.cx.error(span, problem);
                InstrKind::Nil
            }
        }
    }
}
