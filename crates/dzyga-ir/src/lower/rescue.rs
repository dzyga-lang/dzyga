//! Ошибки: `begin`, `rescue`, `finally` и `try`. `begin` с `rescue` это область IR: ошибка из неё
//! переходит в её обработчик, а он обычными ветками выбирает `rescue`.

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Begin, BlockArg, Body, ClassKind, Expr, ExprKind, TypePath};

use super::scopes::Named;
use super::{Builder, Hint, path, split_bang};
use crate::{BlockId, ClassId, End, InstrKind, Region, RegionId, RegionKind, VarId};

/// Что ловит `rescue`.
enum Caught {
    Any,
    Only(ClassId),
}

impl Builder<'_> {
    /// `result` это переменная для значения, если оно нужно.
    pub fn begin(&mut self, begin: &Begin, result: Option<VarId>, hint: &Hint, span: Span) {
        match &begin.finally {
            None => self.rescues(begin, result, hint, span),
            Some(body) => self.finally(body, |b| b.rescues(begin, result, hint, span)),
        }
    }

    /// Тело `begin` и его `rescue`, без `finally`.
    fn rescues(&mut self, begin: &Begin, result: Option<VarId>, hint: &Hint, span: Span) {
        if begin.rescues.is_empty() {
            return self.branch_body(&begin.body, result, hint, span);
        }
        let after = self.block();
        let error = self.rescued(after, |b| {
            b.branch_body(&begin.body, result, hint, span);
        });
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
        self.f.current = after;
    }

    /// `code`, а после него `body`, как бы `code` ни закончился. В IR тело `finally` одно:
    /// куда идти после него, помнит вызов.
    fn finally(&mut self, body: &Body, code: impl FnOnce(&mut Self)) {
        let after = self.block();
        let outer = self.f.region;
        let finally_region = self.region(RegionKind::FinallyBody);
        self.f.region = Some(finally_region);
        let finally_body = self.block();
        self.f.region = outer;

        self.f.region = Some(self.region(RegionKind::Finally { body: finally_body }));
        let inside = self.block();
        self.end(End::Jump(inside));
        self.f.current = inside;
        code(self);
        self.end(End::JumpOut(after));

        self.f.region = Some(finally_region);
        self.f.current = finally_body;
        self.body(body);
        self.end(End::Resume);
        self.f.region = outer;
        self.f.current = after;
    }

    /// Новая область внутри текущей.
    pub fn region(&mut self, kind: RegionKind) -> RegionId {
        self.f.regions.push(Region {
            outer: self.f.region,
            kind,
            walks: self.f.walks,
        });
        self.f.regions.len() - 1
    }

    /// `break` и `next` цикла: переход в его блок `to`.
    pub fn jump(&self, to: BlockId) -> End {
        if self.leaves_finally(self.f.blocks[to].region) {
            End::JumpOut(to)
        } else {
            End::Jump(to)
        }
    }

    /// `return` и `next` из самой функции, блока или лямбды.
    pub fn leave(&self, value: VarId) -> End {
        if self.leaves_finally(None) {
            End::ReturnOut(value)
        } else {
            End::Return(value)
        }
    }

    /// Есть ли `finally` между этим местом и областью `to` вокруг него.
    fn leaves_finally(&self, to: Option<RegionId>) -> bool {
        let outer = |id: &RegionId| self.f.regions[*id].outer;
        std::iter::successors(self.f.region, outer)
            .take_while(|id| Some(*id) != to)
            .any(|id| match self.f.regions[id].kind {
                RegionKind::Finally { .. } | RegionKind::FinallyBody => true,
                RegionKind::Rescue { .. } | RegionKind::Bang => false,
            })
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
        self.f.region = Some(self.region(RegionKind::Rescue { error, handler }));
        let inside = self.block();
        self.end(End::Jump(inside));
        self.f.current = inside;
        self.f.rescues += 1;
        code(self);
        self.f.rescues -= 1;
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

    /// Здесь стоит `try` или `raise`. Если рядом нет `rescue`, ошибка выйдет из этого кода.
    pub fn may_raise(&mut self) {
        self.f.raises |= self.f.rescues == 0;
    }

    /// Проверяет `try` перед вызовом с блоком: если из блока выходит ошибка, она прервёт и вызов.
    pub fn check_outer_try(&mut self, call: &Expr) {
        let (receiver, name, block) = match &call.kind {
            ExprKind::Call {
                receiver,
                safe,
                name,
                block: Some(BlockArg::Code(block)),
                ..
            } => {
                let dot = if *safe { "?." } else { "." };
                (receiver.as_ref().map(|r| (path(r), dot)), &**name, block)
            }
            ExprKind::Super {
                block: Some(BlockArg::Code(block)),
                ..
            } => (None, "super", block),
            _ => return,
        };
        let raises = self.f.raising_block.take() == Some(block.span);
        // Из вызова с `!` ошибка не выйдет.
        if !raises || self.f.tries > 0 || split_bang(name).1 {
            return;
        }
        let written = match receiver {
            None => format!(": `try {name}`"),
            Some((receiver, dot)) if !receiver.starts_with("...") => {
                format!(": `try {receiver}{dot}{name}`")
            }
            Some(_) => String::new(),
        };
        let message =
            format!("ошибка из блока прервёт и `{name}`, перед вызовом нужен `try`{written}");
        self.cx.error(call.span, message);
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
