//! What is declared in the program: macros, who sees them and names they cannot have.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dzyga_syntax::ast::{
    Class, ClassKind, Expr, ExprKind, Group, GroupItemKind, Hook, Include, Macro, SetupMixin,
    TypePath,
};
use dzyga_syntax::names::{BodyNames, Found, Home, Meaning, Names, Place, Used};
use dzyga_syntax::{Error, Known, ModuleMacro, Sources, Tree, WORDS_FOR_MACROS};

/// Names that mean something else in a program.
const TAKEN: &[&str] = &[
    "puts",
    "panic",
    "exit",
    "gets",
    "dbg",
    "loop",
    "marks",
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

/// All inputs of the console are one file.
pub const INPUTS: usize = usize::MAX;

/// Everything that the files declare.
#[derive(Clone, Default)]
pub struct Declared {
    pub macros: Vec<Macro>,
    types: HashMap<Vec<String>, TypeText>,
    pub names: Names,
    /// The names of extensions.
    extensions: HashSet<String>,
    /// `use` by the start of the file.
    uses: HashMap<usize, Vec<TypePath>>,
    /// The spins of files with `use`.
    file_spins: HashMap<usize, usize>,
    /// Groups and tests, each one after the group around it.
    tests: Vec<TestText>,
    /// The mixins of `test_setup` and its hooks: where they start and the tag.
    setup: Vec<SetupMixin>,
    hooks: Vec<(usize, Option<String>)>,
}

/// Where declarations are read from.
#[derive(Clone, Copy)]
struct Where<'a> {
    file: usize,
    spin: Option<usize>,
    /// Where `internal` declarations start.
    internals: &'a [usize],
    /// A module around is `internal`.
    is_closed: bool,
    /// Whether it is what macros have made: no macros are there and no tests are looked at.
    is_made: bool,
}

/// How many tests, mixins of `test_setup` and hooks there were.
#[derive(Clone, Copy)]
pub struct TestsBefore(usize, usize, usize);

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
    /// Remembers the spins of the program.
    pub fn know_spins(&mut self, sources: &Sources) {
        let names = &mut self.names;
        let spins = sources.spins.iter();
        names.spin_names = spins.clone().map(|spin| spin.name.clone()).collect();
        names.uses = spins.clone().map(|spin| spin.uses.clone()).collect();
        let modules = spins.enumerate();
        names.spins = modules
            .map(|(id, spin)| (spin.module.clone(), id))
            .collect();
        names.own_uses.clone_from(&sources.uses);
        names.in_language = Some(dzyga_ir::is_builtin);
    }

    /// Adds what these files of one package have. `vars` are variables that already exist.
    pub fn add(
        &mut self,
        sources: &Sources,
        trees: &[Tree],
        vars: &[String],
        is_input: bool,
    ) -> Result<(), Vec<Error>> {
        let first = self.macros.len();
        let mut errors = Vec::new();
        for tree in trees {
            let from = Where {
                file: if is_input { INPUTS } else { tree.start },
                spin: sources.spin(tree.start),
                internals: &tree.internals,
                is_closed: false,
                is_made: false,
            };
            self.add_body(&tree.body, &mut Vec::new(), from, &mut errors);
        }
        self.add_tests(trees);
        let known = self.known();
        for (id, declared) in self.macros.iter().enumerate().skip(first) {
            let home = &self.names.homes[id];
            let is_module = !home.in_mixin && !home.path.is_empty();
            let around = if is_module { &home.path[..] } else { &[] };
            let functions = self.names.bodies.get(around).map(|body| &body.functions);
            let is_taken = functions
                .is_some_and(|functions| functions.contains_key(&declared.name))
                || !is_module && vars.contains(&declared.name);
            if is_taken {
                errors.push(Error {
                    span: declared.name_span,
                    message: format!(
                        "`{}` already exists, choose another name for the macro",
                        declared.name
                    ),
                });
            }
            errors.extend(self.wrong_names(id, &known));
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// Adds functions, types and constants that macros have made in these files.
    pub fn add_made(&mut self, trees: &[Tree]) {
        for tree in trees {
            let from = Where {
                file: 0,
                spin: None,
                internals: &[],
                is_closed: false,
                is_made: true,
            };
            self.add_body(&tree.body, &mut Vec::new(), from, &mut Vec::new());
        }
    }

    fn body(&mut self, path: &[String]) -> &mut BodyNames {
        if !self.names.bodies.contains_key(path) {
            let body = BodyNames::default();
            self.names.bodies.insert(path.to_vec(), body);
        }
        self.names.bodies.get_mut(path).expect("it was just added")
    }

    fn add_function(&mut self, path: &[String], name: &str, from: Where) {
        let functions = &mut self.body(path).functions;
        let name = name.strip_suffix('=').unwrap_or(name);
        if !functions.contains_key(name) {
            functions.insert(name.to_string(), !from.is_made);
        }
    }

    fn add_body(
        &mut self,
        body: &[Expr],
        path: &mut Vec<String>,
        from: Where,
        errors: &mut Vec<Error>,
    ) {
        for expr in body {
            let is_closed = from.is_closed || from.internals.contains(&expr.span.start);
            let name = match &expr.kind {
                ExprKind::Def(def) => {
                    self.add_function(path, &def.name, from);
                    continue;
                }
                ExprKind::Macro(_) if from.is_made => continue,
                ExprKind::Macro(declared) => {
                    let home = Home {
                        path: path.clone(),
                        spin: from.spin,
                        file: from.file,
                        in_mixin: false,
                        is_internal: is_closed,
                    };
                    if let Some(id) = self.add_macro(declared, home, errors) {
                        let old = self.body(path).macros.insert(declared.name.clone(), id);
                        let place = if path.is_empty() {
                            String::new()
                        } else {
                            format!(" in module `{}`", path.join("::"))
                        };
                        errors.extend(old.map(|_| repeated(declared, &place)));
                    }
                    continue;
                }
                // Macros cannot make decorators.
                ExprKind::Decorator(_) if from.is_made => continue,
                ExprKind::Decorator(declared) => {
                    let decorators = &mut self.body(path).decorators;
                    decorators.insert(declared.name.clone(), is_closed);
                    continue;
                }
                ExprKind::Class(class) => {
                    self.add_class(class, path, from, errors);
                    &class.name
                }
                ExprKind::Module(module) => {
                    path.push(module.name.clone());
                    self.body(path).is_module = true;
                    let from = Where { is_closed, ..from };
                    self.add_body(&module.body, path, from, errors);
                    path.pop();
                    &module.name
                }
                ExprKind::Use(name) if !from.is_made => {
                    self.uses.entry(from.file).or_default().push(name.clone());
                    self.file_spins
                        .extend(from.spin.map(|spin| (from.file, spin)));
                    continue;
                }
                ExprKind::Extend(extend) => {
                    let name = extend.name.iter().map(|name| name.name.clone());
                    self.extensions.extend(name);
                    continue;
                }
                ExprKind::Call { .. } if !from.is_made => {
                    self.body(path).has_calls = true;
                    continue;
                }
                ExprKind::Enum(declared) => &declared.name,
                ExprKind::Config(config) => {
                    self.add_class(&config.class, path, from, errors);
                    &config.class.name
                }
                ExprKind::Table(table) => &table.name,
                ExprKind::Assign { target, .. } => match &target.kind {
                    ExprKind::Const(name) => name,
                    _ => continue,
                },
                _ => continue,
            };
            self.body(path).constants.insert(name.clone());
        }
    }

    fn add_class(
        &mut self,
        class: &Class,
        path: &mut Vec<String>,
        from: Where,
        errors: &mut Vec<Error>,
    ) {
        path.push(class.name.clone());
        let methods = class.methods.iter().map(|method| &method.def.name);
        let fields = class.fields.iter().map(|field| &field.name);
        let lets = class.lets.iter().map(|value| &value.name);
        for name in methods.chain(fields).chain(lets) {
            self.add_function(path, name, from);
        }
        let body = self.body(path);
        body.parent = class.parent.as_ref().map(|parent| parent.path.clone());
        body.includes = paths(&class.includes);
        let mut text = TypeText {
            includes: paths(&class.includes),
            macros: HashMap::new(),
        };
        if class.kind == ClassKind::Mixin {
            for item in &class.items {
                let ExprKind::Macro(declared) = &item.kind else {
                    continue;
                };
                let home = Home {
                    path: path.clone(),
                    spin: from.spin,
                    file: from.file,
                    in_mixin: true,
                    is_internal: false,
                };
                if let Some(id) = self.add_macro(declared, home, errors) {
                    let old = text.macros.insert(declared.name.clone(), id);
                    errors.extend(old.map(|_| repeated(declared, " in this mixin")));
                }
            }
        } else {
            self.add_body(&class.items, path, from, errors);
        }
        if !from.is_made {
            self.types.insert(path.clone(), text);
        }
        path.pop();
    }

    /// How many tests are known now, for `redo_tests`.
    pub fn tests_before(&self) -> TestsBefore {
        TestsBefore(self.tests.len(), self.setup.len(), self.hooks.len())
    }

    /// Forgets the tests after `before` and reads them from other trees of the same files: now it is
    /// known which words of tests are macros.
    pub fn redo_tests(&mut self, before: TestsBefore, trees: &[Tree]) {
        self.tests.truncate(before.0);
        self.setup.truncate(before.1);
        self.hooks.truncate(before.2);
        self.add_tests(trees);
    }

    /// Whether some macro is called like a word of tests.
    pub fn has_words(&self) -> bool {
        let mut macros = self.macros.iter();
        macros.any(|declared| WORDS_FOR_MACROS.contains(&declared.name.as_str()))
    }

    fn add_tests(&mut self, trees: &[Tree]) {
        for expr in trees.iter().flat_map(|tree| &tree.body) {
            match &expr.kind {
                ExprKind::Group(group) | ExprKind::Shared(group) => {
                    self.add_group(group, expr.span.start, None);
                }
                ExprKind::Test(test) => {
                    self.add_test(expr.span.start, None, &[], &test.options.tags);
                }
                ExprKind::TestSetup(setup) => {
                    self.setup.extend(setup.mixins.iter().cloned());
                    let hooks = setup.hooks.iter().filter_map(hook_of).chain(&setup.workers);
                    let hooks = hooks.map(|hook| (hook.word.start, hook.tag.clone()));
                    self.hooks.extend(hooks);
                }
                _ => {}
            }
        }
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

    fn add_macro(
        &mut self,
        declared: &Macro,
        home: Home,
        errors: &mut Vec<Error>,
    ) -> Option<usize> {
        let name = &declared.name;
        let is_word = TAKEN.contains(&name.as_str());
        let in_module = !home.in_mixin && !home.path.is_empty();
        if is_word && !(in_module && WORDS_FOR_MACROS.contains(&name.as_str())) {
            let advice = if WORDS_FOR_MACROS.contains(&name.as_str()) {
                ". Only a macro directly in a module can have this name"
            } else {
                ""
            };
            errors.push(Error {
                span: declared.name_span,
                message: format!(
                    "`{name}` is a word of the language, choose another name for the macro{advice}"
                ),
            });
            return None;
        }
        self.macros.push(declared.clone());
        self.names.homes.push(home);
        Some(self.macros.len() - 1)
    }

    /// Names in the body of a macro that only the program can use.
    fn wrong_names(&self, id: usize, known: &Known) -> Vec<Error> {
        let home = &self.names.homes[id];
        let of_mixin = known.types.get(&home.path);
        let names = self.macros[id].outside.iter().filter_map(|(name, span)| {
            let plain = name.strip_suffix('!').unwrap_or(name);
            let is_constant = plain.starts_with(char::is_uppercase);
            let message = if ONLY_IN_PROGRAM.contains(&plain) {
                format!("`{plain}` is not allowed in a macro: its code runs before the program")
            } else if is_constant {
                let found = known.names.constant(known.names.home(id), plain);
                if !matches!(found, Found::Here(_)) || plain == "File" {
                    return None;
                }
                format!("not supported yet: `{plain}` of the program in the code of a macro")
            } else {
                match known.names.at_home(id, plain, of_mixin)? {
                    Meaning::Function(_) => format!(
                        "not supported yet: function `{plain}` of the program in the code of a macro"
                    ),
                    Meaning::Macro(_) | Meaning::Several(_) => format!(
                        "not supported yet: a call of macro `{plain}` in the code of a macro, write \
                         it in `quote`"
                    ),
                    _ => return None,
                }
            };
            Some(Error {
                span: *span,
                message,
            })
        });
        names.collect()
    }

    // `use`

    /// The module that `use` in this file names.
    fn used_module(&self, file: usize, spin: Option<usize>, path: &TypePath) -> Found {
        let place = Place {
            path: &[],
            spin,
            file,
        };
        self.names.path(place, &path.path)
    }

    /// The macros that `use` gives to every file.
    fn used(&self) -> HashMap<usize, HashMap<String, Vec<Used>>> {
        let mut all = HashMap::new();
        for (file, uses) in &self.uses {
            let spin = self.spin_of(*file);
            let mut used: HashMap<String, Vec<Used>> = HashMap::new();
            for path in uses {
                let Found::Here(module) = self.used_module(*file, spin, path) else {
                    continue;
                };
                let Some(body) = self.names.bodies.get(&module) else {
                    continue;
                };
                for (name, id) in &body.macros {
                    let given = used.entry(name.clone()).or_default();
                    if !self.names.is_closed(*id, spin) && given.iter().all(|(own, _)| own != id) {
                        given.push((*id, format!("{}.{name}", module.join("::"))));
                    }
                }
            }
            used.retain(|_, given| !given.is_empty());
            all.insert(*file, used);
        }
        all
    }

    /// The modules of the decorators that `use` gives to every file.
    fn used_decorators(&self) -> HashMap<usize, HashMap<String, Vec<Vec<String>>>> {
        let mut all = HashMap::new();
        for (file, uses) in &self.uses {
            let spin = self.spin_of(*file);
            let mut used: HashMap<String, Vec<Vec<String>>> = HashMap::new();
            for path in uses {
                let Found::Here(module) = self.used_module(*file, spin, path) else {
                    continue;
                };
                for name in self.open_decorators(&module, spin) {
                    let given = used.entry(name.clone()).or_default();
                    if !given.contains(&module) {
                        given.push(module.clone());
                    }
                }
            }
            all.insert(*file, used);
        }
        all
    }

    /// The decorators of the module that code of this package can write.
    fn open_decorators(&self, module: &[String], spin: Option<usize>) -> Vec<&String> {
        let own = module.first().and_then(|name| self.names.spins.get(name));
        let is_own = own.copied() == spin;
        let body = self.names.bodies.get(module);
        let all = body.into_iter().flat_map(|body| &body.decorators);
        let open = all.filter(|(_, is_internal)| is_own || !**is_internal);
        open.map(|(name, _)| name).collect()
    }

    fn spin_of(&self, file: usize) -> Option<usize> {
        self.file_spins.get(&file).copied()
    }

    /// Errors in `use` of modules. Other names are extensions, the translation to IR knows them.
    pub fn wrong_uses(&self, trees: &[Tree], sources: &Sources, is_input: bool) -> Vec<Error> {
        let mut errors = Vec::new();
        for tree in trees {
            let spin = sources.spin(tree.start);
            let mut seen: Vec<Vec<String>> = Vec::new();
            for expr in &tree.body {
                let ExprKind::Use(path) = &expr.kind else {
                    continue;
                };
                let written = path.path.join("::");
                let mut error = |message: String| {
                    errors.push(Error {
                        span: path.span,
                        message,
                    });
                };
                match self.used_module(tree.start, spin, path) {
                    Found::Here(module) => {
                        let body = self.names.bodies.get(&module);
                        let Some(body) = body.filter(|body| body.is_module) else {
                            continue;
                        };
                        let mut ids = body.macros.values();
                        if !ids.any(|id| !self.names.is_closed(*id, spin))
                            && self.open_decorators(&module, spin).is_empty()
                        {
                            let why = if body.macros.is_empty() && body.decorators.is_empty() {
                                "has no macros and no decorators"
                            } else {
                                "has no macros and no decorators except for `internal` ones"
                            };
                            error(format!(
                                "module `{written}` {why}: `use` needs a module with macros or \
                                 decorators, or the name of an extension"
                            ));
                        } else if seen.contains(&module) && !is_input {
                            error(format!("`use {written}` is already in this file"));
                        }
                        seen.push(module);
                    }
                    Found::Hidden(id) if path.path.len() > 1 || !self.is_extension(path) => {
                        let name = &self.names.spin_names[id];
                        let place = spin.map_or("`Spinfile`".to_string(), |own| {
                            format!("the `Spinfile` of `{}`", self.names.spin_names[own])
                        });
                        let module = path.path.iter().find(|name| !name.is_empty());
                        let module = module.expect("a path has a name");
                        error(format!(
                            "there is no `{module}` here: to use the spin `{name}`, add \
                             `spin \"{name}\"` to {place}"
                        ));
                    }
                    _ => {}
                }
            }
        }
        errors
    }

    fn is_extension(&self, path: &TypePath) -> bool {
        matches!(&path.path[..], [name] if self.extensions.contains(name))
    }

    /// Whether only its own package sees the macro that is declared at this place.
    pub fn is_internal(&self, start: usize) -> bool {
        let mut all = self.macros.iter().zip(&self.names.homes);
        all.any(|(declared, home)| declared.span.start == start && home.is_internal)
    }

    /// The macros of modules.
    pub fn of_modules(&self) -> Vec<ModuleMacro> {
        let all = self.macros.iter().zip(&self.names.homes);
        let own = all.filter(|(_, home)| !home.in_mixin && !home.path.is_empty());
        let own = own.map(|(declared, home)| ModuleMacro {
            module: home.path.clone(),
            name: declared.name.clone(),
            name_span: declared.name_span,
            is_internal: home.is_internal,
            spin: home.spin,
        });
        own.collect()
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
        let mut names = self.names.clone();
        names.used = self.used();
        names.used_decorators = self.used_decorators();
        Known {
            targets: Rc::default(),
            places: self.places(),
            types,
            declared: HashMap::new(),
            names: Rc::new(names),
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
