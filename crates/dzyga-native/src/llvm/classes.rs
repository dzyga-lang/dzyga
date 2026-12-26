//! Objects of classes. An object lies in the heap as `{ shape, number, flags, fields... }`, fields
//! of the parent go first, so code for the parent works with objects of its heirs. A value is the
//! address of the object. Method calls are ordinary calls already, see `copies/objects.rs` in
//! `dzyga-ir`.

use std::fmt::Write;
use std::rc::Rc;

use dzyga_ir::changes::heirs;
use dzyga_ir::{Absent, Access, ClassId, FieldId, FuncId, InstrKind, ObjectOp, Ty, VarId};
use dzyga_runtime::MAX_CALLS;
use dzyga_syntax::Span;

use super::heap::bytes;
use super::parts::is_empty;
use super::structs::{Given, Passing};
use super::{Code, Module, llvm};

/// Where the number of the class and the flags are in an object.
const NUMBER: usize = 1;
const FLAGS: usize = 2;

/// What the byte after a field says: `Start` has begun to compute the value, or it is there.
const COMPUTING: u8 = 1;
const READY: u8 = 2;

/// Where the fields of a class are in its description.
#[derive(Debug)]
pub struct Shape {
    fields: Vec<usize>,
    /// The byte for a field that can have no value.
    states: Vec<Option<usize>>,
}

impl Module<'_> {
    pub fn object_shape(&mut self, id: ClassId) -> Rc<Shape> {
        if let Some(shape) = self.objects.get(&id) {
            return shape.clone();
        }
        let program = self.program;
        let class = &program.classes[id];
        let mut shape = Shape {
            fields: Vec::new(),
            states: Vec::new(),
        };
        let mut parts = vec!["i64".to_string(), "i32".into(), "i32".into()];
        for (i, field) in class.fields.iter().enumerate() {
            shape.fields.push(parts.len());
            parts.push(match field.ty {
                ty if is_empty(ty) => "{}".into(),
                ty => llvm(ty).into(),
            });
            let is_tracked = program.tracked.contains(&program.field_key(id, i));
            let has_state = is_tracked || field.lazy.is_some() || self.is_lazy_somewhere(id, i);
            shape.states.push(has_state.then_some(parts.len()));
            if has_state {
                parts.push("i8".into());
            }
        }
        let shape = Rc::new(shape);
        self.objects.insert(id, shape.clone());
        writeln!(self.layouts, "%c{id} = type {{ {} }}", parts.join(", ")).unwrap();
        for field in &class.fields {
            self.use_type(field.ty);
        }
        shape
    }

    /// Whether some class has made this field `lazy`: all of them must look the same.
    fn is_lazy_somewhere(&self, id: ClassId, field: FieldId) -> bool {
        let program = self.program;
        let key = program.field_key(id, field);
        let mut created = program.created.iter();
        created.any(|id| {
            let mut fields = program.classes[*id].fields.iter();
            fields.any(|field| {
                field.lazy.is_some() && field.owner == key.0 && field.name == key.1
            })
        })
    }

    /// The number of a class in its objects.
    fn number(&self, id: ClassId) -> usize {
        let mut created = self.program.created.iter();
        let found = created.position(|created| *created == id);
        found.expect("the program makes such objects")
    }

    /// Names of all classes with objects, by number.
    pub fn class_names(&mut self) -> String {
        let program = self.program;
        if program.created.is_empty() {
            return String::new();
        }
        let names = program.created.iter().map(|id| {
            let name = self.text(&program.classes[*id].name);
            format!("{{ ptr, i64 }} {{ {name} }}")
        });
        let names: Vec<_> = names.collect();
        format!(
            "@classes = private constant [{} x {{ ptr, i64 }}] [{}]\n",
            names.len(),
            names.join(", ")
        )
    }

    /// An object that is not of any class, for a place without a value.
    fn nobody(&mut self) {
        if self.marked.insert("@nobody".into()) {
            self.constants +=
                "@nobody = private constant { i64, i32, i32 } { i64 0, i32 -1, i32 0 }, align 8\n";
        }
    }

    /// The site for an `invariant` that is checked after this method: the place is the `invariant`
    /// itself, and it knows where that is.
    fn after_site(&mut self, method: &str) -> String {
        let name = format!("@after{}", self.sites.len() + self.marked.len());
        let method = self.text(method);
        writeln!(
            self.constants,
            "{name} = private constant {{ ptr, i64, ptr, i64, ptr, i64 }} {{ ptr null, i64 0, \
             {method}, ptr null, i64 0 }}"
        )
        .unwrap();
        self.marked.insert(name.clone());
        format!("ptr {name}")
    }

    /// The description of an object for the GC.
    fn object_kind(&mut self, id: ClassId) -> String {
        let name = format!("@objectshape_{id}");
        if !self.marked.insert(name.clone()) {
            return name;
        }
        let shape = self.object_shape(id);
        let mut body = String::new();
        let fields = &self.program.classes[id].fields;
        for (i, (field, at)) in fields.iter().zip(&shape.fields).enumerate() {
            if self.has_references(field.ty) {
                writeln!(
                    body,
                    "  %p{i} = getelementptr inbounds %c{id}, ptr %x, i32 0, i32 {at}"
                )
                .unwrap();
                body += &self.mark_part(field.ty, &format!("%p{i}"), &format!("%v{i}"));
            }
        }
        let mut mark = "null".to_string();
        if !body.is_empty() {
            mark = format!("@markobject_{id}");
            self.mark_helper(&mark, &body);
        }
        writeln!(
            self.constants,
            "{name} = private constant {{ ptr, ptr, ptr }} {{ ptr {mark}, ptr null, ptr null }}, \
             align 8"
        )
        .unwrap();
        name
    }

    /// Goes to the block `object{class}` of the class of the object `%x`.
    fn switch_class(&self, object: &str, classes: &[ClassId]) -> String {
        let ways = classes.iter().skip(1).map(|id| {
            let number = self.number(*id);
            format!("i32 {number}, label %object{id} ")
        });
        let ways: String = ways.collect();
        format!(
            "  %number = getelementptr inbounds i8, ptr {object}, i64 8\n  \
             %class = load i32, ptr %number\n  \
             switch i32 %class, label %object{} [ {ways}]\n",
            classes[0]
        )
    }

    // Printing

    /// The body of the function that shows an object of this class or of its heir.
    pub fn show_object(&mut self, id: ClassId, is_plain: bool) -> String {
        let program = self.program;
        let classes: Vec<ClassId> = heirs(program, id).collect();
        if classes.is_empty() {
            return "  unreachable\n".into();
        }
        let mut body = self.switch_class("%x", &classes);
        for class in classes {
            let show = self.show_exact(class, is_plain);
            let args = match self.deep {
                true => "ptr %heap, ptr %site, i32 %depth, ptr %around, ",
                false => "",
            };
            writeln!(
                body,
                "object{class}:\n  call void {show}({args}ptr %x)\n  ret void"
            )
            .unwrap();
        }
        body
    }

    /// The function that shows an object as if its class had no own `to_s`.
    pub fn show_plain(&mut self, id: ClassId) -> String {
        let name = format!("@showplain{id}{}", self.suffix());
        if self.shown.insert(name.clone()) {
            let [params, _] = self.show_context(Ty::Class(id));
            let body = self.show_object(id, true);
            writeln!(
                self.helpers,
                "define internal void {name}({params}ptr %x) nounwind {{\n{body}}}"
            )
            .unwrap();
        }
        name
    }

    fn show_exact(&mut self, id: ClassId, is_plain: bool) -> String {
        let class = &self.program.classes[id];
        let own = class.method("to_s").filter(|_| !is_plain);
        let kind = if is_plain { "plain" } else { "" };
        let name = format!("@showexact{kind}{id}{}", self.suffix());
        if !self.shown.insert(name.clone()) {
            return name;
        }
        let [params, _] = self.show_context(Ty::Class(id));
        let body = match own {
            Some(method) => self.show_object_later(id, method.func),
            None => self.show_fields_of(id),
        };
        writeln!(
            self.helpers,
            "define internal void {name}({params}ptr %x) nounwind {{\n{body}}}"
        )
        .unwrap();
        name
    }

    /// An own `to_s` runs when the whole value is over. The runtime keeps the reference.
    fn show_object_later(&mut self, id: ClassId, func: FuncId) -> String {
        let shape = self.copy_shape(Ty::Class(id));
        let to_s = self.own_to_s(Ty::Class(id), func);
        format!(
            "  %copy = alloca ptr\n  store ptr %x, ptr %copy\n  \
             call void @dzyga_show_later(ptr %heap, {shape}, ptr {to_s}, ptr %copy, i64 8, \
             ptr %around)\n  ret void\n"
        )
    }

    /// `Name(...)`, together with the parent fields.
    fn show_fields_of(&mut self, id: ClassId) -> String {
        let program = self.program;
        let class = &program.classes[id];
        let name = self.text(&class.name);
        let mut body = String::new();
        if self.deep {
            body += "  %inner = alloca { ptr, ptr, i64 }\n  %deeper = add nuw i32 %depth, 1\n";
        }
        writeln!(body, "  call void @dzyga_text({name})").unwrap();
        if self.deep {
            body += &self.show_around(Ty::Class(id));
            body += &self.check_shown("objects", "");
        }
        let shape = self.object_shape(id);
        let open = self.text("(");
        writeln!(body, "  call void @dzyga_text({open})").unwrap();
        // A `lazy` field without a value is not shown, so whether a comma is needed is known only
        // when the program runs.
        let fields = class.fields.iter().enumerate();
        let visible = fields.filter(|(_, field)| field.access != Access::Private);
        let visible: Vec<_> = visible.collect();
        let mut any = "false".to_string();
        let mut last = format!("start{id}");
        writeln!(body, "  br label %{last}\n{last}:").unwrap();
        for (i, field) in visible {
            let state = shape.states[i].filter(|_| field.lazy.is_some());
            if let Some(state) = shape.states[i].filter(|_| field.lazy.is_none()) {
                let before = format!("field `{}` of class `", field.name);
                let text = [self.text(&before), self.text("` has no value yet")].join(", ");
                writeln!(
                    body,
                    "  %s{i} = getelementptr inbounds %c{id}, ptr %x, i32 0, i32 {state}\n  \
                     %r{i} = load i8, ptr %s{i}\n  %e{i} = icmp eq i8 %r{i}, 0\n  \
                     br i1 %e{i}, label %empty{i}, label %full{i}\nempty{i}:\n  \
                     call void @dzyga_panic_field(ptr %site, ptr %x, ptr @classes, {text})\n  \
                     unreachable\nfull{i}:"
                )
                .unwrap();
                last = format!("full{i}");
            }
            if let Some(state) = state {
                writeln!(
                    body,
                    "  %s{i} = getelementptr inbounds %c{id}, ptr %x, i32 0, i32 {state}\n  \
                     %r{i} = load i8, ptr %s{i}\n  %e{i} = icmp eq i8 %r{i}, {READY}\n  \
                     br i1 %e{i}, label %full{i}, label %after{i}\nfull{i}:"
                )
                .unwrap();
            }
            let comma = self.text(", ");
            match &*any {
                "false" => {}
                "true" => writeln!(body, "  call void @dzyga_text({comma})").unwrap(),
                any => writeln!(
                    body,
                    "  br i1 {any}, label %comma{i}, label %first{i}\ncomma{i}:\n  \
                     call void @dzyga_text({comma})\n  br label %first{i}\nfirst{i}:"
                )
                .unwrap(),
            }
            let label = self.text(&format!("{}: ", field.name));
            writeln!(
                body,
                "  call void @dzyga_text({label})\n  \
                 %p{i} = getelementptr inbounds %c{id}, ptr %x, i32 0, i32 {}",
                shape.fields[i]
            )
            .unwrap();
            body += &self.show_part(field.ty, &format!("%p{i}"), &format!("%v{i}"));
            if state.is_some() {
                writeln!(
                    body,
                    "  br label %end{i}\nend{i}:\n  br label %after{i}\nafter{i}:"
                )
                .unwrap();
                if any != "true" {
                    writeln!(
                        body,
                        "  %any{i} = phi i1 [ true, %end{i} ], [ {any}, %{last} ]"
                    )
                    .unwrap();
                    any = format!("%any{i}");
                }
                last = format!("after{i}");
            } else {
                any = "true".into();
                writeln!(body, "  br label %after{i}\nafter{i}:").unwrap();
                last = format!("after{i}");
            }
        }
        let end = self.text(")");
        writeln!(body, "  call void @dzyga_text({end})\n  ret void").unwrap();
        body
    }

    // Comparing

    /// The body of the function that compares two objects. Without an own `==` they are equal only
    /// if this is one object.
    pub fn equal_objects(&mut self, a: ClassId, b: ClassId) -> String {
        let program = self.program;
        let classes: Vec<ClassId> = heirs(program, a).collect();
        let own = |id: ClassId| program.classes[id].method("==");
        let same = "  %same = icmp eq ptr %a, %b\n  ret i1 %same\n";
        if classes.iter().all(|id| own(*id).is_none()) {
            return same.into();
        }
        let mut body = self.switch_class("%a", &classes);
        for id in classes {
            writeln!(body, "object{id}:").unwrap();
            let Some(method) = own(id) else {
                body += &same.replace("same", &format!("same{id}"));
                continue;
            };
            let owner = method.owner;
            let knows = |other: &ClassId| {
                let owner = program.types.base(owner);
                program.classes.as_ancestor(*other, owner).is_some()
            };
            let others: Vec<ClassId> = heirs(program, b).collect();
            if !others.iter().all(knows) {
                writeln!(
                    body,
                    "  %n{id} = getelementptr inbounds i8, ptr %b, i64 8\n  \
                     %o{id} = load i32, ptr %n{id}"
                )
                .unwrap();
                let good = others.iter().filter(|other| knows(other));
                let good = good.map(|other| {
                    format!("i32 {}, label %call{id} ", self.number(*other))
                });
                let good: String = good.collect();
                writeln!(
                    body,
                    "  switch i32 %o{id}, label %other{id} [ {good}]\nother{id}:\n  ret i1 false\n\
                     call{id}:"
                )
                .unwrap();
            }
            let equal = self.own_object_equal(id, method.func);
            if self.deep {
                let shape = self.copy_shape(Ty::Class(id));
                writeln!(
                    body,
                    "  %ca{id} = alloca ptr\n  store ptr %a, ptr %ca{id}\n  \
                     %cb{id} = alloca ptr\n  store ptr %b, ptr %cb{id}\n  \
                     call void @dzyga_equal_later(ptr %heap, {shape}, ptr {equal}, ptr %ca{id}, \
                     ptr %cb{id}, i64 8)\n  ret i1 true"
                )
                .unwrap();
            } else {
                // The objects go through the same kind of places as in the runtime.
                let heap = match self.equal_context(Ty::Class(a)) {
                    "" => "ptr null",
                    _ => "ptr %heap",
                };
                writeln!(
                    body,
                    "  %ca{id} = alloca ptr\n  store ptr %a, ptr %ca{id}\n  \
                     %cb{id} = alloca ptr\n  store ptr %b, ptr %cb{id}\n  \
                     %same{id} = call zeroext i1 {equal}({heap}, ptr %site, i32 %calls, \
                     ptr %ca{id}, ptr %cb{id})\n  ret i1 %same{id}"
                )
                .unwrap();
            }
        }
        body
    }

    /// The function that calls an own `==`. It gets places with objects.
    fn own_object_equal(&mut self, id: ClassId, func: FuncId) -> String {
        let name = format!("@own_equal{id}");
        if !self.marked.insert(name.clone()) {
            return name;
        }
        let limit = MAX_CALLS - 1;
        // A bridge is not a call.
        let inside = if self.program.functions[func].is_bridge { 1 } else { 2 };
        let mut body = format!(
            "  %deep = icmp ugt i32 %calls, {limit}\n  br i1 %deep, label %bad, label %good\nbad:\n  \
             call void @dzyga_panic_deep(ptr %site)\n  unreachable\ngood:\n  \
             %inside = add nuw i32 %calls, {inside}\n"
        );
        let mut args = String::new();
        for (param, side) in ["a", "b"].into_iter().enumerate() {
            let ty = self.program.functions[func].vars[param].ty;
            self.use_type(ty);
            let value = format!("%{side}v");
            writeln!(body, "  {value} = load ptr, ptr %{side}").unwrap();
            if let Ty::Optional(_) = ty {
                // `def ==(other : T?)`
                let whole = llvm(ty);
                writeln!(
                    body,
                    "  %o{side} = alloca {whole}\n  store ptr {value}, ptr %o{side}\n  \
                     %f{side} = getelementptr inbounds {whole}, ptr %o{side}, i32 0, i32 1\n  \
                     store i1 true, ptr %f{side}"
                )
                .unwrap();
                if self.passing(func, param) == Passing::Value {
                    let value = self.small_value(ty, &format!("%o{side}"), side, &mut body);
                    write!(args, "{whole} {value}, ").unwrap();
                } else {
                    write!(args, "ptr %o{side}, ").unwrap();
                }
            } else {
                write!(args, "ptr {value}, ").unwrap();
            }
        }
        if self.blaming.contains(&func) {
            args.push_str("ptr %site, ");
        }
        if self.allocating.contains(&func) {
            args.push_str("ptr %heap, ");
        }
        writeln!(
            self.helpers,
            "define internal zeroext i1 {name}(ptr %heap, ptr %site, i32 %calls, ptr %a, ptr %b) \
             nounwind {{\n{body}  %same = call i1 @f{func}({args}i32 %inside)\n  ret i1 %same\n}}"
        )
        .unwrap();
        name
    }
}

impl Code<'_, '_> {
    /// Objects and what only bridges do with them. `true` if the program does not go past this.
    pub fn with_object(&mut self, target: VarId, kind: &InstrKind, span: Span) -> bool {
        match kind {
            InstrKind::New(id) => {
                self.flush();
                self.module.object_shape(*id);
                let shape = self.module.object_kind(*id);
                let class = &self.module.program.classes[*id];
                // While it is being made, nobody checks its `invariant`.
                let is_open = u8::from(!class.invariants.is_empty());
                let number = self.module.number(*id);
                let (heap, size) = (self.heap(), bytes(&format!("%c{id}")));
                let object = self.value(&format!(
                    "call ptr @dzyga_object({heap}ptr {shape}, i64 {size}, i32 {number}, i32 {is_open})"
                ));
                self.store(target, Ty::Class(*id), &object);
            }
            InstrKind::Same(a, b) => {
                let (a, b) = (self.load(*a), self.load(*b));
                let same = self.value(&format!("icmp eq ptr {a}, {b}"));
                self.store(target, Ty::Bool, &same);
            }
            InstrKind::Plain(value) => self.plain_text(target, *value, span),
            InstrKind::Object(op) => return self.object_op(target, op, span),
            _ => unreachable!("only objects get here"),
        }
        false
    }

    fn object_op(&mut self, target: VarId, op: &ObjectOp, span: Span) -> bool {
        match op {
            ObjectOp::Exactly { object, class } => {
                let number = self.class_number(*object);
                let own = self.module.number(*class);
                let same = self.value(&format!("icmp eq i32 {number}, {own}"));
                self.store(target, Ty::Bool, &same);
            }
            ObjectOp::Open(object) => {
                let flags = self.head(*object, FLAGS);
                let old = self.value(&format!("load i32, ptr {flags}"));
                let new = self.value(&format!("or i32 {old}, 1"));
                self.line(&format!("store i32 {new}, ptr {flags}"));
                let is_new = self.value(&format!("icmp eq i32 {old}, {new}"));
                let is_new = self.value(&format!("xor i1 {is_new}, true"));
                self.store(target, Ty::Bool, &is_new);
            }
            ObjectOp::Shut(object) => {
                let flags = self.head(*object, FLAGS);
                let old = self.value(&format!("load i32, ptr {flags}"));
                let new = self.value(&format!("and i32 {old}, -2"));
                self.line(&format!("store i32 {new}, ptr {flags}"));
            }
            ObjectOp::Invariant {
                func,
                object,
                after,
            } => {
                let ty = self.module.program.functions[*func].vars[0].ty;
                let object = self.load(*object);
                let blame = after.as_deref().map(|after| self.module.after_site(after));
                self.call_invariant(*func, Given::new(ty, object), blame, span);
            }
            ObjectOp::Need {
                object,
                class,
                field,
                absent,
            } => {
                let place = self.state(*object, *class, *field);
                let state = self.value(&format!("load i8, ptr {place}"));
                let empty = self.value(&format!("icmp eq i8 {state}, 0"));
                let name = &self.module.program.classes[*class].fields[*field].name;
                let [before, after] = match absent {
                    Absent::Yet => [
                        format!("field `{name}` of class `"),
                        "` has no value yet".into(),
                    ],
                    Absent::AfterNew => [
                        format!("field `{name}` has no value after `"),
                        ".new`: the setter did not write it".into(),
                    ],
                };
                self.no_value(&empty, *object, &before, &after, span);
            }
            ObjectOp::Start {
                object,
                class,
                field,
            } => {
                let place = self.state(*object, *class, *field);
                let state = self.value(&format!("load i8, ptr {place}"));
                let busy = self.value(&format!("icmp eq i8 {state}, {COMPUTING}"));
                let name = &self.module.program.classes[*class].fields[*field].name;
                let before = format!("field `{name}` of class `");
                let after = "` is still being computed, but its expression reads the same field \
                             again";
                self.no_value(&busy, *object, &before, after, span);
                let empty = self.value(&format!("icmp eq i8 {state}, 0"));
                let next = self.value(&format!("select i1 {empty}, i8 {COMPUTING}, i8 {state}"));
                self.line(&format!("store i8 {next}, ptr {place}"));
                self.store(target, Ty::Bool, &empty);
            }
            ObjectOp::Never => return true,
        }
        false
    }

    /// The class of the object is named only when the program stops.
    fn no_value(&mut self, wrong: &str, object: VarId, before: &str, after: &str, span: Span) {
        let object = self.load(object);
        let texts = [self.module.text(before), self.module.text(after)].join(", ");
        let args = format!("ptr {object}, ptr @classes, {texts}");
        self.panic_if(wrong, "dzyga_panic_field", &args, span);
    }

    fn head(&mut self, object: VarId, part: usize) -> String {
        let object = self.load(object);
        self.value(&format!(
            "getelementptr inbounds {{ i64, i32, i32 }}, ptr {object}, i32 0, i32 {part}"
        ))
    }

    pub fn class_number(&mut self, object: VarId) -> String {
        let place = self.head(object, NUMBER);
        self.value(&format!("load i32, ptr {place}"))
    }

    /// Where the field of this object lies.
    pub fn object_field(&mut self, class: ClassId, object: &str, field: FieldId) -> String {
        let shape = self.module.object_shape(class);
        self.value(&format!(
            "getelementptr inbounds %c{class}, ptr {object}, i32 0, i32 {}",
            shape.fields[field]
        ))
    }

    /// The object whose field is read. If `target` is a place in the object, the program can work
    /// with it when the variable already has another object, so the GC must see this one.
    pub fn kept_object(&mut self, target: VarId, object: VarId) -> String {
        let value = self.load(object);
        let is_place = self.places.contains(&target);
        if is_place && self.is_allocating() && self.function.vars[object].name.is_some() {
            let instrs = self.function.blocks.iter().flat_map(|block| &block.instrs);
            let writes = instrs.filter(|instr| instr.target == object).count();
            if writes + usize::from(object < self.function.params) > 1 {
                let room = self.room(Ty::Class(self.class_of(object)));
                self.line(&format!("store ptr {value}, ptr {room}"));
            }
        }
        value
    }

    fn class_of(&self, object: VarId) -> ClassId {
        let Ty::Class(id) = self.ty(object) else {
            unreachable!("only objects get here");
        };
        id
    }

    /// The byte that says whether the field has a value.
    fn state(&mut self, object: VarId, class: ClassId, field: FieldId) -> String {
        let object = self.load(object);
        let shape = self.module.object_shape(class);
        let state = shape.states[field].expect("this field is tracked");
        self.value(&format!(
            "getelementptr inbounds %c{class}, ptr {object}, i32 0, i32 {state}"
        ))
    }

    pub fn write_object(&mut self, class: ClassId, object: VarId, field: FieldId, value: VarId) {
        let pointer = self.load(object);
        let place = self.object_field(class, &pointer, field);
        let ty = self.module.program.classes[class].fields[field].ty;
        self.write_value(value, ty, &place);
        if self.module.object_shape(class).states[field].is_some() {
            let state = self.state(object, class, field);
            self.line(&format!("store i8 {READY}, ptr {state}"));
        }
    }

    /// Whether the value is an object of this class or of its heir. The value is there.
    pub fn is_class(&mut self, value: VarId, of: ClassId, class: ClassId) -> String {
        let program = self.module.program;
        let class = program.types.base(class);
        let all: Vec<ClassId> = heirs(program, of).collect();
        let is_heir = |id: &&ClassId| program.classes.as_ancestor(**id, class).is_some();
        let good: Vec<ClassId> = all.iter().filter(is_heir).copied().collect();
        if good.len() == all.len() || good.is_empty() {
            return (!good.is_empty()).to_string();
        }
        // The value can be `nil`, so there may be no object to look into.
        let there = self.is_there(value);
        let object = self.load(value);
        let safe = match &*there {
            "true" => object,
            _ => {
                self.module.nobody();
                self.value(&format!("select i1 {there}, ptr {object}, ptr @nobody"))
            }
        };
        let place = self.value(&format!(
            "getelementptr inbounds {{ i64, i32, i32 }}, ptr {safe}, i32 0, i32 {NUMBER}"
        ));
        let number = self.value(&format!("load i32, ptr {place}"));
        let mut found = "false".to_string();
        for id in good {
            let own = self.module.number(id);
            let same = self.value(&format!("icmp eq i32 {number}, {own}"));
            found = self.value(&format!("or i1 {found}, {same}"));
        }
        found
    }

    /// `super` in an own `to_s`: the text of the object as if it had none.
    fn plain_text(&mut self, target: VarId, value: VarId, span: Span) {
        self.flush();
        let ty = self.ty(value);
        let object = self.load(value);
        let text = self.plain_string(ty, &object, span);
        self.store(target, Ty::Text, &text);
    }
}
