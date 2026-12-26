//! Lowering of the tree into IR. Names and arguments are checked here too.

mod assert;
mod assert_raises;
mod blocks;
mod branches;
mod cast;
mod classes;
mod collections;
mod complete;
mod config;
mod console;
mod contracts;
mod dbg;
mod debugger;
mod decorators;
mod enums;
mod examples;
mod extensions;
mod flow;
mod futures;
mod generic;
mod internal;
mod json;
mod kernel;
mod lent;
pub mod library;
mod log;
mod macros;
mod marks;
mod matchers;
mod nil;
mod on_error;
mod outside;
mod patches;
mod raises;
mod rescue;
mod rust;
mod scopes;
mod shared;
mod spread;
mod stubs;
mod supervisors;
mod tables;
mod timers;
mod type_args;
mod type_names;
mod typing;
#[cfg(debug_assertions)]
mod unknown;
mod unpack;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dzyga_syntax::ast::{
    Arg, BlockArg, Body, Borrow, Class, ClassKind, Def, Enum, Expr, ExprKind, Group, GroupItemKind,
    Matcher, Param, SharedTable, Slot, StrPiece, Supervisor, Test, TestSetup, Type, TypeKind,
    TypeName,
};
use dzyga_syntax::names::macro_advice;
use dzyga_syntax::{
    Error, ModuleMacro, Op, Sources, Span, Spin, Spinfile, Tree, bang_hint, is_hidden, plain_name,
    ruby_hint,
};

use crate::borrow;
use crate::builtins::{self, builtins};
use crate::changes;
use crate::methods::without_super;
use crate::names::{SELF, SUPER, has_debugger, names_in_lambdas};
use crate::parallel::{self, no_leaving};
use crate::purity;
use crate::types::{Mixed, Source, Unsupported, Wants, is_by_name, text, told, type_name};
use crate::{
    BinaryOp, Block, BlockId, ClassId, Classes, ConstId, Constant, End, EnumId, Enums, FieldId,
    FuncId, Function, FunctionType, Instr, InstrKind, ItemPart, Kept, Known, Literal, Misses,
    OuterVar, Package, ParamId, Params, Program, Region, RegionId, SpreadCall, Table, Ty, Types,
    UnaryOp, Var, VarId, missing_argument, rest_by_name,
};
use blocks::{BlockPlace, CallValue, GivenValue, Ready};
use classes::{
    AddedFields, ClassInfo, ClassRule, LetNeed, SetupInfo, list_tests, lower_class, lower_copies,
    lower_group, lower_setup, lower_test,
};
pub use console::{Added, Console, Opened};
pub use contracts::old_name;
use debugger::Point;
pub use debugger::Stopped;
pub use decorators::PARAM;
use decorators::{DecoratorInfo, Wrapped, only_calls};
use enums::EnumInfo;
use flow::{Changes, Flow, Key, place_of};
use generic::{Found, Infer, give_types, named_by};
use kernel::is_kernel;
use library::{TextId, is_library};
use macros::is_file;
pub use macros::{MacroProgram, lower_macros};
use marks::not_replaced;
use nil::Chain;
use on_error::OnError;
use raises::{Note, Raises, Thrown};
use scopes::{ARGS, BodyConst, Missing, Named, Scope, ScopeId, path_names};
pub use tables::UPDATE;
use tables::{no_assignment, not_a_value};
use type_names::{TypeNameId, TypeNameInfo};
use typing::{ConstCode, Late, LetCode};
use unpack::{is_group, slot_text, slot_texts};

const BUILTINS: &[&str] = &[
    "puts", "panic", "exit", "gets", "dbg", "loop", "marks", "debugger",
];

pub struct Lowered {
    /// The program or all errors found, in file order.
    pub program: Result<Program, Vec<Error>>,
    /// Warnings do not prevent the run.
    pub warnings: Vec<Error>,
    /// Type errors in file order. The interpreter could run the program anyway.
    pub type_errors: Vec<Error>,
    /// What gets in the way only of `dzyga build`.
    pub unsupported: Vec<Unsupported>,
    /// All `debugger` except those in tests, also where the program never comes.
    pub debuggers: Vec<Span>,
    /// What reads code typed at them. `None` if there are none or the program has errors.
    pub debug: Option<Console>,
    /// Places of expressions and of new variables with their types, only if somebody asked for
    /// them: `lower_seeing`. They are here for a program with errors too.
    pub seen: Vec<(Span, String)>,
}

impl Lowered {
    /// The program if it can be run: without type errors too.
    pub fn checked(self) -> Result<Program, Vec<Error>> {
        let program = self.program?;
        if self.type_errors.is_empty() {
            Ok(program)
        } else {
            Err(self.type_errors)
        }
    }
}

/// Lowers the tree that `dzyga_syntax::parse` gave.
pub fn lower(body: &[Expr]) -> Lowered {
    lower_as(&[body], Some(0), None, false)
}

/// The same program for running tests: commands of the file are checked, but only constants are
/// executed.
pub fn lower_tests(body: &[Expr]) -> Lowered {
    lower_as(&[body], Some(0), None, true)
}

/// The same for a file that the command reads.
pub fn lower_file_tests(tree: &Tree, sources: &Sources) -> Lowered {
    let trees = std::slice::from_ref(tree);
    lower_trees(trees, Some(0), Some((sources, None)), true)
}

/// Lowers all files of a project together. Only commands from `main` are executed, it is its number
/// in `trees`.
pub fn lower_files(trees: &[Tree], main: usize, sources: &Sources) -> Lowered {
    let main_name = &sources.file(trees[main].start).name;
    let project = Some((sources, Some(&**main_name)));
    lower_trees(trees, Some(main), project, false)
}

/// Lowers all files of a project for running tests. There is no file being run: commands are
/// checked in all of them, and the constants of each are computed like those of the other files.
pub fn lower_project_tests(trees: &[Tree], sources: &Sources) -> Lowered {
    lower_trees(trees, None, Some((sources, None)), true)
}

/// The same, and if the file number `file` has commands, it is checked like the one being run. A
/// file without them is not a program, so other files can have commands.
pub fn lower_project_check(trees: &[Tree], file: usize, sources: &Sources) -> Lowered {
    if trees[file].body.iter().all(is_declaration) {
        return lower_project_tests(trees, sources);
    }
    let name = &sources.file(trees[file].start).name;
    lower_trees(trees, Some(file), Some((sources, Some(&**name))), true)
}

/// The same as `lower_project_tests`, or as `lower_file_tests` if `is_project` is not set, together
/// with the types of all expressions. For an editor.
pub fn lower_seeing(trees: &[Tree], is_project: bool, sources: &Sources) -> Lowered {
    let new = || Context {
        seen: Some(Vec::new()),
        internals: internals(trees),
        ..Context::new(Rc::default())
    };
    let main = (!is_project && !trees.is_empty()).then_some(0);
    let project = Some((sources, None));
    lower_with(new, &bodies(trees), main, project, true)
}

/// Whether the language itself has a type or a module with this name.
pub fn is_builtin(name: &str) -> bool {
    classes::BUILTIN_TYPES.contains(&name)
        || library::find(name).is_some()
        || [
            "Log",
            "Events",
            "JSON",
            "File",
            "ARGS",
            config::ENV,
            config::DZYGA,
            kernel::KERNEL,
        ]
        .contains(&name)
}

fn bodies(trees: &[Tree]) -> Vec<&[Expr]> {
    trees.iter().map(|tree| &*tree.body).collect()
}

/// Where declarations with `internal` before them start in these files.
fn internals(trees: &[Tree]) -> HashSet<usize> {
    let all = trees.iter().flat_map(|tree| &tree.internals);
    all.copied().collect()
}

fn lower_trees(
    trees: &[Tree],
    main: Option<usize>,
    project: Option<(&Sources, Option<&str>)>,
    only_constants: bool,
) -> Lowered {
    let new = || Context {
        internals: internals(trees),
        ..Context::new(Rc::default())
    };
    lower_with(new, &bodies(trees), main, project, only_constants)
}

/// `project` is the files of the project and the name of the one being run, if there is one.
fn lower_as(
    files: &[&[Expr]],
    main: Option<usize>,
    project: Option<(&Sources, Option<&str>)>,
    only_constants: bool,
) -> Lowered {
    let new = || Context::new(Rc::default());
    lower_with(new, files, main, project, only_constants)
}

fn lower_with(
    new: impl Fn() -> Context,
    files: &[&[Expr]],
    main: Option<usize>,
    project: Option<(&Sources, Option<&str>)>,
    only_constants: bool,
) -> Lowered {
    let (mut cx, program) = with_library(new, files, main, project, only_constants);
    let warnings = std::mem::take(&mut cx.warnings);
    let type_errors = cx.take_type_errors();
    let unsupported = std::mem::take(&mut cx.unsupported);
    let debuggers = std::mem::take(&mut cx.debuggers);
    let seen = cx.seen_types();
    let debug = match &program {
        Ok(program) if type_errors.is_empty() && !cx.points.is_empty() => {
            Some(Console::of(cx, program.clone()))
        }
        _ => None,
    };
    Lowered {
        program,
        warnings,
        type_errors,
        unsupported,
        debuggers,
        debug,
        seen,
    }
}

/// Takes from the library everything the program names.
fn with_library(
    new: impl Fn() -> Context,
    files: &[&[Expr]],
    main: Option<usize>,
    project: Option<(&Sources, Option<&str>)>,
    only_constants: bool,
) -> (Context, Result<Program, Vec<Error>>) {
    let mut texts = Vec::new();
    let shared = shared::unfold(files, project.map(|(sources, _)| sources));
    let unfolded: Vec<&[Expr]> = shared.files.iter().map(Vec::as_slice).collect();
    let files = if unfolded.is_empty() {
        files
    } else {
        &unfolded
    };
    let patched = patches::merge(files).unwrap_or_default();
    let bodies: Vec<&[Expr]> = patched.files.iter().map(Vec::as_slice).collect();
    let files = if bodies.is_empty() { files } else { &bodies };
    let merged = extensions::merge(files).unwrap_or_default();
    let bodies: Vec<&[Expr]> = merged.files.iter().map(Vec::as_slice).collect();
    let files = if bodies.is_empty() { files } else { &bodies };
    let new = || {
        let mut cx = new();
        cx.outside_text.clone_from(&merged.outside);
        cx.originals.clone_from(&patched.originals);
        if let Some((sources, _)) = project {
            cx.files = sources.files().iter().map(|file| file.start).collect();
            cx.file_spins = sources.files().iter().map(|file| file.home()).collect();
            cx.spins.clone_from(&sources.spins);
            cx.spin_uses.clone_from(&sources.uses);
            cx.macros.clone_from(&sources.macros);
            cx.note_expanded(sources);
        }
        cx.note_shared(&shared);
        cx
    };
    let named = type_names::unfold(new, files).unwrap_or_default();
    let bodies: Vec<&[Expr]> = named.files.iter().map(Vec::as_slice).collect();
    let files = if bodies.is_empty() { files } else { &bodies };
    loop {
        let mut cx = new();
        cx.wrong_names.clone_from(&named.wrong);
        cx.errors.extend(named.errors.iter().cloned());
        let program = lower_in(&mut cx, files, &texts, main, project, only_constants);
        let wanted = cx.wanted.take();
        if wanted.is_empty() {
            return (cx, program);
        }
        texts.extend(wanted);
    }
}

/// `library` is the numbers of its texts.
fn lower_in(
    cx: &mut Context,
    files: &[&[Expr]],
    library: &[TextId],
    main: Option<usize>,
    project: Option<(&Sources, Option<&str>)>,
    only_constants: bool,
) -> Result<Program, Vec<Error>> {
    if let Some((sources, main_name)) = project {
        cx.environments.clone_from(&sources.environments);
        let dynamic = sources.files().iter().filter(|file| file.dynamic.is_some());
        cx.dynamic = dynamic.map(|file| file.start).collect();
        if let Some(main_name) = main_name {
            let others = files.iter().enumerate().filter(|(id, _)| Some(*id) != main);
            for (_, body) in others {
                cx.check_no_commands(body, main_name);
            }
        }
    }
    let items = cx.collect(files, library, main, Program::FIRST_OWN);
    cx.check_exposed(&items);
    cx.declare_factories();
    if let Some((sources, _)) = project {
        cx.name_other_places(sources);
    }

    // When no file is being run, commands of all files go to the main function but are skipped.
    let skipped = if main.is_none() { files } else { &[] };
    let body = main.map_or(&[][..], |main| files[main]);
    let others = std::mem::take(&mut cx.other_constants);
    let mut main = Builder::new(cx, Place::File, Owner::FILE, Program::MAIN, body);
    // Reading a constant without a value calls its function by itself.
    for constant in others {
        if let Some(id) = constant.single {
            if !only_constants && !main.cx.is_child(id) {
                main.start_single(id, constant.span);
            }
            continue;
        }
        let read = InstrKind::Const(constant.id);
        main.emit(InstrKind::Place(Box::new(read)), constant.span);
    }
    if !only_constants && main.cx.has_root_outside() {
        main.start_root();
    }
    for statement in body {
        if only_constants {
            main.only_constant(statement);
        } else {
            main.statement(statement);
        }
    }
    for body in skipped {
        main.skipped_file(body);
    }
    let nil = main.emit(InstrKind::Nil, end_of(body));
    main.end(End::Return(nil));
    let mut main = main.finish("<main>".into(), 0);
    main.result = Ty::Nil;
    let mut functions = vec![main];
    functions.extend(builtins());
    let mut tests = Vec::new();
    lower_items(cx, items, &mut functions, &mut tests);
    let configs = cx.lower_configs();
    cx.check_exposed_constants();
    cx.check()?;
    #[cfg(debug_assertions)]
    cx.no_unknown_types(&functions, 0);
    let program = Program {
        functions,
        classes: cx.classes_with_lets(),
        enums: cx.program_enums(),
        constants: cx.constants.clone(),
        configs,
        types: cx.types.clone(),
        tests,
        before_worker: cx.before_worker(),
        root: cx.root(),
        on_error: cx.on_error.map(|known| known.func),
        misses: cx.miss_classes(),
        code_errors: cx.code_errors(),
        duration: cx.known_library_class(library::DURATION),
        is_checked: cx.dynamic.is_empty() && cx.type_errors.is_empty(),
        has_boundary: !cx.dynamic.is_empty() && cx.type_errors.is_empty(),
        created: Default::default(),
        tracked: Default::default(),
    };
    cx.check_changes(&program, 0);
    Ok(program)
}

/// The functions of `std/methods.dzg` and their blocks. It is a dynamic file on its own: the program
/// does not see its names. With `types` it is an ordinary file, its types go there.
pub fn lower_library(body: &[Expr], types: Option<Rc<Types>>) -> Vec<Function> {
    let is_dynamic = types.is_none();
    let mut cx = Context::new(types.unwrap_or_default());
    cx.files = vec![0];
    cx.dynamic.extend(is_dynamic.then_some(0));
    let items = cx.collect(&[body], &[], None, Program::FIRST_METHOD);
    // Nobody runs this one, it only holds its place.
    let mut main = Builder::new(&mut cx, Place::File, Owner::FILE, Program::MAIN, &[]);
    let nil = main.emit(InstrKind::Nil, end_of(body));
    main.end(End::Return(nil));
    let mut functions = vec![main.finish("<main>".into(), 0)];
    functions.extend(builtins::own());
    lower_items(&mut cx, items, &mut functions, &mut Vec::new());
    assert_eq!(cx.check(), Ok(()), "the library is written without errors");
    functions.split_off(Program::FIRST_METHOD)
}

/// Adds the functions of everything `collect` gathered, and after them the block bodies.
fn lower_items(
    cx: &mut Context,
    items: Vec<Item>,
    functions: &mut Vec<Function>,
    tests: &mut Vec<crate::Test>,
) {
    cx.lower_factories();
    cx.check_decorators();
    cx.check_matchers();
    *tests = list_tests(cx, &items);
    for item in items {
        match item {
            Item::Def(scope, def) => {
                let owner = Owner::scope(cx, scope);
                lower_def(cx, def, owner, functions);
            }
            // The wrong parent has been reported, and without it every name from there would be an
            // error.
            Item::Class(id, _) if cx.classes[id].broken => {}
            Item::Const(scope, ..) if cx.in_broken(scope) => {}
            // The commands of this file have been reported, and their variables may be in the value
            // too.
            Item::Const(Scope::FILE, _, _, value) if cx.has_commands(value.span) => {}
            Item::Enum(id, declared) => cx.check_enum_types(id, declared),
            Item::Class(id, class) => {
                let errors = cx.errors.len() + cx.type_errors.len();
                lower_class(cx, id, class, functions);
                if class.kind == ClassKind::Mixin && cx.errors.len() + cx.type_errors.len() > errors
                {
                    cx.wrong_mixins.insert(id);
                }
            }
            Item::Const(scope, id, ty, value) => {
                let ready = cx.ready_constants.remove(&id);
                let func = functions.len();
                functions.push(ready.unwrap_or_else(|| {
                    let owner = Owner::scope(cx, scope);
                    lower_constant(cx, owner, func, id, ty, value)
                }));
            }
            Item::Test(func, test, _) => lower_test(cx, func, test, None, functions),
            Item::Setup(setup) => lower_setup(cx, setup, functions),
            Item::Group(id, group) => lower_group(cx, id, group, functions),
            Item::OnError(_, def) => on_error::lower_error_code(cx, def, functions),
            Item::TypeName(id, one) => cx.check_full_type(id, one),
            Item::OwnClass(_) | Item::Table(..) | Item::Supervisor(..) => {}
        }
    }
    cx.check_let_needs();
    lower_copies(cx, functions);
    cx.type_errors.append(&mut cx.let_errors);
    cx.check_keys();
    // Without errors the numbers given out in advance match the places of functions in the list.
    debug_assert!(!cx.errors.is_empty() || functions.len() == cx.first_block);
    let blocks = std::mem::take(&mut cx.blocks);
    functions.extend(
        blocks
            .into_iter()
            .map(|b| b.expect("the block body is ready")),
    );
}

/// The function that computes a constant.
fn lower_constant(
    cx: &mut Context,
    owner: Owner,
    func: FuncId,
    id: ConstId,
    ty: Option<&Type>,
    value: &Expr,
) -> Function {
    let code = std::slice::from_ref(value);
    let mut function = Builder::new(cx, Place::Value, owner, func, code);
    if let Some(span) = function.cx.constants[id].span {
        let vars = function.cx.vars_around.remove(&span.start);
        function.file_vars = vars.unwrap_or_default();
    }
    let hint = function.hint(ty);
    let place = value.span;
    let value = function.constant_value(value, hint);
    let constant = &function.cx.constants[id];
    let name = constant.name.clone();
    if let (Some(_), Some(span)) = (constant.func, constant.span) {
        // A type that is not written is known from the first read.
        if ty.is_some() {
            function.constant_type(id, ty, value, place);
        } else {
            function.check_constant(id, value, place);
        }
        function.emit(InstrKind::SetConst(id, value), span);
    } else {
        function.constant_type(id, ty, value, place);
    }
    let ty = function.cx.constants[id].ty;
    function.end(End::Return(value));
    let mut function = function.finish(name, 0);
    function.result = ty;
    cx.results.insert(func, ty);
    function
}

/// The written type and the value of the constant whose assignment stands in this place.
fn assignment(body: &[Expr], place: Span) -> Option<(Option<&Type>, &Expr)> {
    body.iter().find_map(|expr| match &expr.kind {
        ExprKind::Assign { ty, value, .. } if expr.span == place => Some((ty.as_deref(), &**value)),
        ExprKind::Module(module) => assignment(&module.body, place),
        ExprKind::Class(class) => assignment(&class.items, place),
        _ => None,
    })
}

/// What IR functions are made from.
enum Item<'a> {
    /// A function of a file or a module.
    Def(ScopeId, &'a Def),
    Class(ClassId, &'a Class),
    /// An `enum` has no functions of its own.
    Enum(EnumId, &'a Enum),
    /// A constant with its own function: from the body of a module or a class, and any one from a
    /// file that was not run. Its type and value.
    Const(ScopeId, ConstId, Option<&'a Type>, &'a Expr),
    /// `test`, the number of its function and the place from this word to `end`.
    Test(FuncId, &'a Test, Span),
    /// `describe` or `context`. The groups inside go after it.
    Group(ClassId, &'a Group),
    /// The hidden class of one test, see `collect_test_classes`.
    OwnClass(&'a Class),
    Setup(&'a TestSetup),
    /// A shared table has no code, only types.
    Table(ScopeId, ConstId, &'a SharedTable),
    /// Whether it is in the file being run, and the functions of its `on_error`.
    Supervisor(&'a Supervisor, bool, Vec<FuncId>),
    /// The code of `on_error` and the number of its function.
    OnError(FuncId, &'a Def),
    /// `type Rows = Array(Int)`: it has no code.
    TypeName(TypeNameId, &'a TypeName),
}

impl<'a> Item<'a> {
    /// The text of the class, if this is one.
    fn class_text(&self) -> Option<&'a Class> {
        match self {
            Self::Class(_, class) | Self::OwnClass(class) => Some(class),
            Self::Group(_, group) => Some(&group.class),
            Self::Def(..)
            | Self::Enum(..)
            | Self::Const(..)
            | Self::Table(..)
            | Self::Supervisor(..)
            | Self::OnError(..)
            | Self::Test(..)
            | Self::Setup(_)
            | Self::TypeName(..) => None,
        }
    }
}

/// Where the code is written.
#[derive(Clone, Copy)]
struct Owner {
    /// The body the name lookup starts from.
    scope: ScopeId,
    /// The class in whose text the code is written. For a class nested in another it is itself.
    class: Option<ClassId>,
    /// Whether there is an object: there is none in `def self.` and in a constant value.
    object: bool,
}

impl Owner {
    const FILE: Self = Self {
        scope: Scope::FILE,
        class: None,
        object: false,
    };

    /// Code without an object right in this body.
    fn scope(cx: &Context, scope: ScopeId) -> Self {
        Self {
            scope,
            class: cx.scopes[scope].class,
            object: false,
        }
    }
}

/// If the code has an object, the first parameter of the function is `self`.
fn lower_def(cx: &mut Context, def: &Def, owner: Owner, functions: &mut Vec<Function>) {
    lower_method(cx, def, owner, false, functions);
}

/// `abstract def` has no body, and nobody calls its function.
fn lower_method(
    cx: &mut Context,
    def: &Def,
    owner: Owner,
    is_abstract: bool,
    functions: &mut Vec<Function>,
) {
    let scope = &cx.scopes[owner.scope].name;
    let full_name = match owner.class {
        _ if owner.scope == Scope::FILE => def.name.clone(),
        Some(_) if !owner.object => format!("{scope}.self.{}", def.name),
        _ => format!("{scope}.{}", def.name),
    };
    let own = owner.hidden_params(cx, def);
    let params: Vec<_> = def.params.iter().filter(|p| !p.block).collect();
    let around = cx.visible.len();
    let forall = cx.forall.get(&functions.len()).cloned();
    cx.visible
        .extend(forall.iter().flat_map(|params| params.iter()));
    let first = functions.len();
    let mut marked = Vec::new();
    // After an error the numbers can be wrong, and then nothing is known about this method.
    if cx.decorated.contains_key(&first) {
        if !def.contracts.is_empty() {
            contracts::lower_contracts(cx, def, owner, first, &full_name, functions);
        }
        // A mark is not around the method: its function stands after the body.
        for (number, decorated) in def.decorators.iter().enumerate() {
            if cx.is_mark(owner.scope, decorated) {
                marked.push(number);
            } else {
                decorators::lower_wrapper(cx, def, number, owner, first, &full_name, functions);
            }
        }
    }
    let mut function = Builder::with_params(cx, def, owner, functions.len(), &params, &def.body);
    if let Some(block) = def.params.iter().find(|p| p.block) {
        let kind = LocalKind::Block {
            ty: function.cx.block_type(owner.scope, block.ty.as_ref()),
            in_lambda: false,
        };
        let name = block.name.clone();
        function.f.locals.push(Local { name, kind });
    }
    function.keep_params();
    function.f.passes = function.cx.def_misses(owner.scope, def);
    function.check_signature(def);
    if owner.scope != Scope::FILE {
        function.check_first_call(def);
    }
    // The body can be empty, then the error is about the function itself.
    let end = def.body.last().map_or(def.name_span, |last| last.span);
    let result = if is_abstract {
        let text = InstrKind::Str(format!("`{}` has no body", def.name).into());
        let text = function.emit(text, end);
        function.emit(InstrKind::Panic(text), end)
    } else if let Some(word) = def.rust() {
        function.rust_call(def, word)
    } else if def.result.is_some() {
        let hint = function.hint(def.result.as_ref());
        let result = function.tail(&def.body, hint, end);
        function.expect_result(def, result, end);
        result
    } else {
        for statement in &def.body {
            function.statement(statement);
        }
        function.emit(InstrKind::Nil, end)
    };
    function.end(End::Return(result));
    // An error that leaves `on_start` or `on_stop` is a fall of the actor.
    if !is_abstract && !function.is_hook(def) && !is_hidden(plain_name(&def.name)) {
        function.check_declared(def);
    }
    let mut function = function.finish(full_name.clone(), own + params.len());
    function.is_dynamic = cx.is_dynamic(def.name_span);
    sign(cx, def, owner, first, &mut function);
    functions.push(function);
    for number in marked {
        marks::lower_mark(cx, def, number, owner, first, &full_name, functions);
    }

    // A default value is a separate function of the previous parameters.
    for (i, param) in params.iter().enumerate() {
        let Some(default) = &param.default else {
            continue;
        };
        let code = std::slice::from_ref(default);
        let id = functions.len();
        let mut function = Builder::with_params(cx, def, owner, id, &params[..i], code);
        function.in_param = true;
        for param in &params[..i] {
            let ty = function.cx.param_type(owner.scope, param);
            function.set_declared(&param.name, ty);
        }
        let hint = function.hint(param.ty.as_ref());
        let value = function.value_as(default, hint);
        let ty = function.cx.param_type(owner.scope, param);
        function.expect(ty, value, default.span);
        function.end(End::Return(value));
        function.check_no_errors("but no error can leave the default value of a parameter");
        let mut function = function.finish(format!("{full_name}.{}", param.name), own + i);
        function.result = ty;
        function.is_default = true;
        function.forall = forall.clone().unwrap_or_default();
        function.kept = param.borrow.map_or(Kept::Always, Kept::Borrowed);
        function.borrows = borrows(&params[..i], own);
        functions.push(function);
    }
    cx.visible.truncate(around);
}

/// What the function takes and gives by the first line of `def`. `first` is the number by which the
/// method is called.
fn sign(cx: &Context, def: &Def, owner: Owner, first: FuncId, function: &mut Function) {
    let own = owner.hidden_params(cx, def);
    let params: Vec<_> = def.params.iter().filter(|p| !p.block).collect();
    function.place = Some(def.name_span);
    function.borrows = borrows(&params, own);
    let block = def.params.iter().find(|p| p.block);
    let block_type = block.and_then(|p| cx.block_type(owner.scope, p.ty.as_ref()));
    function.block_params = block_type.as_ref().map(|ty| ty.params.len());
    function.block = block_type.map(|ty| cx.types.function_of(&ty));
    function.rest = params.iter().position(|p| p.rest).map(|rest| own + rest);
    function.forall = cx.forall.get(&first).cloned().unwrap_or_default();
    function.result = cx.result_type(owner.scope, def);
    function.leaves = cx.lambda_raises(owner.scope, &def.raises);
    function.passes = cx.def_misses(owner.scope, def);
    if def.result.is_none() {
        function.kept = Kept::Never;
    }
}

/// `first` is the variable of the first of these parameters.
fn borrows(params: &[&Param], first: VarId) -> Vec<(VarId, Borrow)> {
    let params = params.iter().enumerate();
    let borrows = params.filter_map(|(i, param)| Some((first + i, param.borrow?)));
    borrows.collect()
}

/// What is known about the whole program.
#[derive(Default)]
struct Context {
    /// Names of the functions and methods that have a parameter with `borrow`.
    lending: HashSet<String>,
    /// The classes of each `stub` by its place: of one call and of the value.
    stubs: HashMap<usize, (ClassId, ClassId)>,
    factories: classes::factories::Factories,
    type_errors: Vec<Error>,
    unsupported: Vec<Unsupported>,
    /// Places with `debugger` by their numbers.
    points: Vec<Rc<Point>>,
    /// See `Lowered::debuggers`.
    debuggers: Vec<Span>,
    /// See `Lowered::seen`. `None` if nobody needs it.
    seen: Option<Vec<(Span, Ty)>>,
    /// Constants whose types depend on themselves.
    circles: Vec<Error>,
    /// Where dynamic files start.
    dynamic: HashSet<usize>,
    /// This is the code of macros.
    in_macro: bool,
    /// What constants without a known type are made from.
    constant_code: HashMap<ConstId, Rc<ConstCode>>,
    /// Constants whose types are being found now.
    finding: Vec<Late>,
    /// The same when there are too many of them for the stack, see `find_constant_type`.
    waiting: Vec<Late>,
    deeper: Option<Late>,
    /// `let` of test groups, each one where it first appears.
    lets: HashMap<(ClassId, FieldId), LetCode>,
    /// `let` that stand for `abstract def` of a mixin.
    let_needs: Vec<LetNeed>,
    /// Tests with a wrong one: mixins do not fit them.
    wrong_lets: HashSet<ClassId>,
    matchers: HashMap<String, Rc<Matcher>>,
    /// The texts of `shared_examples`.
    sets: Vec<Span>,
    /// The group around each group and each test with its own class.
    outer_groups: HashMap<ClassId, ClassId>,
    /// The groups from `it_behaves_like` and the name after this word.
    included: HashMap<ClassId, Span>,
    /// See `Unfolded::places`.
    places: HashMap<usize, String>,
    /// Errors in code that is lowered several times.
    told_once: HashSet<(usize, String)>,
    /// Types from `abstract def` for `let` from dynamic files.
    needed_lets: HashMap<(ClassId, FieldId), Ty>,
    /// What is wrong with them, told after the copies of mixins are ready.
    let_errors: Vec<Error>,
    /// `before`, `after` and `around` of `test_setup` in its hidden mixins.
    hooks: HashMap<ClassId, Rc<Vec<GroupItemKind>>>,
    /// The tags that are written for a group or a test with a hidden class.
    own_tags: HashMap<ClassId, Vec<String>>,
    /// Hidden classes of single tests by the numbers of their functions.
    test_classes: HashMap<FuncId, ClassId>,
    /// `T` and other names of types that are visible in the declaration we are in.
    visible: Vec<ParamId>,
    /// `forall T` of functions by their numbers.
    forall: HashMap<FuncId, Params>,
    /// Which `T` are keys of `Hash` or values of `Set` somewhere.
    key_params: HashSet<ParamId>,
    /// `T` with a parameter `Type(T)`: while the program runs its type is known.
    typed_params: HashSet<ParamId>,
    /// Which `T` are read from JSON somewhere.
    json_params: HashSet<ParamId>,
    /// Types that were given instead of `T`, with their places.
    given: Vec<(ParamId, Ty, Span)>,
    /// Types of results of functions with a written signature.
    results: HashMap<FuncId, Ty>,
    /// What each function can raise.
    raises: HashMap<FuncId, Raises>,
    /// Classes from dynamic files: we do not know what their fields do.
    dynamic_classes: HashSet<ClassId>,
    /// Variables with errors after `rescue`.
    notes: HashMap<Key, Note>,
    /// Bodies with names, the first one is the file itself.
    scopes: Vec<Rc<Scope>>,
    classes: Table<Rc<ClassInfo>>,
    /// The same as it will be in the program: types of structs are looked up here.
    described: Rc<Classes>,
    described_enums: Rc<Enums>,
    /// The same as ordinary files see it: what comes from a dynamic file is `Dynamic`.
    outside: Rc<Classes>,
    outside_enums: Rc<Enums>,
    enums: Table<Rc<EnumInfo>>,
    constants: Vec<Constant>,
    type_names: Vec<Rc<TypeNameInfo>>,
    /// Places of second names whose full types are wrong.
    wrong_names: HashSet<usize>,
    /// The second name whose full type is being checked.
    naming: Option<Rc<str>>,
    /// `supervisor Root`, if it is declared.
    root: Option<supervisors::Declared>,
    configs: Vec<config::ConfigInfo>,
    /// Names for `on` in `config`.
    environments: Vec<String>,
    /// We are in the value of a constant.
    in_constant: bool,
    /// Types of arrays seen so far.
    types: Rc<Types>,
    /// The console appends to the program: any class may get a subclass later.
    in_console: bool,
    /// Where the current console input starts. Zero until there were inputs.
    input: usize,
    /// Texts of classes from earlier inputs by number, without bodies: subclasses are checked
    /// against them.
    old_classes: Vec<Rc<Class>>,
    /// Texts of all mixins: their code is lowered for each type that has them.
    mixins: HashMap<ClassId, Rc<Class>>,
    /// Mixins whose errors have already been reported.
    wrong_mixins: HashSet<ClassId>,
    /// Set while classes are being described.
    family: classes::Family,
    /// From the copy of a mixin whose code is being lowered.
    wide_supers: Vec<classes::WideSuper>,
    /// Copies of mixins in the lines of ancestors whose code is not lowered yet.
    copies: Vec<ClassId>,
    /// Starts of the program files. Empty if there is only one.
    files: Vec<usize>,
    /// The spin of each of these files.
    file_spins: Vec<Option<usize>>,
    spins: Vec<Spin>,
    /// Numbers of the spins that the project itself names in its `Spinfile`.
    spin_uses: Vec<usize>,
    /// The macros of modules, for advice: calls of them are already expanded.
    macros: Vec<ModuleMacro>,
    /// Bodies with the names that code of each spin sees: its own module and the modules of the
    /// spins it needs. They stand where a file of the project has `Scope::FILE`.
    spin_scopes: Vec<ScopeId>,
    /// Where declarations with `internal` before them start.
    internals: HashSet<usize>,
    /// Types and modules with `internal` before them.
    closed: HashSet<Named>,
    /// Public constants whose types are not known yet.
    exposed: Vec<internal::Exposed>,
    /// Numbers of texts that are the same file as another one.
    same_files: HashMap<usize, usize>,
    /// The texts of the library that are already here, and the ones the program needs too.
    library: Vec<TextId>,
    wanted: RefCell<Vec<TextId>>,
    /// The only `test_setup`.
    setup: Option<SetupInfo>,
    on_error: Option<OnError>,
    /// Signatures of the code of `on_error` until its types are known.
    error_codes: HashMap<FuncId, Rc<Signature>>,
    /// Decorators by the module or the file and the name.
    decorators: HashMap<(ScopeId, String), Rc<DecoratorInfo>>,
    /// How many functions stand around the method and its signature, by the number of the outer one.
    decorated: HashMap<FuncId, (usize, Signature)>,
    /// The hidden classes of all `extend`s.
    extensions: Vec<ClassId>,
    /// The same by the place of the word `extend`.
    extends_at: HashMap<usize, ClassId>,
    /// `use` lines: the file, the name and its place.
    uses: Vec<(usize, String, Span)>,
    /// Methods and mixins that an `extend` adds to a class or a struct, by their places: where the
    /// `extend` is.
    outside_text: HashMap<usize, usize>,
    /// Methods from patches by the places of their names, and the names of the ones that they stand
    /// instead of.
    originals: HashMap<usize, String>,
    /// Where the first input of the console starts.
    first_input: Option<usize>,
    /// Whether we are collecting names from the file being run.
    in_main: bool,
    /// Constants of the other files in the order they are computed.
    other_constants: Vec<BodyConst>,
    /// The number of the error about a repeated name and the place in another file that already has
    /// this name.
    other_places: Vec<(usize, Span)>,
    /// Numbers of the other files that have commands: this is an error.
    with_commands: HashSet<usize>,
    /// Numbers of files with their own `assert_raises` function or method.
    own_checks: HashSet<usize>,
    /// Constants from bodies that are not yet assigned to the commands of the file.
    body_constants: Vec<BodyConst>,
    /// Where a `module` or a `class` starts in the file and which constants it has.
    constants_at: HashMap<usize, Vec<BodyConst>>,
    /// Functions of these constants: the commands below need their types.
    ready_constants: HashMap<ConstId, Function>,
    /// Where a constant of the file starts that is computed for the project tests, and which
    /// variables of this file stand above it.
    vars_around: HashMap<usize, Vec<String>>,
    errors: Vec<Error>,
    warnings: Vec<Error>,
    /// Conditions that must change nothing and the start of the error: after `if` in `in` branches
    /// and in contracts.
    conditions: Vec<(Span, Rc<str>)>,
    /// Fields in patterns: getters read them.
    getters: Vec<Span>,
    /// Bodies of language blocks and lambdas. `None` while a body is still being lowered.
    blocks: Vec<Option<Function>>,
    /// The number of the first of them: they go after all functions.
    first_block: FuncId,
    /// Blocks that never run: they are written after `exit` or `panic`.
    dead_blocks: HashSet<FuncId>,
}

/// Type hints appear here when all names are known, see `fill_hints`.
#[derive(Clone)]
pub struct Signature {
    id: FuncId,
    params: Vec<ParamInfo>,
    /// What the written type says, `Unknown` without it.
    result: Ty,
    /// The type of the call, `nil` without a written type.
    gives: Ty,
    /// `T` in `forall T`.
    forall: Params,
    /// The type of `self`, if it is a method from an `extend`: it can tell what `T` is.
    on: Option<Ty>,
    /// Set for a function with `&block`.
    block: Option<Option<Rc<FunctionType>>>,
    /// Its name in `&block`.
    block_name: Option<Rc<str>>,
    /// Whether it is written in a dynamic file.
    is_dynamic: bool,
    /// Whether it is what an ordinary file sees of such a function: any argument fits.
    is_loose: bool,
    /// See `Method::internal`.
    internal: Option<Package>,
}

#[derive(Clone)]
struct ParamInfo {
    name: String,
    /// For `*parts` it is the type of an element.
    ty: Ty,
    default: Option<FuncId>,
    borrow: Option<Borrow>,
    /// `*parts`
    rest: bool,
}

impl Signature {
    /// The same with `args` instead of `params`.
    fn with(&self, types: &Types, params: &[ParamId], args: &[Ty]) -> Self {
        let ty = |ty: Ty| types.replace(ty, params, args);
        let own = self.params.iter().map(|param| ParamInfo {
            ty: ty(param.ty),
            ..param.clone()
        });
        let block = self.block.as_ref().map(|block| {
            let block = block.as_ref()?;
            let params = block.params.iter().map(|param| ty(*param)).collect();
            Some(Rc::new(FunctionType {
                params,
                result: ty(block.result),
                raises: block.raises.clone(),
            }))
        });
        Self {
            id: self.id,
            params: own.collect(),
            result: ty(self.result),
            gives: ty(self.gives),
            forall: self.forall.clone(),
            on: self.on,
            block,
            block_name: self.block_name.clone(),
            is_dynamic: self.is_dynamic,
            is_loose: self.is_loose,
            internal: self.internal.clone(),
        }
    }
}

impl Context {
    fn new(types: Rc<Types>) -> Self {
        Self {
            classes: Table::new(Vec::new(), types.clone()),
            enums: Table::new(Vec::new(), types.clone()),
            types,
            environments: Spinfile::default().environments,
            ..Self::default()
        }
    }

    /// Collects functions, classes and constants: they can be used above their description too.
    fn collect<'a>(
        &mut self,
        files: &[&'a [Expr]],
        library: &[TextId],
        main: Option<usize>,
        mut next_id: FuncId,
    ) -> Vec<Item<'a>> {
        let mut items = self.collect_names(files, library, main, &mut next_id);
        self.collect_test_classes(&mut items, &mut next_id);
        self.finish_collect(&items, next_id);
        items
    }

    /// Only who declared what.
    fn collect_names<'a>(
        &mut self,
        files: &[&'a [Expr]],
        library: &[TextId],
        main: Option<usize>,
        next_id: &mut FuncId,
    ) -> Vec<Item<'a>> {
        self.scopes.push(Rc::new(Scope::new(None, None, "".into())));
        self.collect_spins();
        let args = self.array_of(Ty::Text);
        self.constants.push(Constant {
            name: ARGS.into(),
            span: None,
            func: None,
            ty: args,
            is_shared: false,
        });
        let mut items = Vec::new();
        for (file, body) in files.iter().enumerate() {
            self.in_main = Some(file) == main;
            if !self.in_main {
                let first = body.first();
                let scope = first.map_or(Scope::FILE, |first| self.top_at(first.span));
                self.collect_body(scope, body, &mut items, next_id);
                self.other_constants.append(&mut self.body_constants);
                continue;
            }
            self.collect_main(body, &mut items, next_id);
        }
        self.link_spins();
        self.collect_library(library, &mut items, next_id);
        items
    }

    /// Names of the file being run: its constants are computed in their places.
    fn collect_main<'a>(
        &mut self,
        body: &'a [Expr],
        items: &mut Vec<Item<'a>>,
        next_id: &mut FuncId,
    ) {
        for statement in body {
            let one = std::slice::from_ref(statement);
            self.collect_body(Scope::FILE, one, items, next_id);
            let constants = std::mem::take(&mut self.body_constants);
            self.constants_at.insert(statement.span.start, constants);
        }
    }

    /// When all names are known. `next_id` is the number of the first block body.
    fn finish_collect(&mut self, items: &[Item], mut next_id: FuncId) {
        self.inherit(items, &mut next_id);
        self.check_nested_structs(items);
        self.described = Rc::new(self.program_classes());
        self.described_enums = Rc::new(self.program_enums());
        self.describe_outside();
        self.find_table_types(items);
        self.find_supervised(items);
        self.want_misses();
        self.want_errors();
        self.first_block = next_id;
    }

    /// The classes from this number as they are in the program.
    fn describe_classes(&self, first: ClassId) -> impl Iterator<Item = crate::Class> {
        let classes = self.classes.iter().skip(first);
        classes.map(|class| class.describe(&self.types))
    }

    fn program_classes(&self) -> Classes {
        Table::new(self.describe_classes(0).collect(), self.types.clone())
    }

    /// The same when types of `let` are known.
    fn classes_with_lets(&self) -> Classes {
        let mut classes: Vec<crate::Class> = self.describe_classes(0).collect();
        for (id, class) in classes.iter_mut().enumerate() {
            for (place, field) in class.fields.iter_mut().enumerate() {
                if field.is_let {
                    field.ty = self.final_let(id, place);
                }
            }
        }
        Table::new(classes, self.types.clone())
    }

    fn program_enums(&self) -> Enums {
        let enums = self.enums.iter().map(|info| info.about.clone());
        Table::new(enums.collect(), self.types.clone())
    }

    /// Errors in file order, if there are any. Puts warnings in order too.
    fn check(&mut self) -> Result<(), Vec<Error>> {
        self.warnings.sort_by_key(|warning| warning.span.start);
        // The body of `finally` is lowered several times.
        self.warnings.dedup();
        if self.errors.is_empty() {
            return Ok(());
        }
        self.errors.sort_by_key(|error| error.span.start);
        Err(std::mem::take(&mut self.errors))
    }

    /// Changes of structs that would be lost, in the functions from this number.
    fn check_changes(&mut self, program: &Program, first: FuncId) {
        let changing = changes::changing(program);
        for id in first..program.functions.len() {
            for error in changes::check(program, id, &changing) {
                self.type_error(error.span, error.message);
            }
        }
        for error in borrow::check(program, first, &changing) {
            self.type_error(error.span, error.message);
        }
        for error in parallel::check(program, first, &changing) {
            self.type_error(error.span, error.message);
        }
        for error in purity::check(program, first, &self.conditions, &self.getters) {
            self.type_error(error.span, error.message);
        }
        for error in purity::check_updates(program, first) {
            self.type_error(error.span, error.message);
        }
    }

    /// The code of a function is ready: remembers the types of these variables.
    fn see(&mut self, seen: Vec<(Span, VarId)>, vars: &[Var]) {
        if let Some(all) = &mut self.seen {
            all.extend(seen.into_iter().map(|(span, id)| (span, vars[id].ty)));
        }
    }

    /// What the program has in its files, without places whose types are not known.
    fn seen_types(&mut self) -> Vec<(Span, String)> {
        let seen = self.seen.take().unwrap_or_default();
        let seen = seen
            .into_iter()
            .filter(|(span, ty)| ty.is_known() && !is_library(*span));
        let name = |ty| type_name(&self.described, &self.described_enums, &self.types, ty);
        seen.map(|(span, ty)| (span, name(ty))).collect()
    }

    /// Type errors in file order.
    fn take_type_errors(&mut self) -> Vec<Error> {
        let mut errors = std::mem::take(&mut self.type_errors);
        for circle in std::mem::take(&mut self.circles) {
            self.type_error(circle.span, circle.message);
        }
        errors.append(&mut self.type_errors);
        errors.sort_by_key(|error| (error.span.start, error.span.end));
        errors.dedup();
        errors
    }

    /// The advice about a macro of some module with this name.
    fn macro_advice(&self, name: &str, span: Span) -> String {
        let spin = self.spin_at(span);
        let top = &self.scopes[self.top_at(span)];
        let mut known = self.macros.iter();
        let found = known.find(|known| {
            let is_seen = top.own(&known.module[0]).is_some();
            known.name == name && is_seen && (!known.is_internal || known.spin == spin)
        });
        found.map_or(String::new(), |found| macro_advice(&found.module, name))
    }

    /// The text after macros is the same file, and so is an example from its comment.
    fn note_expanded(&mut self, sources: &Sources) {
        for (number, file) in sources.files().iter().enumerate() {
            if let Some(expansion) = &file.expansion {
                let origin = Span {
                    start: expansion.origin,
                    end: expansion.origin,
                };
                let origin = self.file(origin);
                self.same_files.insert(number + 1, origin);
            }
        }
    }

    /// The number of the file this place is in.
    fn file(&self, span: Span) -> usize {
        if is_library(span) {
            return usize::MAX;
        }
        let file = self.files.partition_point(|start| *start <= span.start);
        self.same_files.get(&file).copied().unwrap_or(file)
    }

    fn same_file(&self, a: Span, b: Span) -> bool {
        self.file(a) == self.file(b)
    }

    /// A file that is not being run can only have declarations. We report the first command.
    fn check_no_commands(&mut self, body: &[Expr], main: &str) {
        let Some(command) = body.iter().find(|expr| !is_declaration(expr)) else {
            return;
        };
        let message = format!(
            "the file being run is `{main}`, and the other project files can only have \
             declarations, constants and tests. Move this command to `{main}` or to a function"
        );
        self.error(command.span, message);
        let file = self.file(command.span);
        self.with_commands.insert(file);
    }

    /// Appends the place in the other file to errors about a repeated name.
    fn name_other_places(&mut self, sources: &Sources) {
        for (error, other) in std::mem::take(&mut self.other_places) {
            let name = &sources.file(other.start).name;
            let (line, _) = sources.line_col(other.start);
            let place = format!(". Other declaration: {name}:{line}");
            self.errors[error].message += &place;
        }
    }

    fn has_commands(&self, span: Span) -> bool {
        self.with_commands.contains(&self.file(span))
    }

    /// Right in the body of a class with a wrong parent.
    fn in_broken(&self, scope: ScopeId) -> bool {
        let class = self.scopes[scope].class;
        class.is_some_and(|id| self.classes[id].broken)
    }

    /// Numbers are given out in the same order as `lower_def` and `lower_class` add functions.
    /// `place` is where the declaration starts, without `internal`.
    fn signature(&mut self, def: &Def, place: Span, next_id: &mut FuncId) -> Signature {
        let mut take_id = || {
            *next_id += 1;
            *next_id - 1
        };
        let id = take_id();
        for _ in 0..contracts::wrappers(def) {
            take_id();
        }
        let mut params = Vec::new();
        let mut block = None;
        let mut block_name = None;
        for param in &def.params {
            if param.block {
                block = Some(None);
                block_name = Some(param.name.as_str().into());
                let is_function = |ty: &Type| matches!(ty.kind, TypeKind::Function { .. });
                if let Some(ty) = param.ty.as_ref().filter(|ty| !is_function(ty)) {
                    self.error(ty.span, "write the block type like this: `Int -> Int`");
                }
                if let Some(default) = &param.default {
                    let message = "a block cannot have a default value";
                    self.error(default.span, message);
                }
                continue;
            }
            if param.borrow.is_some() {
                self.lending.insert(def.name.clone());
            }
            if param.borrow.is_some() && self.is_dynamic(param.span) {
                let span = param.borrow_span;
                self.error(
                    span,
                    "`borrow` is only allowed in a file with types: a dynamic file cannot check it",
                );
            }
            params.push(ParamInfo {
                name: param.name.clone(),
                ty: Ty::Never,
                default: param.default.as_ref().map(|_| take_id()),
                borrow: param.borrow,
                rest: param.rest,
            });
        }
        Signature {
            id,
            params,
            result: Ty::Unknown,
            gives: Ty::Nil,
            forall: Params::default(),
            on: None,
            block,
            block_name,
            is_dynamic: self.is_dynamic(def.name_span),
            is_loose: false,
            internal: self.internal_at(place),
        }
    }

    /// Completes signatures, fields and variant data with what is known from the types. This is a
    /// second pass: an `enum` may be declared below.
    fn fill_hints(&mut self, items: &[Item]) {
        let mut seen = HashSet::new();
        for item in items {
            match item {
                Item::Def(scope, def) => {
                    // A second `def` with the same name has been reported, the signature here is
                    // from the first.
                    if !seen.insert((*scope, def.name.as_str())) {
                        continue;
                    }
                    let functions = &mut self.scope_mut(*scope).functions;
                    let mut signature = functions.remove(&def.name).expect("already collected");
                    self.fill_signature(*scope, def, &mut signature);
                    let functions = &mut self.scope_mut(*scope).functions;
                    functions.insert(def.name.clone(), signature);
                }
                Item::Class(id, class) => self.fill_class(*id, class),
                Item::Enum(id, declared) => self.fill_enum(*id, declared),
                Item::Group(id, group) => self.fill_class(*id, &group.class),
                Item::OnError(func, def) => self.fill_error_code(*func, def),
                Item::Const(..)
                | Item::Table(..)
                | Item::Supervisor(..)
                | Item::Test(..)
                | Item::OwnClass(_)
                | Item::TypeName(..)
                | Item::Setup(_) => {}
            }
        }
    }

    fn fill_signature(&mut self, scope: ScopeId, def: &Def, signature: &mut Rc<Signature>) {
        let signature = Rc::get_mut(signature).expect("nobody has the signature yet");
        let around = self.visible.len();
        signature.forall = self.declare_forall(scope, def, signature.id);
        signature.result = self.hint(scope, def.result.as_ref());
        let result = self.result_type(scope, def);
        signature.gives = result;
        self.results.insert(signature.id, result);
        self.note_raises(scope, def, signature.id);
        let mut params = signature.params.iter_mut();
        for param in &def.params {
            if param.block {
                signature.block = Some(self.block_type(scope, param.ty.as_ref()));
            } else if let Some(known) = params.next() {
                known.ty = self.param_type(scope, param);
                if let Some(default) = known.default {
                    self.results.insert(default, known.ty);
                    if signature.is_dynamic {
                        self.note_dynamic_default(&def.name, default);
                    }
                }
            }
        }
        self.check_forall(def, signature);
        self.visible.truncate(around);
        self.note_wrappers(def, signature);
    }

    // What is known from the type. `scope` is the body where the type is written.

    fn hint(&self, scope: ScopeId, ty: Option<&Type>) -> Ty {
        let Some(ty) = ty else {
            return Ty::Unknown;
        };
        self.written(scope, ty)
    }

    fn block_type(&self, scope: ScopeId, ty: Option<&Type>) -> Option<Rc<FunctionType>> {
        let TypeKind::Function { .. } = &ty?.kind else {
            return None;
        };
        let ty = self.written(scope, ty?);
        self.types.lambda(ty)
    }

    /// Names that need a cell: they occur in lambdas inside this code.
    fn for_cells(&self, body: &[Expr], class: Option<ClassId>) -> Rc<InCells> {
        let is_own = |name: &str| class.is_some_and(|id| self.has_name(id, name));
        Rc::new(InCells {
            names: names_in_lambdas(body, &is_own).into_iter().collect(),
            all: has_debugger(body),
        })
    }

    fn error(&mut self, span: Span, message: impl Into<String>) {
        let message = message.into();
        self.errors.push(Error { span, message });
    }

    fn unsupported(&mut self, span: Span, what: &str) {
        self.error(span, format!("not supported yet: {what}"));
    }
}

/// Which variables of some code need a cell.
struct InCells {
    names: HashSet<String>,
    /// Code typed at a `debugger` can take any of them.
    all: bool,
}

impl InCells {
    fn contains(&self, name: &str) -> bool {
        self.all && is_plain(name) || self.names.contains(name)
    }
}

/// Whether the name can stand in the code. `(a, b)` and `call.` are hidden variables.
fn is_plain(name: &str) -> bool {
    name.chars()
        .all(|c| c.is_alphanumeric() || c == '_' || c == '?')
}

/// A program variable visible in this place.
struct Local {
    name: String,
    kind: LocalKind,
}

#[derive(Clone)]
enum LocalKind {
    Var {
        id: VarId,
        /// Whether the variable holds a cell with the value and not the value itself.
        cell: bool,
        hint: Ty,
    },
    /// The `&block` parameter.
    Block {
        ty: Option<Rc<FunctionType>>,
        /// A lambda sees the block but must not touch it: the block may live shorter.
        in_lambda: bool,
    },
    /// `call` in `around` of a decorator or `example` in `around` of a test.
    Call { in_lambda: bool, of_test: bool },
    /// `method` in `mark` of a decorator.
    Method,
}

/// Where `break` and `next` lead.
struct Loop {
    after: BlockId,
    next: BlockId,
    /// It is not a loop but an `assert_raises` block: it must not be left before the check.
    asserts: bool,
    /// What is known at each `break`.
    breaks: Vec<Flow>,
}

/// Whose code is being built. `return` leaves it, also from language blocks.
#[derive(Clone)]
enum Place<'a> {
    File,
    Test,
    /// `match` of a `matcher`.
    Match,
    Def(&'a Def),
    /// `around` of a decorator before this method. `None` when the decorator is checked by itself.
    Around(Option<&'a Def>),
    /// `mark` of a decorator.
    Mark,
    /// The value of a field default or of a constant from a body.
    Value,
    Lambda,
}

/// Builds one function and the language blocks inside it.
struct Builder<'a> {
    cx: &'a mut Context,
    place: Place<'a>,
    /// The body the name lookup starts from.
    scope: ScopeId,
    /// The class in whose text the code is written.
    class: Option<ClassId>,
    /// Whether the code has an object. `def self.` and a constant value have a class but no object.
    object: bool,
    /// Whether the code is in a dynamic file.
    is_dynamic: bool,
    /// See `Function::file`.
    file: usize,
    /// The function or method around, also around a lambda.
    def: Option<&'a Def>,
    /// Whether it is the default value of a parameter.
    in_param: bool,
    /// Whether it is code of tests: `build` works there.
    in_tests: bool,
    /// The type of the factory with this value.
    factory: Option<ClassId>,
    /// Set in the default value of a field: its number. Only the fields above are visible.
    default_of: Option<FieldId>,
    /// New variables whose value is being computed now.
    assigned: Vec<String>,
    /// Variables of the file around a constant computed for tests: they have no values.
    file_vars: Vec<String>,
    /// What is being built now: the function itself or the body of a language block.
    f: Code,
    /// The code `f` is written in, from the outside in. Starts anew for a lambda.
    outer: Vec<Code>,
    /// What is known about variables in this place.
    flow: Flow,
    changes: Changes,
    /// What `call` in `around` runs.
    wrapped: Option<Rc<Wrapped>>,
    /// Whether there was `call.args`.
    reads_args: bool,
    /// The `debugger` this code was typed at.
    stop: Option<&'a Point>,
}

/// An IR block that is still being built.
struct Draft {
    region: Option<RegionId>,
    instrs: Vec<Instr>,
    end: Option<End>,
}

impl Draft {
    fn new(region: Option<RegionId>) -> Self {
        Self {
            region,
            instrs: Vec::new(),
            end: None,
        }
    }
}

/// One IR function.
struct Code {
    id: FuncId,
    vars: Vec<Var>,
    /// Where the expressions are whose values lie in these variables.
    places: HashMap<VarId, Span>,
    blocks: Vec<Draft>,
    current: BlockId,
    regions: Vec<Region>,
    /// The region new blocks get into.
    region: Option<RegionId>,
    /// How many collection iterations are open in this place.
    walks: usize,
    locals: Vec<Local>,
    loops: Vec<Loop>,
    /// Bodies of `finally` whose `begin` is around, and how many loops are around it.
    finals: Vec<(Span, usize)>,
    /// How values that can be `nil` are written.
    sources: HashMap<VarId, Source>,
    /// Chains with `?.` around this place, the last one is the closest.
    chains: Vec<Chain>,
    /// How many bodies of `if`, `while` and `for` are open.
    nested: usize,
    /// Which errors about actors each of them catches.
    caught_misses: Vec<Misses>,
    /// Where `acc.async` or `acc.within(...)` stands before the dot of a call.
    async_at: Option<Span>,
    /// The next `spawn` is `Root.spawn`.
    under_root: bool,
    /// What `acc.within(...)` has given.
    limited: HashSet<VarId>,
    /// What `acc.async` has given.
    sent: HashSet<VarId>,
    /// See `Function::passes`.
    passes: Misses,
    /// Errors that can leave this code from the places that are already built.
    thrown: Vec<Thrown>,
    /// See `Function::raises`.
    raises_of: Vec<(VarId, Vec<Option<ClassId>>)>,
    /// See `Function::given`.
    given_types: Vec<(VarId, Rc<Known>)>,
    /// See `Function::made`.
    made: Vec<(VarId, Ty)>,
    /// The class before the dot in the call that is being built.
    of_class: Option<ClassId>,
    /// The fields a subclass passes together with the arguments of the own `new` of an ancestor.
    added: Option<Box<AddedFields>>,
    /// Whether `new` of a class with dynamic code is being lowered now.
    is_making: bool,
    /// What stands to the left of `+=` and how it is written.
    compound_target: Option<(Span, String)>,
    /// Values that are one of these errors.
    errors: HashMap<VarId, Rc<[ClassId]>>,
    /// Whether this is the block of `parallel_map`.
    is_parallel: bool,
    /// What the value of this language block or lambda must be.
    wants: Wants,
    /// The values it gives, if their type is not known in advance.
    values: Vec<GivenValue>,
    /// Values of `break` in this language block.
    breaks: Mixed,
    /// The block of the call that is being built.
    ready: Option<Ready>,
    /// The type of the place the next call without a dot goes to.
    call_place: Ty,
    /// The type of the call that is being built, if its signature says more than the function.
    gives: Option<Ty>,
    /// What `T` from `forall` is in this call.
    found: Option<Found>,
    /// Values without a name that are `nil` in some branches: the place and the error for a type
    /// without `?`.
    maybe_nil: HashMap<VarId, (Span, String)>,
    /// Values without a name whose branches have no common type. The type of the variable is
    /// unknown until then.
    mixed: HashMap<VarId, Mixed>,
    /// Where the names of `in` branches start that never get `nil`.
    not_nil: HashSet<usize>,
    /// The name that takes only `nil` in this question about branches.
    only_nil: Option<usize>,
    /// Names that occur in lambdas. Variables with these names need a cell.
    in_lambdas: Rc<InCells>,
    /// New variables of a console input: empty cells for them already exist.
    given: HashMap<String, VarId>,
    /// Types of values after `*` in calls, by the array `Splat` gave.
    stars: HashMap<VarId, Ty>,
    /// Values and new variables for `Context::seen`.
    seen: Vec<(Span, VarId)>,
}

impl Code {
    fn new(id: FuncId, in_lambdas: Rc<InCells>) -> Self {
        Self {
            id,
            vars: Vec::new(),
            places: HashMap::new(),
            blocks: vec![Draft::new(None)],
            current: 0,
            regions: Vec::new(),
            region: None,
            walks: 0,
            locals: Vec::new(),
            loops: Vec::new(),
            finals: Vec::new(),
            sources: HashMap::new(),
            chains: Vec::new(),
            nested: 0,
            not_nil: HashSet::new(),
            only_nil: None,
            caught_misses: Vec::new(),
            limited: HashSet::new(),
            async_at: None,
            under_root: false,
            sent: HashSet::new(),
            passes: Misses::default(),
            thrown: Vec::new(),
            raises_of: Vec::new(),
            given_types: Vec::new(),
            made: Vec::new(),
            of_class: None,
            added: None,
            is_making: false,
            compound_target: None,
            errors: HashMap::new(),
            is_parallel: false,
            wants: Wants::Unknown,
            values: Vec::new(),
            breaks: Vec::new(),
            ready: None,
            call_place: Ty::Unknown,
            gives: None,
            found: None,
            maybe_nil: HashMap::new(),
            mixed: HashMap::new(),
            in_lambdas,
            given: HashMap::new(),
            stars: HashMap::new(),
            seen: Vec::new(),
        }
    }

    /// Gives a name to the cell that already lies in this variable.
    fn see_cell(&mut self, name: &str, id: VarId, hint: Ty) {
        let name = name.to_string();
        let cell = true;
        let kind = LocalKind::Var { id, cell, hint };
        self.locals.push(Local { name, kind });
    }

    fn finish(
        mut self,
        types: &Types,
        name: String,
        (class, file, package): (Option<ClassId>, usize, Package),
        params: usize,
        outer: Option<FuncId>,
        is_dynamic: bool,
    ) -> Function {
        // Nobody has asked for the common type of these branches.
        for id in self.mixed.into_keys() {
            self.vars[id].ty = if is_dynamic { told() } else { Ty::Dynamic };
        }
        let blocks = self.blocks.into_iter().map(|block| Block {
            region: block.region,
            instrs: block
                .instrs
                .into_iter()
                .map(|instr| Instr {
                    kind: instr.kind.without_types(types),
                    ..instr
                })
                .collect(),
            end: block.end.expect("each block has a jump"),
        });
        Function {
            name,
            place: None,
            class,
            wraps: None,
            file,
            package,
            cells: 0,
            params,
            is_default: false,
            refuses: false,
            passes: self.passes,
            wanted_params: Vec::new(),
            borrows: Vec::new(),
            kept: Kept::Always,
            block_params: None,
            block: None,
            rest: None,
            lambda: None,
            is_dynamic,
            raises: self.raises_of,
            leaves: Vec::new(),
            forall: Rc::default(),
            given: self.given_types,
            made: self.made,
            outer,
            // Set by the builder if the type is written.
            result: Ty::Never,
            vars: self.vars,
            regions: self.regions,
            blocks: blocks.collect(),
            inlined: Vec::new(),
            is_bridge: false,
        }
    }
}

impl<'a> Builder<'a> {
    /// `body` is the code that will be built later.
    fn new(cx: &'a mut Context, place: Place<'a>, owner: Owner, id: FuncId, body: &[Expr]) -> Self {
        let in_lambdas = cx.for_cells(body, owner.class);
        let changes = Changes::of(body);
        let is_dynamic = body.first().is_some_and(|first| cx.is_dynamic(first.span));
        let file = body.first().map_or(0, |first| cx.unit(first.span));
        let in_tests = matches!(place, Place::Test | Place::Match);
        let in_tests = in_tests || cx.is_for_tests(owner.class);
        Self {
            is_dynamic,
            file,
            cx,
            place,
            scope: owner.scope,
            class: owner.class,
            object: owner.object,
            def: None,
            in_param: false,
            in_tests,
            factory: None,
            default_of: None,
            assigned: Vec::new(),
            file_vars: Vec::new(),
            f: Code::new(id, in_lambdas),
            outer: Vec::new(),
            flow: Flow::default(),
            changes,
            wrapped: None,
            reads_args: false,
            stop: None,
        }
    }

    fn with_params(
        cx: &'a mut Context,
        def: &'a Def,
        owner: Owner,
        id: FuncId,
        params: &[&Param],
        body: &[Expr],
    ) -> Self {
        let mut builder = Self::new(cx, Place::Def(def), owner, id, body);
        builder.def = Some(def);
        let own = owner.object.then(|| (SELF, Ty::Unknown, end_of(body)));
        if owner.is_new(builder.cx, def) {
            let seed = builder.var(None);
            builder.f.vars[seed].ty = Ty::Dynamic;
        }
        let params = builder.typed(params.iter().copied());
        builder.params(own.into_iter().chain(params));
        builder
    }

    /// What is known from a type written in this code.
    fn hint(&self, ty: Option<&Type>) -> Ty {
        self.cx.hint(self.scope, ty)
    }

    /// The parameters and what is known from their types.
    fn typed<'p>(&self, params: impl Iterator<Item = &'p Param>) -> Vec<(&'p str, Ty, Span)> {
        let params = params.map(|p| (&*p.name, self.cx.param_var_type(self.scope, p), p.span));
        params.collect()
    }

    fn finish(mut self, name: String, params: usize) -> Function {
        self.settle_empty();
        self.settle_mixed();
        let types = self.cx.types.clone();
        let text = self.text();
        let seen = std::mem::take(&mut self.f.seen);
        let function = self
            .f
            .finish(&types, name, text, params, None, self.is_dynamic);
        self.cx.see(seen, &function.vars);
        function
    }

    /// An editor may ask what lies in this variable or value.
    fn see(&mut self, span: Span, value: VarId) {
        if self.cx.seen.is_some() {
            self.f.seen.push((span, value));
        }
    }

    /// What `Function` keeps about the place of the code.
    fn text(&self) -> (Option<ClassId>, usize, Package) {
        (self.text_class(), self.file, self.package())
    }

    /// The class in whose text the code is written: for the code of a mixin it is the mixin itself,
    /// whatever type it works for.
    fn text_class(&self) -> Option<ClassId> {
        self.class.map(|id| self.cx.classes[id].home())
    }

    // Blocks and instructions

    fn block(&mut self) -> BlockId {
        self.f.blocks.push(Draft::new(self.f.region));
        self.f.blocks.len() - 1
    }

    /// Ends the current block. After `return`, `break`, `next` and `raise` it is already ended.
    fn end(&mut self, end: End) {
        self.f.blocks[self.f.current].end.get_or_insert(end);
    }

    fn branch(&mut self, condition: VarId, yes: BlockId, no: BlockId) {
        self.end(End::Branch { condition, yes, no });
    }

    fn var(&mut self, name: Option<String>) -> VarId {
        // Values that come to the variable set the type.
        let ty = Ty::Never;
        self.f.vars.push(Var { name, ty });
        self.f.vars.len() - 1
    }

    fn emit(&mut self, kind: InstrKind, span: Span) -> VarId {
        let target = self.var(None);
        self.emit_to(target, kind, span);
        target
    }

    /// Code after `return`, `break`, `next` and `raise` is checked but does not get into the IR.
    fn emit_to(&mut self, target: VarId, kind: InstrKind, span: Span) {
        let kind = self.ready_hash(kind);
        if self.f.blocks[self.f.current].end.is_none() {
            self.set_type(target, &kind, span);
            if self.is_sent(&kind) {
                self.note_sent(target, &kind);
            } else {
                self.note_faults(target, &kind, span);
            }
            self.add_breaks(target, &kind);
            self.note_types(target, &kind);
            let block = &mut self.f.blocks[self.f.current];
            let stops = matches!(
                kind,
                InstrKind::Panic(_)
                    | InstrKind::Wrong(..)
                    | InstrKind::Exit(_)
                    | InstrKind::NoBranch { .. }
                    | InstrKind::Unexpected { .. }
                    | InstrKind::Broken(_)
            );
            block.instrs.push(Instr { target, kind, span });
            if stops {
                self.stop_flow();
            }
        }
    }

    /// Types with parameters that the program needs while it runs.
    fn note_types(&mut self, target: VarId, kind: &InstrKind) {
        let made = match kind {
            InstrKind::New(id)
            | InstrKind::Build { class: id, .. }
            | InstrKind::Seed { class: id, .. } => {
                let class = self.classes().get(*id);
                class.map(|class| Ty::of_class(class.kind, *id))
            }
            InstrKind::Variant { of, .. } => Some(Ty::Enum(*of)),
            _ => None,
        };
        if let Some(ty) = made.filter(|ty| self.cx.types.args(*ty).is_some()) {
            self.f.made.push((target, ty));
        }
        let of = self.f.of_class.take();
        let forall = self.f.found.as_ref();
        let forall = forall.map(|found| (found.params.clone(), found.types.as_slice().into()));
        if of.is_some() || forall.is_some() {
            let class = None;
            let known = Rc::new(Known { of, class, forall });
            self.f.given_types.push((target, known));
        }
    }

    // Variables

    /// A new variable with this value.
    fn declare(&mut self, name: &str, hint: Ty, value: InstrKind, span: Span) {
        self.declare_at(name, hint, value, (span, span));
    }

    /// The second place is where the name is written.
    fn declare_at(
        &mut self,
        name: &str,
        hint: Ty,
        value: InstrKind,
        (span, written): (Span, Span),
    ) {
        let errors = match &value {
            InstrKind::Move(value) => self.f.errors.get(value).cloned(),
            _ => None,
        };
        if self.f.nested == 0
            && let Some(cell) = self.f.given.remove(name)
        {
            let value = self.emit(value, span);
            self.emit(InstrKind::Store { cell, value }, span);
            self.f.see_cell(name, cell, hint);
            return;
        }
        if self.f.in_lambdas.contains(name) {
            let value = self.emit(value, span);
            let id = self.local_var(name, true, hint);
            self.emit_to(id, InstrKind::NewCell(value), span);
            // The variable itself has the cell.
            self.see(written, value);
        } else {
            let id = self.local_var(name, false, hint);
            self.emit_to(id, value, span);
            self.see(written, id);
        }
        // `e = assert_raises(NotFound, Timeout) { ... }`
        if let Some(classes) = errors
            && !self.changes.in_console
            && self.is_set_once(name)
            && let Some(key) = self.key(name)
        {
            self.set_note(key, Note::of(classes));
        }
    }

    fn local_var(&mut self, name: &str, cell: bool, hint: Ty) -> VarId {
        let id = self.var(Some(name.to_string()));
        let name = name.to_string();
        let kind = LocalKind::Var { id, cell, hint };
        self.f.locals.push(Local { name, kind });
        id
    }

    /// Parameters: their values already lie in the first variables, cells are created in the same
    /// place.
    fn params<'p>(&mut self, params: impl Iterator<Item = (&'p str, Ty, Span)>) {
        let mut cells = Vec::new();
        // `super` without parentheses in a lambda takes all parameters of the method, even `_`.
        let of_method = matches!(self.place, Place::Def(_)) && self.outer.is_empty();
        let for_super = of_method && self.f.in_lambdas.contains(SUPER);
        for (name, hint, span) in params {
            let cell = for_super || self.f.in_lambdas.contains(name);
            let id = self.local_var(name, cell, hint);
            self.f.vars[id].ty = match self.class {
                Some(class) if name == SELF => self.self_type(class, span),
                _ if self.cx.is_dynamic(span) => told(),
                _ => hint,
            };
            if name != SELF && is_plain(name) {
                self.see(span, id);
            }
            if cell {
                cells.push((id, span));
            }
        }
        for (id, span) in cells {
            self.emit_to(id, InstrKind::NewCell(id), span);
        }
    }

    /// The variable and how many language blocks away it is: 0 if it is in this same IR function.
    fn local(&mut self, name: &str) -> Option<(usize, &mut LocalKind)> {
        let codes = std::iter::once(&mut self.f).chain(self.outer.iter_mut().rev());
        codes.enumerate().find_map(|(level, code)| {
            let mut locals = code.locals.iter_mut().rev();
            let local = locals.find(|l| l.name == name)?;
            Some((level, &mut local.kind))
        })
    }

    /// The instruction that reads the variable.
    fn read(&mut self, level: usize, var: VarId, cell: bool, span: Span) -> InstrKind {
        if cell {
            InstrKind::Load(self.cell(level, var, span))
        } else if level == 0 {
            InstrKind::Copy(var)
        } else {
            InstrKind::Outer(OuterVar { level, var })
        }
    }

    /// The variable of this IR function that holds the cell itself.
    fn cell(&mut self, level: usize, var: VarId, span: Span) -> VarId {
        if level == 0 {
            return var;
        }
        let cell = self.emit(InstrKind::Outer(OuterVar { level, var }), span);
        // It is not a read: the value in the cell can still be `nil`.
        self.f.vars[cell].ty = self.code(level).vars[var].ty;
        cell
    }

    fn write(&mut self, level: usize, var: VarId, cell: bool, value: VarId, span: Span) {
        if cell {
            let cell = self.cell(level, var, span);
            self.emit(InstrKind::Store { cell, value }, span);
        } else if level == 0 {
            self.emit_to(var, InstrKind::Move(value), span);
        } else {
            self.emit(InstrKind::SetOuter(OuterVar { level, var }, value), span);
        }
    }

    // Commands

    /// A command whose value is not needed.
    fn statement(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::If {
                branches,
                otherwise,
            } => self.if_else(branches, otherwise.as_ref(), None, Ty::Unknown, expr.span),
            ExprKind::Case { value, branches } => {
                self.case(value.as_deref(), branches, None, Ty::Unknown, expr.span);
            }
            ExprKind::While { condition, body } => self.while_loop(condition, body),
            ExprKind::For { slots, items, body } => {
                self.for_loop(slots, items, body, expr.span);
            }
            ExprKind::Unpack { slots, value } => {
                self.unpack(slots, value, expr.span);
            }
            ExprKind::Return(value) => self.return_value(value.as_deref(), expr.span),
            // Without a loop around they belong to a language block, the parser rejects the rest.
            ExprKind::Break(value) => {
                if self.f.loops.last().is_some_and(|around| around.asserts) {
                    self.no_leaving_check("break", expr.span);
                }
                if !self.f.loops.is_empty() {
                    self.note_break();
                }
                let end = match self.f.loops.last() {
                    Some(around) => self.jump(around.after),
                    None => {
                        if self.f.is_parallel {
                            self.type_error(expr.span, no_leaving("break"));
                        }
                        let value = self.optional(value.as_deref(), Ty::Unknown, expr.span);
                        self.note_break_value(value, expr.span);
                        End::Break(value)
                    }
                };
                self.end(end);
            }
            ExprKind::Next(value) => {
                // `next` of a loop never has a value, and here it does not affect anything.
                if let (Some(_), Some(value)) = (self.f.loops.last(), value) {
                    self.value(value);
                }
                let end = match self.f.loops.last() {
                    Some(around) => self.jump(around.next),
                    None => {
                        let hint = self.f.wants.place();
                        let next = value.as_deref();
                        let value = self.optional(next, hint, expr.span);
                        self.gives(0, value, next, expr.span);
                        self.leave(value)
                    }
                };
                self.end(end);
            }
            ExprKind::Raise(value) => self.raise(value, expr.span),
            ExprKind::Begin(begin) => self.begin(begin, None, Ty::Unknown, expr.span),
            // Functions, types and tests are already collected, only constants are computed here.
            ExprKind::Def(_)
            | ExprKind::Enum(_)
            | ExprKind::Extend(_)
            | ExprKind::Patch(_)
            | ExprKind::Use(_)
            | ExprKind::Decorator(_)
            | ExprKind::Macro(_)
            | ExprKind::Test(_)
            | ExprKind::TestSetup(_)
            | ExprKind::Shared(_)
            | ExprKind::Matcher(_)
            | ExprKind::Factory(_)
            | ExprKind::Config(_)
            | ExprKind::Table(_)
            | ExprKind::OnError(_)
            | ExprKind::TypeName(_)
            | ExprKind::Group(_) => {}
            ExprKind::Supervisor(_) => self.start_root(),
            ExprKind::Class(_) | ExprKind::Module(_) => self.body_constants(expr, true),
            ExprKind::Assign {
                target,
                ty,
                op,
                value,
            } => {
                self.assign(target, ty.as_deref(), *op, value, expr.span);
            }
            ExprKind::Assert(condition) => self.assert(condition),
            ExprKind::Expect(expect) => self.command_result(expect),
            ExprKind::Debugger(stop) => self.debugger(stop, expr.span),
            _ => {
                let value = self.value(expr);
                if is_call(expr) {
                    // Nobody needs the value: `items.each { |n| break n if n > 5 }`.
                    self.take_branches(value, expr.span);
                }
            }
        }
    }

    /// Computes the constants from the body of this class or module and starts what has to start
    /// here.
    fn body_constants(&mut self, declared: &Expr, starts: bool) {
        let constants = self.cx.constants_at.remove(&declared.span.start);
        for constant in constants.unwrap_or_default() {
            if let Some(id) = constant.single {
                if starts && !self.cx.is_child(id) {
                    self.start_single(id, constant.span);
                }
                continue;
            }
            self.prepare_constant(&constant, declared);
            let call = InstrKind::Call {
                func: constant.func,
                args: Vec::new(),
                block: None,
            };
            let value = self.emit(call, constant.span);
            self.emit(InstrKind::SetConst(constant.id, value), constant.span);
        }
    }

    /// Lowers the value of a constant from the body of this module or class.
    fn prepare_constant(&mut self, constant: &BodyConst, around: &Expr) {
        // The wrong parent has been reported.
        if self.cx.in_broken(constant.scope) {
            return;
        }
        let (ty, value) = assignment(std::slice::from_ref(around), constant.span)
            .expect("the constant was collected from this body");
        let owner = Owner::scope(self.cx, constant.scope);
        let function = lower_constant(self.cx, owner, constant.func, constant.id, ty, value);
        self.cx.ready_constants.insert(constant.id, function);
    }

    /// A command of a file when tests are run: constants are computed, the rest is skipped.
    fn only_constant(&mut self, expr: &Expr) {
        match &expr.kind {
            // As in a project, nobody runs the file, so its actors start at the first call.
            ExprKind::Class(_) | ExprKind::Module(_) => self.body_constants(expr, false),
            ExprKind::Assign { target, .. } if matches!(target.kind, ExprKind::Const(_)) => {
                // Commands with variables will not run, so the value does not see them.
                let locals = std::mem::take(&mut self.f.locals);
                self.file_vars = locals.iter().map(|local| local.name.clone()).collect();
                self.statement(expr);
                self.file_vars.clear();
                self.f.locals = locals;
            }
            _ => {
                let code = self.block();
                let after = self.block();
                self.end(End::Jump(after));
                self.f.current = code;
                self.statement(expr);
                self.end(End::Jump(after));
                self.f.current = after;
            }
        }
    }

    /// A project file when tests are run: commands are checked and skipped. Constants are not
    /// computed here, each has its own function.
    fn skipped_file(&mut self, body: &[Expr]) {
        self.f.in_lambdas = self.cx.for_cells(body, None);
        self.changes = Changes::of(body);
        self.is_dynamic = body
            .first()
            .is_some_and(|first| self.cx.is_dynamic(first.span));
        for statement in body {
            match &statement.kind {
                ExprKind::Assign { target, .. } if matches!(target.kind, ExprKind::Const(_)) => {
                    let vars = self.f.locals.iter().map(|local| local.name.clone());
                    let vars: Vec<String> = vars.collect();
                    if !vars.is_empty() {
                        self.cx.vars_around.insert(statement.span.start, vars);
                    }
                }
                _ if is_declaration(statement) => {}
                _ => self.only_constant(statement),
            }
        }
        // Variables of one file are not visible in another.
        self.f.locals.clear();
    }

    /// The value of a constant.
    fn constant_value(&mut self, value: &Expr, hint: Ty) -> VarId {
        let around = std::mem::replace(&mut self.cx.in_constant, true);
        let value = self.value_as(value, hint);
        self.cx.in_constant = around;
        value
    }

    /// The value, or `nil` if it is not written.
    fn optional(&mut self, value: Option<&Expr>, hint: Ty, span: Span) -> VarId {
        match value {
            Some(value) => self.value_as(value, hint),
            None => self.emit(InstrKind::Nil, span),
        }
    }

    /// The body of a construct. Variables created inside are not visible outside.
    fn scoped<T>(&mut self, code: impl FnOnce(&mut Self) -> T) -> T {
        let visible = self.f.locals.len();
        self.f.nested += 1;
        let result = code(self);
        self.f.nested -= 1;
        self.f.locals.truncate(visible);
        result
    }

    fn body(&mut self, body: &Body) {
        self.scoped(|b| {
            for statement in body {
                b.statement(statement);
            }
        });
    }

    /// Commands and the value of the last of them.
    fn tail(&mut self, body: &[Expr], hint: Ty, end: Span) -> VarId {
        let Some((last, before)) = body.split_last() else {
            return self.emit(InstrKind::Nil, end);
        };
        for statement in before {
            self.statement(statement);
        }
        self.value_as(last, hint)
    }

    /// `result` is the variable for the value of `if`, if it is needed.
    fn if_else(
        &mut self,
        branches: &[(Expr, Body)],
        otherwise: Option<&Body>,
        result: Option<VarId>,
        hint: Ty,
        span: Span,
    ) {
        let after = self.block();
        let mut ways = Vec::new();
        for (condition, body) in branches {
            let tested = self.condition(condition);
            let yes = self.block();
            let no = self.block();
            self.branch(tested.value, yes, no);
            self.f.current = yes;
            self.flow = tested.yes;
            self.branch_body(body, result, hint, span);
            ways.push(self.flow_now());
            self.end(End::Jump(after));
            self.f.current = no;
            self.flow = tested.no;
        }
        self.branch_body(otherwise.unwrap_or(&Vec::new()), result, hint, span);
        ways.push(self.flow_now());
        self.end(End::Jump(after));
        self.f.current = after;
        self.flow = Flow::join(ways);
    }

    /// `condition ? yes : no`
    fn ternary(&mut self, condition: &Expr, parts: [&Expr; 2], hint: Ty) -> VarId {
        let result = self.var(None);
        let after = self.block();
        let tested = self.condition(condition);
        let blocks = [self.block(), self.block()];
        self.branch(tested.value, blocks[0], blocks[1]);
        let mut ways = Vec::new();
        let parts = parts.into_iter().zip(blocks);
        for ((part, block), flow) in parts.zip([tested.yes, tested.no]) {
            self.f.current = block;
            self.flow = flow;
            let value = self.value_as(part, hint);
            self.emit_to(result, InstrKind::Move(value), part.span);
            ways.push(self.flow_now());
            self.end(End::Jump(after));
        }
        self.f.current = after;
        self.flow = Flow::join(ways);
        result
    }

    fn branch_body(&mut self, body: &Body, result: Option<VarId>, hint: Ty, span: Span) {
        let Some(result) = result else {
            return self.body(body);
        };
        let value = self.scoped(|b| b.tail(body, hint, span));
        self.emit_to(result, InstrKind::Move(value), span);
    }

    fn while_loop(&mut self, condition: &Expr, body: &Body) {
        let check = self.block();
        let pass = self.block();
        let after = self.block();
        self.end(End::Jump(check));
        self.f.current = check;
        let endless = matches!(condition.kind, ExprKind::Bool(true));
        let around = self.enter_repeated(Span {
            end: body.last().map_or(condition.span.end, |last| last.span.end),
            ..condition.span
        });
        let tested = self.condition(condition);
        self.branch(tested.value, pass, after);
        self.f.current = pass;
        self.flow = tested.yes;
        self.f.loops.push(Loop {
            after,
            next: check,
            asserts: false,
            breaks: vec![tested.no],
        });
        self.body(body);
        let ways = self.f.loops.pop().expect("the loop is still open").breaks;
        self.end(End::Jump(check));
        self.f.current = after;
        self.flow = Flow::join(ways);
        self.leave_repeated(around);
        let leaves = |end: &End| matches!(end, End::Jump(to) | End::JumpOut(to) if *to == after);
        if endless
            && !self
                .f
                .blocks
                .iter()
                .any(|b| b.end.as_ref().is_some_and(leaves))
        {
            // Without `break` nothing after the loop runs.
            self.end(End::Jump(after));
        }
    }

    fn for_loop(&mut self, slots: &[Slot], items: &Expr, body: &Body, span: Span) {
        self.check_slots(slots, "the variable");
        // Only a `Hash` has two places. Whether it is on the right is seen at run time.
        let pair = (slots.len() > 1).then(|| slot_texts(slots));
        // For a collection `first` is the number of an element and `last` is the size.
        let (array, first, last, exclusive) = match &items.kind {
            // `Walk` will stop a range without a start.
            ExprKind::Range {
                start: Some(start),
                end,
                exclusive,
            } => {
                let first = self.bound(start);
                let last = end.as_ref().map(|end| self.bound(end));
                if pair.is_some() {
                    let reason =
                        "a range gives one number at a time, the second name in `for` is extra";
                    let reason = self.emit(InstrKind::Str(reason.into()), items.span);
                    self.emit(InstrKind::Wrong(reason, crate::Wrong::Type), items.span);
                }
                (None, first, last, *exclusive)
            }
            _ => {
                let array = self.value(items);
                let pair = pair.map(Rc::from);
                let walk = InstrKind::Walk { items: array, pair };
                let size = self.emit(walk, items.span);
                self.f.walks += 1;
                let first = self.emit(InstrKind::Int(0), items.span);
                (Some(array), first, Some(size), true)
            }
        };
        for (name, _) in slots.iter().flat_map(Slot::names) {
            if self.local(name).is_none() {
                continue;
            }
            let header = Span {
                start: span.start,
                end: items.span.end,
            };
            self.cx.warnings.push(Error {
                span: header,
                message: format!(
                    "`{name}` already exists, in the loop it is another variable, `{name}` outside \
                     will not change"
                ),
            });
        }

        let around = self.enter_loop(span.start, place_of(body));
        let known = self.flow_now();
        // The counter is separate from the loop variable: that one can be changed in the body.
        let counter = self.emit(InstrKind::Move(first), items.span);
        let check = self.block();
        let pass = self.block();
        let step = self.block();
        let after = self.block();
        self.end(End::Jump(check));

        self.f.current = check;
        if let Some(last) = last {
            let op = if exclusive {
                BinaryOp::Less
            } else {
                BinaryOp::LessEq
            };
            let more = self.emit(InstrKind::binary(op, counter, last), items.span);
            self.branch(more, pass, after);
        } else {
            self.end(End::Jump(pass));
        }

        self.f.current = pass;
        self.f.loops.push(Loop {
            after,
            next: step,
            asserts: false,
            breaks: vec![known.clone()],
        });
        self.scoped(|b| {
            let item = |part| match array {
                Some(items) => InstrKind::Item {
                    items,
                    index: counter,
                    part,
                },
                None => InstrKind::Copy(counter),
            };
            match slots {
                [slot] if !is_group(slot) => {
                    b.declare_at(
                        &slot_text(slot),
                        Ty::Unknown,
                        item(ItemPart::Key),
                        (items.span, slot.span),
                    );
                }
                slots => {
                    // Both parts are read before we start unpacking tuples.
                    let parts = [ItemPart::Key, ItemPart::Value].into_iter();
                    let parts = parts.zip(slots);
                    let parts: Vec<_> = parts
                        .map(|(part, slot)| (slot, b.emit(item(part), slot.span)))
                        .collect();
                    for (slot, part) in parts {
                        b.declare_parts(slot, part);
                    }
                }
            }
            b.body(body);
        });
        let ways = self.f.loops.pop().expect("the loop is still open").breaks;
        self.flow = Flow::join(ways);
        self.leave_repeated(around);
        self.end(End::Jump(step));

        self.f.current = step;
        if let (Some(last), false) = (last, exclusive) {
            // The end may be the largest `Int`, so we compare first.
            let done = self.emit(InstrKind::binary(BinaryOp::Eq, counter, last), items.span);
            let more = self.block();
            self.branch(done, after, more);
            self.f.current = more;
        }
        let one = self.emit(InstrKind::Int(1), items.span);
        let next = InstrKind::binary(BinaryOp::Add, counter, one);
        self.emit_to(counter, next, items.span);
        self.end(End::Jump(check));
        self.f.current = after;
        if array.is_some() {
            self.f.walks -= 1;
            self.emit(InstrKind::EndWalk, items.span);
        }
    }

    fn bound(&mut self, expr: &Expr) -> VarId {
        let value = self.value(expr);
        self.emit(InstrKind::Bound(value), expr.span)
    }

    fn return_value(&mut self, value: Option<&Expr>, span: Span) {
        let (hint, problem) = match &self.place {
            Place::File | Place::Value => {
                (Ty::Unknown, Some("`return` outside a function or a lambda"))
            }
            Place::Test => {
                let message = "`return` is not allowed in a test, it is not a function";
                (Ty::Unknown, Some(message))
            }
            Place::Match => {
                let message = "`return` is not allowed in `match`: its value is the last line";
                (Ty::Unknown, Some(message))
            }
            Place::Lambda | Place::Mark => (self.code(self.outer.len()).wants.place(), None),
            Place::Def(def) => {
                let problem = match (&def.result, value) {
                    (None, Some(_)) => Some(
                        "`return` with a value, but the result type is not written: \
                         `def name(...) : Type`",
                    ),
                    (Some(_), None) => {
                        Some("the function has a result type, write the value: `return value`")
                    }
                    _ => None,
                };
                (self.hint(def.result.as_ref()), problem)
            }
            Place::Around(_) => (Ty::Unknown, None),
        };
        if let Some(message) = problem {
            self.cx.error(span, message);
        } else if self.leaves_check() {
            self.no_leaving_check("return", span);
        } else if !self.outer.is_empty()
            && (self.f.is_parallel || self.outer.iter().any(|code| code.is_parallel))
        {
            self.type_error(span, no_leaving("return"));
        }
        let result = self.optional(value, hint, span);
        if let (Place::Def(def), Some(value)) = (&self.place, value) {
            self.expect_result(def, result, value.span);
        }
        let result = match self.place {
            Place::Around(def) => {
                self.around_result(def, result, value.map_or(span, |value| value.span))
            }
            _ => result,
        };
        if let Place::Lambda | Place::Mark = self.place {
            self.gives(self.outer.len(), result, value, span);
        } else {
            self.give_away(result, span);
        }
        let end = if self.outer.is_empty() {
            self.leave(result)
        } else {
            End::ReturnOuter(result)
        };
        self.end(end);
    }

    /// The result also lies in the place itself, so as a value it is taken through a copy.
    fn assign(
        &mut self,
        target: &Expr,
        ty: Option<&Type>,
        op: Op,
        value: &Expr,
        span: Span,
    ) -> VarId {
        let outer = self.f.compound_target.replace((target.span, path(target)));
        let result = self.assign_place(target, ty, op, value, span);
        self.f.compound_target = outer;
        result
    }

    fn assign_place(
        &mut self,
        target: &Expr,
        ty: Option<&Type>,
        op: Op,
        value: &Expr,
        span: Span,
    ) -> VarId {
        let name = match &target.kind {
            ExprKind::Local(name) | ExprKind::Name(name) => name,
            ExprKind::Const(_) if self.shared_table(target).is_some() => {
                let message = no_assignment(&path(target));
                // Directly in a file it has been reported as a name that is declared twice.
                let start = target.span.start;
                let mut errors = self.cx.errors.iter();
                if !errors.any(|error| error.span.start == start && error.message == message) {
                    self.cx.error(target.span, message);
                }
                return self.value(value);
            }
            ExprKind::Const(name) => {
                let hint = self.hint(ty);
                let place = value.span;
                let value = self.constant_value(value, hint);
                let in_file = matches!(self.place, Place::File);
                if !in_file || self.f.nested > 0 || !self.outer.is_empty() {
                    let message = if matches!(self.place, Place::Test) {
                        "a constant is created right in the file, not in a test"
                    } else {
                        "a constant is created right in the file, not inside a `def`, an `if`, a \
                         loop, a block or a lambda"
                    };
                    self.cx.error(target.span, message);
                    return value;
                }
                // If a class took the name, that has already been reported.
                let Some(Named::Const(id)) = self.cx.scopes[Scope::FILE].own(name) else {
                    return value;
                };
                self.constant_type(id, ty, value, place);
                return self.emit(InstrKind::SetConst(id, value), span);
            }
            ExprKind::Index {
                target: array,
                args,
            } => return self.assign_index(array, args, target.span, op, value, span),
            ExprKind::Call {
                receiver: Some(object),
                name,
                ..
            } => return self.assign_name(object, name, target.span, op, value, span),
            _ => unreachable!("the parser rejects anything else on the left"),
        };
        if let Some(problem) = self.assign_without_object(target, name) {
            self.cx.error(target.span, problem);
            return self.value(value);
        }
        if self.reads_extended(name) && !self.is_param(name) && self.local(name).is_none() {
            let message = format!(
                "`{name}` is a field of the type, in an `extend` write it as `self.{name}`"
            );
            self.cx.error(target.span, message);
            return self.value(value);
        }
        if let Some(field) = self.own_field(name) {
            match (&target.kind, field.parent) {
                (ExprKind::Name(_), None) => {
                    return self.assign_field(&field, target.span, op, value, span);
                }
                (ExprKind::Name(_), Some(_)) if ty.is_some() => {
                    self.check_name(name, target.span, "the variable");
                }
                (ExprKind::Name(_), Some(parent)) => {
                    let parent = self.cx.classes[parent].title();
                    let message = format!(
                        "`{name}` is a field of {parent}, in a subclass write it as `self.{name}`"
                    );
                    self.cx.error(target.span, message);
                    if op != Op::Assign {
                        return self.value(value);
                    }
                }
                // The parser has already rejected a field of the same class here.
                (_, Some(_)) if self.is_param(name) => {
                    let message = format!(
                        "`{name}` is a parameter here, it cannot be changed. Write the field as \
                         `self.{name}`"
                    );
                    self.cx.error(target.span, message);
                    return self.value(value);
                }
                _ => {}
            }
        }

        let written = self.hint(ty);
        let known = match target.kind {
            ExprKind::Local(_) => match self.local(name) {
                Some((level, LocalKind::Var { id, cell, hint })) => {
                    if ty.is_some() {
                        *hint = written;
                    }
                    Some((level, *id, *cell))
                }
                Some((_, LocalKind::Block { .. })) => {
                    let message = format!("block `{name}` cannot be replaced");
                    self.cx.error(target.span, message);
                    return self.value(value);
                }
                Some((_, LocalKind::Call { of_test, .. })) => {
                    let message = only_calls(name, *of_test);
                    self.cx.error(target.span, message);
                    return self.value(value);
                }
                Some((_, LocalKind::Method)) => {
                    self.cx.error(target.span, not_replaced(name));
                    return self.value(value);
                }
                None => None,
            },
            _ => None,
        };
        if op == Op::Assign {
            let Some((level, var, cell)) = known else {
                // The new name is visible only after the assignment.
                let hint = written;
                self.assigned.push(name.clone());
                let place = value.span;
                let value = self.value_as(value, hint);
                self.assigned.pop();
                let declared = ty.map(|ty| self.local_type(ty));
                match declared {
                    Some(ty) => self.expect(ty, value, place),
                    None => self.check_not_only_nil(name, value, place),
                }
                let places = (span, target.span);
                self.declare_at(name, hint, InstrKind::Move(value), places);
                if let Some(ty) = declared {
                    self.set_declared(name, ty);
                    self.first_value(name, value);
                }
                return value;
            };
            let place = value.span;
            let hint = self.var_place(name, place);
            let value = self.value_as(value, hint);
            if let Some(ty) = ty {
                let ty = self.local_type(ty);
                self.expect(ty, value, place);
            }
            self.write(level, var, cell, value, span);
            return value;
        }

        let Some((level, var, cell)) = known else {
            let message = self.file_var(name).unwrap_or_else(|| {
                format!("there is no variable `{name}` yet, first write `{name} = ...`")
            });
            self.cx.error(target.span, message);
            return self.value(value);
        };
        let old = self.read(level, var, cell, target.span);
        let old = self.emit(old, target.span);
        if op == Op::CoalesceAssign {
            let key = (self.code(level).id, var);
            let hint = self.var_place(name, value.span);
            return self.or_else(old, target.span, Some(key), |b| {
                let value = b.value_as(value, hint);
                b.write(level, var, cell, value, span);
                value
            });
        }
        let new = self.combine(op, old, value, span);
        self.write(level, var, cell, new, span);
        new
    }

    fn is_param(&self, name: &str) -> bool {
        let params = self.def.iter().flat_map(|def| &def.params);
        params.into_iter().any(|param| param.name == name)
    }

    /// `items[i] = x`, `items[i] += x` and `items[i] ??= x`: the array and the index are computed
    /// once.
    fn assign_index(
        &mut self,
        array: &Expr,
        args: &[Expr],
        place: Span,
        op: Op,
        value: &Expr,
        span: Span,
    ) -> VarId {
        if self.is_env(array) {
            self.assign_env(args, value, place);
            return self.emit(InstrKind::Nil, span);
        }
        let table = self.shared_table(array);
        if table.is_some() && op != Op::Assign {
            return self.no_compound(array, op, place, value);
        }
        let target = match table {
            Some(id) => self.table_place(id, array.span),
            None => self.place(array),
        };
        self.check_table_copy(array, target, place);
        let written = self.indexes(args);
        let literal = self.literal(value);
        let (key, item) = match table {
            Some(id) => self.table_places(id),
            None => self.index_places(target, array),
        };
        let last = args.len();
        let args = args.iter().enumerate().map(|(i, arg)| {
            let own = self.operand_place(target, (None, "[]="), i, arg);
            self.operand_value(target, (None, "[]="), i, (arg, own.unwrap_or(key)))
        });
        let args: Vec<VarId> = args.collect();
        let own = self.operand_place(target, (None, "[]="), last, value);
        let item = own.unwrap_or(item);
        let write = |b: &mut Self, new: VarId, literal: Literal| {
            let (mut args, mut written) = (args.clone(), written.clone());
            written.add(args.len(), literal);
            args.push(new);
            if table.is_some() {
                let sent = b.sent_all(args.into_iter().map(Some).collect(), value.span);
                args = sent.into_iter().flatten().collect();
            }
            let write = InstrKind::SetIndex {
                target,
                args,
                written,
            };
            b.emit(write, place);
            new
        };
        if op == Op::Assign {
            let new = self.operand_value(target, (None, "[]="), last, (value, item));
            return write(self, new, literal);
        }
        let read = InstrKind::Index {
            target,
            args: args.clone(),
            written: written.clone(),
        };
        let old = self.emit(read, place);
        if op == Op::CoalesceAssign {
            // In a dynamic file the value stays as it is.
            let is_dynamic = self.cx.is_dynamic(span);
            let item = match self.cx.without_nil(self.f.vars[target].ty).class() {
                _ if is_dynamic => Ty::Unknown,
                Some(class) if item == Ty::Unknown => self.written_by_index(class, value),
                _ => item,
            };
            return self.or_else(old, place, None, |b| {
                let new = b.value_as(value, item);
                write(b, new, literal)
            });
        }
        let new = self.combine(op, old, value, span);
        write(self, new, Literal::Other)
    }

    /// The new value for `+=` and other compound assignments.
    fn combine(&mut self, op: Op, left: VarId, value: &Expr, span: Span) -> VarId {
        if let Some((place, text)) = self.f.compound_target.clone() {
            if !text.contains("...") {
                let is_var = false;
                self.f
                    .sources
                    .entry(left)
                    .or_insert(Source { text, is_var });
            }
            self.needs_type(left, place);
        }
        let literal = self.literal(value);
        let op = compound(op);
        let hint = if op == BinaryOp::Push {
            self.pushed_place(left, None, span)
        } else {
            Ty::Unknown
        };
        let own = self.operand_place(left, (Some(op), ""), 0, value);
        let hint = own.unwrap_or(hint);
        let right = self.operand_value(left, (Some(op), ""), 0, (value, hint));
        let left = if op == BinaryOp::Push {
            // An own `<<` changes the struct. A copy that was read is fine: the result is written
            // back.
            let copy = InstrKind::Copy(left);
            self.emit(InstrKind::Place(Box::new(copy)), span)
        } else {
            left
        };
        let binary = InstrKind::Binary {
            op,
            left,
            right,
            literal,
        };
        self.emit(binary, span)
    }

    // Expressions

    fn value(&mut self, expr: &Expr) -> VarId {
        self.value_as(expr, Ty::Unknown)
    }

    /// The value for a place with a written type: there an integer from the code becomes a float, a
    /// symbol becomes an `enum` variant, and for a lambda the number of parameters is checked.
    fn value_as(&mut self, expr: &Expr, hint: Ty) -> VarId {
        let value = self.compute(expr, hint);
        self.f.places.insert(value, expr.span);
        self.see(expr.span, value);
        self.note_source(expr, value);
        value
    }

    fn compute(&mut self, expr: &Expr, hint: Ty) -> VarId {
        let span = expr.span;
        let kind = match &expr.kind {
            ExprKind::Nil => InstrKind::Nil,
            ExprKind::Bool(value) => InstrKind::Bool(*value),
            ExprKind::Int(value) => self.int(*value, false, hint, span),
            ExprKind::Float(value) => InstrKind::Float(*value),
            ExprKind::Symbol(name) => match self.cx.without_nil(hint) {
                Ty::Enum(id) => self.symbol_variant(id, name, span),
                _ => {
                    // `x.send(:name)`.
                    if self.is_dynamic {
                        self.want_ready_extension(Ty::Unknown, name);
                    }
                    InstrKind::Symbol(name.as_str().into())
                }
            },
            ExprKind::Str(pieces) => self.string(pieces, span),
            // The copy is needed so that an assignment later in the same line does not change the
            // value.
            ExprKind::Local(name) if self.type_param(expr).is_some() => {
                let message = format!(
                    "`{name}` is a type, not a value. It can only be passed on: to a parameter \
                     `Type(T)` and to `JSON.parse`"
                );
                self.cx.error(span, message);
                InstrKind::Nil
            }
            ExprKind::Local(name) => match self.local(name) {
                Some((level, LocalKind::Var { id, cell, .. })) => {
                    let (id, cell) = (*id, *cell);
                    self.read(level, id, cell, span)
                }
                Some((_, LocalKind::Block { .. })) => {
                    let message = format!(
                        "a block cannot be saved, it can only be called, `{name}.call(...)`, or \
                         passed on, `&{name}`"
                    );
                    self.cx.error(span, message);
                    InstrKind::Nil
                }
                Some((_, LocalKind::Call { of_test, .. })) => {
                    let message = only_calls(name, *of_test);
                    self.cx.error(span, message);
                    InstrKind::Nil
                }
                Some((_, LocalKind::Method)) => return self.marked_method(name, hint, span),
                None => self.unknown_name(name, span),
            },
            ExprKind::Name(name) => {
                self.f.call_place = hint;
                return self.bare_name(name, span);
            }
            // The error stands where the second name is declared.
            ExprKind::Const(_) | ExprKind::Path { .. } if self.is_wrong_name(expr) => {
                return self.emit_typed(InstrKind::Nil, told(), span);
            }
            ExprKind::Const(_) | ExprKind::Path { .. } => self.constant(expr),
            // The parser lets it only before a dot.
            ExprKind::Applied(_) => InstrKind::Nil,
            ExprKind::Type(ty) => {
                let message = format!("`{}` is a type, not a value", text(ty));
                // The argument of an unknown method can be read twice.
                if self.cx.errors.iter().all(|error| error.span != span) {
                    self.cx.error(span, message);
                }
                InstrKind::Nil
            }
            ExprKind::Unary { op, value } => match (op, &value.kind) {
                (Op::Minus, ExprKind::Int(value)) => self.int(*value, true, hint, span),
                (Op::Minus, ExprKind::Float(value)) => InstrKind::Float(-value),
                // `-dbg(2)` is the same as `-2`.
                (Op::Minus, _) if self.literal(expr) == Literal::Int => {
                    InstrKind::Unary(UnaryOp::Neg, self.value_as(value, hint))
                }
                (Op::Minus, _) => InstrKind::Unary(UnaryOp::Neg, self.value(value)),
                (Op::Tilde, _) => InstrKind::Unary(UnaryOp::BitNot, self.value(value)),
                _ => {
                    let tested = self.negation(value, span);
                    return self.joined_condition(tested);
                }
            },
            ExprKind::Binary {
                op: Op::Coalesce,
                left,
                right,
            } => return self.coalesce(left, right, hint),
            ExprKind::Binary { op, left, right } => return self.binary(*op, left, right, span),
            ExprKind::Call { .. } | ExprKind::Super { .. } => {
                return match self.inside_dbg(expr) {
                    Some(value) => self.dbg(value, hint, span),
                    None => self.any_call(expr, hint),
                };
            }
            ExprKind::Chain(inner) => return self.chain(inner, Self::value, span),
            ExprKind::If {
                branches,
                otherwise,
            } => {
                let result = self.var(None);
                self.if_else(branches, otherwise.as_ref(), Some(result), hint, span);
                return result;
            }
            ExprKind::Ternary { condition, yes, no } => {
                return self.ternary(condition, [yes, no], hint);
            }
            ExprKind::Case { value, branches } => {
                let result = self.var(None);
                self.case(value.as_deref(), branches, Some(result), hint, span);
                return result;
            }
            ExprKind::Begin(begin) => {
                let result = self.var(None);
                self.begin(begin, Some(result), hint, span);
                return result;
            }
            ExprKind::Assign {
                target,
                ty,
                op,
                value,
            } => InstrKind::Copy(self.assign(target, ty.as_deref(), *op, value, span)),
            ExprKind::Unpack { slots, value } => InstrKind::Copy(self.unpack(slots, value, span)),
            ExprKind::While { .. }
            | ExprKind::For { .. }
            | ExprKind::Return(_)
            | ExprKind::Break(_)
            | ExprKind::Next(_)
            | ExprKind::Raise(_)
            | ExprKind::Def(_)
            | ExprKind::Class(_)
            | ExprKind::Enum(_)
            | ExprKind::Module(_)
            | ExprKind::Extend(_)
            | ExprKind::Patch(_)
            | ExprKind::Use(_)
            | ExprKind::Decorator(_)
            | ExprKind::Macro(_)
            | ExprKind::Assert(_)
            | ExprKind::Expect(_)
            | ExprKind::Debugger(_)
            | ExprKind::RustCode
            | ExprKind::Test(_)
            | ExprKind::TestSetup(_)
            | ExprKind::Shared(_)
            | ExprKind::Matcher(_)
            | ExprKind::Factory(_)
            | ExprKind::Config(_)
            | ExprKind::Table(_)
            | ExprKind::TypeName(_)
            | ExprKind::Supervisor(_)
            | ExprKind::OnError(_)
            | ExprKind::Group(_) => {
                self.statement(expr);
                InstrKind::Nil
            }
            ExprKind::SelfRef => return self.self_value(span),
            ExprKind::Array(items) => return self.new_array(items, hint, span),
            ExprKind::Hash(pairs) => return self.new_hash(pairs, hint, span),
            ExprKind::Set(items) => return self.new_set(items, hint, span),
            ExprKind::Tuple(parts) => return self.new_tuple(parts, hint, span),
            ExprKind::Index { target, args } => match self.shared_table(target) {
                Some(id) => return self.read_table(id, target, args, span),
                None => {
                    let read = self.index(target, args);
                    let value = self.emit(read, span);
                    return self.operator_as_text_sees("[]", target, value);
                }
            },
            ExprKind::Range {
                start,
                end,
                exclusive,
            } => InstrKind::Range {
                start: start.as_ref().map(|start| self.bound(start)),
                end: end.as_ref().map(|end| self.bound(end)),
                exclusive: *exclusive,
            },
            ExprKind::Splat(value) => {
                let value = self.value(value);
                let array = self.emit(InstrKind::Splat(value), span);
                self.f.stars.insert(array, self.f.vars[value].ty);
                return array;
            }
            ExprKind::Quote(quote) => return self.quote(quote, span),
            ExprKind::Stub(stub) => return self.stub(stub, span),
            ExprKind::Timer(timer) => return self.timer(timer, span),
            ExprKind::Lambda(lambda) => {
                let ty = self.cx.types.lambda(hint);
                if let Some(ty) = &ty {
                    self.check_lambda_params(lambda, ty, span);
                }
                let place = ty.map(|ty| BlockPlace::of(&ty)).unwrap_or_default();
                return self.lambda(lambda, &place, span);
            }
            ExprKind::Old(_) => return self.read_old(span),
            ExprKind::Rescue { value, fallback } => {
                return self.rescue_in_line(value, fallback, hint, span);
            }
        };
        self.emit(kind, span)
    }

    /// What `Shop` or `Shop::Item` means. `None` if there is no such name or it is another
    /// expression.
    fn named(&self, expr: &Expr) -> Option<Named> {
        let ExprKind::Applied(ty) = &expr.kind else {
            return self.cx.find_path(self.scope, &path_names(expr)?).ok();
        };
        let TypeKind::Named { path, .. } = &ty.kind else {
            return None;
        };
        let names: Vec<&str> = path.iter().map(String::as_str).collect();
        let named = self.cx.find_path(self.scope, &names).ok()?;
        let base = self.cx.base_of(named)?;
        let ty = match self.cx.written(self.scope, ty) {
            Ty::Unknown => self.cx.with_unknown(base),
            ty => ty,
        };
        Some(named_by(ty, named))
    }

    /// The value of a constant, and for a class, a module or an unknown name an error.
    fn constant(&mut self, expr: &Expr) -> InstrKind {
        let Some(path) = path_names(expr) else {
            let message = "only the name of a module or a class can stand before `::`";
            self.cx.error(expr.span, message);
            return InstrKind::Nil;
        };
        let message = match self.cx.find_path(self.scope, &path) {
            Ok(Named::Const(id)) => return self.read_constant(id, expr.span),
            Ok(Named::Class(id)) if self.cx.classes[id].single.is_some() => {
                return InstrKind::Single(id);
            }
            Ok(Named::Class(id)) if self.cx.pool(id).is_some() => {
                let name = &self.cx.classes[id].name;
                format!(
                    "`{name}` is a `pool` of actors, not one of them. Call a method, a free actor \
                     will answer: `{name}.name(...)`"
                )
            }
            Ok(Named::Class(id)) => self.cx.classes[id].not_a_value(),
            Ok(Named::Enum(id)) => self.cx.enums[id].not_a_value(),
            Ok(Named::Module(scope)) => {
                let name = &self.cx.scopes[scope].name;
                format!(
                    "`{name}` is a module, not a value. Call a function like this: `{name}.name`"
                )
            }
            Ok(Named::Table(id)) => not_a_value(&self.cx.constants[id].name),
            Ok(Named::Root) => supervisors::NOT_A_VALUE.into(),
            Ok(Named::TypeName(id)) => self.cx.not_a_name(id),
            Err(Missing::Error(message)) => message,
            Err(Missing::Told | Missing::Parent(_)) => return InstrKind::Nil,
        };
        self.cx.error(expr.span, message);
        InstrKind::Nil
    }

    fn index(&mut self, target: &Expr, args: &[Expr]) -> InstrKind {
        if self.is_env(target) {
            return self.env(target, args);
        }
        let place = self.place(target);
        let (key, _) = self.index_places(place, target);
        // A read compares the key with `==`, so a number stays as it is.
        let key = self.compared_place(key);
        InstrKind::Index {
            target: place,
            args: args
                .iter()
                .enumerate()
                .map(|(i, arg)| {
                    let own = self.operand_place(place, (None, "[]"), i, arg);
                    self.operand_value(place, (None, "[]"), i, (arg, own.unwrap_or(key)))
                })
                .collect(),
            written: self.indexes(args),
        }
    }

    /// What stands before a dot, `[ ]` or `<<`. A struct is not copied here: it may be changed
    /// right in place. The result of a call and of other expressions is already a copy.
    fn place(&mut self, expr: &Expr) -> VarId {
        self.place_as(expr, Ty::Unknown)
    }

    /// `hint` is for a value that has no place.
    fn place_as(&mut self, expr: &Expr, hint: Ty) -> VarId {
        let value = self.place_itself(expr, hint);
        self.f.places.entry(value).or_insert(expr.span);
        self.see(expr.span, value);
        self.note_source(expr, value);
        value
    }

    fn place_itself(&mut self, expr: &Expr, hint: Ty) -> VarId {
        let span = expr.span;
        let read = match &expr.kind {
            ExprKind::SelfRef if self.has_self() => return self.object(span),
            // It is not a value, `value_as` tells about it.
            ExprKind::Local(name) if self.type_local(name).is_some() => {
                return self.value_as(expr, hint);
            }
            ExprKind::Local(name) => match self.local(name) {
                Some((level, LocalKind::Var { id, cell, .. })) => {
                    let (id, cell) = (*id, *cell);
                    self.read(level, id, cell, span)
                }
                _ => return self.value_as(expr, hint),
            },
            ExprKind::Const(_) | ExprKind::Path { .. } => match self.named(expr) {
                Some(Named::Const(id)) => self.read_constant(id, span),
                named => match self.pool_of(named) {
                    Some(id) => return self.emit(InstrKind::Pool(id), span),
                    None => return self.value_as(expr, hint),
                },
            },
            ExprKind::Name(name) => match self.own_field(name) {
                Some(field) if field.parent.is_some() => return self.parent_place(&field, span),
                Some(field) => self.field(&field, span),
                None if self.reads_extended(name) => {
                    let object = self.object(span);
                    let member = InstrKind::Member {
                        object,
                        name: name.as_str().into(),
                        path: name.as_str().into(),
                    };
                    return self.emit(member, span);
                }
                None => return self.value_as(expr, hint),
            },
            ExprKind::Index { target, args } => match self.shared_table(target) {
                Some(id) => return self.read_table(id, target, args, span),
                None => {
                    let read = InstrKind::Place(Box::new(self.index(target, args)));
                    let value = self.emit(read, span);
                    return self.operator_as_text_sees("[]", target, value);
                }
            },
            ExprKind::Call {
                receiver: Some(receiver),
                safe,
                name,
                args,
                block: None,
            } if args.is_empty()
                && !self.is_around_call(receiver)
                && !self.is_marked(receiver)
                && self.may_be_field(receiver, name) =>
            {
                let object = self.before_call(receiver, *safe);
                if !self.is_dynamic {
                    if let Some(sent) = self.beginning(object, (name, args, None), span) {
                        return sent;
                    }
                    self.check_sent(object, name, span);
                }
                if self.calls_extension(object, name) || self.sums_floats(object, name, span) {
                    let hint = Ty::Unknown;
                    return self.object_call(
                        Some(receiver),
                        object,
                        (name, args, None),
                        hint,
                        span,
                    );
                }
                let member = InstrKind::Member {
                    object,
                    name: name.as_str().into(),
                    path: path(expr).into(),
                };
                return self.emit(member, span);
            }
            ExprKind::Chain(inner) => return self.chain(inner, Self::place, span),
            _ => return self.value_as(expr, hint),
        };
        self.emit(InstrKind::Place(Box::new(read)), span)
    }

    /// Whether `receiver.name` may be a field. The rest is checked by a normal call.
    fn may_be_field(&self, receiver: &Expr, name: &str) -> bool {
        match &receiver.kind {
            ExprKind::SelfRef if self.has_self() && self.extended().is_some() => {
                self.own_method(name).is_none()
            }
            ExprKind::SelfRef => {
                self.has_self()
                    && self.own_method(name).is_none()
                    && self.hidden_method(name).is_none()
                    && self.own_field(name).is_some()
            }
            ExprKind::Const(_) | ExprKind::Path { .. } | ExprKind::Applied(_) => {
                let named = self.named(receiver);
                matches!(named, Some(Named::Const(_))) || self.calls_own_actor(named, name)
            }
            _ => name != "call",
        }
    }

    fn unsupported(&mut self, span: Span, what: &str) -> InstrKind {
        self.cx.unsupported(span, what);
        InstrKind::Nil
    }

    fn int(&mut self, value: u64, negative: bool, hint: Ty, span: Span) -> InstrKind {
        let wide = i128::from(value);
        let Ok(value) = i64::try_from(if negative { -wide } else { wide }) else {
            self.cx.error(span, "the number does not fit in `Int`");
            return InstrKind::Nil;
        };
        if self.cx.without_nil(hint) == Ty::Float {
            InstrKind::Float(value as f64)
        } else {
            InstrKind::Int(value)
        }
    }

    fn string(&mut self, pieces: &[StrPiece], span: Span) -> InstrKind {
        match pieces {
            [] => return InstrKind::Str("".into()),
            [StrPiece::Text(text)] => return InstrKind::Str(text.as_str().into()),
            _ => {}
        }
        let parts = pieces.iter().map(|piece| match piece {
            StrPiece::Text(text) => self.emit(InstrKind::Str(text.as_str().into()), span),
            StrPiece::Value(value) => self.value(value),
        });
        let mut parts: Vec<VarId> = parts.collect();
        // Converted to text when all the inserted values are computed.
        for (part, piece) in parts.iter_mut().zip(pieces) {
            if matches!(piece, StrPiece::Value(_)) {
                *part = self.emit(InstrKind::Text(*part), span);
            }
        }
        InstrKind::Concat(parts)
    }

    fn binary(&mut self, op: Op, left: &Expr, right: &Expr, span: Span) -> VarId {
        let op = match op {
            Op::AndAnd | Op::OrOr => {
                let tested = self.logic(op, left, right, span);
                return self.joined_condition(tested);
            }
            Op::Plus => BinaryOp::Add,
            Op::Minus => BinaryOp::Sub,
            Op::Star => BinaryOp::Mul,
            Op::Slash => BinaryOp::Div,
            Op::Percent => BinaryOp::Rem,
            Op::WrappingPlus => BinaryOp::WrappingAdd,
            Op::WrappingMinus => BinaryOp::WrappingSub,
            Op::WrappingStar => BinaryOp::WrappingMul,
            Op::EqEq => BinaryOp::Eq,
            Op::NotEq => BinaryOp::NotEq,
            Op::Less => BinaryOp::Less,
            Op::LessEq => BinaryOp::LessEq,
            Op::Greater => BinaryOp::Greater,
            Op::GreaterEq => BinaryOp::GreaterEq,
            Op::Compare => BinaryOp::Compare,
            Op::Shl => BinaryOp::Push,
            Op::Shr => BinaryOp::Shr,
            Op::Amp => BinaryOp::BitAnd,
            Op::Pipe => BinaryOp::BitOr,
            Op::Caret => BinaryOp::BitXor,
            _ => {
                let kind = self.unsupported(span, &format!("`{}`", op.text()));
                return self.emit(kind, span);
            }
        };
        let literal = self.literal(right);
        let receiver = left;
        let (left, hint) = if op == BinaryOp::Push {
            let place = self.place(left);
            self.check_table_copy(left, place, span);
            (place, self.pushed_place(place, Some(left), span))
        } else {
            let is_equal = matches!(op, BinaryOp::Eq | BinaryOp::NotEq);
            // An operator is a message too, and what `==` compares is a reference.
            let is_message = !is_equal && self.pool_of(self.named(left)).is_some();
            let value = if is_message {
                self.place(left)
            } else {
                self.value(left)
            };
            let ty = self.cx.without_nil(self.f.vars[value].ty);
            if is_equal && ty.is_collection() && !self.cx.is_dynamic(span) {
                (value, self.compared_place(ty))
            } else {
                (value, Ty::Unknown)
            }
        };
        let own = self.operand_place(left, (Some(op), ""), 0, right);
        let hint = own.unwrap_or(hint);
        let right = self.operand_value(left, (Some(op), ""), 0, (right, hint));
        let binary = InstrKind::Binary {
            op,
            left,
            right,
            literal,
        };
        let value = self.emit(binary, span);
        match op {
            BinaryOp::Push => self.operator_as_text_sees("<<", receiver, value),
            // Before other operators `self` is a value with the type of the mixin.
            _ => value,
        }
    }

    /// The place for a value put into this array in a dynamic file. Only for integers in the code, and only if
    /// `Array(Float)` is written for the variable: `prices << 1 << 2`, `prices[0] = 3`.
    fn item_hint(&mut self, mut array: &Expr) -> Ty {
        while let ExprKind::Binary {
            op: Op::Shl, left, ..
        } = &array.kind
        {
            array = left;
        }
        let ExprKind::Local(name) = &array.kind else {
            return Ty::Unknown;
        };
        let Some((_, LocalKind::Var { hint, .. })) = self.local(name) else {
            return Ty::Unknown;
        };
        let hint = *hint;
        let item = self.item_place(hint);
        if self.cx.without_nil(item) == Ty::Float {
            Ty::Float
        } else {
            Ty::Unknown
        }
    }

    // Calls

    /// Any call: of a function, a method, a lambda, a block or `super`.
    fn any_call(&mut self, expr: &Expr, hint: Ty) -> VarId {
        let span = expr.span;
        self.f.call_place = hint;
        match &expr.kind {
            ExprKind::Super {
                args,
                block,
                is_original: true,
            } => self.original_call(args.as_deref(), block.as_ref(), span),
            ExprKind::Super { args, block, .. } => {
                self.super_call(args.as_deref(), block.as_ref(), span)
            }
            ExprKind::Call {
                receiver: None,
                name,
                args,
                block,
                ..
            } => self.call(name, args, block.as_ref(), span),
            ExprKind::Call {
                receiver: Some(receiver),
                safe,
                name,
                args,
                block,
            } => {
                let call = (name.as_str(), &args[..], block.as_ref());
                self.dot_call(receiver, *safe, call, hint, span)
            }
            _ => unreachable!("only calls get here"),
        }
    }

    /// `receiver.name(...)`. `hint` is what is known about the place of its value.
    fn dot_call(
        &mut self,
        receiver: &Expr,
        safe: bool,
        (name, args, block): (&str, &[Arg], Option<&BlockArg>),
        hint: Ty,
        span: Span,
    ) -> VarId {
        if self.cx.in_macro && is_file(receiver) {
            return self.read_file(name, args, block, span);
        }
        if is_kernel(receiver) && !safe {
            return self.kernel(name, args, block, span);
        }
        if self.is_log(receiver) {
            return self.log(name, args, block, span);
        }
        if self.is_events(receiver) {
            return self.events(name, args, block, span);
        }
        if self.is_dzyga(receiver) {
            return self.dzyga(receiver, name, args, block, span);
        }
        if self.is_json(receiver) {
            return self.json(name, args, block, span);
        }
        if self.is_root(receiver) {
            return self.root_call(name, args, block, span);
        }
        if self.is_around_call(receiver) {
            return self.around_call(receiver, safe, (name, args, block), span);
        }
        if let Some(value) = self.of_method(receiver, safe, (name, args, block), span) {
            return value;
        }
        let is_by_name = self.cx.is_dynamic(span)
            && is_by_name(name)
            && self.own_method(name).is_none()
            && self.own_field(name).is_none()
            && self.hidden(name).is_none();
        if matches!(receiver.kind, ExprKind::SelfRef) && self.has_self() && !is_by_name {
            if futures::is_beginning(name) && !self.is_dynamic {
                let expected = self.f.async_at.take();
                let object = self.self_value(receiver.span);
                self.f.async_at = expected;
                if let Some(sent) = self.beginning(object, (name, args, block), span) {
                    return sent;
                }
            }
            return self.self_call(name, args, block, span);
        }
        if safe && self.safe_after_type(receiver, name, span) {
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        let named = if self.is_type_name(receiver) {
            self.receiver_type(receiver, name)
        } else {
            None
        };
        if named.is_none() && matches!(receiver.kind, ExprKind::Applied(_)) {
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        match named {
            _ if self.calls_own_actor(named, name) => {}
            Some(Named::Class(id)) => {
                let call = (name, args, block);
                return self.class_call(id, Some(receiver), call, span);
            }
            Some(Named::Enum(id)) => return self.variant_call(id, name, args, block, span),
            Some(Named::Module(scope)) => {
                let call = (name, args, block);
                return self.module_call(scope, receiver, call, span);
            }
            Some(Named::Table(id)) => {
                let call = (name, args, block);
                return self.table_call(id, receiver, call, hint, span);
            }
            Some(Named::Const(_) | Named::Root | Named::TypeName(_)) | None => {}
        }
        if let ExprKind::Local(block_name) = &receiver.kind
            && name.ends_with('!')
            && let Some((_, LocalKind::Block { .. })) = self.local(block_name)
        {
            let message = format!("a block has no method `{name}`{}", bang_hint(name));
            self.cx.error(span, message);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        if name == "call" {
            let call = CallValue {
                receiver,
                safe,
                args,
            };
            return self.call_value(&call, block, span);
        }
        let object = receiver;
        let receiver = self.before_call(receiver, safe);
        self.object_call(Some(object), receiver, (name, args, block), hint, span)
    }

    /// The same when the value before the dot is ready. `object` is how it is written, `None` for
    /// the object whose method the code is in.
    fn object_call(
        &mut self,
        object: Option<&Expr>,
        receiver: VarId,
        (name, args, block): (&str, &[Arg], Option<&BlockArg>),
        hint: Ty,
        span: Span,
    ) -> VarId {
        if !self.is_dynamic {
            if let Some(sent) = self.beginning(receiver, (name, args, block), span) {
                return sent;
            }
            self.check_sent(receiver, name, span);
        }
        if name == "with"
            && let Some(splat) = args.iter().find(|arg| arg.is_splat())
        {
            self.emit(InstrKind::CheckWith(receiver), splat.value.span);
        }
        let class = self.typed_class(receiver, span);
        let class = class.map(|id| self.cx.classes[id].clone());
        let signature = class.as_ref().and_then(|class| class.signature(name));
        let mut signature = signature.map(|signature| self.seen(name, &signature));
        if matches!(name, "as" | "to")
            && signature.is_none()
            && let Some(object) = object
            && let Some(ty) = self.cast_type(args, block)
        {
            return self.cast(object, receiver, name, &ty, span);
        }
        if let Some(value) = self.extension_call(receiver, (name, args, block), hint, span) {
            return value;
        }
        let whole = signature.clone();
        let mut infer = whole.as_ref().and_then(|whole| Infer::new(whole));
        let values = match (&signature, &class) {
            (Some(whole), _) if let Some(infer) = &mut infer => {
                let values = self.generic_args(whole, args, infer);
                signature = Some(Rc::new(infer.signature(&self.cx.types, whole)));
                values
            }
            (Some(signature), _) => {
                let mut order = Order::new(&signature.params);
                let hint = |(index, known)| signature.params.get(index).filter(|_| known);
                let params = args.iter().map(|arg| hint(order.next(arg)));
                let args = args.iter().zip(params);
                args.map(|(arg, param)| self.param_value(&arg.value, param))
                    .collect()
            }
            (None, Some(class)) if name == "with" => {
                let label = |arg: &Arg| self.written_to(class, &arg.name.as_ref()?.name);
                let hints: Vec<_> = args.iter().map(label).collect();
                self.hinted(args, hints.into_iter())
            }
            _ => {
                let place = self.wanted_place(receiver, name, hint, span);
                let args = args.iter();
                args.map(|arg| self.looked_up_value(&arg.value, place, name))
                    .collect()
            }
        };
        let is_loose = signature
            .as_ref()
            .is_some_and(|signature| signature.is_loose);
        let block_type = signature.and_then(|signature| signature.block.clone()?);
        let any = infer.as_ref().zip(whole.as_ref());
        let any = any.and_then(|(infer, whole)| self.block_result(infer, whole, hint));
        let block = match (block_type, block) {
            (Some(ty), Some(block)) => {
                self.check_block_params(name, ty.params.len(), block);
                let place = BlockPlace {
                    written: false,
                    ..BlockPlace::of(&ty)
                };
                let place = place.with_result(any);
                self.block_arg(name, block, &place.loose(is_loose))
            }
            (None, Some(block)) if is_loose => {
                self.block_arg(name, block, &BlockPlace::default().loose(true))
            }
            (_, Some(block)) => {
                let place = self.builtin_place(receiver, name, &values, block, hint, span);
                let source = self.block_arg(name, block, &place);
                self.check_ready_key(receiver, name, span);
                source
            }
            (_, None) => None,
        };
        let is_sum = block.is_none() && self.sums_floats(receiver, name, span);
        let is_array = matches!(self.f.vars[receiver].ty, Ty::Array(_));
        let is_ready = is_sum && is_array && args.is_empty();
        let call = if is_ready {
            InstrKind::Sum(receiver)
        } else {
            self.method_call(receiver, name, values, args, block)
        };
        let found = infer.zip(whole);
        let found = found.map(|(infer, whole)| self.finish_infer(infer, &whole, hint, span));
        let value = self.emit_typed_call(call, None, found, span);
        if is_sum && !is_ready {
            self.float_from_sum(value, span)
        } else {
            value
        }
    }

    /// Whether this is `sum` of elements of type `Float` in a file with checked types. The sum of
    /// an empty collection is `0.0` then, and the collection itself does not know what could lie
    /// in it.
    fn sums_floats(&self, items: VarId, name: &str, span: Span) -> bool {
        let ty = self.f.vars[items].ty;
        without_super(name) == "sum"
            && !self.cx.is_dynamic(span)
            && self.has_ready(ty, name)
            && self.ready_items(ty) == Some(Ty::Float)
    }

    /// `sum` that is found at run time gives the integer 0 if there are no elements. Minus `0.0`
    /// makes `0.0` of it, and every `Float` stays the same, `-0.0` too.
    fn float_from_sum(&mut self, sum: VarId, span: Span) -> VarId {
        let zero = self.emit(InstrKind::Float(0.0), span);
        let binary = InstrKind::Binary {
            op: BinaryOp::Sub,
            left: sum,
            right: zero,
            literal: Literal::Other,
        };
        let value = self.emit(binary, span);
        self.f.vars[sum].ty = Ty::Dynamic;
        value
    }

    /// What the block of `group_by` gives must fit as a key.
    fn check_ready_key(&mut self, receiver: VarId, name: &str, span: Span) {
        if without_super(name) != "group_by"
            || self.cx.is_dynamic(span)
            || !self.has_ready(self.f.vars[receiver].ty, name)
        {
            return;
        }
        let gives = self.f.ready.as_ref().map(|ready| ready.gives);
        if let Some(message) = gives.and_then(|key| self.cx.key_problem(key)) {
            self.type_error(span, message);
        }
    }

    /// Values of arguments with what is known about them.
    fn hinted(&mut self, args: &[Arg], hints: impl Iterator<Item = Option<Ty>>) -> Vec<VarId> {
        let args = args.iter().zip(hints);
        args.map(|(arg, hint)| self.value_as(&arg.value, hint.unwrap_or_default()))
            .collect()
    }

    /// A name without parentheses that is not a variable: a field, a method or a function without
    /// arguments, or a typo.
    fn bare_name(&mut self, name: &str, span: Span) -> VarId {
        if let Some(field) = self.own_field(name) {
            let value = self.read_field(&field, span);
            return self.as_text_sees(name, value);
        }
        let is_own = self.own_method(name).is_some() || self.own_library(name);
        if is_own {
            return self.call(name, &[], None, span);
        }
        if self.in_extended(name) {
            let hint = std::mem::take(&mut self.f.call_place);
            let object = self.object(span);
            return self.object_call(None, object, (name, &[], None), hint, span);
        }
        let known = self.class_rule(name).is_some()
            || self.cx.function(self.scope, name).is_some()
            || BUILTINS.contains(&name)
            || self.is_assert_raises(name, span);
        if known {
            return self.call(name, &[], None, span);
        }
        let kind = self.unknown_name(name, span);
        self.emit(kind, span)
    }

    /// The package whose code this is.
    fn package(&self) -> Package {
        self.cx.package_of(self.file)
    }

    /// The error about a file variable in the value of a constant when tests are run.
    fn file_var(&self, name: &str) -> Option<String> {
        self.file_vars.iter().any(|var| var == name).then(|| {
            let constant = name.to_uppercase();
            let place = if self.cx.in_console {
                "the console"
            } else {
                "`dzyga test`"
            };
            format!(
                "`{name}` is a variable, but commands of the file do not run in {place}. \
                 Make it a constant too: `{constant} = ...`"
            )
        })
    }

    fn unknown_name(&mut self, name: &str, span: Span) -> InstrKind {
        let message = if self.assigned.iter().any(|new| new == name) {
            format!("there is no variable `{name}` yet, it will appear after this assignment")
        } else if let Some(message) = self.file_var(name) {
            message
        } else if let Some(class) = self.factory
            && self.cx.classes[class].field(name).is_some()
        {
            format!("`{name}` is a field, values of a factory do not see each other")
        } else if let Some(message) = self.hidden(name).or_else(|| self.through_self(name)) {
            message
        } else if let Some(hint) = ruby_hint(name) {
            hint
        } else {
            let hint = self.no_abstract(name);
            let hint = hint.unwrap_or_else(|| self.cx.macro_advice(name, span));
            let hint = hint + &bang_hint(name);
            format!("unknown name `{name}`: there is no variable or function called that{hint}")
        };
        self.cx.error(span, message);
        InstrKind::Nil
    }

    fn call(&mut self, name: &str, args: &[Arg], block: Option<&BlockArg>, span: Span) -> VarId {
        if let Some(signature) = self.own_method(name) {
            return self.call_method(name, &signature, args, block, span);
        }
        if self.own_library(name) {
            return self.library_call(name, args, block, span);
        }
        if self.reads_extended(name) {
            self.cx.error(span, no_field_args(name));
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        if self.in_extended(name) {
            let hint = std::mem::take(&mut self.f.call_place);
            let object = self.object(span);
            return self.object_call(None, object, (name, args, block), hint, span);
        }
        match self.class_rule(name) {
            Some(ClassRule::Call(id)) => {
                return self.class_call(id, None, (name, args, block), span);
            }
            Some(ClassRule::Wrong(message)) => {
                self.cx.error(span, message);
                self.check_rest(name, args, block);
                return self.emit(InstrKind::Nil, span);
            }
            None => {}
        }
        if let Some(signature) = self.cx.function(self.scope, name) {
            let signature = self.seen(name, &signature);
            return self.call_function(name, &signature, None, args, block, span);
        }
        if self.is_assert_raises(name, span) {
            return self.assert_raises(args, block, span);
        }
        if self.is_factory_word(name) {
            return self.factory_call(name, args, block, span);
        }
        if name == "compile_error" {
            return self.compile_error(args, block, span);
        }
        self.builtin_call(name, args, block, span)
    }

    /// A call of a built-in function: no function of the program has this name, or it does not
    /// matter. Any other name is an error.
    fn builtin_call(
        &mut self,
        name: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        if name == marks::MARKS {
            return self.marks(args, block, span);
        }
        let values: Vec<VarId> = args.iter().map(|arg| self.value(&arg.value)).collect();
        if BUILTINS.contains(&name) {
            for arg in args {
                if let Some(label) = &arg.name {
                    let message = format!("`{name}` has no parameter `{}`", label.name);
                    self.cx.error(arg.value.span, message);
                }
            }
        } else if self.own_field(name).is_some() {
            let message = if self.in_group() {
                format!("`{name}` is a `let`, it takes no arguments and no block")
            } else {
                no_field_args(name)
            };
            self.cx.error(span, message);
        } else if let Some(message) = self.hidden(name).or_else(|| self.through_self(name)) {
            self.cx.error(span, message);
        } else {
            let message = match ruby_hint(name) {
                Some(message) => message,
                None if is_by_name(name) && self.has_self() && self.cx.is_dynamic(span) => {
                    format!("there is no function `{name}`, write `self.{name}(...)`")
                }
                None if name == "env" => "`env` is only for fields of `config`. Everywhere else \
                                          read a variable like this: `ENV[\"HOME\"]`"
                    .into(),
                None => format!(
                    "there is no function `{name}`{}{}",
                    self.cx.macro_advice(name, span),
                    bang_hint(name)
                ),
            };
            self.cx.error(span, message);
        }
        if name == "loop" {
            return self.loop_forever(args, block, span);
        }
        self.method_block(name, block);
        if let Some(block) = block
            && BUILTINS.contains(&name)
        {
            self.no_block(name, block);
        }
        if name == "panic" && args.iter().any(Arg::is_splat) {
            self.no_splats(name, args);
            return self.emit(InstrKind::Nil, span);
        }
        if name == "panic" {
            let [value] = values[..] else {
                let message = "`panic` must have one argument: `panic \"text\"`";
                self.cx.error(span, message);
                return self.emit(InstrKind::Nil, span);
            };
            let text = self.emit(InstrKind::Text(value), span);
            return self.emit(InstrKind::Panic(text), span);
        }
        // Another error in the call has already been reported.
        let told = block.is_some() || args.iter().any(|arg| arg.name.is_some());
        if name == "exit" {
            return self.exit(&values, args, told, span);
        }
        if name == "gets" {
            for arg in args.iter().filter(|arg| arg.name.is_none()) {
                self.cx.error(arg.value.span, "`gets` takes no arguments");
            }
            let Some(error) = self.cx.library_class("InputError") else {
                // Everything is done once more together with `InputError`.
                return self.emit(InstrKind::Nil, span);
            };
            return self.emit(InstrKind::Gets { error }, span);
        }
        // A correct `dbg` call has already been taken by `value_as`.
        if name == "dbg" {
            if !told {
                let message = "`dbg` must have one ordinary argument: `dbg(x)`";
                self.cx.error(span, message);
            }
            return self.emit(InstrKind::Nil, span);
        }
        if args.iter().any(Arg::is_splat) {
            return self.puts_spread(values, args, span);
        }
        let Some((last, before)) = values.split_last() else {
            return self.emit(InstrKind::Puts(None), span);
        };
        for value in before {
            self.puts(*value, span);
        }
        self.puts(*last, span)
    }

    /// `exit` and `exit code`. `told` means that another error in the call has been reported.
    fn exit(&mut self, values: &[VarId], args: &[Arg], told: bool, span: Span) -> VarId {
        let code = match values {
            _ if args.iter().any(Arg::is_splat) => {
                self.no_splats("exit", args);
                return self.emit(InstrKind::Nil, span);
            }
            [] => self.emit(InstrKind::Int(0), span),
            [code] => *code,
            _ => {
                if !told {
                    let message = "`exit` takes one argument, the exit code: `exit 1`";
                    self.cx.error(span, message);
                }
                return self.emit(InstrKind::Nil, span);
            }
        };
        self.emit(InstrKind::Exit(code), span)
    }

    fn puts(&mut self, value: VarId, span: Span) -> VarId {
        let text = self.emit(InstrKind::Text(value), span);
        self.emit(InstrKind::Puts(Some(text)), span)
    }

    /// `Shop.format(50)`
    fn module_call(
        &mut self,
        scope: ScopeId,
        receiver: &Expr,
        (name, args, block): (&str, &[Arg], Option<&BlockArg>),
        span: Span,
    ) -> VarId {
        let module = &self.cx.scopes[scope];
        // Code of a macro calls a function that is directly in a file.
        let full_name = match &*module.name {
            "" => name.to_string(),
            module => format!("{module}.{name}"),
        };
        if let Some(signature) = module.functions.get(name).cloned() {
            if let Some(message) = self.closed_function(&module.name, name, &signature) {
                self.cx.error(span, message);
                self.check_rest(name, args, block);
                return self.emit(InstrKind::Nil, span);
            }
            let signature = self.seen(name, &signature);
            return self.call_function(&full_name, &signature, None, args, block, span);
        }
        let advice = self.advice_from_top(Named::Module(scope), Some(receiver), name);
        let message = format!(
            "module `{}` has no function `{name}`{advice}{}",
            module.name,
            bang_hint(name)
        );
        self.cx.error(span, message);
        self.check_rest(name, args, block);
        self.emit(InstrKind::Nil, span)
    }

    /// A method has `object`: it is its `self`. `written` is the name for errors, as in the call.
    fn call_function(
        &mut self,
        name: &str,
        signature: &Signature,
        object: Option<VarId>,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let place = std::mem::take(&mut self.f.call_place);
        let of_class = self.f.of_class.take();
        let mut added = self.f.added.take();
        let whole = signature;
        let mut infer = Infer::new(whole);
        if let (Some(infer), Some(on), Some(object)) = (&mut infer, whole.on, object) {
            self.learn_self(infer, on, object);
        }
        let values = infer
            .as_mut()
            .map(|infer| self.generic_args(whole, args, infer));
        let known = infer
            .as_ref()
            .map(|infer| infer.signature(&self.cx.types, whole));
        let signature = known.as_ref().unwrap_or(whole);
        let ready = values.map(|values| ReadyArgs {
            values,
            infer: infer.as_ref().expect("the values are ready because of it"),
            whole,
        });
        let given = self.arguments(name, signature, args, ready, added.as_deref_mut(), span);
        let mut own_args = None;
        let object = match added {
            Some(added) => {
                let args = args.iter().filter(|arg| !added.takes(arg));
                own_args = Some(args.cloned().collect::<Vec<Arg>>());
                Some(self.seed(*added, span))
            }
            None => object,
        };
        let args = own_args.as_deref().unwrap_or(args);
        let any = infer
            .as_ref()
            .and_then(|infer| self.block_result(infer, whole, place));
        let spread_rest = self.spread_rest(signature, args, &given.written);
        if args.iter().any(Arg::is_splat) && spread_rest.is_none() {
            let call = SpreadCall::Function {
                func: signature.id,
                name: name.into(),
                object,
                params: signature.describe_params(&self.cx.types),
            };
            let block = self.passed_block(name, signature, block, any, span);
            let call = self.spread(call, given.written, args, block);
            let found = infer.map(|infer| self.finish_infer(infer, whole, place, span));
            let gives = give_types(found.as_ref(), &self.cx.types, whole).gives;
            self.f.of_class = of_class;
            return self.emit_typed_call(call, Some(gives), found, span);
        }
        let mut rest = Some(given.rest);
        let mut ready: Vec<VarId> = object.into_iter().collect();
        let mut defaults = Vec::new();
        for (param, value) in signature.params.iter().zip(given.params) {
            let value = match (value, param.default) {
                _ if let Some(items) = spread_rest.clone().filter(|_| param.rest) => {
                    let ty = self.cx.array_of(param.ty);
                    self.emit_typed(items, ty, span)
                }
                _ if param.rest => {
                    let items = rest.take().unwrap_or_default();
                    self.rest_array(items, param.ty, span)
                }
                (Some(value), _) => value,
                (None, Some(default)) => {
                    let call = InstrKind::Call {
                        func: default,
                        args: ready.clone(),
                        block: None,
                    };
                    let ty = if whole.is_loose {
                        Ty::Dynamic
                    } else {
                        param.ty
                    };
                    let value = self.emit_typed_call(call, Some(ty), None, span);
                    defaults.push(value);
                    value
                }
                // This has already been reported.
                (None, None) => self.emit(InstrKind::Nil, span),
            };
            ready.push(value);
        }
        let call = InstrKind::Call {
            func: signature.id,
            args: ready,
            block: self.passed_block(name, signature, block, any, span),
        };
        let found = infer.map(|infer| self.finish_infer(infer, whole, place, span));
        // The value by default is computed with the same `T`.
        if of_class.is_some() || found.is_some() {
            let forall = found.as_ref();
            let forall = forall.map(|found| (found.params.clone(), found.types.as_slice().into()));
            let known = Rc::new(Known {
                of: of_class,
                class: None,
                forall,
            });
            let known = defaults.into_iter().map(|value| (value, known.clone()));
            self.f.given_types.extend(known);
        }
        let gives = give_types(found.as_ref(), &self.cx.types, whole).gives;
        self.f.of_class = of_class;
        self.emit_typed_call(call, Some(gives), found, span)
    }

    /// Checks the arguments and matches them to parameters. After `*items` the place of an ordinary
    /// argument is unknown, so not all `params` are filled here, and the call itself checks the
    /// rest.
    /// `ready` are the values of a function with `forall`. `added` takes the arguments that are for
    /// fields and not for parameters.
    fn arguments(
        &mut self,
        name: &str,
        signature: &Signature,
        args: &[Arg],
        ready: Option<ReadyArgs>,
        mut added: Option<&mut AddedFields>,
        span: Span,
    ) -> Given {
        let params = &signature.params;
        let mut order = Order::new(params);
        let rest = order.rest;
        let spread = args.iter().any(Arg::is_splat);
        let mut given = Given {
            params: vec![None; params.len()],
            rest: Vec::new(),
            written: Vec::new(),
        };
        for (i, arg) in args.iter().enumerate() {
            if let Some(added) = added.as_deref_mut().filter(|added| added.takes(arg)) {
                self.added_arg(added, arg);
                continue;
            }
            let (index, known) = order.next(arg);
            let known_value = ready.as_ref().map(|ready| ready.values[i]);
            if arg.is_splat() {
                let value = known_value.unwrap_or_else(|| self.value(&arg.value));
                given.written.push(value);
                continue;
            }
            let to_rest = rest == Some(index);
            let param = params.get(index).filter(|_| known);
            let value = known_value.unwrap_or_else(|| self.param_value(&arg.value, param));
            if let Some(param) = params.get(index).filter(|_| known) {
                let what = ready
                    .as_ref()
                    .map(|ready| self.explain_found(ready.whole.params[index].ty, ready.infer));
                let what = what.unwrap_or_default();
                if signature.is_loose {
                    self.give_away(value, arg.value.span);
                } else {
                    self.expect_in(&what, param.ty, value, arg.value.span);
                }
            }
            given.written.push(value);
            if to_rest && arg.name.is_none() {
                given.rest.push(value);
                continue;
            }
            let mut place = arg.value.span;
            let problem = match (given.params.get_mut(index), &arg.name) {
                (Some(_), Some(label)) if to_rest => {
                    place = label.span();
                    rest_by_name(&label.name)
                }
                // An ordinary argument takes at least this parameter, with `*items` or without.
                (Some(slot @ None), _) => {
                    *slot = Some(value);
                    continue;
                }
                (Some(_), _) => format!("argument `{}` is given twice", params[index].name),
                (None, Some(label)) => {
                    if spread {
                        place = label.span();
                    }
                    format!("`{name}` has no parameter `{}`", label.name)
                }
                (None, None) => {
                    format!(
                        "extra argument: `{name}` expects arguments: {}",
                        params.len()
                    )
                }
            };
            self.cx.error(place, problem);
        }

        for (i, (param, value)) in params.iter().zip(&given.params).enumerate() {
            let named = rest.is_some_and(|rest| i > rest);
            // `*items` may fill the others.
            let checked = named || !spread;
            if checked && !param.rest && value.is_none() && param.default.is_none() {
                let message = missing_argument(&format!("`{name}`"), &param.name, named);
                self.cx.error(span, message);
            }
        }
        given
    }
}

/// Matches arguments to parameters one by one.
struct Order<'a> {
    params: &'a [ParamInfo],
    /// The number of `*parts`.
    rest: Option<usize>,
    /// How many arguments without a name there were.
    plain: usize,
    after_splat: bool,
}

impl<'a> Order<'a> {
    fn new(params: &'a [ParamInfo]) -> Self {
        Self {
            params,
            rest: params.iter().position(|param| param.rest),
            plain: 0,
            after_splat: false,
        }
    }

    /// The number of the parameter, which may not exist, and whether the argument surely gets
    /// there.
    fn next(&mut self, arg: &Arg) -> (usize, bool) {
        if arg.is_splat() {
            self.after_splat = true;
            return (self.params.len(), false);
        }
        let index = match &arg.name {
            None => {
                self.plain += 1;
                let index = self.plain - 1;
                self.rest.map_or(index, |rest| rest.min(index))
            }
            Some(label) => {
                let mut params = self.params.iter();
                let index = params.position(|param| *param.name == *label.name);
                index.unwrap_or(self.params.len())
            }
        };
        // However many elements `*items` has, the argument will not land left of `*parts`.
        let known = !self.after_splat || arg.name.is_some() || self.rest == Some(index);
        (index, known)
    }
}

/// Arguments of a function with `forall`, already computed.
struct ReadyArgs<'a> {
    /// One for each argument in the call.
    values: Vec<VarId>,
    infer: &'a Infer,
    /// The signature with `T`.
    whole: &'a Signature,
}

/// Arguments of a call.
struct Given {
    /// In the order of parameters, `*parts` is always empty here.
    params: Vec<Option<VarId>>,
    /// Elements of `*parts`.
    rest: Vec<VarId>,
    /// All of them, as written in the call.
    written: Vec<VarId>,
}

/// Whether it is a call, maybe in a chain with `?.`.
fn is_call(expr: &Expr) -> bool {
    matches!(
        expr.kind,
        ExprKind::Call { .. } | ExprKind::Super { .. } | ExprKind::Chain(_)
    )
}

/// `super` without parentheses sees the parameters of a method under these names. The real name may
/// be taken by a `for` variable, and `_` may repeat.
fn super_params(def: &Def) -> Vec<String> {
    let names = def.params.iter().enumerate();
    names.map(|(i, _)| format!("{SUPER}.{i}")).collect()
}

fn no_field_args(name: &str) -> String {
    format!("`{name}` is a field, it takes no arguments and no block")
}

/// How the place is written in the code. Complex parts are not repeated.
fn path(expr: &Expr) -> String {
    match &expr.kind {
        ExprKind::Local(name) | ExprKind::Name(name) | ExprKind::Const(name) => name.clone(),
        ExprKind::SelfRef => "self".into(),
        ExprKind::Path { scope, name } => format!("{}::{name}", path(scope)),
        ExprKind::Call {
            receiver: Some(receiver),
            safe,
            name,
            args,
            block: None,
        } if args.is_empty() => {
            let dot = if *safe { "?." } else { "." };
            format!("{}{dot}{name}", path(receiver))
        }
        ExprKind::Chain(inner) => path(inner),
        ExprKind::Index { target, .. } => format!("{}[...]", path(target)),
        _ => "...".into(),
    }
}

/// The operation from `+=` and other compound assignments.
fn compound(op: Op) -> BinaryOp {
    match op {
        Op::PlusAssign => BinaryOp::Add,
        Op::MinusAssign => BinaryOp::Sub,
        Op::StarAssign => BinaryOp::Mul,
        Op::SlashAssign => BinaryOp::Div,
        Op::PercentAssign => BinaryOp::Rem,
        Op::AmpAssign => BinaryOp::BitAnd,
        Op::PipeAssign => BinaryOp::BitOr,
        Op::CaretAssign => BinaryOp::BitXor,
        Op::ShlAssign => BinaryOp::Push,
        Op::ShrAssign => BinaryOp::Shr,
        _ => unreachable!("there are no other assignments"),
    }
}

/// Whether it is a declaration or a command. A constant is a declaration too.
fn is_declaration(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Def(_)
        | ExprKind::Class(_)
        | ExprKind::Enum(_)
        | ExprKind::Module(_)
        | ExprKind::Extend(_)
        | ExprKind::Patch(_)
        | ExprKind::Use(_)
        | ExprKind::Decorator(_)
        | ExprKind::Macro(_)
        | ExprKind::Test(_)
        | ExprKind::TestSetup(_)
        | ExprKind::Shared(_)
        | ExprKind::Matcher(_)
        | ExprKind::Factory(_)
        | ExprKind::Config(_)
        | ExprKind::Table(_)
        | ExprKind::TypeName(_)
        | ExprKind::Supervisor(_)
        | ExprKind::OnError(_)
        | ExprKind::Group(_) => true,
        ExprKind::Assign { target, .. } => matches!(target.kind, ExprKind::Const(_)),
        _ => false,
    }
}

/// The place of the last command.
fn end_of(body: &[Expr]) -> Span {
    body.last()
        .map_or(Span { start: 0, end: 0 }, |last| last.span)
}
