//! Inheritance: the order of classes, parent fields and methods, checks of names and signatures,
//! `super`.

use std::collections::HashSet;
use std::rc::Rc;

use dzyga_syntax::ast::{
    Arg, BlockArg, Borrow, Class, ClassKind, Def, Expr, ExprKind, Field, Method, Param, Type,
    TypeKind,
};
use dzyga_syntax::{Span, plain_name};

use super::results::{Family, Written, or_narrower};
use super::{ClassInfo, FieldInfo, Hidden, MESSAGE, MethodInfo, Turn, is_operator, setter_name};
use crate::lower::generic::give_types;
use crate::lower::scopes::{Missing, ScopeId};
use crate::lower::{Builder, Context, Item, LocalKind, ParamInfo, Ty, super_params};
use crate::methods::{SUPER_LIBRARY, library_method};
use crate::{Access, BlockSource, ClassId, FieldId, FuncId, InstrKind, Library, VarId};

impl Context {
    /// Completes the class descriptions with what they get from their parents. We go without
    /// recursion: a chain of classes in a file may be of any length.
    pub fn inherit(&mut self, items: &[Item], next_id: &mut FuncId) {
        let classes = items.iter().filter_map(|item| match item {
            Item::Class(_, class) | Item::OwnClass(class) => Some(*class),
            Item::Group(_, group) => Some(&group.class),
            Item::Def(..)
            | Item::Enum(..)
            | Item::Const(..)
            | Item::Table(..)
            | Item::Supervisor(..)
            | Item::Test(..)
            | Item::Setup(_) => None,
        });
        let old = self.old_classes.clone();
        let first_new = old.len();
        let mut classes: Vec<&Class> = old.iter().map(Rc::as_ref).chain(classes).collect();
        for (id, class) in classes.iter().enumerate().skip(first_new) {
            if class.kind == ClassKind::Mixin {
                self.mixins.insert(id, Rc::new((*class).clone()));
            }
        }
        let texts = self.mixins.clone();
        let found = self.find_parents(&classes, first_new);
        let mut broken: Vec<bool> = found.iter().map(Result::is_err).collect();
        let mut parents: Vec<Option<ClassId>> =
            found.into_iter().map(|p| p.unwrap_or_default()).collect();
        self.find_targets(items, &mut broken);
        let (includes, mixins) = self.find_includes(&classes, first_new, &mut broken);

        // Classes in such an order that a parent goes before its subclass.
        let mut order = Vec::new();
        let mut ready = vec![false; classes.len()];
        ready[..first_new].fill(true);
        let mut around = vec![false; classes.len()];
        for first in 0..classes.len() {
            // From a subclass to its ancestors until we reach a ready one.
            let mut path: Vec<ClassId> = Vec::new();
            let mut next = Some(first);
            while let Some(id) = next.filter(|id| !ready[*id]) {
                if around[id] {
                    let last = *path.last().expect("this class has already been met");
                    self.circle(classes[last], id);
                    parents[last] = None;
                    broken[last] = true;
                    break;
                }
                around[id] = true;
                path.push(id);
                next = parents[id];
            }
            for id in path.into_iter().rev() {
                ready[id] = true;
                broken[id] |= parents[id].is_some_and(|parent| broken[parent]);
                order.push(id);
            }
        }
        // Types in signatures are looked up in ancestors of other classes too, so all parents go
        // first.
        for id in first_new..classes.len() {
            let class = self.class_mut(id);
            class.broken = broken[id];
            class.parent = parents[id].filter(|_| !broken[id]);
        }
        for id in order.iter().filter(|id| !broken[**id]) {
            self.find_kin(*id, classes[*id]);
            self.find_items(*id, classes[*id], &includes[*id]);
        }
        let family = (0..classes.len()).map(|id| self.classes[id].parent);
        self.family = Family::new(family.collect(), includes.clone(), first_new);
        self.fill_hints(items);
        // Mixins go before the types that have them.
        let is_type = |id: &ClassId| classes[*id].kind != ClassKind::Mixin;
        let types: Vec<ClassId> = order.into_iter().filter(is_type).collect();
        for id in mixins.into_iter().chain(types).filter(|id| !broken[*id]) {
            let parent = parents[id];
            let before = self.before();
            let includes = self.with_setup(id, &includes);
            let is_wrong = parent.is_some_and(|parent| self.classes[parent].broken)
                || includes.iter().any(|one| self.classes[one.mixin].broken)
                || !self.fit_tests(id, &includes);
            if is_wrong {
                let class = self.class_mut(id);
                class.broken = true;
                class.parent = None;
                continue;
            }
            let parent = self.add_mixins(id, parent, &includes, &mut classes, &texts, next_id);
            self.add_inherited(id, parent, &classes);
            self.check_enumerable(id, &classes);
            if classes[id].kind != ClassKind::Mixin {
                self.check_abstract(id, &classes);
            } else if self.has_errors_since(before) {
                self.wrong_mixins.insert(id);
            }
        }
        self.family = Family::default();
        self.check_json(&classes, first_new);
        self.check_setting_mixins(first_new);
        self.check_extensions(items);
        if self.in_console {
            let new = classes[first_new..].iter();
            self.old_classes
                .extend(new.map(|class| Rc::new(without_bodies(class))));
        }
    }

    fn circle(&mut self, class: &Class, ancestor: ClassId) {
        let span = class.parent.as_ref().expect("there is a parent here").span;
        let name = &self.classes[ancestor].name;
        let word = match class.kind {
            ClassKind::Error => "error",
            _ => "class",
        };
        let message = format!("{word} `{name}` inherits from itself");
        self.error(span, message);
    }

    /// Finds the parent of each class. `Err` if the parent is wrong: the error is already recorded.
    /// For `Admin::Item` the parent of `Admin` may be needed first. For classes before `first_new`
    /// it is already known.
    fn find_parents(
        &mut self,
        classes: &[&Class],
        first_new: usize,
    ) -> Vec<Result<Option<ClassId>, ()>> {
        #[derive(Clone, Copy)]
        enum State {
            New,
            Searching,
            Done(Result<Option<ClassId>, ()>),
        }
        // The group around a group is known too.
        let known = self.classes.iter().enumerate().map(|(id, class)| {
            if id < first_new || class.hidden != Hidden::No {
                State::Done(Ok(class.parent))
            } else {
                State::New
            }
        });
        let mut states: Vec<State> = known.collect();
        for first in 0..classes.len() {
            if !matches!(states[first], State::New) {
                continue;
            }
            states[first] = State::Searching;
            let mut path = vec![first];
            while let Some(id) = path.last().copied() {
                let known = |class: ClassId| match states[class] {
                    State::Done(Ok(parent)) => Ok(parent),
                    State::Done(Err(())) => Err(Missing::Told),
                    State::New | State::Searching => Err(Missing::Parent(class)),
                };
                // `error Timeout < Error` is the same as without a parent.
                let is_error = classes[id].kind == ClassKind::Error;
                let parent = classes[id].parent.as_ref();
                let parent = parent.filter(|parent| !is_error || parent.path != ["Error"]);
                let found = parent.map(|parent| self.find_parent(id, &parent.path, &known));
                let result = match found.transpose() {
                    Ok(parent) => Ok(parent),
                    Err(Missing::Parent(other)) if matches!(states[other], State::New) => {
                        states[other] = State::Searching;
                        path.push(other);
                        continue;
                    }
                    Err(Missing::Parent(other)) => {
                        self.circle(classes[id], other);
                        Err(())
                    }
                    Err(Missing::Error(message)) => {
                        let span = parent.expect("this is what was looked up").span;
                        self.error(span, message);
                        Err(())
                    }
                    Err(Missing::Told) => Err(()),
                };
                states[id] = State::Done(result);
                path.pop();
            }
        }
        let results = states.into_iter().map(|state| match state {
            State::Done(result) => result,
            State::New | State::Searching => unreachable!("all classes have been visited"),
        });
        results.collect()
    }

    pub fn class_mut(&mut self, id: ClassId) -> &mut ClassInfo {
        Rc::get_mut(&mut self.classes.own_mut()[id]).expect("nobody has the class descriptions yet")
    }

    /// Checks the fields and methods of a class and builds its description. The parent description
    /// is ready.
    pub fn add_inherited(&mut self, id: ClassId, parent_id: Option<ClassId>, classes: &[&Class]) {
        let class = classes[id];
        let kin = self.classes[id].kin;
        let link = self.classes[id].link.clone();
        let host = link.as_ref().map_or(id, |link| link.host);
        self.class_mut(id).parent = parent_id;
        let parent = self.above(id).map(|parent| self.classes[parent].clone());
        let own = self.class_mut(id);
        let own_fields = std::mem::take(&mut own.fields);
        let own_methods = std::mem::take(&mut own.methods);
        let own_class_methods = std::mem::take(&mut own.class_methods);
        let own_invariants = std::mem::take(&mut own.invariants);
        let mut info = ClassInfo {
            id,
            kind: own.kind,
            single: own.single,
            keyed: own.keyed,
            hidden: own.hidden,
            is_config: own.is_config,
            code: own.code,
            is_dynamic: own.is_dynamic,
            package: own.package.clone(),
            name: own.name.clone(),
            scope: own.scope,
            marks: own.marks.clone(),
            parent: parent_id,
            params: own.params.clone(),
            kin,
            link: link.clone(),
            include: own.include,
            library: own.library,
            extension: own.extension.clone(),
            items: own.items,
            broken: false,
            fields: Vec::new(),
            methods: Vec::new(),
            class_methods: Vec::new(),
            invariants: Vec::new(),
            overridden: HashSet::new(),
        };
        if let Some(parent) = &parent {
            self.join_items(&mut info, parent);
            let fields = parent.fields.iter().cloned();
            info.fields = fields.map(|f| FieldInfo { own: false, ..f }).collect();
            info.methods = parent.methods.clone();
            info.class_methods = parent.class_methods.clone();
            info.invariants.clone_from(&parent.invariants);
        }
        info.invariants.extend(own_invariants);

        let mut last = info.fields.pop_if(|field| field.turn.stands_last());
        // A `message` that is not in the text of the `error` will have no pair.
        let mut written = class.fields.iter();
        for field in own_fields {
            if field.is_let {
                self.join_let(&mut info, field, link.as_deref(), class);
                continue;
            }
            if let (Some(link), Some(parent)) = (&link, &parent)
                && self.is_field_twice(link, parent, &field.name)
            {
                continue;
            }
            let written = match &link {
                None => written.next(),
                // The copy may have only a part of the text.
                Some(_) => class.fields.iter().find(|one| *one.name == *field.name),
            };
            if let (Some(parent), Some(written)) = (&parent, written) {
                self.check_field_name(host, parent, info.scope, written, classes);
            }
            if let Some(known) = &mut last
                && known.name == field.name
            {
                known.repeat(field, Turn::Last);
                continue;
            }
            match info.field(&field.name) {
                Some(known) if info.kind == ClassKind::Error => {
                    let is_message = &*field.name == MESSAGE;
                    let turn = if is_message {
                        Turn::Late
                    } else {
                        info.fields[known].turn
                    };
                    info.fields[known].repeat(field, turn);
                }
                Some(known) if info.fields[known].access != Access::Private => {
                    let known = &mut info.fields[known];
                    known.default = field.default.or(known.default);
                    known.own = true;
                }
                Some(known) => info.fields[known] = field,
                None => info.fields.push(field),
            }
        }

        info.fields.extend(last);
        self.check_message(&info, class);

        let names: Vec<Rc<str>> = own_methods.iter().map(|m| m.name.clone()).collect();
        let (on_class, on_object): (Vec<&Method>, Vec<&Method>) =
            class.methods.iter().partition(|method| method.on_class);
        let mut on_object = on_object.into_iter();
        for method in own_methods {
            let written = match &link {
                None => on_object.next(),
                Some(_) => {
                    let mut methods = on_object.clone();
                    methods.find(|one| *one.def.name == *method.name)
                }
            };
            let written = written.expect("the method is written in this class");
            let errors = self.errors.len();
            // The mixin itself has already been checked.
            if link.is_none() {
                self.check_method(class, &info, written);
            }
            let known = info.methods.iter().position(|m| m.name == method.name);
            // Two methods with the same name have already been reported.
            if known.is_some_and(|known| info.methods[known].from == id) {
                continue;
            }
            if let Some(parent) = &parent
                && self.errors.len() == errors
            {
                self.check_override(host, parent, info.scope, written, classes);
            }
            // `abstract def` does not hide what is already there.
            let has_field = || parent.as_ref()?.field(field_name(&method.name));
            let is_ready = known.is_some_and(|known| !info.methods[known].is_abstract);
            if method.is_abstract && (is_ready || known.is_none() && has_field().is_some()) {
                continue;
            }
            if is_ready && link.as_ref().is_some_and(|link| link.is_weak) {
                continue;
            }
            add_method(&mut info.methods, known, method);
        }
        if link.is_none() {
            self.check_equality(class);
            self.check_single(class, &info);
            self.check_key(class, &info);
        }
        for (method, written) in own_class_methods.into_iter().zip(on_class) {
            let errors = self.errors.len();
            self.check_method(class, &info, written);
            let mut methods = info.class_methods.iter();
            let known = methods.position(|m| m.name == method.name);
            if known.is_some_and(|known| info.class_methods[known].from == id) {
                continue;
            }
            // It is only called by the name of the class, so it never stands for the `new` above.
            if &*method.name == "new" {
                add_new(&mut info.class_methods, known, method);
                continue;
            }
            if let Some(known) = known
                && self.errors.len() == errors
            {
                let known = &info.class_methods[known];
                self.check_class_override(host, known, info.scope, written, classes);
            }
            add_method(&mut info.class_methods, known, method);
        }
        if let Some(parent) = &parent {
            self.check_added_fields(&info, parent);
        }
        *self.class_mut(id) = info;
        drop(parent);
        for name in names {
            self.mark_overridden(parent_id, &name, host);
        }
    }

    /// A repeated `message` gets its value after all other fields, so they cannot read it.
    fn check_message(&mut self, info: &ClassInfo, class: &Class) {
        let mut written = class.fields.iter();
        let (Some(message), Some(written)) = (
            info.repeated_message(),
            written.find(|field| field.name == MESSAGE),
        ) else {
            return;
        };
        let mut others = info.fields.iter();
        if let Some(other) = others.find(|field| field.reads_message && field.name != message.name)
        {
            let text = format!(
                "`message` of an error with a parent gets its value last, but field `{}` reads it",
                other.name
            );
            self.error(written.span, text);
        }
    }

    /// Where fields and methods of the class come from: its last mixin or the parent with its types.
    pub fn above(&self, id: ClassId) -> Option<ClassId> {
        let class = &self.classes[id];
        let mixin = class.parent.filter(|id| self.classes[*id].link.is_some());
        mixin.or(class.kin).or(class.parent)
    }

    /// Marks in all ancestors that a subclass has this method, getter or setter too. In the console
    /// it is only needed for mixins of the type `host`: calls in classes are chosen at run time
    /// anyway, see `is_overridden`.
    fn mark_overridden(&mut self, mut ancestor: Option<ClassId>, name: &Rc<str>, host: ClassId) {
        while let Some(id) = ancestor {
            let link = self.classes[id].link.as_ref();
            if self.in_console && link.is_none_or(|link| link.host != host) {
                return;
            }
            let info = self.class_mut(id);
            // If the name is not here, it is not above either. And if marked, it is marked above
            // too.
            let known = info.method(name).is_some() || info.field(field_name(name)).is_some();
            if !known || !info.overridden.insert(name.clone()) {
                return;
            }
            ancestor = info.parent;
        }
    }

    // Names the parent already has

    /// Here and below `scope` is the body of the class being checked, and `host` is the type that
    /// gets its fields and methods: for a copy of a mixin it is another one.
    fn check_field_name(
        &mut self,
        host: ClassId,
        parent: &ClassInfo,
        scope: ScopeId,
        field: &Field,
        classes: &[&Class],
    ) {
        let name = &field.name;
        if let Some(id) = parent.field(name) {
            let known = &parent.fields[id];
            let owner = self.classes[known.owner].title();
            if known.access == Access::Private {
                let message = format!(
                    "`{name}` is a `private` field of {owner}, choose another name for the field"
                );
                self.error(field.span, message);
                return;
            }
            let mut fields = classes[known.owner].fields.iter();
            let first = fields.find(|field| field.name == *name);
            let Some(first) = first else {
                // Nobody has written `message`, its value is the name of the error.
                if field.default.is_none() {
                    let message = format!(
                        "{owner} already has field `{name}`. Repeat it only to give another value: \
                         `{name} : String = ...`"
                    );
                    self.error(field.span, message);
                }
                return;
            };
            let mark = |field: &Field| field.mark.map(|(mark, _)| mark);
            let ty = show_type(&first.ty);
            let own = self.scopes[scope].class;
            let ty_is = self.explain_params(own, known.owner);
            let types = self.types(self.classes[known.owner].scope, scope);
            let same_marks = mark(first) == mark(field) && first.lazy == field.lazy;
            let is_same = types.same(&first.ty, &field.ty);
            let above = Written::new(self.classes[known.owner].scope, &first.ty);
            let written = Written::new(scope, &field.ty);
            if same_marks
                && !is_same
                && let Some(message) = self.narrowed_field(host, name, above, written, known.owner)
            {
                self.error(field.span, message);
            } else if !same_marks || !is_same {
                let word = match known.access {
                    Access::ReadWrite => "writable ",
                    _ if known.lazy => "lazy ",
                    _ => "",
                };
                let message = format!(
                    "{owner} already has field `{name}`, the type and the modifier must be the \
                     same: `{word}{name} : {ty}`{ty_is}"
                );
                self.error(field.span, message);
            } else if field.default.is_none() && field.env.is_none() {
                let message = format!(
                    "{owner} already has field `{name}`. Repeat it only to give another \
                     value: `{name} : {ty} = ...`"
                );
                self.error(field.span, message);
            }
            return;
        }
        let setter = setter_name(name);
        let method = parent.method(name).or_else(|| parent.method(&setter));
        if let Some(method) = method.filter(|method| !method.is_abstract) {
            let owner = self.classes[method.owner].title();
            let private = if method.private { "`private` " } else { "" };
            let message = format!(
                "`{}` is a {private}method of {owner}, choose another name for the field",
                method.name
            );
            self.error(field.span, message);
        }
    }

    fn check_override(
        &mut self,
        host: ClassId,
        parent: &ClassInfo,
        scope: ScopeId,
        method: &Method,
        classes: &[&Class],
    ) {
        let name = &method.def.name;
        let base = field_name(name);
        // A public method is overridden even if the field behind the getter or setter is `private`.
        if let Some(known) = parent.method(name).filter(|known| !known.private) {
            self.check_open(host, known, scope, method, classes);
            return;
        }
        let field = parent.field(base).map(|id| &parent.fields[id]);
        if let Some(field) = field
            && field.access != Access::Private
            && self.is_narrowed(method.span, field.owner)
        {
            let owner = self.classes[field.owner].title();
            let what = if name == base { "getter" } else { "setter" };
            let message =
                format!("`{base}` is a public field of {owner}, its {what} cannot be `internal`");
            self.error(method.span, message);
            return;
        }
        if let Some(field) = field {
            let owner = self.classes[field.owner].title();
            if field.is_let {
                let message =
                    format!("`{base}` is a `let` of {owner}, choose another name for the method");
                self.error(method.span, message);
                return;
            }
            if field.access == Access::Private {
                let message = format!(
                    "`{base}` is a `private` field of {owner}, choose another name for the method"
                );
                self.error(method.span, message);
                return;
            }
            let mut written = classes[field.owner].fields.iter();
            let written = written.find(|written| written.name == base);
            if let Some(written) = written.map(|written| &written.ty) {
                let known = Written::new(self.classes[field.owner].scope, written);
                self.check_accessor(host, method, scope, base, known, &owner);
            }
        }
        // A getter and a setter without a field take its name too.
        let pair = (field.is_none() && !is_operator(name)).then(|| setter_name(base));
        let mut taken = [Some(name.as_str()), Some(base), pair.as_deref()]
            .into_iter()
            .flatten()
            .filter_map(|name| parent.method(name));
        if let Some(known) = taken.find(|known| known.private) {
            let owner = self.classes[known.owner].title();
            let message = format!(
                "`{}` is a `private` method of {owner}, choose another name for the method",
                known.name
            );
            self.error(method.span, message);
            return;
        }
        // Otherwise parent code with `self.name = ...` would fail on an object of the subclass.
        if let Some(field) = field.filter(|_| method.private.is_some()) {
            let owner = self.classes[field.owner].title();
            let what = if name == base { "getter" } else { "setter" };
            let message =
                format!("`{base}` is a public field of {owner}, its {what} cannot be `private`");
            self.error(method.span, message);
        }
    }

    /// A setter for a field of an ancestor has the same type as the field, and a getter can have a
    /// more precise one: code with `animal.age` does not know about the subclass. `known` is the
    /// type of the field.
    fn check_accessor(
        &mut self,
        host: ClassId,
        method: &Method,
        scope: ScopeId,
        field: &str,
        known: Written,
        owner: &str,
    ) {
        let def = &method.def;
        let (what, ty) = if def.name == field {
            ("getter", def.result.as_ref())
        } else {
            let param = def.params.first();
            ("setter", param.and_then(|param| param.ty.as_ref()))
        };
        if let Some((span, error)) = self.extra_error((scope, &def.raises), (known.scope, &[]))
            && what == "getter"
        {
            let message = format!(
                "the getter cannot raise {error}: field `{field}` of {owner} raises nothing"
            );
            self.type_error(span, message);
        }
        let is_getter = what == "getter";
        let fits = ty.map_or(Err(String::new()), |ty| {
            if is_getter {
                self.check_narrower(host, known, Written::new(scope, ty))
            } else if self.same_types(scope, ty, known.scope, known.ty) {
                Ok(())
            } else {
                Err(String::new())
            }
        });
        let Err(reason) = fits else {
            return;
        };
        let must = if is_getter {
            "the same or a more precise type"
        } else {
            "the same type"
        };
        let need = show_type(known.ty);
        let got = ty.map_or("no type".into(), |ty| format!("`{}`", show_type(ty)));
        let from = self.scopes[known.scope].class;
        let ty_is = from.map(|from| self.explain_params(Some(host), from));
        let ty_is = ty_is.unwrap_or_default();
        let message = format!(
            "field `{field}` of {owner} is `{need}`, its {what} must have {must}, but here is \
             {got}{ty_is}{reason}"
        );
        self.type_error(method.span, message);
    }

    /// `known` is `def self.` of an ancestor with the same name.
    fn check_class_override(
        &mut self,
        host: ClassId,
        known: &MethodInfo,
        scope: ScopeId,
        method: &Method,
        classes: &[&Class],
    ) {
        if known.private {
            let owner = self.classes[known.owner].title();
            let message = format!(
                "`{}` is a `private` method of {owner}, choose another name for the method",
                known.name
            );
            self.error(method.span, message);
            return;
        }
        self.check_open(host, known, scope, method, classes);
    }

    /// Checks a method against a public method of an ancestor.
    fn check_open(
        &mut self,
        host: ClassId,
        known: &MethodInfo,
        scope: ScopeId,
        method: &Method,
        classes: &[&Class],
    ) {
        let name = &method.def.name;
        let from = &self.classes[known.from];
        if from.library == Some(Library::Enumerable) {
            // See `check_enumerable`.
            return;
        }
        let (owner, from_scope) = (from.title(), from.scope);
        let package = self.package_at(method.span);
        if known
            .signature
            .internal
            .as_ref()
            .is_some_and(|owner| *owner != package)
        {
            let message = format!(
                "`{name}` is an `internal` method of {owner}, choose another name for the method"
            );
            self.error(method.span, message);
            return;
        }
        if known.signature.internal.is_none() && self.is_narrowed(method.span, known.owner) {
            let message =
                format!("`{name}` is a public method of {owner}, `internal` is extra here");
            self.error(method.span, message);
            return;
        }
        if method.private.is_some() {
            let message =
                format!("`{name}` is a public method of {owner}, `private` is extra here");
            self.error(method.span, message);
            return;
        }
        let mut methods = classes[known.from].methods.iter();
        let known = methods.find(|m| m.def.name == *name && m.on_class == method.on_class);
        let known = known.expect("the method is written in this class");
        self.check_signature(host, method, scope, known, from_scope, &owner);
    }

    /// Compares types from these two bodies.
    fn types(&self, left: ScopeId, right: ScopeId) -> Types<'_> {
        Types {
            cx: self,
            left,
            right,
        }
    }

    /// Whether these are the same types if each one is written in its own body.
    pub fn same_types(&self, left: ScopeId, a: &Type, right: ScopeId, b: &Type) -> bool {
        self.types(left, right).same(a, b)
    }

    /// Checks a method against the parent method. `raises` and the default values themselves are
    /// ignored.
    pub fn check_signature(
        &mut self,
        host: ClassId,
        method: &Method,
        scope: ScopeId,
        known: &Method,
        known_scope: ScopeId,
        owner: &str,
    ) {
        let def = &method.def;
        let name = &def.name;
        let shape = |def: &Def| -> Vec<(String, bool, bool, bool)> {
            let params = def.params.iter();
            let params = params.map(|p| (p.name.clone(), p.block, p.rest, p.default.is_some()));
            params.collect()
        };
        let from = self.scopes[known_scope].class;
        let ty_is = from.map(|from| self.explain_params(Some(host), from));
        let ty_is = ty_is.unwrap_or_default();
        let place = format!("in {owner}: `{}`{ty_is}", show_signature(known));
        let need = format!("the same as {place}");
        let known = &known.def;
        if shape(def) != shape(known) {
            let message = format!("parameters of `{name}` must be {need}");
            self.error(method.span, message);
            return;
        }
        let same = |cx: &Self, a: &Option<Type>, b: &Option<Type>| match (a, b) {
            (Some(a), Some(b)) => cx.types(scope, known_scope).same(a, b),
            (None, None) => true,
            _ => false,
        };
        for (param, known) in def.params.iter().zip(&known.params) {
            if param.borrow != known.borrow || !same(self, &param.ty, &known.ty) {
                let span = param.ty.as_ref().map_or(param.span, |ty| ty.span);
                let message = format!("the type of parameter `{}` must be {need}", param.name);
                self.error(span, message);
            }
        }
        let above = Written::result(known_scope, known);
        let own = Written::result(scope, def);
        let wrong = match (above, own) {
            // The method of the type will have to fit each `abstract def`, see `check_abstract`.
            _ if method.is_abstract => None,
            (None, None) => None,
            // Such a method always gives `nil`.
            (None, Some(_)) => Some(need),
            (Some(above), None) => Some(format!("{}, as {place}", or_narrower(above.ty))),
            (Some(above), Some(own)) => {
                let reason = self.check_narrower(host, above, own).err();
                reason.map(|reason| format!("{}, as {place}{reason}", or_narrower(above.ty)))
            }
        };
        if let Some(wrong) = wrong {
            let span = def.result.as_ref().map_or(method.span, |ty| ty.span);
            self.error(span, format!("the result type of `{name}` must be {wrong}"));
        }
        let extra = self.extra_error((scope, &def.raises), (known_scope, &known.raises));
        if let Some((span, error)) = extra {
            let message = format!(
                "`{name}` cannot raise {error}: it is not in `raises` of `{name}` in {owner}"
            );
            self.type_error(span, message);
        }
    }
}

/// An own `new` has nothing in common with the one in an ancestor.
fn add_new(methods: &mut Vec<MethodInfo>, known: Option<usize>, method: MethodInfo) {
    match known {
        Some(known) => methods[known] = method,
        None => methods.push(method),
    }
}

/// `known` is the number of the ancestor method with the same name.
fn add_method(methods: &mut Vec<MethodInfo>, known: Option<usize>, method: MethodInfo) {
    match known {
        Some(known) if !methods[known].private => {
            let owner = methods[known].owner;
            methods[known] = MethodInfo { owner, ..method };
        }
        Some(known) => methods[known] = method,
        None => methods.push(method),
    }
}

/// The name of the field for a getter and a setter.
pub fn field_name(method: &str) -> &str {
    if is_operator(method) {
        return method;
    }
    method.strip_suffix('=').unwrap_or(method)
}

// Types: whether they are the same and how to show them

/// The bodies two types are written in: the same text may mean different things in them.
struct Types<'a> {
    cx: &'a Context,
    left: ScopeId,
    right: ScopeId,
}

impl Types<'_> {
    fn all_same(&self, a: &[Type], b: &[Type]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| self.same(a, b))
    }

    /// Names that are found are compared as types, the others as text.
    fn same_name(&self, a: &[String], b: &[String]) -> bool {
        let left = self.cx.find_type(self.left, a);
        match (left, self.cx.find_type(self.right, b)) {
            (Some(a), Some(b)) => a == b,
            _ => a == b,
        }
    }

    /// `T` of an ancestor is what this class gives instead of it.
    fn same_param(&self, a: &Type, b: &Type) -> Option<bool> {
        let is_param = |scope, ty: &Type| {
            matches!(&ty.kind, TypeKind::Named { path, args }
                if self.cx.is_class_param(scope, path, args))
        };
        if !is_param(self.left, a) && !is_param(self.right, b) {
            return None;
        }
        let class = |scope: ScopeId| self.cx.scopes[scope].class;
        let left = self.cx.seen_type(self.left, a, class(self.right));
        let right = self.cx.seen_type(self.right, b, class(self.left));
        Some(left == right)
    }

    fn same(&self, a: &Type, b: &Type) -> bool {
        if let Some(same) = self.same_param(a, b) {
            return same;
        }
        match (&a.kind, &b.kind) {
            (TypeKind::Nil, TypeKind::Nil) => true,
            (
                TypeKind::Named { path, args },
                TypeKind::Named {
                    path: other,
                    args: others,
                },
            ) => self.same_name(path, other) && self.all_same(args, others),
            (TypeKind::Optional(a), TypeKind::Optional(b)) => self.same(a, b),
            (TypeKind::Tuple(a), TypeKind::Tuple(b)) => self.all_same(a, b),
            (
                TypeKind::Function {
                    params,
                    result,
                    raises,
                },
                TypeKind::Function {
                    params: other_params,
                    result: other_result,
                    raises: other_raises,
                },
            ) => {
                self.all_same(params, other_params)
                    && self.same(result, other_result)
                    && self.all_same(raises, other_raises)
            }
            _ => false,
        }
    }
}

fn show_types(types: &[Type]) -> String {
    let types: Vec<String> = types.iter().map(show_type).collect();
    types.join(", ")
}

pub fn show_type(ty: &Type) -> String {
    match &ty.kind {
        TypeKind::Nil => "nil".into(),
        TypeKind::Named { path, args } if args.is_empty() => path.join("::"),
        TypeKind::Named { path, args } => format!("{}({})", path.join("::"), show_types(args)),
        TypeKind::Optional(inner) => match inner.kind {
            TypeKind::Function { .. } => format!("({})?", show_type(inner)),
            _ => format!("{}?", show_type(inner)),
        },
        TypeKind::Tuple(items) => format!("({})", show_types(items)),
        TypeKind::Function {
            params,
            result,
            raises,
        } => {
            let params = match params.as_slice() {
                [param] if !matches!(param.kind, TypeKind::Function { .. }) => show_type(param),
                _ => format!("({})", show_types(params)),
            };
            let raises = match raises.as_slice() {
                [] => String::new(),
                raises => format!(" raises {}", show_types(raises)),
            };
            format!("{params} -> {}{raises}", show_type(result))
        }
    }
}

/// The first line of a `def`. An ellipsis instead of default values: they may differ.
pub fn show_signature(method: &Method) -> String {
    let def = &method.def;
    let params = def.params.iter().map(|param| {
        let mark = match param {
            Param { block: true, .. } => "&",
            Param { rest: true, .. } => "*",
            _ => "",
        };
        let ty = param.ty.as_ref();
        let borrow = match param.borrow {
            None => "",
            Some(Borrow::Read) => "borrow ",
            Some(Borrow::Mut) => "borrow mut ",
        };
        let ty = ty.map_or(String::new(), |ty| format!(" : {borrow}{}", show_type(ty)));
        let default = if param.default.is_some() {
            " = ..."
        } else {
            ""
        };
        format!("{mark}{}{ty}{default}", param.name)
    });
    let params = params.collect::<Vec<_>>().join(", ");
    let params = if params.is_empty() {
        params
    } else {
        format!("({params})")
    };
    let result = match &def.result {
        None => String::new(),
        Some(ty) if matches!(ty.kind, TypeKind::Function { .. }) => {
            format!(" : ({})", show_type(ty))
        }
        Some(ty) => format!(" : {}", show_type(ty)),
    };
    let on_class = if method.on_class { "self." } else { "" };
    format!("def {on_class}{}{params}{result}", def.name)
}

/// What `super` calls if the ancestors have no method of their own.
enum Usual {
    Text,
    Hash,
    Same,
    Read(FieldId),
    Write(FieldId),
}

impl Builder<'_> {
    /// Gives the method parameters the names from `super_params`. Called while there are no other
    /// variables.
    pub fn keep_params(&mut self) {
        let Some(def) = self.def else {
            return;
        };
        let has_parent = self
            .class
            .is_some_and(|class| self.cx.classes[class].parent.is_some() || self.in_mixin());
        if !has_parent && self.cx.original_of(def).is_none() {
            return;
        }
        for (i, name) in super_params(def).into_iter().enumerate() {
            // `self` may stand before the parameters.
            let first = usize::from(self.object);
            let kind = self.f.locals[first + i].kind.clone();
            self.f.locals.push(crate::lower::Local { name, kind });
        }
    }

    /// `super` and `super(...)`. The parent is known in advance, so it is a direct call.
    pub fn super_call(
        &mut self,
        args: Option<&[Arg]>,
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let problem = match (self.class, self.def) {
            _ if self.in_group() => "`super` is only allowed in methods of a class".into(),
            _ if self.default_of.is_some() => {
                "`super` is not allowed in the value of a field".into()
            }
            (Some(_), Some(_)) if self.in_param => {
                "`super` is not allowed in the default value of a parameter".into()
            }
            (Some(_), None) if self.object => {
                "`super` is not allowed in a `lazy` expression".into()
            }
            (Some(_), None) => "`super` is not allowed in the value of a constant".into(),
            (Some(class), Some(_)) if self.in_own_new() => {
                return self.super_new(class, args, block, span);
            }
            (Some(class), Some(def)) => {
                let parent = self.cx.above(class);
                if parent.is_some() || self.in_mixin() {
                    return self.call_parent(class, parent, def, args, block, span);
                }
                format!(
                    "{} has no parent, there is nothing for `super` to call",
                    self.cx.classes[class].title()
                )
            }
            (None, _) => "`super` is only allowed in methods of a class".into(),
        };
        self.wrong_super(problem, args, block, span)
    }

    fn wrong_super(
        &mut self,
        message: String,
        args: Option<&[Arg]>,
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        self.cx.error(span, message);
        self.check_rest("super", args.unwrap_or_default(), block);
        self.emit(InstrKind::Nil, span)
    }

    fn call_parent(
        &mut self,
        class: ClassId,
        parent: Option<ClassId>,
        def: &Def,
        args: Option<&[Arg]>,
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let name = plain_name(&def.name);
        let class = self.cx.classes[class].clone();
        let parent = parent.map(|parent| self.cx.classes[parent].clone());
        let method = if self.object {
            let method = parent.as_ref().and_then(|parent| parent.method(name));
            method.filter(|method| !method.is_abstract)
        } else {
            parent.as_ref().and_then(|parent| parent.class_method(name))
        };
        // A getter in a mixin can read the field of the same mixin.
        let from = parent
            .as_ref()
            .filter(|_| !self.in_mixin())
            .unwrap_or(&class);
        let field = from.visible_field(field_name(name));
        let is_usual = field.is_some() || ["to_s", "==", "hash"].contains(&name);
        // What the mixin gets here depends on the type, but the signature is always the same.
        let is_alone = class.kind == ClassKind::Mixin && !is_usual;
        let method = method.or_else(|| class.method(name).filter(|_| is_alone));
        if let Some(method) = method {
            let signature = &self.seen(&method.name, &method.signature);
            if signature.forall.is_empty() {
                let above = self.super_method(method);
                self.note_super(def, &class, signature.gives, &above);
            }
            let object = self.object.then(|| self.object(span));
            if let Some(args) = args {
                self.f.call_place = Ty::Unknown;
                return self.call_function(name, signature, object, args, block, span);
            }
            let mut values: Vec<VarId> = object.into_iter().collect();
            let mut block = None;
            // The block is the last parameter.
            for (i, (param, local)) in def.params.iter().zip(super_params(def)).enumerate() {
                if param.block {
                    block = self.super_block(&local, span);
                } else {
                    let is_lent = signature.params.get(i).is_some_and(ParamInfo::is_lent);
                    let value = self.super_param(&local, is_lent, span);
                    // The parent gets the elements, not the array itself, so it has its own array.
                    values.push(if param.rest {
                        self.emit(InstrKind::Splat(value), span)
                    } else {
                        value
                    });
                }
            }
            let passed = values.clone();
            let call = InstrKind::Call {
                func: signature.id,
                args: values,
                block,
            };
            let own = usize::from(self.object);
            let found = self.passed_types(signature, &passed[own..]);
            let gives = give_types(found.as_ref(), &self.cx.types, signature).gives;
            return self.emit_typed_call(call, Some(gives), found, span);
        }

        if self.object
            && field.is_none()
            && class.items.is_some()
            && library_method(name, 0).is_some()
        {
            return self.super_library(def, args, block, span);
        }

        if !self.object {
            let title = from.title();
            let message = format!("{title} and its ancestors have no method `self.{name}`");
            return self.wrong_super(message, args, block, span);
        }

        let usual = match (name, field) {
            ("to_s", _) => Usual::Text,
            ("==", _) => Usual::Same,
            (_, Some(field)) if name.ends_with('=') => Usual::Write(field),
            (_, Some(field)) => Usual::Read(field),
            ("hash", None) => Usual::Hash,
            (_, None) => {
                let message = match &class.link {
                    Some(link) => format!(
                        "{} has no other method `{name}` after {}, there is nothing for `super` to \
                         call",
                        self.cx.classes[link.host].title(),
                        class.title()
                    ),
                    None => format!("{} and its ancestors have no method `{name}`", from.title()),
                };
                return self.wrong_super(message, args, block, span);
            }
        };
        let hint = match usual {
            Usual::Write(field) => {
                let field = &from.fields[field];
                self.seen_type(field.ty, field.is_dynamic)
            }
            _ => Ty::Unknown,
        };
        // `==` and a setter have one parameter, `to_s`, `hash` and a getter have none.
        let param = def.params.first();
        let value = match (args, param) {
            (None, None) => None,
            (Some([]), None) if block.is_none() => None,
            (None, Some(_)) => Some(self.super_param(&super_params(def)[0], false, span)),
            (Some([arg]), Some(param))
                if block.is_none()
                    && !arg.is_splat()
                    && arg.name.as_ref().is_none_or(|n| *n.name == param.name) =>
            {
                Some(self.value_as(&arg.value, hint))
            }
            (_, None) => {
                let message = format!("`{name}` takes no arguments and no block");
                return self.wrong_super(message, args, block, span);
            }
            (_, Some(param)) => {
                let param = &param.name;
                let message = format!("`{name}` takes one argument: `super({param})`");
                return self.wrong_super(message, args, block, span);
            }
        };
        if let Usual::Read(field) = usual {
            let field = &from.fields[field];
            let above = self.super_field(field);
            let gives = self.seen_type(field.ty, field.is_dynamic);
            self.note_super(def, &class, gives, &above);
        }
        let object = self.object(span);
        let class = from.id;
        let kind = match (usual, value) {
            (Usual::Text, _) => InstrKind::Plain(object),
            (Usual::Hash, _) => InstrKind::PlainHash(object),
            (Usual::Same, Some(value)) => InstrKind::Same(object, value),
            (Usual::Write(field), Some(value)) => InstrKind::SetField {
                object,
                class,
                field,
                value,
            },
            (Usual::Read(field), _) => InstrKind::Field {
                object,
                class,
                field,
            },
            // The number of the method's parameters has already been reported.
            (Usual::Same | Usual::Write(_), None) => InstrKind::Nil,
        };
        self.emit(kind, span)
    }

    /// The current value of a method parameter.
    fn super_param(&mut self, local: &str, is_lent: bool, span: Span) -> VarId {
        if let Some(ty) = self.type_local(local) {
            return self.emit(InstrKind::Type(ty), span);
        }
        let (level, id, cell) = match self.local(local) {
            Some((level, LocalKind::Var { id, cell, .. })) => (level, *id, *cell),
            _ => unreachable!("the parameters of a method are visible everywhere inside it"),
        };
        let mut read = self.read(level, id, cell, span);
        if is_lent {
            read = InstrKind::Place(Box::new(read));
        }
        self.emit(read, span)
    }

    /// `super` in the own method of a class with `Enumerable`: the ready method of the mixin.
    fn super_library(
        &mut self,
        def: &Def,
        args: Option<&[Arg]>,
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let name = format!("{SUPER_LIBRARY}{}", def.name);
        let object = self.object(span);
        let hint = std::mem::take(&mut self.f.call_place);
        if let Some(args) = args {
            return self.object_call(None, object, (&name, args, block), hint, span);
        }
        let mut args = Vec::new();
        let mut block = None;
        for (param, local) in def.params.iter().zip(super_params(def)) {
            let kind = ExprKind::Local(local);
            let value = Expr { kind, span };
            if param.block {
                let value = Box::new(value);
                block = Some(BlockArg::Value { value, span });
            } else {
                args.push(Arg { name: None, value });
            }
        }
        self.object_call(None, object, (&name, &args, block.as_ref()), hint, span)
    }

    /// `&block` of the method.
    fn super_block(&mut self, local: &str, span: Span) -> Option<BlockSource> {
        let (level, ty, in_lambda) = match self.local(local) {
            Some((level, LocalKind::Block { ty, in_lambda })) => (level, ty.clone(), *in_lambda),
            _ => unreachable!("the block of a method is visible everywhere inside it"),
        };
        if in_lambda {
            let message = "`super` without parentheses passes the method's block to the parent, \
                           but it cannot be passed into a lambda: the lambda may outlive the block";
            self.cx.error(span, message);
            return None;
        }
        let discard = ty.is_some_and(|ty| ty.result == Ty::Nil);
        Some(BlockSource::Own { level, discard })
    }
}

/// Fields and method signatures: nothing else must be known about a class from an earlier input.
fn without_bodies(class: &Class) -> Class {
    let methods = class.methods.iter().map(|method| Method {
        def: Def {
            name: method.def.name.clone(),
            name_span: method.def.name_span,
            params: method.def.params.clone(),
            result: method.def.result.clone(),
            raises: method.def.raises.clone(),
            forall: method.def.forall.clone(),
            decorators: Vec::new(),
            contracts: Vec::new(),
            body: Vec::new(),
        },
        ..*method
    });
    Class {
        params: class.params.clone(),
        parent_args: class.parent_args.clone(),
        methods: methods.collect(),
        fields: class.fields.clone(),
        ..no_text(class.kind)
    }
}

/// A class without text: a test group has no subclasses.
pub fn no_text(kind: ClassKind) -> Class {
    Class {
        kind,
        single: None,
        key: None,
        idle_stop: None,
        name: String::new(),
        name_span: Span { start: 0, end: 0 },
        params: Vec::new(),
        parent: None,
        parent_args: Vec::new(),
        includes: Vec::new(),
        lets: Vec::new(),
        invariants: Vec::new(),
        fields: Vec::new(),
        methods: Vec::new(),
        items: Vec::new(),
        privates: Vec::new(),
    }
}
