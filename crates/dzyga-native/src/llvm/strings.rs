//! Strings: one address in the program, everything else is in
//! `dzyga-runtime/src/native/strings.rs`.

use std::fmt::Write;

use dzyga_ir::{BinaryOp, FuncId, InstrKind, Ty, VarId};
use dzyga_runtime::MAX_CALLS;
use dzyga_syntax::Span;

use super::structs::Passing;
use super::{Code, EQUAL_FRAME, Module, llvm};
use crate::structs::{class, equalities, shown};

impl Module<'_> {
    /// A string that lies in the file of the program.
    pub fn string(&mut self, text: &str) -> String {
        let next = self.strings.len();
        let id = *self.strings.entry(text.into()).or_insert(next);
        if id == next {
            let (len, bytes) = (text.len(), super::escaped(text));
            writeln!(
                self.constants,
                "@s{id} = private unnamed_addr constant {{ i64, i64, [{len} x i8] }} \
                 {{ i64 0, i64 {len}, [{len} x i8] c\"{bytes}\" }}"
            )
            .unwrap();
        }
        format!("@s{id}")
    }

    /// Whether the text of such a value needs an own `to_s`.
    pub fn calls_to_s(&mut self, ty: Ty) -> bool {
        self.traits(ty).calls_to_s
    }

    /// Parameters of a function that shows such a value and the same as arguments: an own `to_s` is
    /// a call.
    pub fn show_context(&mut self, ty: Ty) -> [&'static str; 2] {
        if self.deep {
            return [
                "ptr %heap, ptr %site, i32 %depth, ptr %around, ",
                "ptr %heap, ptr %site, i32 %deeper, ptr %inner, ",
            ];
        }
        match self.calls_to_s(ty) {
            true => ["ptr %heap, ptr %site, i32 %calls, "; 2],
            false => [""; 2],
        }
    }

    /// The first parameter of a function that compares such values, if an own `==` needs it.
    pub fn equal_context(&self, ty: Ty) -> &'static str {
        let own = equalities(self.program, ty);
        if own.iter().any(|func| self.allocating.contains(func)) {
            "ptr %heap, "
        } else {
            ""
        }
    }

    /// The function that calls an own `to_s`. It gets the place of the value.
    pub fn own_to_s(&mut self, ty: Ty, func: FuncId) -> String {
        let (Ty::Struct(id) | Ty::Class(id)) = ty else {
            unreachable!("only these have methods");
        };
        let name = format!("@to_s{id}");
        if !self.marked.insert(name.clone()) {
            return name;
        }
        // Making the text takes a call too.
        let limit = MAX_CALLS - 1;
        // A bridge is not a call.
        let inside = 2 - usize::from(self.program.functions[func].is_bridge);
        let mut body = format!(
            "  %deep = icmp ugt i32 %calls, {limit}\n  br i1 %deep, label %bad, label %good\nbad:\n  \
             call void @dzyga_panic_deep(ptr %site)\n  unreachable\ngood:\n  \
             %inside = add nuw i32 %calls, {inside}\n"
        );
        let mut args = if let Ty::Class(_) = ty {
            body += "  %object = load ptr, ptr %x\n";
            "ptr %object, ".to_string()
        } else if self.passing(func, 0) == Passing::Value {
            let value = self.small_value(ty, "%x", "x", &mut body);
            format!("{} {value}, ", llvm(ty))
        } else {
            "ptr %x, ".to_string()
        };
        if self.blaming.contains(&func) {
            args += "ptr %site, ";
        }
        if self.allocating.contains(&func) {
            args += "ptr %heap, ";
        }
        writeln!(
            self.helpers,
            "define internal ptr {name}(ptr %heap, ptr %site, i32 %calls, ptr %x) nounwind {{\n\
             {body}  %text = call ptr @f{func}({args}i32 %inside)\n  ret ptr %text\n}}"
        )
        .unwrap();
        name
    }
}

impl Code<'_, '_> {
    /// Arguments for a function that shows a value of this type.
    pub fn show_args(&mut self, ty: Ty, span: Span) -> String {
        if !self.module.calls_to_s(ty) {
            return String::new();
        }
        // Showing goes as deep as the values are nested, and an own `to_s` can call us again.
        let depth = self.module.size(ty).depth as u64 + 2;
        self.compared_frame = self.compared_frame.max(EQUAL_FRAME * depth);
        let (heap, site) = (self.heap(), self.site_of(span));
        let calls = self.calls();
        format!("{heap}{site}, i32 {calls}, ")
    }

    /// How many calls are around this code.
    pub fn calls(&mut self) -> String {
        match self.depth() {
            0 => "%calls".into(),
            depth => self.value(&format!("add nuw i32 %calls, {depth}")),
        }
    }

    /// Makes a string from the line that is ready.
    pub fn text_done(&mut self) -> String {
        let heap = self.heap().trim_end_matches(", ");
        self.value(&format!("call ptr @dzyga_text_done({heap})"))
    }

    /// The text of a value as a string: `to_s` and `#{}` that is not printed right away.
    pub fn string_of(&mut self, target: VarId, value: VarId, span: Span) {
        self.flush();
        let ty = self.ty(value);
        let own = match self.stored[value] {
            Ty::Optional(_) => None,
            stored => class(self.module.program, stored).and_then(|(id, class)| {
                let method = class.method("to_s")?;
                Some((id, method.func))
            }),
        };
        let text = if let Some((id, func)) = own {
            let (args, pointer) = (self.show_args(ty, span), self.pointer(value));
            let to_s = self.module.own_to_s(Ty::Struct(id), func);
            self.value(&format!("call ptr {to_s}({args}ptr {pointer})"))
        } else if ty == Ty::Text && self.stored[value] == Ty::Text {
            self.load(value)
        } else if self.module.unwrapped(self.stored[value]) == Ty::Text {
            let pointer = self.pointer(value);
            self.value(&format!("load ptr, ptr {pointer}"))
        } else if ty == Ty::Nil {
            self.module.string("")
        } else {
            self.show_variable(value, span);
            self.text_done()
        };
        self.store(target, Ty::Text, &text);
    }

    /// Adds the value of a variable to the line.
    pub fn show_variable(&mut self, id: VarId, span: Span) {
        let (ty, stored) = (self.ty(id), self.stored[id]);
        if let (Ty::Array(_), Ty::Array(_)) = (ty, stored) {
            let header = self.header(id);
            return self.show_whole(ty, &header, span);
        }
        let pointer = self.pointer(id);
        let ty = match stored {
            Ty::Optional(_) => stored,
            _ => ty,
        };
        self.show_text(&pointer, ty, span);
    }

    /// `"#{a}#{b}"` that is not printed right away.
    pub fn concat(&mut self, target: VarId, span: Span) {
        self.flush();
        self.add_text(target, span);
        let text = self.text_done();
        self.store(target, Ty::Text, &text);
    }

    /// `items.join(separator)`
    fn join(&mut self, target: VarId, array: VarId, separator: Option<VarId>, span: Span) {
        self.flush();
        let separator = match separator {
            Some(separator) => self.load(separator),
            None => self.module.string(""),
        };
        self.show_joined(array, &separator, span);
        let text = self.text_done();
        self.store(target, Ty::Text, &text);
    }

    /// Methods and indexes of strings, `to_s` of any value and `join`. `false` if this is
    /// something else.
    pub fn with_string(&mut self, target: VarId, kind: &InstrKind, span: Span) -> bool {
        match kind {
            InstrKind::Index {
                target: text, args, ..
            } if self.ty(*text) == Ty::Text => {
                self.flush();
                let (heap, site) = (self.heap(), self.site_of(span));
                let text = self.load(*text);
                let (name, place) = match self.ty(args[0]) {
                    Ty::Range => ("slice", self.range_args(args[0])),
                    _ => ("at", format!("i64 {}", self.load(args[0]))),
                };
                let value = self.value(&format!(
                    "call ptr @dzyga_string_{name}({heap}{site}, ptr {text}, {place})"
                ));
                self.store(target, Ty::Text, &value);
            }
            InstrKind::Method { .. } | InstrKind::Member { .. } => {
                let (object, name, args) = match kind {
                    InstrKind::Method {
                        receiver,
                        name,
                        args,
                        ..
                    } => (*receiver, &**name, &args[..]),
                    InstrKind::Member { object, name, .. } => (*object, &**name, &[][..]),
                    _ => unreachable!("see above"),
                };
                match (self.ty(object), name) {
                    (_, "to_s") if shown(self.module.program, self.function, kind).is_some() => {
                        self.string_of(target, object, span)
                    }
                    (Ty::Array(_), "join") => {
                        self.join(target, object, args.first().copied(), span)
                    }
                    (Ty::Text, _) => self.string_method(target, object, name, args, span),
                    _ => return false,
                }
            }
            _ => return false,
        }
        true
    }

    /// An operation whose left side is a string. For `==` one of the sides can have nothing: then
    /// the result does not matter.
    pub fn strings(&mut self, op: BinaryOp, left: VarId, right: VarId, span: Span) -> String {
        if op == BinaryOp::Mul {
            self.flush();
            let (heap, site) = (self.heap(), self.site_of(span));
            let (text, count) = (self.load(left), self.load(right));
            return self.value(&format!(
                "call ptr @dzyga_string_repeat({heap}{site}, ptr {text}, i64 {count})"
            ));
        }
        let (a, b) = (self.load(left), self.load(right));
        if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) {
            let same = self.value(&format!(
                "call zeroext i1 @dzyga_string_equal(ptr {a}, ptr {b})"
            ));
            return match op {
                BinaryOp::Eq => same,
                _ => self.value(&format!("xor i1 {same}, true")),
            };
        }
        let order = self.value(&format!("call i64 @dzyga_string_compare(ptr {a}, ptr {b})"));
        let compare = match op {
            BinaryOp::Compare => return order,
            BinaryOp::Less => "slt",
            BinaryOp::LessEq => "sle",
            BinaryOp::Greater => "sgt",
            BinaryOp::GreaterEq => "sge",
            _ => unreachable!("types do not let it through"),
        };
        self.value(&format!("icmp {compare} i64 {order}, 0"))
    }

    fn string_method(
        &mut self,
        target: VarId,
        text: VarId,
        name: &str,
        args: &[VarId],
        span: Span,
    ) {
        let text = self.load(text);
        let arg = |code: &mut Self, at: usize| match args.get(at) {
            Some(arg) => format!("ptr {}", code.load(*arg)),
            // The runtime knows what is there by default.
            None => "ptr null".into(),
        };
        match name {
            "size" => {
                let value = self.value(&format!("call i64 @dzyga_string_size(ptr {text})"));
                self.store(target, Ty::Int, &value);
            }
            "empty?" => {
                let value = self.value(&format!("call zeroext i1 @dzyga_string_empty(ptr {text})"));
                self.store(target, Ty::Bool, &value);
            }
            "include?" | "start_with?" | "end_with?" => {
                let (name, part) = (name.trim_end_matches('?'), arg(self, 0));
                let value = self.value(&format!(
                    "call zeroext i1 @dzyga_string_{name}(ptr {text}, {part})"
                ));
                self.store(target, Ty::Bool, &value);
            }
            "index" => {
                let part = arg(self, 0);
                let value =
                    self.value(&format!("call i64 @dzyga_string_index(ptr {text}, {part})"));
                let there = self.value(&format!("icmp sge i64 {value}, 0"));
                self.store_optional(target, Ty::Int, &value, &there);
            }
            "to_i" | "to_f" => {
                let ty = if name == "to_i" { Ty::Int } else { Ty::Float };
                let room = self.room(ty);
                let there = self.value(&format!(
                    "call zeroext i1 @dzyga_string_{name}(ptr {text}, ptr {room})"
                ));
                let value = self.value(&format!("load {}, ptr {room}", llvm(ty)));
                self.store_optional(target, ty, &value, &there);
            }
            "to_i!" | "to_f!" => {
                self.flush();
                let site = self.module.site(span);
                let (ty, need) = match name {
                    "to_i!" => (Ty::Int, "int"),
                    _ => (Ty::Float, "float"),
                };
                let value = self.value(&format!(
                    "call {} @dzyga_string_need_{need}({site}, ptr {text})",
                    llvm(ty)
                ));
                self.store(target, ty, &value);
            }
            "chars" | "lines" | "split" => {
                let heap = self.heap();
                let separator = match name {
                    "split" => format!("{}, ", arg(self, 0)),
                    _ => String::new(),
                };
                let array = self.empty_array(target);
                self.line(&format!(
                    "call void @dzyga_string_{name}({heap}ptr {text}, {separator}ptr {array})"
                ));
            }
            _ => {
                self.flush();
                let heap = self.heap();
                let (name, start, rest) = match name {
                    "ljust" | "rjust" => {
                        let site = self.site_of(span);
                        let (width, fill) = (self.load(args[0]), arg(self, 1));
                        let is_left = name == "ljust";
                        let rest = format!(", i1 zeroext {is_left}, i64 {width}, {fill}");
                        ("pad", format!("{site}, "), rest)
                    }
                    "sub" | "gsub" => {
                        let (from, to) = (arg(self, 0), arg(self, 1));
                        (name, String::new(), format!(", {from}, {to}"))
                    }
                    _ => (name, String::new(), String::new()),
                };
                let value = self.value(&format!(
                    "call ptr @dzyga_string_{name}({heap}{start}ptr {text}{rest})"
                ));
                self.store(target, Ty::Text, &value);
            }
        }
    }

    /// Writes a value that is there only if `there` is true.
    fn store_optional(&mut self, target: VarId, ty: Ty, value: &str, there: &str) {
        self.store(target, ty, value);
        if let whole @ Ty::Optional(_) = self.stored[target] {
            self.set_there(whole, &format!("%v{target}"), there);
        }
    }
}
