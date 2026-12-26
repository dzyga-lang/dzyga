//! Objects of classes become ordinary code: a method that heirs change, a getter, a setter, `lazy`,
//! an own `new` and `invariant` turn into calls of small functions made here, bridges. `dzyga run`
//! does all this itself, so a bridge is not a call for the depth of calls, and errors in it point
//! to its caller.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::rc::Rc;

use dzyga_syntax::{Error, Span};

use crate::changes::{self, calls, heirs, visit};
use crate::contracts::shown_name;
use crate::{
    Absent, BinaryOp, Block, Borrow, ClassId, End, FieldId, FuncId, Function, Inlined, Instr,
    InstrKind, Literal, Method, ObjectOp, Program, Ty, Unsupported, Var, VarId, Written, arrange,
    own_operator,
};

/// What a function made here does. The class is the one before the dot.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    /// `x.name(...)`: how many arguments there are and their names.
    Method(ClassId, Rc<str>, usize, Vec<Rc<str>>),
    /// This very function, but the object can have an `invariant`.
    Direct(ClassId, FuncId),
    /// The value of a `lazy` field.
    Lazy(ClassId, FieldId),
    /// Everything that is checked after `new`.
    Ready(ClassId),
    /// `super(...)` in an own `new`: these fields have values.
    Build(ClassId, Vec<FieldId>),
    /// An own `new` that makes an object of this class, these fields come from heirs.
    New(FuncId, ClassId, Vec<FieldId>),
}

/// What an object of one class does in a bridge.
#[derive(Clone, PartialEq)]
enum Target {
    Field(FieldId),
    Lazy(FieldId, FuncId),
    SetField(FieldId),
    Call {
        func: FuncId,
        /// What each parameter after `self` gets.
        args: Vec<Given>,
        private: bool,
    },
}

#[derive(Clone, PartialEq)]
enum Given {
    Arg(usize),
    Default(FuncId, Ty),
    /// `*parts`
    Rest(Vec<usize>, Ty),
}

/// The hidden parameter of an own `new`: the class of the object and the fields in the tuple.
type Seed = (ClassId, Vec<FieldId>);

struct Objects<'a> {
    program: &'a Program,
    /// Functions that may be here at all: about calls of the others there is an error.
    reached: &'a HashSet<FuncId>,
    changing: HashSet<FuncId>,
    functions: Vec<Function>,
    made: HashMap<Key, FuncId>,
    seeds: HashMap<FuncId, (FuncId, Seed)>,
    /// Functions with the values of `lazy` fields.
    lazy: HashSet<FuncId>,
    queue: Vec<FuncId>,
    seen: HashSet<FuncId>,
    errors: Vec<Error>,
}

pub struct Lowered {
    pub program: Program,
    pub unsupported: Vec<Unsupported>,
    pub errors: Vec<Error>,
}

/// Whether the first parameter is the hidden one of an own `new`.
fn has_seed(function: &Function) -> bool {
    function.params > 0 && function.vars[0].ty == Ty::Dynamic
}

/// `reached` are all functions that the program can get to.
pub fn lower_objects(
    program: Program,
    reached: &HashSet<FuncId>,
    mut unsupported: Vec<Unsupported>,
) -> Lowered {
    let fields = program.created.iter();
    let fields = fields.flat_map(|id| &program.classes[*id].fields);
    let lazy = fields.filter_map(|field| field.lazy).collect();
    let mut objects = Objects {
        program: &program,
        lazy,
        reached,
        changing: changes::changing(&program),
        functions: program.functions.clone(),
        made: HashMap::new(),
        seeds: HashMap::new(),
        queue: vec![Program::MAIN],
        seen: HashSet::from([Program::MAIN]),
        errors: Vec::new(),
    };
    objects.run();
    let own = objects.guard_own();
    objects.run();
    let tracked = objects.track();
    let Objects {
        functions,
        errors,
        seeds,
        ..
    } = objects;
    for (id, (from, _)) in seeds {
        let own = unsupported.iter().filter(|found| found.func == from);
        let own: Vec<_> = own.map(|found| found.error.clone()).collect();
        unsupported.extend(own.into_iter().map(|error| Unsupported { func: id, error }));
    }
    let mut classes = program.classes.clone();
    let used = program.classes.numbered().map(|(id, _)| id).collect();
    let mut changed = BTreeMap::new();
    for (id, class) in program.classes.numbered() {
        let mut class = class.clone();
        for method in &mut class.methods {
            if let Some(func) = own.get(&(id, method.func)) {
                method.func = *func;
            }
        }
        changed.insert(id, class);
    }
    classes.put_copies(changed, used);
    let program = Program {
        functions,
        classes,
        tracked,
        ..program
    };
    Lowered {
        program,
        unsupported,
        errors,
    }
}

impl<'a> Objects<'a> {
    fn run(&mut self) {
        while let Some(id) = self.queue.pop() {
            if !self.functions[id].is_bridge {
                self.rewrite(id);
            }
            let function = &self.functions[id];
            let instrs = function.instrs();
            let next = instrs.flat_map(|instr| calls(self.program, function, &instr.kind));
            let next: Vec<FuncId> = next.collect();
            for func in next {
                let is_made = func >= self.program.functions.len();
                if (is_made || self.reached.contains(&func)) && self.seen.insert(func) {
                    self.queue.push(func);
                }
            }
        }
    }

    fn heirs(&self, class: ClassId) -> Vec<ClassId> {
        heirs(self.program, class).collect()
    }

    fn has_invariant(&self, class: ClassId) -> bool {
        !self.program.classes[class].invariants.is_empty()
    }

    fn rewrite(&mut self, id: FuncId) {
        let program = self.program;
        let seed = self.seeds.get(&id).cloned();
        let from = seed.as_ref().map_or(id, |(from, _)| *from);
        let errors = changes::check(program, from, &self.changing);
        self.errors.extend(errors);
        let mut function = self.functions[id].clone();
        let instrs = function.instrs();
        let new = instrs.filter(|instr| matches!(instr.kind, InstrKind::New(_)));
        let new = new.map(|instr| instr.target).collect();
        let seeds = function.instrs().filter_map(|instr| match &instr.kind {
            InstrKind::Seed {
                class,
                from,
                values,
            } => {
                // An heir of this class can have called.
                let above = seed.as_ref().filter(|_| from.is_some());
                let (class, mut fields) = match above {
                    Some((_, above)) => above.clone(),
                    None => (*class, Vec::new()),
                };
                fields.extend(values.iter().map(|(field, _)| *field));
                Some((instr.target, (class, fields)))
            }
            _ => None,
        });
        let seeds = seeds.collect();
        // Nothing has opened the object of a `lazy` field.
        let has_self = !self.lazy.contains(&id);
        let mut code = Rewrite {
            objects: self,
            new,
            seeds,
            seed: seed.map(|(_, seed)| seed),
            vars: std::mem::take(&mut function.vars),
            has_self,
            out: Vec::new(),
        };
        if code.seed.is_none() && id < program.functions.len() && has_seed(&program.functions[id]) {
            code.vars[0].ty = Ty::Bool;
        }
        if let Some((_, fields)) = &code.seed {
            let ty = code
                .objects
                .seed_type(code.seed.as_ref().expect("it is here"));
            debug_assert!(ty == Ty::Bool || !fields.is_empty());
            code.vars[0].ty = ty;
        }
        for block in &mut function.blocks {
            for instr in std::mem::take(&mut block.instrs) {
                code.instr(instr);
            }
            block.instrs = std::mem::take(&mut code.out);
        }
        function.vars = code.vars;
        self.functions[id] = function;
    }

    fn seed_type(&self, (class, fields): &Seed) -> Ty {
        if fields.is_empty() {
            return Ty::Bool;
        }
        let all = &self.program.classes[*class].fields;
        let types = fields.iter().map(|field| all[*field].ty);
        self.program.types.tuple(types.collect())
    }

    /// The function for this key.
    fn bridge(&mut self, key: Key, span: Span) -> FuncId {
        if let Some(id) = self.made.get(&key) {
            return *id;
        }
        let function = match &key {
            Key::Method(class, name, count, labels) => {
                let written = Written {
                    labels: labels.clone(),
                    ..Written::default()
                };
                self.method_bridge(*class, name, *count, &written, span)
            }
            Key::Direct(class, func) => self.direct_bridge(*class, *func, span),
            Key::Lazy(class, field) => self.lazy_bridge(*class, *field, span),
            Key::Ready(class) => self.ready_bridge(*class, span),
            Key::Build(class, fields) => self.build_bridge(*class, fields, span),
            Key::New(func, ..) => self.program.functions[*func].clone(),
        };
        let id = self.functions.len();
        self.functions.push(function);
        if let Key::New(func, class, fields) = &key {
            self.seeds.insert(id, (*func, (*class, fields.clone())));
        }
        self.made.insert(key, id);
        id
    }

    /// What an object of this class does with `x.name(...)`.
    fn target(&self, class: ClassId, name: &str, count: usize, written: &Written) -> Target {
        let class = &self.program.classes[class];
        let Some(method) = class.method(name) else {
            if let Some(field) = name.strip_suffix('=').and_then(|name| class.field(name)) {
                return Target::SetField(field);
            }
            let field = class.field(name);
            let field = field.expect("types do not let it through");
            return match class.fields[field].lazy {
                Some(func) => Target::Lazy(field, func),
                None => Target::Field(field),
            };
        };
        let places = arrange(&method.params, "", count, written).unwrap_or_default();
        let rest = method.params.iter().position(|param| param.rest);
        let unnamed = count - written.labels.len();
        let args = method.params.iter().zip(places);
        let args = args.map(|(param, place)| match (place, param.default) {
            (Some(arg), _) => Given::Arg(arg),
            (None, Some(default)) => Given::Default(default, param.ty),
            (None, None) => {
                let from = rest.unwrap_or_default().min(unnamed);
                Given::Rest((from..unnamed).collect(), param.ty)
            }
        });
        Target::Call {
            func: method.func,
            args: args.collect(),
            private: method.private,
        }
    }

    /// The types of the arguments, which of them are borrowed, and the type of the result.
    fn signature(
        &self,
        class: ClassId,
        heirs: &[ClassId],
        name: &str,
        count: usize,
        written: &Written,
    ) -> (Vec<(Ty, Option<Borrow>)>, Ty) {
        let program = self.program;
        let own = std::iter::once(class).chain(heirs.iter().copied());
        let mut all = own
            .clone()
            .filter_map(|id| program.classes[id].method(name));
        let is_field = program.classes[class].field(name.trim_end_matches('='));
        // An heir can have an own setter or getter for a field.
        let method = program.classes[class].method(name);
        let method = method.or_else(|| all.next().filter(|_| is_field.is_none()));
        let Some(method) = method else {
            let class = &program.classes[class];
            let field = is_field.map_or(Ty::Unknown, |field| class.fields[field].ty);
            return match name.ends_with('=') {
                true => (vec![(field, None)], Ty::Nil),
                false => (Vec::new(), field),
            };
        };
        let places = arrange(&method.params, "", count, written).unwrap_or_default();
        let types = (0..count).map(|arg| {
            let param = places.iter().position(|place| *place == Some(arg));
            if let Some(param) = param {
                let param = &method.params[param];
                return (param.ty, param.borrow);
            }
            let rest = method.params.iter().find(|param| param.rest);
            match rest.map(|param| param.ty) {
                Some(Ty::Array(id)) => (program.types.item(id), None),
                _ => (Ty::Unknown, None),
            }
        });
        let result = if name.ends_with('=') && is_field.is_some() {
            Ty::Nil
        } else {
            method.result
        };
        (types.collect(), result)
    }

    fn method_bridge(
        &mut self,
        class: ClassId,
        name: &str,
        count: usize,
        written: &Written,
        span: Span,
    ) -> Function {
        let heirs = self.heirs(class);
        let (args, result) = self.signature(class, &heirs, name, count, written);
        let mut code = Bridge::new(self.program, name, Ty::Class(class), &args, result, span);
        let targets = heirs.iter().map(|id| {
            let target = self.target(*id, name, count, written);
            (*id, target)
        });
        code.dispatch(targets.collect());
        code.done()
    }

    fn direct_bridge(&mut self, class: ClassId, func: FuncId, span: Span) -> Function {
        let program = self.program;
        let called = &program.functions[func];
        let params = called.vars[1..called.params].iter().enumerate();
        let params = params.map(|(i, var)| {
            let mut borrows = called.borrows.iter();
            let borrow = borrows.find(|(param, _)| *param == i + 1);
            (var.ty, borrow.map(|(_, borrow)| *borrow))
        });
        let params: Vec<_> = params.collect();
        let own = Ty::Class(class);
        let mut code = Bridge::new(program, &called.name, own, &params, called.result, span);
        let targets = self.heirs(class).into_iter().map(|id| {
            let mut methods = program.classes[id].methods.iter();
            let method = methods.find(|method| method.func == func);
            let target = Target::Call {
                func,
                args: (0..params.len()).map(Given::Arg).collect(),
                private: method.is_some_and(|method| method.private),
            };
            (id, target)
        });
        code.dispatch(targets.collect());
        code.done()
    }

    fn lazy_bridge(&mut self, class: ClassId, field: FieldId, span: Span) -> Function {
        let program = self.program;
        let about = &program.classes[class].fields[field];
        let own = Ty::Class(class);
        let mut code = Bridge::new(program, &about.name, own, &[], about.ty, span);
        let targets = self.heirs(class).into_iter().map(|id| {
            let target = match program.classes[id].fields[field].lazy {
                Some(func) => Target::Lazy(field, func),
                None => Target::Field(field),
            };
            (id, target)
        });
        code.dispatch(targets.collect());
        code.done()
    }

    fn ready_bridge(&mut self, class: ClassId, span: Span) -> Function {
        let program = self.program;
        let about = &program.classes[class];
        let mut code = Bridge::new(program, "new", Ty::Class(class), &[], Ty::Nil, span);
        for (id, field) in about.fields.iter().enumerate() {
            if field.lazy.is_none() && about.setter(&field.name).is_some() {
                code.need(class, id, Absent::AfterNew);
            }
        }
        if self.has_invariant(class) {
            code.go(1);
            code.check_invariants(class, None);
            code.emit(InstrKind::Object(ObjectOp::Shut(0)), Ty::Nil);
            code.go(0);
        }
        let nil = code.emit(InstrKind::Nil, Ty::Nil);
        code.end(End::Return(nil));
        code.done()
    }

    fn build_bridge(&mut self, class: ClassId, fields: &[FieldId], span: Span) -> Function {
        let program = self.program;
        let about = &program.classes[class];
        let types = fields.iter().map(|field| (about.fields[*field].ty, None));
        let types: Vec<_> = types.collect();
        let ty = Ty::Class(class);
        let mut code = Bridge::without_self(program, "new", &types, ty, span);
        let object = code.emit(InstrKind::New(class), ty);
        code.go(1);
        for (id, field) in about.fields.iter().enumerate() {
            if field.lazy.is_some() {
                continue;
            }
            let given = fields.iter().position(|given| *given == id);
            let value = match (given, field.default) {
                (Some(param), _) => param,
                (None, Some(default)) => code.call(default, vec![object]),
                (None, None) => unreachable!("types do not let it through"),
            };
            match about.setter(&field.name) {
                Some(setter) => {
                    code.call(setter.func, vec![object, value]);
                }
                None => code.set_field(object, class, id, value),
            }
        }
        code.go(0);
        code.end(End::Return(object));
        code.done()
    }

    /// Own `to_s` and `==` that are called while a value is shown or compared. A class with an
    /// `invariant` gets bridges for them.
    fn guard_own(&mut self) -> HashMap<(ClassId, FuncId), FuncId> {
        let program = self.program;
        let mut found = HashMap::new();
        for id in &program.created {
            if !self.has_invariant(*id) {
                continue;
            }
            for name in ["to_s", "=="] {
                let method = program.classes[*id].method(name);
                if let Some(method) = method.filter(|method| self.seen.contains(&method.func)) {
                    let span = method_span(program, method);
                    // Its `self` is an object of this very class.
                    let bridge = self.exact_bridge(*id, method, span);
                    let func = self.functions.len();
                    self.functions.push(bridge);
                    self.queue.push(func);
                    self.seen.insert(func);
                    found.insert((*id, method.func), func);
                }
            }
        }
        found
    }

    fn exact_bridge(&mut self, class: ClassId, method: &Method, span: Span) -> Function {
        let program = self.program;
        let params = method.params.iter().map(|param| (param.ty, param.borrow));
        let params: Vec<_> = params.collect();
        let own = Ty::Class(class);
        let result = program.functions[method.func].result;
        let mut code = Bridge::new(program, &method.name, own, &params, result, span);
        let target = Target::Call {
            func: method.func,
            args: (0..params.len()).map(Given::Arg).collect(),
            private: method.private,
        };
        code.run(class, &target);
        code.done()
    }

    /// Finds fields that can be read before they get a value, puts a check there and gives their
    /// names. While an object is made, only default values and setters see it.
    fn track(&mut self) -> BTreeSet<(ClassId, Rc<str>)> {
        let program = self.program;
        let mut found = BTreeSet::new();
        let mut queue = Vec::new();
        for id in &self.seen {
            let function = &self.functions[*id];
            let new = function.instrs().filter_map(|instr| match instr.kind {
                InstrKind::New(class) if !program.classes[class].is_struct() => Some(instr.target),
                _ => None,
            });
            let new: HashSet<VarId> = new.collect();
            for instr in function.instrs() {
                match &instr.kind {
                    InstrKind::Call { func, args, .. }
                        if args.first().is_some_and(|object| new.contains(object)) =>
                    {
                        queue.push(*func);
                    }
                    InstrKind::Object(ObjectOp::Need { class, field, .. }) => {
                        found.insert(program.field_key(*class, *field));
                    }
                    _ => {}
                }
            }
        }
        let mut early = HashSet::new();
        while let Some(id) = queue.pop() {
            if !self.seen.contains(&id) || !early.insert(id) {
                continue;
            }
            let function = &self.functions[id];
            for instr in function.instrs() {
                queue.extend(calls(program, function, &instr.kind));
                let shown = changes::shown(program, function, &instr.kind);
                let plain = match instr.kind {
                    InstrKind::Plain(value) => Some(value),
                    _ => shown,
                };
                if let Some(value) = plain {
                    visit(program, function.vars[value].ty, |ty| {
                        if let Ty::Class(id) = ty {
                            let fields = 0..program.classes[id].fields.len();
                            found.extend(fields.map(|field| program.field_key(id, field)));
                        }
                        true
                    });
                }
            }
        }
        for id in early {
            let function = &mut self.functions[id];
            let vars = &mut function.vars;
            for block in &mut function.blocks {
                for instr in std::mem::take(&mut block.instrs) {
                    if let InstrKind::Field {
                        object,
                        class,
                        field,
                    } = *changes::inner(&instr.kind)
                        && let Ty::Class(_) = vars[object].ty
                        && program.classes[class].fields[field].lazy.is_none()
                    {
                        found.insert(program.field_key(class, field));
                        vars.push(unnamed(Ty::Nil));
                        block.instrs.push(Instr {
                            target: vars.len() - 1,
                            kind: InstrKind::Object(ObjectOp::Need {
                                object,
                                class,
                                field,
                                absent: Absent::Yet,
                            }),
                            span: instr.span,
                        });
                    }
                    block.instrs.push(instr);
                }
            }
        }
        found
    }
}

fn method_span(program: &Program, method: &Method) -> Span {
    let function = &program.functions[method.func];
    function.place.expect("it has a name")
}

fn unnamed(ty: Ty) -> Var {
    Var { name: None, ty }
}

/// The code of one function while its instructions change.
struct Rewrite<'o, 'a> {
    objects: &'o mut Objects<'a>,
    /// Objects that are being made here: their class has everything open.
    new: HashSet<VarId>,
    /// What `Seed` has put together.
    seeds: HashMap<VarId, Seed>,
    seed: Option<Seed>,
    vars: Vec<Var>,
    /// Whether the first variable is the object whose method this is.
    has_self: bool,
    out: Vec<Instr>,
}

impl Rewrite<'_, '_> {
    fn push(&mut self, target: VarId, kind: InstrKind, span: Span) {
        self.out.push(Instr { target, kind, span });
    }

    fn emit(&mut self, kind: InstrKind, ty: Ty, span: Span) -> VarId {
        self.vars.push(unnamed(ty));
        let target = self.vars.len() - 1;
        self.push(target, kind, span);
        target
    }

    /// The class of an object.
    fn class(&self, id: VarId) -> Option<ClassId> {
        match self.vars[id].ty {
            Ty::Class(id) => Some(id),
            _ => None,
        }
    }

    fn call(&mut self, target: VarId, key: Key, args: Vec<VarId>, span: Span) {
        let func = self.objects.bridge(key, span);
        self.push(target, call(func, args), span);
    }

    fn instr(&mut self, instr: Instr) {
        let Instr { target, kind, span } = instr;
        let (kind, is_place) = match kind {
            InstrKind::Place(read) => (*read, true),
            kind => (kind, false),
        };
        match &kind {
            InstrKind::Method {
                receiver: object,
                name,
                args,
                written,
                block: None,
                bang: false,
            } if let Some(class) = self.class(*object)
                && self.is_method(class, name) =>
            {
                let args = [&[*object], &args[..]].concat();
                self.method(target, class, name.clone(), args, written, false, span);
            }
            InstrKind::Member { object, name, .. }
                if let Some(class) = self.class(*object)
                    && self.is_method(class, name) =>
            {
                let written = Written::default();
                self.method(
                    target,
                    class,
                    name.clone(),
                    vec![*object],
                    &written,
                    true,
                    span,
                );
            }
            InstrKind::SetName {
                object,
                name,
                value,
                ..
            } if let Some(class) = self.class(*object)
                && self.is_method(class, &format!("{name}=")) =>
            {
                let args = vec![*object, *value];
                let written = Written::default();
                let target = self.vars.len();
                self.vars.push(unnamed(Ty::Nil));
                let name = format!("{name}=").into();
                self.method(target, class, name, args, &written, false, span);
            }
            InstrKind::Field {
                object,
                class,
                field,
            } if self.class(*object).is_some() => {
                self.field(target, (*object, *class, *field), is_place, span);
            }
            InstrKind::ParentPlace {
                object,
                class,
                field,
            } if self.class(*object).is_some() => {
                self.field(target, (*object, *class, *field), true, span);
            }
            InstrKind::Binary {
                op, left, right, ..
            } if !matches!(op, BinaryOp::Eq | BinaryOp::NotEq)
                && let Some(class) = self.class(*left)
                && let Some(method) = own_operator(&self.objects.program.classes[class], *op) =>
            {
                let (op, name) = (*op, method.name.clone());
                let (args, written) = (vec![*left, *right], Written::default());
                if !op.is_order() {
                    return self.method(target, class, name, args, &written, false, span);
                }
                self.vars.push(unnamed(Ty::Int));
                let order = self.vars.len() - 1;
                self.method(order, class, name, args, &written, false, span);
                let zero = self.emit(InstrKind::Int(0), Ty::Int, span);
                let kind = InstrKind::Binary {
                    op,
                    left: order,
                    right: zero,
                    literal: Literal::Other,
                };
                self.push(target, kind, span);
            }
            InstrKind::Index {
                target: object,
                args,
                written,
            } if let Some(class) = self.class(*object)
                && self.is_method(class, "[]") =>
            {
                let args = [&[*object], &args[..]].concat();
                self.method(target, class, "[]".into(), args, written, false, span);
            }
            InstrKind::SetIndex {
                target: object,
                args,
                written,
            } if let Some(class) = self.class(*object)
                && self.is_method(class, "[]=") =>
            {
                let args = [&[*object], &args[..]].concat();
                self.method(target, class, "[]=".into(), args, written, false, span);
            }
            InstrKind::Ready(object) if let Some(class) = self.class(*object) => {
                self.ready(target, *object, class, span);
            }
            InstrKind::Seed { from, values, .. } => {
                let mut parts = Vec::new();
                if from.is_some() {
                    parts = self.seed_parts(span);
                }
                parts.extend(values.iter().map(|(_, value)| *value));
                self.set_seed(target, parts, span);
            }
            InstrKind::Build { class, values, .. } => {
                let mut parts = Vec::new();
                let mut fields = Vec::new();
                let mut made = *class;
                if let Some((class, above)) = self.seed.clone() {
                    (made, fields) = (class, above);
                    parts = self.seed_parts(span);
                }
                fields.extend(values.iter().map(|(field, _)| *field));
                parts.extend(values.iter().map(|(_, value)| *value));
                self.call(target, Key::Build(made, fields), parts, span);
            }
            InstrKind::Call {
                func,
                args,
                block: None,
            } if self.is_own_new(*func) => {
                let (seed, func) = (args[0], *func);
                let (class, fields) = match self.seeds.get(&seed) {
                    Some(seed) => seed.clone(),
                    None => match self.vars[target].ty {
                        Ty::Class(class) => (class, Vec::new()),
                        _ => return self.push(target, kind, span),
                    },
                };
                let mut args = args.clone();
                if fields.is_empty() {
                    args[0] = self.emit(InstrKind::Bool(false), Ty::Bool, span);
                }
                self.call(target, Key::New(func, class, fields), args, span);
            }
            InstrKind::Call {
                func,
                args,
                block: None,
            } if let Some(object) = args.first()
                && self.is_guarded(*func, *object) =>
            {
                let class = self.class(*object).expect("it is an object");
                self.call(target, Key::Direct(class, *func), args.clone(), span);
            }
            InstrKind::Call {
                func,
                args,
                block: None,
            } if self.is_default_of_new(*func) => {
                let (func, mut args) = (*func, args.clone());
                args[0] = self.emit(InstrKind::Bool(false), Ty::Bool, span);
                let block = None;
                self.push(target, InstrKind::Call { func, args, block }, span);
            }
            _ if is_place => self.push(target, InstrKind::Place(Box::new(kind)), span),
            _ => self.push(target, kind, span),
        }
    }

    /// Whether it counts a default value for an own `new`. It gets the hidden parameter too, but does
    /// not look at it.
    fn is_default_of_new(&self, func: FuncId) -> bool {
        let program = self.objects.program;
        !Program::is_builtin(func)
            && self.objects.reached.contains(&func)
            && has_seed(&program.functions[func])
    }

    /// Whether it is not the built-in `to_s` or `hash`, and not a name that the class does not have:
    /// there is an error of types about it.
    fn is_method(&self, class: ClassId, name: &str) -> bool {
        let class = &self.objects.program.classes[class];
        let is_field = class.field(name.trim_end_matches('=')).is_some();
        match name {
            "hash" => false,
            "to_s" => class.method(name).is_none() && is_field,
            _ => is_field || class.method(name).is_some(),
        }
    }

    fn is_own_new(&self, func: FuncId) -> bool {
        let program = self.objects.program;
        if Program::is_builtin(func) || !self.objects.reached.contains(&func) {
            return false;
        }
        program.functions[func]
            .instrs()
            .any(|instr| match &instr.kind {
                InstrKind::Build { .. } => true,
                InstrKind::Seed { from, .. } => from.is_some(),
                _ => false,
            })
    }

    /// Whether something is checked around this call of a method. A method has already opened its
    /// own object.
    fn is_guarded(&self, func: FuncId, object: VarId) -> bool {
        let Some(class) = self.class(object) else {
            return false;
        };
        if self.new.contains(&object) || object == 0 && self.has_self {
            return false;
        }
        let program = self.objects.program;
        let mut heirs = heirs(program, class);
        heirs.any(|id| {
            let class = &program.classes[id];
            let mut methods = class.methods.iter();
            !class.invariants.is_empty() && methods.any(|method| method.func == func)
        })
    }

    /// The hidden parameter with the values of fields from heirs.
    fn seed_parts(&mut self, span: Span) -> Vec<VarId> {
        let Some((class, fields)) = self.seed.clone() else {
            return Vec::new();
        };
        let types = &self.objects.program.classes[class].fields;
        let parts = fields.iter().enumerate();
        let parts: Vec<_> = parts.map(|(i, field)| (i, types[*field].ty)).collect();
        let parts = parts.into_iter().map(|(index, ty)| {
            let part = InstrKind::Part {
                value: 0,
                index,
                from_end: false,
            };
            self.emit(part, ty, span)
        });
        parts.collect()
    }

    fn set_seed(&mut self, target: VarId, parts: Vec<VarId>, span: Span) {
        let seed = &self.seeds[&target];
        self.vars[target].ty = self.objects.seed_type(seed);
        let kind = match parts.is_empty() {
            true => InstrKind::Bool(false),
            false => InstrKind::Tuple(parts),
        };
        self.push(target, kind, span);
    }

    fn ready(&mut self, target: VarId, object: VarId, class: ClassId, span: Span) {
        let about = &self.objects.program.classes[class];
        let mut fields = about.fields.iter();
        let has_setters = fields.any(|field| about.setter(&field.name).is_some());
        if has_setters || !about.invariants.is_empty() {
            self.vars.push(unnamed(Ty::Nil));
            let nil = self.vars.len() - 1;
            self.call(nil, Key::Ready(class), vec![object], span);
        }
        self.push(target, InstrKind::Copy(object), span);
    }

    fn field(
        &mut self,
        target: VarId,
        (object, class, field): (VarId, ClassId, FieldId),
        is_place: bool,
        span: Span,
    ) {
        let program = self.objects.program;
        let is_lazy = |id: &ClassId| program.classes[*id].fields[field].lazy.is_some();
        let of = self.class(object).expect("it is an object");
        if is_lazy(&class) || heirs(program, of).any(|id| is_lazy(&id)) {
            return self.call(target, Key::Lazy(of, field), vec![object], span);
        }
        let kind = InstrKind::Field {
            object,
            class,
            field,
        };
        let kind = match is_place {
            true => InstrKind::Place(Box::new(kind)),
            false => kind,
        };
        self.push(target, kind, span);
    }

    /// `x.name(...)`. The first argument is the object.
    #[allow(clippy::too_many_arguments)]
    fn method(
        &mut self,
        target: VarId,
        class: ClassId,
        name: Rc<str>,
        args: Vec<VarId>,
        written: &Written,
        is_place: bool,
        span: Span,
    ) {
        let count = args.len() - 1;
        let heirs = self.objects.heirs(class);
        let targets = heirs.iter();
        let targets = targets.map(|id| self.objects.target(*id, &name, count, written));
        let targets: Vec<Target> = targets.collect();
        let object = args[0];
        let has_invariant = heirs.iter().any(|id| self.objects.has_invariant(*id));
        let is_open = self.new.contains(&object) || object == 0 && self.has_self;
        let is_one = targets.windows(2).all(|pair| pair[0] == pair[1]);
        match targets.first() {
            Some(Target::Field(field)) if is_one => {
                return self.field(target, (object, class, *field), is_place, span);
            }
            Some(Target::SetField(field)) if is_one && (is_open || !has_invariant) => {
                let kind = InstrKind::SetField {
                    object,
                    class,
                    field: *field,
                    value: args[1],
                };
                return self.push(target, kind, span);
            }
            Some(Target::Call {
                func, args: given, ..
            }) if is_one && (is_open || !has_invariant) => {
                let given = given.iter().map(|given| match given {
                    Given::Arg(arg) => Some(args[arg + 1]),
                    _ => None,
                });
                if let Some(given) = given.collect::<Option<Vec<_>>>() {
                    let args = [vec![object], given].concat();
                    return self.push(target, call(*func, args), span);
                }
            }
            _ => {}
        }
        let key = Key::Method(class, name, count, written.labels.clone());
        self.call(target, key, args, span);
    }
}

fn call(func: FuncId, args: Vec<VarId>) -> InstrKind {
    InstrKind::Call {
        func,
        args,
        block: None,
    }
}

/// A function made here, block by block.
struct Bridge<'a> {
    program: &'a Program,
    function: Function,
    /// How many calls deeper than the caller the code is, besides the call itself.
    depth: usize,
    span: Span,
    /// The block being written.
    block: usize,
}

impl<'a> Bridge<'a> {
    fn new(
        program: &'a Program,
        name: &str,
        own: Ty,
        args: &[(Ty, Option<Borrow>)],
        result: Ty,
        span: Span,
    ) -> Self {
        let args = [&[(own, None)], args].concat();
        Self::without_self(program, name, &args, result, span)
    }

    fn without_self(
        program: &'a Program,
        name: &str,
        args: &[(Ty, Option<Borrow>)],
        result: Ty,
        span: Span,
    ) -> Self {
        let vars = args.iter().enumerate().map(|(i, (ty, _))| Var {
            name: Some(format!("a{i}")),
            ty: *ty,
        });
        let borrows = args.iter().enumerate();
        let borrows = borrows.filter_map(|(i, (_, borrow))| Some((i, (*borrow)?)));
        let function = Function {
            borrows: borrows.collect(),
            result,
            is_bridge: true,
            blocks: Vec::new(),
            ..Function::empty(name, args.len(), vars.collect())
        };
        let mut bridge = Self {
            program,
            function,
            depth: 0,
            span,
            block: 0,
        };
        bridge.start();
        bridge
    }

    /// A new block, the code goes there now.
    fn start(&mut self) -> usize {
        self.function.blocks.push(Block {
            region: None,
            instrs: Vec::new(),
            end: End::Jump(0),
        });
        self.function.inlined.push(Inlined {
            depth: self.depth,
            ..Inlined::default()
        });
        self.block = self.function.blocks.len() - 1;
        self.block
    }

    /// The code after this is so many calls deep.
    fn go(&mut self, depth: usize) {
        if self.depth != depth {
            self.depth = depth;
            let before = self.block;
            let next = self.start();
            self.function.blocks[before].end = End::Jump(next);
        }
    }

    fn end(&mut self, end: End) {
        self.function.blocks[self.block].end = end;
    }

    fn emit(&mut self, kind: InstrKind, ty: Ty) -> VarId {
        let target = self.function.vars.len();
        self.function.vars.push(unnamed(ty));
        let span = self.span;
        let instrs = &mut self.function.blocks[self.block].instrs;
        instrs.push(Instr { target, kind, span });
        target
    }

    fn call(&mut self, func: FuncId, args: Vec<VarId>) -> VarId {
        self.emit(call(func, args), self.program.functions[func].result)
    }

    fn set_field(&mut self, object: VarId, class: ClassId, field: FieldId, value: VarId) {
        let kind = InstrKind::SetField {
            object,
            class,
            field,
            value,
        };
        self.emit(kind, Ty::Nil);
    }

    fn need(&mut self, class: ClassId, field: FieldId, absent: Absent) {
        let need = ObjectOp::Need {
            object: 0,
            class,
            field,
            absent,
        };
        self.emit(InstrKind::Object(need), Ty::Nil);
    }

    /// `after` is the method that has just ended.
    fn check_invariants(&mut self, class: ClassId, after: Option<FuncId>) {
        let after = after.map(|func| Rc::<str>::from(shown_name(self.program, func)));
        for func in &self.program.classes[class].invariants {
            let check = ObjectOp::Invariant {
                func: *func,
                object: 0,
                after: after.clone(),
            };
            self.emit(InstrKind::Object(check), Ty::Nil);
        }
    }

    /// What to do for each class of the object.
    fn dispatch(&mut self, targets: Vec<(ClassId, Target)>) {
        // Classes with an `invariant` have their own checks.
        let same = |a: &(ClassId, Target), b: &(ClassId, Target)| {
            let of = |id: ClassId| &self.program.classes[id].invariants;
            a.1 == b.1 && of(a.0) == of(b.0)
        };
        let mut groups: Vec<Vec<(ClassId, Target)>> = Vec::new();
        for one in targets {
            match groups.iter_mut().find(|group| same(&group[0], &one)) {
                Some(group) => group.push(one),
                None => groups.push(vec![one]),
            }
        }
        // The biggest group needs no checks.
        let biggest = (0..groups.len()).max_by_key(|i| groups[*i].len());
        let Some(biggest) = biggest else {
            // Nobody makes such objects.
            self.emit(InstrKind::Object(ObjectOp::Never), Ty::Never);
            return self.end(End::Jump(self.block));
        };
        let rest = groups.swap_remove(biggest);
        let mut tests = VecDeque::new();
        for group in &groups {
            for (class, _) in group {
                let test = ObjectOp::Exactly {
                    object: 0,
                    class: *class,
                };
                let is = self.emit(InstrKind::Object(test), Ty::Bool);
                let from = self.block;
                self.start();
                tests.push_back((from, is, self.block));
            }
        }
        let (class, target) = &rest[0];
        self.run(*class, target);
        for group in &groups {
            let (class, target) = &group[0];
            self.depth = 0;
            let yes = self.start();
            for _ in group {
                let (from, condition, no) = tests.pop_front().expect("each class has a check");
                self.function.blocks[from].end = End::Branch { condition, yes, no };
            }
            self.run(*class, target);
        }
    }

    /// The code for one class, until the end of the function.
    fn run(&mut self, class: ClassId, target: &Target) {
        let has_invariant = !self.program.classes[class].invariants.is_empty();
        match target {
            Target::Field(field) => {
                let value = self.read(class, *field);
                self.end(End::Return(value));
            }
            Target::Lazy(field, func) => self.run_lazy(class, *field, *func),
            Target::SetField(field) if !has_invariant => {
                self.set_field(0, class, *field, 1);
                self.return_nil();
            }
            Target::SetField(field) => {
                let is_new = self.emit(InstrKind::Object(ObjectOp::Open(0)), Ty::Bool);
                self.set_field(0, class, *field, 1);
                self.if_opened(is_new, |code| {
                    code.check_invariants(class, None);
                    code.emit(InstrKind::Object(ObjectOp::Shut(0)), Ty::Nil);
                    code.return_nil();
                });
                self.return_nil();
            }
            Target::Call {
                func,
                args,
                private,
            } => {
                if has_invariant {
                    let is_new = self.emit(InstrKind::Object(ObjectOp::Open(0)), Ty::Bool);
                    self.if_opened(is_new, |code| {
                        let result = code.run_call(*func, args);
                        if !private {
                            code.check_invariants(class, Some(*func));
                        }
                        code.emit(InstrKind::Object(ObjectOp::Shut(0)), Ty::Nil);
                        code.return_value(result);
                    });
                }
                let result = self.run_call(*func, args);
                self.return_value(result);
            }
        }
    }

    /// Runs this code one call deeper if the object was not open. The code after it is for the other
    /// case.
    fn if_opened(&mut self, condition: VarId, code: impl FnOnce(&mut Self)) {
        let (from, depth) = (self.block, self.depth);
        self.depth = depth + 1;
        let yes = self.start();
        code(self);
        self.depth = depth;
        let no = self.start();
        self.function.blocks[from].end = End::Branch { condition, yes, no };
    }

    fn run_call(&mut self, func: FuncId, given: &[Given]) -> VarId {
        let depth = self.depth;
        let mut args = vec![0];
        for given in given {
            args.push(match given {
                Given::Arg(arg) => arg + 1,
                Given::Default(default, _) => {
                    self.go(depth + 1);
                    self.call(*default, args.clone())
                }
                Given::Rest(rest, ty) => {
                    let rest = rest.iter().map(|arg| arg + 1).collect();
                    self.emit(InstrKind::Array(rest), *ty)
                }
            });
        }
        self.go(depth);
        self.call(func, args)
    }

    fn run_lazy(&mut self, class: ClassId, field: FieldId, func: FuncId) {
        let from = self.block;
        let start = ObjectOp::Start {
            object: 0,
            class,
            field,
        };
        let condition = self.emit(InstrKind::Object(start), Ty::Bool);
        let yes = self.start();
        let value = self.call(func, vec![0]);
        self.set_field(0, class, field, value);
        let after = self.block;
        let no = self.start();
        self.function.blocks[after].end = End::Jump(no);
        self.function.blocks[from].end = End::Branch { condition, yes, no };
        let value = self.read(class, field);
        self.end(End::Return(value));
    }

    fn read(&mut self, class: ClassId, field: FieldId) -> VarId {
        let ty = self.program.classes[class].fields[field].ty;
        let kind = InstrKind::Field {
            object: 0,
            class,
            field,
        };
        self.emit(kind, ty)
    }

    fn return_nil(&mut self) {
        let nil = self.emit(InstrKind::Nil, Ty::Nil);
        self.end(End::Return(nil));
    }

    fn return_value(&mut self, value: VarId) {
        if self.function.result == Ty::Nil {
            return self.return_nil();
        }
        self.end(End::Return(value));
    }

    fn done(self) -> Function {
        self.function
    }
}

impl Program {
    /// A field together with the class that has it first: heirs have the same one.
    pub fn field_key(&self, class: ClassId, field: FieldId) -> (ClassId, Rc<str>) {
        let field = &self.classes[class].fields[field];
        (field.owner, field.name.clone())
    }
}
