//! Разбор кортежа на части: `a, b = t`, `|(a, b)|` и `for (a, b) in items`.

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Expr, Slot, SlotKind};

use super::{Builder, Hint, LocalKind};
use crate::{InstrKind, VarId};

impl Builder<'_> {
    pub fn check_slots(&mut self, slots: &[Slot], what: &str) {
        for (name, span) in slots.iter().flat_map(Slot::names) {
            self.check_name(name, span, what);
        }
    }

    /// `a, (b, _) = value`. Результат это сам кортеж.
    pub fn unpack(&mut self, slots: &[Slot], value: &Expr, span: Span) -> VarId {
        for (name, span) in slots.iter().flat_map(Slot::names) {
            self.check_unpacked(name, span);
        }
        let hint = self.slots_hint(slots);
        let assigned = self.assigned.len();
        let names = slots.iter().flat_map(Slot::names);
        self.assigned
            .extend(names.map(|(name, _)| name.to_string()));
        let tuple = self.value_as(value, &hint);
        self.assigned.truncate(assigned);

        for (name, read, place) in self.parts(slots, tuple, span) {
            let known = match self.local(name) {
                Some((level, LocalKind::Var { id, cell, .. })) => Some((level, *id, *cell)),
                _ => None,
            };
            if let Some((level, var, cell)) = known {
                let value = self.emit(read, place);
                self.write(level, var, cell, value, place);
            } else {
                self.declare(name, Hint::default(), read, place);
            }
        }
        tuple
    }

    /// Можно ли записать в это имя. Своё поле слева уже не пропустил парсер.
    fn check_unpacked(&mut self, name: &str, span: Span) {
        if self.is_param(name) && self.class_field(name).is_some() {
            let advice = if self.object {
                format!("Поле пиши через `self.{name}`")
            } else {
                "Заведи переменную с другим именем".into()
            };
            let message = format!("`{name}` здесь параметр, менять его нельзя. {advice}");
            self.cx.error(span, message);
        } else if let Some((_, LocalKind::Block { .. })) = self.local(name) {
            self.cx
                .error(span, format!("блок `{name}` заменить нельзя"));
        } else {
            self.check_name(name, span, "переменную");
        }
    }

    /// Что известно о кортеже из типов переменных слева.
    fn slots_hint(&mut self, slots: &[Slot]) -> Hint {
        let hints = slots.iter().map(|slot| match &slot.kind {
            SlotKind::Skip => Hint::None,
            SlotKind::Name(name) => match self.local(name) {
                Some((_, LocalKind::Var { hint, .. })) => hint.clone(),
                _ => Hint::None,
            },
            SlotKind::Group(slots) => self.slots_hint(slots),
        });
        Hint::tuple(hints.collect())
    }

    /// Проверяет кортеж вместе с вложенными и только потом даёт имена и чтения частей: до
    /// первой записи известно, что подходит всё.
    fn parts<'s>(
        &mut self,
        slots: &'s [Slot],
        value: VarId,
        span: Span,
    ) -> Vec<(&'s str, InstrKind, Span)> {
        let count = slots.len();
        self.emit(InstrKind::CheckTuple { value, count }, span);
        let mut parts = Vec::new();
        for (index, slot) in slots.iter().enumerate() {
            let read = InstrKind::Part { value, index };
            match &slot.kind {
                SlotKind::Skip => {}
                SlotKind::Name(name) => parts.push((name.as_str(), read, slot.span)),
                SlotKind::Group(slots) => {
                    let inner = self.emit(read, slot.span);
                    parts.extend(self.parts(slots, inner, slot.span));
                }
            }
        }
        parts
    }

    /// Новые переменные для этого места: одна или по одной на часть кортежа.
    pub fn declare_parts(&mut self, slot: &Slot, value: VarId) {
        match &slot.kind {
            SlotKind::Skip => {}
            SlotKind::Name(name) => {
                self.declare(name, Hint::default(), InstrKind::Move(value), slot.span);
            }
            SlotKind::Group(slots) => {
                for (name, read, span) in self.parts(slots, value, slot.span) {
                    self.declare(name, Hint::default(), read, span);
                }
            }
        }
    }
}

pub fn is_group(slot: &Slot) -> bool {
    matches!(slot.kind, SlotKind::Group(_))
}

/// Как место записано в коде: `name`, `_` или `(a, _)`.
pub fn slot_text(slot: &Slot) -> String {
    match &slot.kind {
        SlotKind::Skip => "_".into(),
        SlotKind::Name(name) => name.clone(),
        SlotKind::Group(slots) => format!("({})", slot_texts(slots)),
    }
}

pub fn slot_texts(slots: &[Slot]) -> String {
    let texts: Vec<String> = slots.iter().map(slot_text).collect();
    texts.join(", ")
}
