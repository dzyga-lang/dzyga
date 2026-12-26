//! An array is a header in the function that made it: where the elements lie, how many there are,
//! how many fit and how many `for`s go over them now. The elements lie on the heap in a row.
//!
//! The header of an array that has no name yet moves to the variable it is assigned to, so every
//! array has exactly one header. A function frees everything its headers have when it ends. After a
//! `panic` nobody frees anything.
//!
//! `arrays::check` has already refused programs where an array would need two owners.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use dzyga_ir::borrow::{rivals, same_twice};
use dzyga_ir::changes::{Place, ended_walks};
use dzyga_ir::{
    BinaryOp, Borrow, ClassId, End, FieldId, FuncId, Function, Instr, InstrKind, Ty, Use, VarId,
};
use dzyga_runtime::PUSH_IN_WALK;
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_syntax::Span;

use super::heap::{bytes, zero};
use super::parts::{add_value, in_memory};
use super::structs::Given;
use super::{Code, Module, llvm};
use crate::structs::{Origins, inner, method};

/// Bytes in a header.
pub const HEADER: u64 = 32;

const DATA: usize = 0;
const SIZE: usize = 1;
const ROOM: usize = 2;
const WALKS: usize = 3;

/// Where the header of a variable is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Header {
    /// The variable is this parameter, a pointer to the header of the caller.
    Param(VarId),
    /// It is always the header of this variable.
    Own(VarId),
    /// `%a` of the variable says where: in its own header or in the one the array has moved to.
    Moved,
}

/// A struct in an array, or in a struct in an array. We find it again for every use: when an array
/// grows, its elements move.
#[derive(Clone, Copy)]
enum Step {
    /// The number of the element is in `%i` of the variable, it has been checked.
    Element { array: VarId },
    Field {
        object: VarId,
        class: ClassId,
        field: FieldId,
    },
}

/// What is known about arrays of a function before its code is written.
#[derive(Default)]
pub struct Layout {
    headers: HashMap<VarId, Header>,
    /// Variables with a header of their own.
    owners: Vec<VarId>,
    steps: HashMap<VarId, Step>,
    /// The array of the `for` that ends in this place.
    walks: HashMap<Place, VarId>,
    /// Texts that were put together before they are printed.
    texts: Vec<VarId>,
    /// Parameters whose count of `for`s a `return` must restore.
    walked: Vec<VarId>,
}

impl Layout {
    pub fn new(module: &Module, id: FuncId) -> Self {
        let function = &module.program.functions[id];
        let mut layout = Self::default();
        let mut made: HashMap<VarId, Vec<&Instr>> = HashMap::new();
        for instr in function.blocks.iter().flat_map(|block| &block.instrs) {
            made.entry(instr.target).or_default().push(instr);
        }
        for (id, var) in function.vars.iter().enumerate() {
            match var.ty {
                Ty::Array(_) => {
                    let header = header(function, &made, id);
                    layout.headers.insert(id, header);
                    if header == Header::Own(id) || header == Header::Moved {
                        layout.owners.push(id);
                    }
                }
                Ty::Struct(_) if var.name.is_none() => {
                    if let Some([instr]) = made.get(&id).map(Vec::as_slice)
                        && let Some(step) = step(module, function, &instr.kind)
                    {
                        layout.steps.insert(id, step);
                    }
                }
                _ => {}
            }
        }
        // A field stays only if it leads to an element.
        let ids: Vec<VarId> = layout.steps.keys().copied().collect();
        let in_array: HashSet<VarId> = ids.into_iter().filter(|id| layout.leads(*id)).collect();
        layout.steps.retain(|id, _| in_array.contains(id));

        for (end, (block, i)) in ended_walks(function) {
            if let InstrKind::Walk { items, .. } = &function.blocks[block].instrs[i].kind
                && layout.headers.contains_key(items)
            {
                layout.walks.insert(end, *items);
            }
        }
        for instr in function.blocks.iter().flat_map(|block| &block.instrs) {
            match inner(&instr.kind) {
                InstrKind::Walk { items, .. } if layout.headers.contains_key(items) => {
                    if let Header::Param(param) = layout.headers[items]
                        && !is_read(function, param)
                        && !layout.walked.contains(&param)
                    {
                        layout.walked.push(param);
                    }
                }
                InstrKind::Text(value)
                    if matches!(function.vars[*value].ty, Ty::Array(_))
                        && module.lazy[&id].contains(&instr.target) =>
                {
                    layout.texts.push(instr.target);
                }
                _ => {}
            }
        }
        layout
    }

    fn leads(&self, mut id: VarId) -> bool {
        loop {
            match self.steps.get(&id) {
                Some(Step::Element { .. }) => return true,
                Some(Step::Field { object, .. }) => id = *object,
                None => return false,
            }
        }
    }

    /// Whether the variable is a way to a struct in an array.
    pub fn is_step(&self, id: VarId) -> bool {
        self.steps.contains_key(&id)
    }

    /// Whether there is something to do when the function ends.
    fn has_end(&self) -> bool {
        !self.owners.is_empty() || !self.texts.is_empty() || !self.walked.is_empty()
    }
}

/// Whether the parameter has `borrow` without `mut`.
fn is_read(function: &Function, param: VarId) -> bool {
    function.borrows.contains(&(param, Borrow::Read))
}

fn header(function: &Function, made: &HashMap<VarId, Vec<&Instr>>, mut id: VarId) -> Header {
    // Going back can only make a circle in code with a loop, and there is a name or an array there.
    let mut seen = HashSet::new();
    while seen.insert(id) {
        if id < function.params {
            return Header::Param(id);
        }
        if function.vars[id].name.is_some() {
            return Header::Own(id);
        }
        let Some([instr]) = made.get(&id).map(Vec::as_slice) else {
            return Header::Moved;
        };
        id = match inner(&instr.kind) {
            InstrKind::Copy(from) | InstrKind::Move(from) => *from,
            InstrKind::Binary {
                op: BinaryOp::Push,
                left,
                ..
            } => *left,
            _ => return Header::Moved,
        };
    }
    Header::Moved
}

fn step(module: &Module, function: &Function, kind: &InstrKind) -> Option<Step> {
    match kind {
        InstrKind::Place(read) => match &**read {
            InstrKind::Index { target, .. }
                if matches!(function.vars[*target].ty, Ty::Array(_)) =>
            {
                Some(Step::Element { array: *target })
            }
            InstrKind::Field {
                object,
                class,
                field,
            } => Some(Step::Field {
                object: *object,
                class: *class,
                field: *field,
            }),
            _ => None,
        },
        InstrKind::Member { object, .. } => match method(module.program, function, kind) {
            Some((class, _, Use::Field(field))) => Some(Step::Field {
                object: *object,
                class,
                field,
            }),
            _ => None,
        },
        _ => None,
    }
}

/// How an element lies in memory: `Bool` takes a byte.
fn stored(ty: Ty) -> String {
    match ty {
        Ty::Bool => "i8".into(),
        ty => llvm(ty).into(),
    }
}

/// The size of an element in bytes as a constant.
fn element_size(ty: Ty) -> String {
    bytes(&stored(ty))
}

impl Module<'_> {
    /// The function that adds an array with such elements to the line being put together.
    fn show_array(&mut self, item: Ty) -> String {
        let name = match item {
            Ty::Symbol => "@showall_symbols".into(),
            ty => format!("@showall_{}", llvm(ty).trim_start_matches('%')),
        };
        if !self.shown_arrays.insert(name.clone()) {
            return name;
        }
        let (open, comma, close) = (self.text("["), self.text(", "), self.text("]"));
        let ty = stored(item);
        let show = match item {
            Ty::Bool => show_bool(),
            _ => self.show_part(item, "%p", "%x"),
        };
        let [params, _] = self.show_context(item);
        write!(
            self.helpers,
            "define internal void {name}({params}ptr %data, i64 %size) nounwind noinline {{\n\
             start:\n  call void @dzyga_text({open})\n  br label %check\n\
             check:\n  %i = phi i64 [ 0, %start ], [ %next, %show ]\n  \
             %more = icmp ult i64 %i, %size\n  br i1 %more, label %pass, label %end\n\
             pass:\n  %first = icmp eq i64 %i, 0\n  br i1 %first, label %show, label %comma\n\
             comma:\n  call void @dzyga_text({comma})\n  br label %show\n\
             show:\n  %p = getelementptr inbounds {ty}, ptr %data, i64 %i\n{show}  \
             %next = add nuw i64 %i, 1\n  br label %check\n\
             end:\n  call void @dzyga_text({close})\n  ret void\n}}\n"
        )
        .unwrap();
        name
    }

    /// The same for `join`: elements look as in `#{}`, and there are no brackets.
    pub fn join_array(&mut self, item: Ty) -> String {
        let name = match item {
            Ty::Symbol => "@joinall_symbols".into(),
            ty => format!("@joinall_{}", llvm(ty).trim_start_matches('%')),
        };
        if !self.shown_arrays.insert(name.clone()) {
            return name;
        }
        let ty = stored(item);
        let show = match item {
            Ty::Bool => show_bool(),
            Ty::Symbol => "  %x = load i64, ptr %p\n  call void @text_symbol(i64 %x)\n".into(),
            Ty::Text => "  %x = load ptr, ptr %p\n  call void @dzyga_text_string(ptr %x)\n".into(),
            Ty::Optional(_) => self.show_there(item, "%p"),
            _ => self.show_part(item, "%p", "%x"),
        };
        let [params, _] = self.show_context(item);
        write!(
            self.helpers,
            "define internal void {name}({params}ptr %data, i64 %size, ptr %separator) nounwind \
             noinline {{\n\
             start:\n  br label %check\n\
             check:\n  %i = phi i64 [ 0, %start ], [ %next, %shown ]\n  \
             %more = icmp ult i64 %i, %size\n  br i1 %more, label %pass, label %end\n\
             pass:\n  %first = icmp eq i64 %i, 0\n  br i1 %first, label %show, label %comma\n\
             comma:\n  call void @dzyga_text_string(ptr %separator)\n  br label %show\n\
             show:\n  %p = getelementptr inbounds {ty}, ptr %data, i64 %i\n{show}  \
             br label %shown\n\
             shown:\n  %next = add nuw i64 %i, 1\n  br label %check\n\
             end:\n  ret void\n}}\n"
        )
        .unwrap();
        name
    }
}

/// Adds an element that is a `Bool` to the line.
fn show_bool() -> String {
    let add = add_value(Ty::Bool, "%x");
    format!("  %b = load i8, ptr %p\n  %x = trunc i8 %b to i1\n  {add}\n")
}

impl Code<'_, '_> {
    /// Everything that is done with an array.
    pub fn with_array(&mut self, target: VarId, kind: &InstrKind, span: Span) -> bool {
        match kind {
            InstrKind::Index {
                target: x, args, ..
            } => self.array_index(target, *x, args[0], span),
            InstrKind::SetIndex {
                target: x, args, ..
            } => self.set_array_index(*x, args[0], args[1], span),
            InstrKind::Array(items) => self.new_array(target, items, span),
            InstrKind::Walk { items, .. } => self.walk(target, *items),
            InstrKind::Item { items, index, .. } => self.walk_item(target, *items, *index),
            InstrKind::EndWalk => self.end_walk(),
            InstrKind::Binary { left, right, .. } => self.push(target, *left, *right, span),
            InstrKind::Method {
                receiver: array,
                name,
                ..
            }
            | InstrKind::Member {
                object: array,
                name,
                ..
            } => {
                let value = self.array_method(*array, name);
                self.store(target, self.ty(target), &value);
            }
            _ => unreachable!("only arrays get here"),
        }
        false
    }

    pub fn item_ty(&self, array: VarId) -> Ty {
        let Ty::Array(id) = self.ty(array) else {
            unreachable!("only arrays get here");
        };
        self.module.program.types.item(id)
    }

    /// A pointer to the header of this array.
    pub fn header(&mut self, id: VarId) -> String {
        match self.arrays.headers[&id] {
            Header::Param(param) => format!("%p{param}"),
            Header::Own(owner) => format!("%v{owner}"),
            Header::Moved => self.value(&format!("load ptr, ptr %a{id}")),
        }
    }

    /// One array cannot come to two parameters with `borrow` if one of them can change it. The error
    /// is at the call, like in `dzyga run`.
    pub fn check_shared(&mut self, func: FuncId, args: &[Given], span: Span) {
        let program = self.module.program;
        let function = &program.functions[func];
        for (first, second) in rivals(function) {
            if !matches!(function.vars[first].ty, Ty::Array(_))
                || !matches!(function.vars[second].ty, Ty::Array(_))
            {
                continue;
            }
            let headers = [&args[first].code, &args[second].code].map(String::clone);
            let reason = same_twice(program, func, (first, second), "the same array");
            self.check_apart(&headers, &reason, span);
        }
    }

    /// Panics if both headers are of the same array.
    pub fn check_apart(&mut self, headers: &[String; 2], reason: &str, span: Span) {
        let [a, b] = headers;
        // Variables with headers of their own: `%v1` and `%v2` are never the same place.
        if a != b && a.starts_with("%v") && b.starts_with("%v") {
            return;
        }
        let same = self.value(&format!("icmp eq ptr {a}, {b}"));
        let reason = self.module.text(&ErrorKind::Borrow.title(reason));
        self.panic_if(&same, "dzyga_panic_ready", &reason, span);
    }

    /// The type of a parameter with an array. There is no `noalias`: two `borrow` can be the same
    /// array, and the check of a call knows nothing about other ways to it. No program has become
    /// slower without it.
    pub fn borrowed_array(&self, param: VarId) -> &'static str {
        if is_read(self.function, param) {
            "ptr readonly"
        } else {
            "ptr"
        }
    }

    fn part(&mut self, header: &str, part: usize) -> String {
        self.value(&format!(
            "getelementptr inbounds %array, ptr {header}, i32 0, i32 {part}"
        ))
    }

    fn get(&mut self, header: &str, part: usize) -> String {
        let ty = if part == DATA { "ptr" } else { "i64" };
        let place = self.part(header, part);
        self.value(&format!("load {ty}, ptr {place}"))
    }

    fn set(&mut self, header: &str, part: usize, value: &str) {
        let ty = if part == DATA { "ptr" } else { "i64" };
        let place = self.part(header, part);
        self.line(&format!("store {ty} {value}, ptr {place}"));
    }

    /// Frees what the header has. It can be empty.
    fn free(&mut self, header: &str) {
        let data = self.get(header, DATA);
        self.line(&format!("call void @free(ptr {data})"));
    }

    /// Places on the stack for headers and texts, all of them are empty at first.
    pub fn array_rooms(&mut self) {
        for id in self.arrays.owners.clone() {
            self.place_for(&format!("%v{id}"), self.ty(id));
            self.frame = self.frame.saturating_add(HEADER);
            self.line(&format!("store %array zeroinitializer, ptr %v{id}"));
            if self.arrays.headers[&id] == Header::Moved {
                writeln!(self.rooms, "  %a{id} = alloca ptr").unwrap();
                self.frame = self.frame.saturating_add(8);
                self.line(&format!("store ptr %v{id}, ptr %a{id}"));
            }
        }
        for id in self.arrays.texts.clone() {
            writeln!(self.rooms, "  %v{id} = alloca ptr").unwrap();
            self.frame = self.frame.saturating_add(8);
            self.line(&format!("store ptr null, ptr %v{id}"));
        }
        let steps = self.arrays.steps.iter();
        let elements = steps.filter(|(_, step)| matches!(step, Step::Element { .. }));
        let mut elements: Vec<VarId> = elements.map(|(id, _)| *id).collect();
        elements.sort_unstable();
        for id in elements {
            writeln!(self.rooms, "  %i{id} = alloca i64").unwrap();
            self.frame = self.frame.saturating_add(8);
        }
        for param in self.arrays.walked.clone() {
            let walks = self.get(&format!("%p{param}"), WALKS);
            self.line(&format!("%w{param} = add i64 {walks}, 0"));
        }
    }

    /// Everything that remains to be done before a `return`. The result is not in an array any more.
    fn leave(&mut self) {
        for id in self.arrays.owners.clone() {
            self.free(&format!("%v{id}"));
        }
        for id in self.arrays.texts.clone() {
            let text = self.value(&format!("load ptr, ptr %v{id}"));
            self.line(&format!("call void @dzyga_text_drop(ptr {text})"));
        }
        for param in self.arrays.walked.clone() {
            self.set(&format!("%p{param}"), WALKS, &format!("%w{param}"));
        }
    }

    /// `return` in a function with arrays: all of them end in the same block, it goes last.
    pub fn return_through_end(&mut self, value: VarId) -> bool {
        if !self.arrays.has_end() {
            return false;
        }
        match self.function.result {
            Ty::Nil => {}
            ty if in_memory(ty) => {
                let to = if self.module.is_big(ty) {
                    "%r"
                } else {
                    "%result"
                };
                let from = self.given(value, ty).code;
                self.copy_memory(ty, &from, to);
            }
            ty => {
                let value = self.load(value);
                self.line(&format!("store {} {value}, ptr %result", llvm(ty)));
            }
        }
        self.line("br label %leave");
        true
    }

    /// The block where every `return` goes.
    pub fn array_end(&mut self) {
        let returns = self.function.blocks.iter();
        let mut returns = returns.filter(|block| matches!(block.end, End::Return(_)));
        if !self.arrays.has_end() || returns.next().is_none() {
            return;
        }
        writeln!(self.text, "leave:").unwrap();
        self.known.clear();
        self.leave();
        let result = self.function.result;
        if result == Ty::Nil || self.module.is_big(result) {
            self.leave_frame();
            return self.line("ret void");
        }
        let ty = llvm(result);
        self.place_for("%result", result);
        self.count(result);
        let value = if in_memory(result) {
            self.small_value(result, "%result")
        } else {
            self.value(&format!("load {ty}, ptr %result"))
        };
        self.leave_frame();
        self.line(&format!("ret {ty} {value}"));
    }

    // Values

    /// `[a, b]`.
    fn new_array(&mut self, target: VarId, items: &[VarId], span: Span) {
        let item = self.item_ty(target);
        let count = items.len();
        let mut data = "null".to_string();
        if count > 0 {
            self.flush();
            data = self.grow("null", &count.to_string(), item, span);
            for (i, value) in items.iter().enumerate() {
                let place = self.value(&format!(
                    "getelementptr inbounds {}, ptr {data}, i64 {i}",
                    stored(item)
                ));
                self.write_new_item(item, *value, &place);
            }
        }
        let header = format!("%v{target}");
        self.free(&header);
        self.set(&header, DATA, &data);
        self.set(&header, SIZE, &count.to_string());
        self.set(&header, ROOM, &count.to_string());
        self.set(&header, WALKS, "0");
        self.line(&format!("store ptr {header}, ptr %a{target}"));
    }

    /// The header of a new array that has nothing yet.
    pub fn empty_array(&mut self, target: VarId) -> String {
        let header = format!("%v{target}");
        self.free(&header);
        self.line(&format!("store %array zeroinitializer, ptr {header}"));
        self.line(&format!("store ptr {header}, ptr %a{target}"));
        header
    }

    /// The same elements in a place for `room` of them.
    fn grow(&mut self, data: &str, room: &str, item: Ty, span: Span) -> String {
        let site = self.module.site(span);
        self.value(&format!(
            "call ptr @dzyga_grow({site}, ptr {data}, i64 {room}, i64 {})",
            element_size(item)
        ))
    }

    /// `Copy` and `Move`: a new array moves, for the others we only remember where the header is.
    pub fn move_array(&mut self, from: VarId, target: VarId) {
        let own = format!("%v{target}");
        match (self.arrays.headers[&from], self.arrays.headers[&target]) {
            // A variable of the program takes a new array.
            (Header::Moved, Header::Own(owner)) if owner == target => {
                let old = self.header(from);
                self.move_header(&old, &own);
                self.line(&format!("store ptr {own}, ptr %a{from}"));
            }
            (Header::Moved, Header::Moved) => {
                let old = self.header(from);
                let is_own = self.value(&format!("icmp eq ptr {old}, %v{from}"));
                let (moves, stays, end) = (self.name(), self.name(), self.name());
                self.line(&format!("br i1 {is_own}, label %l{moves}, label %l{stays}"));
                writeln!(self.text, "l{moves}:").unwrap();
                self.move_header(&old, &own);
                self.line(&format!("store ptr {own}, ptr %a{from}"));
                self.line(&format!("store ptr {own}, ptr %a{target}"));
                self.line(&format!("br label %l{end}"));
                // The array already has a name: `if` with `items = [1]` at the end of a branch.
                writeln!(self.text, "l{stays}:").unwrap();
                self.line(&format!("store ptr {old}, ptr %a{target}"));
                self.line(&format!("br label %l{end}"));
                writeln!(self.text, "l{end}:").unwrap();
            }
            (_, Header::Moved) => {
                let header = self.header(from);
                self.line(&format!("store ptr {header}, ptr %a{target}"));
            }
            // The variable always means the same header as `from`.
            _ => {}
        }
    }

    /// The array leaves a variable that nobody needs any more.
    pub fn take_array(&mut self, target: VarId, from: VarId) {
        let (from, own) = (self.header(from), format!("%v{target}"));
        self.move_header(&from, &own);
        self.line(&format!("store ptr {own}, ptr %a{target}"));
    }

    /// Two arguments of a call: where the elements are and how many there are.
    pub fn elements(&mut self, array: VarId) -> String {
        let header = self.header(array);
        let (data, size) = (self.get(&header, DATA), self.get(&header, SIZE));
        format!("ptr {data}, i64 {size}")
    }

    fn move_header(&mut self, from: &str, to: &str) {
        let value = self.value(&format!("load %array, ptr {from}"));
        // If this were the same header, it would become empty, but would not be freed twice.
        self.line(&format!("store %array zeroinitializer, ptr {from}"));
        self.free(to);
        self.line(&format!("store %array {value}, ptr {to}"));
    }

    // Elements

    fn read_item(&mut self, target: VarId, item: Ty, place: &str) {
        if item == Ty::Bool {
            let byte = self.value(&format!("load i8, ptr {place}"));
            let value = self.value(&format!("trunc i8 {byte} to i1"));
            return self.store(target, item, &value);
        }
        self.read(target, item, place);
    }

    fn write_item(&mut self, item: Ty, value: VarId, place: &str) {
        if item == Ty::Bool {
            let value = self.load(value);
            let byte = self.value(&format!("zext i1 {value} to i8"));
            return self.line(&format!("store i8 {byte}, ptr {place}"));
        }
        self.write_value(value, item, place);
    }

    /// Writes an element to memory where nobody has written anything yet.
    fn write_new_item(&mut self, item: Ty, value: VarId, place: &str) {
        if in_memory(item) && self.module.has_references(item) {
            // Not everything is always written, and the GC looks at all of it.
            self.line(&zero(&llvm(item), place));
        }
        self.write_item(item, value, place);
    }

    /// The place of an element that certainly exists.
    fn item_place(&mut self, header: &str, item: Ty, index: &str) -> String {
        let data = self.get(header, DATA);
        let ty = stored(item);
        self.value(&format!(
            "getelementptr inbounds {ty}, ptr {data}, i64 {index}"
        ))
    }

    fn check_index(&mut self, header: &str, index: &str, span: Span) {
        let size = self.get(header, SIZE);
        let outside = self.value(&format!("icmp uge i64 {index}, {size}"));
        let args = format!("i64 {index}, i64 {size}");
        self.panic_if(&outside, "dzyga_panic_index", &args, span);
    }

    /// `items[i]`, both for a value and for a place before a dot.
    fn array_index(&mut self, target: VarId, array: VarId, index: VarId, span: Span) {
        let header = self.header(array);
        let index = self.load(index);
        self.check_index(&header, &index, span);
        if self.arrays.is_step(target) {
            return self.line(&format!("store i64 {index}, ptr %i{target}"));
        }
        let item = self.item_ty(array);
        let place = self.item_place(&header, item, &index);
        self.read_item(target, item, &place);
    }

    /// `items[i] = value`.
    fn set_array_index(&mut self, array: VarId, index: VarId, value: VarId, span: Span) {
        let header = self.header(array);
        let index = self.load(index);
        self.check_index(&header, &index, span);
        let item = self.item_ty(array);
        let place = self.item_place(&header, item, &index);
        self.write_item(item, value, &place);
    }

    /// `items << value`.
    fn push(&mut self, target: VarId, array: VarId, value: VarId, span: Span) {
        let header = self.header(array);
        let item = self.item_ty(array);
        let walks = self.get(&header, WALKS);
        let walked = self.value(&format!("icmp ne i64 {walks}, 0"));
        let reason = self
            .module
            .text(&ErrorKind::ChangedWhileRead.title(PUSH_IN_WALK));
        self.panic_if(&walked, "dzyga_panic_ready", &reason, span);

        let size = self.get(&header, SIZE);
        let room = self.get(&header, ROOM);
        let full = self.value(&format!("icmp eq i64 {size}, {room}"));
        let (more, ready) = (self.name(), self.name());
        self.line(&format!(
            "br i1 {full}, label %l{more}, label %l{ready}, !prof !0"
        ));
        writeln!(self.text, "l{more}:").unwrap();
        let double = self.value(&format!("shl i64 {room}, 1"));
        let next = self.value(&format!("call i64 @llvm.umax.i64(i64 {double}, i64 4)"));
        let data = self.get(&header, DATA);
        let data = self.grow(&data, &next, item, span);
        self.set(&header, DATA, &data);
        self.set(&header, ROOM, &next);
        self.line(&format!("br label %l{ready}"));
        writeln!(self.text, "l{ready}:").unwrap();

        let place = self.item_place(&header, item, &size);
        self.write_new_item(item, value, &place);
        let next = self.value(&format!("add nuw i64 {size}, 1"));
        self.set(&header, SIZE, &next);
        if self.arrays.headers[&target] == Header::Moved {
            self.line(&format!("store ptr {header}, ptr %a{target}"));
        }
    }

    /// `size` and `empty?`.
    fn array_method(&mut self, array: VarId, name: &str) -> String {
        let header = self.header(array);
        let size = self.get(&header, SIZE);
        match name {
            "size" => size,
            "empty?" => self.value(&format!("icmp eq i64 {size}, 0")),
            _ => unreachable!("`check` does not let it through"),
        }
    }

    /// The place of a struct in an array as it is now.
    pub fn step(&mut self, id: VarId) -> String {
        match self.arrays.steps[&id] {
            Step::Element { array } => {
                let header = self.header(array);
                let index = self.value(&format!("load i64, ptr %i{id}"));
                let item = self.item_ty(array);
                self.item_place(&header, item, &index)
            }
            Step::Field {
                object,
                class,
                field,
            } => {
                let object = self.step(object);
                self.field_of(class, &object, field)
            }
        }
    }

    // `for`

    /// Nobody can add elements to a parameter with `borrow`, so its `for`s are not counted.
    fn is_counted(&self, array: VarId) -> bool {
        match self.arrays.headers[&array] {
            Header::Param(param) => !is_read(self.function, param),
            _ => true,
        }
    }

    fn walk(&mut self, target: VarId, array: VarId) {
        let header = self.header(array);
        if self.is_counted(array) {
            let walks = self.get(&header, WALKS);
            let walks = self.value(&format!("add i64 {walks}, 1"));
            self.set(&header, WALKS, &walks);
        }
        let size = self.get(&header, SIZE);
        self.store(target, Ty::Int, &size);
    }

    fn end_walk(&mut self) {
        // `for` over a range counts nothing.
        let Some(array) = self.arrays.walks.get(&self.place).copied() else {
            return;
        };
        if self.is_counted(array) {
            let header = self.header(array);
            let walks = self.get(&header, WALKS);
            let walks = self.value(&format!("sub i64 {walks}, 1"));
            self.set(&header, WALKS, &walks);
        }
    }

    /// The next element for the variable of `for`. The size cannot change, so there is no check.
    fn walk_item(&mut self, target: VarId, array: VarId, index: VarId) {
        let header = self.header(array);
        let index = self.load(index);
        let item = self.item_ty(array);
        let place = self.item_place(&header, item, &index);
        self.read_item(target, item, &place);
    }

    // Texts

    /// The text of the array as it is now: elements can change before the text is printed.
    pub fn array_text(&mut self, target: VarId, array: VarId, span: Span) {
        self.flush();
        self.show_elements(array, span);
        // The text of the previous pass, if nobody has printed it.
        let old = self.value(&format!("load ptr, ptr %v{target}"));
        self.line(&format!("call void @dzyga_text_drop(ptr {old})"));
        let text = self.value("call ptr @dzyga_text_save()");
        self.line(&format!("store ptr {text}, ptr %v{target}"));
    }

    /// Adds the array to the line.
    pub fn show_elements(&mut self, array: VarId, span: Span) {
        let elements = self.elements(array);
        let args = self.show_args(self.ty(array), span);
        let show = self.module.show_array(self.item_ty(array));
        self.line(&format!("call void {show}({args}{elements})"));
    }

    /// Adds a text that is ready to the line and frees it.
    pub fn add_array_text(&mut self, id: VarId) {
        let text = self.value(&format!("load ptr, ptr %v{id}"));
        self.line(&format!("store ptr null, ptr %v{id}"));
        self.line(&format!("call void @dzyga_text_saved(ptr {text})"));
    }
}

/// Adds the ways to structs in arrays to the other places.
pub fn places(module: &Module, function: &Function, layout: &Layout) -> HashSet<VarId> {
    let origins = Origins::new(module.program, function);
    let vars = 0..function.vars.len();
    vars.filter(|id| origins.is_place(*id) || layout.is_step(*id))
        .collect()
}
