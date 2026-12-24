//! Finds functions the program can reach and everything in them that we cannot compile yet.

use std::collections::{BTreeSet, HashSet};

use dzyga_ir::{
    ConstId, End, FuncId, Function, InstrKind, Program, SpreadCall, Ty, TypeError, VarId,
};
use dzyga_syntax::{Error, Span};

/// Functions to compile, or everything that is in the way.
pub fn check(program: &Program, type_errors: &[TypeError]) -> Result<Vec<FuncId>, Vec<Error>> {
    let mut found = BTreeSet::from([Program::MAIN]);
    let mut queue = vec![Program::MAIN];
    let mut errors = Vec::new();
    while let Some(id) = queue.pop() {
        let own = type_errors.iter().filter(|found| found.func == id);
        errors.extend(own.map(|found| found.error.clone()));
        let function = &program.functions[id];
        check_function(program, function, &mut errors);
        let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
        for instr in instrs {
            if let InstrKind::Call { func, .. } = instr.kind
                && !Program::is_builtin(func)
                && found.insert(func)
            {
                queue.push(func);
            }
        }
    }
    if errors.is_empty() {
        // Something unknown slipped through: say it here, not with broken code later.
        for id in &found {
            errors.extend(first_unknown(&program.functions[*id]));
        }
    }
    if errors.is_empty() {
        return Ok(found.into_iter().collect());
    }
    errors.sort_by_key(|error| (error.span.start, error.span.end));
    errors.dedup();
    Err(errors)
}

/// Reads that can happen before the constant gets a value: which function reads which constant.
/// Commands go from top to bottom, and constants are not created in loops, so it is enough to know
/// the first command that leads to the function.
pub fn early_reads(program: &Program) -> HashSet<(FuncId, ConstId)> {
    let calls = |id: FuncId| {
        let blocks = program.functions[id].blocks.iter();
        let instrs = blocks.flat_map(|block| &block.instrs);
        instrs.filter_map(|instr| match instr.kind {
            InstrKind::Call { func, .. } => Some((instr.span.start, func)),
            _ => None,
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
                let kind = match &instr.kind {
                    InstrKind::Place(read) => read,
                    kind => kind,
                };
                if let InstrKind::Const(read) = kind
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

fn unsupported(span: Span, what: &str) -> Error {
    let message = format!("not supported yet: {what}");
    Error { span, message }
}

fn check_function(program: &Program, function: &Function, errors: &mut Vec<Error>) {
    for block in &function.blocks {
        for instr in &block.instrs {
            let target = &function.vars[instr.target];
            let what = match &instr.kind {
                InstrKind::Copy(from) | InstrKind::Move(from)
                    if target.name.is_some() && function.vars[*from].ty == Ty::Nil =>
                {
                    Some("`nil`".to_string())
                }
                kind => problem(program, function, kind),
            };
            errors.extend(what.map(|what| unsupported(instr.span, &what)));
        }
    }
    if function.regions.is_empty() {
        return;
    }
    // A region can be empty: `begin` without code. Every function has at least one instruction.
    let inside = function
        .blocks
        .iter()
        .filter(|block| block.region.is_some());
    let instr = inside
        .chain(&function.blocks)
        .find_map(|block| block.instrs.first());
    errors.extend(instr.map(|instr| unsupported(instr.span, "handling errors here")));
}

fn first_unknown(function: &Function) -> Option<Error> {
    let strange = |end: &End| !matches!(end, End::Jump(_) | End::Branch { .. } | End::Return(_));
    function.blocks.iter().find_map(|block| {
        let unknown = |id: VarId| function.vars[id].ty == Ty::Dynamic;
        let instr = block.instrs.iter().find(|instr| unknown(instr.target));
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
        id => format!("constant `{}`", program.constants[id].name),
    };
    let quiet = |id: &VarId, what: &str| (ty(id) != Ty::Dynamic).then(|| what.to_string());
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
        InstrKind::Text(value) => (ty(value) == Ty::Nil).then(|| "`nil`".into()),
        InstrKind::Unary(_, value) => {
            (ty(value) == Ty::Text).then(|| "an operation with a string".into())
        }
        InstrKind::Binary { left, right, .. } => match (ty(left), ty(right)) {
            (Ty::Dynamic, _) | (_, Ty::Dynamic) => None,
            (Ty::Nil, _) | (_, Ty::Nil) => Some("`nil`".into()),
            (Ty::Text, _) | (_, Ty::Text) => Some("an operation with a string".into()),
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
            _ => None,
        },
        // The file being run gives values to its own constants, and `SetConst` is checked there.
        InstrKind::Const(id) => match program.constants[*id] {
            ref read if *id != Program::ARGS && read.func.is_none() => None,
            _ => Some(constant(id)),
        },
        InstrKind::SetConst(id, _) => match program.constants[*id].ty {
            Ty::Text => Some(constant(id)),
            Ty::Nil => Some("`nil`".into()),
            _ => None,
        },
        InstrKind::Symbol(name) => Some(format!("symbol `:{name}`")),
        InstrKind::Range { .. } => Some("a range outside `for`".into()),
        InstrKind::Array(_) | InstrKind::Join(_) => Some("an array".into()),
        InstrKind::NewHash(_) => Some("a hash".into()),
        InstrKind::NewSet(_) | InstrKind::SetFrom(_) => Some("a set".into()),
        InstrKind::Tuple(_) => Some("a tuple".into()),
        InstrKind::Lambda { .. } => Some("a lambda".into()),
        InstrKind::NewCell(_) => Some("a variable that a lambda uses".into()),
        InstrKind::Variant { .. } => Some("an `enum` value".into()),
        InstrKind::New(id) => Some(format!("an object of `{}`", program.classes[*id].name)),
        InstrKind::Raised(_) => Some("`raise`".into()),
        InstrKind::Exit(_) => Some("`exit`".into()),
        InstrKind::Gets => Some("`gets`".into()),
        InstrKind::Dbg { .. } => Some("`dbg`".into()),
        InstrKind::Assert { .. } => Some("`assert`".into()),
        InstrKind::CallBlock { .. } => Some("a block".into()),
        InstrKind::Spread(spread) => match &spread.call {
            SpreadCall::Array => Some("an array".into()),
            _ => Some("a call with `*`".into()),
        },
        InstrKind::NoBranch { .. } => Some("branches with `in`".into()),
        InstrKind::Walk { items, .. } => quiet(items, "`for` over this value"),
        InstrKind::Index { target, .. } => quiet(target, "`[ ]` here"),
        InstrKind::SetIndex { target, .. } => quiet(target, "`[ ]` here"),
        InstrKind::NotNil { value, .. } => quiet(value, "`!` after a call"),
        InstrKind::Splat(value) | InstrKind::Elements(value) => quiet(value, "`*` before a value"),
        InstrKind::CheckTuple { value, .. } | InstrKind::CheckParts { value, .. } => {
            quiet(value, "unpacking")
        }
        InstrKind::SetField { .. } | InstrKind::SetName { .. } => Some("changing a field".into()),
        InstrKind::IsLiteral { value, literal } if ty(literal) == Ty::Nil => {
            quiet(value, "a check for `nil`")
        }
        InstrKind::IsLiteral { value, .. } | InstrKind::InRange { value, .. } => {
            quiet(value, "`case`")
        }
        // They only work with values that somebody has already told about.
        _ => None,
    }
}
