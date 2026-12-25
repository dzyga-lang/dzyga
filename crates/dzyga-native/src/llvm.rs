//! LLVM IR as text. Every variable has its place on the stack, `clang -O2` removes the extra ones.
//!
//! Functions are called by number: names in Dzyga can have `?` and any letters. The last
//! parameter of every function is how many calls are around it, see `MAX_CALLS`.

mod arrays;
mod structs;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write;
use std::rc::Rc;

use dzyga_ir::{
    BinaryOp, BlockId, ClassId, ConstId, End, FuncId, Function, Instr, InstrKind, Program, Ty,
    UnaryOp, VarId, Written,
};
use dzyga_runtime::no_constant;
use dzyga_syntax::{Error, Sources, Span};

use self::arrays::Layout;
use self::structs::{Passing, add_value};
use crate::check::early_reads;
use crate::frames::{Body, plan};
use crate::structs::{Size, changing};

/// Functions of `dzyga-runtime/src/native.rs` and LLVM.
const DECLARED: &str = "\
declare void @dzyga_text(ptr, i64)
declare void @dzyga_text_int(i64)
declare void @dzyga_text_float(double)
declare void @dzyga_text_bool(i1 zeroext)
declare ptr @dzyga_text_save()
declare void @dzyga_text_saved(ptr)
declare void @dzyga_text_drop(ptr)
declare void @dzyga_puts()
declare ptr @dzyga_grow(ptr, ptr, i64, i64) #1
declare void @free(ptr)
declare void @dzyga_panic(ptr) #0
declare void @dzyga_panic_zero(ptr) #0
declare void @dzyga_panic_deep(ptr) #0
declare void @dzyga_panic_int(ptr, ptr, i64, i64, i64) #0
declare void @dzyga_panic_float(ptr, ptr, i64, double, double) #0
declare void @dzyga_panic_ready(ptr, ptr, i64) #0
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
declare i64 @llvm.umax.i64(i64, i64)
declare double @llvm.fabs.f64(double)
declare double @llvm.trunc.f64(double)
declare double @llvm.floor.f64(double)
declare double @llvm.round.f64(double)
attributes #0 = { cold noreturn nounwind }
attributes #1 = { cold nounwind }
%array = type { ptr, i64, i64, i64 }
";

/// How many operations with `Float` share one check at most. The operands of all of them stay alive
/// until the check.
const MAX_GROUP: usize = 64;

/// How much stack one level of comparing two structs takes, with a reserve.
const EQUAL_FRAME: u64 = 80;

const INFINITY: &str = "0x7FF0000000000000";
/// 2^63 and -2^63: they are exact in `Float`.
const INT_LIMIT: &str = "0x43E0000000000000";
const INT_MIN: &str = "0xC3E0000000000000";

/// The whole module: these functions of the program and `dzyga_main`, which runs its commands. An
/// error if their variables do not fit on the stack.
pub fn write(program: &Program, functions: &[FuncId], sources: &Sources) -> Result<String, Error> {
    let mut module = Module {
        program,
        sources,
        constants: String::new(),
        texts: HashMap::new(),
        sites: HashMap::new(),
        slow: String::new(),
        slow_count: 0,
        early: early_reads(program),
        changing: changing(program),
        sizes: HashMap::new(),
        shown: HashSet::new(),
        shown_arrays: HashSet::new(),
        compared: HashSet::new(),
        helpers: String::new(),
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
    Ok(format!(
        "{DECLARED}\n{}\n{}\n{}\n{}\n{}\ndefine void @dzyga_main() {{\n  call void @f{main}(i32 1)\n  ret void\n}}\n\n!0 = !{{!\"branch_weights\", i32 1, i32 2000}}\n",
        module.layouts(),
        module.constants,
        module.helpers,
        bodies,
        module.slow
    ))
}

struct Module<'a> {
    program: &'a Program,
    sources: &'a Sources,
    constants: String,
    /// Texts that are already in `constants`.
    texts: HashMap<Rc<str>, usize>,
    sites: HashMap<(usize, usize), usize>,
    /// Functions that repeat a group of `Float` operations with a check after each one.
    slow: String,
    slow_count: usize,
    /// Reads of constants that need a check, see `early_reads`.
    early: HashSet<(FuncId, ConstId)>,
    /// Methods that change their struct, see `structs::changing`.
    changing: HashSet<FuncId>,
    sizes: HashMap<ClassId, Size>,
    /// Structs that already have a function for printing and for comparing in `helpers`.
    shown: HashSet<ClassId>,
    /// The same for arrays, here are the names of the functions.
    shown_arrays: HashSet<String>,
    compared: HashSet<ClassId>,
    helpers: String,
}

impl Module<'_> {
    /// Places for constants of the program, and for some of them a mark that the value is there.
    fn globals(&mut self) {
        for (id, constant) in self.program.constants.iter().enumerate() {
            if is_stored(constant.ty) || matches!(constant.ty, Ty::Struct(_)) {
                let ty = llvm(constant.ty);
                let global = "internal global";
                writeln!(self.constants, "@c{id} = {global} {ty} zeroinitializer").unwrap();
                if self.is_marked(id) {
                    writeln!(self.constants, "@ready{id} = {global} i1 false").unwrap();
                }
            }
        }
    }

    fn is_marked(&self, constant: ConstId) -> bool {
        self.early.iter().any(|(_, read)| *read == constant)
    }

    /// Two arguments of a call: where the text starts and how long it is.
    fn text(&mut self, text: &str) -> String {
        let next = self.texts.len();
        let id = *self.texts.entry(text.into()).or_insert(next);
        if id == next {
            let mut bytes = String::new();
            for byte in text.bytes() {
                match byte {
                    b' '..=b'~' if byte != b'"' && byte != b'\\' => bytes.push(byte.into()),
                    _ => write!(bytes, "\\{byte:02X}").unwrap(),
                }
            }
            let len = text.len();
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
        let key = (span.start, span.end);
        if let Some(id) = self.sites.get(&key) {
            return format!("ptr @site{id}");
        }
        let message = "panic: \0".to_string();
        let message = Error { span, message }.render(self.sources);
        let (before, after) = message
            .split_once('\0')
            .expect("the mark is in the message");
        let (before, after) = (self.text(before), self.text(after));
        let id = self.sites.len();
        self.sites.insert(key, id);
        writeln!(
            self.constants,
            "@site{id} = private constant {{ ptr, i64, ptr, i64 }} {{ {before}, {after} }}"
        )
        .unwrap();
        format!("ptr @site{id}")
    }
}

/// A part of a text that is ready to print.
#[derive(Clone)]
enum Piece {
    Text(Rc<str>),
    /// The value is in the place of this variable.
    Value(VarId, Ty),
}

/// An operation with `Float` that is computed but not checked yet.
struct FloatOp {
    kind: FloatKind,
    result: String,
    /// Infinity or `NaN` here also spoils a later result of the group, so checking that one is
    /// enough.
    carried: bool,
}

enum FloatKind {
    Neg(String),
    Abs(String),
    Binary {
        op: BinaryOp,
        a: String,
        b: String,
        span: Span,
    },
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
    /// Operations with `Float` since the last check, see `flush`.
    group: Vec<FloatOp>,
    arrays: Layout,
    /// Variables that hold a pointer to a struct and not a value.
    places: HashSet<VarId>,
    /// Parameters that are pointers to a struct of the caller.
    borrowed: HashSet<VarId>,
    /// Places on the stack that are not variables, and how many bytes they all take.
    rooms: String,
    frame: u64,
    slow_args: usize,
    /// The deepest nesting of structs that this function compares.
    compared_depth: u64,
}

fn llvm(ty: Ty) -> Cow<'static, str> {
    let name = match ty {
        Ty::Struct(id) => return format!("%s{id}").into(),
        Ty::Int => "i64",
        Ty::Float => "double",
        Ty::Bool => "i1",
        Ty::Never | Ty::Nil => "void",
        Ty::Array(_) => "ptr",
        Ty::Unknown
        | Ty::Dynamic
        | Ty::Text
        | Ty::Symbol
        | Ty::Range
        | Ty::Class(_)
        | Ty::Mixin(_)
        | Ty::Enum(_)
        | Ty::Error(_)
        | Ty::Hash(_)
        | Ty::Set(_)
        | Ty::Tuple(_)
        | Ty::Function(_)
        | Ty::Future(_)
        | Ty::Param(_)
        | Ty::Optional(_) => {
            unreachable!("`check` does not let it through")
        }
    };
    name.into()
}

/// Whether it is a number or a `Bool`.
fn is_stored(ty: Ty) -> bool {
    matches!(ty, Ty::Int | Ty::Float | Ty::Bool)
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

fn float(value: f64) -> String {
    format!("0x{:016X}", value.to_bits())
}

impl<'a, 'm> Code<'a, 'm> {
    fn new(module: &'a mut Module<'m>, id: FuncId) -> Self {
        let function = &module.program.functions[id];
        let arrays = Layout::new(module, function);
        let places = arrays::places(module, function, &arrays);
        Self {
            module,
            function,
            id,
            text: String::new(),
            panics: String::new(),
            names: 0,
            pieces: HashMap::new(),
            known: HashMap::new(),
            group: Vec::new(),
            arrays,
            places,
            borrowed: HashSet::new(),
            rooms: String::new(),
            frame: 0,
            slow_args: 0,
            compared_depth: 0,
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
            let leaves = block.instrs.iter().any(|instr| self.instr(instr));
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

        let vars = self.function.vars.iter().enumerate();
        let mut rooms = std::mem::take(&mut self.rooms);
        for (id, var) in vars {
            let stored = match self.pieces.get(&id).map(Vec::as_slice) {
                // The text of a value keeps the value.
                Some([Piece::Value(own, ty)]) if *own == id => *ty,
                _ => var.ty,
            };
            let is_struct = matches!(stored, Ty::Struct(_))
                && !self.places.contains(&id)
                && !self.borrowed.contains(&id);
            if is_stored(stored) || is_struct {
                writeln!(rooms, "  %v{id} = alloca {}", llvm(stored)).unwrap();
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
        let code = format!("{start}  br label %b0\n{}{}", self.text, self.panics);
        let body = Body {
            instrs: code.lines().filter(|line| is_work(line)).count(),
            frame: self
                .frame
                .saturating_add(8 * self.slow_args as u64 + EQUAL_FRAME * self.compared_depth),
        };
        (header, format!("entry:\n{rooms}{code}"), body)
    }

    /// Counts a new place on the stack.
    fn count(&mut self, ty: Ty) {
        let bytes = match ty {
            Ty::Struct(id) => self.module.size(id).bytes,
            _ => 8,
        };
        self.frame = self.frame.saturating_add(bytes);
    }

    /// Descriptions of the parameters. Puts their values into variables.
    fn params(&mut self) -> String {
        let mut params = String::new();
        if self.module.is_big(self.function.result) {
            params.push_str("ptr noalias %r, ");
        }
        for id in 0..self.function.params {
            let ty = self.ty(id);
            let (from, to) = (format!("%p{id}"), format!("%v{id}"));
            let written = match (ty, self.module.passing(self.id, id)) {
                (Ty::Struct(class), Passing::Value) => {
                    self.unpack(class, &from, &to);
                    llvm(ty)
                }
                (Ty::Struct(class), Passing::Copied) => {
                    self.copy_struct(class, &from, &to);
                    "ptr noalias".into()
                }
                (Ty::Struct(_), Passing::Place) => {
                    self.borrowed.insert(id);
                    "ptr noalias".into()
                }
                (Ty::Array(_), _) => self.borrowed_array(id).into(),
                _ => {
                    self.line(&format!("store {} {from}, ptr {to}", llvm(ty)));
                    llvm(ty)
                }
            };
            write!(params, "{written} {from}, ").unwrap();
        }
        params
    }

    /// Texts go only to `puts` and `panic`, so we remember what they consist of. The block that
    /// makes a text can have a bigger number than the block that prints it.
    fn find_pieces(&mut self) {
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

    fn load(&mut self, id: VarId) -> String {
        if let Some(value) = self.known.get(&id) {
            return value.clone();
        }
        let ty = llvm(self.ty(id));
        let value = self.value(&format!("load {ty}, ptr %v{id}"));
        self.known.insert(id, value.clone());
        value
    }

    fn load_float(&mut self, id: VarId) -> String {
        let value = self.load(id);
        if self.ty(id) == Ty::Int {
            return self.value(&format!("sitofp i64 {value} to double"));
        }
        value
    }

    fn store(&mut self, id: VarId, ty: Ty, value: &str) {
        self.line(&format!("store {} {value}, ptr %v{id}", llvm(ty)));
        self.known.insert(id, value.into());
    }

    /// If `condition` is true, calls this function of the runtime, which ends the program.
    /// Operations above it can panic too, and they come first.
    fn panic_if(&mut self, condition: &str, function: &str, args: &str, span: Span) {
        self.flush();
        let site = self.module.site(span);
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
        let kind = match &instr.kind {
            InstrKind::Place(read) => read,
            kind => kind,
        };
        let never = |id: &VarId| self.function.vars[*id].ty == Ty::Never;
        let value = match kind {
            InstrKind::Copy(id)
            | InstrKind::Move(id)
            | InstrKind::Unary(_, id)
            | InstrKind::Text(id)
            | InstrKind::Bound(id)
                if never(id) =>
            {
                return true;
            }
            InstrKind::Binary { left, right, .. } if never(left) || never(right) => return true,
            InstrKind::Call { args, .. } if args.iter().any(never) => return true,
            InstrKind::Method { receiver, args, .. }
                if never(receiver) || args.iter().any(never) =>
            {
                return true;
            }
            InstrKind::Index { target, args, .. } | InstrKind::SetIndex { target, args, .. }
                if never(target) || args.iter().any(never) =>
            {
                return true;
            }
            InstrKind::Member { object, .. } if never(object) => return true,
            InstrKind::SetConst(_, value)
            | InstrKind::SetField { value, .. }
            | InstrKind::SetName { value, .. }
                if never(value) =>
            {
                return true;
            }
            InstrKind::SetName { object, .. } if never(object) => return true,
            // The value appears below, so there is nothing to read.
            InstrKind::Const(id) if never(&target) => {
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
                self.read(target, &format!("@c{id}"));
                return false;
            }
            InstrKind::SetConst(id, from) => {
                let ty = self.module.program.constants[*id].ty;
                self.write_value(*from, ty, &format!("@c{id}"));
                if self.module.is_marked(*id) {
                    self.line(&format!("store i1 true, ptr @ready{id}"));
                }
                self.move_value(*from, target);
                return false;
            }

            // The fields get their values right after this.
            InstrKind::New(_) => return false,
            InstrKind::Field {
                object,
                class,
                field,
            } => {
                let place = self.field_pointer(*class, *object, *field);
                self.read(target, &place);
                return false;
            }
            InstrKind::SetField {
                object,
                class,
                field,
                value,
            } => {
                let object = self.pointer(*object);
                self.write_field(*class, &object, *field, *value);
                return false;
            }
            InstrKind::SetName {
                object,
                name,
                value,
                ..
            } => {
                let Ty::Struct(class) = self.ty(*object) else {
                    unreachable!("`check` does not let it through");
                };
                let field = self.module.program.classes[class].field(name);
                let field = field.expect("types do not let it through");
                let object = self.pointer(*object);
                self.write_field(class, &object, field, *value);
                return false;
            }
            InstrKind::Index {
                target: x, args, ..
            } if matches!(self.ty(*x), Ty::Array(_)) => {
                self.array_index(target, *x, args[0], span);
                return false;
            }
            InstrKind::SetIndex {
                target: x, args, ..
            } if matches!(self.ty(*x), Ty::Array(_)) => {
                self.set_array_index(*x, args[0], args[1], span);
                return false;
            }
            InstrKind::Array(items) => {
                self.new_array(target, items, span);
                return false;
            }
            InstrKind::Walk { items, .. } => {
                self.walk(target, *items);
                return false;
            }
            InstrKind::Item { items, index, .. } => {
                self.walk_item(target, *items, *index);
                return false;
            }
            InstrKind::EndWalk => {
                self.end_walk(span);
                return false;
            }
            InstrKind::Binary { left, right, .. } if matches!(self.ty(*left), Ty::Array(_)) => {
                self.push(target, *left, *right, span);
                return false;
            }
            InstrKind::Index {
                target: x, args, ..
            } => {
                self.struct_index(target, "[]", *x, args, span);
                return false;
            }
            InstrKind::SetIndex {
                target: x, args, ..
            } => {
                self.struct_index(target, "[]=", *x, args, span);
                return false;
            }

            InstrKind::Nil | InstrKind::Str(_) | InstrKind::Concat(_) => return false,
            InstrKind::Bool(value) => value.to_string(),
            InstrKind::Int(value) => value.to_string(),
            InstrKind::Float(value) => float(*value),
            InstrKind::Copy(from)
            | InstrKind::Move(from)
            | InstrKind::Bound(from)
            | InstrKind::Ready(from) => {
                self.move_value(*from, target);
                return false;
            }
            InstrKind::Text(value) => {
                let ty = self.ty(*value);
                if let Ty::Struct(id) = ty {
                    let from = self.pointer(*value);
                    self.copy_struct(id, &from, &format!("%v{target}"));
                } else if let Ty::Array(_) = ty {
                    self.array_text(target, *value);
                } else if is_stored(ty) {
                    let value = self.load(*value);
                    self.store(target, ty, &value);
                }
                return false;
            }
            InstrKind::Puts(text) => {
                self.flush();
                if let Some(text) = text {
                    self.add_text(*text);
                }
                self.line("call void @dzyga_puts()");
                return false;
            }
            InstrKind::Panic(text) => {
                self.flush();
                self.add_text(*text);
                let site = self.module.site(span);
                self.line(&format!("call void @dzyga_panic({site})"));
                return true;
            }
            InstrKind::Unary(op, value) => self.unary(*op, *value, span),
            InstrKind::Binary {
                op, left, right, ..
            } => match self.ty(*left) {
                Ty::Struct(id) => {
                    self.struct_operator(target, *op, id, [*left, *right], span);
                    return false;
                }
                _ => self.binary(*op, *left, *right, span),
            },
            InstrKind::Call { func, args, .. } => {
                self.call(target, *func, args, span);
                return false;
            }
            InstrKind::Method {
                receiver,
                args,
                written,
                ..
            } if matches!(self.ty(*receiver), Ty::Struct(_)) => {
                self.struct_method(target, kind, args, written, span);
                return false;
            }
            InstrKind::Member { object, .. } if matches!(self.ty(*object), Ty::Struct(_)) => {
                self.struct_method(target, kind, &[], &Written::default(), span);
                return false;
            }
            InstrKind::Method {
                receiver: value,
                name,
                ..
            }
            | InstrKind::Member {
                object: value,
                name,
                ..
            } => self.method(*value, name, span),
            _ => unreachable!("`check` does not let it through"),
        };
        self.store(target, self.ty(target), &value);
        false
    }

    /// Copies a value from one variable to another.
    fn move_value(&mut self, from: VarId, target: VarId) {
        let ty = self.ty(from);
        if let Ty::Struct(_) = ty {
            let from = self.pointer(from);
            self.read(target, &from);
        } else if let Ty::Array(_) = ty {
            self.move_array(from, target);
        } else if is_stored(ty) {
            let value = self.load(from);
            self.store(target, self.ty(target), &value);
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
        match end {
            End::Jump(to) => self.line(&format!("br label %b{to}")),
            End::Branch { condition, yes, no } => {
                if self.ty(*condition) == Ty::Never {
                    return self.line("unreachable");
                }
                let condition = self.load(*condition);
                self.line(&format!("br i1 {condition}, label %b{yes}, label %b{no}"));
            }
            End::Return(value) if self.function.result == Ty::Nil => {
                if !self.return_through_end(*value) {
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
                let value = match self.function.result {
                    Ty::Struct(id) => {
                        let from = self.pointer(*value);
                        if self.module.is_big(Ty::Struct(id)) {
                            self.copy_struct(id, &from, "%r");
                            return self.line("ret void");
                        }
                        self.small_value(id, &from)
                    }
                    _ => self.load(*value),
                };
                let ty = llvm(self.function.result);
                self.line(&format!("ret {ty} {value}"));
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
                Piece::Value(id, Ty::Struct(class)) => {
                    self.show_struct(class, &format!("%v{id}"));
                }
                Piece::Value(id, Ty::Array(_)) => self.add_array_text(id),
                Piece::Value(id, ty) => {
                    let value = self.value(&format!("load {}, ptr %v{id}", llvm(ty)));
                    self.line(&add_value(ty, &value));
                }
            }
        }
    }

    /// Why reading this constant panics: two arguments of a call.
    fn no_constant(&mut self, id: ConstId, read: Span) -> String {
        let constant = &self.module.program.constants[id];
        let place = constant.other_place(self.module.sources, read);
        let reason = no_constant(&constant.name, place);
        self.module.text(&reason)
    }

    fn unary(&mut self, op: UnaryOp, id: VarId, span: Span) -> String {
        let value = self.load(id);
        match op {
            UnaryOp::Truth => value,
            UnaryOp::Not => self.value(&format!("xor i1 {value}, true")),
            UnaryOp::BitNot => self.value(&format!("xor i64 {value}, -1")),
            UnaryOp::Neg if self.ty(id) == Ty::Float => {
                let result = self.value(&format!("fneg double {value}"));
                self.pass_on(&value, FloatKind::Neg(value.clone()), &result);
                result
            }
            UnaryOp::Neg => {
                let smallest = self.is_smallest(&value);
                let args = format!("i64 {value}");
                self.panic_if(&smallest, "dzyga_panic_neg", &args, span);
                self.value(&format!("sub i64 0, {value}"))
            }
        }
    }

    fn is_smallest(&mut self, value: &str) -> String {
        self.value(&format!("icmp eq i64 {value}, {}", i64::MIN))
    }

    fn binary(&mut self, op: BinaryOp, left: VarId, right: VarId, span: Span) -> String {
        match (self.ty(left), self.ty(right)) {
            (Ty::Bool, _) => {
                let (a, b) = (self.load(left), self.load(right));
                let op = if op == BinaryOp::Eq { "eq" } else { "ne" };
                self.value(&format!("icmp {op} i1 {a}, {b}"))
            }
            (Ty::Int, Ty::Int) => {
                let (a, b) = (self.load(left), self.load(right));
                self.ints(op, &a, &b, span)
            }
            _ => {
                let (a, b) = (self.load_float(left), self.load_float(right));
                self.floats(op, &a, &b, span)
            }
        }
    }

    fn ints(&mut self, op: BinaryOp, a: &str, b: &str, span: Span) -> String {
        let simple = match op {
            BinaryOp::Add => return self.checked("sadd", op, a, b, span),
            BinaryOp::Sub => return self.checked("ssub", op, a, b, span),
            BinaryOp::Mul => return self.checked("smul", op, a, b, span),
            BinaryOp::Div | BinaryOp::Rem => return self.divide(op, a, b, span),
            BinaryOp::Push | BinaryOp::Shr => return self.shift(op, a, b, span),
            BinaryOp::Compare => return self.order("icmp slt i64", "icmp sgt i64", a, b),
            BinaryOp::WrappingAdd => "add",
            BinaryOp::WrappingSub => "sub",
            BinaryOp::WrappingMul => "mul",
            BinaryOp::BitAnd => "and",
            BinaryOp::BitOr => "or",
            BinaryOp::BitXor => "xor",
            BinaryOp::Eq => "icmp eq",
            BinaryOp::NotEq => "icmp ne",
            BinaryOp::Less => "icmp slt",
            BinaryOp::LessEq => "icmp sle",
            BinaryOp::Greater => "icmp sgt",
            BinaryOp::GreaterEq => "icmp sge",
        };
        self.value(&format!("{simple} i64 {a}, {b}"))
    }

    fn checked(&mut self, name: &str, op: BinaryOp, a: &str, b: &str, span: Span) -> String {
        let both = self.value(&format!(
            "call {{ i64, i1 }} @llvm.{name}.with.overflow.i64(i64 {a}, i64 {b})"
        ));
        let result = self.value(&format!("extractvalue {{ i64, i1 }} {both}, 0"));
        let overflow = self.value(&format!("extractvalue {{ i64, i1 }} {both}, 1"));
        self.int_overflow(&overflow, op, a, b, span);
        result
    }

    fn int_overflow(&mut self, condition: &str, op: BinaryOp, a: &str, b: &str, span: Span) {
        let op = self.module.text(op.text());
        let args = format!("{op}, i64 {a}, i64 {b}");
        self.panic_if(condition, "dzyga_panic_int", &args, span);
    }

    /// Division rounds down, the remainder has the sign of the divisor.
    fn divide(&mut self, op: BinaryOp, a: &str, b: &str, span: Span) -> String {
        let zero = self.value(&format!("icmp eq i64 {b}, 0"));
        self.panic_if(&zero, "dzyga_panic_zero", "", span);
        // For LLVM the smallest number and -1 are undefined in both operations.
        let minus_one = self.value(&format!("icmp eq i64 {b}, -1"));
        if op == BinaryOp::Div {
            let smallest = self.is_smallest(a);
            let overflow = self.value(&format!("and i1 {smallest}, {minus_one}"));
            self.int_overflow(&overflow, op, a, b, span);
            let whole = self.value(&format!("sdiv i64 {a}, {b}"));
            let back = self.value(&format!("mul i64 {whole}, {b}"));
            let rem = self.value(&format!("sub i64 {a}, {back}"));
            let fix = self.other_sign(&rem, b);
            let fix = self.value(&format!("sext i1 {fix} to i64"));
            return self.value(&format!("add i64 {whole}, {fix}"));
        }
        let divisor = self.value(&format!("select i1 {minus_one}, i64 1, i64 {b}"));
        let rem = self.value(&format!("srem i64 {a}, {divisor}"));
        let fix = self.other_sign(&rem, b);
        let fixed = self.value(&format!("add i64 {rem}, {b}"));
        self.value(&format!("select i1 {fix}, i64 {fixed}, i64 {rem}"))
    }

    /// Whether the remainder is not zero and its sign is not the sign of the divisor.
    fn other_sign(&mut self, rem: &str, divisor: &str) -> String {
        let some = self.value(&format!("icmp ne i64 {rem}, 0"));
        let signs = self.value(&format!("xor i64 {rem}, {divisor}"));
        let differ = self.value(&format!("icmp slt i64 {signs}, 0"));
        self.value(&format!("and i1 {some}, {differ}"))
    }

    fn shift(&mut self, op: BinaryOp, a: &str, places: &str, span: Span) -> String {
        let negative = self.value(&format!("icmp slt i64 {places}, 0"));
        let args = format!("{}, i64 {places}", self.module.text(op.text()));
        self.panic_if(&negative, "dzyga_panic_places", &args, span);
        let far = self.value(&format!("icmp ugt i64 {places}, 63"));
        let near = self.value(&format!("select i1 {far}, i64 63, i64 {places}"));
        if op == BinaryOp::Shr {
            return self.value(&format!("ashr i64 {a}, {near}"));
        }
        let moved = self.value(&format!("shl i64 {a}, {near}"));
        let back = self.value(&format!("ashr i64 {moved}, {near}"));
        let lost = self.value(&format!("icmp ne i64 {back}, {a}"));
        let bad = self.value(&format!("or i1 {far}, {lost}"));
        let some = self.value(&format!("icmp ne i64 {a}, 0"));
        let bad = self.value(&format!("and i1 {some}, {bad}"));
        let args = format!("i64 {a}, i64 {places}");
        self.panic_if(&bad, "dzyga_panic_shift", &args, span);
        moved
    }

    /// `<=>`: -1, 0 or 1.
    fn order(&mut self, less: &str, greater: &str, a: &str, b: &str) -> String {
        let less = self.value(&format!("{less} {a}, {b}"));
        let greater = self.value(&format!("{greater} {a}, {b}"));
        let less = self.value(&format!("sext i1 {less} to i64"));
        let greater = self.value(&format!("zext i1 {greater} to i64"));
        self.value(&format!("add i64 {less}, {greater}"))
    }

    fn floats(&mut self, op: BinaryOp, a: &str, b: &str, span: Span) -> String {
        let compare = match op {
            BinaryOp::Eq => Some("oeq"),
            BinaryOp::NotEq => Some("une"),
            BinaryOp::Less => Some("olt"),
            BinaryOp::LessEq => Some("ole"),
            BinaryOp::Greater => Some("ogt"),
            BinaryOp::GreaterEq => Some("oge"),
            BinaryOp::Compare => {
                return self.order("fcmp olt double", "fcmp ogt double", a, b);
            }
            _ => None,
        };
        if let Some(compare) = compare {
            return self.value(&format!("fcmp {compare} double {a}, {b}"));
        }
        let result = self.float_result(op, a, b);
        // Infinity and `NaN` go through everything except the divisor: `1 / inf` is 0.
        self.carry(a);
        if !matches!(op, BinaryOp::Div | BinaryOp::Rem) {
            self.carry(b);
        }
        let (a, b) = (a.to_string(), b.to_string());
        self.group.push(FloatOp {
            kind: FloatKind::Binary { op, a, b, span },
            result: result.clone(),
            carried: false,
        });
        if self.group.len() == MAX_GROUP {
            self.flush();
        }
        result
    }

    /// The result without checks: division by zero gives infinity or `NaN`.
    fn float_result(&mut self, op: BinaryOp, a: &str, b: &str) -> String {
        let name = match op {
            BinaryOp::Add => "fadd",
            BinaryOp::Sub => "fsub",
            BinaryOp::Mul => "fmul",
            BinaryOp::Div => "fdiv",
            BinaryOp::Rem => "frem",
            _ => unreachable!("types do not let it through"),
        };
        let result = self.value(&format!("{name} double {a}, {b}"));
        if op != BinaryOp::Rem {
            return result;
        }
        let some = self.value(&format!("fcmp one double {result}, 0.0"));
        let below = self.value(&format!("fcmp olt double {result}, 0.0"));
        let divisor = self.value(&format!("fcmp olt double {b}, 0.0"));
        let differ = self.value(&format!("xor i1 {below}, {divisor}"));
        let fix = self.value(&format!("and i1 {some}, {differ}"));
        let fixed = self.value(&format!("fadd double {result}, {b}"));
        self.value(&format!("select i1 {fix}, double {fixed}, double {result}"))
    }

    fn float_abs(&mut self, value: &str) -> String {
        self.value(&format!("call double @llvm.fabs.f64(double {value})"))
    }

    /// Whether this is infinity or `NaN`.
    fn not_finite(&mut self, value: &str) -> String {
        let size = self.float_abs(value);
        self.value(&format!("fcmp ueq double {size}, {INFINITY}"))
    }

    /// If this is a result from the group, the operation being added spoils its own result too.
    /// `true` if it is from the group.
    fn carry(&mut self, value: &str) -> bool {
        let from = self.group.iter_mut().find(|known| known.result == value);
        from.map(|known| known.carried = true).is_some()
    }

    /// An operation that cannot panic itself. The group needs it only between other operations.
    fn pass_on(&mut self, value: &str, kind: FloatKind, result: &str) {
        if self.carry(value) {
            self.group.push(FloatOp {
                kind,
                result: result.into(),
                carried: false,
            });
        }
    }

    /// Checks all operations of the group at once. This must happen before anything that can be
    /// seen from outside: output, a call, a jump or another check.
    ///
    /// Results that nothing else carries are added together. If the sum is infinity or `NaN`, a
    /// separate function repeats the operations one by one and panics at the right one. When only
    /// the sum itself does not fit, that function finds nothing and the program goes on.
    fn flush(&mut self) {
        let group = std::mem::take(&mut self.group);
        let mut results = group.iter().filter(|op| !op.carried).map(|op| &op.result);
        let Some(first) = results.next() else {
            return;
        };
        let mut sum = first.clone();
        let mut returns = false;
        for result in results {
            sum = self.value(&format!("fadd double {sum}, {result}"));
            returns = true;
        }
        let bad = self.not_finite(&sum);
        let call = self.slow(&group, returns);
        let (slow, good) = (self.name(), self.name());
        self.line(&format!("br i1 {bad}, label %l{slow}, label %l{good}"));
        writeln!(self.text, "l{good}:").unwrap();
        let next = if returns {
            format!("br label %l{good}")
        } else {
            "unreachable".into()
        };
        write!(self.panics, "l{slow}:\n  {call}\n  {next}\n").unwrap();
    }

    /// Writes the function that repeats the group and gives its call.
    fn slow(&mut self, group: &[FloatOp], returns: bool) -> String {
        let text = std::mem::take(&mut self.text);
        let panics = std::mem::take(&mut self.panics);
        // Values from outside the group become parameters.
        let mut own: HashMap<&str, String> = HashMap::new();
        let (mut params, mut args) = (Vec::new(), Vec::new());
        for FloatOp { kind, result, .. } in group {
            let mut operand = |value| {
                let name = own.entry(value).or_insert_with(|| {
                    // A number from the code.
                    if !value.starts_with('%') {
                        return value.to_string();
                    }
                    let name = format!("%x{}", params.len());
                    params.push(format!("double {name}"));
                    args.push(format!("double {value}"));
                    name
                });
                name.clone()
            };
            let again = match kind {
                FloatKind::Neg(value) => {
                    let value = operand(value);
                    self.value(&format!("fneg double {value}"))
                }
                FloatKind::Abs(value) => {
                    let value = operand(value);
                    self.float_abs(&value)
                }
                FloatKind::Binary { op, a, b, span } => {
                    let (a, b) = (operand(a), operand(b));
                    self.checked_float(*op, &a, &b, *span)
                }
            };
            own.insert(result, again);
        }
        self.line(if returns { "ret void" } else { "unreachable" });
        let text = std::mem::replace(&mut self.text, text);
        let panics = std::mem::replace(&mut self.panics, panics);

        // Those that do not fit into registers go through the stack.
        self.slow_args = self.slow_args.max(args.len());
        let id = self.module.slow_count;
        self.module.slow_count += 1;
        let noreturn = if returns { "" } else { " noreturn" };
        writeln!(
            self.module.slow,
            "define internal void @slow{id}({}) cold noinline nounwind{noreturn} {{\n{text}{panics}}}",
            params.join(", ")
        )
        .unwrap();
        format!("call void @slow{id}({})", args.join(", "))
    }

    /// The operation with its own checks.
    fn checked_float(&mut self, op: BinaryOp, a: &str, b: &str, span: Span) -> String {
        if matches!(op, BinaryOp::Div | BinaryOp::Rem) {
            let zero = self.value(&format!("fcmp oeq double {b}, 0.0"));
            self.panic_if(&zero, "dzyga_panic_zero", "", span);
        }
        let result = self.float_result(op, a, b);
        // Operands are always finite here, so the result is infinite only after an overflow.
        let overflow = self.not_finite(&result);
        let args = format!("{}, double {a}, double {b}", self.module.text(op.text()));
        self.panic_if(&overflow, "dzyga_panic_float", &args, span);
        result
    }

    fn method(&mut self, id: VarId, name: &str, span: Span) -> String {
        if let Ty::Array(_) = self.ty(id) {
            return self.array_method(id, name);
        }
        let value = self.load(id);
        let round = match (self.ty(id), name) {
            (Ty::Int, "to_f") => return self.value(&format!("sitofp i64 {value} to double")),
            (Ty::Float, "abs") => {
                let result = self.float_abs(&value);
                self.pass_on(&value, FloatKind::Abs(value.clone()), &result);
                return result;
            }
            (Ty::Int, "abs") => {
                let smallest = self.is_smallest(&value);
                let args = format!("i64 {value}");
                self.panic_if(&smallest, "dzyga_panic_abs", &args, span);
                let minus = self.value(&format!("sub i64 0, {value}"));
                let below = self.value(&format!("icmp slt i64 {value}, 0"));
                return self.value(&format!("select i1 {below}, i64 {minus}, i64 {value}"));
            }
            (_, "to_i") => "trunc",
            (_, name) => name,
        };
        let whole = self.value(&format!("call double @llvm.{round}.f64(double {value})"));
        let low = self.value(&format!("fcmp olt double {whole}, {INT_MIN}"));
        let high = self.value(&format!("fcmp oge double {whole}, {INT_LIMIT}"));
        let outside = self.value(&format!("or i1 {low}, {high}"));
        let args = format!("{}, double {value}", self.module.text(name));
        self.panic_if(&outside, "dzyga_panic_to_int", &args, span);
        self.value(&format!("fptosi double {whole} to i64"))
    }
}
