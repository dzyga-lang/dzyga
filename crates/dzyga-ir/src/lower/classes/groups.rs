//! Test groups. A group is a hidden class: `let` in it is a `lazy` field, `before`, `after` and
//! `it` are functions with an object, and a nested group is its subclass. The class has no name, so
//! the texts of errors do not mention it.

use std::collections::HashSet;
use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{
    Body, ClassKind, Group, GroupItem, GroupItemKind, GroupName, Let, Test, Type,
};

use super::{BUILTIN_TYPES, ClassInfo, FieldInfo};
use crate::lower::scopes::{Missing, Scope};
use crate::lower::typing::{ConstCode, Late, LetCode};
use crate::lower::{Builder, Context, Owner, Place, Ty, bang, end_of};
use crate::names::SELF;
use crate::{Access, Bang, ClassId, End, FuncId, Function, InstrKind, VarId};

/// What a nested group gets from the groups around.
#[derive(Clone, Default)]
pub struct Around<'a> {
    /// The groups from the outside in.
    groups: Vec<ClassId>,
    /// In the order they run.
    before: Vec<FuncId>,
    after: Vec<FuncId>,
    /// `let` with a written type.
    types: Vec<(&'a str, &'a Type)>,
}

impl<'a> Around<'a> {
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
        | GroupItemKind::Test(_) => 1,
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
            GroupItemKind::Before(_) => inner.before.push(next),
            GroupItemKind::After(_) => after.push(next),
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
            GroupItemKind::Before(body) => {
                lower_body(cx, body, owner, "<before>".into(), functions);
            }
            GroupItemKind::After(body) => lower_body(cx, body, owner, "<after>".into(), functions),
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
    tests.push(crate::Test {
        groups: around.groups.clone(),
        name: test.name.clone(),
        span,
        name_span: test.name_span,
        before: around.before.clone(),
        func: functions.len(),
        after: around.after.clone(),
    });
    let name = format!("<test{}>", tests.len());
    lower_body(cx, &test.body, owner, name, functions);
}

/// Commands of a test, `before` or `after`.
fn lower_body(
    cx: &mut Context,
    body: &Body,
    owner: Owner,
    name: String,
    functions: &mut Vec<Function>,
) {
    let mut function = Builder::new(cx, Place::Test, owner, functions.len(), body);
    let object = owner.object.then(|| (SELF, Ty::Unknown, end_of(body)));
    function.params(object.into_iter());
    for statement in body {
        function.statement(statement);
    }
    let nil = function.emit(InstrKind::Nil, end_of(body));
    function.end(End::Return(nil));
    functions.push(function.finish(name, usize::from(owner.object)));
}

impl Context {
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
