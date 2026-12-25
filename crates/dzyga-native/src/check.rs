//! Finds functions the program can reach and everything in them that we cannot compile yet.

use std::collections::{BTreeSet, HashMap, HashSet};

use dzyga_ir::changes;
use dzyga_ir::{
    ClassId, ConstId, Copied, End, EnumId, FuncId, Function, Instr, InstrKind, Program, RegionKind,
    Ty, Types, VarId, is_library, type_name,
};
use dzyga_syntax::ast::ClassKind;
use dzyga_syntax::{Error, Span};

use crate::arrays;
use crate::optional;
use crate::problems::problem;
use crate::structs::{self, Sizes};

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
    let mut clearing = None;
    let mut sizes = Sizes::new();
    let mut rest = Vec::new();
    let mut skipped = copied.quiet.clone();
    while let Some(id) = queue.pop() {
        let place = places.get(&id).copied();
        let told = [errors.len(), skipped.len(), rest.len()];
        let own = unsupported.iter().filter(|found| found.func == id);
        errors.extend(own.map(|found| found.error.clone()));
        let function = &program.functions[id];
        errors.extend(first_dynamic(program, function));
        check_function(program, function, &mut errors);
        check_values(program, function, &mut sizes, &mut errors);
        errors.extend(changes::check(program, id, &changing));
        arrays::check(program, id, type_errors, &mut errors, &mut rest);
        optional::check(program, id, &changing, &mut clearing, &mut errors);
        let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
        for instr in instrs {
            for func in structs::calls(program, function, &instr.kind) {
                if func < copied.first_copy && is_generic(program, func) {
                    skipped.push(self::unsupported(instr.span, "types in parentheses here"));
                } else if program.functions[func].is_dynamic {
                    // `first_dynamic` has told about it.
                } else if is_rust(program, func) {
                    errors.push(self::unsupported(instr.span, "`rust def`"));
                } else if is_from_mixin(program, func) {
                    // `check_values` tells about a struct with a mixin. A built-in type gets it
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

/// Whether the code of the function is in a Rust crate.
fn is_rust(program: &Program, id: FuncId) -> bool {
    let mut blocks = program.functions[id].blocks.iter();
    let is_rust = |instr: &Instr| matches!(instr.kind, InstrKind::Rust { .. });
    blocks.any(|block| block.instrs.iter().any(is_rust))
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

/// Instructions and the places in the text of the function that led to them.
fn placed(function: &Function) -> impl Iterator<Item = (usize, &Instr)> {
    let blocks = function.blocks.iter().enumerate();
    blocks.flat_map(|(id, block)| {
        let start = function.inlined.get(id).and_then(|from| from.start);
        let instrs = block.instrs.iter();
        instrs.map(move |instr| (start.unwrap_or(instr.span).start, instr))
    })
}

/// Reads that can happen before the constant gets a value: which function reads which constant.
/// Commands go from top to bottom, and constants are not created in loops, so it is enough to know
/// the first command that leads to the function.
pub fn early_reads(program: &Program) -> HashSet<(FuncId, ConstId)> {
    let calls = |id: FuncId| {
        let function = &program.functions[id];
        placed(function).flat_map(|(start, instr)| {
            let calls = structs::calls(program, function, &instr.kind).into_iter();
            calls.map(move |func| (start, func))
        })
    };
    let mut commands: Vec<_> = calls(Program::MAIN).collect();
    commands.sort_unstable();
    let mut seen = HashSet::new();
    let mut found = HashSet::new();
    let read = |start: usize, instr: &Instr| match structs::inner(&instr.kind) {
        InstrKind::Const(read) => {
            let place = program.constants[*read].span;
            place.filter(|place| start < place.end).map(|_| *read)
        }
        _ => None,
    };
    // Code of functions with a block stands right in the commands.
    let main = &program.functions[Program::MAIN];
    if !main.inlined.is_empty() {
        let reads = placed(main).filter_map(|(start, instr)| read(start, instr));
        found.extend(reads.map(|id| (Program::MAIN, id)));
    }
    for (start, func) in commands {
        let mut queue = vec![func];
        while let Some(id) = queue.pop() {
            if !seen.insert(id) {
                continue;
            }
            queue.extend(calls(id).map(|(_, func)| func));
            let instrs = program.functions[id].blocks.iter();
            for instr in instrs.flat_map(|block| &block.instrs) {
                found.extend(read(start, instr).map(|read| (id, read)));
            }
        }
    }
    found
}

pub fn is_compiled(types: &Types, ty: Ty) -> bool {
    !is_unknown(types, ty) && ty != Ty::Text
}

/// Whether a field can have this type. An array in a struct needs an owner, we cannot do it yet.
pub fn is_field(types: &Types, ty: Ty) -> bool {
    if let Ty::Struct(_) | Ty::Enum(_) = ty {
        return types.is_plain(ty);
    }
    is_compiled(types, ty) && !matches!(ty, Ty::Array(_))
}

/// Whether elements of an array can have this type.
pub fn is_item(types: &Types, ty: Ty) -> bool {
    match ty {
        Ty::Never | Ty::Struct(_) | Ty::Enum(_) => true,
        Ty::Optional(id) => types.is_plain(types.item(id)),
        ty => types.is_plain(ty),
    }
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
pub fn is_unknown(types: &Types, ty: Ty) -> bool {
    if let Ty::Optional(id) = ty {
        return !types.is_plain(types.item(id));
    }
    if let Ty::Tuple(_) = ty {
        return !types.is_plain(ty);
    }
    let is_object = matches!(
        ty,
        Ty::Class(_)
            | Ty::Mixin(_)
            | Ty::Error(_)
            | Ty::Hash(_)
            | Ty::Set(_)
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

/// Where the part of a tuple that we cannot keep is written, if it is not a variable.
fn part_place(function: &Function, parts: &[VarId]) -> Option<Span> {
    let part = parts
        .iter()
        .find(|part| is_heap(function.vars[**part].ty))?;
    let mut instrs = function.blocks.iter().flat_map(|block| &block.instrs);
    let made = instrs.find(|instr| instr.target == *part)?;
    function.vars[*part].name.is_none().then_some(made.span)
}

/// Whether a tuple with such a part needs the heap, and nobody has told about it yet.
pub fn is_heap(ty: Ty) -> bool {
    matches!(ty, Ty::Text | Ty::Array(_))
}

fn is_table(program: &Program, kind: &InstrKind) -> bool {
    matches!(kind, InstrKind::Const(id) if program.constants[*id].is_shared)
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
    let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
    let tables = instrs.filter(|instr| match &instr.kind {
        InstrKind::Place(read) => is_table(program, read),
        kind => is_table(program, kind),
    });
    let tables: HashSet<VarId> = tables.map(|instr| instr.target).collect();
    for block in &function.blocks {
        for instr in &block.instrs {
            let target = &function.vars[instr.target];
            let what = match &instr.kind {
                // The value is fine by itself, but not together with `nil`.
                InstrKind::Copy(from) | InstrKind::Move(from)
                    if matches!(target.ty, Ty::Optional(_))
                        && is_unknown(&program.types, target.ty)
                        && is_compiled(&program.types, function.vars[*from].ty)
                        && function.vars[*from].ty != Ty::Nil =>
                {
                    let (classes, enums) = (&program.classes, &program.enums);
                    let ty = type_name(classes, enums, &program.types, target.ty);
                    Some(format!("type `{ty}`"))
                }
                // `new` gives the fields their values, and `New` has already told about it.
                InstrKind::SetField { object, .. } if new.contains(object) => None,
                // `spawn` copies its arguments together, and `Spawn` tells about it.
                InstrKind::Tuple(_) if actors.contains(&instr.span) => None,
                // The key and the value for a shared table are copied together too.
                InstrKind::Tuple(_) if sent.contains(&instr.target) => None,
                // `update` of a shared table: the read of the table has told about it.
                InstrKind::Method { receiver, .. } if tables.contains(receiver) => None,
                kind => problem(program, function, kind),
            };
            let span = match &instr.kind {
                InstrKind::Tuple(parts) => part_place(function, parts).unwrap_or(instr.span),
                _ => instr.span,
            };
            errors.extend(what.map(|what| unsupported(span, &what)));
        }
    }
    // One error for a function is enough.
    // A region around the condition of a contract or a call with `!` is for errors. Types let no
    // error out of a condition, and the call itself tells if it has `raises`.
    let mut regions = function.regions.iter();
    let region = regions.find(|region| region.kind != RegionKind::Bang);
    errors.extend(region.map(|region| unsupported(region.span, "handling errors here")));
}

/// Structs, variants and tuples of this function: the types inside them and their size.
fn check_values(
    program: &Program,
    function: &Function,
    sizes: &mut Sizes,
    errors: &mut Vec<Error>,
) {
    let mut seen = HashSet::new();
    let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
    let made = instrs.map(|instr| (function.vars[instr.target].ty, Some(instr.span)));
    // A parameter needs no place of its own for the error: the caller has made the value.
    let params = function.vars[..function.params].iter();
    let types = &program.types;
    for (ty, span) in made.chain(params.map(|var| (var.ty, None))) {
        let ty = match ty {
            Ty::Array(id) => types.item(id),
            ty => ty,
        };
        let ty = types.without_nil(ty);
        // The code that makes another tuple or gives the types of `Pair(String, Int)` has told.
        let is_whole =
            matches!(ty, Ty::Struct(_) | Ty::Enum(_) | Ty::Tuple(_)) && types.is_plain(ty);
        if !is_whole || !seen.insert(ty) {
            continue;
        }
        let mut known = true;
        structs::visit(program, ty, |ty| {
            // `Pair(String, Int)` in a field: the error is about the field and not about `A`.
            if !types.is_plain(ty) {
                return false;
            }
            let before = errors.len();
            match ty {
                Ty::Struct(id) => check_fields(program, id, span, errors),
                Ty::Enum(id) => check_data(program, id, errors),
                _ => {}
            }
            known &= errors.len() == before;
            true
        });
        if !known {
            continue;
        }
        let size = structs::size_of(program, ty, sizes);
        let (word, words) = match ty {
            Ty::Struct(_) => ("struct", "structs"),
            Ty::Enum(_) => ("enum", "variants"),
            _ => ("tuple", "tuples"),
        };
        let name = type_name(&program.classes, &program.enums, types, ty);
        let what = if size.depth > MAX_DEPTH {
            // The name of a deep tuple is as long as the tuple itself.
            let name = match ty {
                Ty::Tuple(_) => String::new(),
                _ => format!(" `{name}`"),
            };
            format!("{word}{name}: {words} are nested deeper than {MAX_DEPTH}")
        } else if size.bytes > MAX_STRUCT {
            let limit = MAX_STRUCT >> 20;
            format!("{word} `{name}` is bigger than {limit} MB")
        } else {
            continue;
        };
        errors.extend(span.map(|span| unsupported(span, &what)));
    }
}

/// `span` is where the struct is used.
fn check_fields(program: &Program, id: ClassId, span: Option<Span>, errors: &mut Vec<Error>) {
    let (class, types) = (&program.classes[id], &program.types);
    if let Some(include) = class.include {
        if !is_library(include) {
            errors.push(unsupported(include, "`include`"));
        } else if let Some(span) = span {
            errors.push(unsupported(span, &format!("`{}`", class.name)));
        }
    }
    let fields = class.fields.iter();
    for field in fields.filter(|field| !is_field(types, field.ty) || field.ty == Ty::Nil) {
        let (ty, span) = &field.written;
        errors.push(unsupported(*span, &format!("type `{ty}`")));
    }
}

/// Data of all variants of this `enum`.
fn check_data(program: &Program, id: EnumId, errors: &mut Vec<Error>) {
    let about = &program.enums[id];
    for variant in &about.variants {
        for (ty, (text, span)) in variant.types.iter().zip(&variant.written) {
            let what = if !is_field(&program.types, *ty) || *ty == Ty::Nil {
                format!("type `{text}`")
            } else if structs::holds_itself(program, Ty::Enum(id), *ty) {
                format!("type `{text}`: `enum {}` contains itself", about.name)
            } else {
                continue;
            };
            errors.push(unsupported(*span, &what));
        }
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
            Ty::Array(id) => !is_item(&program.types, program.types.item(id)),
            ty => !is_compiled(&program.types, ty),
        };
        let instr = block.instrs.iter().find(|instr| unknown(instr));
        let instr = instr.or_else(|| block.instrs.last().filter(|_| strange(&block.end)));
        instr.map(|instr| unsupported(instr.span, "this code"))
    })
}
