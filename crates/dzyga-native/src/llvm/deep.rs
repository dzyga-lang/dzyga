//! Texts and comparisons of values with arrays in them.
//!
//! Such a value can lead to itself, so the functions here count how deep they are and remember the
//! structs around. And an own `to_s` or `==` can change an array that is being shown or compared.
//! So it is not called on the way: the runtime remembers a copy of the struct and calls the method
//! when the whole value is over, see `dzyga-runtime/src/native/later.rs`.
//!
//! These functions have names with `d` at the end. In values without arrays, and in arrays where
//! nothing of this can happen, the code is simpler.

use std::fmt::Write;

use dzyga_ir::{ClassId, FuncId, Program, Ty, VarId};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_syntax::Span;

use super::heap::{bytes, has_boxes};
use super::{Code, Module, llvm};
use crate::structs::{class, equalities, parts, texts, visit};

/// How many values can be nested, as in `dzyga run`.
const MAX_NESTING: usize = 500;
/// How much stack a text or a comparison takes in the count of a function. There are never two
/// such walks at once, so the reserve of the whole program is enough for the rest.
const FRAME: u64 = 1 << 10;

/// How many types with references a value can lead to while its depth is not counted.
const MAX_SHARED: usize = 100;

/// What is known about arrays and objects in values of one type.
#[derive(Clone, Copy)]
pub struct Traits {
    /// Whether the value leads to an array, to an object or to an `enum` that contains itself.
    pub is_shared: bool,
    /// Whether the text of the value needs an own `to_s`.
    pub calls_to_s: bool,
    /// Whether comparing needs an own `==`.
    calls_equal: bool,
    /// Whether the value can lead to another one of the same type.
    is_cyclic: bool,
    /// Whether this is so for something in the value, or making its text can end the program.
    has_cycles: bool,
}

fn is_cyclic(program: &Program, ty: Ty) -> bool {
    let inside = match ty {
        Ty::Array(id) => vec![program.types.item(id)],
        Ty::Class(id) => {
            let fields = program.classes[id].fields.iter();
            fields.map(|field| field.ty).collect()
        }
        ty => parts(program, ty),
    };
    let mut found = false;
    for part in inside {
        visit(program, part, |inner| {
            found |= inner == ty;
            !found
        });
    }
    found
}

/// Whether an object can be shown before all its fields have values.
fn can_be_empty(program: &Program, ty: Ty) -> bool {
    let Ty::Class(id) = ty else {
        return false;
    };
    let fields = program.classes[id].fields.iter().enumerate();
    let mut fields = fields.filter(|(_, field)| field.lazy.is_none());
    fields.any(|(field, _)| program.tracked.contains(&program.field_key(id, field)))
}

impl Module<'_> {
    pub fn traits(&mut self, ty: Ty) -> Traits {
        let program = self.program;
        let ty = self.bare(ty);
        *self.traits.entry(ty).or_insert_with(|| {
            let mut shared = Vec::new();
            visit(program, ty, |inner| {
                let is_shared = match inner {
                    Ty::Array(_) | Ty::Class(_) => true,
                    // Nobody can change the data in the heap, but it can be as deep as you like.
                    Ty::Enum(id) => has_boxes(program, id),
                    _ => false,
                };
                if is_shared {
                    shared.push(inner);
                }
                true
            });
            let is_special = |ty: &Ty| can_be_empty(program, *ty) || is_cyclic(program, *ty);
            Traits {
                // Nobody may have made such an object.
                is_shared: !shared.is_empty() || matches!(ty, Ty::Class(_)),
                calls_to_s: !texts(program, ty).is_empty(),
                calls_equal: !equalities(program, ty).is_empty(),
                is_cyclic: !shared.is_empty() && is_cyclic(program, ty),
                // Without them a value cannot lead to itself.
                has_cycles: shared.len() > MAX_SHARED || shared.iter().any(is_special),
            }
        })
    }

    /// Whether the text of such a value must be made by the functions of this file.
    fn is_deep_text(&mut self, ty: Ty) -> bool {
        let traits = self.traits(ty);
        traits.is_shared && (traits.calls_to_s || traits.has_cycles)
    }

    fn is_deep_equal(&mut self, ty: Ty) -> bool {
        let own = class(self.program, ty).and_then(|(_, class)| class.method("=="));
        let traits = self.traits(ty);
        if let Ty::Class(_) = ty {
            // There is at most one call, right away.
            return false;
        }
        own.is_none() && traits.is_shared && (traits.calls_equal || traits.has_cycles)
    }

    /// The end of the name of a function for the way that the code is written now.
    pub fn suffix(&self) -> &'static str {
        if self.deep { "d" } else { "" }
    }

    /// The beginning of a function: names for what goes to the nested values.
    pub fn go_inside(&self, is_level: bool) -> String {
        if !self.deep {
            return String::new();
        }
        let more = u8::from(is_level);
        format!(
            "  %deeper = add nuw i32 %depth, {more}\n  \
             %inner = getelementptr i8, ptr %around, i64 0\n"
        )
    }

    /// Ends the program if the value is too deep. `name` makes the names of the blocks different.
    pub fn check_shown(&mut self, what: &str, name: &str) -> String {
        if !self.deep {
            return String::new();
        }
        let reason = format!("{what} nested too deep");
        let reason = self.text(&ErrorKind::Recursion.title(&reason));
        format!(
            "  %deep{name} = icmp uge i32 %depth, {MAX_NESTING}\n  \
             br i1 %deep{name}, label %bad{name}, label %good{name}\nbad{name}:\n  \
             call void @dzyga_panic_ready(ptr %site, {reason})\n  unreachable\ngood{name}:\n"
        )
    }

    /// The same in a comparison: an own `==` that waits can find a difference first.
    pub fn check_compared(&mut self, what: &str, name: &str) -> String {
        if !self.deep {
            return String::new();
        }
        let reason = self.text(&format!("{what} nested too deep"));
        format!(
            "  %deep{name} = icmp uge i32 %depth, {MAX_NESTING}\n  \
             br i1 %deep{name}, label %bad{name}, label %good{name}\nbad{name}:\n  \
             call void @dzyga_equal_deep(ptr %heap, ptr %site, {reason})\n  ret i1 false\n\
             good{name}:\n"
        )
    }

    /// Whether to look for this struct among the ones around it.
    pub fn looks_around(&mut self, id: ClassId) -> bool {
        self.deep && self.traits(Ty::Struct(id)).is_cyclic
    }

    /// Goes to the end if this struct is being shown already, and adds it to the ones around.
    pub fn show_around(&mut self, ty: Ty) -> String {
        if self.shown.insert("@around".into()) {
            self.helpers.push_str(
                "define internal i1 @around(ptr %first, ptr %x, i64 %class) nounwind {\n\
                 start:\n  br label %check\n\
                 check:\n  %p = phi ptr [ %first, %start ], [ %next, %pass ]\n  \
                 %end = icmp eq ptr %p, null\n  br i1 %end, label %no, label %look\n\
                 look:\n  %placep = getelementptr inbounds { ptr, ptr, i64 }, ptr %p, i32 0, i32 1\n  \
                 %place = load ptr, ptr %placep\n  \
                 %classp = getelementptr inbounds { ptr, ptr, i64 }, ptr %p, i32 0, i32 2\n  \
                 %known = load i64, ptr %classp\n  %a = icmp eq ptr %place, %x\n  \
                 %b = icmp eq i64 %known, %class\n  %same = and i1 %a, %b\n  \
                 br i1 %same, label %yes, label %pass\n\
                 pass:\n  %next = load ptr, ptr %p\n  br label %check\n\
                 yes:\n  ret i1 true\nno:\n  ret i1 false\n}\n",
            );
        }
        let circle = self.text("(...)");
        // The runtime knows objects by their negative numbers, see `dzyga_show_later`. An object
        // is also being shown when a method called for its text shows it again.
        let (id, again) = match ty {
            Ty::Class(id) => (
                -1 - id as i64,
                "  %fp = getelementptr inbounds i8, ptr %x, i64 12\n  \
                 %flags = load i32, ptr %fp\n  %is_again = icmp ugt i32 %flags, 1\n  \
                 %seen = or i1 %is_around, %is_again\n",
            ),
            Ty::Struct(id) => (id as i64, "  %seen = or i1 %is_around, false\n"),
            _ => unreachable!("only these have names"),
        };
        format!(
            "  %is_around = call i1 @around(ptr %around, ptr %x, i64 {id})\n{again}  \
             br i1 %seen, label %circle, label %new\ncircle:\n  \
             call void @dzyga_text({circle})\n  ret void\nnew:\n  \
             store ptr %around, ptr %inner\n  \
             %np = getelementptr inbounds {{ ptr, ptr, i64 }}, ptr %inner, i32 0, i32 1\n  \
             store ptr %x, ptr %np\n  \
             %nc = getelementptr inbounds {{ ptr, ptr, i64 }}, ptr %inner, i32 0, i32 2\n  \
             store i64 {id}, ptr %nc\n"
        )
    }

    /// The own `to_s` will be called later.
    pub fn show_later(&mut self, id: ClassId, func: FuncId) -> String {
        let (shape, size) = (
            self.copy_shape(Ty::Struct(id)),
            bytes(&llvm(Ty::Struct(id))),
        );
        let to_s = self.own_to_s(Ty::Struct(id), func);
        format!(
            "  call void @dzyga_show_later(ptr %heap, {shape}, ptr {to_s}, ptr %x, i64 {size}, \
             ptr %around)\n  ret void\n"
        )
    }

    /// The same for `==`.
    pub fn equal_later(&mut self, id: ClassId) -> String {
        let ty = Ty::Struct(id);
        let (shape, size) = (self.copy_shape(ty), bytes(&llvm(ty)));
        let name = format!("@own_equal{id}");
        if self.marked.insert(name.clone()) {
            let before = std::mem::replace(&mut self.deep, false);
            let equal = self.equal(ty, ty);
            self.deep = before;
            let heap = self.equal_context(ty);
            writeln!(
                self.helpers,
                "define internal zeroext i1 {name}(ptr %heap, ptr %site, i32 %calls, ptr %a, \
                 ptr %b) nounwind {{\n  \
                 %same = call i1 {equal}({heap}ptr %a, ptr %b, ptr %site, i32 %calls)\n  \
                 ret i1 %same\n}}"
            )
            .unwrap();
        }
        format!(
            "  call void @dzyga_equal_later(ptr %heap, {shape}, ptr {name}, ptr %a, ptr %b, \
             i64 {size})\n  ret i1 true\n"
        )
    }
}

impl Code<'_, '_> {
    /// Arguments for the functions above.
    fn deep_args(&mut self, needs_heap: bool, span: Span) -> String {
        self.compared_frame = self.compared_frame.max(FRAME);
        let heap = if needs_heap {
            self.heap()
        } else {
            "ptr null, "
        };
        format!("{heap}{}, i32 0, ", self.site_of(span))
    }

    /// Adds the value at this pointer to the line as it looks inside other values. For an array this
    /// is its header.
    pub fn show_whole(&mut self, ty: Ty, pointer: &str, span: Span) {
        let is_deep = self.module.is_deep_text(ty);
        self.show_with(is_deep, ty, pointer, span, |module| {
            (module.show(ty), String::new())
        });
    }

    /// `items.join(separator)`: adds the elements to the line.
    pub fn show_joined(&mut self, array: VarId, separator: &str, span: Span) {
        let (ty, header) = (self.ty(array), self.header(array));
        let item = self.item_ty(array);
        // It can only end the program there, and only these functions know the place.
        let has_arrays = matches!(self.module.bare(item), Ty::Array(_));
        let is_deep = has_arrays || self.module.is_deep_text(ty);
        self.show_with(is_deep, ty, &header, span, |module| {
            (module.join_array(ty), format!(", ptr {separator}"))
        });
    }

    fn show_with(
        &mut self,
        is_deep: bool,
        ty: Ty,
        pointer: &str,
        span: Span,
        show: impl FnOnce(&mut Module) -> (String, String),
    ) {
        if !is_deep {
            let args = self.show_args(ty, span);
            let (show, rest) = show(self.module);
            return self.line(&format!("call void {show}({args}ptr {pointer}{rest})"));
        }
        let calls_to_s = self.module.traits(ty).calls_to_s;
        let args = self.deep_args(calls_to_s, span);
        self.module.deep = true;
        let (show, rest) = show(self.module);
        self.module.deep = false;
        self.line(&format!(
            "call void {show}({args}ptr null, ptr {pointer}{rest})"
        ));
        if calls_to_s {
            let (heap, site, calls) = (self.heap(), self.site_of(span), self.calls());
            self.line(&format!(
                "call void @dzyga_show_waiting({heap}{site}, i32 {calls})"
            ));
        }
    }

    /// The text of an object as if it had no own `to_s`.
    pub fn plain_string(&mut self, ty: Ty, object: &str, span: Span) -> String {
        let Ty::Class(id) = ty else {
            unreachable!("only a class has a parent");
        };
        let args = self.deep_args(true, span);
        self.module.deep = true;
        let name = self.module.show_plain(id);
        self.module.deep = false;
        self.line(&format!("call void {name}({args}ptr null, ptr {object})"));
        let (heap, site, calls) = (self.heap(), self.site_of(span), self.calls());
        self.line(&format!(
            "call void @dzyga_show_waiting({heap}{site}, i32 {calls})"
        ));
        self.text_done()
    }

    /// Whether these two values are equal, if this file must do it.
    pub fn equal_deep(
        &mut self,
        types: [Ty; 2],
        [a, b]: &[String; 2],
        span: Span,
    ) -> Option<String> {
        if !self.module.is_deep_equal(types[0]) {
            return None;
        }
        let calls_equal = self.module.traits(types[0]).calls_equal;
        let args = self.deep_args(calls_equal, span);
        self.module.deep = true;
        let equal = self.module.equal(types[0], types[1]);
        self.module.deep = false;
        let same = self.value(&format!("call i1 {equal}({args}ptr {a}, ptr {b})"));
        if !calls_equal {
            return Some(same);
        }
        let (heap, site, calls) = (self.heap(), self.site_of(span), self.calls());
        Some(self.value(&format!(
            "call zeroext i1 @dzyga_equal_waiting({heap}{site}, i32 {calls}, i1 zeroext {same})"
        )))
    }
}
