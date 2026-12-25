//! Finds functions the program can reach and everything in them that we cannot compile yet.

use std::collections::{BTreeSet, HashMap, HashSet};

use dzyga_ir::changes;
use dzyga_ir::{
    Class, ClassId, ConstId, End, FuncId, Function, Instr, InstrKind, Program, SpreadCall, Ty,
    Unsupported, Use, VarId,
};
use dzyga_syntax::ast::ClassKind;
use dzyga_syntax::{Error, Span};

use crate::arrays;
use crate::structs::{self, Size};

/// A struct bigger than this does not fit on the stack.
const MAX_STRUCT: u64 = 16 << 20;
/// The same limit as `dzyga run` has for showing and comparing.
const MAX_DEPTH: usize = 500;

/// Functions to compile, or everything that is in the way.
pub fn check(
    program: &Program,
    type_errors: &[Error],
    unsupported: &[Unsupported],
) -> Result<Vec<FuncId>, Vec<Error>> {
    let mut found = BTreeSet::from([Program::MAIN]);
    let mut queue = vec![Program::MAIN];
    // A type error in a function that nobody calls is an error too, as in `dzyga run`.
    let mut errors = type_errors.to_vec();
    let changing = structs::changing(program);
    let mut sizes = HashMap::new();
    let mut rest = Vec::new();
    let mut skipped = Vec::new();
    while let Some(id) = queue.pop() {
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
                if is_generic(program, func) {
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
                }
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
pub fn is_field(ty: Ty) -> bool {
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
fn is_unknown(ty: Ty) -> bool {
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
    let mut instrs = function.blocks.iter().flat_map(|block| &block.instrs);
    let has_contract = instrs.any(|instr| matches!(instr.kind, InstrKind::Broken(_)));
    let region = function.regions.first().filter(|_| !has_contract);
    errors.extend(region.map(|region| unsupported(region.span, "handling errors here")));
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
        if !seen.insert(id) {
            continue;
        }
        let mut known = true;
        structs::visit(program, id, |class| {
            if let Some(include) = class.include {
                errors.push(unsupported(include, "`include`"));
                known = false;
            }
            for field in class
                .fields
                .iter()
                .filter(|field| !is_field(field.ty) || field.ty == Ty::Nil)
            {
                let (ty, span) = &field.written;
                errors.push(unsupported(*span, &format!("type `{ty}`")));
                known = false;
            }
            true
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

/// What we cannot compile, or `None`. If the problem is in an operand, the instruction that gave
/// it has already told about it.
fn problem(program: &Program, function: &Function, kind: &InstrKind) -> Option<String> {
    let ty = |id: &VarId| function.vars[*id].ty;
    let constant = |id: &ConstId| match *id {
        Program::ARGS => "`ARGS`".to_string(),
        id if program.is_config(id) => format!("`config {}`", program.constants[id].name),
        id => format!("constant `{}`", program.constants[id].name),
    };
    let quiet = |id: &VarId, what: &str| (!is_unknown(ty(id))).then(|| what.to_string());
    match kind {
        InstrKind::Nil
        | InstrKind::Bool(_)
        | InstrKind::Int(_)
        | InstrKind::Float(_)
        | InstrKind::Str(_)
        | InstrKind::Concat(_)
        | InstrKind::Puts(_)
        | InstrKind::Panic(_)
        | InstrKind::Bound(_) => None,
        InstrKind::Copy(from) | InstrKind::Move(from) => {
            (ty(from) == Ty::Text).then(|| "a string outside `puts` and `panic`".into())
        }
        InstrKind::Place(read) => problem(program, function, read),
        InstrKind::Text(value) => match ty(value) {
            Ty::Nil => Some("`nil`".into()),
            Ty::Struct(id) => own_to_s(program, id),
            Ty::Array(id) => match program.types.item(id) {
                Ty::Struct(id) => own_to_s(program, id),
                _ => None,
            },
            _ => None,
        },
        InstrKind::Unary(_, value) => {
            (ty(value) == Ty::Text).then(|| "an operation with a string".into())
        }
        InstrKind::Binary { left, right, .. } => match (ty(left), ty(right)) {
            (left, right) if is_unknown(left) || is_unknown(right) => None,
            (Ty::Nil, _) | (_, Ty::Nil) => Some("`nil`".into()),
            (Ty::Text, _) | (_, Ty::Text) => Some("an operation with a string".into()),
            (Ty::Array(_), Ty::Array(_)) => Some("comparing arrays".into()),
            _ => None,
        },
        InstrKind::Call { func, block, .. } => {
            let with_block = block.is_some() || Program::is_builtin(*func);
            with_block.then(|| "a call with a block".into())
        }
        InstrKind::Method { block: Some(_), .. } => Some("a call with a block".into()),
        InstrKind::Method {
            receiver,
            bang: true,
            name,
            ..
        } => quiet(receiver, &format!("`{name}!`")),
        InstrKind::Method { receiver, name, .. }
        | InstrKind::Member {
            object: receiver,
            name,
            ..
        } => match ty(receiver) {
            Ty::Text => Some(format!("method `{name}` of a string")),
            Ty::Nil => Some("`nil`".into()),
            Ty::Int | Ty::Float | Ty::Bool if matches!(&**name, "to_s" | "hash") => {
                Some(format!("method `{name}`"))
            }
            Ty::Array(_) => {
                let known = matches!(&**name, "size" | "empty?");
                (!known).then(|| format!("method `{name}` of an array"))
            }
            Ty::Struct(_) => {
                let (_, class, found) = structs::method(program, function, kind)?;
                let common = matches!(found, Use::Common) || matches!(&**name, "to_s" | "hash");
                common.then(|| format!("method `{name}` of {}", class.title()))
            }
            _ => None,
        },
        InstrKind::Hash(value) => quiet(value, "method `hash`"),
        // The file being run gives values to its own constants, and `SetConst` is checked there.
        InstrKind::Const(id) => match program.constants[*id] {
            ref read if read.is_shared => Some(format!("shared table `{}`", read.name)),
            ref read if *id != Program::ARGS && read.func.is_none() && !program.is_config(*id) => {
                None
            }
            _ => Some(constant(id)),
        },
        InstrKind::SetConst(id, _) => match program.constants[*id].ty {
            Ty::Text | Ty::Array(_) => Some(constant(id)),
            Ty::Nil => Some("`nil`".into()),
            _ => None,
        },
        InstrKind::Symbol(name) => Some(format!("symbol `:{name}`")),
        InstrKind::Range { .. } => Some("a range outside `for`".into()),
        // `arrays::check` tells about the elements.
        InstrKind::Array(_) => None,
        InstrKind::Join(_) => Some("`*` in an array".into()),
        InstrKind::NewHash(_) => Some("a hash".into()),
        InstrKind::Sum(_) => Some("method `sum` of an array".into()),
        InstrKind::NewSet(_) | InstrKind::SetFrom(_) => Some("a set".into()),
        InstrKind::Quote { .. } => Some("`quote`".into()),
        InstrKind::Tuple(_) => Some("a tuple".into()),
        InstrKind::Lambda { .. } => Some("a lambda".into()),
        InstrKind::HasSlot { .. } | InstrKind::Slot { .. } | InstrKind::SetSlot { .. } => {
            Some("a field of a decorator".into())
        }
        InstrKind::Recall(_) | InstrKind::Remember { .. } => Some("`@memoized`".into()),
        InstrKind::NewCell(_) => Some("a variable that a lambda uses".into()),
        InstrKind::Variant { .. } => Some("an `enum` value".into()),
        InstrKind::New(id) if program.types.params_of(Ty::Struct(*id)).is_some() => {
            let name = &program.classes[*id].name;
            Some(format!("an object of `{name}` with types in parentheses"))
        }
        InstrKind::New(id) if program.classes[*id].is_struct() => {
            let class = &program.classes[*id];
            let mut setters = class.methods.iter();
            let setter = setters.find(|method| {
                method.name.ends_with('=') && {
                    let field = method.name.strip_suffix('=').unwrap_or_default();
                    class.field(field).is_some()
                }
            });
            setter.map(|setter| own_setter(class, &setter.name))
        }
        InstrKind::Spawn { class, .. } | InstrKind::Single(class) => {
            Some(program.classes[*class].title())
        }
        InstrKind::New(id)
        | InstrKind::Build { class: id, .. }
        | InstrKind::Seed { class: id, .. } => {
            Some(format!("an object of `{}`", program.classes[*id].name))
        }
        InstrKind::Raised(_) => Some("`raise`".into()),
        InstrKind::Exit(_) => Some("`exit`".into()),
        InstrKind::Log { .. } => Some("`Log`".into()),
        InstrKind::ToJson(_) => Some("`to_json`".into()),
        InstrKind::ParseJson { .. } => Some("`JSON`".into()),
        InstrKind::Gets => Some("`gets`".into()),
        InstrKind::EnvVar(_) => Some("`ENV`".into()),
        InstrKind::Environment => Some("`Dzyga.env`".into()),
        InstrKind::Sequence(_) => Some("`sequence`".into()),
        InstrKind::Stub { .. } => Some("`stub`".into()),
        InstrKind::RunExample(_) => Some("`example.run`".into()),
        InstrKind::ReadFile(_) => Some("`File`".into()),
        InstrKind::Debugger { .. } => Some("`debugger`".into()),
        InstrKind::Dbg { .. } => Some("`dbg`".into()),
        InstrKind::Assert { .. } => Some("`assert`".into()),
        InstrKind::CallBlock { .. } => Some("a block".into()),
        InstrKind::Spread(spread) => match &spread.call {
            SpreadCall::Array => Some("an array".into()),
            _ => Some("a call with `*`".into()),
        },
        InstrKind::NoBranch { .. } => Some("branches with `in`".into()),
        InstrKind::Walk { items, pair } => match (ty(items), pair) {
            (Ty::Array(_), None) => None,
            (Ty::Array(_), Some(_)) => Some("two names in `for` over an array".into()),
            _ => quiet(items, "`for` over this value"),
        },
        InstrKind::Index { target, .. } | InstrKind::SetIndex { target, .. } => match ty(target) {
            Ty::Struct(_) | Ty::Array(_) => None,
            _ => quiet(target, "`[ ]` here"),
        },
        InstrKind::NotNil { value, .. } => quiet(value, "`!` after a call"),
        InstrKind::Splat(value) | InstrKind::Elements(value) => quiet(value, "`*` before a value"),
        InstrKind::CheckTuple { value, .. } | InstrKind::CheckParts { value, .. } => {
            quiet(value, "unpacking")
        }
        InstrKind::SetField { class, .. } if program.classes[*class].is_struct() => None,
        InstrKind::SetName { object, name, .. } if matches!(ty(object), Ty::Struct(_)) => {
            let (id, class) = structs::class(program, ty(object))?;
            match Class::find_write(&program.classes, id, name, function.class) {
                Ok(Use::Method(_)) => Some(own_setter(class, &format!("{name}="))),
                _ => None,
            }
        }
        InstrKind::SetField { .. } | InstrKind::SetName { .. } => Some("changing a field".into()),
        InstrKind::IsLiteral { value, literal } if ty(literal) == Ty::Nil => {
            quiet(value, "a check for `nil`")
        }
        InstrKind::IsLiteral { value, .. } | InstrKind::InRange { value, .. } => {
            quiet(value, "`case`")
        }
        InstrKind::IsVariant { value, .. } | InstrKind::IsClass { value, .. } => {
            quiet(value, "`case`")
        }
        // They only work with values that somebody has already told about.
        _ => None,
    }
}

/// The own `to_s` that printing this struct would call.
fn own_to_s(program: &Program, id: ClassId) -> Option<String> {
    let mut found = None;
    structs::visit(program, id, |class| {
        if class.method("to_s").is_some() {
            found = Some(format!("own `to_s` of {}", class.title()));
        }
        true
    });
    found
}

/// `name` is the name of the setter: `x=`.
fn own_setter(class: &Class, name: &str) -> String {
    format!("own setter `{name}` of {}", class.title())
}
