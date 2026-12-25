//! Structs lie in memory as `{ ... }` in the order of their fields, a nested struct lies right in
//! the field. A value has its own copy, a place before a dot is a pointer to where the struct lies.

use std::fmt::Write;

use dzyga_ir::{
    Access, BinaryOp, ClassId, FieldId, FuncId, InstrKind, Ty, Use, VarId, Written, arrange,
    own_operator,
};
use dzyga_runtime::MAX_CALLS;
use dzyga_syntax::Span;

use super::nil::in_memory;
use super::{Code, EQUAL_FRAME, Module, is_stored, llvm};
use crate::check::is_field;
use crate::structs::{Size, has_self, measure, method, size_of, visit};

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
}

/// A ready argument or a result.
#[derive(Clone)]
pub struct Given {
    pub ty: Ty,
    /// The value, for a struct and for `T?` the pointer to it.
    pub code: String,
}

impl Module<'_> {
    pub fn size(&mut self, ty: Ty) -> Size {
        size_of(&self.program.types, ty, |id| {
            if !self.sizes.contains_key(&id) {
                measure(self.program, id, &mut self.sizes);
            }
            self.sizes[&id]
        })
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
        if function.is_default || is_self && self.changing.contains(&func) {
            return Passing::Place;
        }
        match self.is_small(ty) {
            true => Passing::Value,
            // Nothing changes `self` while such a method runs, so it needs no copy.
            false if is_self => Passing::Place,
            false => Passing::Copied,
        }
    }

    /// Whether a function writes such a result through a pointer.
    pub fn is_big(&mut self, ty: Ty) -> bool {
        in_memory(ty) && !self.is_small(ty)
    }

    /// Descriptions of all structs. A type that nobody uses costs nothing.
    pub fn layouts(&self) -> String {
        let mut text = String::new();
        for (id, class) in self.program.classes.numbered() {
            // Only `Pair(Int, Float)` has a place for its values, `Pair` has none.
            let types = &self.program.types;
            let is_generic = types.params_of(Ty::Struct(id)).is_some();
            let known = class.fields.iter().all(|field| is_field(types, field.ty));
            if class.is_struct() && known && !is_generic {
                let fields: Vec<_> = class.fields.iter().map(|field| llvm(field.ty)).collect();
                writeln!(text, "%s{id} = type {{ {} }}", fields.join(", ")).unwrap();
            } else {
                writeln!(text, "%s{id} = type opaque").unwrap();
            }
        }
        text
    }

    /// The function that adds this struct to the line being printed.
    pub fn show(&mut self, id: ClassId) -> String {
        let name = format!("@show{id}");
        if !self.shown.insert(id) {
            return name;
        }
        let class = &self.program.classes[id];
        let mut body = String::new();
        let mut before = format!("{}(", class.name);
        let visible = class.fields.iter().enumerate();
        let visible = visible.filter(|(_, field)| field.access != Access::Private);
        for (i, field) in visible {
            let text = self.text(&format!("{before}{}: ", field.name));
            before = ", ".into();
            writeln!(
                body,
                "  call void @dzyga_text({text})\n  \
                 %p{i} = getelementptr inbounds %s{id}, ptr %x, i32 0, i32 {i}"
            )
            .unwrap();
            if let Ty::Struct(inner) = field.ty {
                let show = self.show(inner);
                writeln!(body, "  call void {show}(ptr %p{i})").unwrap();
            } else if let Ty::Optional(inner) = field.ty {
                let show = self.show_optional(inner);
                writeln!(body, "  call void {show}(ptr %p{i})").unwrap();
            } else {
                let add = add_value(field.ty, &format!("%v{i}"));
                let ty = llvm(field.ty);
                writeln!(body, "  %v{i} = load {ty}, ptr %p{i}\n  {add}").unwrap();
            }
        }
        let end = if before == ", " {
            ")"
        } else {
            &*(before + ")")
        };
        let end = self.text(end);
        writeln!(
            self.helpers,
            "define internal void {name}(ptr %x) nounwind {{\n{body}  \
             call void @dzyga_text({end})\n  ret void\n}}"
        )
        .unwrap();
        name
    }

    /// The function that compares two structs. `%site` is the place of the comparison, for a
    /// `panic` about deep recursion.
    pub fn equal(&mut self, id: ClassId) -> String {
        let name = format!("@equal{id}");
        if !self.compared.insert(id) {
            return name;
        }
        let class = &self.program.classes[id];
        let body = match class.method("==") {
            Some(own) => self.own_equal(id, own.func),
            None => self.equal_fields(id),
        };
        writeln!(
            self.helpers,
            "define internal i1 {name}(ptr %a, ptr %b, ptr %site, i32 %calls) nounwind {{\n{body}}}"
        )
        .unwrap();
        name
    }

    fn own_equal(&mut self, id: ClassId, func: FuncId) -> String {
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
        writeln!(
            body,
            "  %same = call i1 @f{func}({args}i32 %inside)\n  ret i1 %same"
        )
        .unwrap();
        body
    }

    /// Compares the fields left to right until the first difference.
    fn equal_fields(&mut self, id: ClassId) -> String {
        let mut body = String::new();
        let fields = &self.program.classes[id].fields;
        for (i, field) in fields.iter().enumerate() {
            for side in ["a", "b"] {
                writeln!(
                    body,
                    "  %{side}{i} = getelementptr inbounds %s{id}, ptr %{side}, i32 0, i32 {i}"
                )
                .unwrap();
            }
            let ty = llvm(field.ty);
            let same = if let Ty::Struct(inner) = field.ty {
                let equal = self.equal(inner);
                format!("call i1 {equal}(ptr %a{i}, ptr %b{i}, ptr %site, i32 %calls)")
            } else if let Ty::Optional(inner) = field.ty {
                let equal = self.equal_optionals(inner);
                format!("call i1 {equal}(ptr %a{i}, ptr %b{i}, ptr %site, i32 %calls)")
            } else {
                for side in ["a", "b"] {
                    writeln!(body, "  %{side}v{i} = load {ty}, ptr %{side}{i}").unwrap();
                }
                format!("{} {ty} %av{i}, %bv{i}", same_values(field.ty))
            };
            writeln!(
                body,
                "  %same{i} = {same}\n  br i1 %same{i}, label %next{i}, label %differ\nnext{i}:"
            )
            .unwrap();
        }
        body.push_str("  ret i1 true\n");
        if !fields.is_empty() {
            body.push_str("differ:\n  ret i1 false\n");
        }
        body
    }

    /// Reads a small struct number by number: `clang` understands this better than one big read.
    /// `prefix` makes the names different.
    fn small_value(&self, whole: Ty, from: &str, prefix: &str, body: &mut String) -> String {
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
        let parts = match ty {
            // There can be a great many empty structs inside each other.
            Ty::Struct(id) if self.sizes[&id].values == 0 => Vec::new(),
            Ty::Struct(id) => {
                let fields = self.program.classes[id].fields.iter();
                fields.map(|field| field.ty).collect()
            }
            Ty::Optional(id) => vec![self.program.types.item(id), Ty::Bool],
            ty => return vec![(Vec::new(), ty)],
        };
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

/// The instruction that compares two numbers or `Bool`s.
pub fn same_values(ty: Ty) -> &'static str {
    match ty {
        Ty::Float => "fcmp oeq",
        _ => "icmp eq",
    }
}

/// The call that adds a number or a `Bool` to the line being printed.
pub fn add_value(ty: Ty, value: &str) -> String {
    let (name, arg) = match ty {
        Ty::Int => ("int", "i64"),
        Ty::Float => ("float", "double"),
        _ => ("bool", "i1 zeroext"),
    };
    format!("call void @dzyga_text_{name}({arg} {value})")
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
                let place = self.field_pointer(*class, *object, *field);
                let ty = self.module.program.classes[*class].fields[*field].ty;
                self.read(target, ty, &place);
            }
            InstrKind::SetField {
                object,
                class,
                field,
                value,
            } => {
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

    /// Copies a struct or a `T?`.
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
        self.value(&format!(
            "getelementptr inbounds %s{class}, ptr {object}, i32 0, i32 {field}"
        ))
    }

    pub fn small_value(&mut self, ty: Ty, from: &str) -> String {
        let prefix = format!("n{}", self.name());
        self.module.small_value(ty, from, &prefix, &mut self.text)
    }

    /// Writes a struct or a `T?` that came by value to memory.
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
        writeln!(self.rooms, "  {name} = alloca {}", llvm(ty)).unwrap();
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
            return self.copy_memory(stored, pointer, &format!("%v{target}"));
        }
        // From here on there certainly is a value.
        match self.module.bare(stored) {
            ty @ Ty::Struct(_) => {
                let to = self.pointer(target);
                self.copy_memory(ty, pointer, &to);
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
        let code = match (self.ty(id), want) {
            (_, Ty::Optional(_)) if self.stored[id] == want => self.pointer(id),
            (_, Ty::Optional(_)) => {
                let room = self.room(want);
                self.write_optional(id, want, &room);
                room
            }
            (Ty::Struct(_), _) => self.pointer(id),
            (Ty::Array(_), _) => self.header(id),
            // An integer from the code.
            (Ty::Int, Ty::Float) => self.load_float(id),
            _ => self.load(id),
        };
        Given { ty: want, code }
    }

    /// Writes the value of a variable to this pointer.
    pub fn write_value(&mut self, value: VarId, ty: Ty, pointer: &str) {
        if let Ty::Optional(_) = ty {
            return self.write_optional(value, ty, pointer);
        }
        if ty == Ty::Nil {
            return;
        }
        let value = self.given(value, ty).code;
        match ty {
            Ty::Struct(_) => self.copy_memory(ty, &value, pointer),
            ty => self.line(&format!("store {} {value}, ptr {pointer}", llvm(ty))),
        }
    }

    pub fn write_field(&mut self, class: ClassId, object: &str, field: FieldId, value: VarId) {
        let place = self.field_of(class, object, field);
        let ty = self.module.program.classes[class].fields[field].ty;
        self.write_value(value, ty, &place);
    }

    /// Panics if there is no room for this many more calls.
    fn check_depth(&mut self, calls: usize, span: Span) {
        let limit = MAX_CALLS - (calls - 1);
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
        self.check_depth(calls, span);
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
        for (i, Given { ty, code }) in args.iter().enumerate() {
            match (ty, self.module.passing(func, i)) {
                (Ty::Struct(_) | Ty::Optional(_), Passing::Value) => {
                    let value = self.small_value(*ty, code);
                    write!(values, "{} {value}, ", llvm(*ty)).unwrap();
                }
                (Ty::Struct(_) | Ty::Optional(_), _) => write!(values, "ptr {code}, ").unwrap(),
                _ => write!(values, "{} {code}, ", llvm(*ty)).unwrap(),
            }
        }
        if self.module.blaming.contains(&func) {
            let site = self.module.site(span);
            write!(values, "{site}, ").unwrap();
        }
        let calls = self.value(&format!("add nuw i32 %calls, {calls}"));
        let result = if is_big { "void".into() } else { llvm(ty) };
        let call = format!("call {result} @f{func}({values}i32 {calls})");
        if is_big {
            self.line(&call);
            return Some(Given { ty, code: room });
        }
        if in_memory(ty) {
            let value = self.value(&call);
            self.unpack(ty, &value, &room);
            return Some(Given { ty, code: room });
        }
        if is_stored(ty) {
            let code = self.value(&call);
            return Some(Given { ty, code });
        }
        self.line(&call);
        None
    }

    /// Calls a function, its result goes to `target`.
    fn call_into(&mut self, target: VarId, func: FuncId, args: &[Given], calls: usize, span: Span) {
        let result = self.module.program.functions[func].result;
        let is_same = in_memory(result) && self.stored[target] == result;
        let room = is_same.then(|| format!("%v{target}"));
        let result = self.call_ready(func, args, calls, room, span);
        self.known.remove(&target);
        let Some(Given { ty, code }) = result else {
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
        let args = args.iter().zip(&function.vars);
        args.map(|(arg, var)| self.given(*arg, var.ty)).collect()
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
                let fields = class.with_fields(classes, args.len(), written, self.function.class);
                self.check_depth(1, span);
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
            ty: Ty::Struct(id),
            code: receiver,
        }];
        for (param, place) in method.params.iter().zip(places) {
            let value = if let Some(arg) = place {
                self.given(args[arg], param.ty)
            } else {
                let default = param.default.expect("types do not let it through");
                // The default value is computed inside the call of the method.
                let value = self.call_ready(default, &ready, 2, None, span);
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
            let mut same = self.equal_structs(id, sides, span);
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
    fn optional_sides(&mut self, id: ClassId) -> u64 {
        let program = self.module.program;
        let mut sides = Vec::new();
        visit(program, id, |class| {
            let own = class.method("==");
            let vars = own.map(|own| &program.functions[own.func].vars[..2]);
            let types = vars.into_iter().flatten().map(|var| var.ty);
            sides.extend(types.filter(|ty| matches!(ty, Ty::Optional(_))));
            own.is_none()
        });
        let sizes = sides.into_iter().map(|ty| self.module.size(ty).bytes);
        sizes.fold(0, u64::saturating_add)
    }

    /// Whether two structs are equal.
    pub fn equal_structs(&mut self, id: ClassId, sides: [VarId; 2], span: Span) -> String {
        self.flush();
        let equal = self.module.equal(id);
        // Comparing goes as deep as the structs are nested, and an own `==` can call us again.
        let depth = self.module.size(Ty::Struct(id)).depth as u64;
        let frame = self.optional_sides(id).saturating_add(EQUAL_FRAME * depth);
        self.compared_frame = self.compared_frame.max(frame);
        let [a, b] = sides.map(|side| self.pointer(side));
        let site = self.module.site(span);
        self.value(&format!(
            "call i1 {equal}(ptr {a}, ptr {b}, {site}, i32 %calls)"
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

    /// Adds a struct to the line being printed.
    pub fn show_struct(&mut self, id: ClassId, pointer: &str) {
        let show = self.module.show(id);
        self.line(&format!("call void {show}(ptr {pointer})"));
    }
}
