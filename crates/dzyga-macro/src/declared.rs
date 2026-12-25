//! What is declared in the program: macros, who sees them and names they cannot have.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dzyga_syntax::ast::{
    Class, ClassKind, Expr, ExprKind, Group, GroupItemKind, Hook, Include, Macro, SetupMixin,
};
use dzyga_syntax::{Error, Known, Tree};

/// Names that mean something else in a program.
const TAKEN: &[&str] = &[
    "puts",
    "panic",
    "exit",
    "gets",
    "dbg",
    "loop",
    "debugger",
    "assert",
    "assert_raises",
    "compile_error",
    "test",
    "describe",
    "context",
    "it",
    "let",
    "before",
    "after",
    "around",
    "before_worker",
    "test_setup",
    "shared_examples",
    "it_behaves_like",
    "should",
    "matcher",
    "factory",
    "stub",
    "error",
    "private",
    "writable",
    "lazy",
    "abstract",
    "extend",
    "use",
    "decorator",
];
/// A macro runs before the program, so it has nobody to talk to.
const ONLY_IN_PROGRAM: &[&str] = &[
    "puts", "gets", "exit", "ARGS", "Log", "Events", "ENV", "Dzyga",
];

/// Everything that the files declare.
#[derive(Clone, Default)]
pub struct Declared {
    pub macros: Vec<Macro>,
    /// Macros declared directly in files.
    files: HashMap<String, usize>,
    types: HashMap<Vec<String>, TypeText>,
    /// Functions directly in files.
    functions: HashSet<String>,
    /// Constants, types and modules directly in files.
    constants: HashSet<String>,
    /// Groups and tests, each one after the group around it.
    tests: Vec<TestText>,
    /// The mixins of `test_setup` and its hooks: where they start and the tag.
    setup: Vec<SetupMixin>,
    hooks: Vec<(usize, Option<String>)>,
}

/// What a group or a test has in its text.
#[derive(Clone)]
struct TestText {
    start: usize,
    /// The number of the group around.
    outer: Option<usize>,
    includes: Vec<Vec<String>>,
    tags: Vec<String>,
}

/// What a class, a struct or a mixin has in its text.
#[derive(Clone, Default)]
struct TypeText {
    includes: Vec<Vec<String>>,
    macros: HashMap<String, usize>,
}

impl Declared {
    /// Adds what these files have. `vars` are variables that already exist.
    pub fn add(&mut self, trees: &[Tree], vars: &[String]) -> Result<(), Vec<Error>> {
        let first = self.macros.len();
        let mut errors = Vec::new();
        for tree in trees {
            self.add_body(&tree.body, &mut Vec::new(), &mut errors);
        }
        for declared in &self.macros[first..] {
            if self.functions.contains(&declared.name) || vars.contains(&declared.name) {
                errors.push(Error {
                    span: declared.name_span,
                    message: format!(
                        "`{}` already exists, choose another name for the macro",
                        declared.name
                    ),
                });
            }
            errors.extend(self.wrong_names(declared));
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    fn add_body(&mut self, body: &[Expr], path: &mut Vec<String>, errors: &mut Vec<Error>) {
        for expr in body {
            let name = match &expr.kind {
                ExprKind::Def(def) => {
                    if path.is_empty() {
                        self.functions.insert(def.name.clone());
                    }
                    continue;
                }
                ExprKind::Macro(declared) => {
                    if let Some(id) = self.add_macro(declared, errors) {
                        let old = self.files.insert(declared.name.clone(), id);
                        errors.extend(old.map(|_| repeated(declared, "")));
                    }
                    continue;
                }
                ExprKind::Class(class) => {
                    self.add_class(class, path, errors);
                    &class.name
                }
                ExprKind::Module(module) => {
                    path.push(module.name.clone());
                    self.add_body(&module.body, path, errors);
                    path.pop();
                    &module.name
                }
                ExprKind::Group(group) | ExprKind::Shared(group) => {
                    self.add_group(group, expr.span.start, None);
                    continue;
                }
                ExprKind::Test(test) => {
                    self.add_test(expr.span.start, None, &[], &test.options.tags);
                    continue;
                }
                ExprKind::TestSetup(setup) => {
                    self.setup.extend(setup.mixins.iter().cloned());
                    let hooks = setup.hooks.iter().filter_map(hook_of).chain(&setup.workers);
                    let hooks = hooks.map(|hook| (hook.word.start, hook.tag.clone()));
                    self.hooks.extend(hooks);
                    continue;
                }
                ExprKind::Enum(declared) => &declared.name,
                ExprKind::Config(config) => &config.class.name,
                ExprKind::Table(table) => &table.name,
                ExprKind::Assign { target, .. } => match &target.kind {
                    ExprKind::Const(name) => name,
                    _ => continue,
                },
                _ => continue,
            };
            if path.is_empty() {
                self.constants.insert(name.clone());
            }
        }
    }

    fn add_class(&mut self, class: &Class, path: &mut Vec<String>, errors: &mut Vec<Error>) {
        path.push(class.name.clone());
        let mut text = TypeText {
            includes: paths(&class.includes),
            macros: HashMap::new(),
        };
        if class.kind == ClassKind::Mixin {
            for item in &class.items {
                if let ExprKind::Macro(declared) = &item.kind
                    && let Some(id) = self.add_macro(declared, errors)
                {
                    let old = text.macros.insert(declared.name.clone(), id);
                    errors.extend(old.map(|_| repeated(declared, " in this mixin")));
                }
            }
        } else {
            self.add_body(&class.items, path, errors);
        }
        self.types.insert(path.clone(), text);
        path.pop();
    }

    fn add_group(&mut self, group: &Group, start: usize, outer: Option<usize>) {
        let id = self.tests.len();
        self.add_test(start, outer, &group.class.includes, &group.options.tags);
        for item in &group.items {
            match &item.kind {
                GroupItemKind::Group(inner) => self.add_group(inner, item.span.start, Some(id)),
                GroupItemKind::Test(test) => {
                    self.add_test(item.span.start, Some(id), &[], &test.options.tags);
                }
                _ => {}
            }
        }
    }

    fn add_test(
        &mut self,
        start: usize,
        outer: Option<usize>,
        includes: &[Include],
        tags: &[String],
    ) {
        self.tests.push(TestText {
            start,
            outer,
            includes: paths(includes),
            tags: tags.to_vec(),
        });
    }

    fn add_macro(&mut self, declared: &Macro, errors: &mut Vec<Error>) -> Option<usize> {
        let name = &declared.name;
        if TAKEN.contains(&name.as_str()) {
            errors.push(Error {
                span: declared.name_span,
                message: format!(
                    "`{name}` is a word of the language, choose another name for the macro"
                ),
            });
            return None;
        }
        self.macros.push(declared.clone());
        Some(self.macros.len() - 1)
    }

    /// Names in the body of a macro that only the program can use.
    fn wrong_names(&self, declared: &Macro) -> Vec<Error> {
        let names = declared.outside.iter().filter_map(|(name, span)| {
            let plain = name.strip_suffix('!').unwrap_or(name);
            let message = if ONLY_IN_PROGRAM.contains(&plain) {
                format!("`{plain}` is not allowed in a macro: its code runs before the program")
            } else if self.functions.contains(plain) {
                format!("not supported yet: function `{plain}` of the program in the code of a macro")
            } else if self.constants.contains(plain) && plain != "File" {
                format!("not supported yet: `{plain}` of the program in the code of a macro")
            } else if self.macros.iter().any(|known| known.name == plain) {
                format!("not supported yet: a call of macro `{plain}` in the code of a macro, write it in `quote`")
            } else {
                return None;
            };
            Some(Error {
                span: *span,
                message,
            })
        });
        names.collect()
    }

    /// Who sees which macro.
    pub fn known(&self) -> Known {
        let mut types = HashMap::new();
        for path in self.types.keys() {
            let mut seen = HashMap::new();
            self.see(path, &mut Vec::new(), &mut seen);
            if !seen.is_empty() {
                types.insert(path.clone(), seen);
            }
        }
        Known {
            places: self.places(),
            files: self.files.clone(),
            types,
            declared: HashMap::new(),
        }
    }

    /// What groups, tests and hooks see besides the macros of files. The ones that see the same as
    /// the group around are not here.
    fn places(&self) -> HashMap<usize, Rc<HashMap<String, usize>>> {
        let mut places = HashMap::new();
        let mut all: Vec<Rc<HashMap<String, usize>>> = Vec::with_capacity(self.tests.len());
        for test in &self.tests {
            let outer = test.outer.map(|outer| Rc::clone(&all[outer]));
            let mut setup = match outer {
                None => self.setup_macros(None),
                Some(_) => HashMap::new(),
            };
            for tag in &test.tags {
                setup.extend(self.setup_macros(Some(tag)));
            }
            let own = self.included(&test.includes);
            if setup.is_empty() && own.is_empty() {
                all.push(outer.unwrap_or_default());
                continue;
            }
            // What is closer to the test is more important than `test_setup`.
            let mut seen = setup;
            if let Some(outer) = &outer {
                seen.extend(outer.iter().map(|(name, id)| (name.clone(), *id)));
            }
            seen.extend(own);
            let seen = Rc::new(seen);
            places.insert(test.start, Rc::clone(&seen));
            all.push(seen);
        }
        for (start, tag) in &self.hooks {
            let mut seen = self.setup_macros(None);
            seen.extend(self.setup_macros(tag.as_ref()));
            if !seen.is_empty() {
                places.insert(*start, Rc::new(seen));
            }
        }
        places
    }

    /// The macros from `include` in `test_setup` for this tag.
    fn setup_macros(&self, tag: Option<&String>) -> HashMap<String, usize> {
        let mut mixins = self.setup.iter();
        let mixin = mixins.find(|mixin| mixin.tag.as_ref() == tag);
        mixin.map_or_else(HashMap::new, |mixin| {
            self.included(&paths(&mixin.class.includes))
        })
    }

    /// The macros of mixins that are included directly in a file.
    fn included(&self, includes: &[Vec<String>]) -> HashMap<String, usize> {
        let mut seen = HashMap::new();
        for include in includes {
            if let Some(mixin) = self.find(&[], include) {
                self.see(mixin, &mut Vec::new(), &mut seen);
            }
        }
        seen
    }

    /// The macros of this type and of everything it includes. A later `include` is more important,
    /// and its own macros are more important than all of them.
    fn see<'a>(
        &'a self,
        path: &'a [String],
        around: &mut Vec<&'a [String]>,
        seen: &mut HashMap<String, usize>,
    ) {
        if around.contains(&path) {
            return;
        }
        let Some(text) = self.types.get(path) else {
            return;
        };
        around.push(path);
        for include in &text.includes {
            if let Some(mixin) = self.find(&path[..path.len() - 1], include) {
                self.see(mixin, around, seen);
            }
        }
        around.pop();
        let own = text.macros.iter();
        seen.extend(own.map(|(name, id)| (name.clone(), *id)));
    }

    /// The type called `name` in code inside these modules. `::Http` has an empty name first.
    fn find(&self, modules: &[String], name: &[String]) -> Option<&[String]> {
        let (modules, name) = match name {
            [root, name @ ..] if root.is_empty() => (&[][..], name),
            _ => (modules, name),
        };
        (0..=modules.len()).rev().find_map(|count| {
            let path = [&modules[..count], name].concat();
            let found = self.types.get_key_value(&path);
            found.map(|(path, _)| path.as_slice())
        })
    }
}

fn paths(includes: &[Include]) -> Vec<Vec<String>> {
    let paths = includes.iter().map(|include| include.mixin.path.clone());
    paths.collect()
}

fn hook_of(item: &GroupItemKind) -> Option<&Hook> {
    match item {
        GroupItemKind::Before(hook) | GroupItemKind::After(hook) | GroupItemKind::Around(hook) => {
            Some(hook)
        }
        _ => None,
    }
}

fn repeated(declared: &Macro, place: &str) -> Error {
    Error {
        span: declared.name_span,
        message: format!("macro `{}` already exists{place}", declared.name),
    }
}
