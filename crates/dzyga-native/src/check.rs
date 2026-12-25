//! Finds functions the program can reach and everything in them that we cannot compile yet.

use std::collections::{BTreeSet, HashMap, HashSet};

use dzyga_ir::changes;
use dzyga_ir::{
    ClassId, ConstId, Copied, End, FuncId, Function, Instr, InstrKind, Program, RegionId,
    RegionKind, Ty, Types, VarId, is_library,
};
use dzyga_syntax::ast::ClassKind;
use dzyga_syntax::{Error, Span};

use crate::arrays;
use crate::problems::problem;
use crate::structs::{self, Size};

/// A struct bigger than this does not fit on the stack.
const MAX_STRUCT: u64 = 16 << 20;
/// The same limit as `dzyga run` has for showing and comparing.
const MAX_DEPTH: usize = 500;

/// Functions to compile, or everything that is in the way.
pub fn check(copied: &Copied, type_errors: &[Error]) -> Result<Vec<FuncId>, Vec<Error>> {
    let (program, unsupported) = (&copied.program, &copied.unsupported);
    let mut found = BTreeSet::from([Program::MAIN]);
    let mut queue = vec![Program::MAIN];
    // Where the code of the program calls each function of the library.
    let mut places: HashMap<FuncId, Span> = HashMap::new();
    // A type error in a function that nobody calls is an error too, as in `dzyga run`.
    let mut errors = type_errors.to_vec();
    errors.extend(copied.errors.iter().cloned());
    let changing = structs::changing(program);
    let mut sizes = HashMap::new();
    let mut rest = Vec::new();
    let mut skipped = Vec::new();
    while let Some(id) = queue.pop() {
        let place = places.get(&id).copied();
        let told = [errors.len(), skipped.len(), rest.len()];
        let own = unsupported.iter().filter(|found| found.func == id);
        errors.extend(own.map(|found| found.error.clone()));
        let function = &program.functions[id];
        errors.extend(first_dynamic(program, function));
        check_function(program, function, &mut errors);
        check_structs(program, function, &mut sizes, &mut errors);
        errors.extend(changes::check(program, id, &changing));
        arrays::check(program, id, type_errors, &mut errors, &mut rest);
        let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
        for instr in instrs {
            for func in structs::calls(program, function, &instr.kind) {
                if func < copied.first_copy && is_generic(program, func) {
                    skipped.push(self::unsupported(instr.span, "types in parentheses here"));
                } else if program.functions[func].is_dynamic {
                    // `first_dynamic` has told about it.
                } else if is_from_mixin(program, func) {
                    // `check_structs` tells about a struct with a mixin. A built-in type gets it
                    // from an `extend`.
                    let first = program.functions[func].vars.first();
                    if !first.is_some_and(|object| matches!(object.ty, Ty::Struct(_))) {
                        errors.push(self::unsupported(instr.span, "a method of a mixin"));
                    }
                } else if found.insert(func) {
                    queue.push(func);
                    if let Some(from) = place
                        .or(Some(instr.span))
                        .filter(|_| in_library(program, func))
                    {
                        places.insert(func, from);
                    }
                }
            }
        }
        // Nobody can see the text of the library, so the place of the call is shown.
        let lists = [&mut errors, &mut skipped, &mut rest];
        for (list, told) in lists.into_iter().zip(told) {
            for error in list[told..]
                .iter_mut()
                .filter(|error| is_library(error.span))
            {
                error.span = place.unwrap_or(error.span);
            }
        }
    }
    // The place where the types are given has told about it, so usually this is not needed.
    if errors.is_empty() {
        errors.append(&mut skipped);
    }
    if errors.is_empty() {
        // Something unknown slipped through: say it here, not with broken code later.
        for id in &found {
            errors.extend(first_unknown(program, &program.functions[*id]));
        }
        errors.append(&mut rest);
    }
    if errors.is_empty() {
        return Ok(found.into_iter().collect());
    }
    errors.sort_by_key(|error| (error.span.start, error.span.end));
    errors.dedup();
    Err(errors)
}

/// Whether the code is written in the text of the library.
fn in_library(program: &Program, id: FuncId) -> bool {
    let mut blocks = program.functions[id].blocks.iter();
    blocks.any(|block| block.instrs.iter().any(|instr| is_library(instr.span)))
}

/// Whether the code is written in the text of a mixin.
fn is_from_mixin(program: &Program, id: FuncId) -> bool {
    let class = program.functions[id].class;
    class.is_some_and(|class| program.classes[class].kind == ClassKind::Mixin)
}

/// Whether the code of the function works with types that only its caller knows.
fn is_generic(program: &Program, id: FuncId) -> bool {
    let function = &program.functions[id];
    let class = function
        .class
        .map(|id| Ty::of_class(program.classes[id].kind, id));
    let types = function.vars.iter().map(|var| var.ty);
    let is_known = |ty| {
        program
            .types
            .walk(ty, &mut |ty| !matches!(ty, Ty::Param(_)))
    };
    class.is_some_and(|class| program.types.params_of(class).is_some())
        || !types.chain([function.result]).all(is_known)
}

/// Reads that can happen before the constant gets a value: which function reads which constant.
/// Commands go from top to bottom, and constants are not created in loops, so it is enough to know
/// the first command that leads to the function.
pub fn early_reads(program: &Program) -> HashSet<(FuncId, ConstId)> {
    let calls = |id: FuncId| {
        let function = &program.functions[id];
        let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
        instrs.flat_map(|instr| {
            let calls = structs::calls(program, function, &instr.kind).into_iter();
            calls.map(|func| (instr.span.start, func))
        })
    };
    let mut commands: Vec<_> = calls(Program::MAIN).collect();
    commands.sort_unstable();
    let mut seen = HashSet::new();
    let mut found = HashSet::new();
    for (start, func) in commands {
        let mut queue = vec![func];
        while let Some(id) = queue.pop() {
            if !seen.insert(id) {
                continue;
            }
            queue.extend(calls(id).map(|(_, func)| func));
            let instrs = program.functions[id].blocks.iter();
            for instr in instrs.flat_map(|block| &block.instrs) {
                if let InstrKind::Const(read) = structs::inner(&instr.kind)
                    && let Some(place) = program.constants[*read].span
                    && start < place.end
                {
                    found.insert((id, *read));
                }
            }
        }
    }
    found
}

fn is_compiled(ty: Ty) -> bool {
    !is_unknown(ty) && !matches!(ty, Ty::Text | Ty::Symbol | Ty::Range)
}

/// Whether a field can have this type. An array in a struct needs an owner, we cannot do it yet.
pub fn is_field(types: &Types, ty: Ty) -> bool {
    if let Ty::Struct(_) = ty {
        return types.is_plain(ty);
    }
    is_compiled(ty) && !matches!(ty, Ty::Array(_))
}

/// Whether elements of an array can have this type.
pub fn is_item(ty: Ty) -> bool {
    matches!(
        ty,
        Ty::Never | Ty::Int | Ty::Float | Ty::Bool | Ty::Struct(_)
    )
}

/// Places where an ordinary function gets to the code of a dynamic file.
fn first_dynamic(program: &Program, function: &Function) -> Vec<Error> {
    let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
    let found = instrs.filter(|instr| {
        let kind = structs::inner(&instr.kind);
        let is_code = |func: FuncId| program.functions[func].is_dynamic;
        match kind {
            InstrKind::New(class)
            | InstrKind::Single(class)
            | InstrKind::Pool(class)
            | InstrKind::StartPool(class)
            | InstrKind::Build { class, .. }
            | InstrKind::Spawn { class, .. } => program.classes[*class].is_dynamic,
            InstrKind::Variant { of, .. } => program.enums[*of].is_dynamic,
            InstrKind::Const(id) => program.constants[*id].func.is_some_and(is_code),
            kind => structs::calls(program, function, kind)
                .into_iter()
                .any(is_code),
        }
    });
    let mut places: Vec<Span> = found.map(|instr| instr.span).collect();
    places.dedup();
    let message = "code from a dynamic file";
    places
        .iter()
        .map(|span| unsupported(*span, message))
        .collect()
}

/// Values of these types cannot appear in a compiled program. Who creates them tells about it.
pub fn is_unknown(ty: Ty) -> bool {
    let is_object = matches!(
        ty,
        Ty::Class(_)
            | Ty::Mixin(_)
            | Ty::Enum(_)
            | Ty::Error(_)
            | Ty::Optional(_)
            | Ty::Hash(_)
            | Ty::Set(_)
            | Ty::Tuple(_)
            | Ty::Function(_)
            | Ty::Future(_)
            | Ty::Param(_)
    );
    matches!(ty, Ty::Unknown | Ty::Dynamic) || is_object
}

pub fn unsupported(span: Span, what: &str) -> Error {
    let message = format!("not supported yet: {what}");
    Error { span, message }
}

fn check_function(program: &Program, function: &Function, errors: &mut Vec<Error>) {
    let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
    let new = instrs.filter(|instr| matches!(instr.kind, InstrKind::New(_)));
    let new: HashSet<VarId> = new.map(|instr| instr.target).collect();
    let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
    let actors = instrs.filter(|instr| matches!(instr.kind, InstrKind::Spawn { .. }));
    let actors: Vec<Span> = actors.map(|instr| instr.span).collect();
    let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
    let sent = instrs.filter_map(|instr| match instr.kind {
        InstrKind::Message(value) => Some(value),
        _ => None,
    });
    let sent: HashSet<VarId> = sent.collect();
    for block in &function.blocks {
        for instr in &block.instrs {
            let target = &function.vars[instr.target];
            let what = match &instr.kind {
                InstrKind::Copy(from) | InstrKind::Move(from)
                    if target.name.is_some() && function.vars[*from].ty == Ty::Nil =>
                {
                    Some("`nil`".to_string())
                }
                // `new` gives the fields their values, and `New` has already told about it.
                InstrKind::SetField { object, .. } if new.contains(object) => None,
                // `spawn` copies its arguments together, and `Spawn` tells about it.
                InstrKind::Tuple(_) if actors.contains(&instr.span) => None,
                // The key and the value for a shared table are copied together too.
                InstrKind::Tuple(_) if sent.contains(&instr.target) => None,
                kind => problem(program, function, kind),
            };
            errors.extend(what.map(|what| unsupported(instr.span, &what)));
        }
    }
    // One error for a function is enough.
    let guards = guards(function);
    let mut regions = function.regions.iter().enumerate();
    let region = regions.find(|(id, _)| !guards.contains(id));
    errors.extend(region.map(|(_, region)| unsupported(region.span, "handling errors here")));
}

/// The regions around the conditions of contracts. They are for errors from code without types, and
/// types let no error out of a condition. The code of a condition can have its own regions inside,
/// and `old(...)` in it is computed separately, so the region we need is the biggest one.
fn guards(function: &Function) -> HashSet<RegionId> {
    let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
    let contracts = instrs.filter(|instr| matches!(instr.kind, InstrKind::Broken(_)));
    let guard = |contract: Span| {
        let regions = function.regions.iter().enumerate();
        let own = regions.filter(|(_, region)| {
            region.kind == RegionKind::Bang
                && region.outer.is_none()
                && contract.start <= region.span.start
                && region.span.end <= contract.end
        });
        own.max_by_key(|(_, region)| region.span.end - region.span.start)
    };
    let found = contracts.filter_map(|instr| guard(instr.span));
    found.map(|(id, _)| id).collect()
}

/// Structs of this function: types of their fields and their size.
fn check_structs(
    program: &Program,
    function: &Function,
    sizes: &mut HashMap<ClassId, Size>,
    errors: &mut Vec<Error>,
) {
    let mut seen = HashSet::new();
    let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
    let made = instrs.map(|instr| (function.vars[instr.target].ty, Some(instr.span)));
    // A parameter needs no place of its own for the error: the caller has made the struct.
    let params = function.vars[..function.params].iter();
    for (ty, span) in made.chain(params.map(|var| (var.ty, None))) {
        let ty = match ty {
            Ty::Array(id) => program.types.item(id),
            ty => ty,
        };
        let Ty::Struct(id) = ty else {
            continue;
        };
        // The place that gives the types has told about `Pair(String, Int)`.
        if !seen.insert(id) || !program.types.is_plain(ty) {
            continue;
        }
        let mut known = true;
        structs::visit(program, id, |class| {
            // `Pair(String, Int)` in a field: the error is about the field and not about `A`.
            let mut is_whole = true;
            if let Some(include) = class.include {
                if !is_library(include) {
                    errors.push(unsupported(include, "`include`"));
                } else if let Some(span) = span {
                    errors.push(unsupported(span, &format!("`{}`", class.name)));
                }
                known = false;
            }
            for field in class
                .fields
                .iter()
                .filter(|field| !is_field(&program.types, field.ty) || field.ty == Ty::Nil)
            {
                let (ty, span) = &field.written;
                errors.push(unsupported(*span, &format!("type `{ty}`")));
                known = false;
                is_whole &= !matches!(field.ty, Ty::Struct(_));
            }
            is_whole
        });
        if !known {
            continue;
        }
        structs::measure(program, id, sizes);
        let (size, name) = (sizes[&id], &program.classes[id].name);
        let what = if size.depth > MAX_DEPTH {
            format!("struct `{name}`: structs are nested deeper than {MAX_DEPTH}")
        } else if size.bytes > MAX_STRUCT {
            let limit = MAX_STRUCT >> 20;
            format!("struct `{name}` is bigger than {limit} MB")
        } else {
            continue;
        };
        errors.extend(span.map(|span| unsupported(span, &what)));
    }
}

fn first_unknown(program: &Program, function: &Function) -> Option<Error> {
    let strange = |end: &End| !matches!(end, End::Jump(_) | End::Branch { .. } | End::Return(_));
    function.blocks.iter().find_map(|block| {
        // Only these make a text that `puts` and `panic` can print by pieces.
        let printed = |kind: &InstrKind| {
            matches!(
                kind,
                InstrKind::Str(_) | InstrKind::Text(_) | InstrKind::Concat(_)
            )
        };
        let unknown = |instr: &Instr| match function.vars[instr.target].ty {
            Ty::Text => !printed(&instr.kind),
            Ty::Array(id) => !is_item(program.types.item(id)),
            ty => !is_compiled(ty),
        };
        let instr = block.instrs.iter().find(|instr| unknown(instr));
        let instr = instr.or_else(|| block.instrs.last().filter(|_| strange(&block.end)));
        instr.map(|instr| unsupported(instr.span, "this code"))
    })
}
