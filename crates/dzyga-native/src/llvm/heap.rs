//! What the GC of `dzyga-runtime/src/heap.rs` needs from the program.
//!
//! A function that can take memory gets the heap in `%heap`. Everything in it that can hold a
//! reference lies in one place on the stack, `%frame`. The function tells the GC about this place
//! when it starts and takes that back when it ends. The first field of the heap is where the next
//! entry goes, an entry is the place and the function that goes over it.
//!
//! The GC looks at every reference in a place: at the value under a `T?` that is `nil` and at the
//! data of other variants too. So all of them are good or null: a place is filled with zeros before
//! anything is written there.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use dzyga_ir::{BinaryOp, EnumId, FuncId, InstrKind, Program, Ty, VarId};

use super::arrays::{DATA, SIZE, stored};
use super::parts::in_memory;
use super::{Code, Module, llvm};
use crate::structs::{calls, equalities, inner, is_boxed, shown, visit, visit_value};

/// The line that goes away or becomes the end of the entry, see `Code::frame`.
const LEAVE: &str = "  ; leave\n";

/// What lies in a place that the GC looks at.
#[derive(Clone, Copy)]
pub enum Spot {
    Value(Ty),
    /// The header of an array with such elements.
    Header(Ty),
}

impl Spot {
    fn llvm(self) -> Cow<'static, str> {
        match self {
            Spot::Value(ty) => llvm(ty),
            Spot::Header(_) => "%array".into(),
        }
    }
}

/// Whether there can be a reference in such a value.
fn has_references(program: &Program, ty: Ty) -> bool {
    let mut found = false;
    visit_value(program, ty, |ty| {
        found |= match ty {
            Ty::Text | Ty::Array(_) | Ty::Class(_) => true,
            Ty::Enum(id) => has_boxes(program, id),
            _ => false,
        };
        !found
    });
    found
}

/// Whether some variant keeps its data in the heap.
pub fn has_boxes(program: &Program, id: EnumId) -> bool {
    let mut variants = 0..program.enums[id].variants.len();
    variants.any(|variant| is_boxed(program, id, variant))
}

/// Whether comparing two such values can need copies in the heap: an own `==` that waits.
fn keeps_pairs(program: &Program, ty: Ty) -> bool {
    let mut has_references = false;
    visit(program, ty, |ty| {
        has_references |= matches!(ty, Ty::Array(_) | Ty::Class(_));
        !has_references
    });
    has_references && !equalities(program, ty).is_empty()
}

/// Functions that can take memory in the heap, themselves or through others. `lazy` are the texts
/// that never become strings, `own` are the arrays that lie on the stack.
pub fn allocating(
    program: &Program,
    functions: &[FuncId],
    lazy: &HashMap<FuncId, HashSet<VarId>>,
    own: &HashMap<FuncId, HashSet<VarId>>,
) -> HashSet<FuncId> {
    let mut callers: HashMap<FuncId, Vec<FuncId>> = HashMap::new();
    let mut queue = Vec::new();
    for id in functions {
        let function = &program.functions[*id];
        let instrs = || function.blocks.iter().flat_map(|block| &block.instrs);
        for instr in instrs() {
            for func in calls(program, function, &instr.kind) {
                callers.entry(func).or_default().push(*id);
            }
        }
        let ty = |id: &VarId| function.vars[*id].ty;
        let takes = instrs().any(|instr| match inner(&instr.kind) {
            InstrKind::Concat(_) => !lazy[id].contains(&instr.target),
            InstrKind::Binary {
                op: BinaryOp::Mul,
                left: text,
                ..
            }
            | InstrKind::Index { target: text, .. }
                if ty(text) == Ty::Text =>
            {
                true
            }
            InstrKind::Index { target, args, .. } => {
                matches!(ty(target), Ty::Array(_)) && ty(&args[0]) == Ty::Range
            }
            InstrKind::New(class) => !program.classes[*class].is_struct(),
            InstrKind::Variant { of, variant, .. } => is_boxed(program, *of, *variant),
            InstrKind::Plain(_) => true,
            InstrKind::Array(_) => !own[id].contains(&instr.target),
            InstrKind::Join(_)
            | InstrKind::Elements(_)
            | InstrKind::Splat(_)
            | InstrKind::Spread(_)
            | InstrKind::Rest { .. } => true,
            InstrKind::Binary {
                op: BinaryOp::Eq | BinaryOp::NotEq,
                left,
                ..
            } => keeps_pairs(program, ty(left)),
            InstrKind::Method { receiver, name, .. }
            | InstrKind::Member {
                object: receiver,
                name,
                ..
            } if ty(receiver) == Ty::Text => !matches!(
                &**name,
                "size"
                    | "empty?"
                    | "include?"
                    | "start_with?"
                    | "end_with?"
                    | "index"
                    | "to_i"
                    | "to_f"
                    | "to_i!"
                    | "to_f!"
                    | "to_s"
            ),
            kind => shown(program, function, kind).is_some_and(|value| {
                !lazy[id].contains(&instr.target) && !matches!(ty(&value), Ty::Text | Ty::Nil)
            }),
        });
        if takes {
            queue.push(*id);
        }
    }
    let mut found: HashSet<FuncId> = queue.iter().copied().collect();
    while let Some(id) = queue.pop() {
        for caller in callers.get(&id).into_iter().flatten() {
            if found.insert(*caller) {
                queue.push(*caller);
            }
        }
    }
    found
}

impl Module<'_> {
    pub fn has_references(&mut self, ty: Ty) -> bool {
        let program = self.program;
        let known = self.references.entry(ty);
        *known.or_insert_with(|| has_references(program, ty))
    }

    /// The function that shows the GC every reference in a value in memory.
    fn mark(&mut self, ty: Ty) -> String {
        let name = format!("@mark_{}", llvm(ty).trim_start_matches('%'));
        if !self.marked.insert(name.clone()) {
            return name;
        }
        let whole = llvm(ty);
        let mut body = String::new();
        for (i, part) in self.fields(ty).into_iter().enumerate() {
            if self.has_references(part) {
                writeln!(
                    body,
                    "  %p{i} = getelementptr inbounds {whole}, ptr %x, i32 0, i32 {i}"
                )
                .unwrap();
                body += &self.mark_part(part, &format!("%p{i}"), &format!("%v{i}"));
            }
        }
        self.mark_helper(&name, &body);
        name
    }

    pub fn mark_helper(&mut self, name: &str, body: &str) {
        writeln!(
            self.helpers,
            "define internal void {name}(ptr %marks, ptr %x) nounwind {{\n{body}  ret void\n}}"
        )
        .unwrap();
    }

    /// Shows the GC what lies at this pointer. `name` is a free name.
    pub fn mark_part(&mut self, ty: Ty, pointer: &str, name: &str) -> String {
        match ty {
            ty if in_memory(ty) => {
                format!("  call void {}(ptr %marks, ptr {pointer})\n", self.mark(ty))
            }
            _ => format!(
                "  {name} = load ptr, ptr {pointer}\n  \
                 call void @dzyga_mark(ptr %marks, ptr {name})\n"
            ),
        }
    }

    /// The description of an array in the heap, see `ArrayShape` in the runtime.
    pub fn array_shape(&mut self, item: Ty) -> String {
        let ty = stored(item);
        let name = format!("@arrayshape_{}", ty.trim_start_matches('%'));
        if self.marked.insert(name.clone()) {
            let mark = match self.has_references(item) {
                true => self.mark_array(item),
                false => "null".into(),
            };
            writeln!(
                self.constants,
                "{name} = private constant {{ ptr, ptr, ptr, i64 }} {{ ptr {mark}, \
                 ptr @dzyga_array_drop, ptr @dzyga_array_outside, i64 {} }}, align 8",
                bytes(&ty)
            )
            .unwrap();
        }
        format!("ptr {name}")
    }

    /// The description of a copy of a value in the heap, see `native/later.rs` in the runtime.
    pub fn copy_shape(&mut self, ty: Ty) -> String {
        let kind = llvm(ty);
        let kind = kind.trim_start_matches('%');
        let name = format!("@copyshape_{kind}");
        if self.marked.insert(name.clone()) {
            let mut mark = "null".to_string();
            if self.has_references(ty) {
                mark = format!("@markcopy_{kind}");
                let inside = self.mark_part(ty, "%v", "%y");
                // The value lies after the word of the GC.
                let body = format!("  %v = getelementptr inbounds i8, ptr %x, i64 8\n{inside}");
                self.mark_helper(&mark, &body);
            }
            writeln!(
                self.constants,
                "{name} = private constant {{ ptr, ptr, ptr }} {{ ptr {mark}, ptr null, ptr null }}, \
                 align 8"
            )
            .unwrap();
        }
        format!("ptr {name}")
    }

    /// The description of the data of a variant that lies in the heap.
    pub fn box_shape(&mut self, id: EnumId, variant: usize) -> String {
        let name = format!("@boxshape_{id}_{variant}");
        if self.marked.insert(name.clone()) {
            let mark = format!("@markbox_{id}_{variant}");
            let mut body = String::new();
            let types = &self.program.enums[id].variants[variant].types;
            for (i, ty) in types.iter().enumerate() {
                if self.has_references(*ty) {
                    let part = i + 1;
                    writeln!(
                        body,
                        "  %p{i} = getelementptr inbounds %b{id}_{variant}, ptr %x, i32 0, i32 {part}"
                    )
                    .unwrap();
                    body += &self.mark_part(*ty, &format!("%p{i}"), &format!("%v{i}"));
                }
            }
            self.mark_helper(&mark, &body);
            writeln!(
                self.constants,
                "{name} = private constant {{ ptr, ptr, ptr }} {{ ptr {mark}, ptr null, ptr null }}, \
                 align 8"
            )
            .unwrap();
        }
        format!("ptr {name}")
    }

    /// The same as `mark` for an array with such elements, `%x` is its header.
    fn mark_array(&mut self, item: Ty) -> String {
        let ty = llvm(item);
        let name = format!("@markall_{}", ty.trim_start_matches('%'));
        if self.marked.insert(name.clone()) {
            let mark = self.mark_part(item, "%p", "%v");
            let body = format!(
                "  %d = getelementptr inbounds %array, ptr %x, i32 0, i32 {DATA}\n  \
                 %data = load ptr, ptr %d\n  \
                 %s = getelementptr inbounds %array, ptr %x, i32 0, i32 {SIZE}\n  \
                 %size = load i64, ptr %s\n  br label %check\n\
                 check:\n  %i = phi i64 [ 0, %0 ], [ %next, %pass ]\n  \
                 %more = icmp ult i64 %i, %size\n  br i1 %more, label %pass, label %end\n\
                 pass:\n  %p = getelementptr inbounds {ty}, ptr %data, i64 %i\n{mark}  \
                 %next = add nuw i64 %i, 1\n  br label %check\nend:\n"
            );
            self.mark_helper(&name, &body);
        }
        name
    }

    /// Creates the heap before the commands of the file and tells the GC about the constants.
    pub fn heap(&mut self) -> String {
        if !self.allocating.contains(&Program::MAIN) {
            return String::new();
        }
        let mut body = String::new();
        for (id, constant) in self.program.constants.iter().enumerate() {
            if self.declared.contains(&id) && self.has_references(constant.ty) {
                body += &self.mark_part(constant.ty, &format!("@c{id}"), &format!("%v{id}"));
            }
        }
        let heap = "  %heap = call ptr @dzyga_heap(i1 zeroext false)\n".to_string();
        if body.is_empty() {
            return heap;
        }
        self.mark_helper("@mark_constants", &body);
        heap + &enter("null", "@mark_constants")
    }
}

/// Adds an entry to the stack of references.
fn enter(place: &str, mark: &str) -> String {
    format!(
        "  %top = load ptr, ptr %heap\n  store ptr {place}, ptr %top\n  \
         %mark = getelementptr inbounds ptr, ptr %top, i64 1\n  store ptr {mark}, ptr %mark\n  \
         %next = getelementptr inbounds ptr, ptr %top, i64 2\n  store ptr %next, ptr %heap\n"
    )
}

/// How many bytes such a value takes, as a constant.
pub fn bytes(ty: &str) -> String {
    format!("ptrtoint (ptr getelementptr ({ty}, ptr null, i32 1) to i64)")
}

impl Code<'_, '_> {
    /// Whether the function can take memory.
    pub fn is_allocating(&self) -> bool {
        self.module.allocating.contains(&self.id)
    }

    /// The first argument of a function of the runtime that takes memory.
    pub fn heap(&self) -> &'static str {
        debug_assert!(self.is_allocating());
        "ptr %heap, "
    }

    /// A place on the stack for a value.
    pub fn place_for(&mut self, name: &str, ty: Ty) {
        self.place(name, Spot::Value(ty));
    }

    pub fn place(&mut self, name: &str, spot: Spot) {
        let written = spot.llvm();
        let (Spot::Value(ty) | Spot::Header(ty)) = spot;
        if !self.module.has_references(ty) {
            writeln!(self.rooms, "  {name} = alloca {written}").unwrap();
        } else if self.is_allocating() {
            self.references.push((name.into(), spot));
        } else {
            // It can get to a function where the GC looks at it.
            writeln!(self.rooms, "  {name} = alloca {written}").unwrap();
            let zero = zero(&written, name);
            writeln!(self.rooms, "  {zero}").unwrap();
        }
    }

    /// The parameter for a pointer that nobody else has. The GC looks at places too, and `clang`
    /// must know about it.
    pub fn own_pointer(&mut self, ty: Ty) -> &'static str {
        if self.is_allocating() && self.module.has_references(ty) {
            "ptr"
        } else {
            "ptr noalias"
        }
    }

    /// Goes right before every `ret`.
    pub fn leave_frame(&mut self) {
        if self.is_allocating() {
            self.text.push_str(LEAVE);
        }
    }

    /// The beginning of the function: the places with references. Finishes `code`.
    pub fn frame(&mut self, code: &mut String) -> String {
        let places = std::mem::take(&mut self.references);
        if places.is_empty() {
            *code = code.replace(LEAVE, "");
            return String::new();
        }
        *code = code.replace(LEAVE, "  store ptr %top, ptr %heap\n");
        let (whole, mark) = (format!("%frame{}", self.id), format!("@mark{}", self.id));
        let mut types = Vec::new();
        let mut start = format!("  %frame = alloca {whole}\n  {}\n", zero(&whole, "%frame"));
        let mut body = String::new();
        for (i, (name, spot)) in places.iter().enumerate() {
            types.push(spot.llvm());
            writeln!(
                start,
                "  {name} = getelementptr inbounds {whole}, ptr %frame, i32 0, i32 {i}"
            )
            .unwrap();
            writeln!(
                body,
                "  %p{i} = getelementptr inbounds {whole}, ptr %x, i32 0, i32 {i}"
            )
            .unwrap();
            let place = format!("%p{i}");
            body += &match spot {
                Spot::Value(ty) => self.module.mark_part(*ty, &place, &format!("%v{i}")),
                Spot::Header(item) => {
                    let mark = self.module.mark_array(*item);
                    format!("  call void {mark}(ptr %marks, ptr {place})\n")
                }
            };
        }
        writeln!(
            self.module.layouts,
            "{whole} = type {{ {} }}",
            types.join(", ")
        )
        .unwrap();
        self.module.mark_helper(&mark, &body);
        start + &enter("%frame", &mark)
    }
}

/// Fills a place with zeros.
pub fn zero(ty: &str, pointer: &str) -> String {
    format!(
        "call void @llvm.memset.p0.i64(ptr {pointer}, i8 0, i64 {}, i1 false)",
        bytes(ty)
    )
}
