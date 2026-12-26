//! Structs lie in memory as `{ ... }` in the order of their fields, a nested struct lies right in
//! the field. A value has its own copy, a place before a dot is a pointer to where the struct lies.

use std::fmt::Write;

use dzyga_ir::{
    BinaryOp, ClassId, FieldId, FuncId, InstrKind, Ty, Use, VarId, Written, arrange, own_operator,
};
use dzyga_runtime::MAX_CALLS;
use dzyga_syntax::Span;

use super::parts::{in_memory, is_empty};
use super::{Code, EQUAL_FRAME, Module, is_stored, llvm};
use crate::structs::{Size, class, has_self, method, size_of, visit};

/// Structs up to this many numbers go to functions and back by value, the others by pointer.
const BY_VALUE: u64 = 16;

/// How a function gets a parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Passing {
    Value,
    /// A pointer to a struct that the function only reads: it makes its own copy.
    Copied,
    /// A pointer to the struct itself.
    Place,
    /// The struct can lie in an array that grows while the function runs. So this is two values:
    /// where the pointer to the elements lies, and how far from there the struct is.
    Moving,
}

/// A ready argument or a result.
#[derive(Clone)]
pub struct Given {
    pub ty: Ty,
    /// The value, for a struct and for `T?` the pointer to it.
    pub code: String,
    /// The variable where a method finds its `self`. We look for it right before the call: the
    /// default values of parameters could move the struct.
    receiver: Option<VarId>,
}

impl Given {
    pub fn new(ty: Ty, code: String) -> Self {
        Self {
            ty,
            code,
            receiver: None,
        }
    }
}

impl Module<'_> {
    pub fn size(&mut self, ty: Ty) -> Size {
        size_of(self.program, ty, &mut self.sizes)
    }

    fn is_small(&mut self, ty: Ty) -> bool {
        self.size(ty).values <= BY_VALUE
    }

    pub fn passing(&mut self, func: FuncId, param: usize) -> Passing {
        let function = &self.program.functions[func];
        let ty = function.vars[param].ty;
        if !in_memory(ty) {
            return Passing::Value;
        }
        let is_self = param == 0 && has_self(function);
        let is_default = function.is_default;
        let is_small = self.is_small(ty);
        let (true, Ty::Struct(class)) = (is_self, ty) else {
            return match is_small {
                _ if is_default => Passing::Place,
                true => Passing::Value,
                false => Passing::Copied,
            };
        };
        let moves = self.touched.moves(self.program, func, class);
        let is_written = self.touched.writes(self.program, func, class);
        if self.touched.is_copying(func) && !self.changing.contains(&func) {
            return match is_small {
                true => Passing::Value,
                false if moves || is_written => Passing::Copied,
                // Nothing changes `self` while such a method runs, so it needs no copy.
                false => Passing::Place,
            };
        }
        let is_place = is_default || is_written || self.changing.contains(&func);
        match is_small && !is_place {
            true => Passing::Value,
            false if moves => Passing::Moving,
            false => Passing::Place,
        }
    }

    /// Whether a function writes such a result through a pointer.
    pub fn is_big(&mut self, ty: Ty) -> bool {
        in_memory(ty) && !self.is_small(ty)
    }

    pub fn own_equal(&mut self, id: ClassId, func: FuncId) -> String {
        // The comparison itself takes a call too.
        let limit = MAX_CALLS - 1;
        let mut body = format!(
            "  %deep = icmp ugt i32 %calls, {limit}\n  br i1 %deep, label %bad, label %good\nbad:\n  \
             call void @dzyga_panic_deep(ptr %site)\n  unreachable\ngood:\n  \
             %inside = add nuw i32 %calls, 2\n"
        );
        let mut args = String::new();
        for (param, side) in ["a", "b"].into_iter().enumerate() {
            let ty = self.program.functions[func].vars[param].ty;
            let mut from = format!("%{side}");
            if let Ty::Optional(_) = ty {
                // `def ==(other : T?)`
                let whole = llvm(ty);
                writeln!(
                    body,
                    "  %o{side} = alloca {whole}\n  %w{side} = load %s{id}, ptr %{side}\n  \
                     store %s{id} %w{side}, ptr %o{side}\n  \
                     %f{side} = getelementptr inbounds {whole}, ptr %o{side}, i32 0, i32 1\n  \
                     store i1 true, ptr %f{side}"
                )
                .unwrap();
                from = format!("%o{side}");
            }
            if self.passing(func, param) == Passing::Value {
                let value = self.small_value(ty, &from, side, &mut body);
                write!(args, "{} {value}, ", llvm(ty)).unwrap();
            } else {
                write!(args, "ptr {from}, ").unwrap();
            }
        }
        if self.blaming.contains(&func) {
            args.push_str("ptr %site, ");
        }
        if self.allocating.contains(&func) {
            args.push_str("ptr %heap, ");
        }
        writeln!(
            body,
            "  %same = call i1 @f{func}({args}i32 %inside)\n  ret i1 %same"
        )
        .unwrap();
        body
    }

    /// Reads a small struct number by number: `clang` understands this better than one big read.
    /// `prefix` makes the names different.
    pub fn small_value(&self, whole: Ty, from: &str, prefix: &str, body: &mut String) -> String {
        let mut value = "undef".to_string();
        let whole_ty = llvm(whole);
        for (i, (path, ty)) in self.leaves(whole).into_iter().enumerate() {
            let (steps, places) = path_text(&path);
            let name = format!("%{prefix}.{i}");
            writeln!(
                body,
                "  {name}p = getelementptr inbounds {whole_ty}, ptr {from}, i32 0{steps}\n  \
                 {name}v = load {ty}, ptr {name}p\n  \
                 {name}s = insertvalue {whole_ty} {value}, {ty} {name}v{places}",
                ty = llvm(ty)
            )
            .unwrap();
            value = format!("{name}s");
        }
        value
    }

    /// The way to every number in a small struct.
    fn leaves(&self, ty: Ty) -> Vec<(Vec<FieldId>, Ty)> {
        if !in_memory(ty) {
            return match is_empty(ty) {
                true => Vec::new(),
                false => vec![(Vec::new(), ty)],
            };
        }
        // There can be a great many empty structs inside each other.
        if self.sizes.get(&ty).is_some_and(|size| size.values == 0) {
            return Vec::new();
        }
        let parts = self.fields(ty);
        let mut found = Vec::new();
        for (i, part) in parts.into_iter().enumerate() {
            let inner = self.leaves(part).into_iter();
            found.extend(inner.map(|(path, ty)| ([vec![i], path].concat(), ty)));
        }
        found
    }
}

/// The path for `getelementptr` and for `insertvalue`.
fn path_text(path: &[FieldId]) -> (String, String) {
    let steps = path.iter().map(|step| format!(", i32 {step}"));
    let places = path.iter().map(|step| format!(", {step}"));
    (steps.collect(), places.collect())
}

impl Code<'_, '_> {
    /// Fields, methods and operators of a struct.
    pub fn with_struct(&mut self, target: VarId, kind: &InstrKind, span: Span) -> bool {
        match kind {
            // The fields get their values right after this.
            InstrKind::New(_) => {}
            InstrKind::Field {
                object,
                class,
                field,
            } => {
                let place = match self.ty(*object) {
                    Ty::Class(_) => {
                        let object = self.kept_object(target, *object);
                        self.object_field(*class, &object, *field)
                    }
                    _ => self.field_pointer(*class, *object, *field),
                };
                let ty = self.module.program.classes[*class].fields[*field].ty;
                self.read(target, ty, &place);
            }
            InstrKind::SetField {
                object,
                class,
                field,
                value,
            } => {
                if let Ty::Class(_) = self.ty(*object) {
                    self.write_object(*class, *object, *field, *value);
                    return false;
                }
                let object = self.pointer(*object);
                self.write_field(*class, &object, *field, *value);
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
            }
            InstrKind::Index {
                target: x, args, ..
            } => self.struct_index(target, "[]", *x, args, span),
            InstrKind::SetIndex {
                target: x, args, ..
            } => self.struct_index(target, "[]=", *x, args, span),
            InstrKind::Binary {
                op, left, right, ..
            } => {
                let Ty::Struct(id) = self.ty(*left) else {
                    unreachable!("only structs get here");
                };
                self.struct_operator(target, *op, id, [*left, *right], span);
            }
            InstrKind::Method { args, written, .. } => {
                self.struct_method(target, kind, args, written, span);
            }
            InstrKind::Member { .. } => {
                self.struct_method(target, kind, &[], &Written::default(), span);
            }
            _ => unreachable!("only structs get here"),
        }
        false
    }

    /// Where the struct of this variable lies.
    pub fn pointer(&mut self, id: VarId) -> String {
        if self.arrays.is_step(id) {
            self.step(id)
        } else if self.places.contains(&id) {
            format!("%q{id}")
        } else if self.borrowed.contains(&id) {
            format!("%p{id}")
        } else {
            format!("%v{id}")
        }
    }

    /// Copies a value that lies in memory.
    pub fn copy_memory(&mut self, ty: Ty, from: &str, to: &str) {
        let ty = llvm(ty);
        self.line(&format!(
            "call void @llvm.memcpy.p0.p0.i64(ptr {to}, ptr {from}, i64 ptrtoint (ptr \
             getelementptr ({ty}, ptr null, i32 1) to i64), i1 false)"
        ));
    }

    pub fn field_pointer(&mut self, class: ClassId, object: VarId, field: FieldId) -> String {
        let object = self.pointer(object);
        self.field_of(class, &object, field)
    }

    pub fn field_of(&mut self, class: ClassId, object: &str, field: FieldId) -> String {
        self.part_of(Ty::Struct(class), object, field)
    }

    pub fn small_value(&mut self, ty: Ty, from: &str) -> String {
        let prefix = format!("n{}", self.name());
        self.module.small_value(ty, from, &prefix, &mut self.text)
    }

    /// Writes a value of parts that came by value to memory.
    pub fn unpack(&mut self, whole: Ty, value: &str, to: &str) {
        let leaves = self.module.leaves(whole);
        let whole = llvm(whole);
        for (path, ty) in leaves {
            let (steps, places) = path_text(&path);
            let part = self.value(&format!("extractvalue {whole} {value}{places}"));
            let place = self.value(&format!(
                "getelementptr inbounds {whole}, ptr {to}, i32 0{steps}"
            ));
            self.line(&format!("store {} {part}, ptr {place}", llvm(ty)));
        }
    }

    /// Room for a value that is not in a variable of the function.
    pub fn room(&mut self, ty: Ty) -> String {
        let name = format!("%n{}", self.name());
        self.place_for(&name, ty);
        self.count(ty);
        name
    }

    /// Reads the value of type `from` from this pointer into the variable, or remembers the pointer
    /// if the variable is a place.
    pub fn read(&mut self, target: VarId, from: Ty, pointer: &str) {
        let stored = self.stored[target];
        // `step` finds it when somebody needs it.
        if self.arrays.is_step(target) {
            return;
        }
        if self.places.contains(&target) {
            let ty = llvm(stored);
            return self.line(&format!(
                "%q{target} = getelementptr {ty}, ptr {pointer}, i32 0"
            ));
        }
        if from == Ty::Nil || stored == Ty::Nil {
            return self.set_nil(target);
        }
        if let (Ty::Optional(_), Ty::Optional(_)) = (from, stored) {
            self.known.remove(&target);
            return self.convert(from, pointer, stored, &format!("%v{target}"));
        }
        // From here on there certainly is a value.
        match self.module.bare(stored) {
            ty if in_memory(ty) => {
                let to = self.pointer(target);
                self.convert(from, pointer, ty, &to);
                self.is_written(target);
            }
            ty => {
                let value = self.value(&format!("load {}, ptr {pointer}", llvm(ty)));
                self.store(target, ty, &value);
            }
        }
    }

    /// The value for a parameter or a field of type `want`.
    pub fn given(&mut self, id: VarId, want: Ty) -> Given {
        let stored = self.stored[id];
        let code = match (self.ty(id), want) {
            // A pointer to `T?` is also a pointer to `T`.
            _ if in_memory(want) && (stored == want || self.module.bare(stored) == want) => {
                self.pointer(id)
            }
            _ if in_memory(want) => {
                let room = self.room(want);
                self.write_value(id, want, &room);
                room
            }
            (Ty::Array(_), _) => self.header(id),
            // An integer from the code.
            (Ty::Int, Ty::Float) => self.load_float(id),
            _ => self.load(id),
        };
        Given::new(want, code)
    }

    /// Where a struct is that can move: the place of the pointer and the number of bytes after it.
    fn mover(&mut self, id: VarId) -> [String; 2] {
        if self.arrays.is_step(id) {
            return self.step_parts(id);
        }
        let pointer = self.pointer(id);
        let room = format!("%n{}", self.name());
        writeln!(self.rooms, "  {room} = alloca ptr").unwrap();
        self.frame = self.frame.saturating_add(8);
        self.line(&format!("store ptr {pointer}, ptr {room}"));
        [room, "0".into()]
    }

    /// Writes the value of a variable to this pointer.
    pub fn write_value(&mut self, value: VarId, ty: Ty, pointer: &str) {
        if is_empty(ty) {
            return;
        }
        if !in_memory(ty) {
            let value = self.given(value, ty).code;
            return self.line(&format!("store {} {value}, ptr {pointer}", llvm(ty)));
        }
        match self.stored[value] {
            stored if in_memory(stored) => {
                let from = self.pointer(value);
                self.convert(stored, &from, ty, pointer);
            }
            stored if is_empty(stored) => self.convert(stored, "", ty, pointer),
            _ => match (self.module.bare(ty), ty) {
                // It becomes a variant.
                (Ty::Enum(_), _) => {
                    let symbol = self.load(value);
                    self.put(Ty::Symbol, &symbol, ty, pointer);
                }
                (bare, _) => {
                    self.write_value(value, bare, pointer);
                    self.set_there(ty, pointer, "true");
                }
            },
        }
    }

    pub fn write_field(&mut self, class: ClassId, object: &str, field: FieldId, value: VarId) {
        let place = self.field_of(class, object, field);
        let ty = self.module.program.classes[class].fields[field].ty;
        self.write_value(value, ty, &place);
    }

    /// How many calls `dzyga run` makes to get from this function to the code here.
    pub fn depth(&self) -> usize {
        let from = self.function.inlined.get(self.place.0);
        from.map_or(0, |from| from.depth)
    }

    /// Panics if there is no room for this many more calls.
    pub fn check_depth(&mut self, calls: usize, span: Span) {
        // Blocks inside each other are never that many.
        let limit = (MAX_CALLS + 1).saturating_sub(calls);
        let deep = self.value(&format!("icmp ugt i32 %calls, {limit}"));
        self.panic_if(&deep, "dzyga_panic_deep", "", span);
    }

    /// Calls a function, `calls` is how many calls this takes. A struct goes to `room`. `None` if
    /// there is no result.
    fn call_ready(
        &mut self,
        func: FuncId,
        args: &[Given],
        calls: usize,
        room: Option<String>,
        span: Span,
    ) -> Option<Given> {
        // `dzyga run` makes no call where there is a bridge.
        let is_bridge = self.module.program.functions[func].is_bridge;
        let calls = self.depth() + calls - usize::from(is_bridge);
        if calls > 0 {
            self.check_depth(calls, span);
        }
        self.check_shared(func, args, span);
        let ty = self.module.program.functions[func].result;
        let is_big = self.module.is_big(ty);
        let room = match in_memory(ty) {
            true => room.unwrap_or_else(|| self.room(ty)),
            false => String::new(),
        };
        let mut values = String::new();
        if is_big {
            write!(values, "ptr {room}, ").unwrap();
        }
        for (i, Given { ty, code, receiver }) in args.iter().enumerate() {
            let passing = self.module.passing(func, i);
            let code = match receiver {
                Some(id) if passing == Passing::Moving => {
                    let [holder, offset] = self.mover(*id);
                    write!(values, "ptr {holder}, i64 {offset}, ").unwrap();
                    continue;
                }
                Some(id) => &self.pointer(*id),
                None => code,
            };
            match (ty, passing) {
                (ty, Passing::Value) if in_memory(*ty) => {
                    let value = self.small_value(*ty, code);
                    write!(values, "{} {value}, ", llvm(*ty)).unwrap();
                }
                (ty, _) if in_memory(*ty) => write!(values, "ptr {code}, ").unwrap(),
                _ => write!(values, "{} {code}, ", llvm(*ty)).unwrap(),
            }
        }
        if self.module.blaming.contains(&func) {
            let blame = self.blame.take();
            let site = blame.unwrap_or_else(|| self.site_of(span));
            write!(values, "{site}, ").unwrap();
        }
        if self.module.allocating.contains(&func) {
            values.push_str(self.heap());
        }
        let calls = self.value(&format!("add nuw i32 %calls, {calls}"));
        let result = if is_big { "void".into() } else { llvm(ty) };
        let call = format!("call {result} @f{func}({values}i32 {calls})");
        if is_big {
            self.line(&call);
            return Some(Given::new(ty, room));
        }
        if in_memory(ty) {
            let value = self.value(&call);
            self.unpack(ty, &value, &room);
            return Some(Given::new(ty, room));
        }
        if is_stored(ty) {
            let code = self.value(&call);
            return Some(Given::new(ty, code));
        }
        self.line(&call);
        None
    }

    /// Checks `invariant` of an object. `blame` is the site for the message, the caller if there is
    /// none.
    pub fn call_invariant(
        &mut self,
        func: FuncId,
        object: Given,
        blame: Option<String>,
        span: Span,
    ) {
        self.blame = blame;
        self.call_ready(func, &[object], 1, None, span);
    }

    /// Calls a function, its result goes to `target`.
    fn call_into(&mut self, target: VarId, func: FuncId, args: &[Given], calls: usize, span: Span) {
        let result = self.module.program.functions[func].result;
        let is_same = in_memory(result) && self.stored[target] == result;
        let room = is_same.then(|| format!("%v{target}"));
        let result = self.call_ready(func, args, calls, room, span);
        self.known.remove(&target);
        let Some(Given { ty, code, .. }) = result else {
            return self.set_nil(target);
        };
        let wanted = self.module.bare(self.stored[target]);
        if in_memory(ty) && !is_same && wanted != Ty::Never {
            self.read(target, ty, &code);
        } else if is_stored(ty) && is_stored(wanted) {
            self.store(target, ty, &code);
        }
    }

    /// A direct call. If `self` is a place, it is read only here: the arguments could change it.
    pub fn call(&mut self, target: VarId, func: FuncId, args: &[VarId], span: Span) {
        let args = self.own_args(func, args);
        self.call_into(target, func, &args, 1, span);
    }

    fn own_args(&mut self, func: FuncId, args: &[VarId]) -> Vec<Given> {
        let function = &self.module.program.functions[func];
        let self_arg = args.first().copied();
        let args = args.iter().zip(&function.vars);
        let mut given: Vec<Given> = args.map(|(arg, var)| self.given(*arg, var.ty)).collect();
        if let (true, Some(first), Some(id)) = (has_self(function), given.first_mut(), self_arg) {
            first.receiver = Some(id);
        }
        given
    }

    /// `x.name(...)` for a struct.
    fn struct_method(
        &mut self,
        target: VarId,
        kind: &InstrKind,
        args: &[VarId],
        written: &Written,
        span: Span,
    ) {
        let (InstrKind::Method {
            receiver: object, ..
        }
        | InstrKind::Member { object, .. }) = kind
        else {
            unreachable!("only method calls get here");
        };
        let found = method(self.module.program, self.function, kind);
        let (id, class, found) = found.expect("types do not let it through");
        let receiver = self.pointer(*object);
        let method = match found {
            Use::Method(found) => &class.methods[found],
            Use::Field(field) => {
                let place = self.field_of(id, &receiver, field);
                return self.read(target, class.fields[field].ty, &place);
            }
            Use::With => {
                let classes = &self.module.program.classes;
                // Fields of a struct are all its own.
                let own = class.fields.first().map(|field| field.owner);
                let own = own.filter(|_| !self.function.inlined.is_empty());
                let from = own.or(self.function.class);
                let fields = class.with_fields(classes, args.len(), written, from);
                self.check_depth(self.depth() + 1, span);
                let copy = format!("%v{target}");
                self.copy_memory(Ty::Struct(id), &receiver, &copy);
                for (field, arg) in fields.expect("types do not let it through") {
                    self.write_field(id, &copy, field, args[arg]);
                }
                return;
            }
            Use::Common => unreachable!("`check` does not let it through"),
        };
        let places = arrange(&method.params, "", args.len(), written);
        let places = places.expect("types do not let it through");
        let mut ready = vec![Given {
            receiver: Some(*object),
            ..Given::new(Ty::Struct(id), receiver)
        }];
        for (param, place) in method.params.iter().zip(places) {
            let value = if let Some(arg) = place {
                self.given(args[arg], param.ty)
            } else {
                let default = param.default.expect("types do not let it through");
                // The default value is computed inside the call of the method.
                let value = self.call_ready(default, &ready, 2, None, span);
                if let Some(Given {
                    ty: ty @ (Ty::Text | Ty::Array(_) | Ty::Class(_)),
                    code,
                    ..
                }) = &value
                {
                    // The next default values can take memory.
                    let room = self.room(*ty);
                    self.line(&format!("store ptr {code}, ptr {room}"));
                }
                self.ready_optional(value, param.ty)
            };
            ready.push(value);
        }
        self.call_into(target, method.func, &ready, 1, span);
    }

    /// `x op value` for a struct.
    fn struct_operator(
        &mut self,
        target: VarId,
        op: BinaryOp,
        id: ClassId,
        sides: [VarId; 2],
        span: Span,
    ) {
        if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) {
            let mut same = self.equal_in_memory([Ty::Struct(id); 2], sides, span);
            if op == BinaryOp::NotEq {
                same = self.value(&format!("xor i1 {same}, true"));
            }
            return self.store(target, Ty::Bool, &same);
        }
        let method = own_operator(&self.module.program.classes[id], op);
        let func = method.expect("types do not let it through").func;
        let args = self.own_args(func, &sides);
        if op != BinaryOp::Compare && !op.is_order() {
            return self.call_into(target, func, &args, 1, span);
        }
        let order = self.call_ready(func, &args, 2, None, span);
        let order = order.expect("`<=>` returns `Int`").code;
        let compare = match op {
            BinaryOp::Less => "slt",
            BinaryOp::LessEq => "sle",
            BinaryOp::Greater => "sgt",
            BinaryOp::GreaterEq => "sge",
            _ => return self.store(target, Ty::Int, &order),
        };
        let result = self.value(&format!("icmp {compare} i64 {order}, 0"));
        self.store(target, Ty::Bool, &result);
    }

    /// How much stack the copies for `def ==(other : T?)` take, see `own_equal`.
    fn optional_sides(&mut self, ty: Ty) -> u64 {
        let program = self.module.program;
        let mut sides = Vec::new();
        visit(program, ty, |ty| {
            let own = class(program, ty).and_then(|(_, class)| class.method("=="));
            let vars = own.map(|own| &program.functions[own.func].vars[..2]);
            let types = vars.into_iter().flatten().map(|var| var.ty);
            sides.extend(types.filter(|ty| matches!(ty, Ty::Optional(_))));
            own.is_none()
        });
        let sizes = sides.into_iter().map(|ty| self.module.size(ty).bytes);
        sizes.fold(0, u64::saturating_add)
    }

    /// Whether two values in memory are equal, these are their types without `?`.
    pub fn equal_in_memory(&mut self, types: [Ty; 2], sides: [VarId; 2], span: Span) -> String {
        self.flush();
        let places = sides.map(|side| match self.module.bare(self.ty(side)) {
            Ty::Array(_) => self.header(side),
            Ty::Class(_) => self.load(side),
            _ => self.pointer(side),
        });
        if let Some(same) = self.equal_deep(types, &places, span) {
            return same;
        }
        let equal = self.module.equal(types[0], types[1]);
        // Comparing goes as deep as the values are nested, and an own `==` can call us again.
        let depth = self.module.size(types[0]).depth as u64;
        let frame = self
            .optional_sides(types[0])
            .saturating_add(EQUAL_FRAME * depth);
        self.compared_frame = self.compared_frame.max(frame);
        let [a, b] = places;
        let site = self.site_of(span);
        let calls = self.calls();
        let heap = self.module.equal_context(types[0]);
        self.value(&format!(
            "call i1 {equal}({heap}ptr {a}, ptr {b}, {site}, i32 {calls})"
        ))
    }

    /// `x[args]` and `x[args] = value` for a struct, `name` is the operator.
    fn struct_index(
        &mut self,
        target: VarId,
        name: &str,
        object: VarId,
        args: &[VarId],
        span: Span,
    ) {
        let Ty::Struct(id) = self.ty(object) else {
            unreachable!("only structs get here");
        };
        let method = self.module.program.classes[id].method(name);
        let func = method.expect("types do not let it through").func;
        self.call(target, func, &[&[object], args].concat(), span);
    }
}
