//! `dzyga run --watch`: puts the new version of a program into the one that is running. Values in
//! memory have numbers of functions, classes, fields and types, so everything old keeps its number,
//! and the new version gets them too.

mod ids;
mod map;

use std::collections::hash_map::Entry;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use dzyga_syntax::{START_TIMERS, Sources, is_hidden};

use crate::generics::Table;
use crate::lower::library;
use crate::root::Root;
use crate::{
    BinaryOp, BlockSource, Class, ClassId, ClassKind, Enum, FieldId, FuncId, Function, InstrKind,
    Program, SpreadCall, Ty, UnaryOp,
};
use ids::Ids;
use map::{Fields, GONE, Map, Old, Places, Plain};

/// A program and its texts.
#[derive(Clone)]
pub struct Version {
    pub program: Rc<Program>,
    pub sources: Rc<Sources>,
    /// Functions that are not in the last text. Calls that have started earlier and old lambdas
    /// still run them.
    dead: HashSet<FuncId>,
}

/// How to go from the running version to the new one.
pub struct Reload {
    pub version: Version,
    /// Where the old bodies of the changed functions are now.
    pub moved: HashMap<FuncId, FuncId>,
    /// Classes with new or changed methods.
    pub classes: Vec<ClassId>,
    /// The functions of `@memoized`, see `SlotId::func`.
    pub memoized: HashSet<FuncId>,
    /// Actors with other fields, timers or types after `on`. For each new field it is the number of the old one whose value
    /// from `spawn` fits.
    pub actors: HashMap<ClassId, Vec<Option<FieldId>>>,
}

impl Version {
    pub fn new(program: Rc<Program>, sources: Rc<Sources>) -> Self {
        Self {
            program,
            sources,
            dead: HashSet::new(),
        }
    }

    /// `None` if the program has to start again.
    pub fn reload(&self, new: &Self) -> Option<Reload> {
        let mut sources = Sources::clone(&self.sources);
        let starts = sources.adopt(&new.sources);
        let number = |name: &str| {
            let place = sources.files().iter().position(|file| file.name == name);
            place.expect("it has been added") + 1
        };
        let files = new.sources.files().iter();
        let places = Places {
            new: &new.sources,
            starts,
            numbers: files.map(|file| number(&file.name)).collect(),
        };
        let old = &*self.program;
        let mut merge = Merge {
            old,
            texts: &self.sources,
            new: &new.program,
            dead: &self.dead,
            map: Map::new(&old.types, &new.program, places),
            fields: Fields::new(),
        };
        let mut reload = merge.run()?;
        reload.version.sources = Rc::new(sources);
        Some(reload)
    }
}

struct Merge<'a> {
    old: &'a Program,
    /// Of the old version.
    texts: &'a Sources,
    new: &'a Program,
    dead: &'a HashSet<FuncId>,
    map: Map<'a>,
    fields: Fields,
}

/// A name and what tells the same names apart.
type Key<T> = (T, usize);

/// See `Merge::match_functions`.
type Matched = (HashMap<FuncId, FuncId>, Vec<FuncId>, Vec<FuncId>);

/// Numbers by names. The same names are told apart by their order.
fn numbered<T: Clone + Eq + std::hash::Hash>(
    names: impl Iterator<Item = (usize, T)>,
) -> Vec<(usize, Key<T>)> {
    let mut counts: HashMap<T, usize> = HashMap::new();
    let names = names.map(|(id, name)| {
        let count = counts.entry(name.clone()).or_default();
        *count += 1;
        (id, (name, *count))
    });
    names.collect()
}

/// The functions of the blocks and the lambdas right inside this function.
fn codes(function: &Function) -> Vec<FuncId> {
    let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
    let codes = instrs.filter_map(|instr| match (&instr.kind, instr.kind.block()) {
        (InstrKind::Lambda { func, .. }, _) | (_, Some(BlockSource::Code(func))) => Some(*func),
        _ => None,
    });
    codes.collect()
}

fn all_codes(program: &Program) -> HashSet<FuncId> {
    let own = &program.functions[Program::FIRST_OWN..];
    let main = &program.functions[Program::MAIN];
    own.iter().chain([main]).flat_map(codes).collect()
}

/// Classes of groups, tests and `stub` together with their copies of mixins.
fn test_classes(program: &Program) -> HashSet<ClassId> {
    let classes = program.classes.iter().enumerate();
    let mut tests = HashSet::new();
    for (id, _) in classes.filter(|(_, class)| class.group || is_stub(class)) {
        tests.insert(id);
        let mut up = program.classes[id].parent;
        while let Some(copy) = up.filter(|id| program.classes[*id].mixin.is_some()) {
            tests.insert(copy);
            up = program.classes[copy].parent;
        }
    }
    tests
}

/// The classes of a `stub` are named `Http.get` and `stub Http.get`.
fn is_stub(class: &Class) -> bool {
    class.extension.is_none() && class.name.contains('.')
}

/// Whether it is a part of a test: `dzyga run` does not run them.
fn is_test(program: &Program, classes: &HashSet<ClassId>, id: FuncId) -> bool {
    let function = &program.functions[id];
    id != Program::MAIN
        && (function.class.is_some_and(|class| classes.contains(&class))
            || function.name.starts_with('<')
            || function.name.contains(' '))
}

fn is_library(function: &Function) -> bool {
    function.file == usize::MAX
}

/// Whether somebody else gives the methods of this class.
fn is_mixin(class: &Class) -> bool {
    class.kind == ClassKind::Mixin || class.mixin.is_some()
}

/// The value of the field or its `lazy` expression: `Shop.@name`.
fn is_field(function: &Function) -> bool {
    function.name.contains(".@")
}

impl Merge<'_> {
    fn run(&mut self) -> Option<Reload> {
        let (old, new) = (self.old, self.new);
        if old.has_boundary != new.has_boundary || old.is_checked != new.is_checked {
            return None;
        }
        let new_classes = self.match_classes()?;
        let new_enums = self.match_enums()?;
        self.match_constants()?;
        self.declare_params(&new_classes, &new_enums)?;

        let (pairs, added, gone) = self.match_functions()?;
        let changed = self.changed(&pairs);
        let actors = self.compare_classes(&changed)?;
        self.compare_enums()?;
        self.compare_rest(&changed)?;
        self.check_functions(&pairs, &changed, &added)?;
        self.check_keys(&changed, &added)?;
        if self.map.has_failed {
            return None;
        }

        let mut functions = old.functions.clone();
        // The numbers of new functions have already been given out.
        let hole = &old.functions[Program::LOOP];
        functions.resize(old.functions.len() + added.len(), hole.clone());
        let mut dead = self.dead.clone();
        let mut moved = HashMap::new();
        for id in &changed {
            let place = pairs[id];
            let archive = functions.len();
            let body = functions[place].clone();
            self.bury(&mut functions, &body, place, archive, &mut dead);
            functions.push(body);
            dead.insert(archive);
            moved.insert(place, archive);
        }
        for id in &gone {
            let body = functions[*id].clone();
            self.bury(&mut functions, &body, *id, *id, &mut dead);
            dead.insert(*id);
        }
        for id in changed.iter().chain(&added) {
            self.number_codes(*id, &mut functions, hole);
        }
        for id in &dead {
            ids::function(
                &mut Old {
                    fields: &self.fields,
                    is_plain: false,
                },
                &mut functions[*id],
            );
        }
        if dead.iter().any(|id| spawns_gone(&functions[*id])) {
            return None;
        }
        let numbers = self.map.funcs.clone().into_iter();
        let numbers: Vec<_> = numbers.chain(self.map.codes.clone()).collect();
        for (from, to) in numbers.into_iter().chain([(Program::MAIN, Program::MAIN)]) {
            let mut function = new.functions[from].clone();
            ids::function(&mut self.map, &mut function);
            functions[to] = function;
        }

        let program = Program {
            functions,
            classes: Table::new(self.classes(&new_classes), old.types.clone()),
            enums: Table::new(self.enums(&new_enums), old.types.clone()),
            constants: self.constants(),
            configs: self.configs(false),
            types: old.types.clone(),
            // Nobody runs them here.
            tests: Vec::new(),
            before_worker: Vec::new(),
            root: old.root.clone(),
            on_error: new.on_error.map(|func| self.map.funcs[&func]),
            misses: [0, 1].map(|id| self.library_class(new.misses[id], old.misses[id])),
            code_errors: self.code_errors(),
            duration: self.library_class(new.duration, old.duration),
            is_checked: new.is_checked,
            has_boundary: new.has_boundary,
            created: Default::default(),
            tracked: Default::default(),
        };
        if self.map.has_failed {
            return None;
        }
        Some(Reload {
            moved,
            classes: self.touched(&changed, &added),
            memoized: memoized(&program),
            actors,
            version: Version {
                program: Rc::new(program),
                sources: Rc::default(),
                dead,
            },
        })
    }

    // Numbers

    /// The numbers of classes that the running program does not have.
    fn match_classes(&mut self) -> Option<Vec<ClassId>> {
        let names = |program: &Program| {
            let tests = test_classes(program);
            let real = program.classes.iter().enumerate();
            let real = real.filter(|(id, class)| !tests.contains(id) && class.mixin.is_none());
            let names = real.map(|(id, class)| {
                let of = class.extension.as_ref().map(|one| one.name.clone());
                (id, (class.name.clone(), of))
            });
            numbered(names)
        };
        let known: HashMap<_, _> = names(self.old).into_iter().map(|(a, b)| (b, a)).collect();
        let mut found = HashSet::new();
        for (id, key) in names(self.new) {
            let Some(place) = known.get(&key) else {
                continue;
            };
            found.insert(*place);
            self.map.classes[id] = Some(*place);
            // The copies of mixins stand right above their type.
            let (mut a, mut b) = (*place, id);
            loop {
                let (up, new_up) = (self.old.classes[a].parent, self.new.classes[b].parent);
                let is_copy = |program: &Program, id: Option<ClassId>| {
                    id.filter(|id| program.classes[*id].mixin.is_some())
                };
                match (is_copy(self.old, up), is_copy(self.new, new_up)) {
                    (Some(up), Some(new_up)) => {
                        self.map.classes[new_up] = Some(up);
                        (a, b) = (up, new_up);
                    }
                    (None, None) => break,
                    _ => return None,
                }
            }
        }
        let is_gone = known.iter().any(|((name, _), id)| {
            // A type of the library is taken only when somebody names it.
            !found.contains(id) && library::find(&name.0).is_none()
        });
        if is_gone {
            return None;
        }
        let mut added = Vec::new();
        let tests = test_classes(self.new);
        for (id, class) in self.new.classes.iter().enumerate() {
            if tests.contains(&id) || self.map.classes[id].is_some() {
                continue;
            }
            if class.extension.is_some() || class.single.is_some() {
                return None;
            }
            self.map.classes[id] = Some(self.old.classes.len() + added.len());
            added.push(id);
        }
        for (id, class) in self.new.classes.iter().enumerate() {
            let Some(place) = self.known_class(id) else {
                continue;
            };
            // The actors are found by their keys.
            let key = |class: &Class| Some(class.fields[class.keyed?.key].name.clone());
            if key(class) != key(&self.old.classes[place]) {
                return None;
            }
            let fields = self.old.classes[place].fields.iter();
            let fields = fields.map(|field| class.field(&field.name)).collect();
            self.fields.insert(place, fields);
        }
        Some(added)
    }

    /// The number of a class that the running program already has.
    fn known_class(&self, id: ClassId) -> Option<ClassId> {
        self.map.classes[id].filter(|place| *place < self.old.classes.len())
    }

    /// Values of a class that the new version does not use can still be there.
    fn library_class(&self, new: Option<ClassId>, old: Option<ClassId>) -> Option<ClassId> {
        new.map_or(old, |id| self.map.classes[id])
    }

    fn code_errors(&self) -> Vec<ClassId> {
        let new = self.new.code_errors.iter();
        let new: Option<Vec<ClassId>> = new.map(|id| self.map.classes[*id]).collect();
        match new {
            Some(new) if !new.is_empty() => new,
            _ => self.old.code_errors.clone(),
        }
    }

    fn match_enums(&mut self) -> Option<Vec<usize>> {
        let names = |program: &Program| {
            let names = program.enums.iter().map(|of| of.name.clone());
            numbered(names.enumerate())
        };
        let mut known: HashMap<_, _> = names(self.old).into_iter().map(|(a, b)| (b, a)).collect();
        let mut added = Vec::new();
        for (id, key) in names(self.new) {
            let place = known.remove(&key);
            self.map.enums[id] = Some(place.unwrap_or_else(|| {
                added.push(id);
                self.old.enums.len() + added.len() - 1
            }));
        }
        known.is_empty().then_some(added)
    }

    fn match_constants(&mut self) -> Option<()> {
        let names = |program: &Program| {
            let names = program
                .constants
                .iter()
                .map(|constant| constant.name.clone());
            numbered(names.enumerate())
        };
        let mut known: HashMap<_, _> = names(self.old).into_iter().map(|(a, b)| (b, a)).collect();
        for (id, key) in names(self.new) {
            self.map.constants[id] = Some(known.remove(&key)?);
        }
        known.is_empty().then_some(())
    }

    /// `T` of a declaration that has not changed is the same `T`.
    fn pair_params(&mut self, old: &[usize], new: &[usize]) -> Option<()> {
        let pairs = new.iter().copied().zip(old.iter().copied());
        self.map.params.extend(pairs);
        (old.len() == new.len()).then_some(())
    }

    fn declare_params(&mut self, classes: &[ClassId], enums: &[usize]) -> Option<()> {
        let (old, new) = (self.old, self.new);
        for (id, class) in new.classes.iter().enumerate() {
            let Some(place) = self.known_class(id) else {
                continue;
            };
            let known = &old.classes[place];
            self.pair_params(&known.params, &class.params)?;
            if let (Some(known), Some(extension)) = (&known.extension, &class.extension) {
                self.pair_params(&known.params, &extension.params)?;
            }
            for method in &class.methods {
                if let Some(known) = known.method(&method.name) {
                    self.pair_params(&known.forall, &method.forall)?;
                }
            }
        }
        for (id, of) in new.enums.iter().enumerate() {
            let place = self.map.enums[id].filter(|place| *place < old.enums.len());
            if let Some(place) = place {
                self.pair_params(&old.enums[place].params, &of.params)?;
            }
        }
        for id in classes {
            let class = &new.classes[*id];
            let params = class.params.iter().map(|id| self.map.param_id(*id));
            let params: Vec<usize> = params.collect();
            let place = self.map.classes[*id]?;
            old.types
                .declare(Ty::of_class(class.kind, place), params.into());
        }
        for id in enums {
            let params = new.enums[*id].params.iter();
            let params: Vec<usize> = params.map(|id| self.map.param_id(*id)).collect();
            old.types
                .declare(Ty::Enum(self.map.enums[*id]?), params.into());
        }
        Some(())
    }

    /// The old number of each new function that has one, the functions without it, and timers and
    /// `on` that are not there any more.
    fn match_functions(&mut self) -> Option<Matched> {
        let names = |program: &Program, class: &dyn Fn(ClassId) -> Option<ClassId>| {
            let codes = all_codes(program);
            let tests = test_classes(program);
            let named = (Program::FIRST_OWN..program.functions.len())
                .filter(|id| !codes.contains(id) && !is_test(program, &tests, *id));
            let named = named.map(|id| {
                let function = &program.functions[id];
                let class = function.class.and_then(class);
                (id, (function.name.clone(), class, function.is_default))
            });
            named.collect::<Vec<_>>()
        };
        let old_names = names(self.old, &|class| Some(class));
        let old_names = old_names
            .into_iter()
            .filter(|(id, _)| !self.dead.contains(id));
        let mut known: HashMap<_, _> = numbered(old_names)
            .into_iter()
            .map(|(a, b)| (b, a))
            .collect();
        let new_names = numbered(names(self.new, &|class| self.map.classes[class]).into_iter());
        let mut pairs = HashMap::from([(Program::MAIN, Program::MAIN)]);
        let mut added = Vec::new();
        for (id, key) in new_names {
            let place = known.remove(&key);
            let place = place.unwrap_or_else(|| {
                added.push(id);
                self.old.functions.len() + added.len() - 1
            });
            self.map.funcs.insert(id, place);
            if place < self.old.functions.len() {
                let (old, new) = (&self.old.functions[place], &self.new.functions[id]);
                self.pair_params(&old.forall, &new.forall)?;
                pairs.insert(id, place);
            }
        }
        // Values of fields are compared together with the fields.
        let gone = known.into_values().filter(|id| {
            let function = &self.old.functions[*id];
            !is_library(function) && !is_field(function)
        });
        let gone: Vec<FuncId> = gone.collect();
        let mut names = gone.iter().map(|id| &self.old.functions[*id].name);
        names
            .all(|name| is_hidden(name))
            .then_some((pairs, added, gone))
    }

    // Comparison

    fn plain(&mut self, id: FuncId) -> Function {
        let mut function = self.new.functions[id].clone();
        ids::function(&mut Plain(&mut self.map), &mut function);
        function
    }

    fn plain_old(&self, id: FuncId) -> Function {
        let mut function = self.old.functions[id].clone();
        let mut old = Old {
            fields: &self.fields,
            is_plain: true,
        };
        ids::function(&mut old, &mut function);
        function
    }

    /// Whether the functions do the same together with their blocks. Then `codes` gets the pairs of
    /// the blocks.
    fn is_same(&mut self, old: FuncId, new: FuncId, codes_of: &mut Vec<(FuncId, FuncId)>) -> bool {
        if self.plain_old(old) != self.plain(new) {
            return false;
        }
        let pairs = codes(&self.old.functions[old]).into_iter();
        let pairs = pairs.zip(codes(&self.new.functions[new]));
        pairs.into_iter().all(|(old, new)| {
            codes_of.push((new, old));
            self.is_same(old, new, codes_of)
        })
    }

    /// The new functions with another body.
    fn changed(&mut self, pairs: &HashMap<FuncId, FuncId>) -> BTreeSet<FuncId> {
        let mut changed = BTreeSet::new();
        for (id, place) in pairs {
            let mut codes = Vec::new();
            if self.is_same(*place, *id, &mut codes) {
                self.map.codes.extend(codes);
            } else {
                changed.insert(*id);
            }
        }
        changed
    }

    /// Actors whose fields, timers or types after `on` have changed.
    fn compare_classes(
        &mut self,
        changed: &BTreeSet<FuncId>,
    ) -> Option<HashMap<ClassId, Vec<Option<FieldId>>>> {
        let mut actors = HashMap::new();
        for id in 0..self.new.classes.len() {
            let Some(place) = self.known_class(id) else {
                continue;
            };
            let mut known = self.old.classes[place].clone();
            let mut class = self.new.classes[id].clone();
            let values = class.fields.iter();
            let mut values = values.flat_map(|field| [field.default, field.lazy]);
            let has_new_value = values.any(|func| func.is_some_and(|func| changed.contains(&func)));
            let timers = class.method(START_TIMERS);
            let has_new_timers = timers.is_some_and(|timers| changed.contains(&timers.func))
                || hidden_names(&known) != hidden_names(&class);
            // Nobody can create the marks of a ready list again.
            let marks = written_marks(self.old, self.texts, place);
            if marks != written_marks(self.new, self.map.places.new, id) {
                return None;
            }
            for one in [&mut known, &mut class] {
                forget_functions(one);
            }
            ids::class(
                &mut Old {
                    fields: &self.fields,
                    is_plain: true,
                },
                &mut known,
            );
            ids::class(&mut Plain(&mut self.map), &mut class);
            if class.is_actor() && (has_new_value || has_new_timers || class.fields != known.fields)
            {
                actors.insert(place, given(&known, &class)?);
                known.fields.clone_from(&class.fields);
            }
            compare_methods(&mut known, &mut class)?;
            if known != class {
                return None;
            }
        }
        Some(actors)
    }

    fn compare_enums(&mut self) -> Option<()> {
        for (id, of) in self.new.enums.iter().enumerate() {
            let place = self.map.enums[id]?;
            let Some(known) = self
                .old
                .enums
                .get(place)
                .filter(|_| place < self.old.enums.len())
            else {
                continue;
            };
            let mut of = of.clone();
            ids::variants(&mut self.map, &mut of);
            if of != *known {
                return None;
            }
        }
        Some(())
    }

    /// The commands of the file and constants.
    fn compare_rest(&mut self, changed: &BTreeSet<FuncId>) -> Option<()> {
        if changed.contains(&Program::MAIN) {
            return None;
        }
        for (id, constant) in self.new.constants.iter().enumerate() {
            let known = &self.old.constants[self.map.constants[id]?];
            let ty = self.map.translate(constant.ty);
            if known.ty != ty
                || known.is_shared != constant.is_shared
                || known.func.is_some() != constant.func.is_some()
                || constant.func.is_some_and(|func| changed.contains(&func))
            {
                return None;
            }
        }
        if self.old.on_error.is_some() != self.new.on_error.is_some() {
            return None;
        }
        if self.root()? != self.old.root {
            return None;
        }
        let mut known = self.old.configs.clone();
        for config in &mut known {
            config.settings.iter_mut().for_each(no_place);
        }
        let mut configs = self.configs(true);
        for list in [&mut known, &mut configs] {
            list.sort_by_key(|config| config.constant);
        }
        (known == configs).then_some(())
    }

    fn check_functions(
        &mut self,
        pairs: &HashMap<FuncId, FuncId>,
        changed: &BTreeSet<FuncId>,
        added: &[FuncId],
    ) -> Option<()> {
        for id in changed {
            let (old, new) = (self.plain_old(pairs[id]), self.plain(*id));
            let class = new.class.map(|class| &self.old.classes[class]);
            let is_fixed = class.is_some_and(|class| {
                is_mixin(class)
                    || class.invariants.contains(&pairs[id])
                    || is_field(&new) && !class.is_actor()
            });
            if is_fixed || !is_same_call(&old, &new) {
                return None;
            }
        }
        for id in added {
            let new = &self.new.functions[*id];
            let class = new.class.and_then(|class| self.known_class(class));
            if class.is_some_and(|class| is_mixin(&self.old.classes[class])) {
                return None;
            }
            // A parameter of an old function has got a default value.
            if new.is_default {
                let name = new.name.rsplit_once('.').map(|(name, _)| name);
                let is_known = |other: &FuncId| {
                    let other = &self.new.functions[*other];
                    Some(&*other.name) == name && other.class == new.class
                };
                if pairs.keys().any(is_known) {
                    return None;
                }
            }
        }
        Some(())
    }

    /// The keys that are already in `Hash` and `Set` lie there by their own `hash` and `==`.
    fn check_keys(&self, changed: &BTreeSet<FuncId>, added: &[FuncId]) -> Option<()> {
        let is_old = |id: &FuncId| {
            let class = self.new.functions[*id].class;
            class.is_some_and(|class| self.known_class(class).is_some())
        };
        let touched: HashSet<FuncId> = added.iter().filter(|id| is_old(id)).copied().collect();
        let touched = &touched | &changed.iter().copied().collect();
        if touched.is_empty() {
            return Some(());
        }
        let mut names = HashSet::new();
        let mut seen = HashSet::new();
        let mut left = Vec::new();
        for (id, class) in self.new.classes.iter().enumerate() {
            if self.known_class(id).is_some() {
                let own = ["hash", "=="].into_iter();
                let own = own.filter_map(|name| Some(class.method(name)?.func));
                left.extend(own.filter(|func| !is_library(&self.new.functions[*func])));
            }
        }
        while let Some(func) = left.pop() {
            if touched.contains(&func) {
                return None;
            }
            if !seen.insert(func) {
                continue;
            }
            for block in &self.new.functions[func].blocks {
                for instr in &block.instrs {
                    let mut calls = Vec::new();
                    reached(self.new, &instr.kind, &mut left, &mut calls);
                    for name in calls {
                        if names.insert(name.clone()) {
                            self.add_methods(&name, &mut left);
                        }
                    }
                }
            }
        }
        Some(())
    }

    /// Everything that a call with this name can run.
    fn add_methods(&self, name: &str, left: &mut Vec<FuncId>) {
        for class in self.new.classes.iter().filter(|class| !class.group) {
            if let Some(method) = class.method(name) {
                left.push(method.func);
                left.extend(method.params.iter().filter_map(|param| param.default));
            }
            if let Some(field) = class.field(name) {
                left.extend(class.fields[field].lazy);
            }
        }
    }

    // The result

    /// The old body goes to `archive`.
    fn bury(
        &self,
        functions: &mut [Function],
        body: &Function,
        place: FuncId,
        archive: FuncId,
        dead: &mut HashSet<FuncId>,
    ) {
        for id in codes(body) {
            if dead.insert(id) {
                let inner = functions[id].clone();
                self.bury(functions, &inner, place, archive, dead);
                if functions[id].outer == Some(place) {
                    functions[id].outer = Some(archive);
                }
            }
        }
    }

    /// Gives numbers to the blocks of a new body.
    fn number_codes(&mut self, id: FuncId, functions: &mut Vec<Function>, hole: &Function) {
        for code in codes(&self.new.functions[id]) {
            if let Entry::Vacant(place) = self.map.codes.entry(code) {
                place.insert(functions.len());
                functions.push(hole.clone());
                self.number_codes(code, functions, hole);
            }
        }
    }

    fn classes(&mut self, added: &[ClassId]) -> Vec<Class> {
        let mut classes = self.old.classes.to_vec();
        for id in 0..self.new.classes.len() {
            if let Some(place) = self.known_class(id) {
                let mut class = self.new.classes[id].clone();
                ids::class(&mut self.map, &mut class);
                classes[place] = class;
            }
        }
        for id in added {
            let mut class = self.new.classes[*id].clone();
            ids::class(&mut self.map, &mut class);
            classes.push(class);
        }
        classes
    }

    fn enums(&mut self, added: &[usize]) -> Vec<Enum> {
        let mut enums = self.old.enums.to_vec();
        for id in added {
            let mut of = self.new.enums[*id].clone();
            ids::variants(&mut self.map, &mut of);
            enums.push(of);
        }
        enums
    }

    /// `supervisor Root` with the old numbers.
    fn root(&self) -> Option<Root> {
        let mut root = self.new.root.clone();
        for line in &mut root.lines {
            line.class = self.map.classes[line.class]?;
            if let Some(pool) = &mut line.pool {
                pool.place = self.map.constants[pool.place]?;
            }
        }
        for (class, func) in &mut root.handlers {
            *class = self.map.classes[*class]?;
            *func = self.map.funcs[func];
        }
        Some(root)
    }

    fn constants(&mut self) -> Vec<crate::Constant> {
        let mut constants = self.old.constants.clone();
        for (id, constant) in self.new.constants.iter().enumerate() {
            let Some(place) = self.map.constants[id] else {
                continue;
            };
            let mut constant = constant.clone();
            if let Some(span) = &mut constant.span {
                self.map.span(span);
            }
            if let Some(func) = &mut constant.func {
                self.map.func(func);
            }
            self.map.ty(&mut constant.ty);
            constants[place] = constant;
        }
        constants
    }

    fn configs(&mut self, is_plain: bool) -> Vec<crate::Config> {
        let mut configs = self.new.configs.clone();
        for config in &mut configs {
            self.map.constant(&mut config.constant);
            self.map.class(&mut config.class);
            for setting in &mut config.settings {
                self.map.ty(&mut setting.ty);
                if is_plain {
                    no_place(setting);
                } else {
                    self.map.span(&mut setting.place);
                }
            }
        }
        configs
    }

    fn touched(&self, changed: &BTreeSet<FuncId>, added: &[FuncId]) -> Vec<ClassId> {
        let functions = changed.iter().chain(added);
        let functions = functions.map(|id| &self.new.functions[*id]);
        let functions = functions.filter(|function| !is_field(function));
        let classes = functions.filter_map(|function| {
            let class = function.class.or(function.wraps)?;
            self.known_class(class)
        });
        let classes: BTreeSet<ClassId> = classes.collect();
        classes.into_iter().collect()
    }
}

fn no_place(setting: &mut crate::Setting) {
    setting.place = dzyga_syntax::Span { start: 0, end: 0 };
}

/// For each mark that an object of the class has: its method, the line with `@` and the text of the decorator.
fn written_marks<'a>(
    program: &'a Program,
    sources: &'a Sources,
    id: ClassId,
) -> Vec<(&'a str, [&'a str; 2])> {
    let marks = program.marks_of(id).map(|mark| {
        let name = &*program.functions[mark.func].name;
        (name, mark.written.map(|span| sources.text(span)))
    });
    marks.collect()
}

/// Numbers of functions are compared separately.
fn forget_functions(class: &mut Class) {
    class.marks.clear();
    for method in &mut class.methods {
        method.func = Program::MAIN;
        for param in &mut method.params {
            param.default = param.default.map(|_| Program::MAIN);
        }
    }
    for field in &mut class.fields {
        field.lazy = field.lazy.map(|_| Program::MAIN);
        field.default = field.default.map(|_| Program::MAIN);
    }
    class.invariants.fill(Program::MAIN);
}

fn hidden_names(class: &Class) -> BTreeSet<Rc<str>> {
    let names = class.methods.iter().map(|method| method.name.clone());
    names.filter(|name| is_hidden(name)).collect()
}

/// Every old method must be there with the same first line. A mixin gives its methods to others, so
/// it cannot have new ones. After that the lists are the same. Timers and `on` can go: nobody calls them by name.
fn compare_methods(known: &mut Class, class: &mut Class) -> Option<()> {
    let old = std::mem::take(&mut known.methods);
    let new = std::mem::take(&mut class.methods);
    let mut old_named = old.iter().filter(|method| !is_hidden(&method.name));
    let old_own = std::mem::take(&mut known.class_methods);
    let new_own = std::mem::take(&mut class.class_methods);
    let is_same = old_named.all(|method| new.contains(method))
        && old_own.iter().all(|method| new_own.contains(method));
    let has_more = new.len() > old.len() || new_own.len() > old_own.len();
    (is_same && !(has_more && is_mixin(known))).then_some(())
}

/// Which values from `spawn` fit the new fields. `None` if there is nowhere to take a value from.
fn given(old: &Class, new: &Class) -> Option<Vec<Option<FieldId>>> {
    let has_value = |field: &crate::Field| field.default.is_some() || field.lazy.is_some();
    let fields = new.fields.iter().map(|field| {
        let place = old.field(&field.name);
        let place = place.filter(|place| {
            let known = &old.fields[*place];
            known.ty == field.ty && (has_value(field) || !has_value(known))
        });
        if place.is_none() && !has_value(field) {
            return None;
        }
        // `spawn` does not take a `lazy`.
        Some(place.filter(|_| field.lazy.is_none()))
    });
    fields.collect()
}

/// Whether calls of the old function can call the new one.
fn is_same_call(old: &Function, new: &Function) -> bool {
    old.params == new.params
        && old.vars[..old.params] == new.vars[..new.params]
        && old.wraps == new.wraps
        && old.refuses == new.refuses
        && old.passes == new.passes
        && old.borrows == new.borrows
        && old.kept == new.kept
        && old.block_params == new.block_params
        && old.block == new.block
        && old.rest == new.rest
        && old.is_dynamic == new.is_dynamic
        && old.leaves == new.leaves
        && old.forall == new.forall
        && old.result == new.result
}

/// Whether the function gives `spawn` a field that is no longer there.
fn spawns_gone(function: &Function) -> bool {
    let mut instrs = function.blocks.iter().flat_map(|block| &block.instrs);
    instrs.any(|instr| match &instr.kind {
        InstrKind::Spawn { values, .. } => values.iter().any(|(field, _)| *field == GONE),
        _ => false,
    })
}

fn memoized(program: &Program) -> HashSet<FuncId> {
    let blocks = program.functions.iter().flat_map(|one| &one.blocks);
    let instrs = blocks.flat_map(|block| &block.instrs);
    let slots = instrs.filter_map(|instr| match &instr.kind {
        InstrKind::Recall(recall) => Some(recall.slot.func),
        _ => None,
    });
    slots.collect()
}

/// What the instruction can call: functions and names of methods.
fn reached(program: &Program, kind: &InstrKind, left: &mut Vec<FuncId>, names: &mut Vec<Rc<str>>) {
    let mut call = |name: &str| names.push(name.into());
    if let Some(BlockSource::Code(func)) = kind.block() {
        left.push(*func);
    }
    match kind {
        InstrKind::Place(read) => reached(program, read, left, names),
        InstrKind::Call { func, .. } | InstrKind::Lambda { func, .. } => left.push(*func),
        InstrKind::Const(id) => left.extend(program.constants[*id].func),
        InstrKind::Spread(spread) => match &spread.call {
            SpreadCall::Function { func, params, .. } => {
                left.push(*func);
                left.extend(params.iter().filter_map(|param| param.default));
            }
            SpreadCall::Method { name, .. } => {
                call(name);
                call("each");
            }
            SpreadCall::Block { .. } | SpreadCall::Array => {}
        },
        InstrKind::Method { name, .. } | InstrKind::Member { name, .. } => {
            call(name);
            // Methods of `Enumerable` run it.
            call("each");
        }
        InstrKind::Field { class, field, .. } => {
            left.extend(program.classes[*class].fields[*field].lazy);
        }
        InstrKind::SetName { name, .. } => call(&format!("{name}=")),
        InstrKind::Index { .. } => call("[]"),
        InstrKind::SetIndex { .. } => call("[]="),
        InstrKind::Binary { op, .. } => {
            call(op.text());
            match op {
                BinaryOp::NotEq => call("=="),
                _ if op.is_order() => call("<=>"),
                _ => {}
            }
        }
        InstrKind::Unary(op, _) => match op {
            UnaryOp::Neg => call("-@"),
            UnaryOp::Not | UnaryOp::BitNot | UnaryOp::Truth => {}
        },
        InstrKind::Text(_) | InstrKind::Shown(_) => call("to_s"),
        InstrKind::Hash(_) => call("hash"),
        InstrKind::Walk { .. } => call("each"),
        InstrKind::New(class) | InstrKind::Build { class, .. } => {
            let fields = program.classes[*class].fields.iter();
            left.extend(fields.filter_map(|field| field.default));
        }
        _ => {}
    }
}
