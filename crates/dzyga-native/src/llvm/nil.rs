//! `T?` lies in memory as `{ T, i1 }`: the value and whether it is there. The value goes first, so
//! a pointer to `T?` is also a pointer to `T`, and after a check the code works with it as usual.

use std::collections::BTreeSet;
use std::fmt::Write;

use dzyga_ir::{BinaryOp, Ty, TypeId, VarId};
use dzyga_runtime::got_nil;
use dzyga_syntax::Span;

use super::structs::{Given, add_value, same_values};
use super::{Code, Module, llvm};
use crate::check::is_compiled;

/// Whether a value of this type is always worked with through a pointer.
pub fn in_memory(ty: Ty) -> bool {
    matches!(ty, Ty::Struct(_) | Ty::Optional(_))
}

impl Module<'_> {
    /// `T` of `T?`, another type as is.
    pub fn bare(&self, ty: Ty) -> Ty {
        match ty {
            Ty::Optional(id) => self.program.types.item(id),
            ty => ty,
        }
    }

    /// Remembers that the code has this type.
    pub fn use_type(&mut self, ty: Ty) {
        let ty = match ty {
            Ty::Array(id) => self.program.types.item(id),
            ty => ty,
        };
        if let Ty::Optional(id) = ty
            && is_compiled(&self.program.types, ty)
        {
            self.optionals.insert(id);
        }
    }

    /// Descriptions of all `T?`.
    pub fn optional_layouts(&mut self) -> String {
        let program = self.program;
        for (_, class) in program
            .classes
            .numbered()
            .filter(|(_, class)| class.is_struct())
        {
            class
                .fields
                .iter()
                .for_each(|field| self.use_type(field.ty));
        }
        for constant in &program.constants {
            self.use_type(constant.ty);
        }
        let optionals: &BTreeSet<TypeId> = &self.optionals;
        let mut text = String::new();
        for id in optionals {
            let value = llvm(program.types.item(*id));
            writeln!(text, "%o{id} = type {{ {value}, i1 }}").unwrap();
        }
        text
    }

    /// The function that adds `T?` in a struct or in an array to the line being printed.
    pub fn show_optional(&mut self, id: TypeId) -> String {
        let name = format!("@showopt{id}");
        if !self.shown_optionals.insert(id) {
            return name;
        }
        let show = match self.program.types.item(id) {
            Ty::Struct(id) => format!("call void {}(ptr %x)", self.show(id)),
            ty => format!("%v = load {}, ptr %x\n  {}", llvm(ty), add_value(ty, "%v")),
        };
        let nil = self.text("nil");
        writeln!(
            self.helpers,
            "define internal void {name}(ptr %x) nounwind {{\n  \
             %p = getelementptr inbounds %o{id}, ptr %x, i32 0, i32 1\n  \
             %there = load i1, ptr %p\n  br i1 %there, label %some, label %none\n\
             some:\n  {show}\n  ret void\n\
             none:\n  call void @dzyga_text({nil})\n  ret void\n}}"
        )
        .unwrap();
        name
    }
}

impl Module<'_> {
    /// The function that compares two `T?` in structs. An own `==` does not see `nil`.
    pub fn equal_optionals(&mut self, id: TypeId) -> String {
        let name = format!("@equalopt{id}");
        if !self.compared_optionals.insert(id) {
            return name;
        }
        let compare = match self.program.types.item(id) {
            Ty::Struct(id) => {
                let equal = self.equal(id);
                format!("%same = call i1 {equal}(ptr %a, ptr %b, ptr %site, i32 %calls)")
            }
            ty => {
                let (compare, ty) = (same_values(ty), llvm(ty));
                format!(
                    "%av = load {ty}, ptr %a\n  %bv = load {ty}, ptr %b\n  \
                     %same = {compare} {ty} %av, %bv"
                )
            }
        };
        writeln!(
            self.helpers,
            "define internal i1 {name}(ptr %a, ptr %b, ptr %site, i32 %calls) nounwind {{\n  \
             %ap = getelementptr inbounds %o{id}, ptr %a, i32 0, i32 1\n  \
             %bp = getelementptr inbounds %o{id}, ptr %b, i32 0, i32 1\n  \
             %at = load i1, ptr %ap\n  %bt = load i1, ptr %bp\n  \
             %both = and i1 %at, %bt\n  br i1 %both, label %values, label %empty\n\
             values:\n  {compare}\n  ret i1 %same\n\
             empty:\n  %alike = icmp eq i1 %at, %bt\n  ret i1 %alike\n}}"
        )
        .unwrap();
        name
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
        let room = self.room(ty);
        if let Some(Given { ty: own, code }) = &value {
            if in_memory(*own) {
                self.copy_memory(*own, code, &room);
            } else {
                self.line(&format!("store {} {code}, ptr {room}", llvm(*own)));
            }
        }
        self.set_there(ty, &room, value.is_some());
        Given { ty, code: room }
    }

    /// Says whether there is a value in the `T?` at this pointer.
    fn set_there(&mut self, ty: Ty, pointer: &str, there: bool) {
        let ty = llvm(ty);
        let place = self.value(&format!(
            "getelementptr inbounds {ty}, ptr {pointer}, i32 0, i32 1"
        ));
        self.line(&format!("store i1 {there}, ptr {place}"));
    }

    /// Marks that the variable, whose value has just been written, is not `nil`.
    pub fn is_written(&mut self, id: VarId) {
        if let ty @ Ty::Optional(_) = self.stored[id] {
            self.set_there(ty, &format!("%v{id}"), true);
        }
    }

    /// The variable gets `nil`. The old value stays in memory: a method that is being called can
    /// still work with it.
    pub fn set_nil(&mut self, target: VarId) {
        if let ty @ Ty::Optional(_) = self.stored[target] {
            self.known.remove(&target);
            self.set_there(ty, &format!("%v{target}"), false);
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
    pub fn not_nil(&mut self, target: VarId, value: VarId, name: &str, span: Span) {
        if let Ty::Optional(_) = self.stored[value] {
            let there = self.is_there(value);
            let empty = self.value(&format!("xor i1 {there}, true"));
            let reason = self.module.text(&got_nil(name));
            self.panic_if(&empty, "dzyga_panic_ready", &reason, span);
        }
        self.move_value(value, target);
    }

    /// Writes the value of a variable to the `T?` at this pointer.
    pub fn write_optional(&mut self, value: VarId, ty: Ty, pointer: &str) {
        match self.stored[value] {
            Ty::Nil => self.set_there(ty, pointer, false),
            stored if stored == ty => {
                let from = self.pointer(value);
                self.copy_memory(ty, &from, pointer);
            }
            _ => {
                self.write_value(value, self.module.bare(ty), pointer);
                self.set_there(ty, pointer, true);
            }
        }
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
        } else if let [Ty::Struct(id), Ty::Struct(_)] = types {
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
            let same = self.equal_structs(id, sides, span);
            self.line(&format!("store i1 {same}, ptr {result}"));
            self.line(&format!("br label %l{end}"));
            writeln!(self.text, "l{end}:").unwrap();
            self.value(&format!("load i1, ptr {result}"))
        } else {
            // Without a value the memory has anything, and `select` does not look at it.
            let values = self.binary(BinaryOp::Eq, sides[0], sides[1], span);
            let values = self.value(&format!("select i1 {a}, i1 {values}, i1 true"));
            let alike = self.value(&format!("icmp eq i1 {a}, {b}"));
            self.value(&format!("select i1 {alike}, i1 {values}, i1 false"))
        };
        if op == BinaryOp::NotEq {
            same = self.value(&format!("xor i1 {same}, true"));
        }
        self.store(target, Ty::Bool, &same);
    }

    /// Adds `T?` right in a text to the line being printed: `nil` is an empty text there.
    pub fn show_text(&mut self, id: VarId, ty: Ty) {
        let place = self.value(&format!(
            "getelementptr inbounds {}, ptr %v{id}, i32 0, i32 1",
            llvm(ty)
        ));
        let there = self.value(&format!("load i1, ptr {place}"));
        let (some, end) = (self.name(), self.name());
        self.line(&format!("br i1 {there}, label %l{some}, label %l{end}"));
        writeln!(self.text, "l{some}:").unwrap();
        self.show_value(id, self.module.bare(ty));
        self.line(&format!("br label %l{end}"));
        writeln!(self.text, "l{end}:").unwrap();
    }
}
