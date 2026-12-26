//! Names in the bodies of a file, modules, classes and structs: who declared what and where to look
//! a name up.

use std::collections::HashMap;
use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Class, ClassKind, Enum, Expr, ExprKind, Module};
use dzyga_syntax::names::{ANYWHERE, LANGUAGE, is_root};

use super::classes::BUILTIN_TYPES;
use super::config::{DZYGA, DZYGA_NOT_A_VALUE, ENV, ENV_NOT_A_VALUE, NOT_IN_MACRO};
use super::enums::EnumInfo;
use super::kernel::KERNEL;
use super::library::is_library;
use super::log::NOT_A_VALUE;
use super::macros::NO_FILE;
use super::tables::no_assignment;
use super::type_names::TypeNameId;
use super::typing::ConstCode;
use super::{BUILTINS, Context, Item, Signature};
use crate::names::EVENTS;
use crate::{ClassId, ConstId, Constant, EnumId, FuncId, Program, Ty};

pub type ScopeId = usize;

/// A constant with such a name would confuse: `Set[0]` creates a `Set`, `Range` is a type, and
/// `Error` is any error.
pub const TAKEN_CONSTANTS: &[&str] = &["Hash", "Set", "Range", "Error"];

/// The constant with the program arguments.
pub const ARGS: &str = "ARGS";

/// A body with names: a file, a module, a class, a struct or an `error`.
#[derive(Clone)]
pub struct Scope {
    /// The body around, a file has none.
    pub outer: Option<ScopeId>,
    /// Set for the body of a class, a struct and an `error`.
    pub class: Option<ClassId>,
    /// Full name: `Shop::Item`. Empty for a file.
    pub name: Rc<str>,
    /// Functions of a file or a module. `def self.` lie in the class description.
    pub functions: HashMap<String, Rc<Signature>>,
    /// Where they are declared.
    function_places: HashMap<String, Span>,
    /// Set for a module: the names of all its parts. One file has only one part.
    pub parts: Vec<Span>,
    /// Capitalized names and the places where they are declared.
    names: HashMap<String, (Named, Span)>,
}

/// What stands behind a capitalized name.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Named {
    Const(ConstId),
    Class(ClassId),
    Enum(EnumId),
    Module(ScopeId),
    /// `shared Sessions : Table(String, User)`
    Table(ConstId),
    /// `supervisor Root`
    Root,
    /// `type Rows = Array(Int)`
    TypeName(TypeNameId),
}

/// Why a name was not found.
pub enum Missing {
    Error(String),
    /// The error has already been reported: the class has a wrong parent.
    Told,
    /// First the parent of this class must be found.
    Parent(ClassId),
}

/// A constant from the body of a module or a class: its value is a separate function.
#[derive(Clone, Copy)]
pub struct BodyConst {
    pub id: ConstId,
    pub scope: ScopeId,
    pub func: FuncId,
    /// The whole assignment.
    pub span: Span,
    /// It is not a constant but a `single actor` that starts in this place.
    pub single: Option<ClassId>,
}

impl Scope {
    pub const FILE: ScopeId = 0;

    pub fn new(outer: Option<ScopeId>, class: Option<ClassId>, name: Rc<str>) -> Self {
        Self {
            outer,
            class,
            name,
            functions: HashMap::new(),
            function_places: HashMap::new(),
            parts: Vec::new(),
            names: HashMap::new(),
        }
    }

    /// The full name of what is declared in this body.
    pub fn full_name(&self, name: &str) -> String {
        if self.name.is_empty() {
            name.to_string()
        } else {
            format!("{}::{name}", self.name)
        }
    }

    /// Capitalized names of this body.
    pub fn own_names(&self) -> impl Iterator<Item = &str> {
        self.names.keys().map(String::as_str)
    }

    pub fn own(&self, name: &str) -> Option<Named> {
        self.names.get(name).map(|(named, _)| *named)
    }
}

impl Context {
    pub fn scope_mut(&mut self, scope: ScopeId) -> &mut Scope {
        // A copy is needed only if the console state before this input has this body too.
        Rc::make_mut(&mut self.scopes[scope])
    }

    /// Whether it was declared before the current console input: such a name can be declared again.
    pub fn is_old(&self, span: Span) -> bool {
        span.start < self.input
    }

    // Declaration

    /// Collects everything from this body and the bodies inside it. Function numbers are given out
    /// in the order of `items`.
    pub fn collect_body<'a>(
        &mut self,
        scope: ScopeId,
        body: &'a [Expr],
        items: &mut Vec<Item<'a>>,
        next_id: &mut FuncId,
    ) {
        for statement in body {
            match &statement.kind {
                ExprKind::Def(def) => {
                    items.push(Item::Def(scope, def));
                    self.note_own_check(&def.name, statement.span);
                    let signature = self.signature(def, statement.span, next_id);
                    if scope == Scope::FILE && BUILTINS.contains(&def.name.as_str()) {
                        let message = format!(
                            "`{}` is a built-in function, choose another name for yours",
                            def.name
                        );
                        self.error(statement.span, message);
                    }
                    let known = self.scopes[scope].function_places.get(&def.name);
                    let known = known.copied().filter(|known| !self.is_old(*known));
                    if let Some(known) = known {
                        let message = format!("function `{}` already exists", def.name);
                        self.repeated(statement.span, message, known);
                    } else {
                        let scope = self.scope_mut(scope);
                        let place = statement.span;
                        scope.function_places.insert(def.name.clone(), place);
                        let signature = Rc::new(signature);
                        scope.functions.insert(def.name.clone(), signature);
                    }
                }
                ExprKind::Class(class) => {
                    self.note_closed(Named::Class(self.classes.len()), statement.span);
                    self.collect_nested(scope, class, items, next_id);
                }
                ExprKind::Enum(declared) => {
                    self.note_closed(Named::Enum(self.enums.len()), statement.span);
                    self.collect_enum(scope, declared, items);
                }
                ExprKind::Module(module) => {
                    let inner = self.collect_module(scope, module, statement.span);
                    self.collect_body(inner, &module.body, items, next_id);
                }
                ExprKind::Assign {
                    target, ty, value, ..
                } => {
                    let ExprKind::Const(name) = &target.kind else {
                        continue;
                    };
                    if TAKEN_CONSTANTS.contains(&name.as_str()) {
                        let message = format!(
                            "`{name}` is a built-in type, choose another name for the constant"
                        );
                        self.error(target.span, message);
                    }
                    self.check_args(name, target.span, "the constant");
                    let id = self.constants.len();
                    self.constants.push(Constant {
                        name: self.scopes[scope].full_name(name),
                        span: Some(statement.span),
                        // In the file being run the value appears when the run gets to the place.
                        func: (!self.in_main).then_some(*next_id),
                        // The first read or the assignment itself will tell.
                        ty: Ty::Never,
                        is_shared: false,
                    });
                    let code = ConstCode {
                        scope,
                        ty: ty.as_deref().cloned(),
                        value: (**value).clone(),
                    };
                    self.constant_code.insert(id, Rc::new(code));
                    self.declare(scope, name, Named::Const(id), statement.span);
                    // A constant of the file being run is computed right in its place.
                    if scope != Scope::FILE || !self.in_main {
                        items.push(Item::Const(scope, id, ty.as_deref(), value));
                        self.body_constants.push(BodyConst {
                            id,
                            scope,
                            func: *next_id,
                            span: statement.span,
                            single: None,
                        });
                        *next_id += 1;
                    }
                }
                ExprKind::Test(test) => {
                    self.collect_stubs(&test.stubs, items, next_id);
                    items.push(Item::Test(*next_id, test, statement.span));
                    *next_id += 1;
                }
                ExprKind::TestSetup(setup) => {
                    self.collect_setup(setup, statement.span, items, next_id);
                }
                ExprKind::Extend(extend) => {
                    self.collect_extend(extend, statement.span, items, next_id);
                }
                ExprKind::Use(name) => self.collect_use(name),
                ExprKind::Decorator(decorator) => {
                    self.collect_decorator(scope, decorator, statement.span);
                }
                ExprKind::Group(group) => {
                    self.collect_group(group, None, items, next_id);
                }
                ExprKind::Matcher(matcher) => self.collect_matcher(matcher),
                ExprKind::Config(config) => self.collect_config(scope, config, items, next_id),
                ExprKind::Factory(factory) => {
                    self.factories.texts.push(Rc::new((**factory).clone()))
                }
                ExprKind::Table(table) => self.collect_table(scope, table, items),
                ExprKind::Supervisor(supervisor) => {
                    self.collect_supervisor(supervisor, items, next_id);
                }
                ExprKind::TypeName(one) => {
                    self.collect_type_name(scope, one, statement.span, items);
                }
                ExprKind::OnError(def) => self.collect_on_error(def, items, next_id),
                _ => {}
            }
        }
    }

    fn collect_nested<'a>(
        &mut self,
        outer: ScopeId,
        class: &'a Class,
        items: &mut Vec<Item<'a>>,
        next_id: &mut FuncId,
    ) {
        self.check_type_name(&class.name, class.name_span, accusative(class.kind));
        let id = self.classes.len();
        let scope = self.scopes.len();
        let name: Rc<str> = self.scopes[outer].full_name(&class.name).into();
        items.push(Item::Class(id, class));
        for method in &class.methods {
            self.note_own_check(&method.def.name, class.name_span);
        }
        let inner = Scope::new(Some(outer), Some(id), name.clone());
        self.scopes.push(Rc::new(inner));
        self.collect_class(class, name, scope, next_id);
        self.declare(outer, &class.name, Named::Class(id), class.name_span);
        if let Some(single) = class.single {
            self.collect_single(id, single, class.name_span);
        }
        self.collect_body(scope, &class.items, items, next_id);
    }

    fn collect_enum<'a>(&mut self, scope: ScopeId, declared: &'a Enum, items: &mut Vec<Item<'a>>) {
        self.check_type_name(&declared.name, declared.name_span, "the `enum`");
        let id = self.enums.len();
        let name = self.scopes[scope].full_name(&declared.name);
        let is_dynamic = self.is_dynamic(declared.name_span);
        self.enums
            .own_mut()
            .push(Rc::new(EnumInfo::new(declared, name, scope, is_dynamic)));
        let params = self.declare_params(Ty::Enum(id), &declared.params);
        self.enum_mut(id).about.params = params;
        items.push(Item::Enum(id, declared));
        self.declare(scope, &declared.name, Named::Enum(id), declared.name_span);
    }

    /// A module with the same name from another file is the same module.
    fn collect_module(&mut self, outer: ScopeId, module: &Module, place: Span) -> ScopeId {
        self.check_type_name(&module.name, module.name_span, "the module");
        let is_spin = self.is_name_of_spin(outer, &module.name);
        if !is_spin && let Some(Named::Module(known)) = self.scopes[outer].own(&module.name) {
            let mut parts = self.scopes[known].parts.iter();
            if !parts.any(|part| self.same_file(*part, module.name_span)) {
                self.check_parts(known, module, place);
                self.scope_mut(known).parts.push(module.name_span);
                // In this input the name is already taken, although the module is the old one.
                if self.input > 0 {
                    let place = (Named::Module(known), module.name_span);
                    let names = &mut self.scope_mut(outer).names;
                    names.insert(module.name.clone(), place);
                }
                return known;
            }
        }
        let scope = self.scopes.len();
        let name = self.scopes[outer].full_name(&module.name).into();
        let mut inner = Scope::new(Some(outer), None, name);
        inner.parts.push(module.name_span);
        self.scopes.push(Rc::new(inner));
        self.note_closed(Named::Module(scope), place);
        self.declare(outer, &module.name, Named::Module(scope), module.name_span);
        scope
    }

    pub fn check_type_name(&mut self, name: &str, span: Span, what: &str) {
        if BUILTIN_TYPES.contains(&name) {
            let message = format!("`{name}` is a built-in type, choose another name for {what}");
            self.error(span, message);
        }
        self.check_args(name, span, what);
        self.check_rust_error(name, span);
    }

    /// The names `ARGS` and `Kernel` are taken in any body.
    pub fn check_args(&mut self, name: &str, span: Span, what: &str) {
        if name == ARGS {
            let message =
                format!("`ARGS` is the program arguments, choose another name for {what}");
            self.error(span, message);
        }
        if name == KERNEL {
            let message = format!(
                "`Kernel` is the built-in functions of the language, choose another name for {what}"
            );
            self.error(span, message);
        }
    }

    /// The first declaration of a name stays, the second one is reported as an error.
    pub fn declare(&mut self, scope: ScopeId, name: &str, new: Named, span: Span) {
        if self.is_name_of_spin(scope, name) {
            let spin = self.spins.iter().find(|spin| spin.module == name);
            let spin = &spin.expect("it was just found").name;
            let message = format!("`{name}` is the module of spin `{spin}`, choose another name");
            self.error(span, message);
            return;
        }
        let known = self.scopes[scope].names.get(name).copied();
        let Some((known, known_span)) = known.filter(|(_, span)| !self.is_old(*span)) else {
            let names = &mut self.scope_mut(scope).names;
            names.insert(name.to_string(), (new, span));
            return;
        };
        let constant =
            |what| format!("`{name}` is already a constant, choose another name for {what}");
        let (at, message) = match (known, new) {
            (Named::Const(_), Named::Const(_)) => {
                let message = format!("constant `{name}` already exists, it cannot be changed");
                (span, message)
            }
            (Named::Table(_), Named::Const(_)) => (span, no_assignment(name)),
            // It is the type that gets another name, even if the constant is below.
            (_, Named::Const(_)) => (known_span, constant(self.accusative(known))),
            (Named::Const(_), _) => (span, constant(self.accusative(new))),
            (Named::Class(id), _) => {
                let what = match self.classes[id].kind {
                    ClassKind::Class => "class",
                    ClassKind::Struct => "struct",
                    ClassKind::Error => "error",
                    ClassKind::Mixin => "mixin",
                    ClassKind::Actor => "actor",
                };
                (span, format!("{what} `{name}` already exists"))
            }
            (Named::Enum(_), _) => (span, format!("`enum` `{name}` already exists")),
            (Named::Module(_), _) => (span, format!("module `{name}` already exists")),
            (Named::Table(_), _) => (span, format!("shared table `{name}` already exists")),
            (Named::Root, _) => (span, format!("supervisor `{name}` already exists")),
            (Named::TypeName(_), _) => (span, format!("type `{name}` already exists")),
        };
        let other = if at == span { known_span } else { span };
        self.repeated(at, message, other);
    }

    /// The error about a repeated name. If the other declaration is in another file, names it too.
    pub fn repeated(&mut self, span: Span, message: String, other: Span) {
        if !self.same_file(span, other) {
            self.other_places.push((self.errors.len(), other));
        }
        self.error(span, message);
    }

    /// For the advice: choose another name for the class.
    fn accusative(&self, named: Named) -> &'static str {
        match named {
            Named::Const(_) => "the constant",
            Named::Class(id) => accusative(self.classes[id].kind),
            Named::Enum(_) => "the `enum`",
            Named::Module(_) => "the module",
            Named::Table(_) => "the shared table",
            Named::Root => "the supervisor",
            Named::TypeName(_) => "the type",
        }
    }

    // Spins

    /// Bodies for the files of spins.
    pub fn collect_spins(&mut self) {
        for _ in 0..self.spins.len() {
            self.spin_scopes.push(self.scopes.len());
            self.scopes.push(Rc::new(Scope::new(None, None, "".into())));
        }
    }

    /// When all modules are known, the project and every spin see the ones they need.
    pub fn link_spins(&mut self) {
        let users = self.spins.iter().map(|spin| spin.uses.clone());
        let users: Vec<Vec<usize>> = users.collect();
        let mut users: Vec<(ScopeId, Vec<usize>)> =
            self.spin_scopes.iter().copied().zip(users).collect();
        users.push((Scope::FILE, self.spin_uses.clone()));
        for (scope, uses) in users {
            for spin in uses {
                let name = self.spins[spin].module.clone();
                let from = &self.scopes[self.spin_scopes[spin]].names;
                // Without the module there is an error already.
                if let Some(module) = from.get(&name).copied() {
                    self.scope_mut(scope).names.insert(name, module);
                }
            }
        }
    }

    /// Nothing in the project can be called like a module of a spin, even of a spin that only
    /// another spin needs: two different types would have one name in errors.
    fn is_name_of_spin(&self, scope: ScopeId, name: &str) -> bool {
        scope == Scope::FILE && self.spins.iter().any(|spin| spin.module == name)
    }

    /// The spin of the code in this place.
    pub fn spin_at(&self, span: Span) -> Option<usize> {
        if self.spins.is_empty() || is_library(span) {
            return None;
        }
        // Inputs of the console are not in the list, the last file is the one of the project.
        let file = self.files.partition_point(|start| *start <= span.start);
        *self.file_spins.get(file.checked_sub(1)?)?
    }

    /// The body with everything that code in this place can see without a module.
    pub fn top_at(&self, span: Span) -> ScopeId {
        self.spin_at(span)
            .map_or(Scope::FILE, |spin| self.spin_scopes[spin])
    }

    /// The same for code in this body.
    pub fn top(&self, scope: ScopeId) -> ScopeId {
        let library = self.scopes[Scope::FILE].outer;
        let mut top = scope;
        while let Some(outer) = self.scopes[top]
            .outer
            .filter(|outer| Some(*outer) != library)
        {
            top = outer;
        }
        top
    }

    /// The error about a module that is in the program but not in the `Spinfile` of this code.
    fn hidden_spin(&self, scope: ScopeId, name: &str) -> Option<String> {
        let spin = self.spins.iter().find(|spin| spin.module == name)?;
        let top = self.top(scope);
        let user = self.spin_scopes.iter().position(|scope| *scope == top);
        let place = user.map_or("`Spinfile`".to_string(), |user| {
            format!("the `Spinfile` of `{}`", self.spins[user].name)
        });
        Some(format!(
            "there is no `{name}` here: to use the spin `{0}`, add `spin \"{0}\"` to {place}",
            spin.name
        ))
    }

    // Lookup

    /// A name in this body and the bodies around. Does not look at class ancestors.
    fn find_around(&self, scope: Option<ScopeId>, name: &str) -> Option<Named> {
        let next = |scope: &ScopeId| self.scopes[*scope].outer;
        let mut around = std::iter::successors(scope, next);
        let found = around.find_map(|scope| self.scopes[scope].own(name));
        let found = found.or_else(|| (name == ARGS).then_some(Named::Const(Program::ARGS)));
        if found.is_none() {
            self.want_from_library(name);
        }
        found
    }

    /// A name by the rules of code written right in this body: the body itself, the ancestors of
    /// its class, the bodies around.
    pub fn find(&self, scope: ScopeId, name: &str) -> Option<Named> {
        let inside = match self.scopes[scope].class {
            Some(class) => self.find_in_class(class, name, &|id| Ok(self.classes[id].parent)),
            None => Ok(self.scopes[scope].own(name)),
        };
        let inside = inside.ok().flatten();
        // An `internal` name of another package must not hide the names around the class.
        let is_closed = |found: &Named| self.closed_name(scope, *found).is_some();
        let (closed, open) = match inside {
            Some(found) if is_closed(&found) => (inside, None),
            _ => (None, inside),
        };
        let around = open.or_else(|| self.find_around(self.scopes[scope].outer, name));
        around.or(closed)
    }

    /// A name from the body of a class or its ancestors.
    fn find_in_class(
        &self,
        class: ClassId,
        name: &str,
        parent: &dyn Fn(ClassId) -> Result<Option<ClassId>, Missing>,
    ) -> Result<Option<Named>, Missing> {
        let mut next = Some(class);
        // Classes may inherit each other in a circle, `inherit` will report that.
        for _ in 0..self.classes.len() {
            let Some(id) = next else {
                return Ok(None);
            };
            if let Some(found) = self.scopes[self.classes[id].scope].own(name) {
                return Ok(Some(found));
            }
            if self.classes[id].broken {
                return Err(Missing::Told);
            }
            next = parent(id)?;
        }
        if next.is_some() {
            return Err(Missing::Told);
        }
        Ok(None)
    }

    /// The other names of a path: each one only inside the previous one. `user` is the body with the
    /// path: it may not see some of them.
    fn follow(
        &self,
        user: ScopeId,
        first: Named,
        rest: &[&str],
        parent: &dyn Fn(ClassId) -> Result<Option<ClassId>, Missing>,
    ) -> Result<Named, Missing> {
        let open = |found| match (self.closed_name(user, found), found) {
            (Some(message), _) => Err(Missing::Error(message)),
            (None, Named::TypeName(id)) if self.type_names[id].is_wrong => Err(Missing::Told),
            (None, _) => Ok(found),
        };
        let mut found = open(first)?;
        for name in rest {
            let (next, what) = match found {
                Named::Const(id) => {
                    let name = &self.constants[id].name;
                    let message = format!("`{name}` is a constant, it cannot have `::` after it");
                    return Err(Missing::Error(message));
                }
                Named::Table(id) => {
                    let name = &self.constants[id].name;
                    let message =
                        format!("`{name}` is a shared table, it cannot have `::` after it");
                    return Err(Missing::Error(message));
                }
                Named::Root => {
                    let message = "`Root` is a supervisor, it cannot have `::` after it";
                    return Err(Missing::Error(message.into()));
                }
                Named::Enum(id) => {
                    let name = &self.enums[id].about.name;
                    let message = format!("`{name}` is an `enum`, it cannot have `::` after it");
                    return Err(Missing::Error(message));
                }
                Named::TypeName(id) => return Err(Missing::Error(self.not_a_name(id))),
                Named::Class(id) => {
                    let next = self.find_in_class(id, name, parent)?;
                    let what = match self.classes[id].kind {
                        ClassKind::Class => "class",
                        ClassKind::Struct => "struct",
                        ClassKind::Error => "error",
                        ClassKind::Mixin => "mixin",
                        ClassKind::Actor => "actor",
                    };
                    (next, format!("{what} `{}`", self.classes[id].name))
                }
                Named::Module(scope) => {
                    let scope = &self.scopes[scope];
                    (scope.own(name), format!("module `{}`", scope.name))
                }
            };
            let missing = || Missing::Error(format!("there is no name `{name}` in {what}"));
            found = open(next.ok_or_else(missing)?)?;
        }
        Ok(found)
    }

    /// Where to look a path from code in this body up and its names. `::Http` has an empty name
    /// first.
    fn start_of<'p, 'n>(&self, scope: ScopeId, path: &'p [&'n str]) -> (ScopeId, &'p [&'n str]) {
        match path {
            ["", rest @ ..] => (self.top(scope), rest),
            [ANYWHERE, rest @ ..] => {
                let module = rest.first().copied().unwrap_or_default();
                let spin = self.spins.iter().position(|spin| spin.module == module);
                (
                    spin.map_or(Scope::FILE, |spin| self.spin_scopes[spin]),
                    rest,
                )
            }
            // Without the library there is nothing around the file.
            [LANGUAGE, rest @ ..] => (self.scopes[Scope::FILE].outer.unwrap_or(Scope::FILE), rest),
            _ => (scope, path),
        }
    }

    /// Adds `::Http::Client` to the error if it is what the code wanted: the closest `Http`, `near`,
    /// has no such name.
    fn advised(&self, missing: Missing, scope: ScopeId, near: Named, path: &[&str]) -> Missing {
        let Missing::Error(message) = missing else {
            return missing;
        };
        let top = self.scopes[self.top(scope)].own(path[0]);
        let is_there = top.is_some_and(|top| {
            let parent = |id: ClassId| Ok(self.classes[id].parent);
            top != near && self.follow(scope, top, &path[1..], &parent).is_ok()
        });
        Missing::Error(if is_there {
            format!("{message}, maybe you meant `::{}`", path.join("::"))
        } else {
            message
        })
    }

    /// The same advice for a function: `::Http.get`. `path` is what stands before the dot.
    pub fn function_from_top(
        &self,
        scope: ScopeId,
        near: Named,
        path: &[&str],
        name: &str,
    ) -> Option<String> {
        let top = self.find_path(self.top(scope), path).ok()?;
        let is_there = match top {
            Named::Module(scope) => self.scopes[scope].functions.contains_key(name),
            Named::Class(id) => {
                let class = &self.classes[id];
                name == class.maker() || class.stubbed_method(name).is_some()
            }
            _ => false,
        };
        (top != near && !is_root(path[0]) && is_there)
            .then(|| format!(", maybe you meant `::{}.{name}`", path.join("::")))
    }

    /// Whether this is the name of the language, `Log` or `::Log`, and not something that the
    /// program calls so.
    pub fn is_builtin(&self, scope: ScopeId, expr: &Expr, name: &str) -> bool {
        let path = path_names(expr);
        let path = path.filter(|path| match path[..] {
            [one] => one == name,
            [root, one] => is_root(root) && one == name,
            _ => false,
        });
        path.is_some_and(|path| matches!(self.find_path(scope, &path), Err(Missing::Error(_))))
    }

    /// A path from code written in this body.
    pub fn find_path(&self, scope: ScopeId, path: &[&str]) -> Result<Named, Missing> {
        let written = path;
        // The code may see less than the place where its path starts.
        let user = scope;
        let (scope, path) = self.start_of(scope, written);
        if path.is_empty() {
            return Ok(Named::Module(Scope::FILE));
        }
        let from_top = written.len() > path.len();
        let (first, rest) = path.split_first().expect("a path has at least one name");
        let Some(found) = self.find(scope, first) else {
            return Err(Missing::Error(if rest.is_empty() && *first == "Hash" {
                "`Hash` is a built-in type, create it like this: `{\"a\" => 1}`, an empty one: `{}`"
                    .into()
            } else if rest.is_empty() && *first == "Set" {
                "`Set` is a built-in type, create it like this: `Set[1, 2]`, an empty one: `Set[]`"
                    .into()
            } else if rest.is_empty() && *first == "Range" {
                "`Range` is a built-in type, create it like this: `1..3`, without an end: `1..`"
                    .into()
            } else if rest.is_empty() && *first == "Error" {
                "`Error` is any error, it cannot be created. Declare your own, for example \
                 `error NotFound`, and create `NotFound.new(...)`"
                    .into()
            } else if *first == KERNEL {
                super::kernel::NOT_A_VALUE.into()
            } else if rest.is_empty() && *first == "Log" {
                NOT_A_VALUE.into()
            } else if rest.is_empty() && *first == EVENTS {
                super::timers::NOT_A_VALUE.into()
            } else if rest.is_empty() && *first == "Root" {
                super::supervisors::NOT_A_VALUE.into()
            } else if *first == ENV {
                if self.in_macro {
                    NOT_IN_MACRO.into()
                } else {
                    ENV_NOT_A_VALUE.into()
                }
            } else if *first == DZYGA {
                if self.in_macro {
                    NOT_IN_MACRO.into()
                } else {
                    DZYGA_NOT_A_VALUE.into()
                }
            } else if rest.is_empty() && *first == "JSON" {
                super::json::NOT_A_VALUE.into()
            } else if *first == "File" {
                if self.in_macro {
                    NO_FILE.into()
                } else {
                    "not supported yet: `File`, only macros can read files".into()
                }
            } else if let Some(advice) = self.hidden_spin(scope, first) {
                advice
            } else if from_top {
                format!("there is no name `{first}` at the top, directly in a file")
            } else if rest.is_empty() {
                format!("there is no constant `{first}`")
            } else {
                format!("there is no module or class `{first}`")
            }));
        };
        let named = self.follow(user, found, rest, &|id| Ok(self.classes[id].parent));
        named.map_err(|missing| self.advised(missing, scope, found, written))
    }

    /// The error if some name of this path is `internal` in another package.
    pub fn closed_in_path(&self, scope: ScopeId, path: &[&str]) -> Option<String> {
        let user = scope;
        let (scope, path) = self.start_of(scope, path);
        let mut found = self.find(scope, path.first()?)?;
        let parent = |id: ClassId| Ok(self.classes[id].parent);
        for name in &path[1..] {
            if let Some(message) = self.closed_name(user, found) {
                return Some(message);
            }
            found = match found {
                Named::Class(id) => self.find_in_class(id, name, &parent).ok()??,
                Named::Module(scope) => self.scopes[scope].own(name)?,
                _ => return None,
            };
        }
        self.closed_name(user, found)
    }

    /// The class, struct, `error` or `enum` that the type names.
    pub fn find_type(&self, scope: ScopeId, path: &[String]) -> Option<Named> {
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        match self.find_path(scope, &path) {
            Ok(found @ (Named::Class(_) | Named::Enum(_))) => Some(found),
            _ => None,
        }
    }

    /// Names of types that code in this body sees without `::`.
    pub fn type_names(&self, scope: ScopeId) -> Vec<String> {
        let next = |scope: &ScopeId| self.scopes[*scope].outer;
        let around = std::iter::successors(Some(scope), next);
        let names = around.flat_map(|scope| &self.scopes[scope].names);
        let types = names.filter(|(_, (named, _))| {
            matches!(named, Named::Class(_) | Named::Enum(_) | Named::TypeName(_))
        });
        let mut names: Vec<String> = types.map(|(name, _)| name.clone()).collect();
        names.sort_unstable();
        names
    }

    /// The parent written for a class. Looked up around the class, not in the class itself.
    pub fn find_parent(
        &self,
        class: ClassId,
        path: &[String],
        parent: &dyn Fn(ClassId) -> Result<Option<ClassId>, Missing>,
    ) -> Result<ClassId, Missing> {
        let written: Vec<&str> = path.iter().map(String::as_str).collect();
        let error = |message| Err(Missing::Error(message));
        let user = self.scopes[self.classes[class].scope].outer;
        let user = user.unwrap_or(Scope::FILE);
        let (outer, path) = self.start_of(user, &written);
        let first = path[0];
        let kind = self.classes[class].kind;
        let (word, only) = match kind {
            ClassKind::Error => ("error", "an error can only inherit from another error"),
            _ => ("class", "only a class can be inherited from"),
        };
        if BUILTIN_TYPES.contains(&first) {
            return error(format!("`{first}` is a built-in type, {only}"));
        }
        let Some(found) = self.find_around(Some(outer), first) else {
            return error(if let Some(advice) = self.hidden_spin(outer, first) {
                advice
            } else if written.len() > path.len() {
                format!("there is no name `{first}` at the top, directly in a file")
            } else if path.len() == 1 {
                format!("there is no {word} `{first}`")
            } else {
                format!("there is no module or class `{first}`")
            });
        };
        let named = self.follow(user, found, &path[1..], parent);
        let named = named.map_err(|missing| self.advised(missing, outer, found, &written))?;
        let what = match self.class_behind(named) {
            Named::TypeName(id) => return error(self.not_a_name(id)),
            Named::Class(id)
                if kind == ClassKind::Error
                    && self.is_miss(id)
                    && Some(outer) != self.scopes[Scope::FILE].outer =>
            {
                let name = path.join("::");
                return error(format!(
                    "`{name}` is raised by the language itself when an actor does not answer, it \
                     cannot be inherited from"
                ));
            }
            Named::Class(id) if self.classes[id].kind == kind => return Ok(id),
            named => self.with_article(named),
        };
        let name = written.join("::");
        if what == "a mixin" && kind != ClassKind::Error {
            return error(format!(
                "`{name}` is a mixin, not a class. Write `include {name}` inside the class"
            ));
        }
        error(format!("`{name}` is {what}, {only}"))
    }

    /// The mixin from `include` in a type. Looked up around the type, like a parent. `outside` is
    /// set for an `include` from an `extend`: that one is always right in a file, and this is the
    /// body of the file.
    pub fn find_mixin(
        &self,
        class: ClassId,
        path: &[String],
        outside: Option<ScopeId>,
    ) -> Result<ClassId, Missing> {
        let written: Vec<&str> = path.iter().map(String::as_str).collect();
        let name = written.join("::");
        let scope = self.classes[class].scope;
        let outer = match self.scopes[scope].outer {
            // Groups of tests are written right in the file.
            _ if scope == Scope::FILE => None,
            around => outside.or(around),
        };
        let user = outer.unwrap_or(Scope::FILE);
        let (outer, path) = self.start_of(user, &written);
        let first = path[0];
        let what = match self.find_around(Some(outer), first) {
            Some(found) => {
                let parent = |id: ClassId| Ok(self.classes[id].parent);
                let named = self.follow(user, found, &path[1..], &parent);
                let named =
                    named.map_err(|missing| self.advised(missing, outer, found, &written))?;
                match self.class_behind(named) {
                    Named::TypeName(id) => return Err(Missing::Error(self.not_a_name(id))),
                    Named::Class(id) if self.classes[id].kind == ClassKind::Mixin => return Ok(id),
                    named => self.with_article(named),
                }
            }
            None if BUILTIN_TYPES.contains(&first) => "a built-in type",
            None => {
                return Err(Missing::Error(
                    if let Some(advice) = self.hidden_spin(outer, first) {
                        advice
                    } else if written.len() > path.len() {
                        format!("there is no name `{first}` at the top, directly in a file")
                    } else if path.len() == 1 {
                        format!("there is no mixin `{first}`")
                    } else {
                        format!("there is no module `{first}`")
                    },
                ));
            }
        };
        Err(Missing::Error(format!(
            "`{name}` is {what}, only a mixin can be included"
        )))
    }

    /// What this name is, for an error.
    pub fn with_article(&self, named: Named) -> &'static str {
        match named {
            Named::Class(id) => with_article(self.classes[id].kind),
            Named::Enum(_) => "an `enum`",
            Named::Module(_) => "a module",
            Named::Const(id) if self.is_config(id) => "a `config`",
            Named::Const(_) => "a constant",
            Named::Table(_) => "a shared table",
            Named::Root => "a supervisor",
            Named::TypeName(_) => "a second name of a type",
        }
    }

    /// A function by its bare name: in the modules around, then in the file.
    pub fn function(&self, scope: ScopeId, name: &str) -> Option<Rc<Signature>> {
        let next = |scope: &ScopeId| self.scopes[*scope].outer;
        let mut around = std::iter::successors(Some(scope), next);
        around.find_map(|scope| self.scopes[scope].functions.get(name).cloned())
    }
}

fn accusative(kind: ClassKind) -> &'static str {
    match kind {
        ClassKind::Class => "the class",
        ClassKind::Struct => "the struct",
        ClassKind::Error => "the error",
        ClassKind::Mixin => "the mixin",
        ClassKind::Actor => "the actor",
    }
}

pub fn with_article(kind: ClassKind) -> &'static str {
    match kind {
        ClassKind::Class => "a class",
        ClassKind::Struct => "a struct",
        ClassKind::Error => "an error",
        ClassKind::Mixin => "a mixin",
        ClassKind::Actor => "an actor",
    }
}

/// `Shop` and `Shop::Item`: the names in order. `None` if it is another expression.
pub fn path_names(expr: &Expr) -> Option<Vec<&str>> {
    let mut names = Vec::new();
    let mut next = expr;
    loop {
        match &next.kind {
            ExprKind::Path { scope, name } => {
                names.push(name.as_str());
                next = scope;
            }
            ExprKind::Const(name) => {
                names.push(name);
                names.reverse();
                return Some(names);
            }
            _ => return None,
        }
    }
}
