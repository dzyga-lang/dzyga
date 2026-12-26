//! Names for Tab in the console: what can stand in a place of an input.

use dzyga_syntax::{Keyword, Tree};

use super::classes::BUILTIN_TYPES;
use super::config::{DZYGA, ENV};
use super::console::Console;
use super::debugger::Stopped;
use super::kernel::{FUNCTIONS, KERNEL};
use super::scopes::{ARGS, Named, Scope, ScopeId};
use super::tables::METHODS;
use super::{BUILTINS, Context, library};
use crate::names::EVENTS;
use crate::types::ready_names;
use crate::{Access, ClassId, ClassKind, FuncId, InstrKind, Level, Package, Program, Target, Ty};
use crate::{ir::Class, library_names};

impl Console {
    /// Everything that can be named without a dot, except variables. `stopped` is where the program
    /// has stopped.
    pub fn names(&self, stopped: Option<&Stopped>) -> Vec<String> {
        let cx = self.context();
        let owner = stopped.map(|stopped| stopped.point.owner());
        let scope = owner.as_ref().map_or(Scope::FILE, |owner| owner.scope);
        let mut names: Vec<String> = Vec::new();
        let next = |scope: &ScopeId| cx.scopes[*scope].outer;
        for scope in std::iter::successors(Some(scope), next) {
            names.extend(cx.inside(scope, scope));
            names.extend(cx.scopes[scope].functions.keys().cloned());
        }
        if let Some(class) = owner
            .filter(|owner| owner.object)
            .and_then(|owner| owner.class)
        {
            names.extend(cx.classes[class].bare_names().map(String::from));
        }
        let ready = BUILTINS.iter().chain(BUILTIN_TYPES).copied();
        let ready = ready
            .chain(library::names())
            .chain([ARGS, "Log", EVENTS, "JSON", ENV, DZYGA, KERNEL]);
        let ready = ready.chain(Keyword::ALL.iter().map(|word| word.text()));
        names.extend(ready.map(String::from));
        sorted(names)
    }

    /// What can come after `Shop::Cart.` or, if `is_path`, after `Shop::Cart::`. `None` if this is
    /// not the name of a type or a module.
    pub fn names_of_type(
        &self,
        path: &[&str],
        is_path: bool,
        stopped: Option<&Stopped>,
    ) -> Option<Vec<String>> {
        let cx = self.context();
        let owner = stopped.map(|stopped| stopped.point.owner());
        let scope = owner.as_ref().map_or(Scope::FILE, |owner| owner.scope);
        let class = owner.and_then(|owner| owner.class);
        let package = &cx.package_in(scope);
        if path == [""] {
            // After `::` come the names that are directly in a file.
            let names = is_path.then(|| {
                let ready = BUILTIN_TYPES.iter().copied();
                let ready = ready.chain(["Log", EVENTS, "JSON", ENV, DZYGA]);
                let ready = ready.map(String::from);
                sorted(cx.inside(Scope::FILE, Scope::FILE).chain(ready).collect())
            });
            return names;
        }
        let names: Vec<String> = match cx.find_path(scope, path) {
            Ok(Named::Const(_)) if !is_path => return None,
            // It is a value, so `members` knows its names.
            Ok(Named::Class(id)) if !is_path && cx.classes[id].single.is_some() => return None,
            Ok(Named::Root) if !is_path => vec!["spawn".into()],
            Ok(Named::Class(id)) if !is_path && cx.pool(id).is_some() => {
                let class = &self.program().classes[id];
                let mut names = object_names(class, None, package);
                names.extend(class_names(class, None, package));
                names
            }
            Ok(Named::Table(_)) if !is_path => METHODS.map(String::from).to_vec(),
            Ok(Named::Class(id)) if is_path => cx.inside(cx.classes[id].scope, scope).collect(),
            Ok(Named::Module(id)) if is_path => cx.inside(id, scope).collect(),
            Ok(Named::Class(id)) => class_names(&self.program().classes[id], class, package),
            Ok(Named::Module(id)) => {
                let functions = cx.scopes[id].functions.iter();
                let functions = functions.filter(|(_, one)| is_open(&one.internal, package));
                functions.map(|(name, _)| name.clone()).collect()
            }
            Ok(Named::Enum(id)) if !is_path => {
                let variants = cx.enums[id].about.variants.iter();
                variants.map(|variant| variant.name.to_string()).collect()
            }
            Err(_) if !is_path => match path.strip_prefix(&[""]).unwrap_or(path) {
                ["Log"] => Level::ALL.iter().map(|level| level.name().into()).collect(),
                [EVENTS] => vec!["publish".into()],
                ["JSON"] => vec!["parse".into()],
                [DZYGA] => vec!["env".into()],
                [KERNEL] => FUNCTIONS.iter().map(|name| (*name).into()).collect(),
                ["Root"] => vec!["spawn".into()],
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        Some(sorted(names))
    }

    /// Methods and fields of the value of this expression. The expression is not run. If the value
    /// can be `nil`, they are there only after `?.`: then `is_safe`.
    pub fn members(
        &mut self,
        tree: &Tree,
        is_safe: bool,
        stopped: Option<&mut Stopped>,
    ) -> Vec<String> {
        let class = stopped
            .as_ref()
            .and_then(|stopped| stopped.point.owner().class);
        let mut names = Vec::new();
        self.look(tree, stopped, &mut |_, program, func| {
            names = members(program, func, is_safe, class);
        });
        sorted(names)
    }
}

impl Context {
    /// Types, modules and constants from the text of this body and of the ancestors of its class, that
    /// code in the body `user` sees.
    fn inside(&self, scope: ScopeId, user: ScopeId) -> impl Iterator<Item = String> {
        let class = self.scopes[scope].class;
        let parent = |id: &ClassId| self.classes[*id].parent;
        // A circle of ancestors is an error, and there are no errors in the program already.
        let above = std::iter::successors(class.and_then(|id| parent(&id)), parent);
        let scopes = std::iter::once(scope).chain(above.map(|id| self.classes[id].scope));
        scopes.flat_map(move |scope| {
            let body = &self.scopes[scope];
            let names = body.own_names().filter(move |name| {
                let named = body.own(name).expect("it is its own name");
                self.closed_name(user, named).is_none()
            });
            names.map(String::from)
        })
    }
}

/// The value is what the input shows. `from` is the class whose text has the code.
fn members(program: &Program, func: FuncId, is_safe: bool, from: Option<ClassId>) -> Vec<String> {
    let function = &program.functions[func];
    let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
    let mut shown = instrs.filter_map(|instr| match instr.kind {
        InstrKind::Shown(value) => Some(function.vars[value].ty),
        _ => None,
    });
    let Some(mut ty) = shown.next_back() else {
        return Vec::new();
    };
    if is_safe {
        ty = program.types.without_nil(ty);
    }
    if !ty.is_known() || matches!(ty, Ty::Dynamic | Ty::Param(_) | Ty::Optional(_)) {
        return Vec::new();
    }
    let mut names: Vec<String> = ready_names(ty).into_iter().map(String::from).collect();
    if let Some(id) = ty.class() {
        names.extend(object_names(&program.classes[id], from, &function.package));
    }
    if let Some(target) = Target::of(&program.types, ty) {
        for (id, class) in program.classes.iter().enumerate() {
            let extension = class.extension.as_ref();
            let is_here = extension.is_some_and(|extension| {
                extension.is_visible(function.file) && extension.fits(&program.classes, target)
            });
            let methods = class.methods.iter().filter(|_| is_here);
            let methods = methods.filter(|method| !method.private || from == Some(id));
            let methods = methods.filter(|method| is_open(&method.internal, &function.package));
            names.extend(methods.map(|method| method.name.to_string()));
        }
    }
    names
}

/// Whether the package sees a name with this mark, see `Method::internal`.
fn is_open(internal: &Option<Package>, package: &Package) -> bool {
    internal.as_ref().is_none_or(|owner| owner == package)
}

/// What an object of this class has.
fn object_names(class: &Class, from: Option<ClassId>, package: &Package) -> Vec<String> {
    let sees = |is_private: bool, owner: ClassId| !is_private || from == Some(owner);
    let methods = class.methods.iter();
    let methods = methods.filter(|method| sees(method.private, method.owner));
    let methods = methods.filter(|method| is_open(&method.internal, package));
    let fields = class.fields.iter().filter(|_| !class.is_actor());
    let fields = fields.filter(|field| sees(field.access == Access::Private, field.owner));
    let library = library_names().map(|(name, _)| name);
    let library = library.filter(|name| class.has_library(name));
    let with = (class.is_struct() && !class.is_wrapper).then_some("with");
    methods
        .map(|method| &*method.name)
        .chain(fields.map(|field| &*field.name))
        .chain(library)
        .chain(with)
        .map(String::from)
        .collect()
}

/// What the class itself has: `User.new`.
fn class_names(class: &Class, from: Option<ClassId>, package: &Package) -> Vec<String> {
    let methods = class.class_methods.iter();
    let methods = methods.filter(|method| !method.private || from == Some(method.owner));
    let methods = methods.filter(|method| is_open(&method.internal, package));
    let maker = (class.kind != ClassKind::Mixin).then(|| {
        let is_keyed = class.keyed.is_some();
        if is_keyed { "at" } else { class.maker() }
    });
    let names = methods.map(|method| &*method.name).chain(maker);
    names.map(String::from).collect()
}

/// In order and without repeats. Operators, setters and hidden names cannot be typed here.
fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.retain(|name| {
        name.starts_with(|c: char| c.is_alphabetic() || c == '_') && super::is_plain(name)
    });
    names.sort_unstable();
    names.dedup();
    names
}
