//! `T?` lies in memory as `{ T, i1 }`: the value and whether it is there. The value goes first, so
//! a pointer to `T?` is also a pointer to `T`, and after a check the code works with it as usual.

use std::fmt::Write;

use dzyga_ir::{BinaryOp, Ty, VarId};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_runtime::got_nil;
use dzyga_syntax::Span;

use super::parts::in_memory;
use super::structs::Given;
use super::{Code, Module, llvm};

impl Module<'_> {
    /// `T` of `T?`, another type as is.
    pub fn bare(&self, ty: Ty) -> Ty {
        match ty {
            Ty::Optional(id) => self.program.types.item(id),
            ty => ty,
        }
    }
}

impl Code<'_, '_> {
    /// A result of a function as `ty`: a default value of a parameter `T?` can be `T` or `nil`.
    pub fn ready_optional(&mut self, value: Option<Given>, ty: Ty) -> Given {
        if let Some(value) = &value
            && value.ty == ty
        {
            return value.clone();
        }
        if !in_memory(ty) {
            return value.expect("only `T?` can be without a value");
        }
        let room = self.room(ty);
        match &value {
            Some(Given { ty: own, code, .. }) if in_memory(*own) => {
                self.convert(*own, code, ty, &room);
            }
            Some(Given { ty: own, code, .. }) => self.put(*own, code, ty, &room),
            None => self.clear(ty, &room),
        }
        Given::new(ty, room)
    }

    /// Says whether there is a value in the `T?` at this pointer.
    pub fn set_there(&mut self, ty: Ty, pointer: &str, there: &str) {
        let ty = llvm(ty);
        let place = self.value(&format!(
            "getelementptr inbounds {ty}, ptr {pointer}, i32 0, i32 1"
        ));
        self.line(&format!("store i1 {there}, ptr {place}"));
    }

    /// Writes `nil` to the `T?` at this pointer.
    pub fn clear(&mut self, ty: Ty, pointer: &str) {
        self.set_there(ty, pointer, "false");
        if matches!(self.module.bare(ty), Ty::Text | Ty::Array(_) | Ty::Class(_)) {
            // Nobody can work with it any more, and the GC can free it.
            self.line(&format!("store ptr null, ptr {pointer}"));
        }
    }

    /// Marks that the variable, whose value has just been written, is not `nil`.
    pub fn is_written(&mut self, id: VarId) {
        if let ty @ Ty::Optional(_) = self.stored[id] {
            self.set_there(ty, &format!("%v{id}"), "true");
        }
    }

    /// The variable gets `nil`. The old value stays in memory: a method that is being called can
    /// still work with it.
    pub fn set_nil(&mut self, target: VarId) {
        if let ty @ Ty::Optional(_) = self.stored[target] {
            self.known.remove(&target);
            self.clear(ty, &format!("%v{target}"));
        }
    }

    /// Whether the variable is not `nil`.
    pub fn is_there(&mut self, id: VarId) -> String {
        match self.stored[id] {
            Ty::Nil => "false".into(),
            ty @ Ty::Optional(_) => {
                let (ty, pointer) = (llvm(ty), self.pointer(id));
                let place = self.value(&format!(
                    "getelementptr inbounds {ty}, ptr {pointer}, i32 0, i32 1"
                ));
                self.value(&format!("load i1, ptr {place}"))
            }
            _ => "true".into(),
        }
    }

    /// The variable as a condition: everything except `nil` and `false` is true.
    pub fn condition(&mut self, id: VarId) -> String {
        match (self.module.bare(self.ty(id)), self.stored[id]) {
            (Ty::Bool, Ty::Optional(_)) => {
                let (there, value) = (self.is_there(id), self.load(id));
                self.value(&format!("select i1 {there}, i1 {value}, i1 false"))
            }
            (Ty::Bool, _) => self.load(id),
            _ => self.is_there(id),
        }
    }

    /// `value == nil` from `??` and `?.`.
    pub fn check_nil(&mut self, target: VarId, value: VarId) {
        let there = self.is_there(value);
        let empty = self.value(&format!("xor i1 {there}, true"));
        self.store(target, Ty::Bool, &empty);
    }

    /// A call with `!`.
    pub fn not_nil(
        &mut self,
        target: VarId,
        value: VarId,
        (name, is_method): (&str, bool),
        span: Span,
    ) {
        if let Ty::Optional(_) = self.stored[value] {
            let there = self.is_there(value);
            let empty = self.value(&format!("xor i1 {there}, true"));
            let kind = ErrorKind::of_nil(name.strip_suffix('!').unwrap_or(name), is_method);
            let reason = self.module.text(&kind.title(&got_nil(name)));
            self.panic_if(&empty, "dzyga_panic_ready", &reason, span);
        }
        self.move_value(value, target);
    }

    /// Whether `nil` can take part in this comparison.
    pub fn compares_nil(&self, op: BinaryOp, sides: [VarId; 2]) -> bool {
        let can_be_nil = |id: &VarId| matches!(self.ty(*id), Ty::Nil | Ty::Optional(_));
        matches!(op, BinaryOp::Eq | BinaryOp::NotEq) && sides.iter().any(can_be_nil)
    }

    /// `==` and `!=` where one of the sides can be `nil`. An own `==` does not see `nil`.
    pub fn equal_optional(&mut self, target: VarId, op: BinaryOp, sides: [VarId; 2], span: Span) {
        let types = sides.map(|side| self.module.bare(self.ty(side)));
        let there = sides.map(|side| self.is_there(side));
        let [a, b] = &there;
        let mut same = if types == [Ty::Nil, Ty::Nil] {
            "true".into()
        } else if types.contains(&Ty::Nil) {
            let value = if types[0] == Ty::Nil { b } else { a };
            self.value(&format!("xor i1 {value}, true"))
        } else if types
            .into_iter()
            .all(|ty| in_memory(ty) || matches!(ty, Ty::Array(_) | Ty::Class(_)))
        {
            self.flush();
            let result = format!("%n{}", self.name());
            writeln!(self.rooms, "  {result} = alloca i1").unwrap();
            self.frame = self.frame.saturating_add(8);
            let alike = self.value(&format!("icmp eq i1 {a}, {b}"));
            self.line(&format!("store i1 {alike}, ptr {result}"));
            let both = self.value(&format!("and i1 {a}, {b}"));
            let (compare, end) = (self.name(), self.name());
            self.line(&format!("br i1 {both}, label %l{compare}, label %l{end}"));
            writeln!(self.text, "l{compare}:").unwrap();
            let same = self.equal_in_memory(types, sides, span);
            self.line(&format!("store i1 {same}, ptr {result}"));
            self.line(&format!("br label %l{end}"));
            writeln!(self.text, "l{end}:").unwrap();
            self.value(&format!("load i1, ptr {result}"))
        } else {
            // Without a value the memory has anything, and `select` does not look at it.
            let values = if self.compares_parts(sides) {
                self.equal_values(sides, span)
            } else {
                self.binary(BinaryOp::Eq, sides[0], sides[1], span)
            };
            let values = self.value(&format!("select i1 {a}, i1 {values}, i1 true"));
            let alike = self.value(&format!("icmp eq i1 {a}, {b}"));
            self.value(&format!("select i1 {alike}, i1 {values}, i1 false"))
        };
        if op == BinaryOp::NotEq {
            same = self.value(&format!("xor i1 {same}, true"));
        }
        self.store(target, Ty::Bool, &same);
    }

    /// Adds a value right in a text to the line being printed: `nil` is an empty text there.
    pub fn show_text(&mut self, pointer: &str, ty: Ty, span: Span) {
        let Ty::Optional(_) = ty else {
            return self.show_value(pointer, ty, span);
        };
        let place = self.value(&format!(
            "getelementptr inbounds {}, ptr {pointer}, i32 0, i32 1",
            llvm(ty)
        ));
        let there = self.value(&format!("load i1, ptr {place}"));
        let (some, end) = (self.name(), self.name());
        self.line(&format!("br i1 {there}, label %l{some}, label %l{end}"));
        writeln!(self.text, "l{some}:").unwrap();
        self.show_value(pointer, self.module.bare(ty), span);
        self.line(&format!("br label %l{end}"));
        writeln!(self.text, "l{end}:").unwrap();
    }
}
