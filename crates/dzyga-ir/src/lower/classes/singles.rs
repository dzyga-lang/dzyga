//! `single actor` and `main actor`: there is one for the program, and its name is a value.

use dzyga_syntax::Span;
use dzyga_syntax::ast::{self, Class};

use super::ClassInfo;
use crate::lower::scopes::{BodyConst, Named};
use crate::lower::{Builder, Context};
use crate::{ClassId, Constant, InstrKind, Ty};

impl Context {
    /// Gives the actor a place among the constants: they are new in each test and stay between the
    /// inputs of the console.
    pub fn collect_single(&mut self, id: ClassId, single: ast::Single, span: Span) {
        let place = self.constants.len();
        let class = self.class_mut(id);
        class.single = Some(crate::Single {
            place,
            span,
            is_main: single == ast::Single::Main,
        });
        let (name, scope) = (class.name.to_string(), class.scope);
        self.constants.push(Constant {
            name,
            // `Single` gives it a value, not an assignment.
            span: None,
            func: None,
            ty: Ty::Class(id),
            is_shared: false,
        });
        self.body_constants.push(BodyConst {
            id: place,
            scope,
            func: 0,
            span,
            single: Some(id),
        });
    }

    pub fn check_single(&mut self, class: &Class, info: &ClassInfo) {
        let Some(single) = info.single else {
            return;
        };
        let word = class.single.map_or("single", ast::Single::word);
        // `check_key` tells about a `key`.
        let is_key = |name: &str| class.key.as_ref().is_some_and(|key| key.name == name);
        for field in &class.fields {
            if field.default.is_some() || is_key(&field.name) {
                continue;
            }
            let message = format!(
                "field `{}` of `{word} actor {}` needs a default value: the language starts the \
                 actor itself",
                field.name, class.name
            );
            self.error(field.span, message);
        }
        for method in class.methods.iter().filter(|method| method.on_class) {
            let message = format!(
                "`{word} actor` cannot have `def self.`: `{}.{}` calls a method of the actor \
                 itself. Write it without `self.`",
                class.name, method.def.name
            );
            self.error(method.span, message);
        }
        if !single.is_main {
            return;
        }
        // In the console a new `Ui` replaces the old one.
        let mut others = self.classes.iter().take(info.id).filter_map(|other| {
            let is_other = other.name != info.name && other.single?.is_main;
            is_other.then(|| (other.name.clone(), other.single))
        });
        if let Some((name, Some(other))) = others.next() {
            let message = format!(
                "there is already `main actor {name}`, a program has only one. Write `single \
                 actor {}`",
                class.name
            );
            self.repeated(single.span, message, other.span);
        }
    }
}

impl Builder<'_> {
    pub fn is_single(&self, named: Option<Named>) -> bool {
        matches!(named, Some(Named::Class(id)) if self.cx.classes[id].single.is_some())
    }

    /// Whether `Metrics.name` tries to start this `single actor` by hand.
    pub fn starts_single(&self, named: Option<Named>, name: &str) -> bool {
        let Some(Named::Class(id)) = named else {
            return false;
        };
        ["new", "spawn"].contains(&name) && self.cx.classes[id].method(name).is_none()
    }

    /// If it has already started, nothing happens.
    pub fn start_single(&mut self, id: ClassId, span: Span) {
        self.emit(InstrKind::Single(id), span);
    }
}
