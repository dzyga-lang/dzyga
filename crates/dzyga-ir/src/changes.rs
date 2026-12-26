//! Changes of structs that would be lost: which methods an instruction calls, which of them change
//! the struct they are called on, and where that struct lies.

use std::collections::{BTreeSet, HashMap, HashSet};

use dzyga_syntax::Error;

use crate::borrow::{filled_by_star, passed};
use crate::names::SELF;
use crate::{
    BinaryOp, BlockId, Class, ClassId, ConstId, End, FieldId, FuncId, Function, InstrKind, Method,
    ObjectOp, OuterVar, Program, Ty, Use, VarId, Written, arrange, own_operator,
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
    /// A field of an object that cannot be written from here.
    Closed(ClassId, FieldId),
    /// The copy of `self` in a lambda.
    Lambda,
    /// A field of an error.
    Error,
    /// It depends on a value whose type is not known.
    Unknown,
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
    // The first variables of a lambda are cells.
    let is_method = function.params > 0 && function.cells == 0;
    let first = function.vars.first().filter(|_| is_method);
    first.is_some_and(|var| var.name.as_deref() == Some(SELF) && matches!(var.ty, Ty::Struct(_)))
}

/// The function in whose text the language block is written, or the function itself.
fn around(program: &Program, mut id: FuncId) -> FuncId {
    while let Some(outer) = program.functions[id].outer {
        id = outer;
    }
    id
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
    kind: &InstrKind,
) -> Option<(ClassId, &'a Class, Use)> {
    let (object, name) = match kind {
        InstrKind::Method { receiver, name, .. } => (receiver, name),
        InstrKind::Member { object, name, .. } => (object, name),
        _ => return None,
    };
    let (id, class) = class(program, function.vars[*object].ty)?;
    let name = class.runs(name);
    let from = function.sees(&program.classes, id, name);
    let found = Class::find(&program.classes, id, name, from).ok()?;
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
    if let Some(value) = shown(program, function, kind) {
        return texts(program, function.vars[value].ty);
    }
    match kind {
        InstrKind::Call { func, .. } if !Program::is_builtin(*func) => vec![*func],
        InstrKind::Object(ObjectOp::Invariant { func, .. }) => vec![*func],
        // Fields can have an own `to_s`.
        InstrKind::Plain(object) => {
            let Ty::Class(id) = ty(object) else {
                return Vec::new();
            };
            let fields = heirs(program, id).flat_map(|id| &program.classes[id].fields);
            fields.flat_map(|field| texts(program, field.ty)).collect()
        }
        InstrKind::Method { .. } | InstrKind::Member { .. } => {
            let Some((_, class, Use::Method(found))) = method(program, function, kind) else {
                return Vec::new();
            };
            let found = &class.methods[found];
            // It is not supported yet, whatever its code is.
            if &*found.name == "hash" {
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
            if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) {
                return equalities(program, ty(left));
            }
            let Some((_, class)) = class(program, ty(left)) else {
                return Vec::new();
            };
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

/// The value whose text the instruction makes: for `#{}`, `to_s` and `join`. A struct can have a
/// field with the name `to_s`, that is only a read.
pub fn shown(program: &Program, function: &Function, kind: &InstrKind) -> Option<VarId> {
    match kind {
        InstrKind::Text(value) => Some(*value),
        InstrKind::Method {
            receiver: value,
            name,
            ..
        }
        | InstrKind::Member {
            object: value,
            name,
            ..
        } => {
            let is_array = matches!(function.vars[*value].ty, Ty::Array(_));
            let is_field = || match function.vars[*value].ty {
                Ty::Class(id) => {
                    let class = &program.classes[id];
                    class.method(name).is_none() && class.field(name).is_some()
                }
                _ => matches!(method(program, function, kind), Some((_, _, Use::Field(_)))),
            };
            let is_text = &**name == "to_s" && !is_field() || &**name == "join" && is_array;
            is_text.then_some(*value)
        }
        _ => None,
    }
}

/// Every own `to_s` that making the text of such a value can call.
pub fn texts(program: &Program, ty: Ty) -> Vec<FuncId> {
    own_methods(program, ty, "to_s")
}

/// Every own `==` that comparing two such values can call.
pub fn equalities(program: &Program, ty: Ty) -> Vec<FuncId> {
    own_methods(program, ty, "==")
}

/// The method with this name of every struct in the value. Nobody looks inside a struct that has it.
fn own_methods(program: &Program, ty: Ty, name: &str) -> Vec<FuncId> {
    let mut found = Vec::new();
    visit(program, ty, |ty| {
        let (class, has_fields) = match ty {
            // Without an own `==` two objects are equal only if this is one object.
            Ty::Class(id) => (&program.classes[id], name != "=="),
            ty => match class(program, ty) {
                Some((_, class)) => (class, true),
                None => return true,
            },
        };
        match class.method(name) {
            Some(method) => {
                found.push(method.func);
                false
            }
            None => has_fields,
        }
    });
    found
}

/// The types of the values that lie right in a value of this type.
pub fn parts(program: &Program, ty: Ty) -> Vec<Ty> {
    match ty {
        Ty::Struct(id) => {
            let fields = program.classes[id].fields.iter();
            fields.map(|field| field.ty).collect()
        }
        Ty::Enum(id) => {
            let variants = program.enums[id].variants.iter();
            let types = variants.flat_map(|variant| &variant.types);
            types.copied().collect()
        }
        Ty::Tuple(id) => program.types.parts(id).to_vec(),
        _ => Vec::new(),
    }
}

/// How many types `visit` can meet before it stops looking at types with parentheses.
pub const MAX_SEEN: usize = 1000;

/// Goes over this type and the types of everything that such a value leads to, each one once and
/// without `?`. `see` tells whether to look inside. For an object it gets the class it was made of.
pub fn visit(program: &Program, ty: Ty, see: impl FnMut(Ty) -> bool) {
    go_over(program, &program.created, ty, true, see);
}

/// The same, but these are the classes that have objects.
pub(crate) fn visit_with(
    program: &Program,
    created: &BTreeSet<ClassId>,
    ty: Ty,
    see: impl FnMut(Ty) -> bool,
) {
    go_over(program, created, ty, true, see);
}

/// The classes of the objects that a value of this class can be.
pub fn heirs(program: &Program, class: ClassId) -> impl Iterator<Item = ClassId> {
    heirs_in(program, &program.created, class)
}

pub(crate) fn heirs_in<'a>(
    program: &'a Program,
    created: &'a BTreeSet<ClassId>,
    class: ClassId,
) -> impl Iterator<Item = ClassId> + 'a {
    let is_heir = move |id: &ClassId| program.classes.as_ancestor(*id, class) == Some(class);
    created.iter().copied().filter(is_heir)
}

/// The same only for what lies right in the value: elements of an array lie in another place.
pub fn visit_value(program: &Program, ty: Ty, see: impl FnMut(Ty) -> bool) {
    go_over(program, &BTreeSet::new(), ty, false, see);
}

fn go_over(
    program: &Program,
    created: &BTreeSet<ClassId>,
    ty: Ty,
    has_items: bool,
    mut see: impl FnMut(Ty) -> bool,
) {
    // Behind a class there can be an object of any its heir.
    let exact = |ty: Ty| match ty {
        Ty::Class(id) if has_items => heirs_in(program, created, id).map(Ty::Class).collect(),
        ty => vec![ty],
    };
    let mut queue = exact(program.types.without_nil(ty));
    let mut seen: HashSet<Ty> = queue.iter().copied().collect();
    while let Some(ty) = queue.pop() {
        if !see(ty) {
            continue;
        }
        let inside = match ty {
            Ty::Array(id) if has_items => vec![program.types.item(id)],
            Ty::Class(id) if has_items => {
                let fields = program.classes[id].fields.iter();
                fields.map(|field| field.ty).collect()
            }
            ty => parts(program, ty),
        };
        let inside = inside
            .into_iter()
            .map(|part| program.types.without_nil(part));
        for part in inside.flat_map(exact) {
            // `enum Tree(T)` with data of type `Tree(Array(T))` has no end.
            let has_end = seen.len() < MAX_SEEN || program.types.args(part).is_none();
            if has_end && seen.insert(part) {
                queue.push(part);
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
            return named(self.function, id);
        }
        match self.made.get(&id) {
            Some(InstrKind::New(_)) => Origin::Variable,
            Some(InstrKind::Place(read)) => match &**read {
                InstrKind::Copy(from) if self.function.vars[*from].name.is_some() => self.of(*from),
                // `x <<= value`: the operator changes the value that was read, and then it is
                // written back.
                InstrKind::Copy(_) => Origin::Variable,
                InstrKind::Const(id) => Origin::Constant(*id),
                InstrKind::Field { class, field, .. }
                    if self.program.classes[*class].is_wrapper =>
                {
                    Origin::Closed(*class, *field)
                }
                InstrKind::Field { object, .. } => self.in_object(*object),
                InstrKind::Outer(var) => self.outer(*var),
                InstrKind::Load(cell) => match self.made.get(cell) {
                    Some(InstrKind::Outer(var)) => self.outer(*var),
                    _ => self.of(*cell),
                },
                InstrKind::Index { target, .. } => match self.function.vars[*target].ty {
                    // An element is changed right in the collection.
                    Ty::Array(_) | Ty::Hash(_) => match self.of(*target) {
                        constant @ Origin::Constant(_) => constant,
                        _ => Origin::Variable,
                    },
                    Ty::Unknown => Origin::Unknown,
                    _ => Origin::Copy,
                },
                _ => Origin::Copy,
            },
            Some(InstrKind::Move(from)) => self.of(*from),
            Some(InstrKind::ParentPlace {
                object,
                class,
                field,
            }) => {
                let class = &self.program.classes[*class];
                let name = &class.fields[*field].name;
                if class.setter(name).is_some() {
                    return Origin::Setter(format!("self.{name}"));
                }
                self.in_object(*object)
            }
            Some(InstrKind::Member { object, name, path }) => self.member(*object, name, path),
            _ => Origin::Copy,
        }
    }

    /// `object.name`
    fn member(&self, object: VarId, name: &str, path: &str) -> Origin {
        let ty = self.function.vars[object].ty;
        let Some(id) = ty.class() else {
            // `points.first!`: such types have methods, but no fields.
            return if ty.is_known() {
                Origin::Copy
            } else {
                Origin::Unknown
            };
        };
        let classes = &self.program.classes;
        let from = self.function.sees(classes, id, name);
        let found = Class::find(classes, id, name, from);
        let Ok(Use::Field(field)) = found else {
            return Origin::Copy;
        };
        let class = &classes[id];
        if matches!(self.function.vars[object].ty, Ty::Error(_)) {
            return Origin::Error;
        }
        if class.setter(name).is_some() {
            return Origin::Setter(path.to_string());
        }
        let is_closed = !class.fields[field].is_open(classes, from) && !class.is_struct();
        if is_closed || class.is_wrapper {
            return Origin::Closed(id, field);
        }
        self.in_object(object)
    }

    /// Where a struct in a field of this object lies.
    fn in_object(&self, object: VarId) -> Origin {
        match self.function.vars[object].ty {
            Ty::Struct(_) => self.of(object),
            Ty::Class(_) => Origin::Variable,
            Ty::Error(_) => Origin::Error,
            _ => Origin::Unknown,
        }
    }

    /// The variable of the code around a language block.
    fn outer(&self, var: OuterVar) -> Origin {
        let mut function = self.function;
        for _ in 0..var.level {
            let outer = function.outer.expect("the block is inside this code");
            function = &self.program.functions[outer];
        }
        named(function, var.var)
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

fn named(function: &Function, id: VarId) -> Origin {
    let var = &function.vars[id];
    let is_self = var.name.as_deref() == Some(SELF) && matches!(var.ty, Ty::Struct(_));
    // Code typed at a `debugger` has a cell of the struct itself.
    if is_self && id < function.cells && function.lambda.is_some() {
        Origin::Lambda
    } else if is_self {
        Origin::Itself
    } else {
        Origin::Variable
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
        let id = around(program, id);
        if !has_self(&program.functions[id]) {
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
            for object in lent(program, function, &instr.kind) {
                if own(object) {
                    queue.push(id);
                }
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

/// The structs that this instruction gives to `borrow mut`.
pub fn lent(program: &Program, function: &Function, kind: &InstrKind) -> Vec<VarId> {
    let args = passed(program, function, kind).unwrap_or_default().args;
    let is_struct = |id: &VarId| matches!(function.vars[*id].ty, Ty::Struct(_));
    let args = args.iter().filter(|arg| arg.is_lent()).map(|arg| arg.var);
    args.filter(is_struct).collect()
}

/// The write to a field in this instruction.
pub fn field_change(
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
            let (id, _) = class(program, function.vars[*object].ty)?;
            let id = program.types.base(id);
            let from = function.sees(&program.classes, id, name);
            match Class::find_write(&program.classes, id, name, from) {
                Ok(Use::Field(field)) => Some((*object, id, field)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The struct this instruction calls a method on, the functions that get it as `self` and the name
/// of the method. Operators that work with a copy are not here.
pub fn calls_on<'a>(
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
    let first = function.vars.first().filter(|_| has_self(function))?;
    let class = first.ty.class()?;
    // The code of a mixin works for a struct too, and the struct can have its own operator instead.
    let line = std::iter::successors(Some(class), |id| program.classes[*id].parent);
    let mut methods = line.flat_map(|id| &program.classes[id].methods);
    let method = methods.find(|method| method.func == id)?;
    let name = &*method.name;
    let is_operator = !name.starts_with(|c: char| c.is_alphabetic() || c == '_');
    let copies = name == "to_s" || is_operator && !["<<", "[]", "[]="].contains(&name);
    copies.then_some(name)
}

/// Changes of a struct that would be lost, or that a constant does not allow.
pub fn check(program: &Program, id: FuncId, changing: &HashSet<FuncId>) -> Vec<Error> {
    let function = &program.functions[id];
    let mut origins = None;
    let mut errors = Vec::new();
    for instr in function.blocks.iter().flat_map(|block| &block.instrs) {
        if let Some(name) = filled_by_star(program, function, &instr.kind)
            && !function.is_dynamic
        {
            let message = format!(
                "`{name}` is `borrow mut`, `*` cannot fill it: it gives a copy, the change would be \
                 lost"
            );
            let span = instr.span;
            errors.push(Error { span, message });
        }
        let lent = lent(program, function, &instr.kind).into_iter();
        let lent = lent.map(|object| (object, None));
        let change = change(program, function, &instr.kind, changing);
        let change = change.map(|change| (change.object, Some(change.what)));
        for (object, what) in change.into_iter().chain(lent) {
            let origins = origins.get_or_insert_with(|| Origins::new(program, function));
            let reason = match origins.of(object) {
                Origin::Variable | Origin::Unknown => continue,
                Origin::Itself => {
                    let id = around(program, id);
                    match copying_operator(program, id, &program.functions[id]) {
                        Some(operator) => format!("`{operator}` works with a copy"),
                        None => continue,
                    }
                }
                Origin::Constant(id) => {
                    format!("the struct is in constant `{}`", program.constants[id].name)
                }
                Origin::Setter(path) => format!("`{path}` has its own setter"),
                Origin::Copy => "it is a copy, the change would be lost".into(),
                Origin::Closed(class, _) if program.classes[class].is_wrapper => {
                    program.classes[class].never_written()
                }
                Origin::Closed(class, field) => {
                    let class = &program.classes[class];
                    let (field, class) = (&class.fields[field], class.title());
                    let (name, why) = (&field.name, field.closed());
                    format!("the struct is in field `{name}` of {class}, and the field is {why}")
                }
                Origin::Lambda => "the lambda sees a copy of the struct".into(),
                Origin::Error => "the struct is in an error, and errors never change".into(),
            };
            let message = match what {
                None => format!("a struct cannot be passed to `borrow mut` here: {reason}"),
                Some(What::Field(class, field)) => {
                    let class = &program.classes[class];
                    let (name, class) = (&class.fields[field].name, class.title());
                    format!("field `{name}` of {class} cannot be changed: {reason}")
                }
                Some(What::Method(name)) => {
                    format!("`{name}` changes the struct, it cannot be called here: {reason}")
                }
            };
            errors.push(Error {
                span: instr.span,
                message,
            });
        }
    }
    errors
}

/// Where an instruction stands: the block and the number in it.
pub type Place = (BlockId, usize);

/// Which `for`s are not over at the start of each block.
pub fn open_walks(function: &Function) -> Vec<Vec<Place>> {
    let mut walks = vec![None; function.blocks.len()];
    walks[0] = Some(Vec::new());
    let mut queue = vec![0];
    while let Some(id) = queue.pop() {
        let block = &function.blocks[id];
        let mut now = walks[id].clone().unwrap_or_default();
        for (i, instr) in block.instrs.iter().enumerate() {
            match instr.kind {
                InstrKind::Walk { .. } => now.push((id, i)),
                InstrKind::EndWalk => {
                    now.pop();
                }
                _ => {}
            }
        }
        for next in after(&block.end) {
            if walks[next].is_none() {
                walks[next] = Some(now.clone());
                queue.push(next);
            }
        }
    }
    walks.into_iter().map(Option::unwrap_or_default).collect()
}

/// The start of the `for` that each `EndWalk` ends.
pub fn ended_walks(function: &Function) -> HashMap<Place, Place> {
    let mut found = HashMap::new();
    for (id, mut walks) in open_walks(function).into_iter().enumerate() {
        for (i, instr) in function.blocks[id].instrs.iter().enumerate() {
            match instr.kind {
                InstrKind::Walk { .. } => walks.push((id, i)),
                InstrKind::EndWalk => {
                    found.extend(walks.pop().map(|walk| ((id, i), walk)));
                }
                _ => {}
            }
        }
    }
    found
}

/// Where the code can go from here inside the function.
pub fn after(end: &End) -> Vec<BlockId> {
    match end {
        End::Jump(next) | End::JumpOut(next) => vec![*next],
        End::Branch { yes, no, .. } => vec![*yes, *no],
        _ => Vec::new(),
    }
}
