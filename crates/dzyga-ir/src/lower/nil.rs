//! Работа с `nil`: цепочки с `?.`, `??`, `??=` и вызовы с `!`.

use dzyga_syntax::ast::{Expr, ExprKind};
use dzyga_syntax::{Op, Span};

use super::classes::ClassRule;
use super::scopes::Named;
use super::{Builder, Hint, LocalKind};
use crate::names::SELF;
use crate::{Bang, BlockId, End, InstrKind, RegionKind, VarId};

/// Цепочка с `?.`, которую сейчас переводим.
pub struct Chain {
    result: VarId,
    after: BlockId,
}

/// Имя без `!` на конце и был ли он.
pub fn split_bang(written: &str) -> (&str, bool) {
    match written.strip_suffix('!') {
        Some(name) => (name, true),
        None => (written, false),
    }
}

impl Builder<'_> {
    // `?.`

    /// Вся цепочка. `read` переводит то, что внутри: как значение или как место.
    pub fn chain(
        &mut self,
        inner: &Expr,
        read: impl FnOnce(&mut Self, &Expr) -> VarId,
        span: Span,
    ) -> VarId {
        let result = self.var(None);
        let after = self.block();
        self.f.chains.push(Chain { result, after });
        let value = read(self, inner);
        self.f.chains.pop();
        self.emit_to(result, InstrKind::Move(value), span);
        self.end(End::Jump(after));
        self.f.current = after;
        result
    }

    /// Объект перед точкой. Если это `?.`, а объект `nil`, остаток цепочки пропускаем.
    pub fn before_dot(&mut self, receiver: &Expr, safe: bool) -> VarId {
        let object = self.place(receiver);
        // Объект в методе есть всегда.
        if !safe || matches!(receiver.kind, ExprKind::SelfRef) {
            return object;
        }
        let chain = self.f.chains.last();
        let chain = chain.expect("вокруг `?.` всегда есть цепочка");
        let (result, after) = (chain.result, chain.after);
        self.emit_to(result, InstrKind::Nil, receiver.span);
        let is_nil = self.is_nil(object, receiver.span);
        let more = self.block();
        self.branch(is_nil, after, more);
        self.f.current = more;
        object
    }

    /// Ошибка, если перед `?.` стоит имя типа или модуля.
    pub fn safe_after_type(&mut self, receiver: &Expr, name: &str, span: Span) -> bool {
        let (what, owner) = match self.named(receiver) {
            Some(Named::Class(id)) => ("тип", self.cx.classes[id].name.clone()),
            Some(Named::Enum(id)) => ("тип", self.cx.enums[id].about.name.clone()),
            Some(Named::Module(id)) => ("модуль", self.cx.scopes[id].name.clone()),
            Some(Named::Const(_)) | None => return false,
        };
        let message = format!(
            "`{owner}` это {what}, `nil` там не бывает. Пиши через точку: `{owner}.{name}`"
        );
        self.cx.error(span, message);
        true
    }

    fn is_nil(&mut self, value: VarId, span: Span) -> VarId {
        let literal = self.emit(InstrKind::Nil, span);
        self.emit(InstrKind::IsLiteral { value, literal }, span)
    }

    // `??` и `??=`

    /// `old`, а если это `nil`, то значение, которое даёт `other`.
    pub fn or_else(
        &mut self,
        old: VarId,
        place: Span,
        other: impl FnOnce(&mut Self) -> VarId,
    ) -> VarId {
        let result = self.var(None);
        self.emit_to(result, InstrKind::Move(old), place);
        let is_nil = self.is_nil(result, place);
        let empty = self.block();
        let after = self.block();
        self.branch(is_nil, empty, after);
        self.f.current = empty;
        let value = other(self);
        self.emit_to(result, InstrKind::Move(value), place);
        self.end(End::Jump(after));
        self.f.current = after;
        result
    }

    /// `left ?? right`. Тип правой части берём у места, а если он там не написан, то слева.
    pub fn coalesce(&mut self, left: &Expr, right: &Expr, hint: &Hint) -> VarId {
        let old = self.value_as(left, hint);
        let hint = if hint.is_empty() {
            self.left_hint(left)
        } else {
            hint.clone()
        };
        self.or_else(old, left.span, |b| b.value_as(right, &hint))
    }

    /// Что известно о типе значения слева от `??`: он написан у переменной, параметра, своего
    /// поля или у результата функции.
    fn left_hint(&mut self, left: &Expr) -> Hint {
        if let Some(left) = self.inside_dbg(left) {
            return self.left_hint(left);
        }
        let found = match &left.kind {
            ExprKind::Local(_) => return self.known(left),
            ExprKind::Name(name) => match self.own_field(name) {
                Some(field) => Some(field.hint),
                None => self.called_hint(name),
            },
            ExprKind::Call {
                receiver: None,
                name,
                ..
            } => self.called_hint(name),
            ExprKind::Call {
                receiver: Some(receiver),
                name,
                ..
            } => match (&receiver.kind, self.named(receiver)) {
                (ExprKind::SelfRef, _) => match self.own_method(name) {
                    Some(getter) => Some(getter.result.clone()),
                    None => self.own_field(name).map(|field| field.hint),
                },
                (_, Some(Named::Class(id))) => self.cx.classes[id].class_result(name),
                (_, Some(Named::Module(scope))) => {
                    let function = self.cx.scopes[scope].functions.get(name);
                    function.map(|function| function.result.clone())
                }
                _ => None,
            },
            ExprKind::Binary {
                op: Op::Coalesce,
                left,
                ..
            } => return self.left_hint(left),
            // `self?.speed` то же, что `self.speed`.
            ExprKind::Chain(inner) | ExprKind::Try(inner) => return self.left_hint(inner),
            ExprKind::Rescue { value, .. } => return self.left_hint(value),
            _ => None,
        };
        found.unwrap_or_default()
    }

    /// Результат метода или функции, которую вызывают по этому имени.
    fn called_hint(&self, name: &str) -> Option<Hint> {
        if let Some(method) = self.own_method(name) {
            return Some(method.result.clone());
        }
        match self.class_rule(name) {
            Some(ClassRule::Call(id)) => self.cx.classes[id].class_result(name),
            Some(ClassRule::Wrong(_)) => None,
            None => {
                let function = self.cx.function(self.scope, name)?;
                Some(function.result.clone())
            }
        }
    }

    // `!`

    /// Результат вызова `written`. Если имя кончается на `!`, вместо `nil` будет `panic`, а
    /// `!`, который ничего не меняет, это ошибка.
    pub fn banged(&mut self, written: &str, bang: Bang, value: VarId, span: Span) -> VarId {
        let (name, true) = split_bang(written) else {
            return value;
        };
        match bang.check(name) {
            Ok(()) if bang.keeps_nil() => value,
            Ok(()) => self.not_nil(written, value, None, span),
            Err(message) => {
                self.cx.error(span, message);
                value
            }
        }
    }

    /// То же значение, а если это `nil`, то `panic` с именем `written`. `receiver` это объект,
    /// если метод выбирают при запуске.
    pub fn not_nil(
        &mut self,
        written: &str,
        value: VarId,
        receiver: Option<VarId>,
        span: Span,
    ) -> VarId {
        let check = InstrKind::NotNil {
            value,
            name: written.into(),
            receiver,
        };
        self.emit(check, span)
    }

    /// Код самого вызова, без аргументов. Если это вызов с `!`, ошибка из него станет `panic`.
    pub fn guarded<T>(&mut self, bang: bool, code: impl FnOnce(&mut Self) -> T) -> T {
        if !bang {
            return code(self);
        }
        let outer = self.f.region;
        self.f.region = Some(self.region(RegionKind::Bang));
        let inside = self.block();
        self.end(End::Jump(inside));
        self.f.current = inside;
        let result = code(self);
        self.f.region = outer;
        let after = self.block();
        self.end(End::Jump(after));
        self.f.current = after;
        result
    }

    /// Ошибка, если `name!` стоит после того, что не вызывают.
    pub fn bang_after_name(&mut self, name: &str) -> Option<String> {
        if name == SELF {
            return Some(
                Bang::Useless
                    .check(name)
                    .expect_err("`self` не бывает `nil`"),
            );
        }
        let value = match self.local(name)?.1 {
            LocalKind::Var { .. } => name.to_string(),
            LocalKind::Block { .. } => format!("{name}.call(...)"),
        };
        Some(format!(
            "`!` бывает только у вызова, пиши `{value} ?? panic(\"...\")`"
        ))
    }
}
