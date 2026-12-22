//! Классы: описание, проверки имён, создание объекта и свои поля и методы внутри класса.

use std::rc::Rc;

use dzyga_syntax::ast::{Arg, BlockArg, Class, Def, Expr, ExprKind, Mark, Method, Type, TypeKind};
use dzyga_syntax::{Op, Span};

use super::{
    Builder, Context, Hint, LocalKind, Place, Signature, compound, hint, is_int, lower_def,
    no_field_args, written,
};
use crate::names::SELF;
use crate::{
    Access, ClassId, End, Field, FieldId, FuncId, Function, InstrKind, MethodParam, VarId,
};

/// Типы, которые есть в языке сами.
const BUILTIN_TYPES: &[&str] = &["Int", "Float", "Bool", "String", "Symbol", "Array"];

pub struct ClassInfo {
    pub name: Rc<str>,
    fields: Vec<FieldInfo>,
    methods: Vec<MethodInfo>,
}

struct FieldInfo {
    name: Rc<str>,
    access: Access,
    hint: Hint,
    default: Option<FuncId>,
}

struct MethodInfo {
    name: Rc<str>,
    private: bool,
    signature: Rc<Signature>,
}

impl ClassInfo {
    /// Поле это или метод класса.
    pub fn has(&self, name: &str) -> bool {
        self.field(name).is_some() || self.method(name).is_some()
    }

    fn field(&self, name: &str) -> Option<FieldId> {
        self.fields.iter().position(|field| &*field.name == name)
    }

    fn method(&self, name: &str) -> Option<&Rc<Signature>> {
        let method = self.methods.iter().find(|method| &*method.name == name)?;
        Some(&method.signature)
    }

    fn setter(&self, field: &str) -> Option<&Rc<Signature>> {
        self.method(&format!("{field}="))
    }

    /// То, что нужно при запуске.
    pub fn describe(&self) -> crate::Class {
        let fields = self.fields.iter().map(|field| Field {
            name: field.name.clone(),
            access: field.access,
            float: field.hint.float == Some(0),
        });
        let methods = self.methods.iter().map(|method| {
            let params = method.signature.params.iter().map(|param| MethodParam {
                name: param.name.as_str().into(),
                float: param.hint.float == Some(0),
                default: param.default,
            });
            crate::Method {
                name: method.name.clone(),
                private: method.private,
                func: method.signature.id,
                params: params.collect(),
                block: method.signature.block.is_some(),
            }
        });
        crate::Class {
            name: self.name.clone(),
            fields: fields.collect(),
            methods: methods.collect(),
        }
    }
}

/// Поле класса, в тексте которого стоит его голое имя.
pub struct OwnField {
    name: Rc<str>,
    class: ClassId,
    id: FieldId,
    pub hint: Hint,
}

/// Сначала значения полей по умолчанию, потом методы: в таком порядке розданы номера.
pub fn lower_class(cx: &mut Context, id: ClassId, class: &Class, functions: &mut Vec<Function>) {
    for (i, field) in class.fields.iter().enumerate() {
        let Some(default) = &field.default else {
            continue;
        };
        let code = std::slice::from_ref(default);
        let mut function = Builder::new(cx, Place::Field, Some(id), functions.len(), code);
        function.default_of = Some(i);
        function.params(std::iter::once((SELF, Hint::default(), default.span)));
        let value = function.value_as(default, &hint(Some(&field.ty)));
        function.end(End::Return(value));
        functions.push(function.finish(format!("{}.@{}", class.name, field.name), 1));
    }
    for method in &class.methods {
        lower_def(cx, &method.def, Some(id), functions);
    }
}

// Объявление

impl Context {
    pub fn collect_class(&mut self, class: &Class, next_id: &mut FuncId) {
        let name = &class.name;
        if BUILTIN_TYPES.contains(&name.as_str()) {
            let message = format!("`{name}` это встроенный тип, назови класс иначе");
            self.error(class.name_span, message);
        }
        if self.class(name).is_some() {
            self.error(class.name_span, format!("класс `{name}` уже есть"));
        }
        let mut take_id = || {
            *next_id += 1;
            *next_id - 1
        };
        let fields = class.fields.iter().map(|field| FieldInfo {
            name: field.name.as_str().into(),
            access: match field.mark {
                None => Access::Read,
                Some((Mark::Writable, _)) => Access::ReadWrite,
                Some((Mark::Private, _)) => Access::Private,
            },
            hint: hint(Some(&field.ty)),
            default: field.default.as_ref().map(|_| take_id()),
        });
        let mut info = ClassInfo {
            name: name.as_str().into(),
            fields: fields.collect(),
            methods: Vec::new(),
        };
        for method in &class.methods {
            let name = &method.def.name;
            if info.method(name).is_some() {
                self.error(method.span, format!("метод `{name}` уже есть"));
            }
            self.check_method(class, method);
            info.methods.push(MethodInfo {
                name: name.as_str().into(),
                private: method.private,
                signature: Rc::new(self.signature(&method.def, next_id)),
            });
        }
        self.classes.push(Rc::new(info));
    }

    fn check_method(&mut self, class: &Class, method: &Method) {
        let def = &method.def;
        let field = |name: &str| class.fields.iter().find(|field| field.name == name);
        if def.name == "new" {
            self.error(method.span, "`new` у класса уже есть, он создаётся сам");
        } else if let Some(name) = def.name.strip_suffix('=') {
            self.check_setter(name, def, method.span);
            let Some(field) = field(name) else {
                return;
            };
            if let Some((Mark::Writable, span)) = field.mark
                && !method.private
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
        } else if field(&def.name).is_some() && !def.params.is_empty() {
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

    fn check_to_s(&mut self, method: &Method) {
        let is_string = |ty: &Type| match &ty.kind {
            TypeKind::Named { path, args } => args.is_empty() && *path == ["String"],
            _ => false,
        };
        let def = &method.def;
        if method.private {
            self.error(
                method.span,
                "`to_s` нужен для вывода, он не может быть `private`",
            );
        }
        if !def.params.is_empty() {
            self.error(method.span, "у `to_s` нет параметров");
        }
        match &def.result {
            Some(ty) if is_string(ty) => {}
            Some(ty) => self.error(ty.span, "`to_s` возвращает строку, напиши `: String`"),
            None => {
                let message = "у `to_s` нужен тип результата: `def to_s : String`";
                self.error(method.span, message);
            }
        }
    }
}

impl Builder<'_> {
    // Имена внутри класса

    fn own_class(&self) -> Option<Rc<ClassInfo>> {
        self.class.map(|id| self.cx.classes[id].clone())
    }

    pub fn own_field(&self, name: &str) -> Option<OwnField> {
        let class = self.class?;
        let info = &self.cx.classes[class];
        let id = info.field(name)?;
        let field = &info.fields[id];
        Some(OwnField {
            name: field.name.clone(),
            class,
            id,
            hint: field.hint.clone(),
        })
    }

    pub fn own_method(&self, name: &str) -> Option<Rc<Signature>> {
        self.cx.classes[self.class?].method(name).cloned()
    }

    /// Можно ли здесь писать `self`.
    pub fn has_self(&self) -> bool {
        self.class.is_some() && self.default_of.is_none()
    }

    pub fn self_value(&mut self, span: Span) -> VarId {
        if self.has_self() {
            return self.object(span);
        }
        let message = if self.class.is_some() {
            "в значении поля `self` нет: объект ещё не готов"
        } else {
            "`self` бывает только в методах класса"
        };
        self.cx.error(span, message);
        self.emit(InstrKind::Nil, span)
    }

    /// Объект, в классе которого написан код. Он не меняется, поэтому копия не нужна.
    fn object(&mut self, span: Span) -> VarId {
        let (level, id, cell) = match self.local(SELF) {
            Some((level, LocalKind::Var { id, cell, .. })) => (level, *id, *cell),
            _ => unreachable!("внутри класса `self` есть всегда"),
        };
        if level == 0 && !cell {
            return id;
        }
        let read = self.read(level, id, cell, span);
        self.emit(read, span)
    }

    // Поля

    /// В значении поля по умолчанию видны только поля выше.
    fn check_field(&mut self, field: &OwnField, span: Span) {
        if self.default_of.is_some_and(|current| field.id >= current) {
            let message = format!(
                "у поля `{}` здесь ещё нет значения: видны только поля, объявленные выше",
                field.name
            );
            self.cx.error(span, message);
        }
    }

    pub fn read_field(&mut self, field: &OwnField, span: Span) -> VarId {
        self.check_field(field, span);
        let read = InstrKind::Field {
            object: self.object(span),
            class: field.class,
            field: field.id,
        };
        self.emit(read, span)
    }

    /// `count = 5` и `count += 1`, где `count` это поле.
    pub fn assign_field(
        &mut self,
        field: &OwnField,
        place: Span,
        op: Op,
        value: &Expr,
        span: Span,
    ) -> VarId {
        let value = if op == Op::Assign {
            self.check_field(field, place);
            self.value_as(value, &field.hint)
        } else {
            let old = self.read_field(field, place);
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

    /// Новое значение для `+=` и других составных присваиваний.
    fn combine(&mut self, op: Op, old: VarId, value: &Expr, span: Span) -> VarId {
        let value = self.value(value);
        self.emit(InstrKind::Binary(compound(op), old, value), span)
    }

    /// `x.name = 5` и `x.name += 1`. Значение это то, что написано справа, а не то, что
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
        let object = self.value(object);
        let int = op == Op::Assign && is_int(value);
        let value = if op == Op::Assign {
            self.value(value)
        } else {
            let read = InstrKind::Method {
                receiver: object,
                name: name.into(),
                args: Vec::new(),
                written: written(&[]),
                block: None,
            };
            let old = self.emit(read, place);
            self.combine(op, old, value, span)
        };
        let write = InstrKind::SetName {
            object,
            name: name.into(),
            value,
            int,
        };
        self.emit(write, place);
        value
    }

    /// `self.name = 5`: сеттер или поле известны заранее.
    fn assign_self(&mut self, name: &str, place: Span, op: Op, value: &Expr, span: Span) -> VarId {
        let class = self.own_class().expect("`self` есть только в классе");
        let setter = class.setter(name);
        let field = self.own_field(name);
        if setter.is_none() && field.is_none() {
            let message = format!("у класса `{}` нет поля или сеттера `{name}`", class.name);
            self.cx.error(place, message);
            return self.value(value);
        }
        let value = if op == Op::Assign {
            let hint = match (setter, &field) {
                (Some(setter), _) => setter.params.first().map(|param| param.hint.clone()),
                (None, field) => field.as_ref().map(|field| field.hint.clone()),
            };
            self.value_as(value, &hint.unwrap_or_default())
        } else {
            let old = self.self_call(name, &[], None, place);
            self.combine(op, old, value, span)
        };
        match (setter, &field) {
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
        name: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        if let Some(signature) = self.own_method(name) {
            return self.call_method(name, &signature, args, block, span);
        }
        let plain = args.is_empty() && block.is_none();
        let field = self.own_field(name);
        if let (Some(field), true) = (&field, plain) {
            return self.read_field(field, span);
        }
        if name == "to_s" && plain {
            let object = self.object(span);
            return self.emit(InstrKind::Text(object), span);
        }
        let message = if field.is_some() {
            no_field_args(name)
        } else if name == "to_s" {
            "у `to_s` нет аргументов и блока".to_string()
        } else {
            let class = self.own_class().expect("`self` есть только в классе");
            format!("у класса `{}` нет поля или метода `{name}`", class.name)
        };
        self.cx.error(span, message);
        self.check_rest(name, args, block);
        self.emit(InstrKind::Nil, span)
    }

    /// Ищет ошибки в аргументах вызова, который уже не получился.
    fn check_rest(&mut self, name: &str, args: &[Arg], block: Option<&BlockArg>) {
        for arg in args {
            self.value(&arg.value);
        }
        self.method_block(name, block);
    }

    /// Свой метод по голому имени или через `self`.
    pub fn call_method(
        &mut self,
        name: &str,
        signature: &Signature,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        if self.default_of.is_some() {
            let message =
                format!("метод `{name}` в значении поля вызвать нельзя: объект ещё не готов");
            self.cx.error(span, message);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        let object = self.object(span);
        // `Text` проверит, что вернулась строка.
        if name == "to_s" && args.is_empty() && block.is_none() {
            return self.emit(InstrKind::Text(object), span);
        }
        self.call_function(name, signature, Some(object), args, block, span)
    }

    /// `User.new(...)`. Других методов у самого класса пока нет.
    pub fn class_call(
        &mut self,
        id: ClassId,
        name: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let class = self.cx.classes[id].clone();
        if name != "new" {
            let message = format!("у класса `{}` нет метода `{name}`", class.name);
            self.cx.error(span, message);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        let new = format!("{}.new", class.name);
        let mut values: Vec<Option<VarId>> = vec![None; class.fields.len()];
        let mut wrong_args = false;
        for arg in args {
            let field = arg.name.as_ref().and_then(|name| class.field(name));
            let hint = field.map(|id| class.fields[id].hint.clone());
            let value = self.value_as(&arg.value, &hint.unwrap_or_default());
            let problem = match (&arg.name, field) {
                (None, _) => format!("в `{new}` нужно имя поля: `имя: значение`"),
                (Some(name), None) => format!("у класса `{}` нет поля `{name}`", class.name),
                (Some(name), Some(id)) => {
                    let field = &class.fields[id];
                    if field.access != Access::Private || field.default.is_none() {
                        values[id] = Some(value);
                        continue;
                    }
                    format!(
                        "поле `{name}` это `private` со значением по умолчанию, в `{new}` его \
                         не передают"
                    )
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
            let value = match (value, info.default) {
                (Some(value), _) => value,
                (None, Some(default)) => {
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
        self.emit(InstrKind::Ready(object), span);
        object
    }
}
