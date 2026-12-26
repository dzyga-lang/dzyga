//! `puts`, `panic` and texts for them.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dzyga_ir::{End, Function, InstrKind, Program, Ty, VarId};
use dzyga_syntax::Span;

use super::parts::{add_value, in_memory};
use super::{Code, is_stored, llvm};
use crate::structs::texts;

/// A part of a text that is ready to print.
#[derive(Clone)]
pub enum Piece {
    Text(Rc<str>),
    /// The value is in the place of this variable.
    Value(VarId, Ty),
}

impl Code<'_, '_> {
    /// Texts and printing them. `true` if the program does not go past this.
    pub fn print(&mut self, target: VarId, kind: &InstrKind, span: Span) -> bool {
        match kind {
            // `find_pieces` has looked at them.
            InstrKind::Str(_) | InstrKind::Concat(_) if self.is_lazy(target) => {}
            InstrKind::Str(text) => {
                if !self.literals.contains_key(&target) {
                    let text = self.module.string(text);
                    self.store(target, Ty::Text, &text);
                }
            }
            InstrKind::Concat(_) => self.concat(target, span),
            InstrKind::Text(value) if !self.is_lazy(target) => self.string_of(target, *value, span),
            InstrKind::Text(value) => {
                let ty = self.ty(*value);
                if self.is_lazy(*value) {
                    // It is a part of this text.
                } else if self.module.traits(ty).is_shared {
                    self.array_text(target, *value, span);
                } else if in_memory(ty) {
                    self.write_value(*value, ty, &format!("%v{target}"));
                } else if is_stored(ty) {
                    let value = self.load(*value);
                    self.store(target, ty, &value);
                }
            }
            InstrKind::Puts(text) => {
                self.flush();
                if let Some(text) = text {
                    self.add_text(*text, span);
                }
                self.line("call void @dzyga_puts()");
            }
            InstrKind::Panic(text) => {
                self.flush();
                self.add_text(*text, span);
                let site = self.site_of(span);
                self.line(&format!("call void @dzyga_panic({site})"));
                return true;
            }
            _ => unreachable!("only texts get here"),
        }
        false
    }

    /// Whether the text is only printed, so that nobody needs it as a string.
    pub fn is_lazy(&self, id: VarId) -> bool {
        self.module.lazy[&self.id].contains(&id)
    }

    /// We remember what each text consists of: `puts` and `panic` print it by pieces. The block that
    /// makes a text can have a bigger number than the block that prints it.
    pub fn find_pieces(&mut self) {
        let instrs = self.function.blocks.iter().flat_map(|block| &block.instrs);
        let texts: HashMap<VarId, &InstrKind> = instrs
            .filter(|instr| self.ty(instr.target) == Ty::Text)
            .map(|instr| (instr.target, &instr.kind))
            .collect();
        for (id, kind) in &texts {
            if self.is_lazy(*id) || matches!(kind, InstrKind::Concat(_)) {
                let pieces = self.pieces_of(*id, &texts);
                self.pieces.insert(*id, pieces);
            }
        }
        let mut counts: HashMap<VarId, usize> = HashMap::new();
        for instr in self.function.blocks.iter().flat_map(|block| &block.instrs) {
            *counts.entry(instr.target).or_default() += 1;
        }
        for (id, kind) in texts {
            if let InstrKind::Str(text) = kind
                && !self.is_lazy(id)
                && counts[&id] == 1
            {
                let text = self.module.string(text);
                self.literals.insert(id, text);
            }
        }
    }

    fn pieces_of(&self, id: VarId, texts: &HashMap<VarId, &InstrKind>) -> Vec<Piece> {
        let part = |id: VarId| match self.is_lazy(id) {
            true => self.pieces_of(id, texts),
            false => vec![Piece::Value(id, Ty::Text)],
        };
        match texts[&id] {
            InstrKind::Str(text) => vec![Piece::Text(text.clone())],
            InstrKind::Text(value) if self.is_lazy(*value) => part(*value),
            // `nil` is an empty text.
            InstrKind::Text(value) if self.ty(*value) == Ty::Nil => Vec::new(),
            // A value that never exists: the code does not get here.
            InstrKind::Text(value) if self.ty(*value) == Ty::Never => Vec::new(),
            InstrKind::Text(value) => vec![Piece::Value(id, self.ty(*value))],
            InstrKind::Concat(parts) => parts.iter().flat_map(|id| part(*id)).collect(),
            _ => unreachable!("`check` does not let it through"),
        }
    }

    /// Adds the text to the line the runtime is putting together.
    pub fn add_text(&mut self, id: VarId, span: Span) {
        let own = || vec![Piece::Value(id, Ty::Text)];
        for piece in self.pieces.get(&id).cloned().unwrap_or_else(own) {
            match piece {
                Piece::Text(text) if text.is_empty() => {}
                Piece::Text(text) => {
                    let text = self.module.text(&text);
                    self.line(&format!("call void @dzyga_text({text})"));
                }
                Piece::Value(id, ty) if self.module.traits(ty).is_shared => {
                    self.add_array_text(id);
                }
                Piece::Value(id, Ty::Text) => {
                    let text = self.load(id);
                    self.line(&format!("call void @dzyga_text_string(ptr {text})"));
                }
                Piece::Value(id, ty) => self.show_text(&format!("%v{id}"), ty, span),
            }
        }
    }

    /// Adds the value from this place to the line.
    pub fn show_value(&mut self, pointer: &str, ty: Ty, span: Span) {
        if in_memory(ty) {
            return self.show_whole(ty, pointer, span);
        }
        let value = self.value(&format!("load {}, ptr {pointer}", llvm(ty)));
        // Only a symbol by itself has no colon, and a string by itself has no quotes.
        match ty {
            Ty::Array(_) | Ty::Class(_) => self.show_whole(ty, &value, span),
            Ty::Text => self.line(&format!("call void @dzyga_text_string(ptr {value})")),
            Ty::Symbol => self.line(&format!("call void @text_symbol(i64 {value})")),
            ty => self.line(&add_value(ty, &value)),
        }
    }
}

/// Texts that go only to `puts` and `panic`, right away or as parts of other texts. An own `to_s`
/// runs where the text is made, so its result is a string.
pub fn lazy(program: &Program, function: &Function) -> HashSet<VarId> {
    let instrs = || function.blocks.iter().flat_map(|block| &block.instrs);
    let mut lazy = HashSet::new();
    let mut other = HashSet::new();
    for instr in instrs() {
        let is_text = match &instr.kind {
            InstrKind::Str(_) | InstrKind::Concat(_) => true,
            InstrKind::Text(value) => texts(program, function.vars[*value].ty).is_empty(),
            _ => false,
        };
        if !is_text || function.vars[instr.target].name.is_some() || !lazy.insert(instr.target) {
            other.insert(instr.target);
        }
        let prints = matches!(
            instr.kind,
            InstrKind::Puts(_) | InstrKind::Panic(_) | InstrKind::Concat(_) | InstrKind::Text(_)
        );
        if !prints {
            other.extend(instr.kind.uses());
        }
    }
    for block in &function.blocks {
        if let End::Return(value) = block.end {
            other.insert(value);
        }
    }
    // The text of a text is the same string.
    let mut changed = true;
    while changed {
        changed = false;
        for instr in instrs() {
            if let InstrKind::Text(value) = instr.kind
                && other.contains(&instr.target)
                && lazy.contains(&value)
            {
                changed |= other.insert(value);
            }
        }
    }
    lazy.retain(|id| !other.contains(id));
    lazy
}
