//! Ошибки: `begin`, `rescue` и `try`. `begin` с `rescue` это область IR: ошибка из неё
//! переходит в её обработчик, а он обычными ветками выбирает `rescue`.

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Begin, ClassKind, Expr, TypePath};

use super::scopes::Named;
use super::{Builder, Hint};
use crate::{BlockId, ClassId, End, InstrKind, Region, RegionKind, VarId};

/// Что ловит `rescue`.
enum Caught {
    Any,
    Only(ClassId),
}

impl Builder<'_> {
    /// `result` это переменная для значения, если оно нужно.
    pub fn begin(&mut self, begin: &Begin, result: Option<VarId>, hint: &Hint, span: Span) {
        let after = self.block();
        if begin.rescues.is_empty() {
            self.branch_body(&begin.body, result, hint, span);
        } else {
            let body = |b: &mut Self| b.branch_body(&begin.body, result, hint, span);
            let error = self.rescued(after, body);
            for part in &begin.rescues {
                let next = self.block();
                if let Some(Caught::Only(class)) = self.caught(&part.path) {
                    let value = error;
                    let same = self.emit(InstrKind::IsError { value, class }, part.span);
                    self.check(same, next);
                }
                self.scoped(|b| {
                    if let Some((name, span)) = &part.name {
                        b.check_name(name, *span, "переменную");
                        b.declare(name, Hint::default(), InstrKind::Move(error), *span);
                    }
                    b.branch_body(&part.body, result, hint, part.span);
                });
                self.end(End::Jump(after));
                self.f.current = next;
            }
            // Ни один не подошёл: та же ошибка летит дальше.
            self.end(End::Raise(error));
        }
        if let Some(body) = &begin.finally {
            self.body(body);
            self.cx.unsupported(span, "`finally`");
        }
        self.end(End::Jump(after));
        self.f.current = after;
    }

    /// `value rescue fallback`
    pub fn rescue_in_line(
        &mut self,
        value: &Expr,
        fallback: &Expr,
        hint: &Hint,
        span: Span,
    ) -> VarId {
        let result = self.var(None);
        let after = self.block();
        self.rescued(after, |b| {
            let value = b.tried(|b| b.value_as(value, hint));
            b.emit_to(result, InstrKind::Move(value), span);
        });
        let value = self.value_as(fallback, hint);
        self.emit_to(result, InstrKind::Move(value), span);
        self.end(End::Jump(after));
        self.f.current = after;
        result
    }

    /// Код, ошибки которого ловим. Без ошибки он переходит в `after`. Дальше собираем
    /// обработчик, результат это переменная с пойманной ошибкой.
    fn rescued(&mut self, after: BlockId, code: impl FnOnce(&mut Self)) -> VarId {
        let error = self.var(None);
        let handler = self.block();
        let outer = self.f.region;
        self.f.regions.push(Region {
            outer,
            kind: RegionKind::Rescue { error },
            handler,
            walks: self.f.walks,
        });
        self.f.region = Some(self.f.regions.len() - 1);
        let inside = self.block();
        self.end(End::Jump(inside));
        self.f.current = inside;
        code(self);
        self.end(End::Jump(after));
        self.f.region = outer;
        self.f.current = handler;
        error
    }

    /// Код справа от `try`. Сам он ничего не делает: ошибка летит одинаково с ним и без него.
    pub fn tried<T>(&mut self, code: impl FnOnce(&mut Self) -> T) -> T {
        self.f.tries += 1;
        let result = code(self);
        self.f.tries -= 1;
        result
    }

    /// Имя после `rescue`. О неверном говорит сам.
    fn caught(&mut self, path: &TypePath) -> Option<Caught> {
        if path.path == ["Error"] {
            return Some(Caught::Any);
        }
        let Some(Named::Class(id)) = self.named_type(path, "ошибки") else {
            return None;
        };
        let what = match self.cx.classes[id].kind {
            ClassKind::Error => return Some(Caught::Only(id)),
            ClassKind::Class => "класс",
            ClassKind::Struct => "структура",
        };
        let name = path.path.join("::");
        let message = format!("`{name}` это {what}, а здесь нужно имя ошибки");
        self.cx.error(path.span, message);
        None
    }
}
