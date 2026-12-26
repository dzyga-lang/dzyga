//! Mixins. Each type with a mixin gets its own copy of it in the line of ancestors, between the type
//! and its parent: `User -> Tagged -> Named -> Base`. So fields, taken names, `private` and `super`
//! work the same as with a parent.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dzyga_syntax::ast::{Class, ClassKind, Method};
use dzyga_syntax::{Span, VALUE};

use super::inherit::{field_name, show_signature, show_type};
use super::results::Written;
use super::{ClassInfo, FieldInfo, Hidden, MethodInfo, OwnParts, lower_class};
use crate::lower::scopes::Missing;
use crate::lower::{Builder, Context, Function};
use crate::{Access, ClassId, FuncId, Library};

/// The copy of a mixin for one type.
pub struct Link {
    pub mixin: ClassId,
    pub host: ClassId,
    /// The `include` in the text of the type.
    pub place: Span,
    /// What the text of the mixin sees: its own names and names from the mixins it includes.
    pub names: HashSet<Rc<str>>,
    /// Whether it comes from `test_setup`: then `let` and methods of the groups around stay.
    pub is_weak: bool,
}

#[derive(Clone, Copy)]
pub struct Include {
    pub(super) mixin: ClassId,
    pub(super) place: Span,
    pub(super) is_weak: bool,
}

/// How many errors there were at some moment.
#[derive(Clone, Copy)]
pub struct Before {
    pub errors: usize,
    pub type_errors: usize,
    pub warnings: usize,
}

/// The code of mixins for each type that has them.
pub fn lower_copies(cx: &mut Context, functions: &mut Vec<Function>) {
    for id in std::mem::take(&mut cx.copies) {
        let link = cx.classes[id].link.clone().expect("it is a copy");
        let text = cx.mixins[&link.mixin].clone();
        let before = cx.before();
        lower_class(cx, id, &text, functions);
        cx.blame_supers(id, before.errors, before.type_errors);
        // The mixin has already been checked by itself.
        cx.warnings.truncate(before.warnings);
        if cx.wrong_mixins.contains(&link.mixin) || cx.wrong_lets.contains(&link.host) {
            cx.errors.truncate(before.errors);
            cx.type_errors.truncate(before.type_errors);
        }
        for (errors, first) in [
            (&mut cx.errors, before.errors),
            (&mut cx.type_errors, before.type_errors),
        ] {
            let new = errors.split_off(first);
            for error in new {
                if !errors.contains(&error) {
                    errors.push(error);
                }
            }
        }
    }
}

impl Context {
    pub fn before(&self) -> Before {
        Before {
            errors: self.errors.len(),
            type_errors: self.type_errors.len(),
            warnings: self.warnings.len(),
        }
    }

    /// Drops the errors after `before` that have already been told.
    pub fn forget_repeated(&mut self, before: Before) {
        for (errors, first) in [
            (&mut self.errors, before.errors),
            (&mut self.type_errors, before.type_errors),
        ] {
            let new = errors.split_off(first);
            for error in new {
                if !errors.contains(&error) {
                    errors.push(error);
                }
            }
        }
    }

    pub fn has_errors_since(&self, before: Before) -> bool {
        self.errors.len() > before.errors || self.type_errors.len() > before.type_errors
    }

    /// Errors about a mixin in some type are shown at the `include`: the text of the mixin itself is
    /// right. The first one is enough.
    fn blame_include(&mut self, before: Before, link: &Link) {
        let is_wrong = self.wrong_mixins.contains(&link.mixin);
        let title = self.classes[link.mixin].title();
        for errors in [
            (&mut self.errors, before.errors),
            (&mut self.type_errors, before.type_errors),
        ] {
            let (errors, first) = errors;
            errors.truncate(errors.len().min(first + 1));
            if is_wrong {
                errors.truncate(first);
            }
            if let Some(error) = errors.get_mut(first) {
                error.span = link.place;
                error.message = format!("{title} cannot be included here: {}", error.message);
            }
        }
    }

    /// Finds the mixins of each type and puts their numbers in such an order that a mixin goes after
    /// the ones it includes.
    pub fn find_includes(
        &mut self,
        classes: &[&Class],
        first_new: usize,
        broken: &mut [bool],
    ) -> (Vec<Vec<Include>>, Vec<ClassId>) {
        let before = self.before();
        let mut all: Vec<Vec<Include>> = vec![Vec::new(); classes.len()];
        for id in first_new..classes.len() {
            for include in &classes[id].includes {
                let path = &include.mixin;
                let is_outside = self.outside_text.contains_key(&path.span.start);
                let outside = is_outside.then(|| self.top_at(path.span));
                match self.find_mixin(id, &path.path, outside) {
                    Ok(mixin) if let Some(message) = self.wrong_args(mixin, include) => {
                        broken[id] = true;
                        self.error(path.span, message);
                    }
                    Ok(mixin) => all[id].push(Include {
                        mixin,
                        place: path.span,
                        is_weak: false,
                    }),
                    Err(problem) => {
                        broken[id] = true;
                        if let Missing::Error(message) = problem {
                            self.error(path.span, message);
                        }
                    }
                }
            }
        }
        let is_mixin = |id: &ClassId| classes[*id].kind == ClassKind::Mixin;
        let mut order = Vec::new();
        let mut seen = vec![false; classes.len()];
        seen[..first_new].fill(true);
        let mut around = vec![false; classes.len()];
        for first in (first_new..classes.len()).filter(is_mixin) {
            // The mixin and the number of its `include` that we look at next.
            let mut path = vec![(first, 0)];
            while let Some((id, next)) = path.last_mut() {
                let id = *id;
                if seen[id] {
                    path.pop();
                    continue;
                }
                around[id] = true;
                let Some(include) = all[id].get(*next).copied() else {
                    seen[id] = true;
                    around[id] = false;
                    order.push(id);
                    path.pop();
                    continue;
                };
                *next += 1;
                if around[include.mixin] {
                    let name = &self.classes[include.mixin].name;
                    let message = format!("mixin `{name}` includes itself");
                    self.error(include.place, message);
                    broken[id] = true;
                } else {
                    path.push((include.mixin, 0));
                }
            }
        }
        let types = (first_new..classes.len()).filter(|id| !is_mixin(id));
        for id in order.iter().copied().chain(types) {
            broken[id] |= all[id].iter().any(|include| broken[include.mixin]);
        }
        // `test_setup` has a mixin for each tag, and they repeat the same `include`.
        self.forget_repeated(before);
        (all, order)
    }

    /// Mixins in the line of ancestors, the closest first.
    pub fn mixins_of(&self, class: Option<ClassId>) -> Vec<ClassId> {
        let next = |id: &ClassId| self.classes[*id].parent;
        let line = std::iter::successors(class, next);
        line.filter_map(|id| Some(self.classes[id].link.as_ref()?.mixin))
            .collect()
    }

    /// Whether the text of the class already sees names of `mixin`.
    pub fn has_mixin(&self, class: ClassId, mixin: ClassId) -> bool {
        self.mixins_of(Some(class)).contains(&mixin)
    }

    /// Puts copies of the mixins between the type and its parent. Returns the new parent.
    pub fn add_mixins<'a>(
        &mut self,
        id: ClassId,
        mut parent: Option<ClassId>,
        includes: &[Include],
        classes: &mut Vec<&'a Class>,
        texts: &'a HashMap<ClassId, Rc<Class>>,
        next_id: &mut FuncId,
    ) -> Option<ClassId> {
        let mut taken: HashSet<ClassId> = self.mixins_of(parent).into_iter().collect();
        let mut written = HashSet::new();
        let mut line = Vec::new();
        for Include {
            mixin,
            place,
            is_weak,
        } in includes
        {
            if !is_weak && !written.insert(*mixin) {
                let (mixin, class) = (self.classes[*mixin].title(), self.classes[id].title());
                self.error(*place, format!("{mixin} is already included in {class}"));
                continue;
            }
            let inside = self.mixins_of(Some(*mixin)).into_iter().rev();
            let new = inside.chain([*mixin]).filter(|one| taken.insert(*one));
            line.extend(new.map(|one| (one, *place, *is_weak)));
        }
        for (mixin, place, is_weak) in line {
            let text = &*texts[&mixin];
            let include = Include {
                mixin,
                place,
                is_weak,
            };
            parent = Some(self.add_link(id, parent, include, text, classes, next_id));
        }
        self.class_mut(id).include = includes.first().map(|include| include.place);
        parent
    }

    fn add_link<'a>(
        &mut self,
        host: ClassId,
        parent: Option<ClassId>,
        include: Include,
        text: &'a Class,
        classes: &mut Vec<&'a Class>,
        next_id: &mut FuncId,
    ) -> ClassId {
        let Include {
            mixin,
            place,
            is_weak,
        } = include;
        let id = self.classes.len();
        let (kind, kin) = (self.classes[host].kind, self.classes[host].kin);
        let info = self.classes[mixin].clone();
        let names = info.fields.iter().map(|field| field.name.clone());
        let names = names.chain(info.methods.iter().map(|method| method.name.clone()));
        let link = Rc::new(Link {
            mixin,
            host,
            place,
            names: names.collect(),
            is_weak,
        });
        let before = self.before();
        if kind == ClassKind::Struct {
            self.check_in_struct(text, host, place);
        }
        let own = if kind == ClassKind::Mixin {
            let mut own = info.own_text();
            if info.library == Some(Library::Enumerable) {
                own.methods
                    .iter_mut()
                    .for_each(|each| self.type_each(host, each));
            }
            own
        } else {
            self.own_parts(text, kind, mixin, next_id)
        };
        self.classes.own_mut().push(Rc::new(ClassInfo {
            id,
            kind,
            single: None,
            keyed: None,
            hidden: info.hidden,
            is_config: false,
            is_wrapper: false,
            code: own.code,
            is_dynamic: info.is_dynamic,
            package: info.package.clone(),
            name: info.name.clone(),
            scope: info.scope,
            marks: Vec::new(),
            parent,
            params: crate::Params::default(),
            kin,
            link: Some(link.clone()),
            include: None,
            library: None,
            extension: None,
            items: info.items.filter(|_| info.library.is_none()),
            broken: false,
            fields: own.fields,
            methods: own.methods,
            class_methods: Vec::new(),
            invariants: Vec::new(),
            overridden: HashSet::new(),
        }));
        classes.push(text);
        if kind != ClassKind::Mixin {
            self.fill_class(id, text);
            self.copies.push(id);
        }
        self.add_inherited(id, parent, classes);
        self.blame_include(before, &link);
        id
    }

    /// `place` is the `include`.
    fn check_in_struct(&mut self, text: &Class, host: ClassId, place: Span) {
        if self.classes[host].is_wrapper {
            if let Some(field) = text.fields.first() {
                let host = &self.classes[host].name;
                let message = format!(
                    "`{host}` has only one value, `{VALUE}`, and this mixin adds field `{}`",
                    field.name
                );
                self.error(place, message);
            }
            return;
        }
        for field in &text.fields {
            let name = &field.name;
            if field.lazy {
                let message = format!("a `struct` cannot have `lazy`, and here is `lazy {name}`");
                self.error(field.span, message);
            } else if name == "with" {
                self.error(
                    field.span,
                    "a struct already has `with`, and here is a field",
                );
            }
        }
        for method in &text.methods {
            if method.def.name == "with" {
                self.error(
                    method.span,
                    "a struct already has `with`, and here is a method",
                );
            }
        }
    }

    /// Whether the field with this name comes from two places that do not know about each other.
    /// Reports it.
    pub fn is_field_twice(&mut self, link: &Link, parent: &ClassInfo, name: &str) -> bool {
        let Some(known) = parent.field(name) else {
            return false;
        };
        let owner = parent.fields[known].owner;
        if self.has_mixin(link.mixin, owner) {
            return false;
        }
        let owner = self.classes[owner].title();
        let message = format!("it has field `{name}`, and {owner} already has such a field");
        self.error(link.place, message);
        true
    }

    /// Whether the type has everything its mixins ask for with `abstract def`.
    pub fn check_abstract(&mut self, id: ClassId, classes: &[&Class]) {
        // A mixin with methods does not fit it at all.
        if self.classes[id].is_config {
            return;
        }
        let next = |id: &ClassId| self.classes[*id].parent;
        let line = std::iter::successors(self.classes[id].parent, next);
        let links = line.map_while(|id| self.classes[id].link.clone().filter(|_| true));
        let links: Vec<Rc<Link>> = links.filter(|link| link.host == id).collect();
        // The first `include` goes first.
        for link in links.into_iter().rev() {
            // `check_new_mixins` tells that this is not supported yet.
            if self.classes[id].extension.is_some() && self.classes[link.mixin].library.is_some() {
                continue;
            }
            let text = classes[link.mixin];
            let mut missing = Vec::new();
            for need in text.methods.iter().filter(|method| method.is_abstract) {
                if !self.check_need(id, &link, need, classes) {
                    missing.push(self.needed(id, link.mixin, need));
                }
            }
            if missing.is_empty() {
                continue;
            }
            let (mixin, class) = (self.classes[link.mixin].title(), self.classes[id].title());
            let message = format!(
                "{class} has no {} that {mixin} needs: {}",
                if missing.len() == 1 {
                    "method"
                } else {
                    "methods"
                },
                missing.join(", ")
            );
            let mut simple = text.methods.iter().filter(|need| {
                let is_missing = missing.contains(&self.needed(id, link.mixin, need));
                need.is_abstract && is_missing && need.def.params.is_empty()
            });
            let message = match simple.next() {
                Some(need) if self.classes[id].hidden != Hidden::No => {
                    format!(
                        "{message}. For example, write `let {} = ...`",
                        need.def.name
                    )
                }
                _ => message,
            };
            self.error(link.place, message);
        }
    }

    /// The method that a type has to have.
    fn needed(&self, id: ClassId, mixin: ClassId, need: &Method) -> String {
        match self.classes[mixin].library {
            Some(Library::Comparable) => {
                let name = &self.classes[id].name;
                return format!("`def <=>(other : {name}) : Int`");
            }
            Some(Library::Enumerable) => return self.right_each(id),
            Some(Library::Json) | None => {}
        }
        format!("`{}`", show_signature(need))
    }

    /// `false` if there is no such method at all.
    fn check_need(&mut self, id: ClassId, link: &Link, need: &Method, classes: &[&Class]) -> bool {
        let name = need.def.name.as_str();
        let info = self.classes[id].clone();
        let mixin = &self.classes[link.mixin];
        let (title, need_scope) = (mixin.title(), mixin.scope);
        if mixin.library == Some(Library::Enumerable) {
            // See `check_enumerable`.
            return info.method(name).is_some();
        }
        if let Some(method) = info.method(name) {
            // An `extend` can add the mixin in another package, and its code calls the method.
            let package = self.package_at(link.place);
            let owner = method.signature.internal.as_ref();
            if let Some(owner) = owner.filter(|owner| **owner != package) {
                let class = self.classes[method.owner].title();
                self.error(link.place, crate::internal_method(name, &class, owner));
                return true;
            }
            let mut written = classes[method.from].methods.iter();
            let written = written.find(|one| !one.on_class && one.def.name == name);
            let written = written.expect("the method is written in this class");
            let before = self.before();
            let from = self.classes[method.from].title();
            if mixin.library == Some(Library::Comparable) {
                // The rules for operators have already checked it.
            } else if method.private {
                let message = format!("{title} needs `{name}`, it cannot be `private`");
                self.error(written.span, message);
            } else if self.is_narrowed(written.span, link.mixin) {
                let message = format!("{title} needs `{name}`, it cannot be `internal`");
                self.error(written.span, message);
            } else {
                let scope = self.method_scope(method.from, &written.def);
                self.check_signature(id, written, scope, need, need_scope, &title);
            }
            if method.from != id && self.has_errors_since(before) {
                self.errors.truncate(before.errors);
                self.type_errors.truncate(before.type_errors);
                let message = format!(
                    "`{name}` of {from} does not fit {title}, it needs `{}`",
                    show_signature(need)
                );
                self.error(link.place, message);
            }
            drop(info);
            return true;
        }
        let base = field_name(name);
        if let Some(field) = info.field(base) {
            let field = &info.fields[field];
            let is_setter = base != name;
            let fits = match field.access {
                Access::Private => false,
                Access::Read => !is_setter,
                Access::ReadWrite => true,
            };
            let params = usize::from(is_setter);
            if !fits || need.def.params.len() != params {
                return false;
            }
            if field.is_let {
                self.need_let(&info, link, need);
                return true;
            }
            let ty = match need.def.params.first() {
                Some(param) => param.ty.as_ref(),
                None => need.def.result.as_ref(),
            };
            let mut written = classes[field.owner].fields.iter();
            let written = written.find(|one| *one.name == *field.name);
            let written = written.expect("the field is written in this class");
            let scope = self.classes[field.owner].scope;
            let fits = ty.is_some_and(|ty| {
                if is_setter {
                    return self.same_types(scope, &written.ty, need_scope, ty);
                }
                let (need, own) = (
                    Written::new(need_scope, ty),
                    Written::new(scope, &written.ty),
                );
                self.check_narrower(id, need, own).is_ok()
            });
            if !fits {
                let before = self.before();
                let message = format!(
                    "field `{base}` is `{}`, but {title} needs `{}`",
                    show_type(&written.ty),
                    show_signature(need)
                );
                self.error(written.ty.span, message);
                if field.owner != id {
                    self.blame_include(before, link);
                }
            }
            return true;
        }
        matches!(name, "to_s" | "hash")
    }

    /// The `abstract def` that the code of a mixin calls when nothing above has such a method. The
    /// type has it for sure, but only an object tells which one.
    pub(super) fn only_abstract(&self, info: &ClassInfo, name: &str) -> Option<&MethodInfo> {
        let link = info.link.as_ref()?;
        if info.method(name).is_some() {
            return None;
        }
        let method = self.classes[link.mixin].method(name)?;
        method.is_abstract.then_some(method)
    }
}

impl ClassInfo {
    /// What is written in the text of this mixin itself.
    fn own_text(&self) -> OwnParts {
        let fields = self.fields.iter();
        let fields = fields
            .filter(|field| field.own && (!field.is_let || field.owner == self.id))
            .cloned();
        let methods = self.methods.iter().filter(|method| method.from == self.id);
        let methods = methods.map(|method| MethodInfo {
            signature: Rc::new((*method.signature).clone()),
            ..method.clone()
        });
        OwnParts {
            fields: fields.collect::<Vec<FieldInfo>>(),
            methods: methods.collect(),
            class_methods: Vec::new(),
            invariants: Vec::new(),
            code: 0,
        }
    }
}

impl Builder<'_> {
    /// Whether this is the code of a mixin.
    pub fn in_mixin(&self) -> bool {
        self.text_class()
            .is_some_and(|id| self.cx.classes[id].kind == ClassKind::Mixin)
    }

    /// The method as a mixin from an ordinary file knows it, if the type has code from a dynamic one.
    /// The result is checked by this signature, like the result of a dynamic subclass.
    pub(super) fn promised(&self, name: &str) -> Option<(ClassId, &MethodInfo)> {
        let link = self.cx.classes[self.class?].link.as_ref()?;
        if self.is_dynamic || !self.cx.has_dynamic_code(link.host) {
            return None;
        }
        let method = self.cx.classes[link.mixin].method(name)?;
        let is_known = !method.private && !method.signature.is_dynamic;
        is_known.then_some((link.mixin, method))
    }

    /// The advice for a name that a mixin does not have.
    pub fn no_abstract(&self, name: &str) -> Option<String> {
        (self.in_mixin() && !self.in_group()).then(|| {
            format!(
                ". If the types with this mixin have it, write `abstract def {name}` in the mixin"
            )
        })
    }
}
