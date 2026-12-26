//! `include Enumerable(Song)`: what lies in the type and whether its own methods fit those that come
//! with the mixin. The methods themselves are in `std/methods.dzg`.

use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Class, ClassKind, Include, Method};

use super::{ClassInfo, MethodInfo, mixins};
use crate::lower::{Context, Signature};
use crate::methods::{LibraryMethod, library_method};
use crate::types::{self, library_kind};
use crate::{ClassId, FunctionType, Library, Ty};

impl Context {
    /// What is wrong with the types in parentheses after the name of a mixin.
    pub(super) fn wrong_args(&self, mixin: ClassId, include: &Include) -> Option<String> {
        let count = include.args.len();
        if self.classes[mixin].library == Some(Library::Enumerable) {
            return (count != 1).then(|| {
                "`Enumerable` needs one type, the type of an element: `include Enumerable(Int)`"
                    .into()
            });
        }
        let message = "not supported yet: types in parentheses after the name of a mixin";
        (count > 0).then(|| message.into())
    }

    /// The type of an element is known before anything else about the class.
    pub(super) fn find_items(&mut self, id: ClassId, class: &Class, includes: &[mixins::Include]) {
        let is_ours = |include: &&mixins::Include| {
            self.classes[include.mixin].library == Some(Library::Enumerable)
        };
        let Some(place) = includes.iter().find(is_ours).map(|include| include.place) else {
            return;
        };
        let mut written = class.includes.iter();
        let written = written.find(|include| include.mixin.span == place);
        let written = written.expect("the mixin is written in this class");
        let params = self.classes[id].params.clone();
        let items = self.written_with(self.classes[id].scope, &written.args[0], &params);
        self.class_mut(id).items = Some(items);
    }

    /// The class also gets the type of an element from its ancestors.
    pub(super) fn join_items(&mut self, info: &mut ClassInfo, parent: &ClassInfo) {
        // The mixin of the library itself has any elements.
        let Some(known) = parent.items.filter(|_| parent.library.is_none()) else {
            return;
        };
        let own = *info.items.get_or_insert(known);
        if self.same(own, known) {
            return;
        }
        let (own, known) = (self.early_name(own), self.early_name(known));
        let message = format!(
            "elements here are `{own}`, but {} already has `Enumerable({known})`",
            parent.title()
        );
        let place = info.include.or(info.link.as_ref().map(|link| link.place));
        let place = place.expect("a class with its own elements has an `include`");
        self.error(place, message);
    }

    /// `each` as the type has to write it.
    pub(super) fn right_each(&self, id: ClassId) -> String {
        let item = self.classes[id].items.unwrap_or_default();
        format!("`def each(&block : {} -> nil)`", self.early_name(item))
    }

    /// Checks `each` and the methods that the type writes itself instead of the ready ones.
    pub(super) fn check_enumerable(&mut self, id: ClassId, classes: &[&Class]) {
        let info = self.classes[id].clone();
        let Some(items) = info.items else {
            return;
        };
        let next = |id: &ClassId| self.classes[*id].parent;
        let mut line = std::iter::successors(info.parent, next).map(|id| &self.classes[id]);
        let parent = line.find(|class| class.link.is_none());
        let is_new = parent.is_none_or(|parent| parent.items.is_none());
        // What comes from the parent is right by itself, so the error is about the `include`.
        let at = |from: ClassId, span: Span| match info.include {
            Some(place) if from != id => place,
            _ => span,
        };
        for method in &info.methods {
            let is_mixin = self.classes[method.from].kind == ClassKind::Mixin;
            if method.is_abstract || method.from != id && (is_mixin || !is_new) {
                continue;
            }
            let mut written = classes[method.from].methods.iter();
            let written = written.find(|one| !one.on_class && *one.def.name == *method.name);
            let Some(written) = written else {
                continue;
            };
            let name = &*method.name;
            let word = self.hiding_word(written);
            let problem = if name == "each" {
                self.wrong_each(id, items, word, written, &method.signature)
            } else {
                library_method(name, 0)
                    .and_then(|ready| self.wrong_ready(&ready, word, written, &method.signature))
            };
            if let Some(message) = problem {
                self.error(at(method.from, written.span), message);
            }
        }
        for field in &info.fields {
            let is_mixin = self.classes[field.owner].kind == ClassKind::Mixin;
            if field.owner != id && (is_mixin || !is_new)
                || library_method(&field.name, 0).is_none()
            {
                continue;
            }
            let written = classes[field.owner].fields.iter();
            let mut written = written.filter(|one| *one.name == *field.name);
            let Some(written) = written.next() else {
                continue;
            };
            let message = format!(
                "`{}` is a method of mixin `Enumerable`, choose another name for the field",
                field.name
            );
            self.error(at(field.owner, written.span), message);
        }
    }

    fn wrong_each(
        &self,
        id: ClassId,
        items: Ty,
        word: Option<&str>,
        method: &Method,
        signature: &Signature,
    ) -> Option<String> {
        let right = self.right_each(id);
        if let Some(word) = word {
            return Some(format!(
                "`Enumerable` needs `each`, it cannot be `{word}`: {right}"
            ));
        }
        let params = method.def.params.iter().filter(|param| !param.block);
        if params
            .clone()
            .any(|param| param.default.is_none() && !param.rest)
        {
            return Some(format!(
                "`each` for `Enumerable` takes only a block: {right}"
            ));
        }
        let Some(block) = &signature.block else {
            return Some(format!(
                "`each` for `Enumerable` needs a block with one parameter: {right}"
            ));
        };
        // Without a type nothing is known about the block of a dynamic file.
        let block = block.as_ref()?;
        let [item] = block.params[..] else {
            return Some(format!(
                "the block of `each` for `Enumerable` must have one parameter: {right}"
            ));
        };
        let fits = |want, got| {
            self.same(want, got) || types::accepts(&self.program_classes(), &self.types, want, got)
        };
        if !fits(items, item) || !matches!(block.result, Ty::Nil | Ty::Unknown) {
            return Some(format!(
                "the block of `each` does not fit `Enumerable({})`: {right}",
                self.early_name(items)
            ));
        }
        None
    }

    /// What is wrong with the own method that stands instead of a ready one.
    fn wrong_ready(
        &self,
        ready: &LibraryMethod,
        word: Option<&str>,
        method: &Method,
        signature: &Signature,
    ) -> Option<String> {
        let name = &method.def.name;
        if let Some(word) = word {
            return Some(format!(
                "`{name}` is a method of mixin `Enumerable`, it cannot be `{word}`"
            ));
        }
        let params = method.def.params.iter().filter(|param| !param.block);
        let need = params
            .clone()
            .filter(|param| param.default.is_none() && !param.rest);
        let (need, most) = (need.count(), params.count());
        // `first` can also take a number.
        let some = library_method(name, 1).filter(|some| some.args != ready.args);
        let fits = |args: usize| (need..=most).contains(&args);
        let has_place = fits(ready.args) || some.is_some_and(|some| fits(some.args));
        if !has_place || signature.block.is_some() != ready.needs_block {
            let args = match ready.args {
                0 => "no arguments".to_string(),
                _ => "one argument".to_string(),
            };
            let block = if ready.needs_block {
                " and a block"
            } else {
                " and no block"
            };
            return Some(format!(
                "`{name}` of mixin `Enumerable` takes {args}{block}, and here the parameters are \
                 different"
            ));
        }
        let kind = library_kind(name)?;
        let result = signature.gives;
        let fits = !result.is_known() || signature.is_dynamic || kind.fits(&self.types, result);
        (!fits).then(|| {
            let result = self.early_name(result);
            format!(
                "`{name}` of mixin `Enumerable` gives {}, and here it is `{result}`",
                kind.text()
            )
        })
    }

    /// A mixin with `Enumerable` calls `each` that it does not have yet, and knows the elements.
    pub(super) fn type_each(&self, host: ClassId, each: &mut MethodInfo) {
        let Some(item) = self.classes[host].items else {
            return;
        };
        let signature = Rc::get_mut(&mut each.signature).expect("it is a new copy");
        signature.block = Some(Some(Rc::new(FunctionType {
            params: vec![item],
            result: Ty::Nil,
            raises: Vec::new(),
        })));
    }
}
