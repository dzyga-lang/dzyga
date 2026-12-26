//! Which types can be written to JSON and read from it.

use std::collections::HashSet;
use std::rc::Rc;

use crate::ir::line;
use crate::{Access, ClassId, Classes, EnumId, Library, ParamId, Ty, Types};

/// How to look at types: while classes are being put together there are no `Classes` yet.
pub struct Json<'a> {
    pub types: &'a Types,
    pub has_json: &'a dyn Fn(ClassId) -> bool,
    /// The type inside a struct of one value.
    pub wrapped: &'a dyn Fn(ClassId) -> Option<Ty>,
    /// The first variant with data.
    pub data: &'a dyn Fn(EnumId) -> Option<Rc<str>>,
    pub name: &'a dyn Fn(Ty) -> String,
    /// Whether `T` is known while the program runs: the function has a parameter `Type(T)`.
    pub has_type: &'a dyn Fn(ParamId) -> bool,
}

impl Json<'_> {
    /// Why there is no JSON for this type. If it is not `strict`, what is not known from the type
    /// is allowed: the value itself is checked when it is written.
    pub fn problem(&self, ty: Ty, strict: bool) -> Option<String> {
        self.problem_in(ty, strict, &mut Vec::new())
    }

    /// `around` are the structs of one value that this type is inside of.
    fn problem_in(&self, ty: Ty, strict: bool, around: &mut Vec<ClassId>) -> Option<String> {
        let name = || (self.name)(ty);
        match ty {
            Ty::Never | Ty::Unknown | Ty::Int | Ty::Float | Ty::Bool | Ty::Text => None,
            Ty::Nil | Ty::Dynamic if !strict => None,
            Ty::Optional(id) | Ty::Array(id) => {
                self.problem_in(self.types.item(id), strict, around)
            }
            Ty::Hash(id) => {
                let (key, value) = self.types.pair(id);
                match key {
                    Ty::Text | Ty::Never | Ty::Unknown => self.problem_in(value, strict, around),
                    Ty::Dynamic if !strict => self.problem_in(value, strict, around),
                    _ => Some(format!(
                        "keys in JSON are strings, and here is `{}`",
                        name()
                    )),
                }
            }
            Ty::Enum(id) if strict => (self.data)(id).map(|variant| {
                let ty = name();
                format!("there is no JSON for `{ty}`: its variant `{variant}` has data")
            }),
            Ty::Enum(_) => None,
            // Its JSON is the JSON of the value.
            Ty::Struct(id) if let Some(inner) = (self.wrapped)(id) => {
                if around.contains(&id) {
                    return None;
                }
                around.push(id);
                self.problem_in(inner, strict, around)
            }
            Ty::Class(id) | Ty::Struct(id) => (!(self.has_json)(id)).then(|| {
                let ty = name();
                format!("`{ty}` has no JSON, add `include Json` to it")
            }),
            Ty::Mixin(id) if !strict && (self.has_json)(id) => None,
            Ty::Param(id) if (self.has_type)(id) => None,
            Ty::Param(_) => Some(format!(
                "nobody knows here what `{0}` is, add a parameter `type : Type({0})`",
                name()
            )),
            _ => Some(format!("there is no JSON for `{}`", name())),
        }
    }
}

impl Classes {
    /// Whether the class has the built-in mixin `Json`.
    pub fn has_json(&self, class: ClassId) -> bool {
        line(self, class).any(|id| {
            let class = &self[id];
            let mixin = class.mixin.map_or(class, |mixin| &self[mixin]);
            mixin.library == Some(Library::Json)
        })
    }

    /// Classes and structs whose objects `JSON.parse` creates to get a value of this type.
    pub fn read_from_json(&self, types: &Types, ty: Ty) -> Vec<ClassId> {
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        let mut left = vec![ty];
        while let Some(ty) = left.pop() {
            match ty {
                Ty::Optional(id) | Ty::Array(id) => left.push(types.item(id)),
                Ty::Hash(id) => left.push(types.pair(id).1),
                // One look at each class: with other types in parentheses it has the same fields.
                Ty::Class(id) | Ty::Struct(id) if seen.insert(types.base(id)) => {
                    found.push(id);
                    let fields = self[id].fields.iter();
                    left.extend(fields.filter(|field| field.is_in_json()).map(|f| f.ty));
                }
                _ => {}
            }
        }
        found
    }
}

impl crate::Enum {
    /// The first variant with data.
    pub fn with_data(&self) -> Option<Rc<str>> {
        let mut variants = self.variants.iter();
        let found = variants.find(|variant| !variant.data.is_empty());
        found.map(|variant| variant.name.clone())
    }
}

impl crate::Field {
    pub fn is_in_json(&self) -> bool {
        self.access != Access::Private && self.lazy.is_none()
    }
}
