//! `puts`, `panic` and texts for them.

use std::collections::HashMap;
use std::rc::Rc;

use dzyga_ir::{InstrKind, Ty, VarId};
use dzyga_syntax::Span;

use super::parts::{add_value, in_memory};
use super::{Code, is_stored, llvm};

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
            InstrKind::Str(_) | InstrKind::Concat(_) => {}
            InstrKind::Text(value) => {
                let ty = self.ty(*value);
                if in_memory(ty) {
                    self.write_value(*value, ty, &format!("%v{target}"));
                } else if let Ty::Array(_) = ty {
                    self.array_text(target, *value);
                } else if is_stored(ty) {
                    let value = self.load(*value);
                    self.store(target, ty, &value);
                }
            }
            InstrKind::Puts(text) => {
                self.flush();
                if let Some(text) = text {
                    self.add_text(*text);
                }
                self.line("call void @dzyga_puts()");
            }
            InstrKind::Panic(text) => {
                self.flush();
                self.add_text(*text);
                let site = self.module.site(span);
                self.line(&format!("call void @dzyga_panic({site})"));
                return true;
            }
            _ => unreachable!("only texts get here"),
        }
        false
    }

    /// Texts go only to `puts` and `panic`, so we remember what they consist of. The block that
    /// makes a text can have a bigger number than the block that prints it.
    pub fn find_pieces(&mut self) {
        let instrs = self.function.blocks.iter().flat_map(|block| &block.instrs);
        let texts: HashMap<VarId, &InstrKind> = instrs
            .filter(|instr| self.ty(instr.target) == Ty::Text)
            .map(|instr| (instr.target, &instr.kind))
            .collect();
        for id in texts.keys() {
            let pieces = self.pieces_of(*id, &texts);
            self.pieces.insert(*id, pieces);
        }
    }

    fn pieces_of(&self, id: VarId, texts: &HashMap<VarId, &InstrKind>) -> Vec<Piece> {
        match texts[&id] {
            InstrKind::Str(text) => vec![Piece::Text(text.clone())],
            InstrKind::Text(value) if self.ty(*value) == Ty::Text => self.pieces_of(*value, texts),
            // `nil` is an empty text.
            InstrKind::Text(value) if self.ty(*value) == Ty::Nil => Vec::new(),
            // A value that never exists: the code does not get here.
            InstrKind::Text(value) if self.ty(*value) == Ty::Never => Vec::new(),
            InstrKind::Text(value) => vec![Piece::Value(id, self.ty(*value))],
            InstrKind::Concat(parts) => {
                let parts = parts.iter().flat_map(|part| self.pieces_of(*part, texts));
                parts.collect()
            }
            _ => unreachable!("`check` does not let it through"),
        }
    }

    /// Adds the text to the line the runtime is putting together.
    fn add_text(&mut self, id: VarId) {
        for piece in self.pieces[&id].clone() {
            match piece {
                Piece::Text(text) if text.is_empty() => {}
                Piece::Text(text) => {
                    let text = self.module.text(&text);
                    self.line(&format!("call void @dzyga_text({text})"));
                }
                Piece::Value(id, Ty::Array(_)) => self.add_array_text(id),
                Piece::Value(id, ty @ Ty::Optional(_)) => self.show_text(id, ty),
                Piece::Value(id, ty) => self.show_value(id, ty),
            }
        }
    }

    /// Adds the value from the place of this variable to the line.
    pub fn show_value(&mut self, id: VarId, ty: Ty) {
        if in_memory(ty) {
            let show = self.module.show(ty);
            return self.line(&format!("call void {show}(ptr %v{id})"));
        }
        let value = self.value(&format!("load {}, ptr %v{id}", llvm(ty)));
        // Only a symbol by itself has no colon.
        match ty {
            Ty::Symbol => self.line(&format!("call void @text_symbol(i64 {value})")),
            ty => self.line(&add_value(ty, &value)),
        }
    }
}
