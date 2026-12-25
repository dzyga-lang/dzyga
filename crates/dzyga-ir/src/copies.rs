//! Own code for each set of types, only for `dzyga build`. A function with `forall` or a method of
//! `struct Pair(A, B)` is copied for every set of types the program calls it with, and in a copy
//! there is no `T` any more. After that it is an ordinary program.
//!
//! What cannot be copied yet stays as it was: `check` in `dzyga-native` tells about it.

mod plan;
mod splice;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, hash_map::Entry};
use std::ops::Range;
use std::rc::Rc;

use dzyga_syntax::{Error, Span};

use self::plan::{Loaded, Shape};
use crate::changes::{method, shown, visit};
use crate::structs::Use;
use crate::types::{Unsupported, own_operator, type_name};
use crate::{
    BinaryOp, Class, ClassId, ClassKind, FuncId, Function, InstrKind, Known, ParamId, Params,
    Program, Ty, Types, VarId, Written, arrange,
};

/// A program where the code that can run knows all its types.
pub struct Copied {
    pub program: Program,
    /// Together with the ones inside the copies.
    pub unsupported: Vec<Unsupported>,
    /// Copies that cannot be made.
    pub errors: Vec<Error>,
    /// The same, but usually there is another error about it.
    pub quiet: Vec<Error>,
    /// Copies have numbers from this one.
    pub first_copy: FuncId,
}

/// How many copies of one function can call each other in a row, each with new types. Code without
/// growing types needs one or two.
const MAX_CHAIN: usize = 64;

/// Makes the copies for everything that the commands of the file can reach.
pub fn copy_generic(program: &Program, unsupported: &[Unsupported]) -> Copied {
    let (program, library) = plan::with_library(program);
    let mut copies = Copies {
        program: &program,
        library,
        loaded: HashMap::new(),
        texts: Vec::new(),
        quiet: Vec::new(),
        functions: program.functions.clone(),
        known: HashMap::new(),
        made: Vec::new(),
        seen: HashSet::from([Program::MAIN]),
        queue: vec![Program::MAIN],
        growing: HashSet::new(),
        classes: BTreeMap::new(),
        named: HashMap::new(),
        errors: Vec::new(),
    };
    while let Some(id) = copies.queue.pop() {
        copies.look(id);
    }
    copies.finish(unsupported)
}

/// A function and what stands for its parameters of types: first those of the class.
type Key = (FuncId, Rc<[Ty]>, Rc<[Ty]>);

/// One copy.
struct Copy {
    from: FuncId,
    known: Rc<Known>,
    /// The copy whose code made this one. An ordinary function is looked at once, so types cannot
    /// grow through it.
    caller: Option<FuncId>,
}

/// A method in a class or in its copy.
type Place = (ClassId, usize);

struct Copies<'a> {
    program: &'a Program,
    /// Functions from `std/build.dzg`.
    library: Range<FuncId>,
    /// Code that stands in other functions, by its types.
    loaded: HashMap<(Key, Option<Shape>), Rc<Loaded>>,
    /// Whose code is in each function where calls with blocks have been replaced.
    texts: Vec<(FuncId, HashSet<FuncId>)>,
    quiet: Vec<Error>,
    functions: Vec<Function>,
    known: HashMap<Key, FuncId>,
    /// They go after the functions of the program.
    made: Vec<Copy>,
    seen: HashSet<FuncId>,
    queue: Vec<FuncId>,
    /// Functions whose copies would never end.
    growing: HashSet<FuncId>,
    /// Classes where a method is another function now.
    classes: BTreeMap<ClassId, Class>,
    /// Copies of methods with their own `forall` stand in the class under new names.
    named: HashMap<(ClassId, FuncId), usize>,
    errors: Vec<Error>,
}

impl<'a> Copies<'a> {
    fn types(&self) -> &'a Types {
        &self.program.types
    }

    fn copy(&self, id: FuncId) -> Option<&Copy> {
        self.made.get(id.checked_sub(self.program.functions.len())?)
    }

    /// The function whose copy this is.
    fn origin(&self, id: FuncId) -> Option<&'a Function> {
        self.copy(id).map(|copy| &self.program.functions[copy.from])
    }

    /// Goes over the calls in a function that the program can reach.
    fn look(&mut self, id: FuncId) {
        let copy = self.copy(id);
        let from = copy.map_or(id, |copy| copy.from);
        let known = copy.map(|copy| copy.known.clone()).unwrap_or_default();
        let loaded = self.see(from, &known, None, id, None);
        let mut function = if loaded.plans.is_empty() {
            loaded.function
        } else {
            splice::splice(self, id, known, loaded)
        };
        // The copy knows it all.
        function.made.clear();
        function.given.clear();
        if self.copy(id).is_some() {
            function.forall = Rc::default();
        }
        self.functions[id] = function;
    }

    /// Real types instead of `T` in variables and in the instructions that say which struct it is.
    fn put_types(&self, function: &mut Function, known: &Known) {
        let types = self.types();
        for var in &mut function.vars {
            var.ty = known.replace(types, var.ty);
        }
        function.result = known.replace(types, function.result);
        function.block = function.block.map(|ty| known.replace(types, ty));
        let made = function.made.iter();
        let made: HashMap<VarId, Ty> = made
            .map(|(target, ty)| (*target, known.replace(types, *ty)))
            .collect();
        let vars = &function.vars;
        for instr in function
            .blocks
            .iter_mut()
            .flat_map(|block| &mut block.instrs)
        {
            let kind = match &mut instr.kind {
                InstrKind::Place(read) => &mut **read,
                kind => kind,
            };
            if let InstrKind::Variant { of, .. } = kind {
                if let Some(Ty::Enum(id)) = made.get(&instr.target) {
                    *of = *id;
                }
                continue;
            }
            let (class, ty) = match kind {
                InstrKind::New(class) => (class, made.get(&instr.target).copied()),
                InstrKind::Field { object, class, .. }
                | InstrKind::SetField { object, class, .. }
                | InstrKind::ParentPlace { object, class, .. } => (class, Some(vars[*object].ty)),
                _ => continue,
            };
            if let Some(Ty::Struct(id)) = ty
                && types.base(id) == *class
            {
                *class = id;
            }
        }
    }

    fn look_at(&mut self, caller: &Caller, kind: &mut InstrKind) {
        if let Some(value) = shown(self.program, caller.function, kind) {
            let ty = match caller.function.vars[value].ty {
                Ty::Array(id) => self.types().item(id),
                ty => ty,
            };
            for class in self.structs_inside([ty], Some("to_s")) {
                self.operator(caller, class, |class| class.method("to_s"));
            }
            return;
        }
        match kind {
            InstrKind::New(id) => {
                let (class, args) = (
                    &self.program.classes[*id],
                    self.types().args(Ty::Struct(*id)),
                );
                let args = args.unwrap_or_default();
                let parts = class.params.iter().copied().zip(args.iter().copied());
                if class.is_struct()
                    && let Some(what) = self.wrong_type(parts)
                {
                    self.error(caller.span, &what);
                }
            }
            InstrKind::Variant { of, .. } => {
                let args = self.types().args(Ty::Enum(*of)).unwrap_or_default();
                let params = &self.program.enums[*of].params;
                let parts = params.iter().copied().zip(args.iter().copied());
                if let Some(what) = self.wrong_type(parts) {
                    self.error(caller.span, &what);
                }
            }
            // `check` tells about blocks that are still here.
            InstrKind::Call {
                func, args, block, ..
            } if block.is_none() && !Program::is_builtin(*func) => {
                if let Some(known) = self.known_in_call(caller, *func, args) {
                    *func = self.reach(caller, *func, known);
                }
            }
            InstrKind::Call { func, .. } if !Program::is_builtin(*func) => {
                self.reach(caller, *func, Known::default());
            }
            InstrKind::Method { block: Some(_), .. } => {}
            InstrKind::Method { .. } | InstrKind::Member { .. } => {
                self.look_at_method(caller, kind)
            }
            InstrKind::Binary {
                op: BinaryOp::Eq | BinaryOp::NotEq,
                left,
                ..
            } => {
                let ty = caller.function.vars[*left].ty;
                for class in self.structs_inside([ty], Some("==")) {
                    self.operator(caller, class, |class| class.method("=="));
                }
            }
            InstrKind::Binary { op, left, .. } => {
                let op = *op;
                self.operator_of(caller, *left, |class| own_operator(class, op));
            }
            InstrKind::Index { target, .. } => {
                self.operator_of(caller, *target, |class| class.method("[]"));
            }
            InstrKind::SetIndex { target, .. } => {
                self.operator_of(caller, *target, |class| class.method("[]="));
            }
            _ => {}
        }
    }

    /// What a direct call gives instead of the parameters of types. `None` if it is not clear.
    fn known_in_call(&self, caller: &Caller, func: FuncId, args: &[VarId]) -> Option<Known> {
        let program = self.program;
        let types = self.types();
        let called = &program.functions[func];
        let ty = |id: &VarId| caller.function.vars[*id].ty;
        let given = caller.from.given.iter();
        let given = given.clone().find(|(target, _)| *target == caller.target);
        let mut known = Known::default();
        if let Some(class) = text_class(program, called) {
            let of_class = |id: ClassId| {
                let id = program.classes.as_ancestor(id, class)?;
                types.args(Ty::of_class(program.classes[id].kind, id))
            };
            let of = given.and_then(|(_, given)| given.of);
            let has_self = called
                .vars
                .first()
                .is_some_and(|var| var.name.as_deref() == Some("self"));
            let args = if let Some(of) = of {
                let ty = Ty::of_class(program.classes[of].kind, of);
                of_class(caller.known.replace(types, ty).class()?)
            } else if has_self {
                of_class(ty(args.first()?).class()?)
            } else {
                // One method of the class itself calls another one.
                let own = caller.from.wraps.or(caller.from.class)?;
                let own = Ty::of_class(program.classes[own].kind, own);
                of_class(caller.known.replace(types, own).class()?)
            };
            known.class = Some((program.classes[class].params.clone(), args?));
        }
        if !called.forall.is_empty() {
            let same = |known: &&(Params, Rc<[Ty]>)| known.0 == called.forall;
            let direct = given.and_then(|(_, given)| given.forall.as_ref());
            let direct = direct.or_else(|| {
                // The default value of a parameter: the call itself says what the types are.
                let instrs = caller.from.blocks.iter().flat_map(|block| &block.instrs);
                let mut near = instrs.filter(|instr| instr.span == caller.span);
                near.find_map(|instr| {
                    let mut given = caller.from.given.iter();
                    let (_, given) = given.find(|(target, _)| *target == instr.target)?;
                    given.forall.as_ref().filter(same)
                })
            });
            known.forall = if let Some((_, args)) = direct {
                let args = args.iter().map(|ty| caller.known.replace(types, *ty));
                Some((called.forall.clone(), args.collect()))
            } else if let Some(own) = caller.known.forall.as_ref().filter(same) {
                Some(own.clone())
            } else {
                let mut found = HashMap::new();
                for (arg, var) in args.iter().zip(&called.vars) {
                    learn(types, var.ty, ty(arg), &mut found);
                }
                learn(types, called.result, ty(&caller.target), &mut found);
                let args = called.forall.iter().map(|param| found.get(param).copied());
                Some((called.forall.clone(), args.collect::<Option<_>>()?))
            };
        }
        Some(known)
    }

    /// `x.name(...)` or `x.name` where `x` is a struct.
    fn look_at_method(&mut self, caller: &Caller, kind: &mut InstrKind) {
        let program = self.program;
        let Some((id, class, Use::Method(found))) = method(program, caller.function, kind) else {
            return;
        };
        let method = &class.methods[found];
        // Its code does not matter: it is not supported yet.
        if &*method.name == "hash" {
            return;
        }
        let Some(mut known) = self.known_in_method(id, method.func) else {
            return;
        };
        let none = Written::default();
        let (count, written) = match &*kind {
            InstrKind::Method { args, written, .. } => (args.len(), written),
            _ => (0, &none),
        };
        // If the arguments are wrong, there is an error about it already.
        let given = arrange(&method.params, "", count, written).unwrap_or_default();
        let missing = given.iter().enumerate();
        let missing: Vec<usize> = missing
            .filter(|(_, arg)| arg.is_none())
            .map(|(param, _)| param)
            .collect();
        let mut place = (id, found);
        if !method.forall.is_empty() {
            let mut given = caller.from.given.iter();
            let given = given.find(|(target, _)| *target == caller.target);
            let Some((_, args)) = given.and_then(|(_, given)| given.forall.as_ref()) else {
                return;
            };
            let args = args.iter();
            let args = args.map(|ty| caller.known.replace(self.types(), *ty));
            known.forall = Some((method.forall.clone(), args.collect()));
        }
        let func = self.reach(caller, method.func, known.clone());
        if func == method.func && known.forall.is_some() {
            return;
        }
        if known.forall.is_some() {
            place = self.named_method(place, func, &known);
            let new: Rc<str> = self.classes[&id].methods[place.1].name.clone();
            if let InstrKind::Method { name, .. } | InstrKind::Member { name, .. } = kind {
                *name = new;
            }
        }
        self.set_method(place, func);
        for param in missing {
            let Some(default) = method.params[param].default else {
                continue;
            };
            let copy = self.reach(caller, default, known.clone());
            if copy != default {
                let methods = &mut self.class(id).methods;
                methods[place.1].params[param].default = Some(copy);
            }
        }
    }

    /// The method for one set of types in `forall`. No program can write its name.
    fn named_method(&mut self, (id, method): Place, func: FuncId, known: &Known) -> Place {
        if let Some(place) = self.named.get(&(id, func)) {
            return (id, *place);
        }
        let types = self.types();
        let class = self.class(id);
        let mut new = class.methods[method].clone();
        new.name = format!("{} {func}", new.name).into();
        new.forall = Rc::default();
        new.result = known.replace(types, new.result);
        for param in &mut new.params {
            param.ty = known.replace(types, param.ty);
            param.wanted = types.wanted(param.ty);
        }
        class.methods.push(new);
        let place = class.methods.len() - 1;
        self.named.insert((id, func), place);
        (id, place)
    }

    fn operator_of(
        &mut self,
        caller: &Caller,
        object: VarId,
        find: impl FnOnce(&'a Class) -> Option<&'a crate::Method>,
    ) {
        if let Ty::Struct(id) = caller.function.vars[object].ty {
            self.operator(caller, id, find);
        }
    }

    fn operator(
        &mut self,
        caller: &Caller,
        id: ClassId,
        find: impl FnOnce(&'a Class) -> Option<&'a crate::Method>,
    ) {
        let class = &self.program.classes[id];
        let Some(method) = find(class).filter(|method| method.forall.is_empty()) else {
            return;
        };
        let mut all = class.methods.iter();
        let place = all.position(|one| std::ptr::eq(one, method));
        if let (Some(place), Some(known)) = (place, self.known_in_method(id, method.func)) {
            let func = self.reach(caller, method.func, known);
            self.set_method((id, place), func);
        }
    }

    /// What the struct gives to its method. `None` if the method is not from the struct itself.
    fn known_in_method(&self, id: ClassId, func: FuncId) -> Option<Known> {
        let program = self.program;
        let Some(class) = text_class(program, &program.functions[func]) else {
            return Some(Known::default());
        };
        let args = self.types().args(Ty::Struct(id))?;
        let params = program.classes[class].params.clone();
        // `new` has told about a struct with a wrong type.
        let is_fine = class == self.types().base(id) && self.types().is_plain(Ty::Struct(id));
        is_fine.then(|| Known {
            class: Some((params, args)),
            ..Known::default()
        })
    }

    fn class(&mut self, id: ClassId) -> &mut Class {
        let program = self.program;
        let class = self.classes.entry(id);
        class.or_insert_with(|| program.classes[id].clone())
    }

    fn set_method(&mut self, (id, method): Place, func: FuncId) {
        let known = self.classes.get(&id).unwrap_or(&self.program.classes[id]);
        if known.methods[method].func != func {
            self.class(id).methods[method].func = func;
        }
    }

    /// The function with these types that the program can reach. If there is no such copy, it is the
    /// function itself.
    fn reach(&mut self, caller: &Caller, func: FuncId, known: Known) -> FuncId {
        let args = |part: &Option<(Params, Rc<[Ty]>)>| {
            let args = part.as_ref().map(|(_, args)| args.clone());
            args.unwrap_or_default()
        };
        let key = (func, args(&known.class), args(&known.forall));
        let called = &self.program.functions[func];
        // `check` tells about these two.
        if called.is_dynamic || is_from_mixin(self.program, called) {
            return func;
        }
        if key.1.is_empty() && key.2.is_empty() {
            let is_generic =
                !called.forall.is_empty() || text_class(self.program, called).is_some();
            if !is_generic && self.seen.insert(func) {
                self.queue.push(func);
            }
            return func;
        }
        let next = self.functions.len();
        match self.known.entry(key) {
            Entry::Occupied(copy) => return *copy.get(),
            Entry::Vacant(_) if self.growing.contains(&func) => return func,
            Entry::Vacant(place) => place.insert(next),
        };
        let parts = known.class.iter().chain(&known.forall);
        let parts = parts.flat_map(|(params, args)| params.iter().zip(&**args));
        let parts: Vec<_> = parts.map(|(param, ty)| (*param, *ty)).collect();
        let has = |wrong: Ty| {
            let types = self.types();
            let mut all = parts.iter();
            all.any(|(_, ty)| !types.walk(*ty, &mut |ty| ty != wrong))
        };
        if has(Ty::Unknown) {
            // There is an error about it already.
            self.known.retain(|_, copy| *copy != next);
            return func;
        }
        // `Types` gives up when a type is too big.
        let is_big = self.copy(caller.id).is_some() && has(Ty::Dynamic);
        let error = if is_big || self.is_growing(caller, func) {
            self.growing.insert(func);
            let name = &called.name;
            Some(format!(
                "`{name}` calls itself with a bigger type each time, its code never ends"
            ))
        } else {
            self.wrong_type(parts.into_iter())
        };
        if let Some(what) = error {
            self.known.retain(|_, copy| *copy != next);
            self.error(caller.span, &what);
            return func;
        }
        // Its code comes when its turn comes.
        self.functions.push(called.clone());
        let maker = self.copy(caller.id).map(|_| caller.id);
        self.made.push(Copy {
            from: func,
            known: Rc::new(known),
            caller: maker,
        });
        self.queue.push(next);
        next
    }

    fn error(&mut self, span: Span, what: &str) {
        let message = format!("not supported yet: {what}");
        self.errors.push(Error { span, message });
    }

    /// What is wrong if one of these types cannot stand instead of its parameter.
    fn wrong_type(&self, mut parts: impl Iterator<Item = (ParamId, Ty)>) -> Option<String> {
        let types = self.types();
        let (param, ty) = parts.find(|(_, ty)| !types.is_argument(*ty))?;
        let (classes, enums) = (&self.program.classes, &self.program.enums);
        let ty = type_name(classes, enums, types, ty);
        Some(format!("`{}` is `{ty}` here", types.param_name(param)))
    }

    /// Whether this function has already led to itself with other types too many times.
    fn is_growing(&self, caller: &Caller, func: FuncId) -> bool {
        let mut chain = 0;
        let mut copy = self.copy(caller.id);
        while let Some(Copy { from, caller, .. }) = copy {
            chain += usize::from(*from == func);
            copy = caller.and_then(|id| self.copy(id));
        }
        chain >= MAX_CHAIN
    }

    /// Structs of these types and of everything that lies in them. An array cannot be there.
    /// It does not go into a struct that has its own method `until`.
    fn structs_inside(
        &self,
        types: impl IntoIterator<Item = Ty>,
        until: Option<&str>,
    ) -> BTreeSet<ClassId> {
        let mut found = BTreeSet::new();
        let types: HashSet<Ty> = types.into_iter().collect();
        for ty in types {
            visit(self.program, ty, |ty| {
                let Ty::Struct(id) = ty else {
                    return true;
                };
                found.insert(id);
                until.is_none_or(|name| self.program.classes[id].method(name).is_none())
            });
        }
        found
    }

    fn finish(self, unsupported: &[Unsupported]) -> Copied {
        let first_copy = self.program.functions.len();
        let reached = self.seen.iter().copied();
        let reached = reached.chain(first_copy..self.functions.len());
        let vars = reached.flat_map(|id| {
            let function = &self.functions[id];
            let vars = function.vars.iter().map(|var| var.ty);
            vars.chain([function.result])
        });
        let constants = self.program.constants.iter().map(|constant| constant.ty);
        // LLVM gets a description of every struct, even if nobody uses it.
        let written = self.program.classes.iter();
        let written = written.filter(|class| class.is_struct() && class.params.is_empty());
        let fields = written.flat_map(|class| class.fields.iter().map(|field| field.ty));
        let all = vars.chain(constants).chain(fields).map(|ty| match ty {
            Ty::Array(id) => self.types().item(id),
            ty => ty,
        });
        let used = self.structs_inside(all, None);
        let mut all = unsupported.to_vec();
        for (i, copy) in self.made.iter().enumerate() {
            let own = unsupported.iter().filter(|found| found.func == copy.from);
            all.extend(own.map(|found| Unsupported {
                func: first_copy + i,
                error: found.error.clone(),
            }));
        }
        for (host, texts) in &self.texts {
            let inside = |found: &&Unsupported| found.func != *host && texts.contains(&found.func);
            let inside = unsupported.iter().filter(inside);
            all.extend(inside.map(|found| Unsupported {
                func: *host,
                error: found.error.clone(),
            }));
        }
        let mut classes = self.program.classes.clone();
        classes.put_copies(self.classes, used);
        let program = Program {
            functions: self.functions,
            classes,
            ..self.program.clone()
        };
        Copied {
            program,
            unsupported: all,
            errors: self.errors,
            quiet: self.quiet,
            first_copy,
        }
    }
}

/// The code with a call.
struct Caller<'a> {
    /// The number of the copy.
    id: FuncId,
    /// The function as it is written.
    from: &'a Function,
    /// The same with real types, without its code.
    function: &'a Function,
    known: &'a Known,
    /// The variable of the result.
    target: VarId,
    span: Span,
}

/// The class whose `T` the code uses.
fn text_class(program: &Program, function: &Function) -> Option<ClassId> {
    let class = function.wraps.or(function.class);
    class.filter(|class| !program.classes[*class].params.is_empty())
}

fn is_from_mixin(program: &Program, function: &Function) -> bool {
    let class = function.class;
    class.is_some_and(|class| program.classes[class].kind == ClassKind::Mixin)
}

/// Finds what stands in `got` instead of `T` in `want`.
fn learn(types: &Types, want: Ty, got: Ty, found: &mut HashMap<usize, Ty>) {
    let mut all = |want: &[Ty], got: &[Ty]| {
        for (want, got) in want.iter().zip(got) {
            learn(types, *want, *got, found);
        }
    };
    match (want, got) {
        (_, Ty::Never | Ty::Nil | Ty::Unknown) => {}
        (Ty::Param(id), got) => {
            found.entry(id).or_insert(got);
        }
        (Ty::Optional(id), got) => {
            learn(types, types.item(id), types.without_nil(got), found);
        }
        (Ty::Array(a), Ty::Array(b)) | (Ty::Set(a), Ty::Set(b)) => {
            all(&[types.item(a)], &[types.item(b)]);
        }
        (Ty::Tuple(a), Ty::Tuple(b)) => all(&types.parts(a), &types.parts(b)),
        _ if types.base_type(want) == types.base_type(got) => {
            if let (Some(a), Some(b)) = (types.args(want), types.args(got)) {
                all(&a, &b);
            }
        }
        _ => {}
    }
}
