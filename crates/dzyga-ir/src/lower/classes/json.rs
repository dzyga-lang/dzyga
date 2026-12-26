//! `include Json`: whether everything in the type has JSON.

use dzyga_syntax::ast::Class;

use crate::json::Json;
use crate::lower::Context;
use crate::lower::library::is_library;
use crate::types::TO_JSON;
use crate::{Access, ClassId, ClassKind, Library, Ty};

impl Context {
    /// Every field of a type with `Json` must have JSON, and nobody else writes `to_json`.
    pub fn check_json(&mut self, classes: &[&Class], first_new: ClassId) {
        for id in first_new..self.classes.len() {
            let info = &self.classes[id];
            let is_type = !matches!(info.kind, ClassKind::Mixin) && info.link.is_none();
            if is_type && !info.broken && info.extension.is_none() && self.has_json(id) {
                self.check_json_type(id, classes);
            }
        }
    }

    fn has_json(&self, id: ClassId) -> bool {
        let mut mixins = self.mixins_of(Some(self.types.base(id))).into_iter();
        mixins.any(|mixin| self.classes[mixin].library == Some(Library::Json))
    }

    fn check_json_type(&mut self, id: ClassId, classes: &[&Class]) {
        let info = self.classes[id].clone();
        let title = info.title();
        let mut problems = Vec::new();
        if let Some(method) = info.method(TO_JSON)
            && !is_library(method.place)
        {
            let message = format!(
                "`include Json` already gives `{TO_JSON}` to {title}, its own one is not allowed"
            );
            problems.push((method.place, message));
        }
        for field in &info.fields {
            let written = classes[field.owner].fields.iter();
            let written = written.rev().find(|one| *one.name == *field.name);
            let Some(place) = written.map(|field| field.span) else {
                continue;
            };
            if field.access == Access::Private || field.lazy {
                continue;
            }
            let json = Json {
                types: &self.types,
                has_json: &|id| self.has_json(id),
                wrapped: &|id| self.classes[id].wrapped(),
                data: &|id| self.enums[id].about.with_data(),
                name: &|ty| self.early_name(ty),
                has_type: &|_| false,
            };
            let is_known = self.types.walk(field.ty, &mut |ty| ty != Ty::Unknown);
            let reason = if !is_known && self.is_dynamic(place) {
                Some("there is no JSON for `Dynamic`".into())
            } else {
                json.problem(field.ty, true)
            };
            if let Some(reason) = reason {
                let name = &field.name;
                problems.push((place, format!("field `{name}` of {title}: {reason}")));
            }
        }
        for (place, message) in problems {
            // A subclass has the same fields.
            if !self.is_told(place) {
                self.error(place, message);
            }
        }
    }
}
