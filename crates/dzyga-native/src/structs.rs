//! What structs add to the checks: which methods an instruction calls, which of them change the
//! struct they are called on, and where that struct lies.

use std::collections::{HashMap, HashSet};

use dzyga_ir::{
    BinaryOp, Class, ClassId, ConstId, FieldId, FuncId, Function, InstrKind, Method, Program, Ty,
    Use, VarId, Written, arrange, own_operator,
};

/// Where a struct before a dot lies.
#[derive(Clone, Debug, PartialEq)]
pub enum Origin {
    /// `self` or its field.
    Itself,
    /// A variable, a parameter or their field.
    Variable,
    Constant(ConstId),
    /// A field with its own setter: the code as written.
    Setter(String),
    /// The result of a call or an operation.
    Copy,
}

/// A place in a function that changes a struct.
pub struct Change<'a> {
    pub object: VarId,
    pub what: What<'a>,
}

pub enum What<'a> {
    Field(ClassId, FieldId),
    Method(&'a str),
}

/// The struct with its number.
pub fn class(program: &Program, ty: Ty) -> Option<(ClassId, &Class)> {
    match ty {
        Ty::Struct(id) => Some((id, &program.classes[id])),
        _ => None,
    }
}

/// Whether the first parameter is `self` of a struct.
pub fn has_self(function: &Function) -> bool {
    let first = function.vars.first().filter(|_| function.params > 0);
    first.is_some_and(|var| var.name.as_deref() == Some("self") && matches!(var.ty, Ty::Struct(_)))
}

/// The read inside `Place` or the instruction itself.
pub fn inner(kind: &InstrKind) -> &InstrKind {
    match kind {
        InstrKind::Place(read) => read,
        kind => kind,
    }
}

/// `x.name(...)` or `x.name`, where `x` is a struct.
pub fn method<'a>(
    program: &'a Program,
    function: &Function,
    kind: &'a InstrKind,
) -> Option<(ClassId, &'a Class, Use)> {
    let (object, name) = match kind {
        InstrKind::Method { receiver, name, .. } => (receiver, name),
        InstrKind::Member { object, name, .. } => (object, name),
        _ => return None,
    };
    let (id, class) = class(program, function.vars[*object].ty)?;
    let found = class.find(id, name, function.class).ok()?;
    Some((id, class, found))
}

/// The parameters of a method without arguments: their default values are called.
fn defaults<'a>(
    method: &'a Method,
    count: usize,
    written: &Written,
) -> impl Iterator<Item = FuncId> + 'a {
    // If the arguments are wrong, there is an error about it already.
    let given = arrange(&method.params, "", count, written).unwrap_or_default();
    let params = method.params.iter().zip(given);
    params.filter_map(|(param, arg)| if arg.is_none() { param.default } else { None })
}

/// The functions this instruction calls.
pub fn calls(program: &Program, function: &Function, kind: &InstrKind) -> Vec<FuncId> {
    let ty = |id: &VarId| function.vars[*id].ty;
    let kind = inner(kind);
    match kind {
        InstrKind::Call { func, .. } if !Program::is_builtin(*func) => vec![*func],
        InstrKind::Method { .. } | InstrKind::Member { .. } => {
            let Some((_, class, Use::Method(found))) = method(program, function, kind) else {
                return Vec::new();
            };
            let found = &class.methods[found];
            // These two are not supported yet, whatever their code is.
            if ["to_s", "hash"].contains(&&*found.name) {
                return Vec::new();
            }
            let none = Written::default();
            let (count, written) = match kind {
                InstrKind::Method { args, written, .. } => (args.len(), written),
                _ => (0, &none),
            };
            defaults(found, count, written)
                .chain([found.func])
                .collect()
        }
        InstrKind::Binary { op, left, .. } => {
            let Some((id, class)) = class(program, ty(left)) else {
                return Vec::new();
            };
            if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) {
                return equalities(program, id);
            }
            own_operator(class, *op)
                .map(|method| method.func)
                .into_iter()
                .collect()
        }
        InstrKind::Index { target, .. } => operator(program, ty(target), "[]"),
        InstrKind::SetIndex { target, .. } => operator(program, ty(target), "[]="),
        _ => Vec::new(),
    }
}

fn operator(program: &Program, ty: Ty, name: &str) -> Vec<FuncId> {
    let method = class(program, ty).and_then(|(_, class)| class.method(name));
    method.map(|method| method.func).into_iter().collect()
}

/// Every own `==` that comparing two such structs can call.
fn equalities(program: &Program, id: ClassId) -> Vec<FuncId> {
    let mut found = Vec::new();
    visit(program, id, |class| match class.method("==") {
        Some(method) => {
            found.push(method.func);
            false
        }
        None => true,
    });
    found
}

/// Goes over this struct and the structs in its fields, each one once. `see` tells whether to look
/// at the fields.
pub fn visit<'a>(program: &'a Program, id: ClassId, mut see: impl FnMut(&'a Class) -> bool) {
    let mut seen = HashSet::from([id]);
    let mut queue = vec![id];
    while let Some(id) = queue.pop() {
        let class = &program.classes[id];
        if !see(class) {
            continue;
        }
        for field in &class.fields {
            if let Ty::Struct(inner) = field.ty
                && seen.insert(inner)
            {
                queue.push(inner);
            }
        }
    }
}

/// Where the values of a function come from.
pub struct Origins<'a> {
    program: &'a Program,
    function: &'a Function,
    /// The instruction that gives each unnamed value.
    made: HashMap<VarId, &'a InstrKind>,
}

impl<'a> Origins<'a> {
    pub fn new(program: &'a Program, function: &'a Function) -> Self {
        let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
        let unnamed = instrs.filter(|instr| function.vars[instr.target].name.is_none());
        Self {
            program,
            function,
            made: unnamed.map(|instr| (instr.target, &instr.kind)).collect(),
        }
    }

    pub fn of(&self, id: VarId) -> Origin {
        if self.function.vars[id].name.is_some() {
            return if id == 0 && has_self(self.function) {
                Origin::Itself
            } else {
                Origin::Variable
            };
        }
        match self.made.get(&id) {
            Some(InstrKind::New(_)) => Origin::Variable,
            Some(InstrKind::Place(read)) => match &**read {
                InstrKind::Copy(from) if self.function.vars[*from].name.is_some() => self.of(*from),
                // `x <<= value`: the operator changes the value that was read, and then it is
                // written back.
                InstrKind::Copy(_) => Origin::Variable,
                InstrKind::Const(id) => Origin::Constant(*id),
                InstrKind::Field { object, .. } => self.of(*object),
                // An element is changed right in the array.
                InstrKind::Index { target, .. }
                    if matches!(self.function.vars[*target].ty, Ty::Array(_)) =>
                {
                    Origin::Variable
                }
                _ => Origin::Copy,
            },
            Some(member @ InstrKind::Member { object, path, .. }) => {
                match method(self.program, self.function, member) {
                    Some((_, class, Use::Field(field))) => {
                        if class.setter(&class.fields[field].name).is_some() {
                            return Origin::Setter(path.to_string());
                        }
                        self.of(*object)
                    }
                    _ => Origin::Copy,
                }
            }
            _ => Origin::Copy,
        }
    }

    /// Whether this variable is not a value but a place where a struct lies.
    pub fn is_place(&self, id: VarId) -> bool {
        if !matches!(self.function.vars[id].ty, Ty::Struct(_)) {
            return false;
        }
        match self.made.get(&id) {
            Some(InstrKind::Place(read)) => matches!(
                **read,
                InstrKind::Copy(_) | InstrKind::Const(_) | InstrKind::Field { .. }
            ),
            Some(member @ InstrKind::Member { .. }) => {
                let found = method(self.program, self.function, member);
                matches!(found, Some((_, _, Use::Field(_))))
            }
            _ => false,
        }
    }
}

/// Functions that change the struct their `self` is. It does not matter whether the program gets
/// to the change.
pub fn changing(program: &Program) -> HashSet<FuncId> {
    let mut found = HashSet::new();
    // Whose change of `self` depends on each function.
    let mut callers: HashMap<FuncId, Vec<FuncId>> = HashMap::new();
    let mut queue = Vec::new();
    for (id, function) in program.functions.iter().enumerate() {
        if !has_self(function) {
            continue;
        }
        let origins = Origins::new(program, function);
        let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
        for instr in instrs {
            let own = |object| origins.of(object) == Origin::Itself;
            if let Some((object, ..)) = field_change(program, function, &instr.kind)
                && own(object)
            {
                queue.push(id);
            }
            if let Some((object, funcs, _)) = calls_on(program, function, &instr.kind)
                && own(object)
            {
                for func in funcs {
                    callers.entry(func).or_default().push(id);
                }
            }
        }
    }
    while let Some(id) = queue.pop() {
        if found.insert(id) {
            queue.extend(callers.remove(&id).unwrap_or_default());
        }
    }
    found
}

/// The write to a field in this instruction.
fn field_change(
    program: &Program,
    function: &Function,
    kind: &InstrKind,
) -> Option<(VarId, ClassId, FieldId)> {
    match kind {
        InstrKind::SetField {
            object,
            class,
            field,
            ..
        } if program.classes[*class].is_struct() => Some((*object, *class, *field)),
        InstrKind::SetName { object, name, .. } => {
            let (id, class) = class(program, function.vars[*object].ty)?;
            match class.find_write(id, name, function.class) {
                Ok(Use::Field(field)) => Some((*object, id, field)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The struct this instruction calls a method on, the functions that get it as `self` and the name
/// of the method. Operators that work with a copy are not here.
fn calls_on<'a>(
    program: &'a Program,
    function: &Function,
    kind: &'a InstrKind,
) -> Option<(VarId, Vec<FuncId>, &'a str)> {
    let kind = inner(kind);
    let object = match kind {
        InstrKind::Call { func, args, .. } => {
            let called = &program.functions[*func];
            if !has_self(called) {
                return None;
            }
            let name = called.name.rsplit('.').next().unwrap_or(&called.name);
            return Some((args[0], vec![*func], name));
        }
        InstrKind::Method { receiver, name, .. } => (*receiver, &**name),
        InstrKind::Member { object, name, .. } => (*object, &**name),
        InstrKind::Binary {
            op: BinaryOp::Push,
            left,
            ..
        } => (*left, "<<"),
        InstrKind::Index { target, .. } => (*target, "[]"),
        InstrKind::SetIndex { target, .. } => (*target, "[]="),
        _ => return None,
    };
    let (object, name) = object;
    class(program, function.vars[object].ty)?;
    Some((object, calls(program, function, kind), name))
}

/// What this instruction changes. `changing` are the functions that change their `self`.
pub fn change<'a>(
    program: &'a Program,
    function: &Function,
    kind: &'a InstrKind,
    changing: &HashSet<FuncId>,
) -> Option<Change<'a>> {
    if let Some((object, class, field)) = field_change(program, function, kind) {
        let what = What::Field(class, field);
        return Some(Change { object, what });
    }
    let (object, funcs, name) = calls_on(program, function, kind)?;
    let changes = funcs.iter().any(|func| changing.contains(func));
    changes.then_some(Change {
        object,
        what: What::Method(name),
    })
}

/// The operator whose code this is, if it works with a copy of `self`.
pub fn copying_operator<'a>(
    program: &'a Program,
    id: FuncId,
    function: &Function,
) -> Option<&'a str> {
    let class = &program.classes[function.class.filter(|_| has_self(function))?];
    let method = class.methods.iter().find(|method| method.func == id)?;
    let name = &*method.name;
    let is_operator = !name.starts_with(|c: char| c.is_alphabetic() || c == '_');
    (is_operator && !["<<", "[]", "[]="].contains(&name)).then_some(name)
}

/// How much place a struct takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    /// How many numbers and `Bool`s are in it, together with the nested ones.
    pub values: u64,
    pub bytes: u64,
    /// How many structs are nested, together with this one.
    pub depth: usize,
}

/// Sizes of this struct and of everything in it. The nesting can be as deep as the file is long, so
/// there is no recursion.
pub fn measure(program: &Program, id: ClassId, sizes: &mut HashMap<ClassId, Size>) {
    let mut path = vec![id];
    while let Some(id) = path.last().copied() {
        let fields = &program.classes[id].fields;
        let inner = fields.iter().filter_map(|field| match field.ty {
            Ty::Struct(inner) => Some(inner),
            _ => None,
        });
        let before = path.len();
        path.extend(inner.filter(|inner| !sizes.contains_key(inner)));
        if path.len() > before {
            continue;
        }
        path.pop();
        let mut size = Size {
            values: 0,
            bytes: 0,
            depth: 1,
        };
        for field in fields {
            let (values, bytes, depth) = match field.ty {
                Ty::Struct(inner) => {
                    let inner = sizes[&inner];
                    (inner.values, inner.bytes, inner.depth)
                }
                // `Bool` takes less only next to another one, but a bit more is fine here.
                _ => (1, 8, 0),
            };
            size.values = size.values.saturating_add(values);
            size.bytes = size.bytes.saturating_add(bytes);
            size.depth = size.depth.max(depth + 1);
        }
        sizes.insert(id, size);
    }
}
