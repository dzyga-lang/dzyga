//! Наследование: порядок классов, поля и методы родителя, проверка имён и сигнатур, `super`.

use std::collections::HashSet;
use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{
    Arg, BlockArg, Class, ClassKind, Def, Field, Method, Param, Type, TypeKind,
};

use super::{ClassInfo, FieldInfo, MethodInfo, is_operator, setter_name};
use crate::lower::scopes::{Missing, ScopeId};
use crate::lower::{Builder, Context, Hint, Item, LocalKind, super_params};
use crate::{Access, Bang, BlockSource, ClassId, FieldId, InstrKind, VarId};

impl Context {
    /// Дополняет описания классов тем, что они получают от родителей. Обходим без рекурсии:
    /// цепочка классов в файле может быть любой длины.
    pub fn inherit(&mut self, items: &[Item]) {
        let classes = items.iter().filter_map(|item| match item {
            Item::Class(_, class) => Some(*class),
            Item::Def(..) | Item::Enum(..) | Item::Const(..) | Item::Test(..) | Item::Group(_) => {
                None
            }
        });
        let old = self.old_classes.clone();
        let first_new = old.len();
        let classes: Vec<&Class> = old.iter().map(Rc::as_ref).chain(classes).collect();
        let found = self.find_parents(&classes, first_new);
        let mut broken: Vec<bool> = found.iter().map(Result::is_err).collect();
        let mut parents: Vec<Option<ClassId>> =
            found.into_iter().map(|p| p.unwrap_or_default()).collect();

        // Классы в таком порядке, что родитель раньше наследника.
        let mut order = Vec::new();
        let mut ready = vec![false; classes.len()];
        ready[..first_new].fill(true);
        let mut around = vec![false; classes.len()];
        for first in 0..classes.len() {
            // От наследника к предкам, пока не дойдём до готового.
            let mut path: Vec<ClassId> = Vec::new();
            let mut next = Some(first);
            while let Some(id) = next.filter(|id| !ready[*id]) {
                if around[id] {
                    let last = *path.last().expect("этот класс уже встретили");
                    self.circle(classes[last], id);
                    parents[last] = None;
                    broken[last] = true;
                    break;
                }
                around[id] = true;
                path.push(id);
                next = parents[id];
            }
            for id in path.into_iter().rev() {
                ready[id] = true;
                broken[id] |= parents[id].is_some_and(|parent| broken[parent]);
                order.push(id);
            }
        }
        // Типы в сигнатурах ищем и у предков других классов, поэтому сначала родители у всех.
        for id in first_new..classes.len() {
            let class = self.class_mut(id);
            class.broken = broken[id];
            class.parent = parents[id].filter(|_| !broken[id]);
        }
        self.fill_hints(items);
        for id in order.into_iter().filter(|id| !broken[*id]) {
            self.add_inherited(id, parents[id], &classes);
        }
        if self.in_console {
            let new = classes[first_new..].iter();
            self.old_classes
                .extend(new.map(|class| Rc::new(without_bodies(class))));
        }
    }

    fn circle(&mut self, class: &Class, ancestor: ClassId) {
        let span = class.parent.as_ref().expect("родитель здесь есть").span;
        let name = &self.classes[ancestor].name;
        let message = format!("класс `{name}` наследует сам себя");
        self.error(span, message);
    }

    /// Находит родителя каждого класса. `Err`, если родитель неверный: ошибка уже записана.
    /// Для `Admin::Item` сначала может понадобиться родитель `Admin`. У классов до `first_new`
    /// он уже известен.
    fn find_parents(
        &mut self,
        classes: &[&Class],
        first_new: usize,
    ) -> Vec<Result<Option<ClassId>, ()>> {
        #[derive(Clone, Copy)]
        enum State {
            New,
            Searching,
            Done(Result<Option<ClassId>, ()>),
        }
        let old = self.classes[..first_new].iter();
        let old = old.map(|class| State::Done(Ok(class.parent)));
        let mut states: Vec<State> = old.collect();
        states.resize(classes.len(), State::New);
        for first in 0..classes.len() {
            if !matches!(states[first], State::New) {
                continue;
            }
            states[first] = State::Searching;
            let mut path = vec![first];
            while let Some(id) = path.last().copied() {
                let known = |class: ClassId| match states[class] {
                    State::Done(Ok(parent)) => Ok(parent),
                    State::Done(Err(())) => Err(Missing::Told),
                    State::New | State::Searching => Err(Missing::Parent(class)),
                };
                let parent = classes[id].parent.as_ref();
                let found = parent.map(|parent| self.find_parent(id, &parent.path, &known));
                let result = match found.transpose() {
                    Ok(parent) => Ok(parent),
                    Err(Missing::Parent(other)) if matches!(states[other], State::New) => {
                        states[other] = State::Searching;
                        path.push(other);
                        continue;
                    }
                    Err(Missing::Parent(other)) => {
                        self.circle(classes[id], other);
                        Err(())
                    }
                    Err(Missing::Error(message)) => {
                        let span = parent.expect("его и искали").span;
                        self.error(span, message);
                        Err(())
                    }
                    Err(Missing::Told) => Err(()),
                };
                states[id] = State::Done(result);
                path.pop();
            }
        }
        let results = states.into_iter().map(|state| match state {
            State::Done(result) => result,
            State::New | State::Searching => unreachable!("обошли все классы"),
        });
        results.collect()
    }

    fn class_mut(&mut self, id: ClassId) -> &mut ClassInfo {
        Rc::get_mut(&mut self.classes[id]).expect("описания классов ещё никому не отдали")
    }

    /// Проверяет поля и методы класса и собирает его описание. Описание родителя уже готово.
    fn add_inherited(&mut self, id: ClassId, parent_id: Option<ClassId>, classes: &[&Class]) {
        let class = classes[id];
        let parent = parent_id.map(|parent| self.classes[parent].clone());
        let own = self.class_mut(id);
        let own_fields = std::mem::take(&mut own.fields);
        let own_methods = std::mem::take(&mut own.methods);
        let own_class_methods = std::mem::take(&mut own.class_methods);
        let mut info = ClassInfo {
            id,
            kind: own.kind,
            group: false,
            name: own.name.clone(),
            scope: own.scope,
            parent: parent_id,
            broken: false,
            fields: Vec::new(),
            methods: Vec::new(),
            class_methods: Vec::new(),
            overridden: HashSet::new(),
        };
        if let Some(parent) = &parent {
            let fields = parent.fields.iter().cloned();
            info.fields = fields.map(|f| FieldInfo { own: false, ..f }).collect();
            info.methods = parent.methods.clone();
            info.class_methods = parent.class_methods.clone();
        }

        // У `message`, которого нет в тексте `error`, пары не будет.
        let mut written = class.fields.iter();
        for field in own_fields {
            if let (Some(parent), Some(written)) = (&parent, written.next()) {
                self.check_field_name(parent, info.scope, written, classes);
            }
            match info.field(&field.name) {
                Some(known) if info.fields[known].access != Access::Private => {
                    let known = &mut info.fields[known];
                    known.default = field.default.or(known.default);
                    known.own = true;
                }
                Some(known) => info.fields[known] = field,
                None => info.fields.push(field),
            }
        }

        let names: Vec<Rc<str>> = own_methods.iter().map(|m| m.name.clone()).collect();
        let (on_class, on_object): (Vec<&Method>, Vec<&Method>) =
            class.methods.iter().partition(|method| method.on_class);
        for (method, written) in own_methods.into_iter().zip(on_object) {
            let errors = self.errors.len();
            self.check_method(class, &info, written);
            let known = info.methods.iter().position(|m| m.name == method.name);
            // О двух методах с одним именем уже сказали.
            if known.is_some_and(|known| info.methods[known].from == id) {
                continue;
            }
            if let Some(parent) = &parent
                && self.errors.len() == errors
            {
                self.check_override(parent, info.scope, written, classes);
            }
            add_method(&mut info.methods, known, method);
        }
        self.check_equality(class);
        for (method, written) in own_class_methods.into_iter().zip(on_class) {
            let errors = self.errors.len();
            self.check_method(class, &info, written);
            let mut methods = info.class_methods.iter();
            let known = methods.position(|m| m.name == method.name);
            if known.is_some_and(|known| info.class_methods[known].from == id) {
                continue;
            }
            if let Some(known) = known
                && self.errors.len() == errors
            {
                let known = &info.class_methods[known];
                self.check_class_override(known, info.scope, written, classes);
            }
            add_method(&mut info.class_methods, known, method);
        }
        *self.class_mut(id) = info;
        drop(parent);
        // В консоли каждый такой вызов и так выбирают при запуске, см. `is_overridden`.
        if self.in_console {
            return;
        }
        for name in names {
            self.mark_overridden(parent_id, &name);
        }
    }

    /// Запоминает у всех предков, что этот метод, геттер или сеттер есть и у наследника.
    fn mark_overridden(&mut self, mut ancestor: Option<ClassId>, name: &Rc<str>) {
        while let Some(id) = ancestor {
            let info = self.class_mut(id);
            // Если имени нет здесь, его нет и выше. А если уже отмечено, то отмечено и выше.
            let known = info.method(name).is_some() || info.field(field_name(name)).is_some();
            if !known || !info.overridden.insert(name.clone()) {
                return;
            }
            ancestor = info.parent;
        }
    }

    // Имена, которые уже есть у родителя

    /// `scope` здесь и дальше это тело класса, который проверяем.
    fn check_field_name(
        &mut self,
        parent: &ClassInfo,
        scope: ScopeId,
        field: &Field,
        classes: &[&Class],
    ) {
        let name = &field.name;
        if let Some(id) = parent.field(name) {
            let known = &parent.fields[id];
            let owner = self.classes[known.owner].title();
            if known.access == Access::Private {
                let message = format!("`{name}` это `private` поле {owner}, назови поле иначе");
                self.error(field.span, message);
                return;
            }
            let mut fields = classes[known.owner].fields.iter();
            let first = fields.find(|field| field.name == *name);
            let first = first.expect("поле объявлено в этом классе");
            let mark = |field: &Field| field.mark.map(|(mark, _)| mark);
            let ty = show_type(&first.ty);
            let types = self.types(self.classes[known.owner].scope, scope);
            let same_marks = mark(first) == mark(field) && first.lazy == field.lazy;
            if !same_marks || !types.same(&first.ty, &field.ty) {
                let word = match known.access {
                    Access::ReadWrite => "writable ",
                    _ if known.lazy => "lazy ",
                    _ => "",
                };
                let message = format!(
                    "поле `{name}` уже есть у {owner}, тип и пометка должны быть как там: \
                     `{word}{name} : {ty}`"
                );
                self.error(field.span, message);
            } else if field.default.is_none() {
                let message = format!(
                    "поле `{name}` уже есть у {owner}. Повторяют его, только чтобы дать другое \
                     значение: `{name} : {ty} = ...`"
                );
                self.error(field.span, message);
            }
            return;
        }
        let setter = setter_name(name);
        if let Some(method) = parent.method(name).or_else(|| parent.method(&setter)) {
            let owner = self.classes[method.owner].title();
            let private = if method.private { "`private` " } else { "" };
            let message = format!(
                "`{}` это {private}метод {owner}, назови поле иначе",
                method.name
            );
            self.error(field.span, message);
        }
    }

    fn check_override(
        &mut self,
        parent: &ClassInfo,
        scope: ScopeId,
        method: &Method,
        classes: &[&Class],
    ) {
        let name = &method.def.name;
        let base = field_name(name);
        // Открытый метод переопределяют, даже если поле за геттером или сеттером `private`.
        if let Some(known) = parent.method(name).filter(|known| !known.private) {
            self.check_open(known, scope, method, classes);
            return;
        }
        let field = parent.field(base).map(|id| &parent.fields[id]);
        if let Some(field) = field {
            let owner = self.classes[field.owner].title();
            if field.access == Access::Private {
                let message = format!("`{base}` это `private` поле {owner}, назови метод иначе");
                self.error(method.span, message);
                return;
            }
        }
        // Геттер и сеттер без поля тоже занимают его имя.
        let pair = (field.is_none() && !is_operator(name)).then(|| setter_name(base));
        let mut taken = [Some(name.as_str()), Some(base), pair.as_deref()]
            .into_iter()
            .flatten()
            .filter_map(|name| parent.method(name));
        if let Some(known) = taken.find(|known| known.private) {
            let owner = self.classes[known.owner].title();
            let message = format!(
                "`{}` это `private` метод {owner}, назови метод иначе",
                known.name
            );
            self.error(method.span, message);
            return;
        }
        // Иначе код родителя с `self.name = ...` упал бы у объекта наследника.
        if let Some(field) = field.filter(|_| method.private.is_some()) {
            let owner = self.classes[field.owner].title();
            let what = if name == base {
                "геттер"
            } else {
                "сеттер"
            };
            let message =
                format!("`{base}` это открытое поле {owner}, его {what} не может быть `private`");
            self.error(method.span, message);
        }
    }

    /// `known` это `def self.` предка с тем же именем.
    fn check_class_override(
        &mut self,
        known: &MethodInfo,
        scope: ScopeId,
        method: &Method,
        classes: &[&Class],
    ) {
        if known.private {
            let owner = self.classes[known.owner].title();
            let message = format!(
                "`{}` это `private` метод {owner}, назови метод иначе",
                known.name
            );
            self.error(method.span, message);
            return;
        }
        self.check_open(known, scope, method, classes);
    }

    /// Сверяет метод с открытым методом предка.
    fn check_open(
        &mut self,
        known: &MethodInfo,
        scope: ScopeId,
        method: &Method,
        classes: &[&Class],
    ) {
        let name = &method.def.name;
        let from = &self.classes[known.from];
        let (owner, from_scope) = (from.title(), from.scope);
        if method.private.is_some() {
            let message = format!("`{name}` это открытый метод {owner}, `private` здесь лишний");
            self.error(method.span, message);
            return;
        }
        let mut methods = classes[known.from].methods.iter();
        let known = methods.find(|m| m.def.name == *name && m.on_class == method.on_class);
        let known = known.expect("метод написан в этом классе");
        self.check_signature(method, scope, known, from_scope, &owner);
    }

    /// Сравнивает типы из этих двух тел.
    fn types(&self, left: ScopeId, right: ScopeId) -> Types<'_> {
        Types {
            cx: self,
            left,
            right,
        }
    }

    /// Один ли это тип, если оба написаны в этом теле.
    pub fn same_type(&self, scope: ScopeId, a: &Type, b: &Type) -> bool {
        self.types(scope, scope).same(a, b)
    }

    /// Сверяет метод с методом родителя. `raises` и сами значения по умолчанию не смотрим.
    fn check_signature(
        &mut self,
        method: &Method,
        scope: ScopeId,
        known: &Method,
        known_scope: ScopeId,
        owner: &str,
    ) {
        let def = &method.def;
        let name = &def.name;
        let shape = |def: &Def| -> Vec<(String, bool, bool, bool)> {
            let params = def.params.iter();
            let params = params.map(|p| (p.name.clone(), p.block, p.rest, p.default.is_some()));
            params.collect()
        };
        let need = format!("как у {owner}: `{}`", show_signature(known));
        let known = &known.def;
        if shape(def) != shape(known) {
            let message = format!("параметры `{name}` должны быть {need}");
            self.error(method.span, message);
            return;
        }
        let same = |cx: &Self, a: &Option<Type>, b: &Option<Type>| match (a, b) {
            (Some(a), Some(b)) => cx.types(scope, known_scope).same(a, b),
            (None, None) => true,
            _ => false,
        };
        for (param, known) in def.params.iter().zip(&known.params) {
            if !same(self, &param.ty, &known.ty) {
                let span = param.ty.as_ref().map_or(param.span, |ty| ty.span);
                let message = format!("тип параметра `{}` должен быть {need}", param.name);
                self.error(span, message);
            }
        }
        if !same(self, &def.result, &known.result) {
            let span = def.result.as_ref().map_or(method.span, |ty| ty.span);
            self.error(span, format!("тип результата `{name}` должен быть {need}"));
        }
    }
}

/// `known` это номер метода предка с тем же именем.
fn add_method(methods: &mut Vec<MethodInfo>, known: Option<usize>, mut method: MethodInfo) {
    // Наследник может бросать меньше, а `animal.find!` работает для любого.
    let open = known.filter(|known| !methods[*known].private);
    let raises = open.map(|known| methods[known].signature.bang);
    if let Some(raises @ Bang::Raises { .. }) = raises {
        let signature = Rc::get_mut(&mut method.signature);
        let signature = signature.expect("сигнатуры ещё никому не отдали");
        signature.bang = raises;
    }
    match known {
        Some(known) if !methods[known].private => {
            let owner = methods[known].owner;
            methods[known] = MethodInfo { owner, ..method };
        }
        Some(known) => methods[known] = method,
        None => methods.push(method),
    }
}

/// Имя поля для геттера и сеттера.
fn field_name(method: &str) -> &str {
    if is_operator(method) {
        return method;
    }
    method.strip_suffix('=').unwrap_or(method)
}

// Типы: одинаковы ли они и как их показать

/// Тела, в которых написаны два типа: одна запись в них может значить разное.
struct Types<'a> {
    cx: &'a Context,
    left: ScopeId,
    right: ScopeId,
}

impl Types<'_> {
    fn all_same(&self, a: &[Type], b: &[Type]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| self.same(a, b))
    }

    /// Найденные имена сравниваем как типы, остальные как текст.
    fn same_name(&self, a: &[String], b: &[String]) -> bool {
        let left = self.cx.find_type(self.left, a);
        match (left, self.cx.find_type(self.right, b)) {
            (Some(a), Some(b)) => a == b,
            _ => a == b,
        }
    }

    fn same(&self, a: &Type, b: &Type) -> bool {
        match (&a.kind, &b.kind) {
            (TypeKind::Nil, TypeKind::Nil) => true,
            (
                TypeKind::Named { path, args },
                TypeKind::Named {
                    path: other,
                    args: others,
                },
            ) => self.same_name(path, other) && self.all_same(args, others),
            (TypeKind::Optional(a), TypeKind::Optional(b)) => self.same(a, b),
            (TypeKind::Tuple(a), TypeKind::Tuple(b)) => self.all_same(a, b),
            (
                TypeKind::Function {
                    params,
                    result,
                    raises,
                },
                TypeKind::Function {
                    params: other_params,
                    result: other_result,
                    raises: other_raises,
                },
            ) => {
                self.all_same(params, other_params)
                    && self.same(result, other_result)
                    && self.all_same(raises, other_raises)
            }
            _ => false,
        }
    }
}

fn show_types(types: &[Type]) -> String {
    let types: Vec<String> = types.iter().map(show_type).collect();
    types.join(", ")
}

pub fn show_type(ty: &Type) -> String {
    match &ty.kind {
        TypeKind::Nil => "nil".into(),
        TypeKind::Named { path, args } if args.is_empty() => path.join("::"),
        TypeKind::Named { path, args } => format!("{}({})", path.join("::"), show_types(args)),
        TypeKind::Optional(inner) => match inner.kind {
            TypeKind::Function { .. } => format!("({})?", show_type(inner)),
            _ => format!("{}?", show_type(inner)),
        },
        TypeKind::Tuple(items) => format!("({})", show_types(items)),
        TypeKind::Function {
            params,
            result,
            raises,
        } => {
            let params = match params.as_slice() {
                [param] if !matches!(param.kind, TypeKind::Function { .. }) => show_type(param),
                _ => format!("({})", show_types(params)),
            };
            let raises = match raises.as_slice() {
                [] => String::new(),
                raises => format!(" raises {}", show_types(raises)),
            };
            format!("{params} -> {}{raises}", show_type(result))
        }
    }
}

/// Первая строка `def`. Вместо значений по умолчанию многоточие: они могут быть другими.
fn show_signature(method: &Method) -> String {
    let def = &method.def;
    let params = def.params.iter().map(|param| {
        let mark = match param {
            Param { block: true, .. } => "&",
            Param { rest: true, .. } => "*",
            _ => "",
        };
        let ty = param.ty.as_ref();
        let ty = ty.map_or(String::new(), |ty| format!(" : {}", show_type(ty)));
        let default = if param.default.is_some() {
            " = ..."
        } else {
            ""
        };
        format!("{mark}{}{ty}{default}", param.name)
    });
    let params = params.collect::<Vec<_>>().join(", ");
    let params = if params.is_empty() {
        params
    } else {
        format!("({params})")
    };
    let result = match &def.result {
        None => String::new(),
        Some(ty) if matches!(ty.kind, TypeKind::Function { .. }) => {
            format!(" : ({})", show_type(ty))
        }
        Some(ty) => format!(" : {}", show_type(ty)),
    };
    let on_class = if method.on_class { "self." } else { "" };
    format!("def {on_class}{}{params}{result}", def.name)
}

/// Что вызывает `super`, если своего метода у предков нет.
enum Usual {
    Text,
    Hash,
    Same,
    Read(FieldId),
    Write(FieldId),
}

impl Builder<'_> {
    /// Даёт параметрам метода имена из `super_params`. Вызываем, пока других переменных нет.
    pub fn keep_params(&mut self) {
        let (Some(class), Some(def)) = (self.class, self.def) else {
            return;
        };
        if self.cx.classes[class].parent.is_none() {
            return;
        }
        for (i, name) in super_params(def).into_iter().enumerate() {
            // Перед параметрами может быть `self`.
            let first = usize::from(self.object);
            let kind = self.f.locals[first + i].kind.clone();
            self.f.locals.push(crate::lower::Local { name, kind });
        }
    }

    /// `super` и `super(...)`. Родитель известен заранее, поэтому это прямой вызов.
    pub fn super_call(
        &mut self,
        args: Option<&[Arg]>,
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let problem = match (self.class, self.def) {
            _ if self.in_group() => "`super` бывает только в методах класса".into(),
            _ if self.default_of.is_some() => "`super` в значении поля писать нельзя".into(),
            (Some(_), Some(_)) if self.in_param => {
                "`super` в значении параметра по умолчанию писать нельзя".into()
            }
            (Some(_), None) if self.object => "`super` в выражении `lazy` писать нельзя".into(),
            (Some(_), None) => "`super` в значении константы писать нельзя".into(),
            (Some(class), Some(def)) => {
                let class = &self.cx.classes[class];
                match class.parent {
                    Some(parent) => return self.call_parent(parent, def, args, block, span),
                    None => format!("у {} нет родителя, `super` вызвать нечего", class.title()),
                }
            }
            (None, _) => "`super` бывает только в методах класса".into(),
        };
        self.wrong_super(problem, args, block, span)
    }

    fn wrong_super(
        &mut self,
        message: String,
        args: Option<&[Arg]>,
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        self.cx.error(span, message);
        self.check_rest("super", args.unwrap_or_default(), block);
        self.emit(InstrKind::Nil, span)
    }

    fn call_parent(
        &mut self,
        parent: ClassId,
        def: &Def,
        args: Option<&[Arg]>,
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let name = &def.name;
        let parent = self.cx.classes[parent].clone();
        let method = if self.object {
            parent.method(name)
        } else {
            parent.class_method(name)
        };
        if let Some(method) = method {
            let signature = &method.signature;
            let object = self.object.then(|| self.object(span));
            if let Some(args) = args {
                return self.call_function(name, signature, object, args, block, span);
            }
            let mut values: Vec<VarId> = object.into_iter().collect();
            let mut block = None;
            for (param, local) in def.params.iter().zip(super_params(def)) {
                if param.block {
                    block = self.super_block(&local, span);
                } else {
                    let value = self.super_param(&local, span);
                    // Родитель получает элементы, а не сам массив, поэтому у него он свой.
                    values.push(if param.rest {
                        self.emit(InstrKind::Splat(value), span)
                    } else {
                        value
                    });
                }
            }
            let call = InstrKind::Call {
                func: signature.id,
                args: values,
                block,
            };
            return self.emit(call, span);
        }

        if !self.object {
            let title = parent.title();
            let message = format!("у {title} и его предков нет метода `self.{name}`");
            return self.wrong_super(message, args, block, span);
        }

        let field = parent.field(field_name(name));
        let usual = match (name.as_str(), field) {
            ("to_s", _) => Usual::Text,
            ("==", _) => Usual::Same,
            (_, Some(field)) if name.ends_with('=') => Usual::Write(field),
            (_, Some(field)) => Usual::Read(field),
            ("hash", None) => Usual::Hash,
            (_, None) => {
                let message = format!("у {} и его предков нет метода `{name}`", parent.title());
                return self.wrong_super(message, args, block, span);
            }
        };
        let hint = match usual {
            Usual::Write(field) => parent.fields[field].hint.clone(),
            _ => Hint::default(),
        };
        // У `==` и сеттера один параметр, у `to_s`, `hash` и геттера их нет.
        let param = def.params.first();
        let value = match (args, param) {
            (None, None) => None,
            (Some([]), None) if block.is_none() => None,
            (None, Some(_)) => Some(self.super_param(&super_params(def)[0], span)),
            (Some([arg]), Some(param))
                if block.is_none()
                    && !arg.is_splat()
                    && arg.name.as_ref().is_none_or(|n| *n.name == param.name) =>
            {
                Some(self.value_as(&arg.value, &hint))
            }
            (_, None) => {
                let message = format!("у `{name}` нет аргументов и блока");
                return self.wrong_super(message, args, block, span);
            }
            (_, Some(param)) => {
                let param = &param.name;
                let message = format!("у `{name}` один аргумент: `super({param})`");
                return self.wrong_super(message, args, block, span);
            }
        };
        let object = self.object(span);
        let class = parent.id;
        let kind = match (usual, value) {
            (Usual::Text, _) => InstrKind::Plain(object),
            (Usual::Hash, _) => InstrKind::PlainHash(object),
            (Usual::Same, Some(value)) => InstrKind::Same(object, value),
            (Usual::Write(field), Some(value)) => InstrKind::SetField {
                object,
                class,
                field,
                value,
            },
            (Usual::Read(field), _) => InstrKind::Field {
                object,
                class,
                field,
            },
            // О числе параметров у метода уже сказали.
            (Usual::Same | Usual::Write(_), None) => InstrKind::Nil,
        };
        self.emit(kind, span)
    }

    /// Значение параметра метода сейчас.
    fn super_param(&mut self, local: &str, span: Span) -> VarId {
        let (level, id, cell) = match self.local(local) {
            Some((level, LocalKind::Var { id, cell, .. })) => (level, *id, *cell),
            _ => unreachable!("параметры метода видны везде внутри него"),
        };
        let read = self.read(level, id, cell, span);
        self.emit(read, span)
    }

    /// `&block` метода.
    fn super_block(&mut self, local: &str, span: Span) -> Option<BlockSource> {
        let (level, ty, in_lambda) = match self.local(local) {
            Some((level, LocalKind::Block { ty, in_lambda })) => (level, ty.clone(), *in_lambda),
            _ => unreachable!("блок метода виден везде внутри него"),
        };
        if in_lambda {
            let message = "`super` без скобок передаёт родителю блок метода, а в лямбду его \
                           передать нельзя: она может жить дольше блока";
            self.cx.error(span, message);
            return None;
        }
        let discard = ty.is_some_and(|ty| ty.nil);
        Some(BlockSource::Own { level, discard })
    }
}

/// Поля и сигнатуры методов: больше о классе из прошлого ввода знать не нужно.
fn without_bodies(class: &Class) -> Class {
    let methods = class.methods.iter().map(|method| Method {
        def: Def {
            name: method.def.name.clone(),
            params: method.def.params.clone(),
            result: method.def.result.clone(),
            raises: method.def.raises.clone(),
            forall: method.def.forall.clone(),
            body: Vec::new(),
        },
        ..*method
    });
    Class {
        methods: methods.collect(),
        fields: class.fields.clone(),
        ..no_text(class.kind)
    }
}

/// Класс без текста: у группы тестов наследников не бывает.
pub fn no_text(kind: ClassKind) -> Class {
    Class {
        kind,
        name: String::new(),
        name_span: Span { start: 0, end: 0 },
        parent: None,
        fields: Vec::new(),
        methods: Vec::new(),
        items: Vec::new(),
        privates: Vec::new(),
    }
}
