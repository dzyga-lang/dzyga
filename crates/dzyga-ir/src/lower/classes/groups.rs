//! Test groups. A group is a hidden class: `let` in it is a `lazy` field, `before`, `after` and
//! `it` are functions with an object, a nested group is its subclass, and `include` works as in any
//! class. The class has no name in the program. `test_setup` is around all groups. With `include` it
//! is a set of hidden mixins, one for each tag, and its hooks belong to them. Each group or test
//! where the tag first appears includes the mixin of the tag. Without `include` its functions have
//! no object.

use std::rc::Rc;

use dzyga_syntax::ast::{
    Body, Class, ClassKind, Group, GroupItem, GroupItemKind, GroupName, Hook, Let, Method, Test,
    TestOptions, TestSetup,
};
use dzyga_syntax::{Error, Span};

use super::inherit::{field_name, show_signature, show_type};
use super::mixins::{Include, Link};
use super::{BUILTIN_TYPES, ClassInfo, FieldInfo, LetType};
use crate::lower::matchers::lower_should;
use crate::lower::scopes::{Missing, Scope};
use crate::lower::typing::{ConstCode, Late, LetCode};
use crate::lower::{Builder, Context, Item, LocalKind, Owner, Place, Ty, end_of};
use crate::names::SELF;
use crate::{ClassId, End, FieldId, FuncId, Function, InstrKind, VarId};

/// Which hidden class of tests this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hidden {
    No,
    Group,
    /// Of one test that has mixins from `test_setup` and no group with them.
    Test,
    /// A mixin with a part of `test_setup` and its copies.
    Setup,
}

/// `before`, `after` or `around`: its function and the tests it is for.
#[derive(Clone)]
struct HookInfo {
    func: HookFunc,
    word: Span,
    tag: Option<String>,
}

#[derive(Clone, Copy)]
enum HookFunc {
    One(FuncId),
    /// Each copy of this mixin has its own function with this number in the copy.
    OfMixin(ClassId, usize),
}

impl HookInfo {
    fn new(hook: &Hook, func: HookFunc) -> Self {
        Self {
            func,
            word: hook.word,
            tag: hook.tag.clone(),
        }
    }
}

/// `test_setup`: what it gives to every test.
pub struct SetupInfo {
    place: Span,
    timeout: Option<f64>,
    workers: Vec<HookInfo>,
    hooks: Hooks,
    /// The tag of each hidden mixin.
    mixins: Vec<(Option<String>, ClassId)>,
}

#[derive(Clone, Default)]
struct Hooks {
    /// In the order they run.
    before: Vec<HookInfo>,
    after: Vec<HookInfo>,
    /// From the outside in.
    around: Vec<HookInfo>,
}

impl Hooks {
    /// Adds the hooks of a group to the ones around it.
    fn add<'a>(&mut self, items: impl Iterator<Item = (&'a GroupItemKind, HookFunc)>) {
        let mut after = Vec::new();
        for (item, func) in items {
            match item {
                GroupItemKind::Before(hook) => self.before.push(HookInfo::new(hook, func)),
                GroupItemKind::After(hook) => after.push(HookInfo::new(hook, func)),
                GroupItemKind::Around(hook) => self.around.push(HookInfo::new(hook, func)),
                _ => {}
            }
        }
        self.after.splice(0..0, after.into_iter().rev());
    }
}

/// What a nested group gets from the groups around.
#[derive(Clone, Default)]
struct Around {
    /// The groups from the outside in.
    groups: Vec<ClassId>,
    /// See `Test::included`.
    included: Vec<Span>,
    hooks: Hooks,
    options: TestOptions,
}

/// How many `around` one test can have: they run inside each other.
const MAX_AROUND: usize = 100;

impl Around {
    /// Adds what is written for a group or a test. The closest value wins, tags add up.
    fn add_options(&mut self, options: &TestOptions) {
        for tag in &options.tags {
            if !self.options.tags.contains(tag) {
                self.options.tags.push(tag.clone());
            }
        }
        self.options.timeout = options.timeout.or(self.options.timeout);
        self.options.serial = options.serial.or(self.options.serial);
    }
}

/// `let` in tests that stands for `abstract def` of a mixin. The types of `let` are not known while
/// classes are collected, so they are compared later.
pub struct LetNeed {
    class: ClassId,
    field: FieldId,
    ty: Ty,
    place: Span,
    mixin: ClassId,
    /// `abstract def` as it is written.
    text: String,
}

/// The parts of a group that have a function, with their numbers in the group.
fn parts(group: &Group) -> impl Iterator<Item = (usize, &GroupItem)> {
    let has_function = |item: &&GroupItem| {
        !matches!(
            item.kind,
            GroupItemKind::Group(_) | GroupItemKind::Behaves(_)
        )
    };
    group.items.iter().filter(has_function).enumerate()
}

fn hook_of(item: &GroupItemKind) -> (&Hook, &'static str) {
    match item {
        GroupItemKind::Before(hook) => (hook, "<before>"),
        GroupItemKind::After(hook) => (hook, "<after>"),
        GroupItemKind::Around(hook) => (hook, "<around>"),
        _ => unreachable!("it is not a part of `test_setup`"),
    }
}

// Lowering

/// Adds the functions of `test_setup` that have no object.
pub fn lower_setup(cx: &mut Context, setup: &TestSetup, functions: &mut Vec<Function>) {
    for hook in &setup.workers {
        lower_hook(cx, hook, Owner::FILE, "<before_worker>", functions);
    }
    if setup.mixins.is_empty() {
        for item in &setup.hooks {
            let (hook, name) = hook_of(item);
            lower_hook(cx, hook, Owner::FILE, name, functions);
        }
    }
}

/// Adds the hooks of `test_setup` if this class is one of its mixins or a copy of it.
pub fn lower_hooks(cx: &mut Context, id: ClassId, functions: &mut Vec<Function>) {
    let Some(hooks) = cx.hooks.get(&cx.classes[id].home()).cloned() else {
        return;
    };
    for item in &*hooks {
        let (hook, name) = hook_of(item);
        lower_hook(cx, hook, Owner::of_object(cx, id), name, functions);
    }
}

/// Adds the functions of the group in the order of the file. The groups inside are separate items.
pub fn lower_group(cx: &mut Context, id: ClassId, group: &Group, functions: &mut Vec<Function>) {
    let count = cx.error_count();
    lower_group_code(cx, id, group, functions);
    let note = cx.inserted(id);
    if !note.is_empty() {
        let sets = cx.sets.clone();
        cx.tell_once(count, &sets, &note);
    }
}

fn lower_group_code(cx: &mut Context, id: ClassId, group: &Group, functions: &mut Vec<Function>) {
    cx.check_group_name(group);
    if cx.classes[id].broken {
        return;
    }
    super::lower_class(cx, id, &group.class, functions);
    let owner = Owner::of_object(cx, id);
    let first = cx.classes[id].code;
    for (place, item) in parts(group) {
        match &item.kind {
            GroupItemKind::Test(test) => lower_test(cx, first + place, test, Some(id), functions),
            GroupItemKind::Should(should) => lower_should(cx, id, should, functions),
            hook => {
                let (hook, name) = hook_of(hook);
                lower_hook(cx, hook, owner, name, functions);
            }
        }
    }
}

/// `test` or `it`. `func` is the number of its function.
pub fn lower_test(
    cx: &mut Context,
    func: FuncId,
    test: &Test,
    group: Option<ClassId>,
    functions: &mut Vec<Function>,
) {
    let class = cx.test_classes.get(&func).copied().or(group);
    if class.is_some_and(|class| cx.classes[class].broken) {
        return;
    }
    let owner = class.map_or(Owner::FILE, |class| Owner::of_object(cx, class));
    lower_body(cx, &test.body, None, owner, "<test>".into(), functions);
}

/// `let` of a group or a mixin.
pub fn lower_let(cx: &mut Context, id: ClassId, value: &Let, functions: &mut Vec<Function>) {
    let owner = Owner::of_object(cx, id);
    if let Some(ty) = value.ty.as_ref().filter(|_| cx.classes[id].link.is_none()) {
        cx.check_type(owner.scope, ty);
    }
    let code = std::slice::from_ref(&value.value);
    let mut function = Builder::new(cx, Place::Value, owner, functions.len(), code);
    function.group_object(value.value.span);
    let result = function.let_value(id, value);
    function.end(End::Return(result));
    functions.push(function.finish(format!("<let {}>", value.name), 1));
}

fn lower_hook(
    cx: &mut Context,
    hook: &Hook,
    owner: Owner,
    name: &str,
    functions: &mut Vec<Function>,
) {
    let param = hook.param.as_ref();
    let param = param.map(|(param, span)| (param.as_str(), *span, name == "<around>"));
    lower_body(cx, &hook.body, param, owner, name.into(), functions);
}

/// Commands of a test, `before` or `after`. The parameter is `example` of `around` if the last part
/// is `true`, otherwise a number.
fn lower_body(
    cx: &mut Context,
    body: &Body,
    param: Option<(&str, Span, bool)>,
    owner: Owner,
    name: String,
    functions: &mut Vec<Function>,
) {
    let mut function = Builder::new(cx, Place::Test, owner, functions.len(), body);
    let object = owner.object.then(|| (SELF, Ty::Unknown, end_of(body)));
    let number = param.filter(|(_, _, is_example)| !is_example);
    let number = number.map(|(name, span, _)| (name, Ty::Int, span));
    function.params(object.into_iter().chain(number));
    if let Some((name, _, true)) = param {
        let (in_lambda, of_test) = (false, true);
        function.add_local(name, LocalKind::Call { in_lambda, of_test });
    }
    for statement in body {
        function.statement(statement);
    }
    let nil = function.emit(InstrKind::Nil, end_of(body));
    function.end(End::Return(nil));
    let params = usize::from(owner.object) + usize::from(number.is_some());
    functions.push(function.finish(name, params));
}

/// All tests in the order of the files.
pub fn list_tests(cx: &mut Context, items: &[Item]) -> Vec<crate::Test> {
    let around = cx.around_tests();
    let mut tests = Vec::new();
    let mut groups = items.iter().filter_map(|item| match item {
        Item::Group(id, group) => Some((*id, *group)),
        _ => None,
    });
    for item in items {
        match item {
            Item::Test(func, test, span) => {
                tests.extend(cx.describe_test(*func, test, *span, &around));
            }
            // The groups inside are listed together with the group around them.
            Item::Group(id, _) if cx.outer_group(*id).is_none() => {
                cx.list_group(&mut groups, &around, &mut tests);
            }
            _ => {}
        }
    }
    tests
}

impl Context {
    // Collecting

    pub fn collect_setup<'a>(
        &mut self,
        setup: &'a TestSetup,
        place: Span,
        items: &mut Vec<Item<'a>>,
        next_id: &mut FuncId,
    ) {
        for hook in &setup.hooks {
            self.collect_item_stubs(hook, items, next_id);
        }
        items.push(Item::Setup(setup));
        let first = *next_id;
        *next_id += setup.workers.len();
        let mut mixins: Vec<(Option<String>, ClassId)> = Vec::new();
        let mut funcs = Vec::new();
        if setup.mixins.is_empty() {
            funcs.extend((0..setup.hooks.len()).map(|i| HookFunc::One(*next_id + i)));
            *next_id += setup.hooks.len();
        } else {
            let first = self.classes.len();
            // A tag without its own `include` sees what all tests see.
            let place_of = |tag: &Option<String>| {
                let place = setup.mixins.iter().position(|one| one.tag == *tag);
                place.unwrap_or(0)
            };
            let mut hooks = vec![Vec::new(); setup.mixins.len()];
            for item in &setup.hooks {
                let place = place_of(&hook_of(item).0.tag);
                funcs.push(HookFunc::OfMixin(first + place, hooks[place].len()));
                hooks[place].push(item.clone());
            }
            for (one, hooks) in setup.mixins.iter().zip(hooks) {
                let id = self.classes.len();
                self.hooks.insert(id, Rc::new(hooks));
                self.collect_hidden(&one.class, "test_setup", Hidden::Setup, None, next_id);
                items.push(Item::Class(id, &one.class));
                mixins.push((one.tag.clone(), id));
            }
        }
        if let Some(known) = self.setup.as_ref().map(|known| known.place) {
            let word = Span {
                start: place.start,
                end: place.start + "test_setup".len(),
            };
            let message = "there can only be one `test_setup` in a program".into();
            self.repeated(word, message, known);
            return;
        }
        let workers = setup.workers.iter().enumerate();
        let workers = workers.map(|(i, hook)| HookInfo::new(hook, HookFunc::One(first + i)));
        let mut hooks = Hooks::default();
        hooks.add(setup.hooks.iter().zip(funcs));
        self.setup = Some(SetupInfo {
            place,
            timeout: setup.timeout,
            workers: workers.collect(),
            hooks,
            mixins,
        });
    }

    fn collect_hidden(
        &mut self,
        class: &Class,
        name: &str,
        hidden: Hidden,
        outer: Option<ClassId>,
        next_id: &mut FuncId,
    ) -> ClassId {
        let id = self.classes.len();
        self.collect_class(class, name.into(), Scope::FILE, next_id);
        let info = self.class_mut(id);
        info.hidden = hidden;
        info.parent = outer;
        if let Some(outer) = outer {
            self.outer_groups.insert(id, outer);
        }
        id
    }

    pub fn collect_group<'a>(
        &mut self,
        group: &'a Group,
        outer: Option<ClassId>,
        items: &mut Vec<Item<'a>>,
        next_id: &mut FuncId,
    ) {
        for item in &group.items {
            self.collect_item_stubs(&item.kind, items, next_id);
        }
        let name = match &group.name {
            GroupName::Text(name) => name.clone(),
            GroupName::Path(path) => path.join("::"),
        };
        let id = self.collect_hidden(&group.class, &name, Hidden::Group, outer, next_id);
        self.class_mut(id).code = *next_id;
        *next_id += parts(group).count();
        self.own_tags.insert(id, group.options.tags.clone());
        if let Some(place) = group.included {
            self.included.insert(id, place);
        }
        items.push(Item::Group(id, group));
        for item in &group.items {
            if let GroupItemKind::Group(inner) = &item.kind {
                self.collect_group(inner, Some(id), items, next_id);
            }
        }
    }

    /// A test gets its own hidden class if its tag brings mixins that its group does not have, or
    /// if it has no group.
    pub fn collect_test_classes(&mut self, items: &mut Vec<Item>, next_id: &mut FuncId) {
        let mut setups = items.iter().filter_map(|item| match item {
            Item::Setup(setup) => Some(*setup),
            _ => None,
        });
        let Some(setup) = setups.next().filter(|setup| !setup.mixins.is_empty()) else {
            return;
        };
        let mut found: Vec<(FuncId, &Test, Option<ClassId>)> = Vec::new();
        for item in items.iter() {
            match item {
                Item::Test(func, test, _) => found.push((*func, test, None)),
                Item::Group(id, group) => {
                    let first = self.classes[*id].code;
                    for (place, item) in parts(group) {
                        if let GroupItemKind::Test(test) = &item.kind
                            && !self.setup_mixins(&test.options.tags, Some(*id)).is_empty()
                        {
                            found.push((first + place, test, Some(*id)));
                        }
                    }
                }
                _ => {}
            }
        }
        for (func, test, group) in found {
            let class = &setup.test_class;
            let id = self.collect_hidden(class, &test.name, Hidden::Test, group, next_id);
            self.own_tags.insert(id, test.options.tags.clone());
            self.test_classes.insert(func, id);
            items.push(Item::OwnClass(class));
        }
    }

    /// Where this group from `shared_examples` stands, for an error in it. Empty for others.
    fn inserted(&self, id: ClassId) -> String {
        let around = std::iter::successors(Some(id), |id| self.outer_group(*id));
        let names = around.filter_map(|id| self.included.get(&id));
        let places = names.filter_map(|name| self.places.get(&name.start));
        let places: Vec<&str> = places.map(String::as_str).collect();
        if places.is_empty() {
            return String::new();
        }
        format!(". Included at: {}", places.join(", "))
    }

    /// The group around this one.
    fn outer_group(&self, id: ClassId) -> Option<ClassId> {
        // Not `parent`: a class with an error loses it.
        self.outer_groups.get(&id).copied()
    }

    /// The mixins of `test_setup` for these tags that the classes around do not have yet.
    fn setup_mixins(&self, tags: &[String], around: Option<ClassId>) -> Vec<ClassId> {
        let Some(setup) = &self.setup else {
            return Vec::new();
        };
        if setup.mixins.is_empty() {
            return Vec::new();
        }
        let has = |tag: &String| {
            let mut line = std::iter::successors(around, |id| self.outer_group(*id));
            line.any(|id| self.own_tags[&id].contains(tag))
        };
        let new = setup.mixins.iter().filter(|(tag, _)| match tag {
            None => around.is_none(),
            Some(tag) => tags.contains(tag) && !has(tag),
        });
        new.map(|(_, id)| *id).collect()
    }

    /// The mixins of the class with the ones from `test_setup` before them. `includes` are the
    /// written ones of all classes.
    pub fn with_setup(&self, id: ClassId, includes: &[Vec<Include>]) -> Vec<Include> {
        let info = &self.classes[id];
        let mut all = Vec::new();
        if matches!(info.hidden, Hidden::Group | Hidden::Test) {
            for mixin in self.setup_mixins(&self.own_tags[&id], info.parent) {
                let place = self.setup.as_ref().map(|setup| setup.place);
                let inside = &includes[mixin];
                let place = inside.first().map(|one| one.place).or(place);
                let own = Include {
                    mixin,
                    place: place.expect("the mixin is from `test_setup`"),
                    is_weak: true,
                };
                let inside = inside.iter().map(|one| Include {
                    is_weak: true,
                    ..*one
                });
                all.extend(inside.chain([own]));
            }
        }
        all.extend(&includes[id]);
        all
    }

    /// Whether tests can have these mixins, or a type can if it is not a test.
    pub fn fit_tests(&mut self, id: ClassId, includes: &[Include]) -> bool {
        let info = &self.classes[id];
        let in_tests = info.hidden != Hidden::No;
        if !in_tests && info.kind == ClassKind::Mixin {
            return true;
        }
        for include in includes {
            let mixin = &self.classes[include.mixin];
            let title = mixin.title();
            let library = self.mixins_of(Some(include.mixin)).into_iter();
            let mut library = library.chain([include.mixin]);
            let library = library.find(|id| self.classes[*id].library.is_some());
            let mut fields = mixin.fields.iter();
            let problem = if !in_tests {
                fields.find(|field| field.is_let).map(|field| {
                    format!("it has `let {}`, and `let` is only for tests", field.name)
                })
            } else if let Some(library) = library {
                let library = self.classes[library].title();
                Some(format!("{library} is for types, and this is a test"))
            } else {
                fields.find(|field| !field.is_let).map(|field| {
                    let name = &field.name;
                    format!(
                        "it has field `{name}`, and tests have only `let`. Write `let {name} = ...` \
                         in the mixin"
                    )
                })
            };
            if let Some(problem) = problem {
                let message = format!("{title} cannot be included here: {problem}");
                self.error(include.place, message);
                return false;
            }
        }
        true
    }

    /// Adds `let` to the description of its class, or replaces the one from the ancestors. For a
    /// copy of a mixin `class` is the text of the mixin.
    pub(super) fn join_let(
        &mut self,
        info: &mut ClassInfo,
        mut field: FieldInfo,
        link: Option<&Link>,
        class: &Class,
    ) {
        let name = field.name.clone();
        let mut lets = class.lets.iter();
        let value = lets.find(|value| *value.name == *name);
        let value = value.expect("it is written in this class");
        let scope = info.scope;
        let written = value.ty.clone().map(|ty| Rc::new(LetType { ty, scope }));
        field.let_type.clone_from(&written);
        if let Some(method) = info.method(&name).filter(|method| !method.is_abstract) {
            let owner = self.classes[method.owner].title();
            let message = format!("`{name}` is a method of {owner}, choose another name for `let`");
            self.error(value.name_span, message);
            return;
        }
        let Some(known) = info.field(&name) else {
            if link.is_none() {
                let code = ConstCode {
                    scope: info.scope,
                    ty: value.ty.clone(),
                    value: value.value.clone(),
                };
                let code = LetCode {
                    name: value.name.clone(),
                    span: value.name_span,
                    ty: Ty::Never,
                    code: Rc::new(code),
                };
                self.lets.insert((info.id, info.fields.len()), code);
            }
            info.fields.push(field);
            return;
        };
        if !info.fields[known].is_let {
            // A mixin with a field and the same `let`: tests will not take it.
            info.fields[known] = field;
            return;
        }
        let parent = info.parent.expect("the known `let` comes from there");
        let first = self.first_let(parent, known);
        let known_type = info.fields[known].let_type.clone();
        if let (Some(ty), Some(known)) = (&value.ty, &known_type)
            && !self.same_types(scope, ty, known.scope, &known.ty)
        {
            let known = show_type(&known.ty);
            let what = match self.classes[first.0].hidden {
                Hidden::Group => format!("the outer `let {name}`"),
                _ => format!("`let {name}` of {}", self.classes[first.0].title()),
            };
            let message =
                format!("{what} has another type, write the same one: `let {name} : {known}`");
            self.error(value.name_span, message);
        }
        if value.ty.is_none() {
            field.bang = info.fields[known].bang;
            field.let_type = known_type;
        }
        if link.is_none_or(|link| !link.is_weak) {
            info.fields[known] = field;
        }
    }

    /// `let` of `info` stands for `need` of a mixin.
    pub(super) fn need_let(&mut self, info: &ClassInfo, link: &Link, need: &Method) {
        let field = info.field(field_name(&need.def.name));
        let field = field.expect("this is how the `let` was found");
        let scope = self.classes[link.mixin].scope;
        let ty = need.def.result.as_ref();
        let ty = ty.map_or(Ty::Nil, |ty| self.written(scope, ty));
        self.let_needs.push(LetNeed {
            class: info.id,
            field,
            ty,
            place: link.place,
            mixin: link.mixin,
            text: show_signature(need),
        });
    }

    pub fn check_let_needs(&mut self) {
        for need in std::mem::take(&mut self.let_needs) {
            let (first, field) = self.first_let(need.class, need.field);
            self.find_late_type(Late::Let(first, field));
            let ty = self.let_type(first, field);
            self.needed_lets.insert((need.class, need.field), need.ty);
            if ty.is_known() && need.ty.is_known() && !self.same(ty, need.ty) {
                let known = &self.classes[need.class].fields[need.field];
                let (name, own) = (known.name.clone(), known.owner == need.class);
                let place = if own { known.written.1 } else { need.place };
                let (ty, mixin) = (self.type_name(ty), self.classes[need.mixin].title());
                let message = format!("`let {name}` is `{ty}`, but {mixin} needs `{}`", need.text);
                self.type_error(place, message);
                self.wrong_lets.insert(need.class);
            }
        }
    }

    /// The type of the value in this field when nothing else will be lowered.
    pub fn final_let(&self, class: ClassId, field: FieldId) -> Ty {
        let first = self.first_let(class, field);
        match self.let_type(first.0, first.1) {
            ty if ty.is_known() && ty != Ty::Never && !self.is_dynamic_let(first) => ty,
            _ => {
                let around = std::iter::successors(Some(class), |id| self.outer_group(*id));
                let mut needed = around.filter_map(|id| self.needed_lets.get(&(id, field)));
                needed.next().copied().unwrap_or_default()
            }
        }
    }

    // The list of tests

    /// What `test_setup` gives to every test, also to those above it.
    fn around_tests(&self) -> Around {
        let Some(setup) = &self.setup else {
            return Around::default();
        };
        Around {
            groups: Vec::new(),
            included: Vec::new(),
            hooks: setup.hooks.clone(),
            options: TestOptions {
                timeout: setup.timeout,
                ..TestOptions::default()
            },
        }
    }

    /// Adds the tests of the first of these groups and of the groups inside it.
    fn list_group<'a>(
        &mut self,
        groups: &mut impl Iterator<Item = (ClassId, &'a Group)>,
        around: &Around,
        tests: &mut Vec<crate::Test>,
    ) {
        let (id, group) = groups
            .next()
            .expect("groups are listed as they were collected");
        let first = self.classes[id].code;
        let mut inner = around.clone();
        inner.groups.push(id);
        inner.included.extend(group.included);
        inner.add_options(&group.options);
        let hooks = parts(group);
        inner
            .hooks
            .add(hooks.map(|(place, item)| (&item.kind, HookFunc::One(first + place))));
        let mut place = 0;
        for item in &group.items {
            match &item.kind {
                GroupItemKind::Group(_) => {
                    self.list_group(groups, &inner, tests);
                    continue;
                }
                GroupItemKind::Behaves(_) => continue,
                GroupItemKind::Test(test) => {
                    tests.extend(self.describe_test(first + place, test, item.span, &inner));
                }
                GroupItemKind::Should(should) => {
                    let test = Test {
                        name: should.text.clone(),
                        name_span: should.span,
                        options: TestOptions::default(),
                        body: Vec::new(),
                        stubs: Vec::new(),
                        example: None,
                    };
                    tests.extend(self.describe_test(first + place, &test, item.span, &inner));
                }
                _ => {}
            }
            place += 1;
        }
    }

    fn describe_test(
        &mut self,
        func: FuncId,
        test: &Test,
        span: Span,
        around: &Around,
    ) -> Option<crate::Test> {
        let mut all = around.clone();
        all.add_options(&test.options);
        let tags = all.options.tags;
        let last = around.groups.last();
        let object = self.test_classes.get(&func).or(last).copied();
        if object.is_some_and(|object| self.classes[object].broken) {
            return None;
        }
        let chosen = |hooks: &[HookInfo]| -> Vec<(FuncId, Span)> {
            let is_for = |hook: &&HookInfo| hook.tag.as_ref().is_none_or(|tag| tags.contains(tag));
            let hooks = hooks.iter().filter(is_for);
            hooks
                .map(|hook| (self.hook_func(hook.func, object), hook.word))
                .collect()
        };
        let before = chosen(&all.hooks.before);
        let after = chosen(&all.hooks.after);
        let wraps = chosen(&all.hooks.around);
        if let Some((_, word)) = wraps.get(MAX_AROUND) {
            let message = format!("a test cannot have more than {MAX_AROUND} `around`");
            let is_told = self.errors.iter().any(|error| error.span == *word);
            if !is_told {
                self.error(*word, message);
            }
        }
        let funcs = |hooks: Vec<(FuncId, Span)>| hooks.into_iter().map(|(func, _)| func).collect();
        Some(crate::Test {
            groups: around.groups.clone(),
            included: around.included.clone(),
            object,
            name: test.name.clone(),
            span,
            name_span: test.name_span,
            timeout: all.options.timeout,
            serial: all.options.serial.unwrap_or(false),
            around: wraps,
            before: funcs(before),
            func,
            errors: test
                .example
                .as_ref()
                .map_or(Vec::new(), |one| one.errors.clone()),
            after: funcs(after),
            tags,
        })
    }

    /// The function of the hook for a test with an object of this class.
    fn hook_func(&self, func: HookFunc, object: Option<ClassId>) -> FuncId {
        match func {
            HookFunc::One(func) => func,
            HookFunc::OfMixin(mixin, place) => {
                let mut line =
                    std::iter::successors(object, |id: &ClassId| self.classes[*id].parent);
                let copy = line.find(|id| {
                    let link = self.classes[*id].link.as_ref();
                    link.is_some_and(|link| link.mixin == mixin)
                });
                let copy = copy.expect("a test with this tag has the mixin of the tag");
                self.classes[copy].code + place
            }
        }
    }

    pub fn before_worker(&self) -> Vec<(FuncId, Span)> {
        let workers = self.setup.iter().flat_map(|setup| &setup.workers);
        workers
            .map(|hook| (self.hook_func(hook.func, None), hook.word))
            .collect()
    }

    // Other

    /// A name from the program must exist in it.
    fn check_group_name(&mut self, group: &Group) {
        let path = match &group.name {
            GroupName::Text(_) => return,
            GroupName::Path(path) => path,
        };
        let name = path.join("::");
        let names: Vec<&str> = path.iter().map(String::as_str).collect();
        let problem = match self.find_path(Scope::FILE, &names) {
            Ok(_) | Err(Missing::Told | Missing::Parent(_)) => None,
            Err(_) if BUILTIN_TYPES.contains(&names[0]) => Some(format!(
                "`{name}` is not a name from the program, write the group name in quotes: \
                 `\"{name}\"`"
            )),
            Err(Missing::Error(_)) if names.len() == 1 => {
                Some(format!("there is no name `{name}` in the program"))
            }
            Err(Missing::Error(message)) => Some(message),
        };
        if let Some(message) = problem {
            self.error(group.name_span, message);
        }
    }
}

impl Context {
    /// Whether only tests can have this class or mixin.
    pub fn is_for_tests(&self, class: Option<ClassId>) -> bool {
        class.is_some_and(|id| {
            let class = &self.classes[id];
            let text = &self.classes[class.home()];
            class.hidden != Hidden::No || text.fields.iter().any(|field| field.is_let)
        })
    }
}

impl Owner {
    /// Code with an object of this class: of a group, its test or a mixin.
    pub fn of_object(cx: &Context, class: ClassId) -> Self {
        Self {
            scope: cx.classes[class].scope,
            class: Some(class),
            object: true,
        }
    }
}

impl Builder<'_> {
    /// The hidden object of the group with its `let`.
    pub fn group_object(&mut self, span: Span) {
        self.params(std::iter::once((SELF, Ty::Unknown, span)));
    }

    /// The value of `let` in this group or mixin.
    fn let_value(&mut self, class: ClassId, value: &Let) -> VarId {
        let place = value.value.span;
        let info = &self.cx.classes[class];
        let link = info.link.clone();
        let first = info.field(&value.name);
        let first = first.map(|field| self.cx.first_let(class, field));
        let written = info.field(&value.name);
        let written = written.and_then(|field| info.fields[field].let_type.clone());
        let mut want = written.map_or(Ty::Unknown, |known| self.cx.written(known.scope, &known.ty));
        let mut known_differs = false;
        if let Some((first, field)) = first
            && first != class
            && !self.cx.is_dynamic(place)
            && !self.cx.is_dynamic_let((first, field))
        {
            self.cx.find_late_type(Late::Let(first, field));
            let known = self.cx.let_type(first, field);
            if let Some(link) = &link {
                // The mixin with its own `let` is right, it does not fit this group.
                let own = self.cx.classes[link.mixin].field(&value.name);
                let own = own.map(|field| self.cx.first_let(link.mixin, field));
                if let Some((class, field)) = own.filter(|own| *own != (first, field)) {
                    self.cx.find_late_type(Late::Let(class, field));
                    let own = self.cx.let_type(class, field);
                    if own.is_known() && known.is_known() && !self.cx.same(known, own) {
                        let (known, own) = (self.cx.type_name(known), self.cx.type_name(own));
                        let (name, mixin) = (&value.name, self.cx.classes[class].title());
                        let message = format!(
                            "{mixin} cannot be included here: its `let {name}` is `{own}`, but there \
                             already is `let {name}` with the type `{known}`"
                        );
                        let span = link.place;
                        self.cx.let_errors.push(Error { span, message });
                        self.cx.wrong_lets.insert(link.host);
                        known_differs = true;
                    }
                }
            }
            if known_differs {
                // It is enough to tell once.
            } else if value.ty.is_some() && !self.cx.same(known, want) {
                let (known, want) = (self.cx.type_name(known), self.cx.type_name(want));
                let name = &value.name;
                let message =
                    format!("the outer `let {name}` is `{known}`, but this one is `{want}`");
                self.type_error(value.name_span, message);
            } else if !want.is_known() {
                want = known;
            }
        }
        let result = self.value_as(&value.value, want);
        if want.is_known() {
            self.expect(want, result, place);
        }
        result
    }

    /// The code of a test, `let`, `before` or `after` in a group. The object there is hidden:
    /// `self` is not allowed.
    pub fn in_group(&self) -> bool {
        self.class
            .is_some_and(|id| self.cx.classes[id].hidden != Hidden::No)
    }
}
