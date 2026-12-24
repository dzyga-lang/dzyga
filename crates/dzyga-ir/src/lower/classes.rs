//! Классы, структуры и `error`: описание, проверки имён, создание объекта и свои поля и методы внутри класса.

mod groups;
mod inherit;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dzyga_syntax::ast::{
    Arg, BlockArg, Class, ClassKind, Def, Expr, ExprKind, Mark, Method, Type, TypeKind,
};
use dzyga_syntax::{Error, Op, Span};

use super::{
    Builder, Context, Hint, Item, LocalKind, Named, Owner, Place, ScopeId, Signature, bang,
    lower_def, no_field_args, path, split_bang,
};
use crate::ir::title;
use crate::names::SELF;
use crate::{
    Access, Bang, BlockSource, ClassId, ClassMethod, End, Field, FieldId, FuncId, Function,
    InstrKind, Literal, VarId, Written,
};
pub use groups::{Around, count_functions, lower_group, lower_test};
pub use inherit::no_text;

/// Типы, которые есть в языке сами.
pub const BUILTIN_TYPES: &[&str] = &[
    "Int", "Float", "Bool", "String", "Symbol", "Array", "Hash", "Set", "Range", "Error",
];

/// Поле, которое есть у каждой ошибки.
const MESSAGE: &str = "message";

fn is_operator(name: &str) -> bool {
    !name.starts_with(|c: char| c.is_alphabetic() || c == '_')
}

/// Сначала здесь только то, что написано в самом классе, остальное добавляет `inherit`.
pub struct ClassInfo {
    id: ClassId,
    pub kind: ClassKind,
    /// Скрытый класс группы тестов, имя это её название.
    group: bool,
    /// Полное имя: `Shop::Item`.
    pub name: Rc<str>,
    /// Тело этого класса.
    pub scope: ScopeId,
    pub parent: Option<ClassId>,
    /// Ошибка с родителем этого класса или его предка: что есть у объекта, неизвестно.
    pub broken: bool,
    /// Сначала поля родителя.
    fields: Vec<FieldInfo>,
    methods: Vec<MethodInfo>,
    /// `def self.`, тоже вместе с родительскими.
    class_methods: Vec<MethodInfo>,
    /// Методы, геттеры и сеттеры, которые есть и у наследников: их выбирают при запуске.
    overridden: HashSet<Rc<str>>,
}

#[derive(Clone)]
struct FieldInfo {
    name: Rc<str>,
    access: Access,
    hint: Hint,
    bang: Bang,
    /// Значение по умолчанию или выражение `lazy`.
    default: Option<FuncId>,
    lazy: bool,
    /// Класс, где поле объявлено впервые.
    owner: ClassId,
    /// Написано ли поле в тексте этого класса: только такое пишут голым именем.
    own: bool,
}

#[derive(Clone)]
struct MethodInfo {
    name: Rc<str>,
    private: bool,
    signature: Rc<Signature>,
    /// Класс, где метод с этим именем объявлен впервые.
    owner: ClassId,
    /// Класс, в тексте которого написан этот метод.
    from: ClassId,
}

impl ClassInfo {
    pub fn title(&self) -> String {
        title(self.kind, &self.name)
    }

    /// Видно ли в тексте класса поле или метод с этим именем.
    pub fn has(&self, name: &str) -> bool {
        self.visible_field(name).is_some() || self.visible_method(name).is_some()
    }

    /// Поле объекта, даже если оно `private` у предка.
    fn field(&self, name: &str) -> Option<FieldId> {
        self.fields.iter().position(|field| &*field.name == name)
    }

    fn visible_field(&self, name: &str) -> Option<FieldId> {
        let field = self.field(name)?;
        self.sees_field(&self.fields[field]).then_some(field)
    }

    fn sees_field(&self, field: &FieldInfo) -> bool {
        field.access != Access::Private || field.owner == self.id
    }

    /// Метод объекта, даже если он `private` у предка.
    fn method(&self, name: &str) -> Option<&MethodInfo> {
        self.methods.iter().find(|method| &*method.name == name)
    }

    fn visible_method(&self, name: &str) -> Option<&MethodInfo> {
        self.method(name).filter(|method| self.sees_method(method))
    }

    fn sees_method(&self, method: &MethodInfo) -> bool {
        !method.private || method.owner == self.id
    }

    /// Может ли наследник переопределить это имя: метод, геттер или сеттер.
    fn is_open(&self, name: &str) -> bool {
        if let Some(method) = self.method(name) {
            return !method.private;
        }
        let field = name.strip_suffix('=').unwrap_or(name);
        let field = self.field(field);
        field.is_some_and(|field| self.fields[field].access != Access::Private)
    }

    /// `def self.` этого класса или предка, даже если он `private` у предка.
    fn class_method(&self, name: &str) -> Option<&MethodInfo> {
        let mut methods = self.class_methods.iter();
        methods.find(|method| &*method.name == name)
    }

    fn visible_class_method(&self, name: &str) -> Option<&MethodInfo> {
        self.class_method(name)
            .filter(|method| self.sees_method(method))
    }

    /// Что известно о результате `def self.` с этим именем.
    pub fn class_result(&self, name: &str) -> Option<Hint> {
        Some(self.class_method(name)?.signature.result.clone())
    }

    /// Поля, которые `new` ждёт обязательно.
    pub fn fields_without_default(&self) -> Vec<Rc<str>> {
        let fields = self.fields.iter().filter(|field| field.default.is_none());
        fields.map(|field| field.name.clone()).collect()
    }

    /// Ошибка, когда имя класса написано как значение.
    pub fn not_a_value(&self) -> String {
        let (what, create) = match self.kind {
            ClassKind::Struct => ("структура", "Новую"),
            ClassKind::Class => ("класс", "Объект"),
            ClassKind::Error => ("ошибка", "Новую"),
        };
        let name = &self.name;
        format!("`{name}` это {what}, а не значение. {create} создают так: `{name}.new(...)`")
    }

    /// Что известно о значении `x.name`, где `name` это поле, а код написан в тексте класса
    /// `from`. Если есть геттер, читаем через него.
    pub fn readable(&self, name: &str, from: Option<ClassId>) -> Result<Hint, String> {
        let title = self.title();
        let field = self.field(name);
        let field = &self.fields[field.ok_or_else(|| format!("у {title} нет поля `{name}`"))?];
        let (private, owner, hint, what) = match self.method(name) {
            Some(getter) => {
                let hint = &getter.signature.result;
                (getter.private, getter.owner, hint, "`private` геттер")
            }
            None => {
                let private = field.access == Access::Private;
                (private, field.owner, &field.hint, "`private` поле")
            }
        };
        if private && from != Some(owner) {
            return Err(format!("`{name}` это {what} {title}, снаружи его не видно"));
        }
        Ok(hint.clone())
    }

    fn setter(&self, field: &str) -> Option<&Rc<Signature>> {
        Some(&self.method(&setter_name(field))?.signature)
    }

    /// То, что нужно при запуске.
    pub fn describe(&self) -> crate::Class {
        let fields = self.fields.iter().map(|field| Field {
            name: field.name.clone(),
            access: field.access,
            owner: field.owner,
            wanted: field.hint.wanted(),
            bang: field.bang,
            lazy: field.default.filter(|_| field.lazy),
        });
        let methods = self.methods.iter().map(|method| crate::Method {
            name: method.name.clone(),
            private: method.private,
            owner: method.owner,
            func: method.signature.id,
            params: method.signature.describe_params(),
            block: method.signature.block.is_some(),
            bang: method.signature.bang,
        });
        let class_methods = self.class_methods.iter().map(|method| ClassMethod {
            name: method.name.clone(),
            private: method.private,
            owner: method.owner,
        });
        crate::Class {
            kind: self.kind,
            group: self.group,
            name: self.name.clone(),
            parent: self.parent,
            fields: fields.collect(),
            methods: methods.collect(),
            class_methods: class_methods.collect(),
        }
    }
}

fn setter_name(field: &str) -> String {
    format!("{field}=")
}

/// Поле, которое в тексте класса видно по голому имени.
pub struct OwnField {
    name: Rc<str>,
    class: ClassId,
    id: FieldId,
    pub hint: Hint,
    pub bang: Bang,
    /// Предок, где поле объявлено. `None`, если оно написано в этом классе.
    pub parent: Option<ClassId>,
}

/// Что значит в тексте класса голое имя, которое не поле и не метод объекта этого кода.
pub enum ClassRule {
    /// `new` или `def self.` этого класса.
    Call(ClassId),
    /// Имя есть, но отсюда его так не пишут. Функцию с тем же именем молча не берём.
    Wrong(String),
}

/// Сначала значения полей по умолчанию, потом методы: в таком порядке розданы номера.
pub fn lower_class(cx: &mut Context, id: ClassId, class: &Class, functions: &mut Vec<Function>) {
    let scope = cx.classes[id].scope;
    let owner = |object| Owner {
        scope,
        class: Some(id),
        object,
    };
    for field in &class.fields {
        let Some(default) = &field.default else {
            continue;
        };
        let code = std::slice::from_ref(default);
        let mut function = Builder::new(cx, Place::Value, owner(true), functions.len(), code);
        // `lazy` считают, когда объект уже готов, поэтому там видно всё, как в методе.
        if !field.lazy {
            function.default_of = function.cx.classes[id].field(&field.name);
        }
        function.params(std::iter::once((SELF, Hint::default(), default.span)));
        let hint = function.hint(Some(&field.ty));
        let value = function.value_as(default, &hint);
        function.end(End::Return(value));
        let name = format!("{}.@{}", function.cx.classes[id].name, field.name);
        functions.push(function.finish(name, 1));
    }
    if class.kind == ClassKind::Error && !has_message(class) {
        let span = class.name_span;
        let mut function = Builder::new(cx, Place::Value, owner(true), functions.len(), &[]);
        function.params(std::iter::once((SELF, Hint::default(), span)));
        let name = function.cx.classes[id].name.clone();
        let value = function.emit(InstrKind::Str(name.clone()), span);
        function.end(End::Return(value));
        functions.push(function.finish(format!("{name}.@{MESSAGE}"), 1));
    }
    for method in &class.methods {
        lower_def(cx, &method.def, owner(!method.on_class), functions);
    }
}

fn has_message(class: &Class) -> bool {
    class.fields.iter().any(|field| field.name == MESSAGE)
}

// Объявление

impl Context {
    /// Строка `private` на `def self.` не действует, а в чужом коде об этом часто забывают.
    fn warn_open_class_methods(&mut self, class: &Class) {
        let Some(line) = class.privates.first() else {
            return;
        };
        for method in &class.methods {
            let below = method.span.start > line.start;
            if below && method.on_class && method.private.is_none() {
                let name = &method.def.name;
                let message = format!(
                    "`private` отдельной строкой не закрывает `def self.{name}`, он открыт. Чтобы \
                     закрыть, пиши `private def self.{name}`, чтобы оставить открытым, перенеси его \
                     выше `private`"
                );
                let span = method.span;
                self.warnings.push(Error { span, message });
            }
        }
    }

    /// `name` это полное имя.
    pub fn collect_class(
        &mut self,
        class: &Class,
        name: Rc<str>,
        scope: ScopeId,
        next_id: &mut FuncId,
    ) {
        if class.kind == ClassKind::Struct {
            self.check_struct_fields(class);
        }
        for field in &class.fields {
            let is_message = class.kind == ClassKind::Error && field.name == MESSAGE;
            if is_message && !is_named(&field.ty, "String") {
                let message = "`message` это текст ошибки, напиши `message : String`";
                self.error(field.ty.span, message);
            }
        }
        self.warn_open_class_methods(class);
        let id = self.classes.len();
        let mut take_id = || {
            *next_id += 1;
            *next_id - 1
        };
        let fields = class.fields.iter().map(|field| FieldInfo {
            name: field.name.as_str().into(),
            access: match field.mark {
                None if class.kind == ClassKind::Struct => Access::ReadWrite,
                None => Access::Read,
                Some((Mark::Writable, _)) => Access::ReadWrite,
                Some((Mark::Private, _)) => Access::Private,
            },
            hint: Hint::default(),
            bang: bang(Some(&field.ty)),
            default: field.default.as_ref().map(|_| take_id()),
            lazy: field.lazy,
            owner: id,
            own: true,
        });
        let mut fields: Vec<FieldInfo> = fields.collect();
        if class.kind == ClassKind::Error && !has_message(class) {
            fields.push(FieldInfo {
                name: MESSAGE.into(),
                access: Access::Read,
                hint: Hint::default(),
                bang: Bang::Useless,
                default: Some(take_id()),
                lazy: false,
                owner: id,
                own: true,
            });
        }
        let mut info = ClassInfo {
            id,
            kind: class.kind,
            group: false,
            name,
            scope,
            parent: None,
            broken: false,
            fields,
            methods: Vec::new(),
            class_methods: Vec::new(),
            overridden: HashSet::new(),
        };
        for method in &class.methods {
            let name = &method.def.name;
            let known = if method.on_class {
                info.class_method(name)
            } else {
                info.method(name)
            };
            if known.is_some() {
                let what = match name {
                    _ if method.on_class => "метод самого класса",
                    name if is_operator(name) => "оператор",
                    _ => "метод",
                };
                self.error(method.span, format!("{what} `{name}` уже есть"));
            }
            let methods = if method.on_class {
                &mut info.class_methods
            } else {
                &mut info.methods
            };
            methods.push(MethodInfo {
                name: name.as_str().into(),
                private: method.private.is_some(),
                signature: Rc::new(self.signature(&method.def, next_id)),
                owner: id,
                from: id,
            });
        }
        self.classes.push(Rc::new(info));
    }

    /// Подсказки о типах полей и методов. Здесь ещё только то, что написано в самом классе.
    pub fn fill_class(&mut self, id: ClassId, class: &Class) {
        let scope = self.classes[id].scope;
        let info = Rc::get_mut(&mut self.classes[id]).expect("описание ещё никому не отдали");
        let mut fields = std::mem::take(&mut info.fields);
        let mut methods = std::mem::take(&mut info.methods);
        let mut class_methods = std::mem::take(&mut info.class_methods);
        for (known, field) in fields.iter_mut().zip(&class.fields) {
            known.hint = self.hint(scope, Some(&field.ty));
        }
        let (mut on_object, mut on_class) = (methods.iter_mut(), class_methods.iter_mut());
        for method in &class.methods {
            let known = if method.on_class {
                on_class.next()
            } else {
                on_object.next()
            };
            let known = known.expect("метод уже собран");
            self.fill_signature(scope, &method.def, &mut known.signature);
        }
        let info = Rc::get_mut(&mut self.classes[id]).expect("описание ещё никому не отдали");
        info.fields = fields;
        info.methods = methods;
        info.class_methods = class_methods;
    }

    fn check_struct_fields(&mut self, class: &Class) {
        for field in &class.fields {
            if let Some((Mark::Writable, span)) = field.mark {
                let message = "`writable` в `struct` не нужен: поле и так можно менять";
                self.error(span, message);
            }
            if field.name == "with" {
                let message = "`with` у структуры уже есть, назови поле иначе";
                self.error(field.span, message);
            }
        }
    }

    /// Структура лежит прямо в поле, поэтому внутри самой себя она заняла бы бесконечно много
    /// места. Обходим без рекурсии: цепочка структур в файле может быть любой длины.
    pub fn check_nested_structs(&mut self, items: &[Item]) {
        let structs: Vec<(ClassId, &Class)> = items
            .iter()
            .filter_map(|item| match item {
                Item::Class(id, class) if class.kind == ClassKind::Struct => Some((*id, *class)),
                _ => None,
            })
            .collect();
        let numbers = structs.iter().enumerate();
        let numbers: HashMap<ClassId, usize> = numbers.map(|(n, (id, _))| (*id, n)).collect();
        // Типы, значения которых лежат прямо в структуре, и места, где они написаны.
        let direct = structs.iter().map(|(_, class)| {
            let mut found = Vec::new();
            for field in &class.fields {
                let mut paths = Vec::new();
                direct_types(&field.ty, &mut paths);
                found.extend(paths.into_iter().map(|path| (path, field.ty.span)));
            }
            found
        });
        let direct: Vec<Vec<(&[String], Span)>> = direct.collect();
        let mut seen = vec![false; structs.len()];
        let mut around = vec![false; structs.len()];
        for first in 0..structs.len() {
            // Структура и номер её типа из `direct`, который смотрим следующим.
            let mut path = vec![(first, 0)];
            while let Some((number, next)) = path.last_mut() {
                let number = *number;
                if *next == 0 {
                    if seen[number] {
                        path.pop();
                        continue;
                    }
                    around[number] = true;
                }
                let (id, _) = structs[number];
                let Some((path_in, span)) = direct[number].get(*next) else {
                    seen[number] = true;
                    around[number] = false;
                    path.pop();
                    continue;
                };
                *next += 1;
                let inner = self.find_type(self.classes[id].scope, path_in);
                // Вариант `enum` лежит отдельно, как объект класса.
                let Some(Named::Class(inner)) = inner else {
                    continue;
                };
                let Some(inner) = numbers.get(&inner) else {
                    continue;
                };
                if around[*inner] {
                    let message = format!(
                        "структура `{}` получается внутри самой себя. Сделай её `class` или \
                         положи в массив",
                        self.classes[structs[*inner].0].name
                    );
                    self.error(*span, message);
                } else {
                    path.push((*inner, 0));
                }
            }
        }
    }

    /// `info` это описание класса вместе с полями родителя.
    fn check_method(&mut self, class: &Class, info: &ClassInfo, method: &Method) {
        let def = &method.def;
        let rest = def.params.iter().find(|param| param.rest);
        let fixed = is_operator(&def.name)
            || def.name.ends_with('=')
            || ["to_s", "hash"].contains(&def.name.as_str());
        if let Some(rest) = rest.filter(|_| fixed && !method.on_class) {
            let message = format!("у `{}` не бывает параметра с `*`", def.name);
            self.error(rest.span, message);
            return;
        }
        if method.on_class && is_operator(&def.name) {
            let message = "оператор бывает только у объекта, `self.` перед ним не пишут";
            self.error(method.span, message);
        } else if method.on_class && def.name.ends_with('=') {
            let message = "сеттер бывает только у объекта, `self.` перед ним не пишут";
            self.error(method.span, message);
        } else if is_operator(&def.name) {
            self.check_operator(method);
        } else if def.name == "new" {
            let message = match class.kind {
                ClassKind::Struct => "`new` у структуры уже есть, он создаётся сам",
                ClassKind::Class | ClassKind::Error => "`new` у класса уже есть, он создаётся сам",
            };
            self.error(method.span, message);
        } else if method.on_class {
            // Остальные имена поля и методы объекта не занимают.
        } else if def.name == "with" && class.kind == ClassKind::Struct {
            let message = "`with` у структуры уже есть, он создаётся сам";
            self.error(method.span, message);
        } else if let Some(name) = def.name.strip_suffix('=') {
            let field = info.visible_field(name);
            if field.is_some_and(|field| info.fields[field].lazy) {
                let message = format!(
                    "`{name}` это поле `lazy`, сеттера у него не бывает: снаружи его только читают"
                );
                self.error(method.span, message);
                return;
            }
            self.check_setter(name, def, method.span);
            let Some(field) = field else {
                return;
            };
            // У повторённого поля родителя пометку убрать нельзя.
            let written = class.fields.iter().find(|field| field.name == name);
            if let Some((Mark::Writable, span)) = written.and_then(|field| field.mark)
                && info.fields[field].owner == info.id
                && method.private.is_none()
                && class.kind == ClassKind::Class
            {
                let message = format!(
                    "у поля `{name}` есть открытый сеттер, поэтому `writable` здесь не нужен"
                );
                self.error(span, message);
            }
            if let Some(param) = def.params.iter().find(|param| param.name == name) {
                let message = format!("`{name}` это само поле, назови параметр сеттера иначе");
                self.error(param.span, message);
            }
        } else if def.name == "to_s" {
            self.check_to_s(method);
        } else if def.name == "hash" {
            self.check_hash(method);
        } else if info.visible_field(&def.name).is_some() && !def.params.is_empty() {
            let message = format!("`{0}` это поле, у его геттера нет параметров", def.name);
            self.error(method.span, message);
        }
    }

    fn check_setter(&mut self, name: &str, def: &Def, span: Span) {
        match def.params.as_slice() {
            [param] if !param.block => {
                if let Some(default) = &param.default {
                    let message = "у параметра сеттера не бывает значения по умолчанию";
                    self.error(default.span, message);
                }
            }
            _ => {
                let message =
                    format!("у сеттера должен быть один параметр: `def {name}=(value : Тип)`");
                self.error(span, message);
            }
        }
        if let Some(result) = &def.result {
            self.error(result.span, "у сеттера нет типа результата");
        }
    }

    fn check_operator(&mut self, method: &Method) {
        let def = &method.def;
        let name = def.name.as_str();
        if method.private.is_some() {
            let message = format!("оператор `{name}` не может быть `private`");
            self.error(method.span, message);
        }
        for param in &def.params {
            if param.block {
                self.error(param.span, "у оператора не бывает блока");
            } else if let Some(default) = &param.default {
                let message = "у параметра оператора не бывает значения по умолчанию";
                self.error(default.span, message);
            }
        }
        let count = def.params.len();
        let problem = match name {
            "[]" if count == 0 => Some("у `[]` нужен хотя бы один параметр".into()),
            "[]=" if count < 2 => {
                Some("у `[]=` не меньше двух параметров: индекс и новое значение".into())
            }
            "[]" | "[]=" => None,
            _ if count != 1 => Some(format!(
                "у оператора `{name}` должен быть один параметр: `def {name}(other : Тип)`"
            )),
            _ => None,
        };
        if let Some(message) = problem {
            self.error(method.span, message);
        }
        let need = match name {
            "==" => Some("Bool"),
            "<=>" => Some("Int"),
            _ => None,
        };
        match (&def.result, need) {
            (Some(ty), _) if name == "[]=" => self.error(ty.span, "у `[]=` нет типа результата"),
            (Some(ty), Some(need)) if !is_named(ty, need) => {
                let message = format!("`{name}` возвращает `{need}`, напиши `: {need}`");
                self.error(ty.span, message);
            }
            (None, Some(need)) => {
                let message = format!("у `{name}` нужен тип результата, напиши `: {need}`");
                self.error(method.span, message);
            }
            (None, None) if !["<<", "[]="].contains(&name) => {
                let message = format!("у `{name}` нужен тип результата: `def {name}(...) : Тип`");
                self.error(method.span, message);
            }
            _ => {}
        }
    }

    fn check_to_s(&mut self, method: &Method) {
        let def = &method.def;
        if method.private.is_some() {
            self.error(
                method.span,
                "`to_s` нужен для вывода, он не может быть `private`",
            );
        }
        if !def.params.is_empty() {
            self.error(method.span, "у `to_s` нет параметров");
        }
        match &def.result {
            Some(ty) if is_named(ty, "String") => {}
            Some(ty) => self.error(ty.span, "`to_s` возвращает строку, напиши `: String`"),
            None => {
                let message = "у `to_s` нужен тип результата: `def to_s : String`";
                self.error(method.span, message);
            }
        }
    }

    fn check_hash(&mut self, method: &Method) {
        let def = &method.def;
        if method.private.is_some() {
            let message = "по `hash` ищут ключ, он не может быть `private`";
            self.error(method.span, message);
        }
        if !def.params.is_empty() {
            self.error(method.span, "у `hash` нет параметров");
        }
        match &def.result {
            Some(ty) if is_named(ty, "Int") => {}
            Some(ty) => self.error(ty.span, "`hash` возвращает `Int`, напиши `: Int`"),
            None => {
                let message = "у `hash` нужен тип результата: `def hash : Int`";
                self.error(method.span, message);
            }
        }
    }

    /// По `hash` ищут ключ, а сравнивают через `==`: если свой только `==`, равный ключ
    /// не найдётся.
    fn check_equality(&mut self, class: &Class) {
        let own = |name: &str| {
            let mut methods = class.methods.iter();
            methods.find(|method| !method.on_class && method.def.name == name)
        };
        if let (Some(equal), None) = (own("=="), own("hash")) {
            let message = "вместе с `==` нужен свой `hash`, напиши рядом `def hash : Int`";
            self.error(equal.span, message);
        }
    }
}

fn is_named(ty: &Type, name: &str) -> bool {
    match &ty.kind {
        TypeKind::Named { path, args } => args.is_empty() && *path == [name],
        _ => false,
    }
}

/// Имена типов, значения которых лежат прямо в поле, без повторов. Массив и лямбда держат их
/// отдельно, а кортеж нет.
fn direct_types<'t>(ty: &'t Type, found: &mut Vec<&'t [String]>) {
    match &ty.kind {
        TypeKind::Named { path, args } if args.is_empty() => {
            if !found.contains(&path.as_slice()) {
                found.push(path);
            }
        }
        TypeKind::Optional(ty) => direct_types(ty, found),
        TypeKind::Tuple(parts) => {
            for part in parts {
                direct_types(part, found);
            }
        }
        _ => {}
    }
}

/// Метод, который есть у каждого объекта, даже если его не писали.
fn common(name: &str, object: VarId) -> Option<InstrKind> {
    match name {
        "to_s" => Some(InstrKind::Text(object)),
        "hash" => Some(InstrKind::Hash(object)),
        _ => None,
    }
}

impl Builder<'_> {
    // Имена внутри класса

    fn own_class(&self) -> Option<Rc<ClassInfo>> {
        self.class.map(|id| self.cx.classes[id].clone())
    }

    pub fn own_field(&self, name: &str) -> Option<OwnField> {
        self.class_field(name).filter(|_| self.object)
    }

    /// Видимое поле класса, даже если объекта здесь нет.
    pub fn class_field(&self, name: &str) -> Option<OwnField> {
        let class = self.class?;
        let info = &self.cx.classes[class];
        let id = info.visible_field(name)?;
        let field = &info.fields[id];
        Some(OwnField {
            parent: (!field.own).then_some(field.owner),
            name: field.name.clone(),
            class,
            id,
            hint: field.hint.clone(),
            bang: field.bang,
        })
    }

    pub fn own_method(&self, name: &str) -> Option<Rc<Signature>> {
        let method = self.cx.classes[self.class?].visible_method(name)?;
        self.object.then(|| method.signature.clone())
    }

    /// Правила класса для голого имени. Поля и методы объекта этого кода уже проверили.
    pub fn class_rule(&self, name: &str) -> Option<ClassRule> {
        let id = self.class?;
        let info = &self.cx.classes[id];
        let method = info.visible_class_method(name);
        let field = self.class_field(name).is_some();
        if self.object {
            let method = method.filter(|_| !field)?;
            return Some(ClassRule::Wrong(self.through_class(method)));
        }
        if name == "new" || method.is_some() {
            return Some(ClassRule::Call(id));
        }
        let what = if field {
            "поле"
        } else if info.visible_method(name).is_some() {
            "метод объекта"
        } else {
            return None;
        };
        let message = format!("`{name}` это {what}, а {}", self.no_object());
        Some(ClassRule::Wrong(message))
    }

    /// Почему `def self.` нельзя вызвать у объекта.
    fn through_class(&self, method: &MethodInfo) -> String {
        let (name, class) = (&method.name, &self.cx.classes[method.from].name);
        format!("`{name}` это метод самого класса, пиши `{class}.{name}`")
    }

    /// Код есть в классе, но объекта у него нет.
    fn no_object(&self) -> &'static str {
        if self.def.is_some() {
            "объекта в `def self.` нет"
        } else {
            "объекта в значении константы нет"
        }
    }

    /// Ошибка в присваивании имени поля там, где объекта нет.
    pub fn assign_without_object(&self, target: &Expr, name: &str) -> Option<String> {
        if self.object || self.class_field(name).is_none() {
            return None;
        }
        if matches!(target.kind, ExprKind::Name(_)) {
            let no_object = self.no_object();
            return Some(format!(
                "`{name}` это поле, а {no_object}. Назови переменную иначе"
            ));
        }
        self.is_param(name).then(|| {
            format!("`{name}` здесь параметр, менять его нельзя. Заведи переменную с другим именем")
        })
    }

    /// Есть ли у наследников свой метод с этим именем. В консоли наследник может появиться и
    /// потом, поэтому там это любое имя, которое он мог бы переопределить.
    fn is_overridden(&self, name: &str) -> bool {
        let Some(class) = self.class.map(|id| &self.cx.classes[id]) else {
            return false;
        };
        if !self.cx.in_console {
            return class.overridden.contains(name);
        }
        class.kind == ClassKind::Class && !class.group && class.is_open(name)
    }

    /// Ошибка о `private` методе предка.
    pub fn hidden_method(&self, name: &str) -> Option<String> {
        let info = &self.cx.classes[self.class?];
        let method = if self.object {
            info.method(name)
        } else {
            info.class_method(name)
        };
        let method = method.filter(|m| !info.sees_method(m))?;
        let owner = self.cx.classes[method.owner].title();
        Some(format!(
            "`{name}` это `private` метод {owner}, наследнику он не виден"
        ))
    }

    /// Ошибка о `private` поле или методе предка.
    pub fn hidden(&self, name: &str) -> Option<String> {
        if let Some(message) = self.hidden_method(name) {
            return Some(message);
        }
        let info = &self.cx.classes[self.class?];
        let field = &info.fields[info.field(name).filter(|_| self.object)?];
        if info.sees_field(field) {
            return None;
        }
        let owner = self.cx.classes[field.owner].title();
        Some(format!(
            "`{name}` это `private` поле {owner}, наследнику оно не видно"
        ))
    }

    /// Имя открытого поля родителя занято: `what` так назвать нельзя.
    pub fn check_name(&mut self, name: &str, span: Span, what: &str) {
        if name != "_"
            && let Some(parent) = self.class_field(name).and_then(|field| field.parent)
        {
            let parent = self.cx.classes[parent].title();
            let message = format!("`{name}` это поле {parent}, назови {what} иначе");
            self.cx.error(span, message);
        }
    }

    pub fn in_struct(&self) -> bool {
        let class = self.class.map(|id| &self.cx.classes[id]);
        class.is_some_and(|class| class.kind == ClassKind::Struct)
    }

    /// Можно ли здесь писать `self`.
    pub fn has_self(&self) -> bool {
        self.object && self.default_of.is_none() && !self.in_group()
    }

    pub fn self_value(&mut self, span: Span) -> VarId {
        if self.has_self() {
            let object = self.object(span);
            if self.in_struct() {
                return self.emit(InstrKind::Copy(object), span);
            }
            return object;
        }
        let message = if self.default_of.is_some() {
            "в значении поля `self` нет: объект ещё не готов".to_string()
        } else if self.class.is_some() && !self.in_group() {
            format!("`self` здесь писать нельзя: {}", self.no_object())
        } else {
            "`self` бывает только в методах класса".to_string()
        };
        self.cx.error(span, message);
        self.emit(InstrKind::Nil, span)
    }

    /// Объект, в классе которого написан код. В структуре это место, где она лежит.
    pub fn object(&mut self, span: Span) -> VarId {
        let (level, id, cell) = match self.local(SELF) {
            Some((level, LocalKind::Var { id, cell, .. })) => (level, *id, *cell),
            _ => unreachable!("внутри класса `self` есть всегда"),
        };
        if level == 0 && !cell {
            return id;
        }
        let mut read = self.read(level, id, cell, span);
        if self.in_struct() {
            read = InstrKind::Place(Box::new(read));
        }
        self.emit(read, span)
    }

    // Поля

    /// В значении поля по умолчанию видны только поля выше, и то без `lazy`.
    fn check_field(&mut self, field: &OwnField, span: Span) {
        let Some(current) = self.default_of else {
            return;
        };
        let class = &self.cx.classes[field.class];
        if class.fields[field.id].lazy {
            let message = format!(
                "поле `{}` это `lazy`, в значении другого поля его писать нельзя: объект ещё не готов",
                field.name
            );
            self.cx.error(span, message);
            return;
        }
        if field.id < current {
            return;
        }
        let current = &class.fields[current];
        let reason = if current.owner != class.id && class.fields[field.id].owner == class.id {
            format!("поле родителя `{}` получает его раньше", current.name)
        } else {
            "видны только поля, объявленные выше".to_string()
        };
        let message = format!("у поля `{}` здесь ещё нет значения: {reason}", field.name);
        self.cx.error(span, message);
    }

    /// Инструкция, которая читает своё поле.
    pub fn field(&mut self, field: &OwnField, span: Span) -> InstrKind {
        self.check_field(field, span);
        InstrKind::Field {
            object: self.object(span),
            class: field.class,
            field: field.id,
        }
    }

    /// Поле родителя перед точкой, `[ ]` или `<<`.
    pub fn parent_place(&mut self, field: &OwnField, span: Span) -> VarId {
        self.check_field(field, span);
        let place = InstrKind::ParentPlace {
            object: self.object(span),
            class: field.class,
            field: field.id,
        };
        self.emit(place, span)
    }

    pub fn read_field(&mut self, field: &OwnField, span: Span) -> VarId {
        let read = self.field(field, span);
        self.emit(read, span)
    }

    /// В лямбде `self` структуры это копия: запись в её поле пропала бы.
    fn check_snapshot(&mut self, field: &OwnField, span: Span) {
        if self.in_struct() && matches!(self.place, Place::Lambda(_)) {
            let message = format!(
                "поле `{}` в лямбде менять нельзя: лямбда видит копию структуры",
                field.name
            );
            self.cx.error(span, message);
        }
    }

    /// `count = 5`, `count += 1` и `count ??= 1`, где `count` это поле.
    pub fn assign_field(
        &mut self,
        field: &OwnField,
        place: Span,
        op: Op,
        value: &Expr,
        span: Span,
    ) -> VarId {
        self.check_snapshot(field, place);
        let value = if op == Op::Assign {
            self.check_field(field, place);
            self.value_as(value, &field.hint)
        } else {
            let old = self.read_field(field, place);
            if op == Op::CoalesceAssign {
                return self.or_else(old, place, |b| {
                    let value = b.value_as(value, &field.hint);
                    b.write_field(field, value, span);
                    value
                });
            }
            self.combine(op, old, value, span)
        };
        self.write_field(field, value, span);
        value
    }

    fn write_field(&mut self, field: &OwnField, value: VarId, span: Span) {
        let write = InstrKind::SetField {
            object: self.object(span),
            class: field.class,
            field: field.id,
            value,
        };
        self.emit(write, span);
    }

    /// `x.name = 5`, `x.name += 1` и `x.name ??= 1`. Значение это то, что написано справа, а не то, что
    /// записал сеттер.
    pub fn assign_name(
        &mut self,
        object: &Expr,
        name: &str,
        place: Span,
        op: Op,
        value: &Expr,
        span: Span,
    ) -> VarId {
        if matches!(object.kind, ExprKind::SelfRef) && self.has_self() {
            return self.assign_self(name, place, op, value, span);
        }
        if let Some(Named::Const(_)) = self.named(object) {
            let constant = path(object);
            let message = format!("константу `{constant}` менять нельзя, её поля тоже");
            self.cx.error(place, message);
            return self.value(value);
        }
        let object = self.place(object);
        let literal = self.literal(value);
        let write = |b: &mut Self, value: VarId, literal: Literal| {
            let write = InstrKind::SetName {
                object,
                name: name.into(),
                value,
                literal,
            };
            b.emit(write, place);
            value
        };
        if op == Op::Assign {
            let new = self.value(value);
            return write(self, new, literal);
        }
        let read = InstrKind::Method {
            receiver: object,
            name: name.into(),
            bang: false,
            args: Vec::new(),
            written: Written::default(),
            block: None,
        };
        let old = self.emit(read, place);
        if op == Op::CoalesceAssign {
            return self.or_else(old, place, |b| {
                let new = b.value(value);
                write(b, new, literal)
            });
        }
        let new = self.combine(op, old, value, span);
        write(self, new, Literal::Other)
    }

    /// `self.name = 5`: сеттер или поле известны заранее.
    fn assign_self(&mut self, name: &str, place: Span, op: Op, value: &Expr, span: Span) -> VarId {
        let class = self.own_class().expect("`self` есть только в классе");
        let setter_name = setter_name(name);
        let setter = self.own_method(&setter_name);
        let field = self.own_field(name);
        let problem = match (&setter, &field) {
            (Some(_), _) => None,
            (None, Some(_)) => self.hidden_method(&setter_name),
            (None, None) => {
                let hidden = self.hidden_method(&setter_name);
                let unknown = || format!("у {} нет поля или сеттера `{name}`", class.title());
                Some(hidden.or_else(|| self.hidden(name)).unwrap_or_else(unknown))
            }
        };
        if let Some(message) = problem {
            self.cx.error(place, message);
            return self.value(value);
        }
        if let (None, Some(field)) = (&setter, &field) {
            self.check_snapshot(field, place);
        }
        let hint = match (&setter, &field) {
            (Some(setter), _) => setter.params.first().map(|param| param.hint.clone()),
            (None, field) => field.as_ref().map(|field| field.hint.clone()),
        };
        let hint = hint.unwrap_or_default();
        if op == Op::Assign {
            let value = self.value_as(value, &hint);
            return self.write_self(name, setter.as_deref(), field.as_ref(), value, place);
        }
        let old = self.self_call(name, &[], None, place);
        if op == Op::CoalesceAssign {
            return self.or_else(old, place, |b| {
                let value = b.value_as(value, &hint);
                b.write_self(name, setter.as_deref(), field.as_ref(), value, place)
            });
        }
        let value = self.combine(op, old, value, span);
        self.write_self(name, setter.as_deref(), field.as_ref(), value, place)
    }

    /// Записывает готовое значение в `self.name`.
    fn write_self(
        &mut self,
        name: &str,
        setter: Option<&Signature>,
        field: Option<&OwnField>,
        value: VarId,
        place: Span,
    ) -> VarId {
        if self.is_overridden(&setter_name(name)) {
            let object = self.object(place);
            let write = InstrKind::SetName {
                object,
                name: name.into(),
                value,
                // Тип уже учли: он такой же, как у наследника.
                literal: Literal::Other,
            };
            self.emit(write, place);
            return value;
        }
        match (setter, field) {
            (Some(setter), _) => {
                let object = self.object(place);
                self.call_setter(setter, object, value, place);
            }
            (None, Some(field)) => self.write_field(field, value, place),
            (None, None) => unreachable!("это уже проверили"),
        }
        value
    }

    fn call_setter(&mut self, setter: &Signature, object: VarId, value: VarId, span: Span) {
        let call = InstrKind::Call {
            func: setter.id,
            args: vec![object, value],
            block: None,
        };
        self.emit(call, span);
    }

    // Вызовы

    /// `self.name`, `self.rename("x")`: всё проверяем до запуска.
    pub fn self_call(
        &mut self,
        written: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let (name, bang) = split_bang(written);
        if let Some(signature) = self.own_method(name) {
            return self.call_method(written, &signature, args, block, span);
        }
        if let Some(message) = self.hidden_method(name) {
            self.cx.error(span, message);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        let plain = args.is_empty() && block.is_none();
        let field = self.own_field(name);
        if let (Some(field), true) = (&field, plain) {
            let value = if self.is_overridden(name) {
                self.call_later(name, bang, Vec::new(), &[], None, span)
            } else {
                self.read_field(field, span)
            };
            return self.banged(written, field.bang, value, span);
        }
        let is_common = name == "to_s" || name == "hash";
        if is_common && plain {
            let object = self.object(span);
            let kind = common(name, object).expect("имя проверили");
            let value = self.emit(kind, span);
            return self.banged(written, Bang::Useless, value, span);
        }
        if name == "with" && self.in_struct() {
            let copy = self.self_with(args, block, span);
            return self.banged(written, Bang::Useless, copy, span);
        }
        let message = if field.is_some() {
            no_field_args(name)
        } else if is_common {
            format!("у `{name}` нет аргументов и блока")
        } else if let Some(message) = self.hidden(name) {
            message
        } else {
            let class = self.own_class().expect("`self` есть только в классе");
            if let Some(method) = class.visible_class_method(name) {
                self.through_class(method)
            } else {
                format!("у {} нет поля или метода `{name}`", class.title())
            }
        };
        self.cx.error(span, message);
        self.check_rest(name, args, block);
        self.emit(InstrKind::Nil, span)
    }

    /// `self.with(x: 5)`: имена полей проверяем до запуска.
    fn self_with(&mut self, args: &[Arg], block: Option<&BlockArg>, span: Span) -> VarId {
        let class = self.own_class().expect("`self` есть только в классе");
        let receiver = self.object(span);
        let mut values = Vec::new();
        for arg in args {
            let label = arg.name.as_ref().map(|label| &*label.name);
            let field = label.and_then(|name| class.field(name));
            let hint = field.map(|id| class.fields[id].hint.clone());
            values.push(self.value_as(&arg.value, &hint.unwrap_or_default()));
            let problem = match (label, field) {
                (None, _) => "в `with` нужно имя поля: `имя: значение`".into(),
                (Some(name), None) => format!("у {} нет поля `{name}`", class.title()),
                (Some(_), Some(_)) => continue,
            };
            self.cx.error(arg.value.span, problem);
        }
        if let Some(block) = block {
            self.method_block("with", Some(block));
            self.no_block("with", block);
        }
        let call = InstrKind::Method {
            receiver,
            name: "with".into(),
            bang: false,
            args: values,
            written: self.written(args),
            block: None,
        };
        self.emit(call, span)
    }

    /// Ищет ошибки в аргументах вызова, который уже не получился.
    pub fn check_rest(&mut self, name: &str, args: &[Arg], block: Option<&BlockArg>) {
        for arg in args {
            self.value(&arg.value);
        }
        self.method_block(name, block);
    }

    /// Свой метод по голому имени или через `self`.
    pub fn call_method(
        &mut self,
        written_name: &str,
        signature: &Signature,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let (name, bang) = split_bang(written_name);
        if self.default_of.is_some() {
            let message =
                format!("метод `{name}` в значении поля вызвать нельзя: объект ещё не готов");
            self.cx.error(span, message);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        let object = self.object(span);
        // `Text` проверит, что вернулась строка, а `Hash`, что вернулось целое число.
        if args.is_empty()
            && block.is_none()
            && let Some(kind) = common(name, object)
        {
            let value = self.guarded(bang, |b| b.emit(kind, span));
            return self.banged(written_name, signature.bang, value, span);
        }
        // То же проверит и `Method`, если аргументы есть только на вид: `self.to_s(*[])`.
        let is_common = common(name, object).is_some() && args.iter().any(Arg::is_splat);
        if !self.is_overridden(name) && !is_common {
            let value =
                self.call_function(written_name, signature, Some(object), args, block, span);
            return self.banged(written_name, signature.bang, value, span);
        }
        let values = self.arguments(name, signature, args, span).written;
        let block = self.passed_block(name, signature, block, span);
        let value = self.call_later(name, bang, values, args, block, span);
        self.banged(written_name, signature.bang, value, span)
    }

    /// Вызов у `self`, для которого метод или геттер выбирают при запуске. `values` это значения
    /// `args`.
    fn call_later(
        &mut self,
        name: &str,
        bang: bool,
        values: Vec<VarId>,
        args: &[Arg],
        block: Option<BlockSource>,
        span: Span,
    ) -> VarId {
        let receiver = self.object(span);
        let mut call = self.method_call(receiver, name, bang, values, args, block);
        // Без `*` числа для `Float` уже стали дробными, а символы вариантами: типы у наследника
        // такие же.
        if let InstrKind::Method { written, .. } = &mut call {
            written.ints.clear();
            written.symbols.clear();
        }
        self.guarded(bang, |b| b.emit(call, span))
    }

    /// `User.new(...)` или `User.guest`.
    pub fn class_call(
        &mut self,
        id: ClassId,
        written: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let (name, _) = split_bang(written);
        let class = self.cx.classes[id].clone();
        if class.broken {
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        if name != "new" {
            let message = match class.class_method(name) {
                Some(method) if !method.private || self.class == Some(method.owner) => {
                    let name = format!("{}.{written}", class.name);
                    let signature = &method.signature;
                    let value = self.call_function(&name, signature, None, args, block, span);
                    return self.banged(written, signature.bang, value, span);
                }
                Some(method) => {
                    let owner = self.cx.classes[method.owner].title();
                    format!(
                        "`{name}` это `private` метод {owner}, вызвать его можно только из \
                         текста этого класса"
                    )
                }
                None if class.visible_method(name).is_some() => {
                    format!(
                        "`{name}` это метод объекта {}, его вызывают у объекта",
                        class.title()
                    )
                }
                None if class.visible_field(name).is_some() => {
                    format!("`{name}` это поле {}, его читают у объекта", class.title())
                }
                None => format!("у {} нет метода `{name}`", class.title()),
            };
            self.cx.error(span, message);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        let new = format!("{}.new", class.name);
        let mut values: Vec<Option<VarId>> = vec![None; class.fields.len()];
        let mut wrong_args = false;
        for arg in args {
            let label = arg.name.as_ref().map(|label| &*label.name);
            let field = label.and_then(|name| class.field(name));
            let hint = field.map(|id| class.fields[id].hint.clone());
            let value = self.value_as(&arg.value, &hint.unwrap_or_default());
            let problem = match (label, field) {
                (None, _) => format!("в `{new}` нужно имя поля: `имя: значение`"),
                (Some(name), None) => format!("у {} нет поля `{name}`", class.title()),
                (Some(name), Some(id)) => {
                    let field = &class.fields[id];
                    let what = if field.lazy {
                        "`lazy`"
                    } else if field.access == Access::Private && field.default.is_some() {
                        "`private` со значением по умолчанию"
                    } else {
                        values[id] = Some(value);
                        continue;
                    };
                    format!("поле `{name}` это {what}, в `{new}` его не передают")
                }
            };
            self.cx.error(arg.value.span, problem);
            wrong_args = true;
        }
        if let Some(block) = block {
            self.method_block(&new, Some(block));
            self.no_block(&new, block);
        }

        let object = self.emit(InstrKind::New(id), span);
        for (field, value) in values.into_iter().enumerate() {
            let info = &class.fields[field];
            if info.lazy {
                continue;
            }
            let value = match (value, info.default) {
                (Some(value), _) => value,
                (None, Some(default)) => {
                    // Место, а не сама ошибка, есть только у `new`: код значения её не поменяет.
                    let object = if class.kind == ClassKind::Error {
                        self.emit(InstrKind::Copy(object), span)
                    } else {
                        object
                    };
                    let call = InstrKind::Call {
                        func: default,
                        args: vec![object],
                        block: None,
                    };
                    self.emit(call, span)
                }
                // Скорее всего, поле есть, но имя написали неправильно или забыли.
                (None, None) if wrong_args => continue,
                (None, None) => {
                    let message = format!("в вызове `{new}` не хватает поля `{}`", info.name);
                    self.cx.error(span, message);
                    continue;
                }
            };
            if let Some(setter) = class.setter(&info.name) {
                self.call_setter(setter, object, value, span);
            } else {
                let write = InstrKind::SetField {
                    object,
                    class: id,
                    field,
                    value,
                };
                self.emit(write, span);
            }
        }
        let ready = self.emit(InstrKind::Ready(object), span);
        self.banged(written, Bang::Useless, ready, span)
    }
}
