//! Разбор на части: `a, b = t`, `a, *rest = items`, `|(a, b)|` и `for (a, b) in items`.

use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Expr, ExprKind, Slot, SlotKind};

use super::{Builder, Hint, LocalKind};
use crate::{InstrKind, VarId};

impl Builder<'_> {
    pub fn check_slots(&mut self, slots: &[Slot], what: &str) {
        for (name, span) in slots.iter().flat_map(Slot::names) {
            self.check_name(name, span, what);
        }
    }

    /// `a, (b, _), *rest = value`. Результат это само значение справа.
    pub fn unpack(&mut self, slots: &[Slot], value: &Expr, span: Span) -> VarId {
        for (name, span) in slots.iter().flat_map(Slot::names) {
            self.check_unpacked(name, span);
        }
        let written = match &value.kind {
            ExprKind::Tuple(parts) => parts.len(),
            _ => 0,
        };
        let hint = self.slots_hint(slots, written);
        let assigned = self.assigned.len();
        let names = slots.iter().flat_map(Slot::names);
        self.assigned
            .extend(names.map(|(name, _)| name.to_string()));
        let tuple = self.value_as(value, &hint);
        self.assigned.truncate(assigned);

        let places = Some(slot_texts(slots).into());
        for (name, read, place) in self.parts(slots, tuple, span, places) {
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

    /// Что известно о кортеже из типов переменных слева. `written` это сколько в нём частей, если
    /// он записан прямо здесь: без этого не видно, куда попадут места после `*rest`.
    fn slots_hint(&mut self, slots: &[Slot], written: usize) -> Hint {
        let mut hints = Vec::new();
        for (i, slot) in slots.iter().enumerate() {
            if let SlotKind::Rest(_) = slot.kind {
                let after = slots.len() - 1 - i;
                let Some(first) = written.checked_sub(after).filter(|first| *first >= i) else {
                    break;
                };
                hints.resize(first, Hint::None);
            } else {
                hints.push(self.slot_hint(slot));
            }
        }
        Hint::tuple(hints)
    }

    fn slot_hint(&mut self, slot: &Slot) -> Hint {
        match &slot.kind {
            SlotKind::Skip | SlotKind::Rest(_) => Hint::None,
            SlotKind::Name(name) => match self.local(name) {
                Some((_, LocalKind::Var { hint, .. })) => hint.clone(),
                _ => Hint::None,
            },
            SlotKind::Group(slots) => self.slots_hint(slots, 0),
        }
    }

    /// Проверяет кортеж вместе с вложенными и только потом даёт имена и чтения частей: до
    /// первой записи известно, что подходит всё. `places` это места, как они написаны, если это
    /// присваивание.
    fn parts<'s>(
        &mut self,
        slots: &'s [Slot],
        value: VarId,
        span: Span,
        places: Option<Rc<str>>,
    ) -> Vec<(&'s str, InstrKind, Span)> {
        let count = slots.len();
        let rest = slots
            .iter()
            .position(|slot| matches!(slot.kind, SlotKind::Rest(_)));
        let check = match rest {
            None => InstrKind::CheckTuple {
                value,
                count,
                places,
            },
            Some(_) => InstrKind::CheckParts {
                value,
                count: count - 1,
            },
        };
        self.emit(check, span);
        let mut parts = Vec::new();
        for (index, slot) in slots.iter().enumerate() {
            let from_end = rest.is_some_and(|rest| index > rest);
            let after = count - 1 - index;
            let read = InstrKind::Part {
                value,
                index: if from_end { after } else { index },
                from_end,
            };
            match &slot.kind {
                SlotKind::Skip | SlotKind::Rest(None) => {}
                SlotKind::Rest(Some(name)) => {
                    let read = InstrKind::Rest {
                        value,
                        before: index,
                        after,
                    };
                    parts.push((name.as_str(), read, slot.span));
                }
                SlotKind::Name(name) => parts.push((name.as_str(), read, slot.span)),
                SlotKind::Group(slots) => {
                    let inner = self.emit(read, slot.span);
                    parts.extend(self.parts(slots, inner, slot.span, None));
                }
            }
        }
        parts
    }

    /// Новые переменные для этого места: одна или по одной на часть кортежа.
    pub fn declare_parts(&mut self, slot: &Slot, value: VarId) {
        match &slot.kind {
            SlotKind::Skip => {}
            SlotKind::Rest(_) => unreachable!("`*` бывает только слева от `=`"),
            SlotKind::Name(name) => {
                self.declare(name, Hint::default(), InstrKind::Move(value), slot.span);
            }
            SlotKind::Group(slots) => {
                for (name, read, span) in self.parts(slots, value, slot.span, None) {
                    self.declare(name, Hint::default(), read, span);
                }
            }
        }
    }
}

pub fn is_group(slot: &Slot) -> bool {
    matches!(slot.kind, SlotKind::Group(_))
}

/// Как место записано в коде: `name`, `_`, `(a, _)` или `*rest`.
pub fn slot_text(slot: &Slot) -> String {
    match &slot.kind {
        SlotKind::Skip => "_".into(),
        SlotKind::Name(name) => name.clone(),
        SlotKind::Group(slots) => format!("({})", slot_texts(slots)),
        SlotKind::Rest(name) => format!("*{}", name.as_deref().unwrap_or("_")),
    }
}

pub fn slot_texts(slots: &[Slot]) -> String {
    let texts: Vec<String> = slots.iter().map(slot_text).collect();
    texts.join(", ")
}
