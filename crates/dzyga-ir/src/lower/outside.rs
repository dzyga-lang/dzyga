//! What an ordinary file knows about code from a dynamic one: results are `Dynamic`, any argument
//! fits, any error can come from there.

use std::rc::Rc;

use super::classes::is_operator;
use super::enums::EnumInfo;
use super::{Builder, Context, ParamInfo, Signature};
use crate::generics::Table;
use crate::{Bang, ClassId, Classes, ConstId, Enums, FunctionType, Params, Ty, Types};

/// The language calls these by itself, there is no place for `try` before them. Their results have
/// the usual types.
pub fn is_silent(name: &str) -> bool {
    ["to_s", "hash", "==", "<=>", "[]="].contains(&name)
        || name.ends_with('=') && !is_operator(name)
}

/// The type an argument or a field value is brought to: `3` becomes `3.0`, and a symbol becomes a
/// variant. Nothing else is known from a type written in a dynamic file.
pub fn loosened(types: &Types, ty: Ty) -> Ty {
    match ty {
        Ty::Float | Ty::Enum(_) => ty,
        Ty::Function(_) => match types.lambda(ty) {
            Some(known) => types.function(
                vec![Ty::Dynamic; known.params.len()],
                Ty::Dynamic,
                vec![None],
            ),
            None => Ty::Dynamic,
        },
        Ty::Optional(id) => match loosened(types, types.item(id)) {
            Ty::Dynamic => Ty::Dynamic,
            inner => types.optional(inner),
        },
        _ => Ty::Dynamic,
    }
}

impl Signature {
    /// The same as it is seen from an ordinary file.
    pub fn outside(&self, name: &str, types: &Types) -> Self {
        let params = self.params.iter().map(|param| ParamInfo {
            ty: if param.rest {
                Ty::Dynamic
            } else {
                loosened(types, param.ty)
            },
            ..param.clone()
        });
        let block = self.block.as_ref().map(|block| {
            let count = block.as_ref()?.params.len();
            Some(Rc::new(any_block(count)))
        });
        let (result, gives) = if is_silent(name) {
            (self.result, self.gives)
        } else {
            (Ty::Dynamic, Ty::Dynamic)
        };
        Self {
            id: self.id,
            params: params.collect(),
            result,
            gives,
            forall: Params::default(),
            on: self.on,
            bang: Bang::Raises { optional: true },
            block,
            block_name: self.block_name.clone(),
            is_dynamic: true,
            is_loose: true,
            internal: self.internal.clone(),
        }
    }
}

/// The type of a block for a dynamic function.
fn any_block(params: usize) -> FunctionType {
    FunctionType {
        params: vec![Ty::Dynamic; params],
        result: Ty::Dynamic,
        raises: vec![None],
    }
}

impl Context {
    /// Descriptions of classes and enums for ordinary files.
    pub fn describe_outside(&mut self) {
        if self.dynamic.is_empty() {
            self.outside = self.described.clone();
            self.outside_enums = self.described_enums.clone();
            return;
        }
        let classes = self.classes.iter().map(|class| {
            let mut about = class.describe(&self.types);
            for field in about.fields.iter_mut().filter(|field| field.is_dynamic) {
                field.ty = Ty::Dynamic;
            }
            for (method, info) in about.methods.iter_mut().zip(class.signatures()) {
                if !info.is_dynamic {
                    continue;
                }
                let seen = info.outside(&method.name, &self.types);
                method.params = seen.describe_params(&self.types);
                for param in &mut method.params {
                    param.ty = Ty::Dynamic;
                }
                method.bang = seen.bang;
                method.result = seen.gives;
                method.forall = seen.forall;
            }
            about
        });
        self.outside = Rc::new(Table::new(classes.collect(), self.types.clone()));
        let enums = self.enums.iter().map(|info| {
            let mut about = info.about.clone();
            if about.is_dynamic {
                for variant in &mut about.variants {
                    variant.types.fill(Ty::Dynamic);
                }
            }
            about
        });
        self.outside_enums = Rc::new(Table::new(enums.collect(), self.types.clone()));
    }

    pub fn is_dynamic_constant(&self, id: ConstId) -> bool {
        let span = self.constants[id].span;
        span.is_some_and(|span| self.is_dynamic(span))
    }

    /// Whether some code of this class or its ancestors is in a dynamic file.
    pub fn has_dynamic_code(&self, class: ClassId) -> bool {
        let mut next = Some(self.types.base(class));
        while let Some(id) = next {
            if self.dynamic_classes.contains(&id) {
                return true;
            }
            next = self.classes[id].parent;
        }
        false
    }
}

impl Builder<'_> {
    pub fn classes(&self) -> &Rc<Classes> {
        if self.is_dynamic {
            &self.cx.described
        } else {
            &self.cx.outside
        }
    }

    pub fn enums(&self) -> &Rc<Enums> {
        if self.is_dynamic {
            &self.cx.described_enums
        } else {
            &self.cx.outside_enums
        }
    }

    /// The signature as this code sees it.
    pub fn seen(&self, name: &str, signature: &Rc<Signature>) -> Rc<Signature> {
        if signature.is_dynamic && !signature.is_loose && !self.is_dynamic {
            Rc::new(signature.outside(name, &self.cx.types))
        } else {
            signature.clone()
        }
    }

    /// The type of a place declared in a class: a field or the value of a setter.
    pub fn seen_type(&self, ty: Ty, is_dynamic: bool) -> Ty {
        if is_dynamic && !self.is_dynamic {
            loosened(&self.cx.types, ty)
        } else {
            ty
        }
    }

    /// The same for the data of a variant.
    pub fn seen_data(&self, info: &EnumInfo, variant: usize) -> Signature {
        let data = &info.data[variant];
        if data.is_dynamic && !self.is_dynamic {
            data.outside("", &self.cx.types)
        } else {
            data.clone()
        }
    }
}
