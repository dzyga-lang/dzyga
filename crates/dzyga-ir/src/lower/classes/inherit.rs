//! Наследование: порядок классов, поля и методы родителя, проверка имён и сигнатур, `super`.

use std::collections::HashSet;
use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Arg, BlockArg, Class, ClassKind, Def, Field, Method, Type, TypeKind};

use super::{BUILTIN_TYPES, ClassInfo, FieldInfo, MethodInfo, is_operator, setter_name};
use crate::lower::{Builder, Context, Hint, Item, LocalKind, super_params};
use crate::{Access, BlockSource, ClassId, FieldId, InstrKind, VarId};

impl Context {
    /// Дополняет описания классов тем, что они получают от родителей. Обходим без рекурсии:
    /// цепочка классов в файле может быть любой длины.
    pub fn inherit(&mut self, items: &[Item]) {
        let classes = items.iter().filter_map(|item| match item {
            Item::Class(_, class) => Some(*class),
            Item::Def(_) => None,
        });
        let classes: Vec<&Class> = classes.collect();
        let mut broken = vec![false; classes.len()];
        let mut parents = vec![None; classes.len()];
        for (id, class) in classes.iter().enumerate() {
            match self.find_parent(class) {
                Ok(parent) => parents[id] = parent,
                Err((span, message)) => {
                    self.error(span, message);
                    broken[id] = true;
                }
            }
        }

        let mut ready = vec![false; classes.len()];
        let mut around = vec![false; classes.len()];
        for first in 0..classes.len() {
            // От наследника к предкам, пока не дойдём до готового.
            let mut path: Vec<ClassId> = Vec::new();
            let mut next = Some(first);
            while let Some(id) = next.filter(|id| !ready[*id]) {
                if around[id] {
                    let last = *path.last().expect("этот класс уже встретили");
                    let parent = classes[last].parent.as_ref();
                    let span = parent.expect("родитель здесь есть").span;
                    let message = format!("класс `{}` наследует сам себя", classes[id].name);
                    self.error(span, message);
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
                broken[id] |= parents[id].is_some_and(|parent: ClassId| broken[parent]);
                if broken[id] {
                    self.class_mut(id).broken = true;
                } else {
                    self.add_inherited(id, parents[id], &classes);
                }
            }
        }
    }

    fn find_parent(&self, class: &Class) -> Result<Option<ClassId>, (Span, String)> {
        let Some(parent) = &class.parent else {
            return Ok(None);
        };
        let name = &parent.name;
        let message = if BUILTIN_TYPES.contains(&name.as_str()) {
            format!("`{name}` это встроенный тип, наследовать можно только класс")
        } else {
            match self.class(name) {
                Some(id) if self.classes[id].kind == ClassKind::Class => return Ok(Some(id)),
                Some(_) => format!("`{name}` это структура, наследовать можно только класс"),
                None => format!("класса `{name}` нет"),
            }
        };
        Err((parent.span, message))
    }

    fn class_mut(&mut self, id: ClassId) -> &mut ClassInfo {
        Rc::get_mut(&mut self.classes[id]).expect("описания классов ещё никому не отдали")
    }

    /// Проверяет поля и методы класса и собирает его описание. Описание родителя уже готово.
    fn add_inherited(&mut self, id: ClassId, parent_id: Option<ClassId>, classes: &[&Class]) {
        let class = classes[id];
        let parent = parent_id.map(|parent| self.classes[parent].clone());
        let own = self.class_mut(id);
        own.parent = parent_id;
        let own_fields = std::mem::take(&mut own.fields);
        let own_methods = std::mem::take(&mut own.methods);
        let mut info = ClassInfo {
            id,
            kind: own.kind,
            name: own.name.clone(),
            parent: parent_id,
            broken: false,
            fields: Vec::new(),
            methods: Vec::new(),
            overridden: HashSet::new(),
        };
        if let Some(parent) = &parent {
            let fields = parent.fields.iter().cloned();
            info.fields = fields.map(|f| FieldInfo { own: false, ..f }).collect();
            info.methods = parent.methods.clone();
        }

        for (field, written) in own_fields.into_iter().zip(&class.fields) {
            if let Some(parent) = &parent {
                self.check_field_name(parent, written, classes);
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
        for (method, written) in own_methods.into_iter().zip(&class.methods) {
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
                self.check_override(parent, written, classes);
            }
            match known {
                Some(known) if !info.methods[known].private => {
                    let owner = info.methods[known].owner;
                    info.methods[known] = MethodInfo { owner, ..method };
                }
                Some(known) => info.methods[known] = method,
                None => info.methods.push(method),
            }
        }
        *self.class_mut(id) = info;
        drop(parent);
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

    fn check_field_name(&mut self, parent: &ClassInfo, field: &Field, classes: &[&Class]) {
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
            if mark(first) != mark(field) || !same_type(&first.ty, &field.ty) {
                let word = match known.access {
                    Access::ReadWrite => "writable ",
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

    fn check_override(&mut self, parent: &ClassInfo, method: &Method, classes: &[&Class]) {
        let name = &method.def.name;
        let base = field_name(name);
        // Открытый метод переопределяют, даже если поле за геттером или сеттером `private`.
        if let Some(known) = parent.method(name).filter(|known| !known.private) {
            let owner = self.classes[known.from].title();
            if method.private {
                let message =
                    format!("`{name}` это открытый метод {owner}, `private` здесь лишний");
                self.error(method.span, message);
                return;
            }
            let mut methods = classes[known.from].methods.iter();
            let known = methods.find(|method| method.def.name == *name);
            let known = &known.expect("метод написан в этом классе").def;
            self.check_signature(method, known, &owner);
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
        if let Some(field) = field.filter(|_| method.private) {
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

    /// Сверяет метод с методом родителя. `raises` и сами значения по умолчанию не смотрим.
    fn check_signature(&mut self, method: &Method, known: &Def, owner: &str) {
        let def = &method.def;
        let name = &def.name;
        let shape = |def: &Def| -> Vec<(String, bool, bool)> {
            let params = def.params.iter();
            let params = params.map(|p| (p.name.clone(), p.block, p.default.is_some()));
            params.collect()
        };
        let need = format!("как у {owner}: `{}`", show_signature(known));
        if shape(def) != shape(known) {
            let message = format!("параметры `{name}` должны быть {need}");
            self.error(method.span, message);
            return;
        }
        let same = |a: &Option<Type>, b: &Option<Type>| match (a, b) {
            (Some(a), Some(b)) => same_type(a, b),
            (None, None) => true,
            _ => false,
        };
        for (param, known) in def.params.iter().zip(&known.params) {
            if !same(&param.ty, &known.ty) {
                let span = param.ty.as_ref().map_or(param.span, |ty| ty.span);
                let message = format!("тип параметра `{}` должен быть {need}", param.name);
                self.error(span, message);
            }
        }
        if !same(&def.result, &known.result) {
            let span = def.result.as_ref().map_or(method.span, |ty| ty.span);
            self.error(span, format!("тип результата `{name}` должен быть {need}"));
        }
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

fn same_types(a: &[Type], b: &[Type]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_type(a, b))
}

/// Одинаково ли написаны типы. Место в файле не важно.
fn same_type(a: &Type, b: &Type) -> bool {
    match (&a.kind, &b.kind) {
        (TypeKind::Nil, TypeKind::Nil) => true,
        (
            TypeKind::Named { path, args },
            TypeKind::Named {
                path: other,
                args: others,
            },
        ) => path == other && same_types(args, others),
        (TypeKind::Optional(a), TypeKind::Optional(b)) => same_type(a, b),
        (TypeKind::Tuple(a), TypeKind::Tuple(b)) => same_types(a, b),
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
            same_types(params, other_params)
                && same_type(result, other_result)
                && same_types(raises, other_raises)
        }
        _ => false,
    }
}

fn show_types(types: &[Type]) -> String {
    let types: Vec<String> = types.iter().map(show_type).collect();
    types.join(", ")
}

fn show_type(ty: &Type) -> String {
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
fn show_signature(def: &Def) -> String {
    let params = def.params.iter().map(|param| {
        let block = if param.block { "&" } else { "" };
        let ty = param.ty.as_ref();
        let ty = ty.map_or(String::new(), |ty| format!(" : {}", show_type(ty)));
        let default = if param.default.is_some() {
            " = ..."
        } else {
            ""
        };
        format!("{block}{}{ty}{default}", param.name)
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
    format!("def {}{params}{result}", def.name)
}

/// Что вызывает `super`, если своего метода у предков нет.
enum Usual {
    Text,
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
            // Самая первая переменная это `self`.
            let kind = self.f.locals[i + 1].kind.clone();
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
            _ if self.default_of.is_some() => "`super` в значении поля писать нельзя".into(),
            (Some(_), Some(_)) if self.in_param => {
                "`super` в значении параметра по умолчанию писать нельзя".into()
            }
            (Some(class), Some(def)) => {
                let class = &self.cx.classes[class];
                match class.parent {
                    Some(parent) => return self.call_parent(parent, def, args, block, span),
                    None => format!("у {} нет родителя, `super` вызвать нечего", class.title()),
                }
            }
            _ => "`super` бывает только в методах класса".into(),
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
        if let Some(method) = parent.method(name) {
            let signature = &method.signature;
            let object = self.object(span);
            if let Some(args) = args {
                return self.call_function(name, signature, Some(object), args, block, span);
            }
            let mut values = vec![object];
            let mut block = None;
            for (param, local) in def.params.iter().zip(super_params(def)) {
                if param.block {
                    block = self.super_block(&local, span);
                } else {
                    values.push(self.super_param(&local, span));
                }
            }
            let call = InstrKind::Call {
                func: signature.id,
                args: values,
                block,
            };
            return self.emit(call, span);
        }

        let field = parent.field(field_name(name));
        let usual = match (name.as_str(), field) {
            ("to_s", _) => Usual::Text,
            ("==", _) => Usual::Same,
            (_, Some(field)) if name.ends_with('=') => Usual::Write(field),
            (_, Some(field)) => Usual::Read(field),
            (_, None) => {
                let message = format!("у {} и его предков нет метода `{name}`", parent.title());
                return self.wrong_super(message, args, block, span);
            }
        };
        let hint = match usual {
            Usual::Write(field) => parent.fields[field].hint.clone(),
            _ => Hint::default(),
        };
        // У `==` и сеттера один параметр, у `to_s` и геттера их нет.
        let param = def.params.first();
        let value = match (args, param) {
            (None, None) => None,
            (Some([]), None) if block.is_none() => None,
            (None, Some(_)) => Some(self.super_param(&super_params(def)[0], span)),
            (Some([arg]), Some(param))
                if block.is_none() && arg.name.as_ref().is_none_or(|n| *n == param.name) =>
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
