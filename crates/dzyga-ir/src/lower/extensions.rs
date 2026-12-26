//! `extend Int` and `use TimeUnits`. The methods of an extension lie in a hidden class, and `self`
//! there is a value of the type. A mixin for a class or a struct becomes an ordinary mixin of the
//! type before anything is collected, and so do the methods next to it: the type then works in the
//! whole program as if it was written like this at once.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{
    Arg, BlockArg, Class, ClassKind, Def, Expr, ExprKind, Extend, TypeParam, TypePath,
};

use super::classes::{BUILTIN_TYPES, ClassInfo, is_operator};
use super::kernel::KERNEL;
use super::library::{self, is_library};
use super::scopes::{Missing, Named, Scope, ScopeId};
use super::{Builder, Context, FuncId, Infer, Item, Signature, told};
use crate::types::{block_methods, builtin_methods};
use crate::{
    ClassId, Extension, InstrKind, Library, Package, Params, Target, Ty, VarId, closed_extension,
    extension_method,
};

/// The method of `Int` that gives a `Duration`.
const TIMES: [&str; 2] = ["seconds", "minutes"];

/// What the program knows about an `extend`.
pub struct ExtensionInfo {
    pub about: Extension,
    /// The name after `as`.
    name: Option<TypeParam>,
    /// Where the word `extend` starts.
    start: usize,
}

/// The files where mixins from `extend` are already in their classes and structs.
#[derive(Default)]
pub struct Merged {
    pub files: Vec<Vec<Expr>>,
    /// See `Context::outside_text`.
    pub outside: HashMap<usize, usize>,
}

/// `None` if there is nothing to move.
pub fn merge(files: &[&[Expr]]) -> Option<Merged> {
    let extends = files.iter().flat_map(|body| body.iter());
    let extends = extends.filter_map(|expr| match &expr.kind {
        ExprKind::Extend(extend) if !extend.class.includes.is_empty() => {
            Some((expr.span, &**extend))
        }
        _ => None,
    });
    let extends: Vec<(Span, &Extend)> = extends
        .filter(|(_, extend)| !Target::BUILTIN.contains(&&*extend.ty.path[0]))
        .collect();
    if extends.is_empty() {
        return None;
    }
    let mut merged = Merged {
        files: files.iter().map(|body| body.to_vec()).collect(),
        outside: HashMap::new(),
    };
    for (place, extend) in extends {
        let mut bodies = merged.files.iter_mut();
        let Some(class) = bodies.find_map(|body| class_at(body, &extend.ty.path)) else {
            continue;
        };
        let from = &extend.class;
        let open = from.methods.iter().filter(|m| m.private.is_none());
        let open = open.cloned().collect::<Vec<_>>();
        let includes = from.includes.iter().map(|one| one.mixin.span.start);
        let methods = open.iter().map(|method| method.def.name_span.start);
        let places = includes.chain(methods).map(|start| (start, place.start));
        merged.outside.extend(places);
        class.includes.extend(from.includes.iter().cloned());
        class.methods.extend(open);
        let mut all = merged.files.iter_mut().flatten();
        let left = all.find(|expr| expr.span == place);
        if let Some(ExprKind::Extend(left)) = left.map(|expr| &mut expr.kind) {
            left.class.includes.clear();
            left.class.methods.retain(|method| method.private.is_some());
        }
    }
    Some(merged)
}

/// The class or the struct with this path, written in this body.
fn class_at<'a>(body: &'a mut [Expr], path: &[String]) -> Option<&'a mut Class> {
    let (first, rest) = path.split_first()?;
    body.iter_mut().find_map(|expr| match &mut expr.kind {
        ExprKind::Class(class) if class.name == *first => match rest {
            [] => {
                matches!(class.kind, ClassKind::Class | ClassKind::Struct).then_some(&mut **class)
            }
            _ => class_at(&mut class.items, rest),
        },
        ExprKind::Module(module) if module.name == *first && !rest.is_empty() => {
            class_at(&mut module.body, rest)
        }
        _ => None,
    })
}

impl Context {
    /// The number of the file for `Function::file`.
    pub fn unit(&self, span: Span) -> usize {
        match self.first_input {
            Some(start) if span.start > start => self.file(Span { start, end: start }),
            _ => self.file(span),
        }
    }

    pub fn collect_extend<'a>(
        &mut self,
        extend: &'a Extend,
        place: Span,
        items: &mut Vec<Item<'a>>,
        next_id: &mut FuncId,
    ) {
        let class = &extend.class;
        let id = self.classes.len();
        let scope = self.scopes.len();
        let name: Rc<str> = class.name.as_str().into();
        items.push(Item::Class(id, class));
        for method in &class.methods {
            self.note_own_check(&method.def.name, class.name_span);
        }
        let around = if is_library(place) {
            self.library_scope()
        } else {
            self.top_at(place)
        };
        let inner = Scope::new(Some(around), Some(id), name.clone());
        self.scopes.push(Rc::new(inner));
        self.collect_class(class, name, scope, next_id);
        let file = self.unit(place);
        // These are parameters of the type, the hidden class has none.
        let params = std::mem::take(&mut self.class_mut(id).params);
        self.types.declare(Ty::Class(id), Params::default());
        self.class_mut(id).extension = Some(Rc::new(ExtensionInfo {
            about: Extension {
                target: Target::Builtin(""),
                ty: told(),
                params,
                name: None,
                files: vec![file],
                is_global: !class.includes.is_empty(),
                is_library: is_library(place),
            },
            name: extend.name.clone(),
            start: place.start,
        }));
        self.extends_at.insert(place.start, id);
        self.extensions.push(id);
    }

    pub fn collect_use(&mut self, path: &TypePath) {
        let (name, span) = (path.path.join("::"), path.span);
        let file = self.unit(span);
        let mut known = self.uses.iter();
        let twice =
            known.any(|(at, known, span)| *at == file && *known == name && !self.is_old(*span));
        if twice {
            let message = format!("`use {name}` is already in this file");
            self.error(span, message);
            return;
        }
        self.uses.push((file, name, span));
    }

    pub fn extension(&self, id: ClassId) -> Option<&ExtensionInfo> {
        self.classes[id].extension.as_deref()
    }

    /// The hidden class of the `extend` this method or `include` is from, if it is in the text of a
    /// class now.
    pub fn outsider(&self, start: usize) -> Option<ClassId> {
        self.extends_at.get(self.outside_text.get(&start)?).copied()
    }

    /// The body where names of types in this method are looked up. `class` has the method.
    pub fn method_scope(&self, class: ClassId, def: &Def) -> ScopeId {
        let id = self.outsider(def.name_span.start).unwrap_or(class);
        self.classes[id].scope
    }

    /// `T` that the text of the class sees.
    pub fn text_params(&self, id: ClassId) -> Params {
        let class = &self.classes[id];
        let extension = class.extension.as_ref();
        extension.map_or(class.params.clone(), |known| known.about.params.clone())
    }

    /// Finds the types of new extensions, `broken` gets the wrong ones.
    pub fn find_targets(&mut self, items: &[Item], broken: &mut [bool]) {
        for item in items {
            let Item::Class(id, class) = item else {
                continue;
            };
            let Some(known) = self.classes[*id].extension.clone() else {
                continue;
            };
            let found = self.find_target(class, &known.about.params);
            let (target, ty, params) = match found {
                Ok(found) => found,
                Err(message) => {
                    self.error(class.name_span, message);
                    broken[*id] = true;
                    continue;
                }
            };
            if let (Target::Class(_), Some(include)) = (target, class.includes.first()) {
                let what = "a mixin for a type that is already in the console, write `include` in \
                            the type itself";
                self.unsupported(include.mixin.span, what);
                broken[*id] = true;
                continue;
            }
            let mut about = known.about.clone();
            (about.target, about.ty, about.params) = (target, ty, params);
            if let Some(name) = &known.name {
                self.check_extension_name(name, *id, target);
                about.name = Some(name.name.as_str().into());
                let users = self.uses.iter().filter(|(_, used, _)| *used == name.name);
                about.files.extend(users.map(|(file, ..)| *file));
            }
            self.class_mut(*id).extension = Some(Rc::new(ExtensionInfo {
                about,
                name: known.name.clone(),
                start: known.start,
            }));
        }
        self.check_uses();
    }

    fn find_target(&self, class: &Class, params: &Params) -> Result<(Target, Ty, Params), String> {
        let path = &class.name;
        let types = &self.types;
        let own = |at: usize| Ty::Param(params[at]);
        let ty = match path.as_str() {
            "Int" => Ty::Int,
            "Float" => Ty::Float,
            "Bool" => Ty::Bool,
            "String" => Ty::Text,
            "Symbol" => Ty::Symbol,
            "Range" => Ty::Range,
            "Array" => types.array(own(0)),
            "Set" => types.set(own(0)),
            "Hash" => types.hash(own(0), own(1)),
            _ => {
                let names: Vec<&str> = path.split("::").collect();
                let only = "`extend` is only for built-in types, classes, structs and enums";
                if BUILTIN_TYPES.contains(&names[0]) {
                    return Err(format!("`{path}` cannot be extended: {only}"));
                }
                if names[0] == KERNEL {
                    let message = "`Kernel` cannot be extended: its functions are built into the \
                                   language";
                    return Err(message.into());
                }
                let top = self.top_at(class.name_span);
                if let Some(message) = self.closed_in_path(top, &names) {
                    return Err(message);
                }
                let found = self.find_path(top, &names);
                let Ok(named) = found else {
                    return Err(format!("there is no type `{path}`"));
                };
                if let Named::TypeName(_) = named {
                    return Err(format!(
                        "`{path}` is a second name of a type, write its own name after `extend`"
                    ));
                }
                let ty = match named {
                    Named::Enum(_) => self.base_of(named),
                    Named::Class(id)
                        if matches!(
                            self.classes[id].kind,
                            ClassKind::Class | ClassKind::Struct
                        ) =>
                    {
                        self.base_of(named)
                    }
                    _ => None,
                };
                if let Named::Class(id) = named
                    && self.classes[id].kind == ClassKind::Actor
                {
                    let actor = self.classes[id].title();
                    return Err(format!("not supported yet: `extend` of {actor}"));
                }
                let Some(ty) = ty else {
                    let what = self.with_article(named);
                    return Err(format!("`{path}` is {what}: {only}"));
                };
                let target = Target::of(types, ty).expect("these types can be extended");
                let params = types.params_of(ty).unwrap_or_default();
                return Ok((target, ty, params));
            }
        };
        let target = Target::of(types, ty).expect("these types can be extended");
        Ok((target, ty, params.clone()))
    }

    /// The name after `as` can only be the name of another extension.
    fn check_extension_name(&mut self, name: &TypeParam, id: ClassId, target: Target) {
        let TypeParam { name, span } = name;
        let known = self.extension(id).expect("it is an extension");
        let start = known.start;
        if known.about.is_global || self.outside_text.values().any(|from| *from == start) {
            let message = "an extension with `include` is visible in all files, it needs no name";
            self.error(*span, message);
            return;
        }
        if BUILTIN_TYPES.contains(&name.as_str()) || [super::ARGS, KERNEL].contains(&name.as_str())
        {
            let message = format!("`{name}` is a built-in name, choose another one");
            self.error(*span, message);
            return;
        }
        if let Some(named) = self.scopes[Scope::FILE].own(name) {
            let what = self.with_article(named);
            let message = format!("`{name}` is already {what}, choose another name");
            self.error(*span, message);
            return;
        }
        let mut before = self.extensions.iter().take_while(|other| **other != id);
        let is_same = before.any(|other| {
            let other = self.extension(*other).expect("it is an extension");
            let same_name = other.name.as_ref().is_some_and(|other| other.name == *name);
            same_name && other.about.target == target && !self.is_old_place(other.start)
        });
        if is_same {
            let ty = &self.classes[id].name;
            let message = format!("extension `{name}` for `{ty}` already exists");
            self.error(*span, message);
        }
    }

    fn is_old_place(&self, start: usize) -> bool {
        start < self.input
    }

    fn check_uses(&mut self) {
        let extensions = self.extensions.iter().filter_map(|id| self.extension(*id));
        let known: HashSet<String> = extensions
            .filter_map(|known| Some(known.name.as_ref()?.name.clone()))
            .collect();
        for (_, name, span) in self.uses.clone() {
            if known.contains(&name) || self.is_old_place(span.start) {
                continue;
            }
            let path: Vec<&str> = name.split("::").collect();
            let found = match self.find_path(self.top_at(span), &path) {
                Ok(found) => Some(found),
                Err(Missing::Error(message)) if path.len() > 1 => {
                    self.error(span, message);
                    continue;
                }
                Err(Missing::Told) => continue,
                Err(_) => None,
            };
            let message = match found {
                // Its macros are already gone, and a module with nothing to use has got its error.
                Some(Named::Module(_)) => continue,
                Some(named) => {
                    let what = self.with_article(named);
                    format!(
                        "`{name}` is {what}, `use` needs the name of an extension or a module \
                         with macros or decorators"
                    )
                }
                None => format!("there is no extension and no module `{name}`"),
            };
            self.error(span, message);
        }
        if !self.in_console {
            return;
        }
        // An extension from an earlier input or from the project.
        for id in self.extensions.clone() {
            let info = self.extension(id).expect("it is an extension");
            let Some(name) = info.name.clone() else {
                continue;
            };
            let users = self.uses.iter().filter(|(_, used, _)| *used == name.name);
            let mut files: Vec<usize> = users.map(|(file, ..)| *file).collect();
            files.retain(|file| !info.about.files.contains(file));
            if files.is_empty() {
                continue;
            }
            let mut about = info.about.clone();
            about.files.append(&mut files);
            let info = ExtensionInfo {
                about,
                name: Some(name),
                start: info.start,
            };
            let mut class = (*self.classes[id]).clone();
            class.set_extension(info);
            self.classes.own_mut()[id] = Rc::new(class);
        }
    }

    /// A method of an extension knows `T` from `self`.
    pub fn sign_extension(&mut self, id: ClassId, signatures: Vec<&mut Rc<Signature>>) {
        let about = &self.extension(id).expect("it is an extension").about;
        let (ty, params) = (about.ty, about.params.clone());
        for signature in signatures {
            let signature = Rc::get_mut(signature).expect("nobody has the signature yet");
            signature.on = Some(ty);
            if !params.is_empty() {
                let all = params.iter().chain(signature.forall.iter()).copied();
                signature.forall = all.collect();
                self.forall.insert(signature.id, signature.forall.clone());
            }
            self.sign_wrappers_again(signature);
        }
    }

    // Names that are already taken

    /// Checks everything the new extensions add.
    pub fn check_extensions(&mut self, items: &[Item]) {
        if self.extensions.is_empty() {
            return;
        }
        for item in items {
            let Item::Class(id, class) = item else {
                continue;
            };
            if self.classes[*id].broken {
                continue;
            }
            for method in &class.methods {
                let from = match self.outsider(method.def.name_span.start) {
                    Some(from) => from,
                    None if self.classes[*id].extension.is_some() => *id,
                    None => continue,
                };
                self.check_new_method(from, *id, &method.def, method.span);
            }
            self.check_new_mixins(*id);
        }
        self.check_pairs();
    }

    pub fn is_told(&self, span: Span) -> bool {
        self.errors.iter().any(|error| error.span == span)
    }

    /// The class, its mixins and its ancestors.
    fn ancestors(&self, id: ClassId) -> impl Iterator<Item = ClassId> {
        std::iter::successors(Some(id), |id| self.classes[*id].parent)
    }

    /// The `extend` starting here, and the class whose text its open methods are in now. For a class
    /// or a struct the mixin has already been moved to the type.
    fn check_new_method(&mut self, from: ClassId, id: ClassId, def: &Def, span: Span) {
        let name = &def.name;
        // `new` has been reported.
        if name == "new" || self.is_told(span) {
            return;
        }
        if is_operator(name) {
            let start = self.extension(from).expect("it is an extension").start;
            let is_needed = self.ancestors(id).any(|one| {
                let link = self.classes[one].link.as_ref();
                link.is_some_and(|link| {
                    let is_here = id == from
                        || self.outside_text.get(&link.place.start).copied() == Some(start);
                    is_here && self.classes[link.mixin].needs(name)
                })
            });
            if !is_needed {
                let message = format!(
                    "an extension only adds methods, operator `{name}` can be here only if a mixin \
                     from the same `extend` needs it"
                );
                self.error(span, message);
                return;
            }
            if id == from {
                self.unsupported(span, "an operator for a built-in type or an `enum`");
                return;
            }
        }
        if let Some(owner) = self.has_already(from, name) {
            let message = format!("{owner} already has `{name}`, choose another name");
            self.error(span, message);
        }
    }

    /// Who already has this name: the type of the extension, its ancestor, mixin or subclass.
    fn has_already(&self, from: ClassId, name: &str) -> Option<String> {
        let extension = self.extension(from).expect("it is an extension");
        let about = &extension.about;
        let is_common = matches!(name, "to_s" | "hash");
        let id = match about.target {
            Target::Class(id) => id,
            Target::Builtin(ty) => {
                let has = is_common
                    || crate::types::is_to_json(about.ty, name)
                    || builtin_methods(about.ty).contains(&name)
                    || block_methods(about.ty).contains(&name);
                return has.then(|| format!("`{ty}`"));
            }
            Target::Enum(id) => {
                return is_common.then(|| format!("`enum` `{}`", self.enums[id].about.name));
            }
        };
        let class = &self.classes[id];
        let has_with = class.kind == ClassKind::Struct && !class.is_wrapper;
        if is_common || has_with && name == "with" || class.has_library(name) {
            return Some(class.title());
        }
        // What the extension itself has added does not count.
        let is_new = |start: usize| self.outside_text.get(&start) == Some(&extension.start);
        let has = |one: ClassId| {
            let info = &self.classes[one];
            let added = info
                .link
                .as_ref()
                .is_some_and(|link| is_new(link.place.start));
            !added && info.writes(name).is_some_and(|place| !is_new(place.start))
        };
        if let Some(owner) = self.ancestors(id).find(|one| has(*one)) {
            return Some(self.classes[owner].title());
        }
        let own: Vec<ClassId> = self.ancestors(id).collect();
        let heir = (0..self.classes.len()).find(|heir| {
            let info = &self.classes[*heir];
            let is_heir = !own.contains(heir) && self.ancestors(*heir).any(|one| one == id);
            is_heir && !info.broken && has(*heir)
        })?;
        let link = self.classes[heir].link.as_ref();
        let heir = link.map_or(heir, |link| link.host);
        Some(self.classes[heir].title())
    }

    /// Mixins that `id`, a type or a hidden class, gets from an `extend`.
    fn check_new_mixins(&mut self, id: ClassId) {
        let links = self
            .ancestors(id)
            .filter_map(|one| self.classes[one].link.clone());
        let links: Vec<_> = links.filter(|link| link.host == id).collect();
        for link in links.into_iter().rev() {
            let from = match self.outsider(link.place.start) {
                Some(from) => from,
                None if self.classes[id].extension.is_some() => id,
                None => continue,
            };
            if self.is_told(link.place) {
                continue;
            }
            let mixin = &self.classes[link.mixin];
            let title = mixin.title();
            let is_library = mixin.library.is_some();
            if is_library && self.classes[id].extension.is_some() {
                let what = format!("`{}` for a built-in type or an `enum`", mixin.name);
                self.unsupported(link.place, &what);
                continue;
            }
            if mixin.library == Some(Library::Json) {
                self.unsupported(link.place, "`include Json` in an `extend`");
                continue;
            }
            let problem = mixin.text_names().into_iter().find_map(|(name, what)| {
                let what = match what {
                    TextName::Field => "field",
                    TextName::Private => "`private` method",
                    TextName::Abstract => return None,
                    TextName::Ready if !is_library && matches!(&*name, "==" | "hash") => "method",
                    TextName::Ready => {
                        let owner = self.has_already(from, &name)?;
                        return Some(format!("{title} has `{name}`, but {owner} already has it"));
                    }
                };
                Some(format!(
                    "{title} has {what} `{name}`. Such a mixin can only be included in the type \
                     itself, not in an `extend`"
                ))
            });
            if let Some(problem) = problem {
                self.error(link.place, problem);
            }
        }
    }

    /// Two extensions that one file sees cannot have the same method, and a type cannot get the
    /// same mixin twice.
    fn check_pairs(&mut self) {
        let extensions = self.extensions.iter().copied();
        // In the console a new method takes the place of the old one.
        let extensions: Vec<ClassId> = extensions
            .filter(|id| {
                let start = self.extension(*id).expect("it is an extension").start;
                let is_own = start < library::START;
                is_own && !self.classes[*id].broken && !self.is_old_place(start)
            })
            .collect();
        for (i, second) in extensions.iter().enumerate() {
            for first in &extensions[..i] {
                if let Some((span, message)) = self.same_names(*first, *second)
                    && !self.is_told(span)
                {
                    self.error(span, message);
                }
            }
        }
    }

    fn same_names(&self, first: ClassId, second: ClassId) -> Option<(Span, String)> {
        let info = |id: ClassId| self.extension(id).expect("it is an extension");
        let (a, b) = (info(first), info(second));
        let is_ancestor = |a: Target, b: Target| match (a, b) {
            (Target::Class(a), Target::Class(b)) => self.ancestors(a).any(|one| one == b),
            _ => a == b,
        };
        let (left, right) = (a.about.target, b.about.target);
        if !is_ancestor(left, right) && !is_ancestor(right, left) {
            return None;
        }
        let ty = &self.classes[second].name;
        let mixins = |id: ClassId| {
            let line = self.ancestors(id);
            line.filter_map(|id| self.classes[id].link.clone())
        };
        for link in mixins(second) {
            if mixins(first).any(|other| other.mixin == link.mixin) {
                let mixin = self.classes[link.mixin].title();
                return Some((link.place, format!("{mixin} is already included in `{ty}`")));
            }
        }
        // The names of a mixin are visible too, but the place is its `include`.
        let methods = |id: ClassId| {
            let own = self.classes[id].open_methods();
            let mixins = mixins(id).flat_map(|link| {
                let mixin = &self.classes[link.mixin];
                let names = mixin.open_methods().into_iter();
                let place = link.place;
                let ready = names.filter(|(name, ..)| !mixin.needs(name));
                ready
                    .map(move |(name, _, package)| (name, place, package))
                    .collect::<Vec<_>>()
            });
            own.into_iter().chain(mixins).collect::<Vec<_>>()
        };
        let (first_methods, second_methods) = (methods(first), methods(second));
        // Nobody sees both methods if each one is `internal` in its own package. A class keeps all
        // its methods together, so there it is still an error.
        let is_class = matches!(left, Target::Class(_));
        let are_apart = |a: &Option<Package>, b: &Option<Package>| {
            !is_class && a.is_some() && b.is_some() && a != b
        };
        let mut pairs = second_methods.iter().filter_map(|(name, place, package)| {
            let mut known = first_methods.iter();
            let (_, other, _) =
                known.find(|(other, _, from)| other == name && !are_apart(from, package))?;
            Some((name, *other, *place))
        });
        let (name, one, two) = pairs.next()?;
        let mut files: Vec<usize> = a.about.files.clone();
        files.extend(&b.about.files);
        let mut both = files.into_iter();
        let file = both.find(|file| a.about.is_visible(*file) && b.about.is_visible(*file))?;
        // A `use` line is easier to remove than a method.
        let line = |info: &ExtensionInfo| {
            let known = info.name.as_ref()?;
            let mut uses = self.uses.iter();
            let line = uses.find(|(at, used, _)| *at == file && *used == known.name)?;
            Some(line.2)
        };
        let what = |info: &ExtensionInfo| match &info.name {
            Some(name) => format!("extension `{}`", name.name),
            None => "another `extend`".into(),
        };
        let place = match (line(a), line(b)) {
            (Some(one), Some(two)) if one.start > two.start => one,
            (_, Some(line)) | (Some(line), None) => line,
            (None, None) if one.start > two.start => one,
            (None, None) => two,
        };
        let message = if place == one || line(a) == Some(place) && line(b) != Some(place) {
            format!(
                "{} already adds `{name}` to `{}`",
                what(b),
                self.classes[second].name
            )
        } else {
            format!(
                "{} already adds `{name}` to `{}`",
                what(a),
                self.classes[first].name
            )
        };
        let names = match (&a.name, &b.name) {
            (Some(a), Some(b)) if a.name != b.name => {
                format!(": both `{}` and `{}` have it", a.name, b.name)
            }
            _ => String::new(),
        };
        Some((place, message + &names))
    }

    /// Whether code in an `extend` for this class can write this name of the type without `self`.
    pub fn extends_name(&self, class: ClassId, name: &str) -> bool {
        self.extended_class(class)
            .is_some_and(|class| class.is_seen(name))
    }

    /// Whether a bare name in the text of the class is a field or a method.
    pub fn has_name(&self, class: ClassId, name: &str) -> bool {
        let info = &self.classes[class];
        // `abstract def` is only in the mixin itself, not in the code for the type.
        let is_in_mixin =
            || (info.link.as_ref()).is_some_and(|link| self.classes[link.mixin].has(name));
        info.has(name) || self.extends_name(class, name) || is_in_mixin()
    }

    /// The class or the struct that this hidden class extends.
    fn extended_class(&self, class: ClassId) -> Option<&ClassInfo> {
        match self.extension(class)?.about.target {
            Target::Class(id) => Some(&self.classes[id]),
            _ => None,
        }
    }
}

/// How a name stands in the text of a mixin.
pub enum TextName {
    Field,
    Private,
    Abstract,
    Ready,
}

impl Builder<'_> {
    /// The type whose `extend` this code is in.
    pub fn extended(&self) -> Option<&Extension> {
        Some(&self.cx.extension(self.class?)?.about)
    }

    /// The hidden class of the `extend`, if this is the code of a mixin for a type from it.
    pub fn extended_host(&self) -> Option<ClassId> {
        let host = self.cx.classes[self.class?].link.as_ref()?.host;
        self.cx.extension(host).map(|_| host)
    }

    fn extended_class(&self) -> Option<&ClassInfo> {
        self.cx.extended_class(self.class?)
    }

    /// `self` in an extension of a struct is a copy.
    pub fn extends_struct(&self) -> bool {
        self.extended_class()
            .is_some_and(|class| class.kind == ClassKind::Struct)
    }

    /// Whether a bare name in an extension is an open field or method of the type.
    pub fn in_extended(&self, name: &str) -> bool {
        self.object && self.class.is_some_and(|id| self.cx.extends_name(id, name))
    }

    /// The same, but only for a field.
    pub fn reads_extended(&self, name: &str) -> bool {
        let class = self.extended_class();
        self.in_extended(name)
            && self.own_method(name).is_none()
            && class
                .is_some_and(|class| class.field(name).is_some() && class.signature(name).is_none())
    }

    /// What is known about `self.name` in an extension.
    pub fn extended_hint(&self, name: &str) -> Option<Ty> {
        let class = self.extended_class().filter(|_| self.in_extended(name))?;
        match class.signature(name) {
            Some(method) => Some(method.result),
            None => class.readable(name, None, !self.is_dynamic).ok(),
        }
    }

    /// Why an extension does not see this `private` name of the type.
    pub fn closed_in_type(&self, name: &str) -> Option<String> {
        self.extended_class()?.closed(name)
    }

    /// The error about a bare name that needs `self.` or is closed for an extension.
    pub fn through_self(&self, name: &str) -> Option<String> {
        if !self.has_self() {
            return None;
        }
        if let Some(message) = self.closed_in_type(name) {
            return Some(message);
        }
        let ty = self.extended().map(|about| about.ty);
        let has = |ty| {
            builtin_methods(ty).contains(&name)
                || block_methods(ty).contains(&name)
                || matches!(name, "to_s" | "hash")
                || crate::types::is_to_json(ty, name)
        };
        (ty.is_some_and(has) || self.sees_extension(name)).then(|| {
            format!("there is no function `{name}`, the method is called with `self.{name}`")
        })
    }

    /// Whether `self.name` is a method of an extension that this file sees.
    pub fn sees_extension(&self, name: &str) -> bool {
        let Some(class) = self.class.filter(|_| self.has_self() && !self.in_mixin()) else {
            return false;
        };
        let ty = self.self_type(class, Span { start: 0, end: 0 });
        self.extension_of(ty, name).is_some()
    }

    /// The hidden class with the method `name` of this type, if some extension has it: `Err` is the
    /// reason why it cannot be called here.
    fn extension_of(&self, ty: Ty, name: &str) -> Option<Result<ClassId, String>> {
        self.want_ready_extension(ty, name);
        if self.cx.extensions.is_empty() {
            return None;
        }
        let target = Target::of(&self.cx.types, ty)?;
        let classes = &self.cx.described;
        let package = self.package();
        let from = (self.file, &package);
        let found = extension_method(classes, target, name, from);
        let closed = found.and_then(|(_, method)| method.closed(classes, &package));
        if let Some(message) = closed {
            return Some(Err(message));
        }
        if let Some((id, _)) =
            found.filter(|(id, method)| !method.private || self.class == Some(*id))
        {
            return Some(Ok(id));
        }
        let ty = self.cx.type_name(ty);
        closed_extension(classes, &ty, target, name, from).map(Err)
    }

    /// The library has methods for `Int` that only programs with these names need.
    pub fn want_ready_extension(&self, ty: Ty, name: &str) {
        if TIMES.contains(&name) && (ty == Ty::Int || self.is_dynamic) {
            self.cx.want_from_library(library::DURATION);
        }
    }

    /// Whether `x.name` is a call of a method from an extension.
    pub fn calls_extension(&self, object: VarId, name: &str) -> bool {
        let ty = self.f.vars[object].ty;
        self.want_ready_extension(ty, name);
        !self.is_dynamic && self.extension_of(ty, name).is_some()
    }

    /// `5.double`: which function it is, is known before the run. `None` if no extension has such a
    /// method. In a dynamic file it is found at run time.
    pub fn extension_call(
        &mut self,
        object: VarId,
        (name, args, block): (&str, &[Arg], Option<&BlockArg>),
        hint: Ty,
        span: Span,
    ) -> Option<VarId> {
        let ty = self.f.vars[object].ty;
        if self.is_dynamic {
            self.want_ready_extension(ty, name);
            return None;
        }
        let id = match self.extension_of(ty, name)? {
            Ok(id) => id,
            Err(message) => {
                self.type_error(span, message);
                self.check_rest(name, args, block);
                let value = self.emit(InstrKind::Nil, span);
                self.f.vars[value].ty = told();
                return Some(value);
            }
        };
        let signature = self.cx.classes[id].signature(name);
        let signature = signature.expect("the method has just been found");
        let signature = self.seen(name, &signature);
        // The method gets its own struct.
        let object = match ty {
            Ty::Struct(_) => self.emit(InstrKind::Copy(object), span),
            _ => object,
        };
        self.f.call_place = hint;
        let value = self.call_function(name, &signature, Some(object), args, block, span);
        Some(value)
    }

    /// `T` in `extend Array` is the type of the elements.
    pub fn learn_self(&self, infer: &mut Infer, on: Ty, object: VarId) {
        infer.learn(self.cx, on, self.f.vars[object].ty);
    }
}
