//! An array is a header: where the elements lie, how many there are, how many fit and how many
//! `for`s go over them now. The elements lie in memory in a row.
//!
//! If only one function needs the array, the header is on its stack, see `arrays::on_stack`. The
//! header of an array that has no name yet moves to the variable it is assigned to, so there is
//! exactly one header. A function frees everything its headers have when it ends. After a `panic`
//! nobody frees anything.
//!
//! All other arrays are objects of the heap: the header lies there, the variable has its address,
//! and the GC frees both the header and the elements. A parameter with `borrow` gets the address of
//! a header and does not know where it lies.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use dzyga_ir::borrow::{rivals, same_twice};
use dzyga_ir::changes::{Place, ended_walks, open_walks};
use dzyga_ir::{
    BinaryOp, BlockId, Borrow, ClassId, End, FieldId, FuncId, Function, Instr, InstrKind, Spread,
    Ty, Use, VarId,
};
use dzyga_runtime::PUSH_IN_WALK;
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_syntax::Span;

use super::heap::{Spot, bytes, zero};
use super::parts::{add_value, in_memory, is_empty};
use super::structs::{Given, Passing};
use super::{Code, Module, llvm};
use crate::structs::{Origins, inner, method};

/// Bytes in a header.
const HEADER: u64 = 48;

// The first part is the word of the GC, and the last one is the heap. Both are zero on the stack.
pub const DATA: usize = 1;
pub const SIZE: usize = 2;
const ROOM: usize = 3;
const WALKS: usize = 4;

/// The beginning of a function that goes over an array: `%x` is its header.
const ELEMENTS: &str = "  \
    %datap = getelementptr inbounds %array, ptr %x, i32 0, i32 1\n  \
    %data = load ptr, ptr %datap\n  \
    %sizep = getelementptr inbounds %array, ptr %x, i32 0, i32 2\n  \
    %size = load i64, ptr %sizep\n";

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
    /// The number of the element is in `%i` of the variable, it has been checked. The array is in
    /// `%h` if it lies in the heap: its variable can get another one.
    Element { array: VarId },
    Field {
        object: VarId,
        class: ClassId,
        field: FieldId,
    },
    /// The same place under another name.
    Same(VarId),
    /// `self` of the function, see `Passing::Moving`.
    Own,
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
    /// Arrays of the heap that a `return` in this block leaves in the middle of a `for`.
    left: HashMap<BlockId, Vec<VarId>>,
}

impl Layout {
    pub fn new(module: &mut Module, id: FuncId) -> Self {
        let function = &module.program.functions[id];
        let own = &module.own[&id];
        let mut layout = Self::default();
        let mut made: HashMap<VarId, Vec<&Instr>> = HashMap::new();
        for instr in function.blocks.iter().flat_map(|block| &block.instrs) {
            made.entry(instr.target).or_default().push(instr);
        }
        for (id, var) in function.vars.iter().enumerate() {
            match var.ty {
                Ty::Array(_) if !own.contains(&id) => {
                    if function.borrows.iter().any(|(param, _)| *param == id) {
                        layout.headers.insert(id, Header::Param(id));
                    }
                }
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
        let own_self = function.params > 0 && module.passing(id, 0) == Passing::Moving;
        if own_self {
            layout.steps.insert(0, Step::Own);
        }
        // A field stays only if it leads to an element.
        let ids: Vec<VarId> = layout.steps.keys().copied().collect();
        let in_array: HashSet<VarId> = ids.into_iter().filter(|id| layout.leads(*id)).collect();
        layout.steps.retain(|id, _| in_array.contains(id));

        for (end, (block, i)) in ended_walks(function) {
            if let InstrKind::Walk { items, .. } = &function.blocks[block].instrs[i].kind
                && let Ty::Array(_) = function.vars[*items].ty
            {
                layout.walks.insert(end, *items);
            }
        }
        for instr in function.blocks.iter().flat_map(|block| &block.instrs) {
            match inner(&instr.kind) {
                InstrKind::Walk { items, .. } => {
                    if let Some(Header::Param(param)) = layout.headers.get(items)
                        && layout.is_counted(module, id, *items)
                        && !layout.walked.contains(param)
                    {
                        layout.walked.push(*param);
                    }
                }
                InstrKind::Text(value)
                    if module.lazy[&id].contains(&instr.target)
                        && module.traits(function.vars[*value].ty).is_shared =>
                {
                    layout.texts.push(instr.target);
                }
                _ => {}
            }
        }
        layout.find_left(module, id);
        layout
    }

    fn find_left(&mut self, module: &Module, id: FuncId) {
        let function = &module.program.functions[id];
        let open = open_walks(function);
        for (block, before) in
            function
                .blocks
                .iter()
                .zip(open)
                .enumerate()
                .filter_map(|(id, (block, before))| match block.end {
                    End::Return(_) => Some(((id, block), before)),
                    _ => None,
                })
        {
            let (number, block) = block;
            let mut walks = before;
            for (i, instr) in block.instrs.iter().enumerate() {
                match inner(&instr.kind) {
                    InstrKind::Walk { .. } => walks.push((number, i)),
                    InstrKind::EndWalk => _ = walks.pop(),
                    _ => {}
                }
            }
            let arrays = walks.into_iter().filter_map(|(block, i)| {
                let InstrKind::Walk { items, .. } = &function.blocks[block].instrs[i].kind else {
                    return None;
                };
                let is_left = matches!(function.vars[*items].ty, Ty::Array(_))
                    && !self.has_header(*items)
                    && self.is_counted(module, id, *items);
                is_left.then_some(*items)
            });
            let arrays: Vec<VarId> = arrays.collect();
            if !arrays.is_empty() {
                self.left.insert(number, arrays);
            }
        }
    }

    /// Whether the header of this array is on the stack here or in a parameter with `borrow`.
    pub fn has_header(&self, id: VarId) -> bool {
        self.headers.contains_key(&id)
    }

    /// Whether `array_rooms` makes the place of this variable, or it needs none.
    pub fn has_room(&self, id: VarId) -> bool {
        self.has_header(id) || self.texts.contains(&id)
    }

    /// Whether a `for` over this array must be counted. If nobody can add elements while the
    /// function runs, it is not.
    fn is_counted(&self, module: &Module, func: FuncId, array: VarId) -> bool {
        if matches!(
            self.headers.get(&array),
            Some(Header::Own(_) | Header::Moved)
        ) {
            return true;
        }
        let Ty::Array(id) = module.program.functions[func].vars[array].ty else {
            return false;
        };
        module.touched.grows(func, module.program.types.item(id))
    }

    fn leads(&self, mut id: VarId) -> bool {
        loop {
            match self.steps.get(&id) {
                Some(Step::Element { .. } | Step::Own) => return true,
                Some(Step::Same(from)) => id = *from,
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
            InstrKind::Copy(from) => Some(Step::Same(*from)),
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
pub fn stored(ty: Ty) -> String {
    match ty {
        Ty::Bool => "i8".into(),
        // `[]`: there is nothing to look at.
        Ty::Never | Ty::Nil => "i8".into(),
        ty => llvm(ty).into(),
    }
}

/// The size of an element in bytes as a constant.
fn element_size(ty: Ty) -> String {
    bytes(&stored(ty))
}

impl Module<'_> {
    /// The function that adds an array with such elements to the line being put together.
    pub fn show_array(&mut self, item: Ty) -> String {
        let (open, comma, close) = (self.text("["), self.text(", "), self.text("]"));
        let ty = stored(item);
        let show = match item {
            Ty::Bool => show_bool(),
            _ => self.show_part(item, "%p", "%v"),
        };
        let start = self.go_inside(true) + &self.check_shown("arrays", "");
        format!(
            "{start}{ELEMENTS}  call void @dzyga_text({open})\n  br label %start\n\
             start:\n  br label %check\n\
             check:\n  %i = phi i64 [ 0, %start ], [ %next, %show ]\n  \
             %more = icmp ult i64 %i, %size\n  br i1 %more, label %pass, label %end\n\
             pass:\n  %first = icmp eq i64 %i, 0\n  br i1 %first, label %show, label %comma\n\
             comma:\n  call void @dzyga_text({comma})\n  br label %show\n\
             show:\n  %p = getelementptr inbounds {ty}, ptr %data, i64 %i\n{show}  \
             %next = add nuw i64 %i, 1\n  br label %check\n\
             end:\n  call void @dzyga_text({close})\n  ret void\n"
        )
    }

    /// The same for `join`: elements look as in `#{}`, and there are no brackets.
    pub fn join_array(&mut self, array: Ty) -> String {
        let Ty::Array(id) = array else {
            unreachable!("only arrays get here");
        };
        let name = format!("@joinarray{id}{}", self.suffix());
        if !self.shown.insert(name.clone()) {
            return name;
        }
        let item = self.program.types.item(id);
        let ty = stored(item);
        let show = match item {
            Ty::Bool => show_bool(),
            Ty::Symbol => "  %v = load i64, ptr %p\n  call void @text_symbol(i64 %v)\n".into(),
            Ty::Text => "  %v = load ptr, ptr %p\n  call void @dzyga_text_string(ptr %v)\n".into(),
            Ty::Optional(_) => self.show_there(item, "%p"),
            Ty::Array(_) => self.join_inside(),
            _ => self.show_wrapped(item, "%p", ""),
        };
        let [params, _] = self.show_context(array);
        // Each element is a text of its own, so the count of nested values begins anew.
        let start = self.go_inside(false);
        write!(
            self.helpers,
            "define internal void {name}({params}ptr %x, ptr %separator) nounwind noinline {{\n\
             {start}{ELEMENTS}  br label %start\n\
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
    let add = add_value(Ty::Bool, "%v");
    format!("  %b = load i8, ptr %p\n  %v = trunc i8 %b to i1\n  {add}\n")
}

impl Code<'_, '_> {
    /// Everything that is done with an array.
    pub fn with_array(&mut self, target: VarId, kind: &InstrKind, span: Span) -> bool {
        match kind {
            InstrKind::Index {
                target: x, args, ..
            } if self.ty(args[0]) == Ty::Range => self.slice(target, *x, args[0], span),
            InstrKind::Index {
                target: x, args, ..
            } => self.array_index(target, *x, args[0], span),
            InstrKind::SetIndex {
                target: x, args, ..
            } => self.set_array_index(*x, args[0], args[1], span),
            InstrKind::Array(items) if self.arrays.has_header(target) => {
                self.new_array(target, items, span);
            }
            InstrKind::Array(items) => {
                let header = self.heap_array(target);
                self.write_items(&header, self.item_ty(target), items, span);
            }
            InstrKind::Join(arrays) => {
                let header = self.heap_array(target);
                for array in arrays {
                    self.add_all(&header, self.item_ty(target), *array, false, span);
                }
            }
            InstrKind::Elements(from) | InstrKind::Splat(from) => {
                let header = self.heap_array(target);
                let is_call = matches!(kind, InstrKind::Splat(_));
                self.add_all(&header, self.item_ty(target), *from, is_call, span);
            }
            InstrKind::Spread(spread) => self.spread(target, spread, span),
            InstrKind::CheckParts { value, count } => {
                let (header, site) = (self.header(*value), self.site_of(span));
                let size = self.get(&header, SIZE);
                self.flush();
                self.line(&format!(
                    "call void @dzyga_check_parts({site}, i64 {count}, i64 {size})"
                ));
            }
            InstrKind::Part {
                value,
                index,
                from_end,
            } => {
                let header = self.header(*value);
                let mut index = index.to_string();
                if *from_end {
                    let size = self.get(&header, SIZE);
                    let last = self.value(&format!("sub i64 {size}, 1"));
                    index = self.value(&format!("sub i64 {last}, {index}"));
                }
                let item = self.item_ty(*value);
                let place = self.item_place(&header, item, &index);
                self.read_item(target, item, &place);
            }
            InstrKind::Rest {
                value,
                before,
                after,
            } => self.rest(target, *value, (*before, *after), span),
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
                if matches!(&**name, "first" | "last") {
                    self.edge_item(target, *array, &**name == "last");
                    return false;
                }
                if &**name == "last!" {
                    self.last_item(target, *array, name, span);
                    return false;
                }
                let value = self.array_method(*array, name);
                self.store(target, self.ty(target), &value);
            }
            _ => unreachable!("only arrays get here"),
        }
        false
    }

    pub fn item_ty(&self, array: VarId) -> Ty {
        let Ty::Array(id) = self.module.bare(self.ty(array)) else {
            unreachable!("only arrays get here");
        };
        self.module.program.types.item(id)
    }

    /// A pointer to the header of this array.
    pub fn header(&mut self, id: VarId) -> String {
        match self.arrays.headers.get(&id).copied() {
            Some(Header::Param(param)) => format!("%p{param}"),
            Some(Header::Own(owner)) => format!("%v{owner}"),
            Some(Header::Moved) => self.value(&format!("load ptr, ptr %a{id}")),
            None => self.load(id),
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
        // Both headers are on the stack here, and an array there has only one.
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
        let is_read = self.function.borrows.contains(&(param, Borrow::Read));
        if is_read && !self.arrays.is_counted(self.module, self.id, param) {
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
            self.place(&format!("%v{id}"), Spot::Header(self.item_ty(id)));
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
        let elements = steps.filter_map(|(id, step)| match step {
            Step::Element { array } => Some((*id, *array)),
            _ => None,
        });
        let mut elements: Vec<(VarId, VarId)> = elements.collect();
        elements.sort_unstable();
        for (id, array) in elements {
            writeln!(self.rooms, "  %i{id} = alloca i64").unwrap();
            self.frame = self.frame.saturating_add(8);
            if !self.arrays.has_header(array) {
                self.place_for(&format!("%h{id}"), self.ty(array));
                self.frame = self.frame.saturating_add(8);
            }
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

    /// A new array in the heap. It is in the variable at once: the GC must know about it.
    fn heap_array(&mut self, target: VarId) -> String {
        self.flush();
        let header = self.heap_array_of(self.item_ty(target));
        self.store(target, self.ty(target), &header);
        header
    }

    fn heap_array_of(&mut self, item: Ty) -> String {
        let (heap, shape) = (self.heap(), self.module.array_shape(item));
        self.value(&format!("call ptr @dzyga_array({heap}{shape})"))
    }

    /// Makes a place for `room` elements in an array that can lie in the heap.
    fn grow_shared(&mut self, header: &str, room: &str, item: Ty, span: Span) {
        let (site, shape) = (self.site_of(span), self.module.array_shape(item));
        self.line(&format!(
            "call void @dzyga_array_grow({site}, ptr {header}, i64 {room}, {shape})"
        ));
    }

    /// Writes these values to a new array.
    fn write_items(&mut self, header: &str, item: Ty, items: &[VarId], span: Span) {
        let count = items.len().to_string();
        if items.is_empty() {
            return;
        }
        self.grow_shared(header, &count, item, span);
        for (i, value) in items.iter().enumerate() {
            let place = self.item_place(header, item, &i.to_string());
            self.write_new_item(item, *value, &place);
        }
        // The GC does not look at the elements before this.
        self.set(header, SIZE, &count);
    }

    /// Adds everything that `*from` gives to an array that is still new.
    fn add_all(&mut self, header: &str, item: Ty, from: VarId, is_call: bool, span: Span) {
        let site = self.site_of(span);
        match self.ty(from) {
            Ty::Array(_) => {
                let (other, own) = (self.header(from), self.item_ty(from));
                if is_call {
                    let size = self.get(&other, SIZE);
                    self.line(&format!(
                        "call void @dzyga_check_spread({site}, i64 {size})"
                    ));
                }
                self.add_items(header, item, &other, own, span);
            }
            Ty::Range => {
                let range = self.range_args(from);
                let mut array = header.to_string();
                if item != Ty::Int {
                    array = self.heap_array_of(Ty::Int);
                    let ty = self.module.program.types.array(Ty::Int);
                    let room = self.room(ty);
                    self.line(&format!("store ptr {array}, ptr {room}"));
                }
                self.line(&format!(
                    "call void @dzyga_array_numbers({site}, ptr {array}, {range}, \
                     i1 zeroext {is_call})"
                ));
                if item != Ty::Int {
                    self.add_items(header, item, &array, Ty::Int, span);
                }
            }
            ty @ Ty::Tuple(_) => {
                let count = self.module.fields(ty).len();
                self.add_parts(header, item, from, (0, count), span);
            }
            _ => {}
        }
    }

    /// Adds the elements of `from`, they have the type `own` there.
    fn add_items(&mut self, header: &str, item: Ty, from: &str, own: Ty, span: Span) {
        if own == Ty::Never {
            return;
        }
        if own == item {
            let (site, shape) = (self.site_of(span), self.module.array_shape(item));
            return self.line(&format!(
                "call void @dzyga_array_add({site}, ptr {header}, ptr {from}, {shape})"
            ));
        }
        let index = format!("%n{}", self.name());
        writeln!(self.rooms, "  {index} = alloca i64").unwrap();
        self.frame = self.frame.saturating_add(8);
        let size = self.get(from, SIZE);
        let room = self.value(&format!("call i64 @llvm.umax.i64(i64 {size}, i64 1)"));
        self.grow_shared(header, &room, item, span);
        self.line(&format!("store i64 0, ptr {index}"));
        let (check, pass, end) = (self.name(), self.name(), self.name());
        self.line(&format!("br label %l{check}"));
        writeln!(self.text, "l{check}:").unwrap();
        let i = self.value(&format!("load i64, ptr {index}"));
        let more = self.value(&format!("icmp ult i64 {i}, {size}"));
        self.line(&format!("br i1 {more}, label %l{pass}, label %l{end}"));
        writeln!(self.text, "l{pass}:").unwrap();
        let source = self.item_place(from, own, &i);
        let place = self.item_place(header, item, &i);
        self.convert_new_item(own, &source, item, &place);
        let next = self.value(&format!("add nuw i64 {i}, 1"));
        self.line(&format!("store i64 {next}, ptr {index}"));
        self.line(&format!("br label %l{check}"));
        writeln!(self.text, "l{end}:").unwrap();
        self.set(header, SIZE, &size);
    }

    /// Writes the parts `from..to` of a tuple to a new array.
    fn add_parts(
        &mut self,
        header: &str,
        item: Ty,
        tuple: VarId,
        (from, to): (usize, usize),
        span: Span,
    ) {
        if from >= to {
            return;
        }
        let whole = self.module.bare(self.stored[tuple]);
        let (fields, pointer) = (self.module.fields(whole), self.pointer(tuple));
        let count = (to - from).to_string();
        self.grow_shared(header, &count, item, span);
        for (i, part) in (from..to).enumerate() {
            let source = self.part_of(whole, &pointer, part);
            let place = self.item_place(header, item, &i.to_string());
            self.convert_new_item(fields[part], &source, item, &place);
        }
        self.set(header, SIZE, &count);
    }

    fn convert_new_item(&mut self, from: Ty, source: &str, item: Ty, place: &str) {
        if in_memory(item) && self.module.has_references(item) {
            self.line(&zero(&llvm(item), place));
        }
        self.convert(from, source, item, place);
    }

    /// `puts(*items, a)`: all arguments in one array.
    fn spread(&mut self, target: VarId, spread: &Spread, span: Span) {
        let header = self.heap_array(target);
        let item = self.item_ty(target);
        let mut size = (spread.args.len() - spread.splats.len()).to_string();
        for i in &spread.splats {
            let part = self.header(spread.args[*i]);
            let part = self.get(&part, SIZE);
            size = self.value(&format!("add i64 {size}, {part}"));
        }
        let site = self.site_of(span);
        self.line(&format!(
            "call void @dzyga_check_spread({site}, i64 {size})"
        ));
        for (i, arg) in spread.args.iter().enumerate() {
            if spread.splats.contains(&i) {
                self.add_all(&header, item, *arg, false, span);
                continue;
            }
            let size = self.get(&header, SIZE);
            let next = self.value(&format!("add nuw i64 {size}, 1"));
            self.make_room(&header, &size, item, span);
            let place = self.item_place(&header, item, &size);
            self.write_new_item(item, *arg, &place);
            self.set(&header, SIZE, &next);
        }
    }

    /// `items[1..]`
    fn slice(&mut self, target: VarId, array: VarId, range: VarId, span: Span) {
        self.flush();
        let (from, range) = (self.header(array), self.range_args(range));
        let (heap, site) = (self.heap(), self.site_of(span));
        let shape = self.module.array_shape(self.item_ty(array));
        let value = self.value(&format!(
            "call ptr @dzyga_array_slice({heap}{site}, {shape}, ptr {from}, {range})"
        ));
        self.store(target, self.ty(target), &value);
    }

    /// `*rest` on the left of `=`.
    fn rest(&mut self, target: VarId, value: VarId, (before, after): (usize, usize), span: Span) {
        if let ty @ Ty::Tuple(_) = self.module.bare(self.stored[value]) {
            let count = self.module.fields(ty).len();
            let header = self.heap_array(target);
            let parts = (before, count.saturating_sub(after));
            return self.add_parts(&header, self.item_ty(target), value, parts, span);
        }
        self.flush();
        let (from, shape) = (
            self.header(value),
            self.module.array_shape(self.item_ty(value)),
        );
        let (heap, site) = (self.heap(), self.site_of(span));
        let value = self.value(&format!(
            "call ptr @dzyga_array_rest({heap}{site}, {shape}, ptr {from}, i64 {before}, i64 {after})"
        ));
        self.store(target, self.ty(target), &value);
    }

    /// The header of a new array that has nothing yet.
    pub fn empty_array(&mut self, target: VarId) -> String {
        if !self.arrays.has_header(target) {
            return self.heap_array(target);
        }
        let header = format!("%v{target}");
        self.free(&header);
        self.line(&format!("store %array zeroinitializer, ptr {header}"));
        self.line(&format!("store ptr {header}, ptr %a{target}"));
        header
    }

    /// The same elements in a place for `room` of them.
    fn grow(&mut self, data: &str, room: &str, item: Ty, span: Span) -> String {
        let site = self.site_of(span);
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

    // Reading and writing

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
        // `puts(*[])`: there is nothing to read, and this code never runs.
        if item == Ty::Never {
            return;
        }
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
            if !self.arrays.has_header(array) {
                self.line(&format!("store ptr {header}, ptr %h{target}"));
            }
            return self.line(&format!("store i64 {index}, ptr %i{target}"));
        }
        let item = self.item_ty(array);
        if is_empty(item) {
            // Nothing can be there, so the check above has ended the program.
            return;
        }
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
        if matches!(
            self.arrays.headers.get(&array),
            Some(Header::Own(_) | Header::Moved)
        ) {
            self.make_own_room(&header, &size, item, span);
        } else {
            self.make_room(&header, &size, item, span);
        }
        let place = self.item_place(&header, item, &size);
        self.write_new_item(item, value, &place);
        let next = self.value(&format!("add nuw i64 {size}, 1"));
        self.set(&header, SIZE, &next);
        match self.arrays.headers.get(&target) {
            Some(Header::Moved) => self.line(&format!("store ptr {header}, ptr %a{target}")),
            Some(_) => {}
            None => self.store(target, self.ty(target), &header),
        }
    }

    /// Makes a place for one more element, `size` is how many there are.
    fn make_room(&mut self, header: &str, size: &str, item: Ty, span: Span) {
        let end = self.start_growing(header, size);
        let next = self.next_room(header);
        self.grow_shared(header, &next, item, span);
        self.end_growing(end);
    }

    /// The same for an array on the stack here: the runtime does not get its header, so `clang` can
    /// keep it in registers.
    fn make_own_room(&mut self, header: &str, size: &str, item: Ty, span: Span) {
        let end = self.start_growing(header, size);
        let next = self.next_room(header);
        let data = self.get(header, DATA);
        let data = self.grow(&data, &next, item, span);
        self.set(header, DATA, &data);
        self.set(header, ROOM, &next);
        self.end_growing(end);
    }

    /// Goes past the code that makes the array bigger if there is a place already.
    fn start_growing(&mut self, header: &str, size: &str) -> usize {
        let room = self.get(header, ROOM);
        let full = self.value(&format!("icmp eq i64 {size}, {room}"));
        let (more, ready) = (self.name(), self.name());
        self.line(&format!(
            "br i1 {full}, label %l{more}, label %l{ready}, !prof !0"
        ));
        writeln!(self.text, "l{more}:").unwrap();
        ready
    }

    fn next_room(&mut self, header: &str) -> String {
        let room = self.get(header, ROOM);
        let double = self.value(&format!("shl i64 {room}, 1"));
        self.value(&format!("call i64 @llvm.umax.i64(i64 {double}, i64 4)"))
    }

    fn end_growing(&mut self, ready: usize) {
        self.line(&format!("br label %l{ready}"));
        writeln!(self.text, "l{ready}:").unwrap();
    }

    /// `first` and `last`: there is `nil` if the array is empty.
    fn edge_item(&mut self, target: VarId, array: VarId, is_last: bool) {
        self.flush();
        let (header, item) = (self.header(array), self.item_ty(array));
        let size = self.get(&header, SIZE);
        let empty = self.value(&format!("icmp eq i64 {size}, 0"));
        let (some, none, end) = (self.name(), self.name(), self.name());
        self.line(&format!("br i1 {empty}, label %l{none}, label %l{some}"));
        writeln!(self.text, "l{some}:").unwrap();
        let index = match is_last {
            true => self.value(&format!("sub i64 {size}, 1")),
            false => "0".into(),
        };
        let place = self.item_place(&header, item, &index);
        self.read_item(target, item, &place);
        self.line(&format!("br label %l{end}"));
        writeln!(self.text, "l{none}:").unwrap();
        self.set_nil(target);
        self.line(&format!("br label %l{end}"));
        writeln!(self.text, "l{end}:").unwrap();
        self.known.remove(&target);
    }

    /// `last!`
    fn last_item(&mut self, target: VarId, array: VarId, name: &str, span: Span) {
        self.flush();
        let (header, item) = (self.header(array), self.item_ty(array));
        let size = self.get(&header, SIZE);
        let empty = self.value(&format!("icmp eq i64 {size}, 0"));
        self.no_elements(&empty, name, span);
        let index = self.value(&format!("sub i64 {size}, 1"));
        let place = self.item_place(&header, item, &index);
        self.read_item(target, item, &place);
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

    /// The array and the number of the element, see `Step::Element`.
    fn element(&mut self, id: VarId, array: VarId) -> (String, String) {
        let header = match self.arrays.has_header(array) {
            true => self.header(array),
            false => self.value(&format!("load ptr, ptr %h{id}")),
        };
        (header, self.value(&format!("load i64, ptr %i{id}")))
    }

    /// The place of a struct in an array as it is now.
    pub fn step(&mut self, id: VarId) -> String {
        match self.arrays.steps[&id] {
            Step::Element { array } => {
                let (header, index) = self.element(id, array);
                let item = self.item_ty(array);
                self.item_place(&header, item, &index)
            }
            Step::Field {
                object,
                class,
                field,
            } => {
                let object = self.pointer(object);
                self.field_of(class, &object, field)
            }
            Step::Same(from) => self.pointer(from),
            Step::Own => {
                let start = self.value("load ptr, ptr %p0");
                self.value(&format!("getelementptr inbounds i8, ptr {start}, i64 %o0"))
            }
        }
    }

    /// The same for a method that must find the struct itself, see `Passing::Moving`.
    pub fn step_parts(&mut self, id: VarId) -> [String; 2] {
        match self.arrays.steps[&id] {
            Step::Element { array } => {
                let (header, index) = self.element(id, array);
                let size = element_size(self.item_ty(array));
                let offset = self.value(&format!("mul i64 {index}, {size}"));
                [self.part(&header, DATA), offset]
            }
            Step::Field {
                object,
                class,
                field,
            } => {
                let [holder, offset] = self.step_parts(object);
                let class = llvm(Ty::Struct(class));
                let offset = self.value(&format!(
                    "add i64 {offset}, ptrtoint (ptr getelementptr ({class}, ptr null, i32 0, \
                     i32 {field}) to i64)"
                ));
                [holder, offset]
            }
            Step::Same(from) => self.step_parts(from),
            Step::Own => ["%p0".into(), "%o0".into()],
        }
    }

    // `for`

    fn walk(&mut self, target: VarId, array: VarId) {
        let header = self.header(array);
        if self.arrays.is_counted(self.module, self.id, array) {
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
        if self.arrays.is_counted(self.module, self.id, array) {
            self.uncount(array);
        }
    }

    fn uncount(&mut self, array: VarId) {
        let header = self.header(array);
        let walks = self.get(&header, WALKS);
        let walks = self.value(&format!("sub i64 {walks}, 1"));
        self.set(&header, WALKS, &walks);
    }

    /// `return` in the middle of a `for`.
    pub fn stop_walks(&mut self) {
        let (block, _) = self.place;
        for array in self.arrays.left.get(&block).cloned().unwrap_or_default() {
            self.uncount(array);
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

    /// The text of a value with arrays as it is now: elements can change before the text is printed.
    pub fn array_text(&mut self, target: VarId, value: VarId, span: Span) {
        self.flush();
        self.show_variable(value, span);
        // The text of the previous pass, if nobody has printed it.
        let old = self.value(&format!("load ptr, ptr %v{target}"));
        self.line(&format!("call void @dzyga_text_drop(ptr {old})"));
        let text = self.value("call ptr @dzyga_text_save()");
        self.line(&format!("store ptr {text}, ptr %v{target}"));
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
