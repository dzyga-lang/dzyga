//! Test groups. A group is a hidden class: `let` in it is a `lazy` field, `before`, `after` and
//! `it` are functions with an object, and a nested group is its subclass. The class has no name, so
//! the texts of errors do not mention it. `test_setup` is around all groups, but it has no `let`, so
//! its functions have no object.

use std::collections::HashSet;
use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{
    Body, ClassKind, Group, GroupItem, GroupItemKind, GroupName, Hook, Let, Test, TestOptions,
    TestSetup, Type,
};

use super::{BUILTIN_TYPES, ClassInfo, FieldInfo};
use crate::lower::scopes::{Missing, Scope};
use crate::lower::typing::{ConstCode, Late, LetCode};
use crate::lower::{Builder, Context, LocalKind, Owner, Place, Ty, bang, end_of};
use crate::names::SELF;
use crate::{Access, Bang, ClassId, End, FuncId, Function, InstrKind, VarId};

/// What a nested group gets from the groups around.
#[derive(Clone, Default)]
pub struct Around<'a> {
    /// The groups from the outside in.
    groups: Vec<ClassId>,
    /// In the order they run.
    before: Vec<HookInfo>,
    after: Vec<HookInfo>,
    /// From the outside in.
    around: Vec<HookInfo>,
    options: TestOptions,
    /// `let` with a written type.
    types: Vec<(&'a str, &'a Type)>,
}

/// `before`, `after` or `around`: its function and the tests it is for.
#[derive(Clone)]
struct HookInfo {
    func: FuncId,
    word: Span,
    tag: Option<String>,
}

impl HookInfo {
    fn new(hook: &Hook, func: FuncId) -> Self {
        Self {
            func,
            word: hook.word,
            tag: hook.tag.clone(),
        }
    }

    fn is_for(&self, tags: &[String]) -> bool {
        self.tag.as_ref().is_none_or(|tag| tags.contains(tag))
    }
}

/// `test_setup`: what it gives to every test.
pub struct SetupInfo {
    place: Span,
    timeout: Option<f64>,
    workers: Vec<HookInfo>,
    before: Vec<HookInfo>,
    after: Vec<HookInfo>,
    around: Vec<HookInfo>,
}

/// How many `around` one test can have: they run inside each other.
const MAX_AROUND: usize = 100;

impl<'a> Around<'a> {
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

    fn ty(&self, name: &str) -> Option<&'a Type> {
        let mut types = self.types.iter();
        types.find(|(known, _)| *known == name).map(|(_, ty)| *ty)
    }
}

/// How many functions the group gives. Their numbers are given out in advance.
pub fn count_functions(group: &Group) -> usize {
    group.items.iter().map(count).sum()
}

fn count(item: &GroupItem) -> usize {
    match &item.kind {
        GroupItemKind::Group(group) => count_functions(group),
        GroupItemKind::Let(_)
        | GroupItemKind::Before(_)
        | GroupItemKind::After(_)
        | GroupItemKind::Around(_)
        | GroupItemKind::Test(_) => 1,
    }
}

pub fn count_setup(setup: &TestSetup) -> usize {
    setup.workers.len() + setup.hooks.len()
}

/// Adds the functions of `test_setup`.
pub fn lower_setup(cx: &mut Context, setup: &TestSetup, functions: &mut Vec<Function>) {
    for hook in &setup.workers {
        lower_hook(cx, hook, Owner::FILE, "<before_worker>", functions);
    }
    for hook in &setup.hooks {
        match hook {
            GroupItemKind::Before(hook) => {
                lower_hook(cx, hook, Owner::FILE, "<before>", functions);
            }
            GroupItemKind::After(hook) => lower_hook(cx, hook, Owner::FILE, "<after>", functions),
            GroupItemKind::Around(hook) => {
                lower_hook(cx, hook, Owner::FILE, "<around>", functions);
            }
            GroupItemKind::Let(_) | GroupItemKind::Test(_) | GroupItemKind::Group(_) => {
                unreachable!("the parser does not allow it in `test_setup`")
            }
        }
    }
}

/// Adds the functions of the group in file order and its tests.
pub fn lower_group<'a>(
    cx: &mut Context,
    group: &'a Group,
    around: &Around<'a>,
    functions: &mut Vec<Function>,
    tests: &mut Vec<crate::Test>,
) {
    let name = cx.group_name(group);
    let id = cx.classes.len();
    let mut inner = around.clone();
    inner.add_options(&group.options);
    let mut fields = match around.groups.last() {
        Some(outer) => cx.classes[*outer].fields.clone(),
        None => Vec::new(),
    };
    let mut after = Vec::new();
    let mut next = functions.len();
    for item in &group.items {
        match &item.kind {
            GroupItemKind::Let(value) => {
                cx.add_let(id, value, next, &mut inner, &mut fields);
            }
            GroupItemKind::Before(hook) => inner.before.push(HookInfo::new(hook, next)),
            GroupItemKind::After(hook) => after.push(HookInfo::new(hook, next)),
            GroupItemKind::Around(hook) => inner.around.push(HookInfo::new(hook, next)),
            GroupItemKind::Test(_) | GroupItemKind::Group(_) => {}
        }
        next += count(item);
    }
    inner.after.splice(0..0, after.into_iter().rev());
    cx.classes.own_mut().push(Rc::new(ClassInfo {
        id,
        kind: ClassKind::Class,
        group: true,
        is_dynamic: false,
        name,
        scope: Scope::FILE,
        parent: around.groups.last().copied(),
        params: crate::Params::default(),
        kin: None,
        link: None,
        include: None,
        library: None,
        extension: None,
        items: None,
        broken: false,
        fields,
        methods: Vec::new(),
        class_methods: Vec::new(),
        overridden: HashSet::new(),
    }));
    inner.groups.push(id);

    let owner = Owner::group(id);
    for item in &group.items {
        match &item.kind {
            GroupItemKind::Let(value) => {
                let code = std::slice::from_ref(&value.value);
                let mut function = Builder::new(cx, Place::Value, owner, functions.len(), code);
                function.group_object(item.span);
                if let Some(ty) = &value.ty {
                    function.cx.check_type(Scope::FILE, ty);
                }
                let result = function.let_value(id, value, inner.ty(&value.name));
                function.end(End::Return(result));
                functions.push(function.finish(format!("<let {}>", value.name), 1));
            }
            GroupItemKind::Before(hook) => lower_hook(cx, hook, owner, "<before>", functions),
            GroupItemKind::After(hook) => lower_hook(cx, hook, owner, "<after>", functions),
            GroupItemKind::Around(hook) => lower_hook(cx, hook, owner, "<around>", functions),
            GroupItemKind::Test(test) => {
                lower_test(cx, test, item.span, &inner, owner, functions, tests);
            }
            GroupItemKind::Group(group) => lower_group(cx, group, &inner, functions, tests),
        }
    }
}

/// `test` or `it`. `span` is the place from this word to `end`.
pub fn lower_test(
    cx: &mut Context,
    test: &Test,
    span: Span,
    around: &Around,
    owner: Owner,
    functions: &mut Vec<Function>,
    tests: &mut Vec<crate::Test>,
) {
    let mut all = around.clone();
    all.add_options(&test.options);
    let tags = all.options.tags;
    let chosen = |hooks: &[HookInfo]| -> Vec<FuncId> {
        let hooks = hooks.iter().filter(|hook| hook.is_for(&tags));
        hooks.map(|hook| hook.func).collect()
    };
    let wraps = all.around.iter().filter(|hook| hook.is_for(&tags));
    let wraps: Vec<_> = wraps.map(|hook| (hook.func, hook.word)).collect();
    if let Some((_, word)) = wraps.get(MAX_AROUND) {
        let message = format!("a test cannot have more than {MAX_AROUND} `around`");
        let is_told = cx.errors.iter().any(|error| error.span == *word);
        if !is_told {
            cx.error(*word, message);
        }
    }
    tests.push(crate::Test {
        groups: around.groups.clone(),
        name: test.name.clone(),
        span,
        name_span: test.name_span,
        timeout: all.options.timeout,
        serial: all.options.serial.unwrap_or(false),
        around: wraps,
        before: chosen(&all.before),
        func: functions.len(),
        after: chosen(&all.after),
        tags,
    });
    let name = format!("<test{}>", tests.len());
    lower_body(cx, &test.body, None, owner, name, functions);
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

impl Context {
    /// `first` is the number of the first function of this `test_setup`.
    pub fn collect_setup(&mut self, setup: &TestSetup, place: Span, first: FuncId) {
        if let Some(known) = self.setup.as_ref().map(|known| known.place) {
            let word = Span {
                start: place.start,
                end: place.start + "test_setup".len(),
            };
            let message = "there can only be one `test_setup` in a program".into();
            self.repeated(word, message, known);
            return;
        }
        let mut info = SetupInfo {
            place,
            timeout: setup.timeout,
            workers: Vec::new(),
            before: Vec::new(),
            after: Vec::new(),
            around: Vec::new(),
        };
        let workers = setup.workers.iter().enumerate();
        info.workers = workers
            .map(|(i, hook)| HookInfo::new(hook, first + i))
            .collect();
        let first = first + setup.workers.len();
        for (i, item) in setup.hooks.iter().enumerate() {
            let func = first + i;
            match item {
                GroupItemKind::Before(hook) => info.before.push(HookInfo::new(hook, func)),
                GroupItemKind::After(hook) => info.after.push(HookInfo::new(hook, func)),
                GroupItemKind::Around(hook) => info.around.push(HookInfo::new(hook, func)),
                _ => {}
            }
        }
        info.after.reverse();
        self.setup = Some(info);
    }

    /// What `test_setup` gives to every test, also to those above it.
    pub fn around_tests<'a>(&self) -> Around<'a> {
        let Some(setup) = &self.setup else {
            return Around::default();
        };
        Around {
            before: setup.before.clone(),
            after: setup.after.clone(),
            around: setup.around.clone(),
            options: TestOptions {
                timeout: setup.timeout,
                ..TestOptions::default()
            },
            ..Around::default()
        }
    }

    pub fn before_worker(&self) -> Vec<(FuncId, Span)> {
        let workers = self.setup.iter().flat_map(|setup| &setup.workers);
        workers.map(|hook| (hook.func, hook.word)).collect()
    }

    /// The name of the group. A name from the program must exist in it.
    fn group_name(&mut self, group: &Group) -> Rc<str> {
        let path = match &group.name {
            GroupName::Text(name) => return name.as_str().into(),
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
        name.into()
    }

    /// Adds `let` to the fields of the group `class` or replaces the outer one. `func` computes its
    /// value.
    fn add_let<'a>(
        &mut self,
        class: ClassId,
        value: &'a Let,
        func: FuncId,
        inner: &mut Around<'a>,
        fields: &mut Vec<FieldInfo>,
    ) {
        let name = value.name.as_str();
        match (&value.ty, inner.ty(name)) {
            (Some(ty), Some(known)) if !self.same_type(Scope::FILE, ty, known) => {
                let known = super::inherit::show_type(known);
                let message = format!(
                    "the outer `let {name}` has another type, write the same one: \
                     `let {name} : {known}`"
                );
                self.error(value.name_span, message);
            }
            (Some(ty), None) => inner.types.push((name, ty)),
            _ => {}
        }
        let ty = inner.ty(name);
        let field = FieldInfo {
            name: name.into(),
            access: Access::Read,
            ty: Ty::Unknown,
            written: ("".into(), value.name_span),
            // Without a type it is unknown whether it can be `nil`, so `!` is allowed.
            bang: ty.map_or(Bang::Optional, |ty| bang(Some(ty))),
            default: Some(func),
            lazy: true,
            is_dynamic: false,
            owner: class,
            own: true,
        };
        if let Some(known) = fields.iter_mut().find(|known| *known.name == *name) {
            *known = field;
            return;
        }
        let code = ConstCode {
            scope: Scope::FILE,
            ty: value.ty.clone(),
            value: value.value.clone(),
        };
        let code = LetCode {
            name: name.into(),
            span: value.name_span,
            ty: Ty::Never,
            code: Rc::new(code),
        };
        self.lets.insert((class, fields.len()), code);
        fields.push(field);
    }
}

impl Owner {
    /// The code of a test group.
    pub fn group(class: ClassId) -> Self {
        Self {
            class: Some(class),
            object: true,
            ..Self::FILE
        }
    }
}

impl Builder<'_> {
    /// The hidden object of the group with its `let`.
    pub fn group_object(&mut self, span: Span) {
        self.params(std::iter::once((SELF, Ty::Unknown, span)));
    }

    /// The value of `let` in this group. `written` is its type if this group or a group around has
    /// written it.
    fn let_value(&mut self, group: ClassId, value: &Let, written: Option<&Type>) -> VarId {
        let place = value.value.span;
        let field = self.cx.classes[group].field(&value.name);
        let first = field.map(|field| (self.cx.first_let(group, field), field));
        let mut want = self.hint(written);
        if let Some((first, field)) = first
            && first != group
            && !self.cx.is_dynamic(place)
        {
            self.cx.find_late_type(Late::Let(first, field));
            let known = self.cx.let_type(first, field);
            if value.ty.is_some() && !self.cx.same(known, want) {
                let (known, want) = (self.cx.type_name(known), self.cx.type_name(want));
                let name = &value.name;
                let message =
                    format!("the outer `let {name}` is `{known}`, but this one is `{want}`");
                self.type_error(value.name_span, message);
            } else if written.is_none() {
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
        self.class.is_some_and(|id| self.cx.classes[id].group)
    }
}
