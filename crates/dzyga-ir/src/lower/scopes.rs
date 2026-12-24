//! Имена в телах файла, модулей, классов и структур: кто что объявил и где искать имя.

use std::collections::HashMap;
use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Class, ClassKind, Enum, Expr, ExprKind, Module};

use super::classes::{BUILTIN_TYPES, count_functions};
use super::enums::EnumInfo;
use super::{BUILTINS, Context, Item, Signature};
use crate::{ClassId, ConstId, Constant, EnumId, FuncId, Program};

pub type ScopeId = usize;

/// Константа с таким именем путала бы: `Set[0]` создаёт `Set`, `Range` это тип, а `Error` любая
/// ошибка.
const TAKEN_CONSTANTS: &[&str] = &["Hash", "Set", "Range", "Error"];

/// Константа с аргументами программы.
pub const ARGS: &str = "ARGS";

/// Тело с именами: файл, модуль, класс, структура или `error`.
#[derive(Clone)]
pub struct Scope {
    /// Тело вокруг, у файла его нет.
    pub outer: Option<ScopeId>,
    /// Есть у тела класса, структуры и `error`.
    pub class: Option<ClassId>,
    /// Полное имя: `Shop::Item`. У файла пустое.
    pub name: Rc<str>,
    /// Функции файла или модуля. `def self.` лежат в описании класса.
    pub functions: HashMap<String, Rc<Signature>>,
    /// Где они объявлены.
    function_places: HashMap<String, Span>,
    /// Есть у модуля: имена всех его частей. В одном файле часть только одна.
    parts: Vec<Span>,
    /// Имена с большой буквы и места, где они объявлены.
    names: HashMap<String, (Named, Span)>,
}

/// Что стоит за именем с большой буквы.
#[derive(Clone, Copy, PartialEq)]
pub enum Named {
    Const(ConstId),
    Class(ClassId),
    Enum(EnumId),
    Module(ScopeId),
}

/// Почему имя не нашлось.
pub enum Missing {
    Error(String),
    /// Об ошибке уже сказали: у класса неверный родитель.
    Told,
    /// Сначала нужно найти родителя этого класса.
    Parent(ClassId),
}

/// Константа из тела модуля или класса: её значение это отдельная функция.
#[derive(Clone, Copy)]
pub struct BodyConst {
    pub id: ConstId,
    pub func: FuncId,
    /// Всё присваивание.
    pub span: Span,
}

impl Scope {
    pub const FILE: ScopeId = 0;

    pub fn new(outer: Option<ScopeId>, class: Option<ClassId>, name: Rc<str>) -> Self {
        Self {
            outer,
            class,
            name,
            functions: HashMap::new(),
            function_places: HashMap::new(),
            parts: Vec::new(),
            names: HashMap::new(),
        }
    }

    /// Полное имя того, что объявлено в этом теле.
    fn full_name(&self, name: &str) -> String {
        if self.name.is_empty() {
            name.to_string()
        } else {
            format!("{}::{name}", self.name)
        }
    }

    pub fn own(&self, name: &str) -> Option<Named> {
        self.names.get(name).map(|(named, _)| *named)
    }
}

impl Context {
    pub fn scope_mut(&mut self, scope: ScopeId) -> &mut Scope {
        // Копия нужна, только если это тело есть и в состоянии консоли до этого ввода.
        Rc::make_mut(&mut self.scopes[scope])
    }

    /// Объявлено ли это до текущего ввода консоли: такое имя можно объявить заново.
    fn is_old(&self, span: Span) -> bool {
        span.start < self.input
    }

    // Объявление

    /// Собирает всё из этого тела и тел внутри него. Номера функций раздаёт в порядке `items`.
    pub fn collect_body<'a>(
        &mut self,
        scope: ScopeId,
        body: &'a [Expr],
        items: &mut Vec<Item<'a>>,
        next_id: &mut FuncId,
    ) {
        for statement in body {
            match &statement.kind {
                ExprKind::Def(def) => {
                    items.push(Item::Def(scope, def));
                    self.note_own_check(&def.name, statement.span);
                    let signature = self.signature(def, next_id);
                    if scope == Scope::FILE && BUILTINS.contains(&def.name.as_str()) {
                        let message =
                            format!("`{}` это встроенная функция, назови свою иначе", def.name);
                        self.error(statement.span, message);
                    }
                    let known = self.scopes[scope].function_places.get(&def.name);
                    let known = known.copied().filter(|known| !self.is_old(*known));
                    if let Some(known) = known {
                        let message = format!("функция `{}` уже есть", def.name);
                        self.repeated(statement.span, message, known);
                    } else {
                        let scope = self.scope_mut(scope);
                        let place = statement.span;
                        scope.function_places.insert(def.name.clone(), place);
                        let signature = Rc::new(signature);
                        scope.functions.insert(def.name.clone(), signature);
                    }
                }
                ExprKind::Class(class) => self.collect_nested(scope, class, items, next_id),
                ExprKind::Enum(declared) => self.collect_enum(scope, declared, items),
                ExprKind::Module(module) => {
                    let inner = self.collect_module(scope, module);
                    self.collect_body(inner, &module.body, items, next_id);
                }
                ExprKind::Assign {
                    target, ty, value, ..
                } => {
                    let ExprKind::Const(name) = &target.kind else {
                        continue;
                    };
                    if TAKEN_CONSTANTS.contains(&name.as_str()) {
                        let message =
                            format!("`{name}` это встроенный тип, назови константу иначе");
                        self.error(target.span, message);
                    }
                    self.check_args(name, target.span, "константу");
                    let id = self.constants.len();
                    self.constants.push(Constant {
                        name: self.scopes[scope].full_name(name),
                        span: Some(statement.span),
                        // В запущенном файле значение появляется, когда выполнение дошло до места.
                        func: (!self.in_main).then_some(*next_id),
                    });
                    self.declare(scope, name, Named::Const(id), statement.span);
                    // Константу запущенного файла вычисляют прямо на её месте.
                    if scope != Scope::FILE || !self.in_main {
                        items.push(Item::Const(scope, id, ty.as_ref(), value));
                        self.body_constants.push(BodyConst {
                            id,
                            func: *next_id,
                            span: statement.span,
                        });
                        *next_id += 1;
                    }
                }
                ExprKind::Test(test) => {
                    items.push(Item::Test(test, statement.span));
                    *next_id += 1;
                }
                ExprKind::Group(group) => {
                    items.push(Item::Group(group));
                    *next_id += count_functions(group);
                }
                _ => {}
            }
        }
    }

    fn collect_nested<'a>(
        &mut self,
        outer: ScopeId,
        class: &'a Class,
        items: &mut Vec<Item<'a>>,
        next_id: &mut FuncId,
    ) {
        self.check_type_name(&class.name, class.name_span, accusative(class.kind));
        let id = self.classes.len();
        let scope = self.scopes.len();
        let name: Rc<str> = self.scopes[outer].full_name(&class.name).into();
        items.push(Item::Class(id, class));
        for method in &class.methods {
            self.note_own_check(&method.def.name, class.name_span);
        }
        let inner = Scope::new(Some(outer), Some(id), name.clone());
        self.scopes.push(Rc::new(inner));
        self.collect_class(class, name, scope, next_id);
        self.declare(outer, &class.name, Named::Class(id), class.name_span);
        self.collect_body(scope, &class.items, items, next_id);
    }

    fn collect_enum<'a>(&mut self, scope: ScopeId, declared: &'a Enum, items: &mut Vec<Item<'a>>) {
        self.check_type_name(&declared.name, declared.name_span, "`enum`");
        let id = self.enums.len();
        let name = self.scopes[scope].full_name(&declared.name);
        self.enums
            .push(Rc::new(EnumInfo::new(declared, name, scope)));
        items.push(Item::Enum(id, declared));
        self.declare(scope, &declared.name, Named::Enum(id), declared.name_span);
    }

    /// Модуль с тем же именем из другого файла это тот же модуль.
    fn collect_module(&mut self, outer: ScopeId, module: &Module) -> ScopeId {
        self.check_type_name(&module.name, module.name_span, "модуль");
        if let Some(Named::Module(known)) = self.scopes[outer].own(&module.name) {
            let mut parts = self.scopes[known].parts.iter();
            if !parts.any(|part| self.same_file(*part, module.name_span)) {
                self.scope_mut(known).parts.push(module.name_span);
                // В этом вводе имя уже занято, хотя модуль и прежний.
                if self.input > 0 {
                    let place = (Named::Module(known), module.name_span);
                    let names = &mut self.scope_mut(outer).names;
                    names.insert(module.name.clone(), place);
                }
                return known;
            }
        }
        let scope = self.scopes.len();
        let name = self.scopes[outer].full_name(&module.name).into();
        let mut inner = Scope::new(Some(outer), None, name);
        inner.parts.push(module.name_span);
        self.scopes.push(Rc::new(inner));
        self.declare(outer, &module.name, Named::Module(scope), module.name_span);
        scope
    }

    fn check_type_name(&mut self, name: &str, span: Span, what: &str) {
        if BUILTIN_TYPES.contains(&name) {
            let message = format!("`{name}` это встроенный тип, назови {what} иначе");
            self.error(span, message);
        }
        self.check_args(name, span, what);
    }

    /// Имя `ARGS` занято в любом теле.
    fn check_args(&mut self, name: &str, span: Span, what: &str) {
        if name == ARGS {
            let message = format!("`ARGS` это аргументы программы, назови {what} иначе");
            self.error(span, message);
        }
    }

    /// Первое объявление имени остаётся, о втором говорим ошибкой.
    fn declare(&mut self, scope: ScopeId, name: &str, new: Named, span: Span) {
        let known = self.scopes[scope].names.get(name).copied();
        let Some((known, known_span)) = known.filter(|(_, span)| !self.is_old(*span)) else {
            let names = &mut self.scope_mut(scope).names;
            names.insert(name.to_string(), (new, span));
            return;
        };
        let constant = |what| format!("`{name}` это уже константа, назови {what} иначе");
        let (at, message) = match (known, new) {
            (Named::Const(_), Named::Const(_)) => {
                let message = format!("константа `{name}` уже есть, менять её нельзя");
                (span, message)
            }
            // Имя меняют у типа, даже если константа ниже.
            (_, Named::Const(_)) => (known_span, constant(self.accusative(known))),
            (Named::Const(_), _) => (span, constant(self.accusative(new))),
            (Named::Class(id), _) => {
                let what = match self.classes[id].kind {
                    ClassKind::Class => "класс",
                    ClassKind::Struct => "структура",
                    ClassKind::Error => "ошибка",
                };
                (span, format!("{what} `{name}` уже есть"))
            }
            (Named::Enum(_), _) => (span, format!("`enum` `{name}` уже есть")),
            (Named::Module(_), _) => (span, format!("модуль `{name}` уже есть")),
        };
        let other = if at == span { known_span } else { span };
        self.repeated(at, message, other);
    }

    /// Ошибка о повторе имени. Если другое объявление в другом файле, называет и его.
    fn repeated(&mut self, span: Span, message: String, other: Span) {
        if !self.same_file(span, other) {
            self.other_places.push((self.errors.len(), other));
        }
        self.error(span, message);
    }

    /// Для совета: назови класс иначе.
    fn accusative(&self, named: Named) -> &'static str {
        match named {
            Named::Const(_) => "константу",
            Named::Class(id) => accusative(self.classes[id].kind),
            Named::Enum(_) => "`enum`",
            Named::Module(_) => "модуль",
        }
    }

    // Поиск

    /// Имя в этом теле и телах вокруг. Предков у классов не смотрит.
    fn find_around(&self, scope: Option<ScopeId>, name: &str) -> Option<Named> {
        let next = |scope: &ScopeId| self.scopes[*scope].outer;
        let mut around = std::iter::successors(scope, next);
        let found = around.find_map(|scope| self.scopes[scope].own(name));
        found.or_else(|| (name == ARGS).then_some(Named::Const(Program::ARGS)))
    }

    /// Имя по правилам кода, написанного прямо в этом теле: само тело, предки его класса,
    /// тела вокруг.
    pub fn find(&self, scope: ScopeId, name: &str) -> Option<Named> {
        let inside = match self.scopes[scope].class {
            Some(class) => self.find_in_class(class, name, &|id| Ok(self.classes[id].parent)),
            None => Ok(self.scopes[scope].own(name)),
        };
        let inside = inside.ok().flatten();
        inside.or_else(|| self.find_around(self.scopes[scope].outer, name))
    }

    /// Имя из тела класса или его предков.
    fn find_in_class(
        &self,
        class: ClassId,
        name: &str,
        parent: &dyn Fn(ClassId) -> Result<Option<ClassId>, Missing>,
    ) -> Result<Option<Named>, Missing> {
        let mut next = Some(class);
        // Классы могут наследовать друг друга по кругу, об этом скажет `inherit`.
        for _ in 0..self.classes.len() {
            let Some(id) = next else {
                return Ok(None);
            };
            if let Some(found) = self.scopes[self.classes[id].scope].own(name) {
                return Ok(Some(found));
            }
            if self.classes[id].broken {
                return Err(Missing::Told);
            }
            next = parent(id)?;
        }
        if next.is_some() {
            return Err(Missing::Told);
        }
        Ok(None)
    }

    /// Остальные имена пути: каждое только внутри предыдущего.
    fn follow(
        &self,
        first: Named,
        rest: &[&str],
        parent: &dyn Fn(ClassId) -> Result<Option<ClassId>, Missing>,
    ) -> Result<Named, Missing> {
        let mut found = first;
        for name in rest {
            let (next, what) = match found {
                Named::Const(id) => {
                    let name = &self.constants[id].name;
                    let message = format!("`{name}` это константа, `::` после неё не бывает");
                    return Err(Missing::Error(message));
                }
                Named::Enum(id) => {
                    let name = &self.enums[id].about.name;
                    let message = format!("`{name}` это `enum`, `::` после него не бывает");
                    return Err(Missing::Error(message));
                }
                Named::Class(id) => {
                    let next = self.find_in_class(id, name, parent)?;
                    let what = match self.classes[id].kind {
                        ClassKind::Class => "классе",
                        ClassKind::Struct => "структуре",
                        ClassKind::Error => "ошибке",
                    };
                    (next, format!("{what} `{}`", self.classes[id].name))
                }
                Named::Module(scope) => {
                    let scope = &self.scopes[scope];
                    (scope.own(name), format!("модуле `{}`", scope.name))
                }
            };
            let missing = || Missing::Error(format!("в {what} нет имени `{name}`"));
            found = next.ok_or_else(missing)?;
        }
        Ok(found)
    }

    /// Путь из кода, написанного в этом теле.
    pub fn find_path(&self, scope: ScopeId, path: &[&str]) -> Result<Named, Missing> {
        let (first, rest) = path.split_first().expect("в пути есть хотя бы одно имя");
        let Some(found) = self.find(scope, first) else {
            return Err(Missing::Error(if rest.is_empty() && *first == "Hash" {
                "`Hash` это встроенный тип, создают его так: `{\"a\" => 1}`, пустой `{}`".into()
            } else if rest.is_empty() && *first == "Set" {
                "`Set` это встроенный тип, создают его так: `Set[1, 2]`, пустой `Set[]`".into()
            } else if rest.is_empty() && *first == "Range" {
                "`Range` это встроенный тип, создают его так: `1..3`, без конца `1..`".into()
            } else if rest.is_empty() && *first == "Error" {
                "`Error` это любая ошибка, создать её нельзя. Объяви свою, например \
                 `error NotFound`, и создай `NotFound.new(...)`"
                    .into()
            } else if rest.is_empty() {
                format!("константы `{first}` нет")
            } else {
                format!("ни модуля, ни класса `{first}` нет")
            }));
        };
        self.follow(found, rest, &|id| Ok(self.classes[id].parent))
    }

    /// Класс, структура, `error` или `enum`, который называет тип.
    pub fn find_type(&self, scope: ScopeId, path: &[String]) -> Option<Named> {
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        match self.find_path(scope, &path) {
            Ok(found @ (Named::Class(_) | Named::Enum(_))) => Some(found),
            _ => None,
        }
    }

    /// Родитель, написанный у класса. Ищем вокруг класса, а не в нём самом.
    pub fn find_parent(
        &self,
        class: ClassId,
        path: &[String],
        parent: &dyn Fn(ClassId) -> Result<Option<ClassId>, Missing>,
    ) -> Result<ClassId, Missing> {
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        let error = |message| Err(Missing::Error(message));
        let first = path[0];
        if BUILTIN_TYPES.contains(&first) {
            return error(format!(
                "`{first}` это встроенный тип, наследовать можно только класс"
            ));
        }
        let outer = self.scopes[self.classes[class].scope].outer;
        let Some(found) = self.find_around(outer, first) else {
            return error(if path.len() == 1 {
                format!("класса `{first}` нет")
            } else {
                format!("ни модуля, ни класса `{first}` нет")
            });
        };
        let what = match self.follow(found, &path[1..], parent)? {
            Named::Class(id) if self.classes[id].kind == ClassKind::Class => return Ok(id),
            Named::Class(id) if self.classes[id].kind == ClassKind::Error => "ошибка",
            Named::Class(_) => "структура",
            Named::Enum(_) => "`enum`",
            Named::Module(_) => "модуль",
            Named::Const(_) => "константа",
        };
        let name = path.join("::");
        error(format!(
            "`{name}` это {what}, наследовать можно только класс"
        ))
    }

    /// Функция по голому имени: в модулях вокруг, потом в файле.
    pub fn function(&self, scope: ScopeId, name: &str) -> Option<Rc<Signature>> {
        let next = |scope: &ScopeId| self.scopes[*scope].outer;
        let mut around = std::iter::successors(Some(scope), next);
        around.find_map(|scope| self.scopes[scope].functions.get(name).cloned())
    }
}

fn accusative(kind: ClassKind) -> &'static str {
    match kind {
        ClassKind::Class => "класс",
        ClassKind::Struct => "структуру",
        ClassKind::Error => "ошибку",
    }
}

/// `Shop` и `Shop::Item`: имена по порядку. `None`, если это другое выражение.
pub fn path_names(expr: &Expr) -> Option<Vec<&str>> {
    let mut names = Vec::new();
    let mut next = expr;
    loop {
        match &next.kind {
            ExprKind::Path { scope, name } => {
                names.push(name.as_str());
                next = scope;
            }
            ExprKind::Const(name) => {
                names.push(name);
                names.reverse();
                return Some(names);
            }
            _ => return None,
        }
    }
}
