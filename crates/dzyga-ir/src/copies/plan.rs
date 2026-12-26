//! What stands behind each call with a block and each call of the library: which function has the
//! code, what it gets and which types stand there instead of `T`.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use dzyga_syntax::{Error, Span};

use super::splice::alive;
use super::{Caller, Copies, is_from_mixin, learn};
use crate::changes::{inner, open_walks};
use crate::methods::{SORT_LIKE, build_methods, library_method, typed_methods};
use crate::types::type_name;
use crate::{
    BlockId, BlockSource, ClassId, End, FuncId, Function, InstrKind, ItemPart, Known, Program, Ty,
    Types, Use, VarId, Written, arrange,
};

/// A call whose code goes right to its place.
pub struct Plan {
    pub func: FuncId,
    pub known: Rc<Known>,
    pub shape: Option<Shape>,
    pub args: Vec<Argument>,
    pub block: Option<BlockSource>,
    /// Whether `dzyga run` counts this call. What it does in Rust takes no place among the calls.
    pub count: Count,
    /// What `dzyga run` checks before the call: the name of the method for the message, the
    /// collection and the number.
    pub check: Option<(Rc<str>, VarId, Option<VarId>)>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Count {
    /// An ordinary call.
    One,
    /// It happens in Rust: calls inside do not count.
    Nothing,
    /// The same, but each comparison inside waits in one more call.
    Compares,
}

/// Where the value of a parameter is from.
#[derive(Clone, Copy)]
pub enum Argument {
    Given(VarId),
    /// This function computes it from the values before it.
    Default(FuncId),
    /// `0` or `0.0`.
    Zero(Ty),
}

/// Types for `each`, `map` and `select`: they are written right in the IR and have none.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Shape {
    /// The type before the dot and of its elements.
    pub items: Ty,
    pub item: Ty,
    /// What the block gives.
    pub gives: Ty,
}

/// The code of a function with real types, ready to be put into another one.
pub struct Loaded {
    pub from: FuncId,
    pub function: Function,
    /// Calls to replace, by their places. `None` if there is an error about the call already.
    pub plans: HashMap<(BlockId, usize), Option<Plan>>,
    /// Parameters that get another value somewhere in the function.
    pub assigned: Vec<VarId>,
    /// How many `for`s are not over at the start of each block.
    pub walks: Vec<usize>,
}

/// The program that `copies` work with: the library has types there. The second part is where the
/// functions from `std/build.dzg` are.
pub fn with_library(program: &Program) -> (Program, Range<FuncId>) {
    let mut program = program.clone();
    let typed = typed_methods(&program.types);
    program
        .functions
        .splice(Program::FIRST_METHOD..Program::FIRST_OWN, typed);
    let first = program.functions.len();
    let build = build_methods(&program.types, first);
    program.functions.extend(build);
    let all = first..program.functions.len();
    (program, all)
}

/// How many `for`s are not over after the instruction.
pub fn walks_after(before: usize, instr: &crate::Instr) -> usize {
    match instr.kind {
        InstrKind::Walk { .. } => before + 1,
        InstrKind::EndWalk => before.saturating_sub(1),
        _ => before,
    }
}

impl Copies<'_> {
    /// The code of a function that will be put into another one.
    pub fn load(
        &mut self,
        from: FuncId,
        known: &Rc<Known>,
        shape: Option<Shape>,
        host: FuncId,
        site: Option<Span>,
    ) -> Rc<Loaded> {
        let args = |part: &Option<(crate::Params, Rc<[Ty]>)>| {
            let args = part.as_ref().map(|(_, args)| args.clone());
            args.unwrap_or_default()
        };
        let key = ((from, args(&known.class), args(&known.forall)), shape);
        if let Some(loaded) = self.loaded.get(&key) {
            return loaded.clone();
        }
        let loaded = Rc::new(self.see(from, known, shape, host, site));
        self.loaded.insert(key, loaded.clone());
        loaded
    }

    /// Puts types into a function and looks at everything it calls. `host` is the function that will
    /// have this code, and `site` is the call of the library.
    pub fn see(
        &mut self,
        from: FuncId,
        known: &Rc<Known>,
        shape: Option<Shape>,
        host: FuncId,
        site: Option<Span>,
    ) -> Loaded {
        let program = self.program;
        let mut function = program.functions[from].clone();
        self.put_types(&mut function, known);
        if let Some(shape) = shape {
            put_shape(&program.types, &mut function, shape);
        }
        let alive = alive(&function);
        let mut blocks = std::mem::take(&mut function.blocks);
        let mut plans = HashMap::new();
        for (block, code) in blocks.iter_mut().enumerate() {
            for (i, instr) in code.instrs.iter_mut().enumerate() {
                let kind = match &mut instr.kind {
                    InstrKind::Place(read) => &mut **read,
                    kind => kind,
                };
                let caller = Caller {
                    id: host,
                    from: &program.functions[from],
                    function: &function,
                    known,
                    target: instr.target,
                    span: site.unwrap_or(instr.span),
                };
                // Types there can be unknown, and nobody needs this code.
                if i >= alive[block] && kind.block().is_some() {
                    plans.insert((block, i), None);
                    continue;
                }
                match self.plan(&caller, kind) {
                    Planned::Replace(plan) => {
                        plans.insert((block, i), Some(*plan));
                    }
                    Planned::Told => {
                        plans.insert((block, i), None);
                    }
                    Planned::Quiet(what) => {
                        self.quiet.push(Error {
                            span: caller.span,
                            message: format!("not supported yet: {what}"),
                        });
                        plans.insert((block, i), None);
                    }
                    Planned::Ordinary => self.look_at(&caller, kind),
                }
            }
        }
        function.blocks = blocks;
        let assigned = self.assigned(from);
        let walks = open_walks(&function).iter().map(Vec::len).collect();
        Loaded {
            from,
            function,
            plans,
            assigned,
            walks,
        }
    }

    /// Parameters that the function or a block inside it changes.
    fn assigned(&self, from: FuncId) -> Vec<VarId> {
        let functions = &self.program.functions;
        let mut found = Vec::new();
        let mut queue = vec![(from, 0)];
        while let Some((id, level)) = queue.pop() {
            for instr in functions[id].blocks.iter().flat_map(|block| &block.instrs) {
                let var = match &instr.kind {
                    InstrKind::SetOuter(outer, _) if outer.level == level => outer.var,
                    _ if level == 0 => instr.target,
                    _ => usize::MAX,
                };
                if var < functions[from].params {
                    found.push(var);
                }
                if let Some(BlockSource::Code(inside)) = instr.kind.block() {
                    queue.push((*inside, level + 1));
                }
            }
        }
        found
    }

    fn plan(&mut self, caller: &Caller, kind: &InstrKind) -> Planned {
        match kind {
            InstrKind::Call { func, args, block } => {
                let Some(source) = block else {
                    return Planned::Ordinary;
                };
                if let BlockSource::Value { .. } = source {
                    return Planned::Ordinary;
                }
                if *func == Program::LOOP {
                    let shape = Shape {
                        items: Ty::Nil,
                        item: Ty::Nil,
                        gives: Ty::Nil,
                    };
                    return Planned::shaped(*func, shape, Vec::new(), block);
                }
                let called = &self.program.functions[*func];
                // `check` tells about these.
                if Program::is_builtin(*func)
                    || called.is_dynamic
                    || is_from_mixin(self.program, called)
                {
                    return Planned::Ordinary;
                }
                let Some(known) = self.known_in_call(caller, *func, args) else {
                    return Planned::quiet("a call with a block");
                };
                let args = args.iter().map(|arg| Argument::Given(*arg)).collect();
                self.planned(caller, *func, known, args, block)
            }
            InstrKind::Method {
                receiver,
                name,
                args,
                written,
                block,
                ..
            } => match caller.function.vars[*receiver].ty {
                _ if matches!(block, Some(BlockSource::Value { .. })) => Planned::Ordinary,
                Ty::Array(_) | Ty::Range => {
                    self.library(caller, *receiver, name, args, block.as_ref())
                }
                Ty::Struct(_) | Ty::Class(_) if block.is_some() => {
                    self.method_with_block(caller, *receiver, name, args, written, block)
                }
                // Who made the value has told about it.
                Ty::Never => Planned::Told,
                _ => Planned::Ordinary,
            },
            InstrKind::Member { object, name, .. }
                if matches!(caller.function.vars[*object].ty, Ty::Array(_) | Ty::Range) =>
            {
                self.library(caller, *object, name, &[], None)
            }
            InstrKind::Sum(items) => self.library(caller, *items, "sum", &[], None),
            _ => Planned::Ordinary,
        }
    }

    fn planned(
        &mut self,
        caller: &Caller,
        func: FuncId,
        known: Known,
        args: Vec<Argument>,
        block: &Option<BlockSource>,
    ) -> Planned {
        let parts = known.class.iter().chain(&known.forall);
        let parts = parts.flat_map(|(params, args)| params.iter().zip(&**args));
        let parts: Vec<_> = parts.map(|(param, ty)| (*param, *ty)).collect();
        if parts.iter().any(|(_, ty)| *ty == Ty::Unknown) {
            return Planned::quiet("a call with a block");
        }
        if let Some(what) = self.wrong_type(parts.into_iter()) {
            self.error(caller.span, &what);
            return Planned::Told;
        }
        Planned::Replace(Box::new(Plan {
            func,
            known: Rc::new(known),
            shape: None,
            args,
            block: block.clone(),
            count: Count::One,
            check: None,
        }))
    }

    /// `x.name(...) { ... }` where `x` is a struct.
    fn method_with_block(
        &mut self,
        caller: &Caller,
        receiver: VarId,
        name: &str,
        args: &[VarId],
        written: &Written,
        block: &Option<BlockSource>,
    ) -> Planned {
        let program = self.program;
        let ty = caller.function.vars[receiver].ty;
        let (Ty::Struct(id) | Ty::Class(id)) = ty else {
            unreachable!("only structs and objects get here");
        };
        let class = &program.classes[id];
        if matches!(ty, Ty::Class(_)) && !self.is_one_method(id, name) {
            return Planned::Ordinary;
        }
        let from = caller.function.class;
        let found = crate::Class::find(&program.classes, id, class.runs(name), from);
        let Ok(Use::Method(found)) = found else {
            return Planned::Ordinary;
        };
        let method = &class.methods[found];
        let called = &program.functions[method.func];
        if called.is_dynamic || is_from_mixin(program, called) {
            return Planned::Ordinary;
        }
        let Some(mut known) = self.known_in_method(id, method.func) else {
            return Planned::quiet("a call with a block");
        };
        if !method.forall.is_empty() {
            let mut given = caller.from.given.iter();
            let given = given.find(|(target, _)| *target == caller.target);
            let Some((_, types)) = given.and_then(|(_, given)| given.forall.as_ref()) else {
                return Planned::quiet("a call with a block");
            };
            let types = types.iter();
            let types = types.map(|ty| caller.known.replace(self.types(), *ty));
            known.forall = Some((method.forall.clone(), types.collect()));
        }
        // If the arguments are wrong, there is an error about it already.
        let Ok(places) = arrange(&method.params, "", args.len(), written) else {
            return Planned::Told;
        };
        let mut given = vec![Argument::Given(receiver)];
        for (param, place) in method.params.iter().zip(places) {
            given.push(match (place, param.default) {
                (Some(place), _) => Argument::Given(args[place]),
                (None, Some(default)) => {
                    Argument::Default(self.reach(caller.at(), default, known.clone()))
                }
                (None, None) => return Planned::Told,
            });
        }
        self.planned(caller, method.func, known, given, block)
    }

    /// Whether every object of this class has the same method, and nothing is checked around it: only
    /// then its code can stand in another function.
    fn is_one_method(&self, id: ClassId, name: &str) -> bool {
        let classes = &self.program.classes;
        let func = |class: &crate::Class| class.method(name).map(|method| method.func);
        let own = func(&classes[id]);
        let base = self.program.types.base(id);
        classes.iter().enumerate().all(|(heir, class)| {
            !crate::ir::inherits(classes, heir, base)
                || func(class) == own && class.invariants.is_empty()
        })
    }

    /// A method of an array or of a range that is written in Dzyga.
    fn library(
        &mut self,
        caller: &Caller,
        receiver: VarId,
        name: &str,
        args: &[VarId],
        block: Option<&BlockSource>,
    ) -> Planned {
        let types = &self.program.types;
        let items = caller.function.vars[receiver].ty;
        let (item, is_range) = match items {
            Ty::Array(id) => (types.item(id), false),
            _ => (Ty::Int, true),
        };
        let builtin = match name {
            "each" => Some(Program::EACH),
            "map" => Some(Program::MAP),
            "select" => Some(Program::SELECT),
            _ => None,
        };
        // `size`, `empty?` and what we cannot do yet.
        let ready = library_method(name, args.len());
        let is_part = name == SORT_LIKE;
        if builtin.is_none() && ready.is_none() && !is_part
            || is_range && matches!(name, "sum" | "include?")
            || ready.as_ref().is_some_and(|ready| ready.args != args.len())
        {
            return Planned::Ordinary;
        }
        if matches!(name, "partition" | "group_by" | "parallel_map") {
            self.error(caller.span, &format!("method `{name}`"));
            return Planned::Told;
        }
        if !types.is_argument(item) {
            return Planned::quiet("elements of this type");
        }
        let target = types.without_nil(caller.function.vars[caller.target].ty);
        let gives = block.map(|block| self.gives(caller, block));
        let made = match (target, gives) {
            (Ty::Array(id), _) if matches!(name, "map" | "flat_map") => Some(types.item(id)),
            (_, Some(gives)) if name == "map" => Some(gives),
            _ => None,
        };
        if let Some(made) = made.filter(|made| *made != Ty::Never && !types.is_argument(*made)) {
            if made == Ty::Unknown {
                return Planned::quiet("elements of this type");
            }
            let program = self.program;
            let ty = type_name(&program.classes, &program.enums, types, made);
            self.error(caller.span, &format!("elements of type `{ty}` in an array"));
            return Planned::Told;
        }
        let given = [receiver].into_iter().chain(args.iter().copied());
        let mut given: Vec<Argument> = given.map(Argument::Given).collect();
        let block = block.cloned();
        if let Some(func) = builtin {
            let gives = match (name, made, gives) {
                ("each", ..) => Ty::Nil,
                (_, Some(made), _) => made,
                (.., gives) => gives.unwrap_or_default(),
            };
            let shape = Shape { items, item, gives };
            return Planned::shaped(func, shape, given, &block);
        }

        // What `dzyga run` does in Rust, without a call.
        let is_native = match name {
            "include?" | "sum" => true,
            "first" | "first!" => !is_range && args.is_empty(),
            "to_a" => is_range,
            _ => false,
        };
        let has_order = matches!(item, Ty::Struct(_));
        let own = match name {
            "sort" if is_range => None,
            "sort" if has_order => Some("sort_own"),
            "max" if is_range => Some("range_max"),
            "min" if is_range => Some("range_min"),
            "first!" if is_range => Some("range_first!"),
            "max!" if is_range => Some("range_max!"),
            "min!" if is_range => Some("range_min!"),
            "sum" => {
                given.push(Argument::Zero(item));
                Some(name)
            }
            "flat_map" | "sort" | "sort_by" | SORT_LIKE | "max" | "min" | "max_by" | "min_by"
            | "first!" | "max!" | "min!" => Some(name),
            _ => None,
        };
        let ready_name = if name == "sort" { "to_a" } else { name };
        let func = match own {
            Some(name) => self.own_library(name),
            None => library_method(ready_name, args.len()).map(|ready| ready.func),
        };
        let func = func.expect("`std/build.dzg` has all of them");

        let called = &self.program.functions[func];
        let mut found = HashMap::new();
        learn(types, called.vars[0].ty, types.array(item), &mut found);
        for (arg, var) in args.iter().zip(&called.vars[1..]) {
            learn(types, var.ty, caller.function.vars[*arg].ty, &mut found);
        }
        if let (Some(Ty::Function(id)), Some(gives)) = (called.block, gives) {
            learn(types, types.function_type(id).result, gives, &mut found);
        }
        // A block that never gives anything: `break` stands there.
        let forall = called.forall.iter();
        let forall = forall.map(|param| found.get(param).copied().unwrap_or(Ty::Int));
        let known = Known {
            forall: Some((called.forall.clone(), forall.collect())),
            ..Known::default()
        };
        let planned = self.planned(caller, func, known, given, &block);
        let Planned::Replace(mut plan) = planned else {
            return planned;
        };
        if matches!(name, "max" | "min" | "max!" | "min!" | SORT_LIKE) {
            plan.count = Count::Compares;
        } else if is_native || name == "sort" {
            plan.count = Count::Nothing;
        }
        if is_range || matches!(name, "each_slice") || name == "first" && !args.is_empty() {
            plan.check = Some((name.into(), receiver, args.first().copied()));
        }
        // The starting value of `reduce` is not a number to check.
        if name == "reduce" {
            plan.check = is_range.then(|| (name.into(), receiver, None));
        }
        Planned::Replace(plan)
    }

    /// Whether the text of the function is in the library.
    pub fn is_library(&self, func: FuncId) -> bool {
        func != Program::MAIN && func < Program::FIRST_OWN || self.library.contains(&func)
    }

    /// The function from `std/build.dzg`.
    fn own_library(&self, name: &str) -> Option<FuncId> {
        let functions = &self.program.functions;
        let mut all = self.library.clone();
        all.find(|id| functions[*id].outer.is_none() && functions[*id].name == name)
    }

    /// The type of what the block gives.
    fn gives(&self, caller: &Caller, block: &BlockSource) -> Ty {
        let types = self.types();
        match block {
            BlockSource::Code(func) => {
                let function = &self.program.functions[*func];
                let ends = function.blocks.iter().filter_map(|block| match block.end {
                    End::Return(value) => {
                        Some(caller.known.replace(types, function.vars[value].ty))
                    }
                    _ => None,
                });
                let mut common = Ty::Never;
                let mut has_nil = false;
                for ty in ends {
                    match ty {
                        Ty::Nil => has_nil = true,
                        Ty::Never => {}
                        Ty::Optional(_) => {
                            has_nil = true;
                            common = types.without_nil(ty);
                        }
                        ty => common = ty,
                    }
                }
                if has_nil {
                    types.optional(common)
                } else {
                    common
                }
            }
            BlockSource::Own { level, discard } => {
                if *discard {
                    return Ty::Nil;
                }
                let mut function = caller.from;
                for _ in 0..*level {
                    let outer = function.outer.expect("the block is inside this code");
                    function = &self.program.functions[outer];
                }
                match function.block.map(|ty| caller.known.replace(types, ty)) {
                    Some(Ty::Function(id)) => types.function_type(id).result,
                    _ => Ty::Unknown,
                }
            }
            BlockSource::Value { .. } => Ty::Unknown,
        }
    }
}

enum Planned {
    Replace(Box<Plan>),
    /// There is an error about it already, or the program never gets here.
    Told,
    /// Usually somebody has told about it.
    Quiet(&'static str),
    /// Nothing special.
    Ordinary,
}

impl Planned {
    fn quiet(what: &'static str) -> Self {
        Self::Quiet(what)
    }

    fn shaped(
        func: FuncId,
        shape: Shape,
        args: Vec<Argument>,
        block: &Option<BlockSource>,
    ) -> Self {
        Self::Replace(Box::new(Plan {
            func,
            known: Rc::default(),
            shape: Some(shape),
            args,
            block: block.clone(),
            count: Count::One,
            check: None,
        }))
    }
}

/// Types of the variables of `loop`, `each`, `map` and `select`.
fn put_shape(types: &Types, function: &mut Function, shape: Shape) {
    if let Some(items) = function.vars.first_mut().filter(|_| function.params > 0) {
        items.ty = shape.items;
    }
    let mut made = None;
    // A variable gets its value before anybody reads it in this order too.
    for instr in function.blocks.iter().flat_map(|block| &block.instrs) {
        let ty = match inner(&instr.kind) {
            InstrKind::Walk { .. } | InstrKind::Int(_) => Ty::Int,
            InstrKind::Item {
                part: ItemPart::Key,
                ..
            } => shape.item,
            InstrKind::Array(_) => {
                // `map` makes what the block gives, `select` keeps the elements.
                let is_map = function.name == "map";
                let ty = types.array(if is_map { shape.gives } else { shape.item });
                made = Some(ty);
                ty
            }
            InstrKind::CallBlock { .. } => shape.gives,
            InstrKind::Copy(from) => function.vars[*from].ty,
            InstrKind::Binary { op, .. } => match op {
                crate::BinaryOp::Less => Ty::Bool,
                crate::BinaryOp::Push => made.unwrap_or_default(),
                _ => Ty::Int,
            },
            _ => Ty::Nil,
        };
        function.vars[instr.target].ty = ty;
    }
}
