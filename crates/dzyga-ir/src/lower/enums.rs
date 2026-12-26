//! `enum`: its description and creating a variant.

use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Arg, BlockArg, Enum};

use super::{Builder, Context, ParamInfo, ScopeId, Signature, split_bang};
use crate::generics::Generic;
use crate::types;
use crate::{Bang, EnumId, InstrKind, Params, Ty, Types, VarId, Variant};

pub struct EnumInfo {
    /// The body it is declared in.
    pub scope: ScopeId,
    pub about: crate::Enum,
    /// The data of each variant as function parameters. The function number means nothing here.
    pub data: Vec<Signature>,
}

impl EnumInfo {
    /// `name` is the full name.
    pub fn new(declared: &Enum, name: String, scope: ScopeId, is_dynamic: bool) -> Self {
        let variants = declared.variants.iter().map(|variant| Variant {
            name: variant.name.as_str().into(),
            data: variant
                .data
                .iter()
                .map(|d| d.name.as_str().into())
                .collect(),
            types: vec![Ty::Never; variant.data.len()],
            written: variant
                .data
                .iter()
                .map(|d| (types::text(&d.ty).into(), d.ty.span))
                .collect(),
        });
        let data = declared.variants.iter().map(|variant| {
            let params = variant.data.iter().map(|data| ParamInfo {
                ty: Ty::Never,
                name: data.name.clone(),
                rest: false,
                default: None,
                borrow: None,
            });
            Signature {
                id: 0,
                params: params.collect(),
                result: Ty::Unknown,
                gives: Ty::Unknown,
                forall: Params::default(),
                on: None,
                bang: Bang::Useless,
                block: None,
                block_name: None,
                is_dynamic,
                is_loose: false,
                internal: None,
            }
        });
        Self {
            scope,
            about: crate::Enum {
                name: name.into(),
                params: Params::default(),
                variants: variants.collect(),
                is_dynamic,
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

impl Generic for Rc<EnumInfo> {
    fn with(&self, types: &Types, args: &[Ty]) -> Self {
        let params = &self.about.params;
        let data = self.data.iter();
        Rc::new(EnumInfo {
            scope: self.scope,
            about: self.about.with(types, args),
            data: data.map(|data| data.with(types, params, args)).collect(),
        })
    }
}

impl Context {
    pub fn enum_mut(&mut self, id: EnumId) -> &mut EnumInfo {
        Rc::get_mut(&mut self.enums.own_mut()[id]).expect("nobody has the description yet")
    }

    pub fn fill_enum(&mut self, id: EnumId, declared: &Enum) {
        let scope = self.enums[id].scope;
        self.visible = self.enums[id].about.params.to_vec();
        let variants = declared.variants.iter();
        let types: Vec<Vec<Ty>> = variants
            .map(|variant| {
                let data = variant.data.iter();
                data.map(|data| self.written(scope, &data.ty)).collect()
            })
            .collect();
        self.visible.clear();
        let info = self.enum_mut(id);
        for (signature, types) in info.data.iter_mut().zip(&types) {
            for (param, ty) in signature.params.iter_mut().zip(types) {
                param.ty = *ty;
            }
        }
        for (variant, types) in info.about.variants.iter_mut().zip(types) {
            variant.types = types;
        }
    }

    pub fn check_enum_types(&mut self, id: EnumId, declared: &Enum) {
        let scope = self.enums[id].scope;
        self.check_params(scope, &declared.name, &declared.params);
        self.visible = self.enums[id].about.params.to_vec();
        for data in declared.variants.iter().flat_map(|variant| &variant.data) {
            self.check_type(scope, &data.ty);
        }
        self.visible.clear();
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
                let data = self.seen_data(&info, variant);
                let values = self.arguments(&full_name, &data, args, None, None, span);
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
