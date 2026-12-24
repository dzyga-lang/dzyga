//! Lowering of the tree into IR. Names and arguments are checked here too.

mod assert;
mod assert_raises;
mod branches;
mod classes;
mod console;
mod dbg;
mod enums;
mod flow;
mod nil;
mod rescue;
mod scopes;
mod spread;
mod typing;
mod unpack;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dzyga_syntax::ast::{
    Arg, BlockArg, Body, Borrow, Class, CodeBlock, Def, Enum, Expr, ExprKind, Group, Lambda,
    MethodName, Param, Slot, SlotKind, StrPiece, Test, Type, TypeKind,
};
use dzyga_syntax::{Error, Op, Sources, Span, Tree, ruby_hint};

use crate::builtins::builtins;
use crate::changes;
use crate::names::{SELF, SUPER, names, names_in_lambdas};
use crate::types;
use crate::types::{Mixed, Source, Unsupported, later};
use crate::{
    Arrays, Bang, BinaryOp, Block, BlockId, BlockSource, ClassId, ConstId, Constant, End, EnumId,
    FieldId, FuncId, Function, Instr, InstrKind, ItemPart, Literal, OuterVar, Program, Region,
    RegionId, SpreadCall, Ty, UnaryOp, Var, VarId, Wanted, missing_argument, rest_by_name,
};
use classes::{Around, ClassInfo, ClassRule, lower_class, lower_group, lower_test};
pub use console::{Added, Console, Opened};
use enums::EnumInfo;
use flow::{Changes, Flow, place_of};
use nil::Chain;
pub use nil::split_bang;
use scopes::{ARGS, BodyConst, Missing, Named, Scope, ScopeId, path_names};
use spread::has_splat;
use typing::ConstCode;
use unpack::{is_group, slot_text, slot_texts};

const BUILTINS: &[&str] = &["puts", "panic", "exit", "gets", "dbg", "loop"];

pub struct Lowered {
    /// The program or all errors found, in file order.
    pub program: Result<Program, Vec<Error>>,
    /// Warnings do not prevent the run.
    pub warnings: Vec<Error>,
    /// Type errors in file order. The interpreter could run the program anyway.
    pub type_errors: Vec<Error>,
    /// What gets in the way only of `dzyga build`.
    pub unsupported: Vec<Unsupported>,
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
    lower_as(&[&tree.body], Some(0), Some((sources, None)), true)
}

/// Lowers all files of a project together. Only commands from `main` are executed, it is its number
/// in `trees`.
pub fn lower_files(trees: &[Tree], main: usize, sources: &Sources) -> Lowered {
    let main_name = &sources.file(trees[main].start).name;
    let project = Some((sources, Some(&**main_name)));
    lower_as(&bodies(trees), Some(main), project, false)
}

/// Lowers all files of a project for running tests. There is no file being run: commands are
/// checked in all of them, and the constants of each are computed like those of the other files.
pub fn lower_project_tests(trees: &[Tree], sources: &Sources) -> Lowered {
    lower_as(&bodies(trees), None, Some((sources, None)), true)
}

fn bodies(trees: &[Tree]) -> Vec<&[Expr]> {
    trees.iter().map(|tree| &*tree.body).collect()
}

/// `project` is the files of the project and the name of the one being run, if there is one.
fn lower_as(
    files: &[&[Expr]],
    main: Option<usize>,
    project: Option<(&Sources, Option<&str>)>,
    only_constants: bool,
) -> Lowered {
    let mut cx = Context::default();
    let program = lower_in(&mut cx, files, main, project, only_constants);
    Lowered {
        program,
        warnings: std::mem::take(&mut cx.warnings),
        type_errors: cx.take_type_errors(),
        unsupported: cx.unsupported,
    }
}

/// The same, but the names of the program stay in `cx`.
fn lower_in(
    cx: &mut Context,
    files: &[&[Expr]],
    main: Option<usize>,
    project: Option<(&Sources, Option<&str>)>,
    only_constants: bool,
) -> Result<Program, Vec<Error>> {
    if let Some((sources, main_name)) = project {
        cx.files = sources.files().iter().map(|file| file.start).collect();
        let dynamic = sources.files().iter().filter(|file| file.dynamic.is_some());
        cx.dynamic = dynamic.map(|file| file.start).collect();
        if let Some(main_name) = main_name {
            let others = files.iter().enumerate().filter(|(id, _)| Some(*id) != main);
            for (_, body) in others {
                cx.check_no_commands(body, main_name);
            }
        }
    }
    let items = cx.collect(files, main);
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
        let read = InstrKind::Const(constant.id);
        main.emit(InstrKind::Place(Box::new(read)), constant.span);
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
    cx.check()?;
    let program = Program {
        functions,
        classes: cx.classes.iter().map(|class| class.describe()).collect(),
        enums: cx.enums.iter().map(|info| info.about.clone()).collect(),
        constants: cx.constants.clone(),
        arrays: cx.arrays.borrow().clone(),
        tests,
    };
    cx.check_changes(&program, 0);
    Ok(program)
}

/// Adds the functions of everything `collect` gathered, and after them the block bodies.
fn lower_items(
    cx: &mut Context,
    items: Vec<Item>,
    functions: &mut Vec<Function>,
    tests: &mut Vec<crate::Test>,
) {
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
            Item::Class(id, class) => lower_class(cx, id, class, functions),
            Item::Const(scope, id, ty, value) => {
                let ready = cx.ready_constants.remove(&id);
                let func = functions.len();
                functions.push(ready.unwrap_or_else(|| {
                    let owner = Owner::scope(cx, scope);
                    lower_constant(cx, owner, func, id, ty, value)
                }));
            }
            Item::Test(test, span) => {
                let around = Around::default();
                lower_test(cx, test, span, &around, Owner::FILE, functions, tests);
            }
            Item::Group(group) => {
                let around = Around::default();
                lower_group(cx, group, &around, functions, tests);
            }
        }
    }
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
    let value = function.value_as(value, &hint);
    let constant = &function.cx.constants[id];
    let name = constant.name.clone();
    if let (Some(_), Some(span)) = (constant.func, constant.span) {
        function.emit(InstrKind::SetConst(id, value), span);
        function.check_constant(id, value, place);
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
        ExprKind::Assign { ty, value, .. } if expr.span == place => Some((ty.as_ref(), &**value)),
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
    /// `test` and the place from this word to `end`.
    Test(&'a Test, Span),
    /// `describe` right in the file.
    Group(&'a Group),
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
    let scope = &cx.scopes[owner.scope].name;
    let full_name = match owner.class {
        _ if owner.scope == Scope::FILE => def.name.clone(),
        Some(_) if !owner.object => format!("{scope}.self.{}", def.name),
        _ => format!("{scope}.{}", def.name),
    };
    let own = usize::from(owner.object);
    let params: Vec<_> = def.params.iter().filter(|p| !p.block).collect();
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
    function.cx.forall.clone_from(&def.forall);
    function.check_signature(def);
    // The body can be empty, then the error is about the function itself.
    let end = def.body.last().map_or(def.name_span, |last| last.span);
    let result = if def.result.is_some() {
        let hint = function.hint(def.result.as_ref());
        let result = function.tail(&def.body, &hint, end);
        function.expect_result(def, result, end);
        result
    } else {
        for statement in &def.body {
            function.statement(statement);
        }
        function.emit(InstrKind::Nil, end)
    };
    function.end(End::Return(result));
    let mut function = function.finish(full_name.clone(), own + params.len());
    function.borrows = borrows(&params, own);
    let block = def.params.iter().find(|p| p.block);
    let block_type = block.and_then(|p| cx.block_type(owner.scope, p.ty.as_ref()));
    function.block_params = block_type.map(|ty| ty.params.len());
    function.result = cx.result_type(owner.scope, def);
    functions.push(function);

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
        let value = function.value_as(default, &hint);
        let ty = function.cx.param_type(owner.scope, param);
        function.expect(ty, value, default.span);
        function.end(End::Return(value));
        let mut function = function.finish(format!("{full_name}.{}", param.name), own + i);
        function.result = ty;
        function.is_default = true;
        function.borrows = borrows(&params[..i], own);
        functions.push(function);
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
    type_errors: Vec<Error>,
    unsupported: Vec<Unsupported>,
    /// Constants whose types depend on themselves.
    circles: Vec<Error>,
    /// Where dynamic files start.
    dynamic: HashSet<usize>,
    /// What constants without a known type are made from.
    constant_code: HashMap<ConstId, Rc<ConstCode>>,
    /// Constants whose types are being found now.
    finding: Vec<ConstId>,
    /// The same when there are too many of them for the stack, see `find_constant_type`.
    waiting: Vec<ConstId>,
    deeper: Option<ConstId>,
    /// `T` in `forall T` of the function being lowered.
    forall: Vec<String>,
    /// Types of results of functions with a written signature.
    results: HashMap<FuncId, Ty>,
    /// Bodies with names, the first one is the file itself.
    scopes: Vec<Rc<Scope>>,
    classes: Vec<Rc<ClassInfo>>,
    /// The same as it will be in the program: types of structs are looked up here.
    described: Rc<[crate::Class]>,
    described_enums: Rc<[crate::Enum]>,
    enums: Vec<Rc<EnumInfo>>,
    constants: Vec<Constant>,
    /// Types of arrays seen so far.
    arrays: RefCell<Arrays>,
    /// The console appends to the program: any class may get a subclass later.
    in_console: bool,
    /// Where the current console input starts. Zero until there were inputs.
    input: usize,
    /// Texts of classes from earlier inputs by number, without bodies: subclasses are checked
    /// against them.
    old_classes: Vec<Rc<Class>>,
    /// Starts of the program files. Empty if there is only one.
    files: Vec<usize>,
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
    /// Bodies of language blocks and lambdas. `None` while a body is still being lowered.
    blocks: Vec<Option<Function>>,
    /// The number of the first of them: they go after all functions.
    first_block: FuncId,
}

/// Type hints appear here when all names are known, see `fill_hints`.
struct Signature {
    id: FuncId,
    params: Vec<ParamInfo>,
    result: Hint,
    bang: Bang,
    /// Set for a function with `&block`.
    block: Option<Option<Rc<FunctionType>>>,
}

/// The type of a block or a lambda: `Int -> Int`.
struct FunctionType {
    params: Vec<Hint>,
    result: Hint,
    /// The result is `nil`, whatever stands at the end.
    nil: bool,
}

/// What is known about a value from the type written for this place. `?` in the type is ignored.
#[derive(Clone, Default)]
enum Hint {
    /// The type is not written or has nothing of what is below.
    #[default]
    None,
    /// An integer from the code becomes a float.
    Float,
    /// A symbol from the code becomes a variant.
    Enum(EnumId),
    Lambda(Rc<FunctionType>),
    /// The element.
    Array(Rc<Hint>),
    /// The key and the value.
    Hash(Rc<(Hint, Hint)>),
    /// The value.
    Set(Rc<Hint>),
    /// The parts in order.
    Tuple(Rc<[Hint]>),
}

impl Hint {
    fn is_empty(&self) -> bool {
        matches!(self, Self::None)
    }

    fn array(item: Self) -> Self {
        if item.is_empty() {
            return Self::None;
        }
        Self::Array(Rc::new(item))
    }

    fn hash(key: Self, value: Self) -> Self {
        if key.is_empty() && value.is_empty() {
            return Self::None;
        }
        Self::Hash(Rc::new((key, value)))
    }

    fn set(item: Self) -> Self {
        if item.is_empty() {
            return Self::None;
        }
        Self::Set(Rc::new(item))
    }

    fn tuple(parts: Vec<Self>) -> Self {
        if parts.iter().all(Self::is_empty) {
            return Self::None;
        }
        Self::Tuple(parts.into())
    }

    /// The hint for values right in `[ ]`.
    fn item(&self) -> Self {
        match self {
            Self::Array(item) => Self::clone(item),
            _ => Self::None,
        }
    }

    /// The hints for keys and values in `{ }`.
    fn entry(&self) -> (Self, Self) {
        match self {
            Self::Hash(entry) => (**entry).clone(),
            _ => (Self::None, Self::None),
        }
    }

    /// The hint for values in `Set[ ]`.
    fn set_item(&self) -> Self {
        match self {
            Self::Set(item) => Self::clone(item),
            _ => Self::None,
        }
    }

    /// The hint for the part of a tuple with this number.
    fn part(&self, index: usize) -> Self {
        match self {
            Self::Tuple(parts) => parts.get(index).cloned().unwrap_or_default(),
            _ => Self::None,
        }
    }

    fn own_enum(&self) -> Option<EnumId> {
        match self {
            Self::Enum(id) => Some(*id),
            _ => None,
        }
    }

    fn lambda(&self) -> Option<&Rc<FunctionType>> {
        match self {
            Self::Lambda(ty) => Some(ty),
            _ => None,
        }
    }

    /// What must be known at run time.
    fn wanted(&self) -> Option<Wanted> {
        match self {
            Self::Float => Some(Wanted::Float),
            Self::Enum(id) => Some(Wanted::Enum(*id)),
            _ => None,
        }
    }
}

struct ParamInfo {
    name: String,
    ty: Ty,
    hint: Hint,
    default: Option<FuncId>,
    borrow: Option<Borrow>,
    /// `*parts`, then `hint` is about its element.
    rest: bool,
}

impl Context {
    /// Collects functions, classes and constants: they can be used above their description too.
    fn collect<'a>(&mut self, files: &[&'a [Expr]], main: Option<usize>) -> Vec<Item<'a>> {
        self.scopes.push(Rc::new(Scope::new(None, None, "".into())));
        let args = types::array_of(&self.arrays, Ty::Text, Span { start: 0, end: 0 });
        self.constants.push(Constant {
            name: ARGS.into(),
            span: None,
            func: None,
            ty: args,
        });
        let mut items = Vec::new();
        let mut next_id = Program::FIRST_OWN;
        for (file, body) in files.iter().enumerate() {
            self.in_main = Some(file) == main;
            if !self.in_main {
                self.collect_body(Scope::FILE, body, &mut items, &mut next_id);
                self.other_constants.append(&mut self.body_constants);
                continue;
            }
            self.collect_main(body, &mut items, &mut next_id);
        }
        self.finish_collect(&items, next_id);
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
    fn finish_collect(&mut self, items: &[Item], next_id: FuncId) {
        self.inherit(items);
        self.check_nested_structs(items);
        self.described = self.classes.iter().map(|class| class.describe()).collect();
        self.described_enums = self.enums.iter().map(|info| info.about.clone()).collect();
        self.first_block = next_id;
    }

    /// Errors in file order, if there are any. Puts warnings in order too.
    fn check(&mut self) -> Result<(), Vec<Error>> {
        self.warnings.sort_by_key(|warning| warning.span.start);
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

    /// The number of the file this place is in.
    fn file(&self, span: Span) -> usize {
        self.files.partition_point(|start| *start <= span.start)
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
    fn signature(&mut self, def: &Def, next_id: &mut FuncId) -> Signature {
        let mut take_id = || {
            *next_id += 1;
            *next_id - 1
        };
        let id = take_id();
        let mut params = Vec::new();
        let mut block = None;
        for param in &def.params {
            if param.block {
                block = Some(None);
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
            params.push(ParamInfo {
                name: param.name.clone(),
                ty: Ty::Never,
                hint: Hint::default(),
                default: param.default.as_ref().map(|_| take_id()),
                borrow: param.borrow,
                rest: param.rest,
            });
        }
        Signature {
            id,
            params,
            result: Hint::default(),
            bang: match &def.result {
                result if !def.raises.is_empty() => Bang::Raises {
                    optional: bang(result.as_ref()) == Bang::Optional,
                },
                result => bang(result.as_ref()),
            },
            block,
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
                Item::Const(..) | Item::Test(..) | Item::Group(_) => {}
            }
        }
    }

    fn fill_signature(&mut self, scope: ScopeId, def: &Def, signature: &mut Rc<Signature>) {
        let signature = Rc::get_mut(signature).expect("nobody has the signature yet");
        signature.result = self.hint(scope, def.result.as_ref());
        let result = self.result_type(scope, def);
        self.results.insert(signature.id, result);
        let mut params = signature.params.iter_mut();
        for param in &def.params {
            if param.block {
                signature.block = Some(self.block_type(scope, param.ty.as_ref()));
            } else if let Some(known) = params.next() {
                known.hint = self.hint(scope, param.ty.as_ref());
                known.ty = self.param_type(scope, param);
                if let Some(default) = known.default {
                    self.results.insert(default, known.ty);
                }
            }
        }
    }

    // What is known from the type. `scope` is the body where the type is written.

    fn hint(&self, scope: ScopeId, ty: Option<&Type>) -> Hint {
        let Some(ty) = ty else {
            return Hint::None;
        };
        match &ty.kind {
            TypeKind::Nil => Hint::None,
            TypeKind::Optional(ty) => self.hint(scope, Some(ty)),
            TypeKind::Function { .. } => match self.block_type(scope, Some(ty)) {
                Some(ty) => Hint::Lambda(ty),
                None => Hint::None,
            },
            TypeKind::Tuple(parts) => {
                let parts = parts.iter().map(|ty| self.hint(scope, Some(ty)));
                Hint::tuple(parts.collect())
            }
            TypeKind::Named { path, args } => match (path.as_slice(), args.as_slice()) {
                ([name], [item]) if name == "Array" => Hint::array(self.hint(scope, Some(item))),
                ([name], [item]) if name == "Set" => Hint::set(self.hint(scope, Some(item))),
                ([name], [key, value]) if name == "Hash" => {
                    let (key, value) = (self.hint(scope, Some(key)), self.hint(scope, Some(value)));
                    Hint::hash(key, value)
                }
                ([name], []) if name == "Float" => Hint::Float,
                (_, []) => match self.find_type(scope, path) {
                    Some(Named::Enum(id)) => Hint::Enum(id),
                    _ => Hint::None,
                },
                _ => Hint::None,
            },
        }
    }

    fn block_type(&self, scope: ScopeId, ty: Option<&Type>) -> Option<Rc<FunctionType>> {
        let TypeKind::Function { params, result, .. } = &ty?.kind else {
            return None;
        };
        let params = params.iter().map(|ty| self.hint(scope, Some(ty)));
        Some(Rc::new(FunctionType {
            params: params.collect(),
            result: self.hint(scope, Some(result)),
            nil: result.kind == TypeKind::Nil,
        }))
    }

    /// Names that need a cell: they occur in lambdas inside this code.
    fn for_cells(&self, body: &[Expr], class: Option<ClassId>) -> Rc<HashSet<String>> {
        let is_own = |name: &str| class.is_some_and(|id| self.classes[id].has(name));
        Rc::new(names_in_lambdas(body, &is_own).into_iter().collect())
    }

    fn error(&mut self, span: Span, message: impl Into<String>) {
        let message = message.into();
        self.errors.push(Error { span, message });
    }

    fn unsupported(&mut self, span: Span, what: &str) {
        self.error(span, format!("not supported yet: {what}"));
    }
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
        hint: Hint,
    },
    /// The `&block` parameter.
    Block {
        ty: Option<Rc<FunctionType>>,
        /// A lambda sees the block but must not touch it: the block may live shorter.
        in_lambda: bool,
    },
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
    Def(&'a Def),
    /// The value of a field default or of a constant from a body.
    Value,
    /// What is known about the result of the lambda.
    Lambda(Hint),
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
    /// The function or method around, also around a lambda.
    def: Option<&'a Def>,
    /// Whether it is the default value of a parameter.
    in_param: bool,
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
    /// How many `try` stand to the left of this place. A `try` outside a language block does not
    /// count.
    tries: usize,
    /// How many `rescue` catch errors in this place.
    rescues: usize,
    /// Whether there is a `try` or a `raise` here whose error nobody catches.
    raises: bool,
    /// The last language block inside this code, if an error leaves it this way.
    raising_block: Option<Span>,
    /// What is known about the result of the language block.
    result: Hint,
    /// Values without a name that are `nil` in some branches: the place and the error for a type
    /// without `?`.
    maybe_nil: HashMap<VarId, (Span, String)>,
    /// Values without a name whose branches have no common type. The type of the variable is
    /// unknown until then.
    mixed: HashMap<VarId, Mixed>,
    /// Names that occur in lambdas. Variables with these names need a cell.
    in_lambdas: Rc<HashSet<String>>,
    /// New variables of a console input: empty cells for them already exist.
    given: HashMap<String, VarId>,
}

impl Code {
    fn new(id: FuncId, in_lambdas: Rc<HashSet<String>>) -> Self {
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
            tries: 0,
            rescues: 0,
            raises: false,
            raising_block: None,
            result: Hint::default(),
            maybe_nil: HashMap::new(),
            mixed: HashMap::new(),
            in_lambdas,
            given: HashMap::new(),
        }
    }

    /// Gives a name to the cell that already lies in this variable.
    fn see_cell(&mut self, name: &str, id: VarId, hint: Hint) {
        let name = name.to_string();
        let cell = true;
        let kind = LocalKind::Var { id, cell, hint };
        self.locals.push(Local { name, kind });
    }

    fn finish(
        self,
        name: String,
        class: Option<ClassId>,
        params: usize,
        outer: Option<FuncId>,
    ) -> Function {
        let blocks = self.blocks.into_iter().map(|block| Block {
            region: block.region,
            instrs: block.instrs,
            end: block.end.expect("each block has a jump"),
        });
        Function {
            name,
            class,
            cells: 0,
            params,
            is_default: false,
            wanted_params: Vec::new(),
            borrows: Vec::new(),
            block_params: None,
            outer,
            // Set by the builder if the type is written.
            result: Ty::Never,
            vars: self.vars,
            regions: self.regions,
            blocks: blocks.collect(),
        }
    }
}

impl<'a> Builder<'a> {
    /// `body` is the code that will be built later.
    fn new(cx: &'a mut Context, place: Place<'a>, owner: Owner, id: FuncId, body: &[Expr]) -> Self {
        let in_lambdas = cx.for_cells(body, owner.class);
        let changes = Changes::of(body);
        Self {
            cx,
            place,
            scope: owner.scope,
            class: owner.class,
            object: owner.object,
            def: None,
            in_param: false,
            default_of: None,
            assigned: Vec::new(),
            file_vars: Vec::new(),
            f: Code::new(id, in_lambdas),
            outer: Vec::new(),
            flow: Flow::default(),
            changes,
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
        let own = owner.object.then(|| (SELF, Hint::default(), end_of(body)));
        let params = builder.typed(params.iter().copied());
        builder.params(own.into_iter().chain(params));
        builder
    }

    /// What is known from a type written in this code.
    fn hint(&self, ty: Option<&Type>) -> Hint {
        self.cx.hint(self.scope, ty)
    }

    /// The parameters and what is known from their types.
    fn typed<'p>(&self, params: impl Iterator<Item = &'p Param>) -> Vec<(&'p str, Hint, Span)> {
        let params = params.map(|p| {
            let hint = self.hint(p.ty.as_ref());
            let hint = if p.rest { Hint::array(hint) } else { hint };
            (&*p.name, hint, p.span)
        });
        params.collect()
    }

    fn finish(mut self, name: String, params: usize) -> Function {
        self.settle_empty();
        self.settle_mixed();
        self.f.finish(name, self.class, params, None)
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
        if self.f.blocks[self.f.current].end.is_none() {
            self.set_type(target, &kind, span);
            let block = &mut self.f.blocks[self.f.current];
            let stops = matches!(
                kind,
                InstrKind::Panic(_)
                    | InstrKind::Exit(_)
                    | InstrKind::NoBranch { .. }
                    | InstrKind::NoError { .. }
            );
            block.instrs.push(Instr { target, kind, span });
            if stops {
                self.stop_flow();
            }
        }
    }

    // Variables

    /// A new variable with this value.
    fn declare(&mut self, name: &str, hint: Hint, value: InstrKind, span: Span) {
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
        } else {
            let id = self.local_var(name, false, hint);
            self.emit_to(id, value, span);
        }
    }

    fn local_var(&mut self, name: &str, cell: bool, hint: Hint) -> VarId {
        let id = self.var(Some(name.to_string()));
        let name = name.to_string();
        let kind = LocalKind::Var { id, cell, hint };
        self.f.locals.push(Local { name, kind });
        id
    }

    /// Parameters: their values already lie in the first variables, cells are created in the same
    /// place.
    fn params<'p>(&mut self, params: impl Iterator<Item = (&'p str, Hint, Span)>) {
        let mut cells = Vec::new();
        // `super` without parentheses in a lambda takes all parameters of the method, even `_`.
        let of_method = matches!(self.place, Place::Def(_)) && self.outer.is_empty();
        let for_super = of_method && self.f.in_lambdas.contains(SUPER);
        for (name, hint, span) in params {
            let cell = for_super || self.f.in_lambdas.contains(name);
            let id = self.local_var(name, cell, hint);
            self.f.vars[id].ty = match self.class {
                Some(class) if name == SELF => self.self_type(class, span),
                _ => later(span),
            };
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
            } => self.if_else(
                branches,
                otherwise.as_ref(),
                None,
                &Hint::default(),
                expr.span,
            ),
            ExprKind::Case { value, branches } => {
                self.case(
                    value.as_deref(),
                    branches,
                    None,
                    &Hint::default(),
                    expr.span,
                );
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
                        let value = self.optional(value.as_deref(), &Hint::default(), expr.span);
                        self.give_away(value, expr.span);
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
                        let hint = self.f.result.clone();
                        let value = self.optional(value.as_deref(), &hint, expr.span);
                        self.give_away(value, expr.span);
                        self.leave(value)
                    }
                };
                self.end(end);
            }
            ExprKind::Raise(value) => self.raise(value, expr.span),
            ExprKind::Begin(begin) => self.begin(begin, None, &Hint::default(), expr.span),
            // Functions, types and tests are already collected, only constants are computed here.
            ExprKind::Def(_) | ExprKind::Enum(_) | ExprKind::Test(_) | ExprKind::Group(_) => {}
            ExprKind::Class(_) | ExprKind::Module(_) => {
                let constants = self.cx.constants_at.remove(&expr.span.start);
                for constant in constants.unwrap_or_default() {
                    self.prepare_constant(&constant, expr);
                    let call = InstrKind::Call {
                        func: constant.func,
                        args: Vec::new(),
                        block: None,
                    };
                    let value = self.emit(call, constant.span);
                    self.emit(InstrKind::SetConst(constant.id, value), constant.span);
                }
            }
            ExprKind::Assign {
                target,
                ty,
                op,
                value,
            } => {
                self.assign(target, ty.as_ref(), *op, value, expr.span);
            }
            ExprKind::Assert(condition) => self.assert(condition),
            _ => {
                self.value(expr);
            }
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
            ExprKind::Class(_) | ExprKind::Module(_) => self.statement(expr),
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

    /// The value, or `nil` if it is not written.
    fn optional(&mut self, value: Option<&Expr>, hint: &Hint, span: Span) -> VarId {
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
    fn tail(&mut self, body: &[Expr], hint: &Hint, end: Span) -> VarId {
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
        hint: &Hint,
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
    fn ternary(&mut self, condition: &Expr, parts: [&Expr; 2], hint: &Hint) -> VarId {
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

    fn branch_body(&mut self, body: &Body, result: Option<VarId>, hint: &Hint, span: Span) {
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
                    self.emit(InstrKind::Panic(reason), items.span);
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

        let around = self.enter_repeated(place_of(body));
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
                    b.declare(
                        &slot_text(slot),
                        Hint::default(),
                        item(ItemPart::Key),
                        items.span,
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
            Place::File | Place::Value => (
                Hint::default(),
                Some("`return` outside a function or a lambda"),
            ),
            Place::Test => {
                let message = "`return` is not allowed in a test, it is not a function";
                (Hint::default(), Some(message))
            }
            Place::Lambda(hint) => (hint.clone(), None),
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
        };
        if let Some(message) = problem {
            self.cx.error(span, message);
        } else if self.leaves_check() {
            self.no_leaving_check("return", span);
        }
        let result = self.optional(value, &hint, span);
        if let (Place::Def(def), Some(value)) = (&self.place, value) {
            self.expect_result(def, result, value.span);
        }
        self.give_away(result, span);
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
        let name = match &target.kind {
            ExprKind::Local(name) | ExprKind::Name(name) => name,
            ExprKind::Const(name) => {
                let hint = self.hint(ty);
                let place = value.span;
                let value = self.value_as(value, &hint);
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
                        *hint = written.clone();
                    }
                    Some((level, *id, *cell, hint.clone()))
                }
                Some((_, LocalKind::Block { .. })) => {
                    let message = format!("block `{name}` cannot be replaced");
                    self.cx.error(target.span, message);
                    return self.value(value);
                }
                None => None,
            },
            _ => None,
        };
        if op == Op::Assign {
            let Some((level, var, cell, hint)) = known else {
                // The new name is visible only after the assignment.
                let hint = written;
                self.assigned.push(name.clone());
                let place = value.span;
                let value = self.value_as(value, &hint);
                self.assigned.pop();
                let declared = ty.map(|ty| self.local_type(ty));
                match declared {
                    Some(ty) => self.expect(ty, value, place),
                    None => self.check_not_only_nil(name, value, place),
                }
                self.declare(name, hint, InstrKind::Move(value), span);
                if let Some(ty) = declared {
                    self.set_declared(name, ty);
                    self.first_value(name, value);
                }
                return value;
            };
            let place = value.span;
            let value = self.value_as(value, &hint);
            if let Some(ty) = ty {
                let ty = self.local_type(ty);
                self.expect(ty, value, place);
            }
            self.write(level, var, cell, value, span);
            return value;
        }

        let Some((level, var, cell, hint)) = known else {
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
            return self.or_else(old, target.span, Some(key), |b| {
                let value = b.value_as(value, &hint);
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
        let target = self.place(array);
        let written = self.indexes(args);
        let literal = self.literal(value);
        let args: Vec<VarId> = args.iter().map(|arg| self.value(arg)).collect();
        let write = |b: &mut Self, new: VarId, literal: Literal| {
            let (mut args, mut written) = (args.clone(), written.clone());
            written.add(args.len(), literal);
            args.push(new);
            let write = InstrKind::SetIndex {
                target,
                args,
                written,
            };
            b.emit(write, place);
            new
        };
        if op == Op::Assign {
            let hint = self.item_hint(array);
            let new = self.value_as(value, &hint);
            return write(self, new, literal);
        }
        let read = InstrKind::Index {
            target,
            args: args.clone(),
            written: written.clone(),
        };
        let old = self.emit(read, place);
        if op == Op::CoalesceAssign {
            return self.or_else(old, place, None, |b| {
                let new = b.value(value);
                write(b, new, literal)
            });
        }
        let new = self.combine(op, old, value, span);
        write(self, new, Literal::Other)
    }

    /// The new value for `+=` and other compound assignments.
    fn combine(&mut self, op: Op, left: VarId, value: &Expr, span: Span) -> VarId {
        let literal = self.literal(value);
        let right = self.value(value);
        let op = compound(op);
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
        self.value_as(expr, &Hint::default())
    }

    /// The value for a place with a written type: there an integer from the code becomes a float, a
    /// symbol becomes an `enum` variant, and for a lambda the number of parameters is checked.
    fn value_as(&mut self, expr: &Expr, hint: &Hint) -> VarId {
        let value = self.compute(expr, hint);
        self.f.places.insert(value, expr.span);
        self.note_source(expr, value);
        value
    }

    fn compute(&mut self, expr: &Expr, hint: &Hint) -> VarId {
        let span = expr.span;
        let kind = match &expr.kind {
            ExprKind::Nil => InstrKind::Nil,
            ExprKind::Bool(value) => InstrKind::Bool(*value),
            ExprKind::Int(value) => self.int(*value, false, hint, span),
            ExprKind::Float(value) => InstrKind::Float(*value),
            ExprKind::Symbol(name) => match hint.own_enum() {
                Some(id) => self.symbol_variant(id, name, span),
                None => InstrKind::Symbol(name.as_str().into()),
            },
            ExprKind::Str(pieces) => self.string(pieces, span),
            // The copy is needed so that an assignment later in the same line does not change the
            // value.
            ExprKind::Local(name) => match self.local(name) {
                Some((level, LocalKind::Var { id, cell, .. })) => {
                    let (id, cell) = (*id, *cell);
                    self.read(level, id, cell, span)
                }
                Some((_, LocalKind::Block { .. })) => {
                    let message = format!(
                        "a block cannot be saved, it can only be called, `try {name}.call(...)`, \
                         or passed on, `&{name}`"
                    );
                    self.cx.error(span, message);
                    InstrKind::Nil
                }
                None => self.unknown_name(name, span),
            },
            ExprKind::Name(name) => return self.bare_name(name, span),
            ExprKind::Const(_) | ExprKind::Path { .. } => self.constant(expr),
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
                    None => self.any_call(expr),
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
            } => InstrKind::Copy(self.assign(target, ty.as_ref(), *op, value, span)),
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
            | ExprKind::Assert(_)
            | ExprKind::Test(_)
            | ExprKind::Group(_) => {
                self.statement(expr);
                InstrKind::Nil
            }
            ExprKind::SelfRef => return self.self_value(span),
            ExprKind::Array(items) => {
                let hint = hint.item();
                if has_splat(items) {
                    return self.joined(items, &hint, span);
                }
                let values = items.iter().map(|item| self.value_as(item, &hint));
                let values: Vec<VarId> = values.collect();
                return self.array(items, values, &hint, span);
            }
            ExprKind::Hash(pairs) => {
                let (key_hint, value_hint) = hint.entry();
                let pairs = pairs.iter().map(|(key, value)| {
                    let key = self.value_as(key, &key_hint);
                    (key, self.value_as(value, &value_hint))
                });
                InstrKind::NewHash(pairs.collect())
            }
            ExprKind::Set(items) => {
                let hint = hint.set_item();
                if has_splat(items) {
                    let array = self.joined(items, &hint, span);
                    return self.emit(InstrKind::SetFrom(array), span);
                }
                let items = items.iter().map(|item| self.value_as(item, &hint));
                InstrKind::NewSet(items.collect())
            }
            ExprKind::Tuple(parts) => {
                let parts = parts.iter().enumerate();
                let parts = parts.map(|(i, part)| self.value_as(part, &hint.part(i)));
                InstrKind::Tuple(parts.collect())
            }
            ExprKind::Index { target, args } => self.index(target, args),
            ExprKind::Range {
                start,
                end,
                exclusive,
            } => InstrKind::Range {
                start: start.as_ref().map(|start| self.bound(start)),
                end: end.as_ref().map(|end| self.bound(end)),
                exclusive: *exclusive,
            },
            ExprKind::Try(value) => {
                self.may_raise();
                return self.tried(|b| b.value_as(value, hint));
            }
            ExprKind::Splat(value) => InstrKind::Splat(self.value(value)),
            ExprKind::Lambda(lambda) => {
                if let Some(ty) = hint.lambda() {
                    self.check_lambda_params(lambda, ty, span);
                }
                self.lambda(lambda, hint.lambda().map(Rc::as_ref), span)
            }
            ExprKind::Rescue { value, fallback } => {
                return self.rescue_in_line(value, fallback, hint, span);
            }
        };
        self.emit(kind, span)
    }

    /// What `Shop` or `Shop::Item` means. `None` if there is no such name or it is another
    /// expression.
    fn named(&self, expr: &Expr) -> Option<Named> {
        self.cx.find_path(self.scope, &path_names(expr)?).ok()
    }

    /// The value of a constant, and for a class, a module or an unknown name an error.
    fn constant(&mut self, expr: &Expr) -> InstrKind {
        let Some(path) = path_names(expr) else {
            let message = "only the name of a module or a class can stand before `::`";
            self.cx.error(expr.span, message);
            return InstrKind::Nil;
        };
        let message = match self.cx.find_path(self.scope, &path) {
            Ok(Named::Const(id)) => return InstrKind::Const(id),
            Ok(Named::Class(id)) => self.cx.classes[id].not_a_value(),
            Ok(Named::Enum(id)) => self.cx.enums[id].not_a_value(),
            Ok(Named::Module(scope)) => {
                let name = &self.cx.scopes[scope].name;
                format!(
                    "`{name}` is a module, not a value. Call a function like this: `{name}.name`"
                )
            }
            Err(Missing::Error(message)) => message,
            Err(Missing::Told | Missing::Parent(_)) => return InstrKind::Nil,
        };
        self.cx.error(expr.span, message);
        InstrKind::Nil
    }

    fn index(&mut self, target: &Expr, args: &[Expr]) -> InstrKind {
        InstrKind::Index {
            target: self.place(target),
            args: args.iter().map(|arg| self.value(arg)).collect(),
            written: self.indexes(args),
        }
    }

    /// What stands before a dot, `[ ]` or `<<`. A struct is not copied here: it may be changed
    /// right in place. The result of a call and of other expressions is already a copy.
    fn place(&mut self, expr: &Expr) -> VarId {
        let value = self.place_itself(expr);
        self.f.places.entry(value).or_insert(expr.span);
        self.note_source(expr, value);
        value
    }

    fn place_itself(&mut self, expr: &Expr) -> VarId {
        let span = expr.span;
        let read = match &expr.kind {
            ExprKind::SelfRef if self.has_self() => return self.object(span),
            ExprKind::Local(name) => match self.local(name) {
                Some((level, LocalKind::Var { id, cell, .. })) => {
                    let (id, cell) = (*id, *cell);
                    self.read(level, id, cell, span)
                }
                _ => return self.value(expr),
            },
            ExprKind::Const(_) | ExprKind::Path { .. } => match self.named(expr) {
                Some(Named::Const(id)) => InstrKind::Const(id),
                _ => return self.value(expr),
            },
            ExprKind::Name(name) => match self.own_field(name) {
                Some(field) if field.parent.is_some() => return self.parent_place(&field, span),
                Some(field) => self.field(&field, span),
                None => return self.value(expr),
            },
            ExprKind::Index { target, args } => self.index(target, args),
            ExprKind::Call {
                receiver: Some(receiver),
                safe,
                name,
                args,
                block: None,
            } if args.is_empty() && self.may_be_field(receiver, name) => {
                let object = self.before_dot(receiver, *safe);
                let member = InstrKind::Member {
                    object,
                    name: name.as_str().into(),
                    path: path(expr).into(),
                };
                return self.emit(member, span);
            }
            ExprKind::Chain(inner) => return self.chain(inner, Self::place, span),
            // `try` changes nothing, so the struct stays in place.
            ExprKind::Try(value) => {
                self.may_raise();
                return self.tried(|b| b.place(value));
            }
            _ => return self.value(expr),
        };
        self.emit(InstrKind::Place(Box::new(read)), span)
    }

    /// Whether `receiver.name` may be a field. The rest is checked by a normal call.
    fn may_be_field(&self, receiver: &Expr, name: &str) -> bool {
        // The result of `position!` is a copy, as with a call.
        if split_bang(name).1 {
            return false;
        }
        match &receiver.kind {
            ExprKind::SelfRef => {
                self.has_self()
                    && self.own_method(name).is_none()
                    && self.hidden_method(name).is_none()
                    && self.own_field(name).is_some()
            }
            ExprKind::Const(_) | ExprKind::Path { .. } => {
                matches!(self.named(receiver), Some(Named::Const(_)))
            }
            _ => name != "call",
        }
    }

    fn unsupported(&mut self, span: Span, what: &str) -> InstrKind {
        self.cx.unsupported(span, what);
        InstrKind::Nil
    }

    fn int(&mut self, value: u64, negative: bool, hint: &Hint, span: Span) -> InstrKind {
        let wide = i128::from(value);
        let Ok(value) = i64::try_from(if negative { -wide } else { wide }) else {
            self.cx.error(span, "the number does not fit in `Int`");
            return InstrKind::Nil;
        };
        if matches!(hint, Hint::Float) {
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
        let (left, hint) = if op == BinaryOp::Push {
            let hint = self.item_hint(left);
            (self.place(left), hint)
        } else {
            (self.value(left), Hint::None)
        };
        let right = self.value_as(right, &hint);
        let binary = InstrKind::Binary {
            op,
            left,
            right,
            literal,
        };
        self.emit(binary, span)
    }

    /// The hint for a value put into this array. Only for integers in the code, and only if
    /// `Array(Float)` is written for the variable: `prices << 1 << 2`, `prices[0] = 3`.
    fn item_hint(&mut self, mut array: &Expr) -> Hint {
        while let ExprKind::Binary {
            op: Op::Shl, left, ..
        } = &array.kind
        {
            array = left;
        }
        let ExprKind::Local(name) = &array.kind else {
            return Hint::None;
        };
        match self.local(name) {
            Some((_, LocalKind::Var { hint, .. })) => match hint.item() {
                Hint::Float => Hint::Float,
                _ => Hint::None,
            },
            _ => Hint::None,
        }
    }

    // Calls

    /// Any call: of a function, a method, a lambda, a block or `super`.
    fn any_call(&mut self, expr: &Expr) -> VarId {
        let span = expr.span;
        let value = match &expr.kind {
            ExprKind::Super { args, block } => {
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
            } => self.dot_call(receiver, *safe, name, args, block.as_ref(), span),
            _ => unreachable!("only calls get here"),
        };
        self.check_outer_try(expr);
        value
    }

    /// `receiver.name(...)`
    fn dot_call(
        &mut self,
        receiver: &Expr,
        safe: bool,
        written_name: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let (name, bang) = split_bang(written_name);
        if matches!(receiver.kind, ExprKind::SelfRef) && self.has_self() {
            return self.self_call(written_name, args, block, span);
        }
        if safe && self.safe_after_type(receiver, name, span) {
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        match self.named(receiver) {
            Some(Named::Class(id)) => return self.class_call(id, written_name, args, block, span),
            Some(Named::Enum(id)) => return self.variant_call(id, written_name, args, block, span),
            Some(Named::Module(scope)) => {
                return self.module_call(scope, written_name, args, block, span);
            }
            Some(Named::Const(_)) | None => {}
        }
        if name == "call" {
            let call = CallValue {
                receiver,
                safe,
                bang,
                args,
            };
            return self.call_value(&call, block, span);
        }
        let receiver = self.before_dot(receiver, safe);
        if name == "with"
            && let Some(splat) = args.iter().find(|arg| arg.is_splat())
        {
            self.emit(InstrKind::CheckWith(receiver), splat.value.span);
        }
        let class = self.typed_class(receiver, span);
        let class = class.map(|id| self.cx.classes[id].clone());
        let signature = class.as_ref().and_then(|class| class.signature(name));
        let values = match (&signature, &class) {
            (Some(signature), _) => {
                let mut order = Order::new(&signature.params);
                let hint = |(index, known)| signature.params.get(index).filter(|_| known);
                let hints = args.iter().map(|arg| hint(order.next(arg)));
                let hints = hints.map(|param| param.map(|param| param.hint.clone()));
                self.hinted(args, hints)
            }
            (None, Some(class)) if name == "with" => {
                let label = |arg: &Arg| Some(class.written_to(&arg.name.as_ref()?.name)?.0);
                self.hinted(args, args.iter().map(label))
            }
            _ => args.iter().map(|arg| self.value(&arg.value)).collect(),
        };
        let block_type = signature.and_then(|signature| signature.block.clone()?);
        let block = match (block_type, block) {
            (Some(ty), Some(block)) => {
                self.check_block_params(name, ty.params.len(), block);
                self.block_arg(name, block, None, Some(&ty.result))
            }
            (_, block) => self.method_block(name, block),
        };
        let call = self.method_call(receiver, name, bang, values, args, block);
        self.guarded(bang, span, |b| {
            let value = b.emit(call, span);
            if bang {
                return b.not_nil(written_name, value, Some(receiver), span);
            }
            value
        })
    }

    /// Values of arguments with what is known about them.
    fn hinted(&mut self, args: &[Arg], hints: impl Iterator<Item = Option<Hint>>) -> Vec<VarId> {
        let args = args.iter().zip(hints);
        args.map(|(arg, hint)| self.value_as(&arg.value, &hint.unwrap_or_default()))
            .collect()
    }

    /// A name without parentheses that is not a variable: a field, a method or a function without
    /// arguments, or a typo.
    fn bare_name(&mut self, written: &str, span: Span) -> VarId {
        let (name, bang) = split_bang(written);
        if bang && let Some(message) = self.bang_after_name(name) {
            self.cx.error(span, message);
            return self.emit(InstrKind::Nil, span);
        }
        if let Some(field) = self.own_field(name) {
            let value = self.read_field(&field, span);
            return self.banged(written, field.bang, value, span);
        }
        if self.own_method(name).is_some() || written == "super!" {
            return self.call(written, &[], None, span);
        }
        let known = self.class_rule(name).is_some()
            || self.cx.function(self.scope, name).is_some()
            || BUILTINS.contains(&name)
            || self.is_assert_raises(name, span);
        if known {
            return self.call(written, &[], None, span);
        }
        let kind = self.unknown_name(name, span);
        self.emit(kind, span)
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
        } else if let Some(message) = self.hidden(name) {
            message
        } else if let Some(hint) = ruby_hint(name) {
            hint
        } else {
            format!("unknown name `{name}`: there is no variable or function called that")
        };
        self.cx.error(span, message);
        InstrKind::Nil
    }

    fn call(&mut self, written: &str, args: &[Arg], block: Option<&BlockArg>, span: Span) -> VarId {
        let (name, bang) = split_bang(written);
        if written == "super!" {
            let message = "`super` cannot have `!`, write `super ?? panic(\"...\")`";
            self.cx.error(span, message);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        if let Some(signature) = self.own_method(name) {
            return self.call_method(written, &signature, args, block, span);
        }
        match self.class_rule(name) {
            Some(ClassRule::Call(id)) => return self.class_call(id, written, args, block, span),
            Some(ClassRule::Wrong(message)) => {
                self.cx.error(span, message);
                self.check_rest(name, args, block);
                return self.emit(InstrKind::Nil, span);
            }
            None => {}
        }
        if let Some(signature) = self.cx.function(self.scope, name) {
            let value = self.call_function(written, &signature, None, args, block, span);
            return self.banged(written, signature.bang, value, span);
        }
        if self.is_assert_raises(name, span) {
            return self.assert_raises(bang, args, block, span);
        }
        if bang
            && BUILTINS.contains(&name)
            && name != "gets"
            && let Err(message) = Bang::Useless.check(name)
        {
            self.cx.error(span, message);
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
        } else if let Some(message) = self.hidden(name) {
            self.cx.error(span, message);
        } else {
            let message =
                ruby_hint(name).unwrap_or_else(|| format!("there is no function `{name}`"));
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
        let told = told || bang && name != "gets";
        if name == "exit" {
            return self.exit(&values, args, told, span);
        }
        if name == "gets" {
            for arg in args.iter().filter(|arg| arg.name.is_none()) {
                self.cx.error(arg.value.span, "`gets` takes no arguments");
            }
            let line = self.emit(InstrKind::Gets, span);
            return self.banged(written, Bang::Optional, line, span);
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

    fn loop_forever(&mut self, args: &[Arg], block: Option<&BlockArg>, span: Span) -> VarId {
        // A named argument has already been reported.
        if let Some(arg) = args.iter().find(|arg| arg.name.is_none()) {
            self.cx.error(arg.value.span, "`loop` takes no arguments");
        }
        match block {
            None => self.needs_block("loop", span),
            Some(BlockArg::Code(block)) if !block.params.is_empty() => {
                self.cx
                    .error(block.span, "the `loop` block has no parameters");
            }
            Some(BlockArg::Method(method)) => {
                let MethodName { name, span } = &**method;
                let message = format!(
                    "the `loop` block has no parameters, there is nothing to call `&:{name}` on"
                );
                self.cx.error(*span, message);
            }
            Some(_) => {}
        }
        let source = block.and_then(|block| self.block_arg("loop", block, Some(0), None));
        if let (Some(block), Some(BlockSource::Value { .. })) = (block, &source) {
            let message = "a lambda cannot stop `loop`, write a block: `loop { ... }`";
            self.cx.error(block.span(), message);
        }
        let call = InstrKind::Call {
            func: Program::LOOP,
            args: Vec::new(),
            block: source,
        };
        self.emit(call, span)
    }

    fn needs_block(&mut self, name: &str, span: Span) {
        let message = format!("`{name}` needs a block: `{{ ... }}` or `do ... end` after the call");
        self.cx.error(span, message);
    }

    fn no_block(&mut self, name: &str, block: &BlockArg) {
        let message = format!("`{name}` does not take a block");
        self.cx.error(block.span(), message);
        // There will be no call with this block anyway.
        self.f.raising_block = None;
    }

    /// `x.call(...)` where `x` is a block, a variable with a lambda type or any other value.
    fn call_value(&mut self, call: &CallValue, block: Option<&BlockArg>, span: Span) -> VarId {
        let CallValue {
            receiver,
            safe,
            bang,
            args,
        } = *call;
        let mut ty = None;
        let mut owner = "";
        if let ExprKind::Local(name) = &receiver.kind {
            owner = name;
            match self.local(name) {
                Some((level, LocalKind::Block { ty, in_lambda })) => {
                    let (ty, in_lambda) = (ty.clone(), *in_lambda);
                    if in_lambda {
                        let message = format!(
                            "`{name}.call` is not allowed inside a lambda: the lambda may outlive \
                             the block"
                        );
                        self.cx.error(span, message);
                        return self.emit(InstrKind::Nil, span);
                    }
                    if safe || bang {
                        let message = if safe {
                            format!(
                                "a block always exists, write it with a dot: `{name}.call(...)`"
                            )
                        } else {
                            Bang::after_call(&format!("{name}.call(...)"))
                        };
                        self.cx.error(span, message);
                        self.check_rest("call", args, block);
                        return self.emit(InstrKind::Nil, span);
                    }
                    return self.call_block(name, level, ty, args, block, span);
                }
                Some((_, LocalKind::Var { hint, .. })) => ty = hint.lambda().cloned(),
                None => {}
            }
        }
        if let ExprKind::Name(name) = &receiver.kind
            && let Some(field) = self.own_field(name)
        {
            owner = name;
            ty = field.hint.lambda().cloned();
        }
        if bang && ty.is_some() {
            let dot = if safe { "?." } else { "." };
            let message = Bang::after_call(&format!("{owner}{dot}call(...)"));
            self.cx.error(span, message);
        }
        let receiver = self.before_dot(receiver, safe);
        let args_ready = match &ty {
            Some(ty) => self.typed_args(&format!("lambda `{owner}`"), owner, Some(ty), args, span),
            None => args.iter().map(|arg| self.value(&arg.value)).collect(),
        };
        let block = self.method_block("call", block);
        let call = self.method_call(receiver, "call", bang, args_ready, args, block);
        self.guarded(bang, span, |b| {
            let value = b.emit_call(call, ty.as_deref(), span);
            if bang {
                return b.not_nil("call!", value, Some(receiver), span);
            }
            value
        })
    }

    /// Arguments of `call` when the type of the block or lambda is known. Without a type only the
    /// names are checked.
    fn typed_args(
        &mut self,
        what: &str,
        name: &str,
        ty: Option<&FunctionType>,
        args: &[Arg],
        span: Span,
    ) -> Vec<VarId> {
        if let Some(ty) = ty
            && args.iter().any(Arg::is_splat)
        {
            return self.typed_spread(what, name, ty, args);
        }
        let mut values = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            if arg.name.is_some() {
                let message = format!("`{name}.call` has no named arguments");
                self.cx.error(arg.value.span, message);
            }
            let hint = ty.and_then(|ty| ty.params.get(i));
            values.push(self.value_as(&arg.value, hint.unwrap_or(&Hint::default())));
        }
        if let Some(ty) = ty
            && ty.params.len() != args.len()
        {
            let (need, given) = (ty.params.len(), args.len());
            let message = format!("{what} expects arguments: {need}, got: {given}");
            self.cx.error(span, message);
        }
        values
    }

    /// A call of a block or a lambda. If the result in the type is `nil`, there will be no other.
    fn emit_call(&mut self, call: InstrKind, ty: Option<&FunctionType>, span: Span) -> VarId {
        let result = self.emit(call, span);
        if ty.is_some_and(|ty| ty.nil) {
            return self.emit(InstrKind::Nil, span);
        }
        result
    }

    /// `block.call(...)`
    fn call_block(
        &mut self,
        name: &str,
        level: usize,
        ty: Option<Rc<FunctionType>>,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        if self.f.tries == 0 {
            let message = format!("`try` is needed before `{name}.call`: `try {name}.call(...)`");
            self.cx.error(span, message);
        }
        let what = format!("block `{name}`");
        let values = self.typed_args(&what, name, ty.as_deref(), args, span);
        if let Some(block) = block {
            self.method_block("call", Some(block));
            self.no_block(&format!("{name}.call"), block);
        }
        let call = if args.iter().any(Arg::is_splat) {
            self.spread(SpreadCall::Block { level }, values, args, None)
        } else {
            InstrKind::CallBlock {
                level,
                args: values,
                written: self.written(args),
            }
        };
        self.emit_call(call, ty.as_deref(), span)
    }

    /// A block for a method: how many parameters it must have is seen only at run time.
    fn method_block(&mut self, name: &str, block: Option<&BlockArg>) -> Option<BlockSource> {
        self.block_arg(name, block?, None, None)
    }

    /// The block after the call to `name` or the value after `&`. `None` if it cannot be passed.
    /// `need` is how many parameters are needed, if that is known. `&block` is checked by it.
    fn block_arg(
        &mut self,
        name: &str,
        block: &BlockArg,
        need: Option<usize>,
        result: Option<&Hint>,
    ) -> Option<BlockSource> {
        let (value, span) = match block {
            BlockArg::Code(block) => {
                let result = result.cloned().unwrap_or_default();
                return Some(BlockSource::Code(self.code_block(block, result)));
            }
            BlockArg::Method(method) => {
                let result = result.cloned().unwrap_or_default();
                return Some(BlockSource::Code(self.method_name(method, result)));
            }
            BlockArg::Value { value, span } => (value, *span),
        };
        let mut discard = false;
        if let ExprKind::Local(own) = &value.kind {
            match self.local(own) {
                Some((_, LocalKind::Block { in_lambda, .. })) if *in_lambda => {
                    let message = format!(
                        "`&{own}` is not allowed inside a lambda: the lambda may outlive the block"
                    );
                    self.cx.error(span, message);
                    return None;
                }
                Some((level, LocalKind::Block { ty, .. })) => {
                    let discard = ty.as_ref().is_some_and(|ty| ty.nil);
                    let given = ty.as_ref().map(|ty| ty.params.len());
                    if let (Some(need), Some(given)) = (need, given)
                        && need != given
                    {
                        let message = format!(
                            "block `{own}` has parameters: {given}, but the block for `{name}` \
                             must have: {need}"
                        );
                        self.cx.error(span, message);
                    }
                    return Some(BlockSource::Own { level, discard });
                }
                Some((_, LocalKind::Var { hint, .. })) => {
                    discard = hint.lambda().is_some_and(|ty| ty.nil);
                }
                None => {}
            }
        }
        if let ExprKind::Name(name) = &value.kind
            && let Some(field) = self.own_field(name)
        {
            discard = field.hint.lambda().is_some_and(|ty| ty.nil);
        }
        let value = if let ExprKind::Lambda(lambda) = &value.kind {
            // `passed_block` checks the number of parameters, only the result is needed here.
            let ty = result.map(|result| FunctionType {
                params: Vec::new(),
                result: result.clone(),
                nil: false,
            });
            let lambda = self.lambda(lambda, ty.as_ref(), value.span);
            self.emit(lambda, value.span)
        } else {
            self.value(value)
        };
        Some(BlockSource::Value { value, discard })
    }

    /// A lambda written where its type is known: the number of parameters must match.
    fn check_lambda_params(&mut self, lambda: &Lambda, ty: &FunctionType, span: Span) {
        let (need, given) = (ty.params.len(), lambda.params.len());
        if need != given {
            let message = format!(
                "by its type the lambda must have parameters: {need}, got: {given}. \
                 Write an unneeded parameter as `_`"
            );
            self.cx.error(span, message);
        }
    }

    /// A lambda is a separate IR function. What it sees outside lies in cells.
    fn lambda(&mut self, lambda: &Lambda, ty: Option<&FunctionType>, span: Span) -> InstrKind {
        let index = self.cx.blocks.len();
        self.cx.blocks.push(None);
        let in_lambdas = self.cx.for_cells(&lambda.body, self.class);
        let mut code = Code::new(self.cx.first_block + index, in_lambdas);

        // The cells are taken here, inside the lambda they become the first variables.
        let mut cells = Vec::new();
        let own = self.class.map(|id| self.cx.classes[id].clone());
        let is_own = |name: &str| own.as_ref().is_some_and(|class| class.has(name));
        let names = names(&lambda.body, &is_own);
        let names = names.into_iter().flat_map(|name| match self.def {
            Some(def) if name == SUPER => super_params(def),
            _ => vec![name],
        });
        let names: Vec<String> = names.collect();
        let outside = self.enter_lambda(span, &names);
        for name in names {
            let Some((level, kind)) = self.local(&name) else {
                continue;
            };
            let kind = match kind {
                LocalKind::Var { id, hint, .. } => {
                    let (id, hint) = (*id, hint.clone());
                    // A lambda outlives the method, and the struct may disappear or change.
                    cells.push(if name == SELF && self.in_struct() {
                        let object = self.object(span);
                        let copy = self.emit(InstrKind::Snapshot(object), span);
                        self.emit(InstrKind::NewCell(copy), span)
                    } else {
                        self.cell(level, id, span)
                    });
                    let cell = *cells.last().expect("the cell has just been added");
                    code.vars.push(Var {
                        name: Some(name.clone()),
                        ty: self.f.vars[cell].ty,
                    });
                    LocalKind::Var {
                        id: code.vars.len() - 1,
                        cell: true,
                        hint,
                    }
                }
                LocalKind::Block { ty, .. } => LocalKind::Block {
                    ty: ty.clone(),
                    in_lambda: true,
                },
            };
            code.locals.push(Local { name, kind });
        }

        let result = ty.map(|ty| ty.result.clone()).unwrap_or_default();
        let place = std::mem::replace(&mut self.place, Place::Lambda(result.clone()));
        let outer = std::mem::take(&mut self.outer);
        let around = std::mem::replace(&mut self.f, code);
        self.see_outside(&outside);
        let params = &lambda.params;
        for param in params {
            let (start, end) = (param.span.start, param.span.start + param.name.len());
            self.check_name(&param.name, Span { start, end }, "the lambda parameter");
        }
        let typed = self.typed(params.iter());
        let wanted = typed.iter().enumerate();
        let wanted = wanted.filter_map(|(i, (_, hint, _))| Some((i, hint.wanted()?)));
        let wanted = wanted.collect();
        self.params(typed.into_iter());
        for ty in params.iter().filter_map(|param| param.ty.as_ref()) {
            self.cx.check_type(self.scope, ty);
        }
        let value = self.tail(&lambda.body, &result, span);
        self.give_away(value, span);
        self.end(End::Return(value));
        self.settle_mixed();
        let code = std::mem::replace(&mut self.f, around);
        self.outer = outer;
        self.place = place;
        self.leave_lambda(span, outside);

        let func = code.id;
        let mut function = code.finish(
            format!("<lambda{}>", index + 1),
            self.class,
            params.len(),
            None,
        );
        function.cells = cells.len();
        function.wanted_params = wanted;
        self.cx.blocks[index] = Some(function);
        InstrKind::Lambda { func, cells }
    }

    /// `&:name` is the block `{ |x| x.name }`. The parameter is called `&:name`: a program cannot
    /// have such a variable.
    fn method_name(&mut self, method: &MethodName, result: Hint) -> FuncId {
        let MethodName { name, span } = method;
        let span = *span;
        let param = format!("&:{name}");
        let receiver = Expr {
            kind: ExprKind::Local(param.clone()),
            span,
        };
        let call = ExprKind::Call {
            receiver: Some(Box::new(receiver)),
            safe: false,
            name: name.clone(),
            args: Vec::new(),
            block: None,
        };
        let block = CodeBlock {
            params: vec![Slot {
                kind: SlotKind::Name(param),
                span,
            }],
            body: vec![Expr { kind: call, span }],
            span,
        };
        self.code_block(&block, result)
    }

    /// The body of a language block is a separate IR function.
    fn code_block(&mut self, block: &CodeBlock, result: Hint) -> FuncId {
        // The place is taken at once: there may be other blocks inside.
        let index = self.cx.blocks.len();
        self.cx.blocks.push(None);
        let names = self.f.in_lambdas.clone();
        let mut code = Code::new(self.cx.first_block + index, names);
        code.result = result.clone();
        let around = self.enter_repeated(place_of(&block.body));
        let known = self.flow_now();
        self.outer.push(std::mem::replace(&mut self.f, code));

        self.check_slots(&block.params, "the block parameter");
        // The parameter of a group is hidden: it is called as the group is written, there are no
        // such names.
        let names: Vec<String> = block.params.iter().map(slot_text).collect();
        let params = names.iter().map(String::as_str);
        self.params(params.map(|name| (name, Hint::default(), block.span)));
        for (param, slot) in block.params.iter().enumerate() {
            if is_group(slot) {
                self.declare_parts(slot, param);
            }
        }
        let value = self.tail(&block.body, &result, block.span);
        self.give_away(value, block.span);
        self.end(End::Return(value));
        self.settle_mixed();

        let outer = self
            .outer
            .pop()
            .expect("a block is written inside a function");
        let code = std::mem::replace(&mut self.f, outer);
        self.flow = known;
        self.leave_repeated(around);
        let id = code.id;
        self.f.raising_block = code.raises.then_some(block.span);
        let name = format!("<block{}>", index + 1);
        let function = code.finish(name, self.class, block.params.len(), Some(self.f.id));
        self.cx.blocks[index] = Some(function);
        id
    }

    /// `Shop.format(50)`
    fn module_call(
        &mut self,
        scope: ScopeId,
        written: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let (name, _) = split_bang(written);
        let module = &self.cx.scopes[scope];
        let full_name = format!("{}.{written}", module.name);
        if let Some(signature) = module.functions.get(name).cloned() {
            let value = self.call_function(&full_name, &signature, None, args, block, span);
            return self.banged(written, signature.bang, value, span);
        }
        let message = format!("module `{}` has no function `{name}`", module.name);
        self.cx.error(span, message);
        self.check_rest(name, args, block);
        self.emit(InstrKind::Nil, span)
    }

    /// A method has `object`: it is its `self`. `written` is the name for errors, as in the call,
    /// together with `!`.
    fn call_function(
        &mut self,
        written: &str,
        signature: &Signature,
        object: Option<VarId>,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let (name, bang) = split_bang(written);
        let given = self.arguments(name, signature, args, span);
        if args.iter().any(Arg::is_splat) {
            let call = SpreadCall::Function {
                func: signature.id,
                name: name.into(),
                object,
                params: signature.describe_params(),
            };
            let block = self.passed_block(name, signature, block, span);
            let call = self.spread(call, given.written, args, block);
            return self.guarded(bang, span, |b| b.emit(call, span));
        }
        let mut rest = Some(given.rest);
        let mut ready: Vec<VarId> = object.into_iter().collect();
        for (param, value) in signature.params.iter().zip(given.params) {
            let value = match (value, param.default) {
                _ if param.rest => {
                    let items = rest.take().unwrap_or_default();
                    self.rest_array(items, span)
                }
                (Some(value), _) => value,
                (None, Some(default)) => {
                    let call = InstrKind::Call {
                        func: default,
                        args: ready.clone(),
                        block: None,
                    };
                    // This is already the call itself: inside `find!` such an argument is not seen.
                    self.guarded(bang, span, |b| b.emit(call, span))
                }
                // This has already been reported.
                (None, None) => self.emit(InstrKind::Nil, span),
            };
            ready.push(value);
        }
        let call = InstrKind::Call {
            func: signature.id,
            args: ready,
            block: self.passed_block(name, signature, block, span),
        };
        self.guarded(bang, span, |b| b.emit(call, span))
    }

    /// Checks the arguments and matches them to parameters. After `*items` the place of an ordinary
    /// argument is unknown, so not all `params` are filled here, and the call itself checks the
    /// rest.
    fn arguments(&mut self, name: &str, signature: &Signature, args: &[Arg], span: Span) -> Given {
        let params = &signature.params;
        let mut order = Order::new(params);
        let rest = order.rest;
        let spread = args.iter().any(Arg::is_splat);
        let mut given = Given {
            params: vec![None; params.len()],
            rest: Vec::new(),
            written: Vec::new(),
        };
        for arg in args {
            let (index, known) = order.next(arg);
            if arg.is_splat() {
                given.written.push(self.value(&arg.value));
                continue;
            }
            let to_rest = rest == Some(index);
            let hint = params.get(index).filter(|_| known);
            let hint = hint.map(|param| param.hint.clone());
            let value = self.value_as(&arg.value, &hint.unwrap_or_default());
            if let Some(param) = params.get(index).filter(|param| known && !param.rest) {
                self.expect(param.ty, value, arg.value.span);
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

    fn passed_block(
        &mut self,
        name: &str,
        signature: &Signature,
        block: Option<&BlockArg>,
        span: Span,
    ) -> Option<BlockSource> {
        let ty = signature.block.as_ref().and_then(|ty| ty.as_deref());
        let Some(block) = block else {
            if signature.block.is_some() {
                self.needs_block(name, span);
            }
            return None;
        };
        if let (Some(ty), BlockArg::Code(block)) = (ty, block)
            && ty.params.len() != block.params.len()
        {
            let (need, given) = (ty.params.len(), block.params.len());
            let message = format!(
                "the block for `{name}` must have parameters: {need}, got: {given}. \
                 Write an unneeded parameter as `_`"
            );
            self.cx.error(block.span, message);
        }
        if let (Some(ty), BlockArg::Method(method)) = (ty, block)
            && ty.params.len() != 1
        {
            let need = ty.params.len();
            let message = format!(
                "the block for `{name}` must have parameters: {need}, but `&:{}` has only one",
                method.name
            );
            self.cx.error(method.span, message);
        }
        // A lambda from a variable is checked at run time, but this one is written right here.
        if let (Some(ty), BlockArg::Value { value, .. }) = (ty, block)
            && let ExprKind::Lambda(lambda) = &value.kind
        {
            self.check_lambda_params(lambda, ty, value.span);
        }
        let need = ty.map(|ty| ty.params.len());
        let source = self.block_arg(name, block, need, ty.map(|ty| &ty.result));
        if signature.block.is_none() {
            self.no_block(name, block);
        }
        source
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

/// Arguments of a call.
struct Given {
    /// In the order of parameters, `*parts` is always empty here.
    params: Vec<Option<VarId>>,
    /// Elements of `*parts`.
    rest: Vec<VarId>,
    /// All of them, as written in the call.
    written: Vec<VarId>,
}

/// `receiver.call(args)`
struct CallValue<'a> {
    receiver: &'a Expr,
    /// `?.`
    safe: bool,
    /// `call!`
    bang: bool,
    args: &'a [Arg],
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
        ExprKind::Chain(inner) | ExprKind::Try(inner) => path(inner),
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

/// What `!` will do with a value of this type.
fn bang(ty: Option<&Type>) -> Bang {
    match ty.map(|ty| &ty.kind) {
        Some(TypeKind::Optional(_)) => Bang::Optional,
        _ => Bang::Useless,
    }
}

/// Whether it is a declaration or a command. A constant is a declaration too.
fn is_declaration(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Def(_)
        | ExprKind::Class(_)
        | ExprKind::Enum(_)
        | ExprKind::Module(_)
        | ExprKind::Test(_)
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
