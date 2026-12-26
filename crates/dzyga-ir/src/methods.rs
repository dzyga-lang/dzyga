//! Methods that everything with `each` has: arrays, `Set`, ranges and types with `Enumerable`. They
//! are written in Dzyga, in `std/methods.dzg`, and stand right after the built-in functions. For
//! everybody else they are built-in too: a `panic` inside is shown at the call in the program.

use std::cell::OnceCell;
use std::rc::Rc;

use dzyga_syntax::{Span, parse_one};

use crate::lower::lower_library;
use crate::parallel::PARALLEL_MAP;
use crate::{
    BinaryOp, BlockSource, FuncId, Function, Inline, Instr, InstrKind, Kept, Program, Ty, Types,
    Var,
};

const TEXT: &str = include_str!("std/methods.dzg");
const BUILD_TEXT: &str = include_str!("std/build.dzg");

/// The name of `first` with a number in the text.
const FIRST_SOME: &str = "first_some";
/// The names of methods from Rust start like this in the text. In a program they have a space, so
/// nobody else can call them.
const NATIVE: &str = "native_";

/// The name, how many arguments it takes and whether it needs a block. In the order of the text.
/// Each function has one language block inside.
pub(crate) const METHODS: [(&str, usize, bool); 29] = [
    ("map", 0, true),
    ("select", 0, true),
    ("reject", 0, true),
    ("find", 0, true),
    ("any?", 0, true),
    ("all?", 0, true),
    ("none?", 0, true),
    ("count", 0, true),
    ("include?", 1, false),
    ("first", 0, false),
    (FIRST_SOME, 1, false),
    ("to_a", 0, false),
    ("flat_map", 0, true),
    ("reduce", 1, true),
    ("sum", 0, false),
    ("each_with_index", 0, true),
    ("each_slice", 1, true),
    ("group_by", 0, true),
    ("partition", 0, true),
    ("sort", 0, false),
    ("sort_by", 0, true),
    ("max", 0, false),
    ("min", 0, false),
    ("max_by", 0, true),
    ("min_by", 0, true),
    ("first!", 0, false),
    ("max!", 0, false),
    ("min!", 0, false),
    (PARALLEL_MAP, 1, true),
];

/// `super` in the own method of a type calls the ready one. A program cannot write such a name.
pub const SUPER_LIBRARY: &str = "super ";

/// The name of the method without `super`.
pub fn without_super(name: &str) -> &str {
    name.strip_prefix(SUPER_LIBRARY).unwrap_or(name)
}

pub struct LibraryMethod {
    pub func: FuncId,
    pub args: usize,
    pub needs_block: bool,
}

/// The method of the library with this name. `args` is how many arguments the call has: it chooses
/// one of the two `first`.
pub fn library_method(name: &str, args: usize) -> Option<LibraryMethod> {
    let name = without_super(name);
    let name = match (name, args) {
        (FIRST_SOME, _) => return None,
        ("first", 1..) => FIRST_SOME,
        _ => name,
    };
    let place = METHODS.iter().position(|(known, ..)| *known == name)?;
    let (_, args, needs_block) = METHODS[place];
    Some(LibraryMethod {
        func: Program::FIRST_METHOD + place,
        args,
        needs_block,
    })
}

/// The names of all these methods and whether each one needs a block.
pub fn library_names() -> impl Iterator<Item = (&'static str, bool)> {
    let known = METHODS.iter().filter(|(name, ..)| *name != FIRST_SOME);
    known.map(|(name, _, needs_block)| (*name, *needs_block))
}

/// The functions from the text, and after them their blocks.
pub(crate) fn methods() -> Vec<Function> {
    thread_local! {
        static READY: OnceCell<Vec<Function>> = const { OnceCell::new() };
    }
    READY.with(|ready| ready.get_or_init(compile).clone())
}

/// The same functions with their types, for `dzyga build`: `map` has `forall T, U` there. The text
/// says `Array(T)`, but the code only calls `each`, so it fits everything with `each`. Methods that
/// need an operation written in Rust or `<` for `T` still have `Dynamic`: `flat_map`, `sum`,
/// `sort`, `sort_by`, `max`, `min`, `max!`, `min!`, `max_by` and `min_by`. They are in `std/build.dzg`.
pub fn typed_methods(types: &Rc<Types>) -> Vec<Function> {
    let tree = parse_one(TEXT, 0).expect("the library is written without errors");
    lower_library(&tree.body, Some(types.clone()))
}

/// The part of `sort` in `std/build.dzg`.
pub(crate) const SORT_LIKE: &str = "sort_like";

/// The functions from `std/build.dzg` and after them their blocks. They will have numbers from
/// `first`.
pub(crate) fn build_methods(types: &Rc<Types>, first: FuncId) -> Vec<Function> {
    let tree = parse_one(BUILD_TEXT, 0).expect("the library is written without errors");
    let mut functions = lower_library(&tree.body, Some(types.clone()));
    let moved = |id: FuncId| id - Program::FIRST_METHOD + first;
    for function in &mut functions {
        function.outer = function.outer.map(moved);
        for instr in function
            .blocks
            .iter_mut()
            .flat_map(|block| &mut block.instrs)
        {
            if let InstrKind::Method {
                receiver,
                name,
                block,
                ..
            } = &mut instr.kind
            {
                if let Some(BlockSource::Code(func)) = block {
                    *func = moved(*func);
                }
                let native = name.strip_prefix(NATIVE).map(|name| match name {
                    "sort" => Inline::Sort(*receiver),
                    "last" => Inline::Last(*receiver),
                    "first!" | "max!" | "min!" => Inline::Empty(name.into()),
                    _ => unreachable!("there are no others"),
                });
                if let Some(native) = native {
                    instr.kind = InstrKind::Inline(native);
                }
            }
            put_type(function.vars.as_mut_slice(), instr);
        }
    }
    functions
}

/// Operations with `T` have no type in an ordinary function.
fn put_type(vars: &mut [Var], instr: &Instr) {
    let ty = match &instr.kind {
        InstrKind::Binary { op, .. }
            if op.is_order() || matches!(op, BinaryOp::Eq | BinaryOp::NotEq) =>
        {
            Ty::Bool
        }
        InstrKind::Binary { left, .. } => vars[*left].ty,
        InstrKind::Inline(Inline::Sort(_) | Inline::Empty(_)) => Ty::Nil,
        InstrKind::Inline(Inline::Last(_)) => Ty::Int,
        InstrKind::Method { receiver, name, .. } if &**name == SORT_LIKE => vars[*receiver].ty,
        InstrKind::Copy(from) | InstrKind::Move(from) => vars[*from].ty,
        _ => return,
    };
    let target = &mut vars[instr.target];
    if matches!(target.ty, Ty::Unknown | Ty::Dynamic) {
        target.ty = ty;
    }
}

fn compile() -> Vec<Function> {
    let tree = parse_one(TEXT, 0).expect("the library is written without errors");
    let mut functions = lower_library(&tree.body, None);
    assert_eq!(
        functions.len(),
        Program::FIRST_OWN - Program::FIRST_METHOD,
        "`METHODS` has all functions of the library"
    );
    for function in &mut functions {
        prepare(function);
    }
    functions
}

/// The types of the library mean nothing in the program, and its places are not in any file.
fn prepare(function: &mut Function) {
    if function.name == FIRST_SOME {
        function.name = "first".into();
    }
    function.is_dynamic = false;
    function.kept = Kept::Always;
    function.block = None;
    function.result = Ty::Unknown;
    function.made.clear();
    function.given.clear();
    function.raises.clear();
    for var in &mut function.vars {
        var.ty = Ty::Unknown;
    }
    for instr in function
        .blocks
        .iter_mut()
        .flat_map(|block| &mut block.instrs)
    {
        instr.span = Span { start: 0, end: 0 };
        if let InstrKind::Method { name, .. } = &mut instr.kind
            && let Some(native) = name.strip_prefix(NATIVE)
        {
            *name = format!("{native} in Rust").into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_matches_the_text() {
        let functions = methods();
        for (i, (name, args, needs_block)) in METHODS.iter().enumerate() {
            let function = &functions[i];
            let name = if *name == FIRST_SOME { "first" } else { name };
            assert_eq!(function.name, name);
            assert_eq!(function.params, args + 1, "{name}");
            assert_eq!(function.block_params.is_some(), *needs_block, "{name}");
            assert_eq!(function.outer, None, "{name}");
            let block = &functions[METHODS.len() + i];
            assert_eq!(block.outer, Some(Program::FIRST_METHOD + i), "{name}");
        }
    }

    /// The build needs a real type for every value, and it must be the same code as in `run`.
    #[test]
    fn types_are_known() {
        const UNTYPED: [&str; 10] = [
            "flat_map", "sum", "sort", "sort_by", "max", "min", "max_by", "min_by", "max!", "min!",
        ];
        let types = Rc::new(Types::default());
        let typed = typed_methods(&types);
        let functions = methods();
        assert_eq!(typed.len(), functions.len());
        for (i, (function, same)) in typed.iter().zip(&functions).enumerate() {
            let (name, ..) = METHODS[i % METHODS.len()];
            let mut vars = function.vars.iter();
            let is_known = |ty| types.walk(ty, &mut |ty| !matches!(ty, Ty::Unknown | Ty::Dynamic));
            let knows = vars.all(|var| is_known(var.ty)) && is_known(function.result);
            assert_eq!(knows, !UNTYPED.contains(&name), "{name}");
            let code = |function: &Function| {
                let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
                let kinds = instrs.map(|instr| (instr.target, instr.kind.clone()));
                kinds.collect::<Vec<_>>()
            };
            if knows {
                assert_eq!(code(function), code(same), "{name}");
                assert_eq!(function.outer, same.outer, "{name}");
            }
        }
    }
}
