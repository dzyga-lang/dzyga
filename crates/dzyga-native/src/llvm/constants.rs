//! Constants of the program.

use std::fmt::Write;

use dzyga_ir::{ConstId, InstrKind, Program, Ty, VarId};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_runtime::no_constant;
use dzyga_syntax::Span;

use super::parts::in_memory;
use super::{Code, Module, is_stored, llvm};
use crate::check::is_compiled;

impl Module<'_> {
    /// Places for constants of the program, and for some of them a mark that the value is there.
    pub fn globals(&mut self) {
        for (id, constant) in self.program.constants.iter().enumerate() {
            let global = "internal global";
            // `check` does not let `ARGS` through.
            if id == Program::ARGS {
                continue;
            }
            if is_stored(constant.ty)
                || in_memory(constant.ty) && is_compiled(&self.program.types, constant.ty)
            {
                self.use_type(constant.ty);
                let ty = llvm(constant.ty);
                self.declared.insert(id);
                writeln!(self.constants, "@c{id} = {global} {ty} zeroinitializer").unwrap();
            } else if constant.ty != Ty::Nil {
                continue;
            }
            if self.is_marked(id) {
                writeln!(self.constants, "@ready{id} = {global} i1 false").unwrap();
            }
        }
    }

    fn is_marked(&self, constant: ConstId) -> bool {
        self.early.iter().any(|(_, read)| *read == constant)
    }
}

impl Code<'_, '_> {
    /// Reads or writes a constant. `true` if the program does not go past this.
    pub fn constant(&mut self, target: VarId, kind: &InstrKind, span: Span) -> bool {
        match kind {
            // The value appears below, so there is nothing to read.
            InstrKind::Const(id) if self.ty(target) == Ty::Never => {
                self.flush();
                let site = self.module.site(span);
                let reason = self.no_constant(*id, span);
                self.line(&format!("call void @dzyga_panic_ready({site}, {reason})"));
                return true;
            }
            InstrKind::Const(id) => {
                if self.module.early.contains(&(self.id, *id)) {
                    let ready = self.value(&format!("load i1, ptr @ready{id}"));
                    let empty = self.value(&format!("xor i1 {ready}, true"));
                    let reason = self.no_constant(*id, span);
                    self.panic_if(&empty, "dzyga_panic_ready", &reason, span);
                }
                let ty = self.module.program.constants[*id].ty;
                self.read(target, ty, &format!("@c{id}"));
            }
            InstrKind::SetConst(id, from) => {
                let ty = self.module.program.constants[*id].ty;
                self.write_value(*from, ty, &format!("@c{id}"));
                if self.module.is_marked(*id) {
                    self.line(&format!("store i1 true, ptr @ready{id}"));
                }
                self.move_value(*from, target);
            }
            _ => unreachable!("only constants get here"),
        }
        false
    }

    /// Why reading this constant panics: two arguments of a call.
    fn no_constant(&mut self, id: ConstId, read: Span) -> String {
        let constant = &self.module.program.constants[id];
        let place = constant.other_place(self.module.sources, read);
        let reason = no_constant(&constant.name, place);
        self.module.text(&ErrorKind::NoValue.title(&reason))
    }
}
