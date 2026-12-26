//! `internal`: who sees such a name, and which public declarations cannot name such a type.

use dzyga_syntax::ast::{
    Class, ClassKind, Def, Expr, Mark, Method, Module, Type, TypeKind, TypePath,
};
use dzyga_syntax::{Error, Span};

use super::library::is_library;
use super::scopes::{Named, Scope, ScopeId};
use super::{Builder, Context, Item, Signature};
use crate::{ClassId, ConstId, Package, Ty};

/// A public constant whose type is not written.
#[derive(Clone, Copy)]
pub struct Exposed {
    id: ConstId,
    scope: ScopeId,
    value: Span,
}

/// A public declaration that must not name an `internal` type.
#[derive(Clone, Copy)]
struct Public<'a> {
    /// "function `parser`"
    what: &'a str,
    /// What to do except for taking another type. Empty if there is nothing else.
    advice: &'a str,
}

const MARK: &str = "write `internal` before it too";
const INSIDE: &str = "move it into an `internal` module";

impl Context {
    // Who sees it

    /// The package of the code in this place.
    pub fn package_at(&self, span: Span) -> Package {
        if is_library(span) {
            return Package::Language;
        }
        self.package_of(self.file(span))
    }

    /// The same by the number of the file, see `Function::file`.
    pub fn package_of(&self, file: usize) -> Package {
        if file == usize::MAX {
            return Package::Language;
        }
        let spin = file
            .checked_sub(1)
            .and_then(|file| self.file_spins.get(file));
        self.package(spin.copied().flatten())
    }

    /// The same for code in this body.
    pub fn package_in(&self, scope: ScopeId) -> Package {
        let top = self.top(scope);
        self.package(self.spin_scopes.iter().position(|scope| *scope == top))
    }

    fn package(&self, spin: Option<usize>) -> Package {
        spin.map_or(Package::Project, |spin| {
            Package::Spin(self.spins[spin].name.as_str().into())
        })
    }

    /// The package that sees the declaration in this place, if there is `internal` before it.
    pub fn internal_at(&self, place: Span) -> Option<Package> {
        let is_internal = self.internals.contains(&place.start);
        is_internal.then(|| self.package_at(place))
    }

    /// Remembers the type or the module if there is `internal` before it.
    pub fn note_closed(&mut self, named: Named, place: Span) {
        if self.internals.contains(&place.start) {
            self.closed.insert(named);
        }
    }

    /// The body with this declaration.
    fn body_with(&self, named: Named) -> Option<ScopeId> {
        match named {
            Named::Class(id) => self.scopes[self.classes[id].scope].outer,
            Named::Enum(id) => Some(self.enums[id].scope),
            Named::Module(scope) => self.scopes[scope].outer,
            Named::TypeName(id) => Some(self.type_names[id].scope),
            Named::Const(_) | Named::Table(_) | Named::Root => None,
        }
    }

    /// The error if code in the body `user` does not see this name: it is `internal` in another
    /// package.
    pub fn closed_name(&self, user: ScopeId, named: Named) -> Option<String> {
        if !self.closed.contains(&named) {
            return None;
        }
        let top = self.top(self.body_with(named)?);
        if top == self.top(user) {
            return None;
        }
        let name = self.name_of(named);
        let only = self.package_in(top).only();
        Some(format!("`{name}` is `internal`, {only}"))
    }

    /// The same for the name of a type: the error is needed even where types are not checked.
    pub fn closed_path(&self, scope: ScopeId, path: &[String]) -> Option<String> {
        if self.closed.is_empty() || self.spins.is_empty() {
            return None;
        }
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        self.closed_in_path(scope, &path)
    }

    fn name_of(&self, named: Named) -> &str {
        match named {
            Named::Class(id) => &self.classes[id].name,
            Named::Enum(id) => &self.enums[id].about.name,
            Named::Module(scope) => &self.scopes[scope].name,
            Named::Const(id) | Named::Table(id) => &self.constants[id].name,
            Named::Root => "Root",
            Named::TypeName(id) => &self.type_names[id].name,
        }
    }

    /// All parts of a module have the same mark: the documentation hides each part on its own.
    pub fn check_parts(&mut self, known: ScopeId, module: &Module, place: Span) {
        let is_closed = self.closed.contains(&Named::Module(known));
        if is_closed == self.internals.contains(&place.start) {
            return;
        }
        let first = self.scopes[known].parts[0];
        let (at, other) = if is_closed {
            (module.name_span, first)
        } else {
            (first, module.name_span)
        };
        let message = format!(
            "another part of module `{}` is `internal`, write `internal` here too",
            self.scopes[known].name
        );
        self.repeated(at, message, other);
    }

    /// The word that hides this method from somebody.
    pub fn hiding_word(&self, method: &Method) -> Option<&'static str> {
        if method.private.is_some() {
            return Some("private");
        }
        self.internal_at(method.span).map(|_| "internal")
    }

    /// Whether the method is hidden, although this class is seen by everybody.
    pub fn is_narrowed(&self, method: Span, owner: ClassId) -> bool {
        self.internal_at(method).is_some() && !self.is_hidden(Named::Class(owner))
    }

    // What public declarations name

    /// Whether `internal` stands before it or before something around it.
    pub fn is_hidden(&self, named: Named) -> bool {
        self.closed.contains(&named)
            || self
                .body_with(named)
                .is_some_and(|scope| self.is_hidden_body(scope))
    }

    fn is_hidden_body(&self, scope: ScopeId) -> bool {
        self.around(scope).any(|named| self.closed.contains(&named))
    }

    /// The modules and types around the code of this body, from the closest one.
    fn around(&self, scope: ScopeId) -> impl Iterator<Item = Named> {
        let next = |scope: &ScopeId| self.scopes[*scope].outer;
        let bodies = std::iter::successors(Some(scope), next);
        // The body of a file has no name.
        let bodies = bodies.filter(|scope| !self.scopes[*scope].name.is_empty());
        bodies.map(|scope| match self.scopes[scope].class {
            Some(id) => Named::Class(id),
            None => Named::Module(scope),
        })
    }

    fn in_module(&self, scope: ScopeId) -> bool {
        self.around(scope)
            .any(|named| matches!(named, Named::Module(_)))
    }

    /// Whether another package could see what is declared in this body: only modules can be seen.
    fn is_public_body(&self, scope: ScopeId) -> bool {
        self.in_module(scope) && !self.is_hidden_body(scope)
    }

    /// Reports `internal` types in public declarations.
    pub fn check_exposed(&mut self, items: &[Item]) {
        if self.closed.is_empty() {
            return;
        }
        for item in items {
            match item {
                Item::Def(scope, def) if self.is_public_body(*scope) => {
                    let functions = &self.scopes[*scope].functions;
                    let signature = functions.get(&def.name);
                    if signature.is_some_and(|signature| signature.internal.is_none()) {
                        self.check_public_def(*scope, "function", def);
                    }
                }
                Item::Class(id, class) => self.check_public_class(*id, class),
                Item::Enum(id, declared) => {
                    let scope = self.enums[*id].scope;
                    if !self.is_public_body(scope) || self.is_hidden(Named::Enum(*id)) {
                        continue;
                    }
                    for variant in &declared.variants {
                        let name = &self.enums[*id].about.name;
                        let what = format!("variant `{name}.{}`", variant.name);
                        let advice = "write `internal` before the `enum` too";
                        for data in &variant.data {
                            self.check_public(
                                scope,
                                &data.ty,
                                Public {
                                    what: &what,
                                    advice,
                                },
                            );
                        }
                    }
                }
                Item::Const(scope, id, ty, value) if self.is_public_body(*scope) => {
                    self.check_public_const(*scope, *id, *ty, value);
                }
                Item::TypeName(id, one) => {
                    let info = self.type_names[*id].clone();
                    if !self.is_public_body(info.scope) || self.is_hidden(Named::TypeName(*id)) {
                        continue;
                    }
                    let what = format!("type `{}`", info.name);
                    let advice = "write `internal` before `type` too";
                    self.check_public(
                        info.scope,
                        &one.ty,
                        Public {
                            what: &what,
                            advice,
                        },
                    );
                }
                Item::Table(scope, id, table) if self.is_public_body(*scope) => {
                    let what = format!("shared table `{}`", self.constants[*id].name);
                    let advice = INSIDE;
                    for ty in [&table.key, &table.value] {
                        self.check_public(
                            *scope,
                            ty,
                            Public {
                                what: &what,
                                advice,
                            },
                        );
                    }
                }
                _ => {}
            }
        }
    }

    fn check_public_const(&mut self, scope: ScopeId, id: ConstId, ty: Option<&Type>, value: &Expr) {
        let Some(ty) = ty else {
            self.exposed.push(Exposed {
                id,
                scope,
                value: value.span,
            });
            return;
        };
        let what = format!("constant `{}`", self.constants[id].name);
        let advice = INSIDE;
        self.check_public(
            scope,
            ty,
            Public {
                what: &what,
                advice,
            },
        );
    }

    /// When the types of all values are known.
    pub fn check_exposed_constants(&mut self) {
        for Exposed { id, scope, value } in std::mem::take(&mut self.exposed) {
            let mut types = vec![self.constants[id].ty];
            while let Some(ty) = types.pop() {
                types.extend(self.types.inside(ty));
                let named = match ty {
                    Ty::Class(id) | Ty::Struct(id) | Ty::Mixin(id) | Ty::Error(Some(id)) => {
                        Named::Class(self.types.base(id))
                    }
                    Ty::Enum(id) => Named::Enum(self.types.base(id)),
                    _ => continue,
                };
                if self.is_own_hidden(scope, named) {
                    let what = format!("constant `{}`", self.constants[id].name);
                    let advice = INSIDE;
                    self.exposes(
                        value,
                        named,
                        Public {
                            what: &what,
                            advice,
                        },
                    );
                    break;
                }
            }
        }
    }

    fn check_public_class(&mut self, id: ClassId, class: &Class) {
        let info = &self.classes[id];
        let (scope, title) = (info.scope, info.title());
        let outer = self.scopes[scope].outer.unwrap_or(Scope::FILE);
        if let Some(extension) = &info.extension {
            // Without a mixin only one file sees its methods.
            let is_global = extension.about.is_global;
            let ty = extension.about.ty;
            let target = match ty {
                Ty::Enum(id) => Some(Named::Enum(self.types.base(id))),
                _ => ty.class().map(|id| Named::Class(self.types.base(id))),
            };
            if !is_global || target.is_some_and(|target| self.is_hidden(target)) {
                return;
            }
        } else if !self.is_public_body(outer) || self.is_hidden(Named::Class(id)) {
            return;
        }
        let has_private = class.kind != ClassKind::Error && !info.is_config();
        let public = Public {
            what: &title,
            advice: MARK,
        };
        if let Some(parent) = &class.parent {
            self.check_public_path(outer, parent, public);
        }
        for ty in &class.parent_args {
            self.check_public(outer, ty, public);
        }
        for include in &class.includes {
            // It can be from an `extend`, then the types are looked up there.
            let from = self.outsider(include.mixin.span.start);
            let outer = from.map_or(outer, |id| {
                let scope = self.classes[id].scope;
                self.scopes[scope].outer.unwrap_or(Scope::FILE)
            });
            self.check_public_path(outer, &include.mixin, public);
            for ty in &include.args {
                self.check_public(outer, ty, public);
            }
        }
        for field in &class.fields {
            if !matches!(field.mark, Some((Mark::Private, _))) {
                let what = &format!("field `{}` of {title}", field.name);
                let advice = if has_private {
                    "make the field `private`"
                } else {
                    ""
                };
                self.check_public(scope, &field.ty, Public { what, advice });
            }
        }
        for method in &class.methods {
            if method.private.is_none() && self.internal_at(method.span).is_none() {
                let word = if method.is_abstract {
                    "abstract method"
                } else {
                    "method"
                };
                let scope = self.method_scope(id, &method.def);
                self.check_public_def(scope, word, &method.def);
            }
        }
    }

    /// `word` is "function", "method" or "abstract method".
    fn check_public_def(&mut self, scope: ScopeId, word: &str, def: &Def) {
        let what = &format!("{word} `{}`", def.name);
        // `internal` cannot stand before `abstract def`.
        let advice = if word == "abstract method" { "" } else { MARK };
        let public = Public { what, advice };
        let params = def.params.iter().filter_map(|param| param.ty.as_ref());
        for ty in params.chain(&def.result).chain(&def.raises) {
            self.check_public(scope, ty, public);
        }
    }

    /// `scope` is the body the type is written in.
    fn check_public(&mut self, scope: ScopeId, ty: &Type, public: Public) {
        match &ty.kind {
            TypeKind::Nil => {}
            TypeKind::Optional(ty) => self.check_public(scope, ty, public),
            TypeKind::Tuple(parts) => {
                for ty in parts {
                    self.check_public(scope, ty, public);
                }
            }
            TypeKind::Function {
                params,
                result,
                raises,
            } => {
                for ty in params.iter().chain([&**result]).chain(raises) {
                    self.check_public(scope, ty, public);
                }
            }
            TypeKind::Named { path, args } => {
                self.check_public_name(scope, path, ty.span, public);
                for ty in args {
                    self.check_public(scope, ty, public);
                }
            }
        }
    }

    fn check_public_path(&mut self, scope: ScopeId, path: &TypePath, public: Public) {
        self.check_public_name(scope, &path.path, path.span, public);
    }

    fn check_public_name(&mut self, scope: ScopeId, path: &[String], span: Span, public: Public) {
        if let Some(named) = self.find_type(scope, path)
            && self.is_own_hidden(scope, named)
        {
            self.exposes(span, named, public);
        }
    }

    /// Whether this type is `internal` in the package of the code in this body. A type that stands
    /// directly in a file is not a part of any package, so it matters only for a module that names
    /// it.
    fn is_own_hidden(&self, scope: ScopeId, named: Named) -> bool {
        let in_module = |scope| self.in_module(scope);
        self.is_hidden(named)
            && self.closed_name(scope, named).is_none()
            && (in_module(scope) || self.body_with(named).is_some_and(in_module))
    }

    /// The error stands in dynamic files too: it is about names, not about types.
    fn exposes(&mut self, span: Span, named: Named, public: Public) {
        let name = self.name_of(named);
        let Public { what, advice } = public;
        let or = if advice.is_empty() { "" } else { " or " };
        let message =
            format!("`{name}` is `internal`, but {what} is public: {advice}{or}take a public type");
        self.type_errors.push(Error { span, message });
    }
}

impl Builder<'_> {
    /// The error if this code does not see the function `name` of the module.
    pub fn closed_function(
        &self,
        module: &str,
        name: &str,
        signature: &Signature,
    ) -> Option<String> {
        let owner = signature.internal.as_ref();
        let owner = owner.filter(|owner| **owner != self.package())?;
        let only = owner.only();
        Some(format!("`{module}.{name}` is `internal`, {only}"))
    }
}
