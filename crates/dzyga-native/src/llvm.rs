//! LLVM IR as text. Every variable has its place on the stack, `clang -O2` removes the extra ones.
//!
//! Functions are called by number: names in Dzyga can have `?` and any letters. The last
//! parameter of every function is how many calls are around it, see `MAX_CALLS`.

mod arrays;
mod classes;
mod constants;
mod contracts;
mod deep;
mod floats;
mod heap;
mod inline;
mod nil;
mod numbers;
mod parts;
mod ranges;
mod strings;
mod structs;
mod texts;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write;
use std::rc::Rc;

use dzyga_ir::changes::Place;
use dzyga_ir::{
    BinaryOp, BlockId, ClassId, ConstId, End, FuncId, Function, Instr, InstrKind, Program, Ty, VarId,
};
use dzyga_syntax::{Error, Sources, Span};

use self::arrays::Layout;
use self::deep::Traits;
use self::floats::FloatOp;
use self::heap::Spot;
use self::parts::in_memory;
use self::structs::Passing;
use self::texts::Piece;
use crate::arrays::on_stack;
use crate::check::early_reads;
use crate::frames::{Body, plan};
use crate::optional;
use crate::structs::{Sizes, changing, inner};
use crate::touched::Touched;

/// Functions of `dzyga-runtime/src/native.rs` and LLVM.
const DECLARED: &str = "\
declare void @dzyga_text(ptr, i64)
declare void @dzyga_text_int(i64)
declare void @dzyga_text_float(double)
declare void @dzyga_text_bool(i1 zeroext)
declare ptr @dzyga_text_save()
declare void @dzyga_text_saved(ptr)
declare void @dzyga_text_drop(ptr)
declare void @dzyga_text_range(i64, i64, i64)
declare i64 @dzyga_range_passes(ptr, i64, i64, i64)
declare i64 @dzyga_range_number(ptr, ptr, i64, i64, i64, i64)
declare zeroext i1 @dzyga_range_float(i64, i64, i64, double)
declare void @dzyga_check_items(ptr, ptr, i64, i64, i64, i64)
declare void @dzyga_check_count(ptr, ptr, i64, i64)
declare i64 @dzyga_range_last(i64, i64, i64)
declare void @dzyga_sort_int(ptr, i64)
declare void @dzyga_sort_float(ptr, i64)
declare void @dzyga_puts()
declare ptr @dzyga_heap(i1 zeroext)
declare void @dzyga_mark(ptr, ptr)
declare ptr @dzyga_text_done(ptr)
declare void @dzyga_text_string(ptr)
declare void @dzyga_text_quoted(ptr)
declare zeroext i1 @dzyga_string_equal(ptr, ptr)
declare i64 @dzyga_string_compare(ptr, ptr)
declare i64 @dzyga_string_size(ptr)
declare zeroext i1 @dzyga_string_empty(ptr)
declare zeroext i1 @dzyga_string_include(ptr, ptr)
declare zeroext i1 @dzyga_string_start_with(ptr, ptr)
declare zeroext i1 @dzyga_string_end_with(ptr, ptr)
declare i64 @dzyga_string_index(ptr, ptr)
declare zeroext i1 @dzyga_string_to_i(ptr, ptr)
declare zeroext i1 @dzyga_string_to_f(ptr, ptr)
declare ptr @dzyga_string_strip(ptr, ptr)
declare ptr @dzyga_string_downcase(ptr, ptr)
declare ptr @dzyga_string_upcase(ptr, ptr)
declare ptr @dzyga_string_sub(ptr, ptr, ptr, ptr)
declare ptr @dzyga_string_gsub(ptr, ptr, ptr, ptr)
declare ptr @dzyga_string_pad(ptr, ptr, ptr, i1 zeroext, i64, ptr)
declare ptr @dzyga_string_repeat(ptr, ptr, ptr, i64)
declare ptr @dzyga_string_at(ptr, ptr, ptr, i64)
declare ptr @dzyga_string_slice(ptr, ptr, ptr, i64, i64, i64)
declare void @dzyga_string_chars(ptr, ptr, ptr)
declare void @dzyga_string_lines(ptr, ptr, ptr)
declare void @dzyga_string_split(ptr, ptr, ptr, ptr)
declare void @dzyga_sort_text(ptr, i64)
declare ptr @dzyga_grow(ptr, ptr, i64, i64) #1
declare ptr @dzyga_array(ptr, ptr)
declare void @dzyga_array_grow(ptr, ptr, i64, ptr) #1
declare void @dzyga_array_drop(ptr)
declare i64 @dzyga_array_outside(ptr)
declare ptr @dzyga_array_slice(ptr, ptr, ptr, ptr, i64, i64, i64)
declare ptr @dzyga_array_rest(ptr, ptr, ptr, ptr, i64, i64)
declare void @dzyga_array_add(ptr, ptr, ptr, ptr)
declare void @dzyga_array_numbers(ptr, ptr, i64, i64, i64, i1 zeroext)
declare void @dzyga_check_spread(ptr, i64)
declare void @dzyga_check_parts(ptr, i64, i64)
declare ptr @dzyga_object(ptr, ptr, i64, i32, i32)
declare void @dzyga_show_later(ptr, ptr, ptr, ptr, i64, ptr)
declare void @dzyga_show_waiting(ptr, ptr, i32)
declare void @dzyga_equal_later(ptr, ptr, ptr, ptr, ptr, i64)
declare void @dzyga_equal_deep(ptr, ptr, ptr, i64)
declare zeroext i1 @dzyga_equal_waiting(ptr, ptr, i32, i1 zeroext)
declare void @free(ptr)
declare void @dzyga_panic(ptr) #0
declare void @dzyga_panic_match(ptr) #0
declare void @dzyga_panic_zero(ptr) #0
declare void @dzyga_panic_deep(ptr) #0
declare void @dzyga_panic_int(ptr, ptr, i64, i64, i64) #0
declare void @dzyga_panic_float(ptr, ptr, i64, double, double) #0
declare void @dzyga_panic_ready(ptr, ptr, i64) #0
declare void @dzyga_panic_invariant(ptr, ptr, ptr, i64, ptr, i64) #0
declare void @dzyga_panic_field(ptr, ptr, ptr, ptr, i64, ptr, i64) #0
declare void @dzyga_panic_neg(ptr, i64) #0
declare void @dzyga_panic_abs(ptr, i64) #0
declare void @dzyga_panic_shift(ptr, i64, i64) #0
declare void @dzyga_panic_places(ptr, ptr, i64, i64) #0
declare void @dzyga_panic_to_int(ptr, ptr, i64, double) #0
declare void @dzyga_panic_index(ptr, i64, i64) #0
declare { i64, i1 } @llvm.sadd.with.overflow.i64(i64, i64)
declare { i64, i1 } @llvm.ssub.with.overflow.i64(i64, i64)
declare { i64, i1 } @llvm.smul.with.overflow.i64(i64, i64)
declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)
declare void @llvm.memset.p0.i64(ptr, i8, i64, i1)
declare i64 @llvm.umax.i64(i64, i64)
declare double @llvm.fabs.f64(double)
declare double @llvm.trunc.f64(double)
declare double @llvm.floor.f64(double)
declare double @llvm.round.f64(double)
attributes #0 = { cold noreturn nounwind }
attributes #1 = { cold nounwind }
%array = type { i64, ptr, i64, i64, i64, ptr }
%range = type { i64, i64, i64 }
";

/// How much stack one level of comparing two values takes, with a reserve.
const EQUAL_FRAME: u64 = 80;

/// The whole module: these functions of the program and `dzyga_main`, which runs its commands. An
/// error if their variables do not fit on the stack.
pub fn write(program: &Program, functions: &[FuncId], sources: &Sources) -> Result<String, Error> {
    let lazy = functions.iter().map(|id| {
        let function = &program.functions[*id];
        (*id, texts::lazy(program, function))
    });
    let lazy = lazy.collect();
    let own = functions.iter().map(|id| (*id, on_stack(program, *id)));
    let own = own.collect();
    let changing = changing(program);
    let mut module = Module {
        program,
        sources,
        constants: String::new(),
        declared: HashSet::new(),
        texts: HashMap::new(),
        sites: HashMap::new(),
        slow: String::new(),
        slow_count: 0,
        early: early_reads(program),
        touched: Touched::new(program, functions, &changing),
        changing,
        blaming: contracts::blaming(program, functions),
        sizes: Sizes::new(),
        shown: HashSet::new(),
        deep: false,
        traits: HashMap::new(),
        compared: HashMap::new(),
        used: HashSet::new(),
        layouts: String::new(),
        symbols: Vec::new(),
        helpers: String::new(),
        allocating: heap::allocating(program, functions, &lazy, &own),
        lazy,
        strings: HashMap::new(),
        references: HashMap::new(),
        marked: HashSet::new(),
        own,
        objects: HashMap::new(),
    };
    module.globals();
    let mut bodies = BTreeMap::new();
    let mut texts = Vec::new();
    for id in functions {
        let (header, text, body) = Code::new(&mut module, *id).write();
        bodies.insert(*id, body);
        texts.push((*id, header, text));
    }
    let plan = plan(program, &bodies)?;
    let mut bodies = String::new();
    for (id, header, text) in texts {
        let inline = plan[&id].text();
        writeln!(bodies, "{header} nounwind{inline} {{\n{text}}}\n").unwrap();
    }
    let main = Program::MAIN;
    let mut heap = module.heap();
    writeln!(
        heap,
        "  call void @f{main}({}i32 1)",
        if heap.is_empty() { "" } else { "ptr %heap, " }
    )
    .unwrap();
    let classes = module.class_names();
    let code = [&module.helpers, &bodies, &module.slow];
    let prints_symbols = code.iter().any(|code| code.contains("_symbol(i64 "));
    let symbols = if prints_symbols {
        module.symbol_table()
    } else {
        String::new()
    };
    Ok(format!(
        "{DECLARED}\n{}\n{classes}{}\n{}\n{}\n{}\n{}\ndefine void @dzyga_main() {{\n{heap}  ret void\n}}\n\n!0 = !{{!\"branch_weights\", i32 1, i32 2000}}\n",
        module.layouts, module.constants, symbols, module.helpers, bodies, module.slow
    ))
}

struct Module<'a> {
    program: &'a Program,
    sources: &'a Sources,
    constants: String,
    /// Constants of the program that are already in `constants`.
    declared: HashSet<usize>,
    /// Texts that are already in `constants`.
    texts: HashMap<Rc<str>, usize>,
    sites: HashMap<(usize, usize, Option<&'static str>), usize>,
    /// Functions that repeat a group of `Float` operations with a check after each one.
    slow: String,
    slow_count: usize,
    /// Reads of constants that need a check, see `early_reads`.
    early: HashSet<(FuncId, ConstId)>,
    /// Methods that change their struct, see `structs::changing`.
    changing: HashSet<FuncId>,
    /// Functions with a parameter for the place of their call, see `contracts::blaming`.
    blaming: HashSet<FuncId>,
    sizes: Sizes,
    /// What functions do with arrays and structs that others see too.
    touched: Touched,
    /// Functions for printing that are already in `helpers`.
    shown: HashSet<String>,
    /// The functions that compare values of two types.
    compared: HashMap<(Ty, Ty, bool), String>,
    /// Whether the functions being written go over the whole value first, see `deep.rs`.
    deep: bool,
    /// What is known about arrays in these types.
    traits: HashMap<Ty, Traits>,
    /// Types that already have their description in `layouts`.
    used: HashSet<Ty>,
    layouts: String,
    /// Names of the symbols, a symbol is its number here.
    symbols: Vec<Rc<str>>,
    helpers: String,
    /// Texts of each function that never become strings, see `texts::lazy`.
    lazy: HashMap<FuncId, HashSet<VarId>>,
    /// Functions that get the heap, see `heap::allocating`.
    allocating: HashSet<FuncId>,
    /// Strings that are already in `constants`.
    strings: HashMap<Rc<str>, usize>,
    /// Whether there are references in values of these types.
    references: HashMap<Ty, bool>,
    /// Descriptions of objects and functions for the GC and for own methods that are already
    /// written.
    marked: HashSet<String>,
    /// Arrays that lie on the stack of each function, see `arrays::on_stack`.
    own: HashMap<FuncId, HashSet<VarId>>,
    /// Where the fields of objects are.
    objects: HashMap<ClassId, Rc<classes::Shape>>,
}

/// The text for a constant in quotes.
fn escaped(text: &str) -> String {
    let mut bytes = String::new();
    for byte in text.bytes() {
        match byte {
            b' '..=b'~' if byte != b'"' && byte != b'\\' => bytes.push(byte.into()),
            _ => write!(bytes, "\\{byte:02X}").unwrap(),
        }
    }
    bytes
}

impl Module<'_> {
    /// Two arguments of a call: where the text starts and how long it is.
    fn text(&mut self, text: &str) -> String {
        let next = self.texts.len();
        let id = *self.texts.entry(text.into()).or_insert(next);
        if id == next {
            let (len, bytes) = (text.len(), escaped(text));
            writeln!(
                self.constants,
                "@t{id} = private unnamed_addr constant [{len} x i8] c\"{bytes}\""
            )
            .unwrap();
        }
        format!("ptr @t{id}, i64 {}", text.len())
    }

    /// A place that can panic: the ready message without the reason.
    fn site(&mut self, span: Span) -> String {
        self.site_in(span, None)
    }

    /// The reason starts with the name of the method.
    fn site_in(&mut self, span: Span, method: Option<&'static str>) -> String {
        let key = (span.start, span.end, method);
        if let Some(id) = self.sites.get(&key) {
            return format!("ptr @site{id}");
        }
        let message = "\0".to_string();
        let message = Error { span, message }.render(self.sources);
        let (before, after) = message
            .split_once('\0')
            .expect("the mark is in the message");
        let (before, after) = (self.text(before), self.text(after));
        let method = method.map_or(String::new(), |name| format!("`{name}`: "));
        let method = self.text(&method);
        let id = self.sites.len();
        self.sites.insert(key, id);
        writeln!(
            self.constants,
            "@site{id} = private constant {{ ptr, i64, ptr, i64, ptr, i64 }} {{ {before}, {method}, {after} }}"
        )
        .unwrap();
        format!("ptr @site{id}")
    }
}

/// The body of one function.
struct Code<'a, 'm> {
    module: &'a mut Module<'m>,
    function: &'m Function,
    id: FuncId,
    text: String,
    /// Blocks where the program panics, they go after the rest.
    panics: String,
    /// How many names are already taken.
    names: usize,
    /// What every text consists of.
    pieces: HashMap<VarId, Vec<Piece>>,
    /// Values that this block has already put into variables.
    known: HashMap<VarId, String>,
    /// The instruction being written.
    place: Place,
    /// Operations with `Float` since the last check, see `flush`.
    group: Vec<FloatOp>,
    arrays: Layout,
    /// What lies in each variable, see `optional::stored`.
    stored: Vec<Ty>,
    /// Variables that hold a pointer to a struct and not a value.
    places: HashSet<VarId>,
    /// Parameters that are pointers to a struct of the caller.
    borrowed: HashSet<VarId>,
    /// Places on the stack that are not variables, and how many bytes they all take.
    rooms: String,
    frame: u64,
    slow_args: usize,
    /// How much stack the biggest comparison of structs in this function takes, or a text of a
    /// value with an own `to_s`.
    compared_frame: u64,
    /// Places that the GC looks at: their names and types.
    references: Vec<(String, Spot)>,
    /// Variables that are always the same string from the text of the program.
    literals: HashMap<VarId, String>,
    /// The site that the next call gets instead of its own place.
    blame: Option<String>,
}

fn llvm(ty: Ty) -> Cow<'static, str> {
    let name = match ty {
        Ty::Struct(id) => return format!("%s{id}").into(),
        // A symbol is a number, see `Module::symbols`.
        Ty::Int | Ty::Symbol => "i64",
        Ty::Float => "double",
        Ty::Bool => "i1",
        Ty::Never | Ty::Nil => "void",
        Ty::Array(_) | Ty::Class(_) | Ty::Text => "ptr",
        Ty::Optional(id) => return format!("%o{id}").into(),
        Ty::Enum(id) => return format!("%e{id}").into(),
        Ty::Tuple(id) => return format!("%t{id}").into(),
        Ty::Range => "%range",
        Ty::Unknown
        | Ty::Dynamic
        | Ty::Mixin(_)
        | Ty::Error(_)
        | Ty::Hash(_)
        | Ty::Set(_)
        | Ty::Function(_)
        | Ty::Future(_)
        | Ty::Type(_)
        | Ty::Param(_) => {
            unreachable!("`check` does not let it through")
        }
    };
    name.into()
}

/// Whether it is a number, a `Bool`, a symbol or the address of a string, an array or an object: such
/// values are not in memory.
fn is_stored(ty: Ty) -> bool {
    matches!(
        ty,
        Ty::Int
            | Ty::Float
            | Ty::Bool
            | Ty::Symbol
            | Ty::Text
            | Ty::Array(_)
            | Ty::Class(_)
    )
}

/// Whether this line is an instruction that computes something. Reads, writes and jumps do not count:
/// `-O2` removes almost all of them.
fn is_work(line: &str) -> bool {
    let line = line.trim_start_matches("  ");
    let code = line.split_once(" = ").map_or(line, |(_, code)| code);
    let moves = [
        "load ",
        "store ",
        "getelementptr ",
        "insertvalue ",
        "extractvalue ",
        "br ",
    ];
    !line.ends_with(':') && !moves.iter().any(|start| code.starts_with(start))
}

impl<'a, 'm> Code<'a, 'm> {
    fn new(module: &'a mut Module<'m>, id: FuncId) -> Self {
        let function = &module.program.functions[id];
        let arrays = Layout::new(module, id);
        let places = arrays::places(module, function, &arrays);
        let stored = optional::stored(module.program, function);
        stored.iter().for_each(|ty| module.use_type(*ty));
        module.use_type(function.result);
        Self {
            module,
            function,
            id,
            text: String::new(),
            panics: String::new(),
            names: 0,
            pieces: HashMap::new(),
            known: HashMap::new(),
            place: (0, 0),
            group: Vec::new(),
            arrays,
            stored,
            places,
            borrowed: HashSet::new(),
            rooms: String::new(),
            frame: 0,
            slow_args: 0,
            compared_frame: 0,
            references: Vec::new(),
            literals: HashMap::new(),
            blame: None,
        }
    }

    /// The header without attributes, the body and its size.
    fn write(mut self) -> (String, String, Body) {
        self.find_pieces();
        let params = self.params();
        self.array_rooms();
        let start = std::mem::take(&mut self.text);
        // Only the blocks the program can get to. In the others a variable can be read before it
        // gets a value, so its copies have no type: `x = panic("a")`, `x = ready ? x : 5`.
        let mut queue = BTreeSet::from([0]);
        let mut seen = queue.clone();
        while let Some(id) = queue.pop_first() {
            let block = &self.function.blocks[id];
            writeln!(self.text, "b{id}:").unwrap();
            self.known.clear();
            let leaves = block.instrs.iter().enumerate().any(|(i, instr)| {
                self.place = (id, i);
                self.instr(instr)
            });
            if leaves {
                self.flush();
                self.line("unreachable");
            } else {
                self.end(&block.end);
                let next = self.next(&block.end).into_iter();
                queue.extend(next.filter(|id| seen.insert(*id)));
            }
        }
        self.array_end();

        let vars = std::mem::take(&mut self.stored);
        for (id, ty) in vars.into_iter().enumerate() {
            if self.arrays.has_room(id) {
                continue;
            }
            let stored = match self.pieces.get(&id).map(Vec::as_slice) {
                // The text of a value keeps the value.
                Some([Piece::Value(own, ty)]) if *own == id => *ty,
                _ if self.literals.contains_key(&id) || self.is_lazy(id) => continue,
                _ => ty,
            };
            let is_whole =
                in_memory(stored) && !self.places.contains(&id) && !self.borrowed.contains(&id);
            if is_stored(stored) || is_whole {
                self.place_for(&format!("%v{id}"), stored);
                self.count(stored);
            }
        }
        let result = self.function.result;
        let result = if self.module.is_big(result) {
            "void".into()
        } else {
            llvm(result)
        };
        let header = format!("define internal {result} @f{}({params}i32 %calls)", self.id);
        let mut code = format!("{start}  br label %b0\n{}{}", self.text, self.panics);
        let frame = self.frame(&mut code);
        let rooms = std::mem::take(&mut self.rooms) + &frame;
        let body = Body {
            instrs: code.lines().filter(|line| is_work(line)).count(),
            frame: self
                .frame
                .saturating_add(8 * self.slow_args as u64)
                .saturating_add(self.compared_frame),
        };
        (header, format!("entry:\n{rooms}{code}"), body)
    }

    /// Counts a new place on the stack.
    fn count(&mut self, ty: Ty) {
        let bytes = self.module.size(ty).bytes;
        self.frame = self.frame.saturating_add(bytes);
    }

    /// Descriptions of the parameters. Puts their values into variables.
    fn params(&mut self) -> String {
        let mut params = String::new();
        let result = self.function.result;
        if self.module.is_big(result) {
            params = format!("{} %r, ", self.own_pointer(result));
        }
        for id in 0..self.function.params {
            let ty = self.ty(id);
            let (from, to) = (format!("%p{id}"), format!("%v{id}"));
            let written = match (ty, self.module.passing(self.id, id)) {
                (_, Passing::Moving) => {
                    params.push_str("ptr %p0, i64 %o0, ");
                    continue;
                }
                (ty, Passing::Value) if in_memory(ty) => {
                    self.unpack(ty, &from, &to);
                    llvm(ty)
                }
                (ty, Passing::Copied) if in_memory(ty) => {
                    self.copy_memory(ty, &from, &to);
                    self.own_pointer(ty).into()
                }
                (ty, Passing::Place) if in_memory(ty) => {
                    self.borrowed.insert(id);
                    // It can lie in an array that the function gets too, so it is not `noalias`.
                    "ptr".into()
                }
                (Ty::Array(_), _) if self.arrays.has_header(id) => self.borrowed_array(id).into(),
                _ => {
                    self.line(&format!("store {} {from}, ptr {to}", llvm(ty)));
                    llvm(ty)
                }
            };
            write!(params, "{written} {from}, ").unwrap();
        }
        if self.module.blaming.contains(&self.id) {
            params.push_str("ptr %site, ");
        }
        if self.is_allocating() {
            params.push_str("ptr %heap, ");
        }
        params
    }

    fn ty(&self, id: VarId) -> Ty {
        self.function.vars[id].ty
    }

    fn line(&mut self, line: &str) {
        writeln!(self.text, "  {line}").unwrap();
    }

    /// A new name for a value or a block.
    fn name(&mut self) -> usize {
        self.names += 1;
        self.names
    }

    /// Computes a value and gives its name.
    fn value(&mut self, code: &str) -> String {
        let name = format!("%n{}", self.name());
        self.line(&format!("{name} = {code}"));
        name
    }

    /// The number in the variable. If it can be `nil`, only a check says whether it is there.
    fn load(&mut self, id: VarId) -> String {
        let literal = self.literals.get(&id);
        if let Some(value) = literal.or_else(|| self.known.get(&id)) {
            return value.clone();
        }
        if self.arrays.has_header(id) {
            return self.header(id);
        }
        let ty = llvm(self.module.bare(self.ty(id)));
        let place = self.pointer(id);
        let value = self.value(&format!("load {ty}, ptr {place}"));
        self.known.insert(id, value.clone());
        value
    }

    fn store(&mut self, id: VarId, ty: Ty, value: &str) {
        self.line(&format!("store {} {value}, ptr %v{id}", llvm(ty)));
        self.is_written(id);
        self.known.insert(id, value.into());
    }

    /// The place of an operation in this code.
    fn site(&mut self, span: Span) -> String {
        if self.function.is_bridge {
            return "ptr %site".into();
        }
        let from = self.function.inlined.get(self.place.0);
        self.module.site_in(span, from.and_then(|from| from.method))
    }

    /// The same without the name of a method of the library. A bridge blames its caller.
    fn site_of(&mut self, span: Span) -> String {
        match self.function.is_bridge {
            true => "ptr %site".into(),
            false => self.module.site(span),
        }
    }

    /// If `condition` is true, calls this function of the runtime, which ends the program.
    /// Operations above it can panic too, and they come first.
    fn panic_if(&mut self, condition: &str, function: &str, args: &str, span: Span) {
        self.flush();
        let site = self.site(span);
        let (bad, good) = (self.name(), self.name());
        self.line(&format!("br i1 {condition}, label %l{bad}, label %l{good}"));
        writeln!(self.text, "l{good}:").unwrap();
        let comma = if args.is_empty() { "" } else { ", " };
        write!(
            self.panics,
            "l{bad}:\n  call void @{function}({site}{comma}{args})\n  unreachable\n"
        )
        .unwrap();
    }

    /// `true` if the program does not go past this instruction.
    fn instr(&mut self, instr: &Instr) -> bool {
        let (target, span) = (instr.target, instr.span);
        let kind = inner(&instr.kind);
        if self.takes_never(kind) {
            return true;
        }
        if self.with_string(target, kind, span) {
            return false;
        }
        match kind {
            InstrKind::Nil => {
                self.set_nil(target);
                false
            }
            InstrKind::Inline(inline) => {
                self.inline(target, inline, span);
                false
            }
            // Only an actor needs `Accept`.
            InstrKind::Accept => false,
            // This is `??` and `?.` too.
            InstrKind::IsLiteral { value, literal } if self.ty(*literal) == Ty::Nil => {
                self.check_nil(target, *value);
                false
            }
            InstrKind::IsLiteral { .. }
            | InstrKind::InRange { .. }
            | InstrKind::IsVariant { .. }
            | InstrKind::IsClass { .. } => {
                self.matches(target, kind, span);
                false
            }
            InstrKind::NoBranch { def, values } => {
                self.no_branch(def.as_deref(), values, span);
                true
            }
            InstrKind::Symbol(name) => {
                let number = self.module.symbol(name).to_string();
                self.store(target, Ty::Symbol, &number);
                false
            }
            InstrKind::CheckParts { value, .. } | InstrKind::Part { value, .. }
                if matches!(self.module.bare(self.ty(*value)), Ty::Array(_)) =>
            {
                self.with_array(target, kind, span)
            }
            // Types have checked the number of parts.
            InstrKind::CheckTuple { .. } | InstrKind::CheckParts { .. } => false,
            InstrKind::Tuple(_)
            | InstrKind::Variant { .. }
            | InstrKind::Part { .. }
            | InstrKind::Data { .. } => {
                self.with_parts(target, kind);
                false
            }
            InstrKind::Range { .. } => {
                self.with_range(target, kind, span);
                false
            }
            InstrKind::NotNil {
                value,
                name,
                receiver,
            } => {
                self.not_nil(target, *value, (name, receiver.is_some()), span);
                false
            }
            InstrKind::Binary {
                op, left, right, ..
            } if self.compares_nil(*op, [*left, *right]) => {
                self.equal_optional(target, *op, [*left, *right], span);
                false
            }
            InstrKind::Binary {
                op, left, right, ..
            } if matches!(op, BinaryOp::Eq | BinaryOp::NotEq)
                && self.compares_parts([*left, *right]) =>
            {
                let mut same = self.equal_values([*left, *right], span);
                if *op == BinaryOp::NotEq {
                    same = self.value(&format!("xor i1 {same}, true"));
                }
                self.store(target, Ty::Bool, &same);
                false
            }
            InstrKind::Broken(kind) => {
                self.broken(*kind, span);
                true
            }
            InstrKind::Copy(from)
            | InstrKind::Move(from)
            | InstrKind::Bound(from)
            | InstrKind::Ready(from)
            | InstrKind::Old(from) => {
                self.move_value(*from, target);
                false
            }
            InstrKind::Call { func, args, .. } => {
                self.call(target, *func, args, span);
                false
            }
            InstrKind::Const(_) | InstrKind::SetConst(..) => self.constant(target, kind, span),
            InstrKind::Str(_)
            | InstrKind::Concat(_)
            | InstrKind::Text(_)
            | InstrKind::Puts(_)
            | InstrKind::Panic(_) => self.print(target, kind, span),
            InstrKind::Bool(_) | InstrKind::Int(_) | InstrKind::Float(_) | InstrKind::Unary(..) => {
                self.number(target, kind, span)
            }
            InstrKind::New(class) if !self.module.program.classes[*class].is_struct() => {
                self.with_object(target, kind, span)
            }
            InstrKind::Same(..) | InstrKind::Plain(_) | InstrKind::Object(_) => {
                self.with_object(target, kind, span)
            }
            InstrKind::New(_)
            | InstrKind::Field { .. }
            | InstrKind::SetField { .. }
            | InstrKind::SetName { .. } => self.with_struct(target, kind, span),
            InstrKind::Walk { items, .. } | InstrKind::Item { items, .. }
                if self.ty(*items) == Ty::Range =>
            {
                self.with_range(target, kind, span);
                false
            }
            InstrKind::Array(_)
            | InstrKind::Join(_)
            | InstrKind::Elements(_)
            | InstrKind::Splat(_)
            | InstrKind::Spread(_)
            | InstrKind::Rest { .. }
            | InstrKind::Walk { .. }
            | InstrKind::Item { .. }
            | InstrKind::EndWalk => self.with_array(target, kind, span),
            InstrKind::Binary { left: object, .. }
            | InstrKind::Index { target: object, .. }
            | InstrKind::SetIndex { target: object, .. }
            | InstrKind::Method {
                receiver: object, ..
            }
            | InstrKind::Member { object, .. } => match self.module.bare(self.ty(*object)) {
                Ty::Struct(_) => self.with_struct(target, kind, span),
                Ty::Array(_) => self.with_array(target, kind, span),
                Ty::Range => {
                    self.with_range(target, kind, span);
                    false
                }
                _ => self.number(target, kind, span),
            },
            _ => unreachable!("`check` does not let it through"),
        }
    }

    /// Whether an operand never gets a value: the program has already left.
    fn takes_never(&self, kind: &InstrKind) -> bool {
        let never = |id: &VarId| self.ty(*id) == Ty::Never;
        match kind {
            InstrKind::Copy(id)
            | InstrKind::Move(id)
            | InstrKind::Unary(_, id)
            | InstrKind::Text(id)
            | InstrKind::Bound(id)
            | InstrKind::Old(id)
            | InstrKind::Plain(id)
            | InstrKind::Ready(id)
            | InstrKind::Field { object: id, .. }
            | InstrKind::NotNil { value: id, .. }
            | InstrKind::Data { value: id, .. }
            | InstrKind::Part { value: id, .. }
            | InstrKind::CheckTuple { value: id, .. }
            | InstrKind::CheckParts { value: id, .. }
            | InstrKind::Rest { value: id, .. }
            | InstrKind::Elements(id)
            | InstrKind::Splat(id)
            | InstrKind::Walk { items: id, .. }
            | InstrKind::Member { object: id, .. }
            | InstrKind::SetConst(_, id)
            | InstrKind::SetField { value: id, .. } => never(id),
            // The type is the one after the branches.
            InstrKind::IsLiteral { value: id, .. }
            | InstrKind::InRange { value: id, .. }
            | InstrKind::IsVariant { value: id, .. }
            | InstrKind::IsClass { value: id, .. } => self.stored[*id] == Ty::Never,
            InstrKind::Binary { left, right, .. } | InstrKind::Same(left, right) => {
                never(left) || never(right)
            }
            InstrKind::SetName { object, value, .. } => never(object) || never(value),
            InstrKind::Spread(spread) => spread.args.iter().any(never),
            InstrKind::Call { args, .. }
            | InstrKind::Array(args)
            | InstrKind::Tuple(args)
            | InstrKind::Variant { data: args, .. } => args.iter().any(never),
            InstrKind::Range { start, end, .. } => start.iter().chain(end).any(never),
            InstrKind::Method {
                receiver: first,
                args,
                ..
            }
            | InstrKind::Index {
                target: first,
                args,
                ..
            }
            | InstrKind::SetIndex {
                target: first,
                args,
                ..
            } => never(first) || args.iter().any(never),
            _ => false,
        }
    }

    /// Copies a value from one variable to another.
    fn move_value(&mut self, from: VarId, target: VarId) {
        let ty = self.stored[from];
        if in_memory(ty) {
            let from = self.pointer(from);
            self.read(target, ty, &from);
        } else if self.arrays.has_header(target) {
            self.move_array(from, target);
        } else if ty == Ty::Nil {
            self.set_nil(target);
        } else if in_memory(self.module.bare(self.stored[target])) {
            // A symbol where a variant is wanted.
            let ty = self.stored[target];
            self.write_value(from, ty, &format!("%v{target}"));
        } else if is_stored(ty) {
            let to = self.module.bare(self.ty(target));
            let value = match (ty, to) {
                // An integer from the code goes to a parameter of a function that stands here.
                (Ty::Int, Ty::Float) => self.load_float(from),
                _ => self.load(from),
            };
            self.store(target, to, &value);
        }
    }

    /// Where the program can go from here.
    fn next(&self, end: &End) -> Vec<BlockId> {
        match end {
            End::Jump(to) => vec![*to],
            End::Branch { condition, yes, no } if self.ty(*condition) != Ty::Never => {
                vec![*yes, *no]
            }
            _ => Vec::new(),
        }
    }

    fn end(&mut self, end: &End) {
        self.flush();
        if let End::Return(_) = end {
            self.stop_walks();
        }
        match end {
            End::Jump(to) => self.line(&format!("br label %b{to}")),
            End::Branch { condition, yes, no } => {
                if self.ty(*condition) == Ty::Never {
                    return self.line("unreachable");
                }
                let condition = self.condition(*condition);
                self.line(&format!("br i1 {condition}, label %b{yes}, label %b{no}"));
            }
            End::Return(value) if self.function.result == Ty::Nil => {
                if !self.return_through_end(*value) {
                    self.leave_frame();
                    self.line("ret void");
                }
            }
            End::Return(value) => {
                if self.ty(*value) == Ty::Never {
                    return self.line("unreachable");
                }
                if self.return_through_end(*value) {
                    return;
                }
                let ty = self.function.result;
                let value = if in_memory(ty) {
                    let from = self.given(*value, ty).code;
                    if self.module.is_big(ty) {
                        self.copy_memory(ty, &from, "%r");
                        self.leave_frame();
                        return self.line("ret void");
                    }
                    self.small_value(ty, &from)
                } else {
                    self.load(*value)
                };
                let ty = llvm(ty);
                self.leave_frame();
                self.line(&format!("ret {ty} {value}"));
            }
            _ => unreachable!("`check` does not let it through"),
        }
    }
}
