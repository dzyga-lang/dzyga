//! Which decorator `@name` means: the modules around, the files of the project and then `use`.

use std::rc::Rc;

use dzyga_syntax::ast::Decorated;
use dzyga_syntax::names::{ANYWHERE, several_decorators};
use dzyga_syntax::{Error, Span, similar};

use super::super::Context;
use super::super::scopes::{Missing, Named, Scope, ScopeId};
use super::{DecoratorInfo, MEMOIZED};

impl Context {
    /// The decorator for a method whose text is in the body `scope`.
    pub fn find_decorator(
        &self,
        scope: ScopeId,
        decorated: &Decorated,
    ) -> Result<Rc<DecoratorInfo>, Error> {
        if decorated.path.is_empty() {
            self.bare_decorator(scope, decorated)
        } else {
            self.full_decorator(scope, decorated)
        }
    }

    fn decorator_in(&self, scope: ScopeId, name: &str) -> Option<&Rc<DecoratorInfo>> {
        self.decorators.get(&(scope, name.to_string()))
    }

    fn bare_decorator(
        &self,
        scope: ScopeId,
        decorated: &Decorated,
    ) -> Result<Rc<DecoratorInfo>, Error> {
        let (name, span) = (&decorated.name, decorated.name_span);
        let around = || std::iter::successors(Some(scope), |scope| self.scopes[*scope].outer);
        if let Some(found) = around().find_map(|scope| self.decorator_in(scope, name)) {
            return Ok(found.clone());
        }
        let used = self.used_modules(span);
        let found = used.iter().filter_map(|module| {
            let found = self.decorator_in(*module, name)?;
            self.sees_decorator(found, span).then_some((*module, found))
        });
        let message = match &found.collect::<Vec<_>>()[..] {
            [(_, found)] => return Ok(Rc::clone(found)),
            [] => {
                let advice = self.decorator_advice(name, span).unwrap_or_else(|| {
                    let known = self.decorators.iter().filter(|((module, _), info)| {
                        around().any(|scope| scope == *module)
                            || used.contains(module) && self.sees_decorator(info, span)
                    });
                    let known = known.map(|((_, name), _)| name.as_str());
                    let near = similar(name, known.chain([MEMOIZED]));
                    near.map_or(String::new(), |near| format!(", maybe you meant `@{near}`"))
                });
                format!("there is no decorator `{name}`{advice}")
            }
            several => {
                let modules = several.iter().map(|(module, _)| self.module_path(*module));
                several_decorators(name, &modules.collect::<Vec<_>>())
            }
        };
        Err(Error { span, message })
    }

    fn full_decorator(
        &self,
        scope: ScopeId,
        decorated: &Decorated,
    ) -> Result<Rc<DecoratorInfo>, Error> {
        let name = &decorated.name;
        let path: Vec<&str> = decorated.path.iter().map(String::as_str).collect();
        let wrong = |span: Span, message: String| Error { span, message };
        // Code that a macro of this package wrote sees what the macro sees.
        let user = match path[..] {
            [ANYWHERE, module, ..] if decorated.is_own => {
                let spin = self.spins.iter().position(|spin| spin.module == module);
                spin.map_or(Scope::FILE, |spin| self.spin_scopes[spin])
            }
            _ => scope,
        };
        let module = match self.find_path(user, &path) {
            Ok(Named::Module(module)) => module,
            Ok(other) => {
                let what = self.with_article(other);
                let path = decorated.written();
                let path = path.strip_suffix(&format!(".{name}")).unwrap_or(&path);
                let message = format!("`{path}` is {what}, only a module can have decorators");
                return Err(wrong(decorated.path_span, message));
            }
            Err(Missing::Error(message)) => {
                let near = self.near_decorator(decorated);
                return Err(wrong(decorated.path_span, message + &near));
            }
            Err(_) => {
                let message = format!("there is no decorator `{}`", decorated.written());
                return Err(wrong(decorated.path_span, message));
            }
        };
        let Some(found) = self.decorator_in(module, name) else {
            let title = &self.scopes[module].name;
            let near = self.near_decorator(decorated);
            let message = format!("module `{title}` has no decorator `{name}`{near}");
            return Err(wrong(decorated.name_span, message));
        };
        if !decorated.is_own && !self.sees_decorator(found, decorated.name_span) {
            let only = found.internal.as_ref().map(|owner| owner.only());
            let message = format!(
                "decorator `{}.{name}` is `internal`, {}",
                self.scopes[module].name,
                only.unwrap_or_default()
            );
            return Err(wrong(decorated.name_span, message));
        }
        Ok(found.clone())
    }

    /// Whether code in this place can write the decorator.
    fn sees_decorator(&self, info: &DecoratorInfo, span: Span) -> bool {
        let owner = info.internal.as_ref();
        owner.is_none_or(|owner| *owner == self.package_at(span))
    }

    /// The modules from `use` in the file with this place.
    fn used_modules(&self, span: Span) -> Vec<ScopeId> {
        let file = self.unit(span);
        let mut modules = Vec::new();
        for (_, name, at) in self.uses.iter().filter(|(used, ..)| *used == file) {
            let path: Vec<&str> = name.split("::").collect();
            if let Ok(Named::Module(module)) = self.find_path(self.top_at(*at), &path)
                && !modules.contains(&module)
            {
                modules.push(module);
            }
        }
        modules
    }

    fn module_path(&self, module: ScopeId) -> Vec<String> {
        let names = self.scopes[module].name.split("::");
        names.map(String::from).collect()
    }

    /// The decorators of modules that code in this place can write, with their full names.
    fn seen_decorators(&self, span: Span) -> Vec<(ScopeId, &str, String)> {
        let top = self.top_at(span);
        let all = self.decorators.iter().filter(|((module, _), info)| {
            let full = &self.scopes[*module].name;
            let path: Vec<&str> = full.split("::").collect();
            !full.is_empty()
                && self.sees_decorator(info, span)
                && self.find_path(top, &path).is_ok()
        });
        let all = all.map(|((module, name), _)| {
            let full = format!("{}.{name}", self.scopes[*module].name);
            (*module, name.as_str(), full)
        });
        let mut all: Vec<_> = all.collect();
        all.sort_by(|a, b| a.2.cmp(&b.2));
        all
    }

    /// The end of the error about a bare name: some module has a decorator called so.
    fn decorator_advice(&self, name: &str, span: Span) -> Option<String> {
        let all = self.seen_decorators(span);
        let (module, _, full) = all.iter().find(|(_, known, _)| *known == name)?;
        let module = &self.scopes[*module].name;
        Some(format!(
            ". There is also decorator `@{full}`: write its full name or `use {module}` in the file"
        ))
    }

    fn near_decorator(&self, decorated: &Decorated) -> String {
        let all = self.seen_decorators(decorated.name_span);
        let near = similar(&decorated.written(), all.iter().map(|(.., full)| full));
        near.map_or(String::new(), |near| format!(", maybe you meant `@{near}`"))
    }
}
