//! Unpacking into parts: `a, b = t`, `a, *rest = items`, `|(a, b)|` and `for (a, b) in items`.

use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Expr, ExprKind, Slot, SlotKind};

use super::{Builder, LocalKind};
use crate::{InstrKind, Ty, VarId};

impl Builder<'_> {
    pub fn check_slots(&mut self, slots: &[Slot], what: &str) {
        for (name, span) in slots.iter().flat_map(Slot::names) {
            self.check_name(name, span, what);
        }
    }

    /// `a, (b, _), *rest = value`. The result is the value on the right itself.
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
        let tuple = self.value_as(value, hint);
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
                self.declare(name, Ty::Unknown, read, place);
            }
        }
        tuple
    }

    /// Whether this name can be written to. The parser has already rejected an own field on the
    /// left.
    fn check_unpacked(&mut self, name: &str, span: Span) {
        if self.is_param(name) && self.class_field(name).is_some() {
            let advice = if self.object {
                format!("Write the field as `self.{name}`")
            } else {
                "Create a variable with another name".into()
            };
            let message = format!("`{name}` is a parameter here, it cannot be changed. {advice}");
            self.cx.error(span, message);
        } else if let Some((_, LocalKind::Block { .. })) = self.local(name) {
            self.cx
                .error(span, format!("block `{name}` cannot be replaced"));
        } else if let Some((_, LocalKind::Call { of_test, .. })) = self.local(name) {
            let message = super::only_calls(name, *of_test);
            self.cx.error(span, message);
        } else if let Some((_, LocalKind::Method)) = self.local(name) {
            self.cx.error(span, super::not_replaced(name));
        } else {
            self.check_name(name, span, "the variable");
        }
    }

    /// What is known about the tuple from the types of the variables on the left. `written` is how
    /// many parts it has if it is written right here: without that it is unknown which parts the
    /// places after `*rest` take.
    fn slots_hint(&mut self, slots: &[Slot], written: usize) -> Ty {
        let mut hints = Vec::new();
        for (i, slot) in slots.iter().enumerate() {
            if let SlotKind::Rest(_) = slot.kind {
                let after = slots.len() - 1 - i;
                let Some(first) = written.checked_sub(after).filter(|first| *first >= i) else {
                    break;
                };
                hints.resize(first, Ty::Unknown);
            } else {
                hints.push(self.slot_hint(slot));
            }
        }
        self.cx.types.tuple(hints)
    }

    fn slot_hint(&mut self, slot: &Slot) -> Ty {
        match &slot.kind {
            SlotKind::Skip | SlotKind::Rest(_) => Ty::Unknown,
            SlotKind::Name(name) => self.var_place(name, slot.span),
            SlotKind::Group(slots) => self.slots_hint(slots, 0),
        }
    }

    /// Checks the tuple together with the nested ones and only then gives names and reads the
    /// parts: before the first write it is known that everything matches. `places` are the places
    /// as written, if this is an assignment.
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

    /// New variables for this place: one, or one for each part of the tuple.
    pub fn declare_parts(&mut self, slot: &Slot, value: VarId) {
        match &slot.kind {
            SlotKind::Skip => {}
            SlotKind::Rest(_) => unreachable!("`*` is only allowed to the left of `=`"),
            SlotKind::Name(name) => {
                self.declare(name, Ty::Unknown, InstrKind::Move(value), slot.span);
            }
            SlotKind::Group(slots) => {
                for (name, read, span) in self.parts(slots, value, slot.span, None) {
                    self.declare(name, Ty::Unknown, read, span);
                }
            }
        }
    }
}

pub fn is_group(slot: &Slot) -> bool {
    matches!(slot.kind, SlotKind::Group(_))
}

/// How the place is written in the code: `name`, `_`, `(a, _)` or `*rest`.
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
