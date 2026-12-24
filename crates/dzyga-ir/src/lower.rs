//! Перевод дерева в IR. Здесь же проверяем имена и аргументы.

mod assert;
mod assert_raises;
mod branches;
mod classes;
mod console;
mod dbg;
mod enums;
mod nil;
mod rescue;
mod scopes;
mod spread;
mod typing;
mod unpack;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dzyga_syntax::ast::{
    Arg, BlockArg, Body, Class, CodeBlock, Def, Enum, Expr, ExprKind, Group, Lambda, MethodName,
    Param, Slot, SlotKind, StrPiece, Test, Type, TypeKind,
};
use dzyga_syntax::{Error, Op, Sources, Span, Tree, ruby_hint};

use crate::builtins::builtins;
use crate::names::{SELF, SUPER, names, names_in_lambdas};
use crate::types::TypeError;
use crate::{
    Bang, BinaryOp, Block, BlockId, BlockSource, ClassId, ConstId, Constant, End, EnumId, FieldId,
    FuncId, Function, Instr, InstrKind, ItemPart, Literal, OuterVar, Program, Region, RegionId,
    SpreadCall, Ty, UnaryOp, Var, VarId, Wanted, missing_argument, rest_by_name,
};
use classes::{Around, ClassInfo, ClassRule, lower_class, lower_group, lower_test};
pub use console::{Added, Console, Opened};
use enums::EnumInfo;
use nil::Chain;
pub use nil::split_bang;
use scopes::{ARGS, BodyConst, Missing, Named, Scope, ScopeId, path_names};
use spread::has_splat;
use typing::{param_type, result_type};
use unpack::{is_group, slot_text, slot_texts};

const BUILTINS: &[&str] = &["puts", "panic", "exit", "gets", "dbg", "loop"];

pub struct Lowered {
    /// Программа или все найденные ошибки по порядку в файле.
    pub program: Result<Program, Vec<Error>>,
    /// Предупреждения запуску не мешают.
    pub warnings: Vec<Error>,
    /// Only for compiled programs, the interpreter runs the program anyway.
    pub type_errors: Vec<TypeError>,
}

/// Переводит дерево, которое дал `dzyga_syntax::parse`.
pub fn lower(body: &[Expr]) -> Lowered {
    lower_as(&[body], Some(0), None, false)
}

/// Та же программа для запуска тестов: команды файла проверены, но выполняются из них только
/// константы.
pub fn lower_tests(body: &[Expr]) -> Lowered {
    lower_as(&[body], Some(0), None, true)
}

/// Переводит все файлы проекта вместе. Выполняются команды только из `main`, это его номер в
/// `trees`.
pub fn lower_files(trees: &[Tree], main: usize, sources: &Sources) -> Lowered {
    let main_name = &sources.file(trees[main].start).name;
    let project = Some((sources, Some(&**main_name)));
    lower_as(&bodies(trees), Some(main), project, false)
}

/// Переводит все файлы проекта для запуска тестов. Запущенного файла нет: команды проверены во
/// всех, а константы каждого вычисляются как у остальных файлов.
pub fn lower_project_tests(trees: &[Tree], sources: &Sources) -> Lowered {
    lower_as(&bodies(trees), None, Some((sources, None)), true)
}

fn bodies(trees: &[Tree]) -> Vec<&[Expr]> {
    trees.iter().map(|tree| &*tree.body).collect()
}

/// `project` это файлы проекта и имя запущенного, если он есть.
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
        warnings: cx.warnings,
        type_errors: cx.type_errors,
    }
}

/// То же, но имена программы остаются в `cx`.
fn lower_in(
    cx: &mut Context,
    files: &[&[Expr]],
    main: Option<usize>,
    project: Option<(&Sources, Option<&str>)>,
    only_constants: bool,
) -> Result<Program, Vec<Error>> {
    if let Some((sources, main_name)) = project {
        cx.files = sources.files().iter().map(|file| file.start).collect();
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

    // Когда запущенного файла нет, команды всех файлов идут в главную функцию, но обходятся.
    let skipped = if main.is_none() { files } else { &[] };
    let body = main.map_or(&[][..], |main| files[main]);
    let others = std::mem::take(&mut cx.other_constants);
    let mut main = Builder::new(cx, Place::File, Owner::FILE, Program::MAIN, body);
    // Чтение константы без значения само вызывает её функцию.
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
    Ok(Program {
        functions,
        classes: cx.classes.iter().map(|class| class.describe()).collect(),
        enums: cx.enums.iter().map(|info| info.about.clone()).collect(),
        constants: cx.constants.clone(),
        tests,
    })
}

/// Дописывает функции всего, что собрал `collect`, а за ними тела блоков.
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
            // О неверном родителе уже сказали, а без него ошибкой стало бы каждое имя оттуда.
            Item::Class(id, _) if cx.classes[id].broken => {}
            Item::Const(scope, ..) if cx.in_broken(scope) => {}
            // О командах этого файла уже сказали, а их переменные могут быть и в значении.
            Item::Const(Scope::FILE, _, _, value) if cx.has_commands(value.span) => {}
            Item::Enum(..) => {}
            Item::Class(id, class) => lower_class(cx, id, class, functions),
            Item::Const(scope, id, ty, value) => {
                let owner = Owner::scope(cx, scope);
                let code = std::slice::from_ref(value);
                let mut function = Builder::new(cx, Place::Value, owner, functions.len(), code);
                if let Some(span) = function.cx.constants[id].span {
                    let vars = function.cx.vars_around.remove(&span.start);
                    function.file_vars = vars.unwrap_or_default();
                }
                let hint = function.hint(ty);
                let value = function.value_as(value, &hint);
                let constant = &function.cx.constants[id];
                let name = constant.name.clone();
                if let (Some(_), Some(span)) = (constant.func, constant.span) {
                    function.emit(InstrKind::SetConst(id, value), span);
                }
                function.end(End::Return(value));
                functions.push(function.finish(name, 0));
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
    // Без ошибок номера, розданные заранее, совпадают с местом функций в списке.
    debug_assert!(!cx.errors.is_empty() || functions.len() == cx.first_block);
    let blocks = std::mem::take(&mut cx.blocks);
    functions.extend(blocks.into_iter().map(|b| b.expect("тело блока готово")));
}

/// То, из чего получаются функции IR.
enum Item<'a> {
    /// Функция файла или модуля.
    Def(ScopeId, &'a Def),
    Class(ClassId, &'a Class),
    /// Своих функций у `enum` нет.
    Enum(EnumId, &'a Enum),
    /// Константа, у которой своя функция: из тела модуля или класса и любая из файла, который не
    /// запускали. Её тип и значение.
    Const(ScopeId, ConstId, Option<&'a Type>, &'a Expr),
    /// `test` и место от этого слова до `end`.
    Test(&'a Test, Span),
    /// `describe` прямо в файле.
    Group(&'a Group),
}

/// Где написан код.
#[derive(Clone, Copy)]
struct Owner {
    /// Тело, с которого начинается поиск имён.
    scope: ScopeId,
    /// Класс, в тексте которого написан код. У класса, вложенного в другой, это он сам.
    class: Option<ClassId>,
    /// Есть ли объект: в `def self.` и значении константы его нет.
    object: bool,
}

impl Owner {
    const FILE: Self = Self {
        scope: Scope::FILE,
        class: None,
        object: false,
    };

    /// Код без объекта прямо в этом теле.
    fn scope(cx: &Context, scope: ScopeId) -> Self {
        Self {
            scope,
            class: cx.scopes[scope].class,
            object: false,
        }
    }
}

/// Если у кода есть объект, первый параметр функции это `self`.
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
    function.check_signature(def);
    let end = end_of(&def.body);
    let result = if def.result.is_some() {
        let hint = function.hint(def.result.as_ref());
        let result = function.tail(&def.body, &hint, end);
        let place = def.body.last().map_or(end, |last| last.span);
        function.expect_result(def, result, place);
        result
    } else {
        for statement in &def.body {
            function.statement(statement);
        }
        function.emit(InstrKind::Nil, end)
    };
    function.end(End::Return(result));
    let mut function = function.finish(full_name.clone(), own + params.len());
    let block = def.params.iter().find(|p| p.block);
    let block_type = block.and_then(|p| cx.block_type(owner.scope, p.ty.as_ref()));
    function.block_params = block_type.map(|ty| ty.params.len());
    function.result = result_type(def);
    functions.push(function);

    // Значение по умолчанию это отдельная функция от предыдущих параметров.
    for (i, param) in params.iter().enumerate() {
        let Some(default) = &param.default else {
            continue;
        };
        let code = std::slice::from_ref(default);
        let id = functions.len();
        let mut function = Builder::with_params(cx, def, owner, id, &params[..i], code);
        function.in_param = true;
        for param in &params[..i] {
            function.set_declared(&param.name, param_type(param));
        }
        let hint = function.hint(param.ty.as_ref());
        let value = function.value_as(default, &hint);
        let ty = param_type(param);
        function.expect(ty, value, default.span);
        function.end(End::Return(value));
        let mut function = function.finish(format!("{full_name}.{}", param.name), own + i);
        function.result = ty;
        functions.push(function);
    }
}

/// То, что известно обо всей программе.
#[derive(Default)]
struct Context {
    type_errors: Vec<TypeError>,
    /// Types of results of functions with a written signature.
    results: HashMap<FuncId, Ty>,
    /// Тела с именами, первое это сам файл.
    scopes: Vec<Rc<Scope>>,
    classes: Vec<Rc<ClassInfo>>,
    enums: Vec<Rc<EnumInfo>>,
    constants: Vec<Constant>,
    /// Программу дописывает консоль: у любого класса потом может появиться наследник.
    in_console: bool,
    /// Где начинается текущий ввод консоли. Ноль, пока вводов не было.
    input: usize,
    /// Тексты классов из прошлых вводов по номерам, без тел: с ними сверяют наследников.
    old_classes: Vec<Rc<Class>>,
    /// Начала файлов программы. Пусто, если он один.
    files: Vec<usize>,
    /// Собираем ли имена из файла, который запустили.
    in_main: bool,
    /// Константы остальных файлов в том порядке, в каком их вычисляют.
    other_constants: Vec<BodyConst>,
    /// Номер ошибки о повторе имени и место, где это имя уже есть в другом файле.
    other_places: Vec<(usize, Span)>,
    /// Номера остальных файлов, в которых есть команды: это ошибка.
    with_commands: HashSet<usize>,
    /// Номера файлов со своей функцией или методом `assert_raises`.
    own_checks: HashSet<usize>,
    /// Константы из тел, которые ещё не отнесли к командам файла.
    body_constants: Vec<BodyConst>,
    /// Где в файле начинается `module` или `class` и какие в нём константы.
    constants_at: HashMap<usize, Vec<BodyConst>>,
    /// Где начинается константа файла, которую вычисляют для тестов проекта, и какие переменные
    /// этого файла стоят выше неё.
    vars_around: HashMap<usize, Vec<String>>,
    errors: Vec<Error>,
    warnings: Vec<Error>,
    /// Тела блоков языка и лямбд. `None`, пока тело ещё переводим.
    blocks: Vec<Option<Function>>,
    /// Номер первого из них: они идут после всех функций.
    first_block: FuncId,
}

/// Подсказки о типах здесь появляются, когда известны все имена, см. `fill_hints`.
struct Signature {
    id: FuncId,
    params: Vec<ParamInfo>,
    result: Hint,
    bang: Bang,
    /// Есть у функции с `&block`.
    block: Option<Option<Rc<FunctionType>>>,
}

/// Тип блока или лямбды: `Int -> Int`.
struct FunctionType {
    params: Vec<Hint>,
    result: Hint,
    /// Результат `nil`, что бы ни стояло в конце.
    nil: bool,
}

/// Что известно о значении из типа, написанного для этого места. `?` в типе не считаем.
#[derive(Clone, Default)]
enum Hint {
    /// Тип не написан или в нём нет ничего из того, что ниже.
    #[default]
    None,
    /// Целое число из кода станет дробным.
    Float,
    /// Символ из кода станет вариантом.
    Enum(EnumId),
    Lambda(Rc<FunctionType>),
    /// Элемент.
    Array(Rc<Hint>),
    /// Ключ и значение.
    Hash(Rc<(Hint, Hint)>),
    /// Значение.
    Set(Rc<Hint>),
    /// Части по порядку.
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

    /// Подсказка для значений прямо в `[ ]`.
    fn item(&self) -> Self {
        match self {
            Self::Array(item) => Self::clone(item),
            _ => Self::None,
        }
    }

    /// Подсказки для ключей и значений в `{ }`.
    fn entry(&self) -> (Self, Self) {
        match self {
            Self::Hash(entry) => (**entry).clone(),
            _ => (Self::None, Self::None),
        }
    }

    /// Подсказка для значений в `Set[ ]`.
    fn set_item(&self) -> Self {
        match self {
            Self::Set(item) => Self::clone(item),
            _ => Self::None,
        }
    }

    /// Подсказка для части кортежа с этим номером.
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

    /// То, что нужно знать при запуске.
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
    /// `*parts`, тогда `hint` это о его элементе.
    rest: bool,
}

impl Context {
    /// Собирает функции, классы и константы: ими можно пользоваться и выше их описания.
    fn collect<'a>(&mut self, files: &[&'a [Expr]], main: Option<usize>) -> Vec<Item<'a>> {
        self.scopes.push(Rc::new(Scope::new(None, None, "".into())));
        self.constants.push(Constant {
            name: ARGS.into(),
            span: None,
            func: None,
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

    /// Имена файла, который запустили: константы в нём вычисляют на их месте.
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

    /// Когда известны все имена. `next_id` это номер первого тела блока.
    fn finish_collect(&mut self, items: &[Item], next_id: FuncId) {
        self.inherit(items);
        self.check_nested_structs(items);
        self.first_block = next_id;
    }

    /// Ошибки по порядку в файле, если они есть. Предупреждения тоже ставит по порядку.
    fn check(&mut self) -> Result<(), Vec<Error>> {
        self.warnings.sort_by_key(|warning| warning.span.start);
        if self.errors.is_empty() {
            return Ok(());
        }
        self.errors.sort_by_key(|error| error.span.start);
        Err(std::mem::take(&mut self.errors))
    }

    /// Номер файла, в котором стоит это место.
    fn file(&self, span: Span) -> usize {
        self.files.partition_point(|start| *start <= span.start)
    }

    fn same_file(&self, a: Span, b: Span) -> bool {
        self.file(a) == self.file(b)
    }

    /// В файле, который не запускали, могут быть только объявления. Говорим о первой команде.
    fn check_no_commands(&mut self, body: &[Expr], main: &str) {
        let Some(command) = body.iter().find(|expr| !is_declaration(expr)) else {
            return;
        };
        let message = format!(
            "запущен `{main}`, а в остальных файлах проекта могут быть только объявления, \
             константы и тесты. Перенеси эту команду в `{main}` или в функцию"
        );
        self.error(command.span, message);
        let file = self.file(command.span);
        self.with_commands.insert(file);
    }

    /// Дописывает к ошибкам о повторе имени место в другом файле.
    fn name_other_places(&mut self, sources: &Sources) {
        for (error, other) in std::mem::take(&mut self.other_places) {
            let name = &sources.file(other.start).name;
            let (line, _) = sources.line_col(other.start);
            let place = format!(". Другое объявление: {name}:{line}");
            self.errors[error].message += &place;
        }
    }

    fn has_commands(&self, span: Span) -> bool {
        self.with_commands.contains(&self.file(span))
    }

    /// Прямо в теле класса с неверным родителем.
    fn in_broken(&self, scope: ScopeId) -> bool {
        let class = self.scopes[scope].class;
        class.is_some_and(|id| self.classes[id].broken)
    }

    /// Номера раздаём в том же порядке, в каком `lower_def` и `lower_class` добавляют функции.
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
                    self.error(ty.span, "тип блока пишем как `Int -> Int`");
                }
                if let Some(default) = &param.default {
                    let message = "у блока не бывает значения по умолчанию";
                    self.error(default.span, message);
                }
                continue;
            }
            params.push(ParamInfo {
                name: param.name.clone(),
                ty: Ty::Dynamic,
                hint: Hint::default(),
                default: param.default.as_ref().map(|_| take_id()),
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

    /// Дополняет сигнатуры, поля и данные вариантов тем, что известно из типов. Делаем это
    /// вторым обходом: `enum` может быть объявлен ниже.
    fn fill_hints(&mut self, items: &[Item]) {
        let mut seen = HashSet::new();
        for item in items {
            match item {
                Item::Def(scope, def) => {
                    // О втором `def` с тем же именем уже сказали, сигнатура здесь от первого.
                    if !seen.insert((*scope, def.name.as_str())) {
                        continue;
                    }
                    let functions = &mut self.scope_mut(*scope).functions;
                    let mut signature = functions.remove(&def.name).expect("она уже собрана");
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
        let signature = Rc::get_mut(signature).expect("сигнатуры ещё никому не отдали");
        signature.result = self.hint(scope, def.result.as_ref());
        self.results.insert(signature.id, result_type(def));
        let mut params = signature.params.iter_mut();
        for param in &def.params {
            if param.block {
                signature.block = Some(self.block_type(scope, param.ty.as_ref()));
            } else if let Some(known) = params.next() {
                known.hint = self.hint(scope, param.ty.as_ref());
                known.ty = param_type(param);
                if let Some(default) = known.default {
                    self.results.insert(default, known.ty);
                }
            }
        }
    }

    // Что известно из типа. `scope` это тело, где тип написан.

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

    /// Имена, которым нужна ячейка: они встречаются в лямбдах внутри этого кода.
    fn for_cells(&self, body: &[Expr], class: Option<ClassId>) -> Rc<HashSet<String>> {
        let is_own = |name: &str| class.is_some_and(|id| self.classes[id].has(name));
        Rc::new(names_in_lambdas(body, &is_own).into_iter().collect())
    }

    fn error(&mut self, span: Span, message: impl Into<String>) {
        let message = message.into();
        self.errors.push(Error { span, message });
    }

    fn unsupported(&mut self, span: Span, what: &str) {
        self.error(span, format!("пока не умею {what}"));
    }
}

/// Переменная программы, видимая в этом месте.
struct Local {
    name: String,
    kind: LocalKind,
}

#[derive(Clone)]
enum LocalKind {
    Var {
        id: VarId,
        /// Лежит ли в переменной ячейка со значением, а не само значение.
        cell: bool,
        hint: Hint,
    },
    /// Параметр `&block`.
    Block {
        ty: Option<Rc<FunctionType>>,
        /// Из лямбды блок виден, но трогать его нельзя: он может жить меньше.
        in_lambda: bool,
    },
}

/// Куда ведут `break` и `next`.
struct Loop {
    after: BlockId,
    next: BlockId,
    /// Это не цикл, а блок `assert_raises`: выйти из него раньше проверки нельзя.
    asserts: bool,
}

/// Чей код собираем. Из него выходит `return`, в том числе из блоков языка.
#[derive(Clone)]
enum Place<'a> {
    File,
    Test,
    Def(&'a Def),
    /// Значение поля по умолчанию или константы из тела.
    Value,
    /// Что известно о результате лямбды.
    Lambda(Hint),
}

/// Собирает одну функцию и блоки языка внутри неё.
struct Builder<'a> {
    cx: &'a mut Context,
    place: Place<'a>,
    /// Тело, с которого начинается поиск имён.
    scope: ScopeId,
    /// Класс, в тексте которого написан код.
    class: Option<ClassId>,
    /// Есть ли у кода объект. В `def self.` и значении константы есть класс, но не объект.
    object: bool,
    /// Функция или метод вокруг, в том числе вокруг лямбды.
    def: Option<&'a Def>,
    /// Значение ли это параметра по умолчанию.
    in_param: bool,
    /// Есть в значении поля по умолчанию: его номер. Видны только поля выше.
    default_of: Option<FieldId>,
    /// Новые переменные, значение которых сейчас вычисляем.
    assigned: Vec<String>,
    /// Переменные файла вокруг константы, которую вычисляем для тестов: значений у них нет.
    file_vars: Vec<String>,
    /// То, что собираем сейчас: сама функция или тело блока языка.
    f: Code,
    /// Код, внутри которого написан `f`, снаружи внутрь. У лямбды начинается заново.
    outer: Vec<Code>,
}

/// Блок IR, который ещё собираем.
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

/// Одна функция IR.
struct Code {
    id: FuncId,
    vars: Vec<Var>,
    blocks: Vec<Draft>,
    current: BlockId,
    regions: Vec<Region>,
    /// Область, в которую попадают новые блоки.
    region: Option<RegionId>,
    /// Сколько обходов коллекций открыто в этом месте.
    walks: usize,
    locals: Vec<Local>,
    loops: Vec<Loop>,
    /// Цепочки с `?.` вокруг этого места, последняя самая близкая.
    chains: Vec<Chain>,
    /// Сколько тел `if`, `while` и `for` открыто.
    nested: usize,
    /// Сколько `try` стоит слева от этого места. `try` снаружи блока языка сюда не входит.
    tries: usize,
    /// Сколько `rescue` ловит ошибки в этом месте.
    rescues: usize,
    /// Есть ли здесь `try` или `raise`, ошибку которого никто не ловит.
    raises: bool,
    /// Последний блок языка внутри этого кода, если из него так выходит ошибка.
    raising_block: Option<Span>,
    /// Что известно о результате блока языка.
    result: Hint,
    /// Имена, которые встречаются в лямбдах. Переменным с такими именами нужна ячейка.
    in_lambdas: Rc<HashSet<String>>,
    /// Новые переменные ввода консоли: пустые ячейки для них уже есть.
    given: HashMap<String, VarId>,
}

impl Code {
    fn new(id: FuncId, in_lambdas: Rc<HashSet<String>>) -> Self {
        Self {
            id,
            vars: Vec::new(),
            blocks: vec![Draft::new(None)],
            current: 0,
            regions: Vec::new(),
            region: None,
            walks: 0,
            locals: Vec::new(),
            loops: Vec::new(),
            chains: Vec::new(),
            nested: 0,
            tries: 0,
            rescues: 0,
            raises: false,
            raising_block: None,
            result: Hint::default(),
            in_lambdas,
            given: HashMap::new(),
        }
    }

    /// Даёт имя ячейке, которая уже лежит в этой переменной.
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
            end: block.end.expect("у каждого блока есть переход"),
        });
        Function {
            name,
            class,
            cells: 0,
            params,
            wanted_params: Vec::new(),
            block_params: None,
            outer,
            result: Ty::Dynamic,
            vars: self.vars,
            regions: self.regions,
            blocks: blocks.collect(),
        }
    }
}

impl<'a> Builder<'a> {
    /// `body` это код, который потом соберут.
    fn new(cx: &'a mut Context, place: Place<'a>, owner: Owner, id: FuncId, body: &[Expr]) -> Self {
        let in_lambdas = cx.for_cells(body, owner.class);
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

    /// Что известно из типа, написанного в этом коде.
    fn hint(&self, ty: Option<&Type>) -> Hint {
        self.cx.hint(self.scope, ty)
    }

    /// Параметры и что известно из их типов.
    fn typed<'p>(&self, params: impl Iterator<Item = &'p Param>) -> Vec<(&'p str, Hint, Span)> {
        let params = params.map(|p| {
            let hint = self.hint(p.ty.as_ref());
            let hint = if p.rest { Hint::array(hint) } else { hint };
            (&*p.name, hint, p.span)
        });
        params.collect()
    }

    fn finish(self, name: String, params: usize) -> Function {
        self.f.finish(name, self.class, params, None)
    }

    // Блоки и инструкции

    fn block(&mut self) -> BlockId {
        self.f.blocks.push(Draft::new(self.f.region));
        self.f.blocks.len() - 1
    }

    /// Заканчивает текущий блок. После `return`, `break`, `next` и `raise` он уже закончен.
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

    /// Код после `return`, `break`, `next` и `raise` проверяем, но в IR он не попадает.
    fn emit_to(&mut self, target: VarId, kind: InstrKind, span: Span) {
        if self.f.blocks[self.f.current].end.is_none() {
            self.set_type(target, &kind, span);
            let block = &mut self.f.blocks[self.f.current];
            block.instrs.push(Instr { target, kind, span });
        }
    }

    // Переменные

    /// Новая переменная с этим значением.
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

    /// Параметры: их значения уже лежат в первых переменных, ячейки создаём на том же месте.
    fn params<'p>(&mut self, params: impl Iterator<Item = (&'p str, Hint, Span)>) {
        let mut cells = Vec::new();
        // `super` без скобок в лямбде берёт все параметры метода, даже `_`.
        let of_method = matches!(self.place, Place::Def(_)) && self.outer.is_empty();
        let for_super = of_method && self.f.in_lambdas.contains(SUPER);
        for (name, hint, span) in params {
            let cell = for_super || self.f.in_lambdas.contains(name);
            let id = self.local_var(name, cell, hint);
            self.f.vars[id].ty = Ty::Dynamic;
            if cell {
                cells.push((id, span));
            }
        }
        for (id, span) in cells {
            self.emit_to(id, InstrKind::NewCell(id), span);
        }
    }

    /// Переменная и сколько блоков языка до неё: 0, если она в этой же функции IR.
    fn local(&mut self, name: &str) -> Option<(usize, &mut LocalKind)> {
        let codes = std::iter::once(&mut self.f).chain(self.outer.iter_mut().rev());
        codes.enumerate().find_map(|(level, code)| {
            let mut locals = code.locals.iter_mut().rev();
            let local = locals.find(|l| l.name == name)?;
            Some((level, &mut local.kind))
        })
    }

    /// Инструкция, которая читает переменную.
    fn read(&mut self, level: usize, var: VarId, cell: bool, span: Span) -> InstrKind {
        if cell {
            InstrKind::Load(self.cell(level, var, span))
        } else if level == 0 {
            InstrKind::Copy(var)
        } else {
            InstrKind::Outer(OuterVar { level, var })
        }
    }

    /// Переменная этой функции IR, где лежит сама ячейка.
    fn cell(&mut self, level: usize, var: VarId, span: Span) -> VarId {
        if level == 0 {
            var
        } else {
            self.emit(InstrKind::Outer(OuterVar { level, var }), span)
        }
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

    // Команды

    /// Команда, значение которой не нужно.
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
            // Без цикла вокруг они относятся к блоку языка, остальное не пропускает парсер.
            ExprKind::Break(value) => {
                if self.f.loops.last().is_some_and(|around| around.asserts) {
                    self.no_leaving_check("break", expr.span);
                }
                let end = match self.f.loops.last() {
                    Some(around) => self.jump(around.after),
                    None => {
                        let value = self.optional(value.as_deref(), &Hint::default(), expr.span);
                        End::Break(value)
                    }
                };
                self.end(end);
            }
            ExprKind::Next(value) => {
                // У `next` цикла значения не бывает, а здесь оно ни на что не влияет.
                if let (Some(_), Some(value)) = (self.f.loops.last(), value) {
                    self.value(value);
                }
                let end = match self.f.loops.last() {
                    Some(around) => self.jump(around.next),
                    None => {
                        let hint = self.f.result.clone();
                        let value = self.optional(value.as_deref(), &hint, expr.span);
                        self.leave(value)
                    }
                };
                self.end(end);
            }
            ExprKind::Raise(value) => self.raise(value, expr.span),
            ExprKind::Begin(begin) => self.begin(begin, None, &Hint::default(), expr.span),
            // Функции, типы и тесты уже собраны, на их месте вычисляем только константы.
            ExprKind::Def(_) | ExprKind::Enum(_) | ExprKind::Test(_) | ExprKind::Group(_) => {}
            ExprKind::Class(_) | ExprKind::Module(_) => {
                let constants = self.cx.constants_at.remove(&expr.span.start);
                for constant in constants.unwrap_or_default() {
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

    /// Команда файла, когда запускают тесты: константы вычисляем, остальное обходим.
    fn only_constant(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Class(_) | ExprKind::Module(_) => self.statement(expr),
            ExprKind::Assign { target, .. } if matches!(target.kind, ExprKind::Const(_)) => {
                // Команды с переменными не выполнятся, поэтому в значении их не видно.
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

    /// Файл проекта, когда запускают тесты: команды проверяем и обходим. Константы здесь не
    /// вычисляем, у каждой своя функция.
    fn skipped_file(&mut self, body: &[Expr]) {
        self.f.in_lambdas = self.cx.for_cells(body, None);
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
        // Переменные одного файла в другом не видны.
        self.f.locals.clear();
    }

    /// Значение, а если его не написали, то `nil`.
    fn optional(&mut self, value: Option<&Expr>, hint: &Hint, span: Span) -> VarId {
        match value {
            Some(value) => self.value_as(value, hint),
            None => self.emit(InstrKind::Nil, span),
        }
    }

    /// Тело конструкции. Переменные, созданные внутри, снаружи не видны.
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

    /// Команды и значение последней из них.
    fn tail(&mut self, body: &[Expr], hint: &Hint, end: Span) -> VarId {
        let Some((last, before)) = body.split_last() else {
            return self.emit(InstrKind::Nil, end);
        };
        for statement in before {
            self.statement(statement);
        }
        self.value_as(last, hint)
    }

    /// `result` это переменная для значения `if`, если оно нужно.
    fn if_else(
        &mut self,
        branches: &[(Expr, Body)],
        otherwise: Option<&Body>,
        result: Option<VarId>,
        hint: &Hint,
        span: Span,
    ) {
        let after = self.block();
        for (condition, body) in branches {
            let condition = self.condition(condition);
            let yes = self.block();
            let no = self.block();
            self.branch(condition, yes, no);
            self.f.current = yes;
            self.branch_body(body, result, hint, span);
            self.end(End::Jump(after));
            self.f.current = no;
        }
        self.branch_body(otherwise.unwrap_or(&Vec::new()), result, hint, span);
        self.end(End::Jump(after));
        self.f.current = after;
    }

    /// `condition ? yes : no`
    fn ternary(&mut self, condition: &Expr, parts: [&Expr; 2], hint: &Hint) -> VarId {
        let result = self.var(None);
        let after = self.block();
        let condition = self.condition(condition);
        let blocks = [self.block(), self.block()];
        self.branch(condition, blocks[0], blocks[1]);
        for (part, block) in parts.into_iter().zip(blocks) {
            self.f.current = block;
            let value = self.value_as(part, hint);
            self.emit_to(result, InstrKind::Move(value), part.span);
            self.end(End::Jump(after));
        }
        self.f.current = after;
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
        let condition = self.condition(condition);
        self.branch(condition, pass, after);
        self.f.current = pass;
        self.f.loops.push(Loop {
            after,
            next: check,
            asserts: false,
        });
        self.body(body);
        self.f.loops.pop();
        self.end(End::Jump(check));
        self.f.current = after;
    }

    fn for_loop(&mut self, slots: &[Slot], items: &Expr, body: &Body, span: Span) {
        self.check_slots(slots, "переменную");
        // Два места бывают только у `Hash`. Он ли справа, видно при запуске.
        let pair = (slots.len() > 1).then(|| slot_texts(slots));
        // Для коллекции `first` это номер элемента, а `last` размер.
        let (array, first, last, exclusive) = match &items.kind {
            // Диапазон без начала остановит `Walk`.
            ExprKind::Range {
                start: Some(start),
                end,
                exclusive,
            } => {
                let first = self.bound(start);
                let last = end.as_ref().map(|end| self.bound(end));
                if pair.is_some() {
                    let reason = "диапазон даёт по одному числу, второе имя в `for` лишнее";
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
                    "`{name}` уже есть, в цикле это другая переменная, снаружи `{name}` не изменится"
                ),
            });
        }

        // Счётчик отдельно от переменной цикла: её в теле можно менять.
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
                    // Обе части читаем до того, как начнём разбирать кортежи.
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
        self.f.loops.pop();
        self.end(End::Jump(step));

        self.f.current = step;
        if let (Some(last), false) = (last, exclusive) {
            // Конец может быть самым большим `Int`, поэтому сначала сравниваем.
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
            Place::File | Place::Value => (Hint::default(), Some("`return` вне функции и лямбды")),
            Place::Test => {
                let message = "`return` в тесте писать нельзя, это не функция";
                (Hint::default(), Some(message))
            }
            Place::Lambda(hint) => (hint.clone(), None),
            Place::Def(def) => {
                let problem = match (&def.result, value) {
                    (None, Some(_)) => Some(
                        "`return` со значением, а тип результата не написан: `def имя(...) : Тип`",
                    ),
                    (Some(_), None) => {
                        Some("у функции есть тип результата, напиши значение: `return значение`")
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
        let end = if self.outer.is_empty() {
            self.leave(result)
        } else {
            End::ReturnOuter(result)
        };
        self.end(end);
    }

    /// Результат лежит и в самом месте, поэтому как значение его берут через копию.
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
                let value = self.value_as(value, &hint);
                let in_file = matches!(self.place, Place::File);
                if !in_file || self.f.nested > 0 || !self.outer.is_empty() {
                    let message = if matches!(self.place, Place::Test) {
                        "константу создаём прямо в файле, а не в тесте"
                    } else {
                        "константу создаём прямо в файле, а не внутри `def`, `if`, цикла, блока \
                         или лямбды"
                    };
                    self.cx.error(target.span, message);
                    return value;
                }
                // Если имя занял класс, об этом уже сказали.
                let Some(Named::Const(id)) = self.cx.scopes[Scope::FILE].own(name) else {
                    return value;
                };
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
            _ => unreachable!("другое слева не пропускает парсер"),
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
                    self.check_name(name, target.span, "переменную");
                }
                (ExprKind::Name(_), Some(parent)) => {
                    let parent = self.cx.classes[parent].title();
                    let message = format!(
                        "`{name}` это поле {parent}, в наследнике его пишут через `self.{name}`"
                    );
                    self.cx.error(target.span, message);
                    if op != Op::Assign {
                        return self.value(value);
                    }
                }
                // Поле своего класса здесь уже не пропустил парсер.
                (_, Some(_)) if self.is_param(name) => {
                    let message = format!(
                        "`{name}` здесь параметр, менять его нельзя. Поле пиши через `self.{name}`"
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
                    let message = format!("блок `{name}` заменить нельзя");
                    self.cx.error(target.span, message);
                    return self.value(value);
                }
                None => None,
            },
            _ => None,
        };
        if op == Op::Assign {
            let Some((level, var, cell, hint)) = known else {
                // Новое имя видно только после присваивания.
                let hint = written;
                self.assigned.push(name.clone());
                let place = value.span;
                let value = self.value_as(value, &hint);
                self.assigned.pop();
                let declared = ty.map(|ty| self.local_type(ty));
                if let Some(ty) = declared {
                    self.expect(ty, value, place);
                }
                self.declare(name, hint, InstrKind::Move(value), span);
                if let Some(ty) = declared {
                    self.set_declared(name, ty);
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
                format!("переменной `{name}` ещё нет, сначала напиши `{name} = ...`")
            });
            self.cx.error(target.span, message);
            return self.value(value);
        };
        let old = self.read(level, var, cell, target.span);
        let old = self.emit(old, target.span);
        if op == Op::CoalesceAssign {
            return self.or_else(old, target.span, |b| {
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

    /// `items[i] = x`, `items[i] += x` и `items[i] ??= x`: массив и индекс вычисляем один раз.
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
            let new = self.value(value);
            return write(self, new, literal);
        }
        let read = InstrKind::Index {
            target,
            args: args.clone(),
            written: written.clone(),
        };
        let old = self.emit(read, place);
        if op == Op::CoalesceAssign {
            return self.or_else(old, place, |b| {
                let new = b.value(value);
                write(b, new, literal)
            });
        }
        let new = self.combine(op, old, value, span);
        write(self, new, Literal::Other)
    }

    /// Новое значение для `+=` и других составных присваиваний.
    fn combine(&mut self, op: Op, left: VarId, value: &Expr, span: Span) -> VarId {
        let literal = self.literal(value);
        let right = self.value(value);
        let op = compound(op);
        let left = if op == BinaryOp::Push {
            // Свой `<<` меняет структуру. Прочитанную копию можно: результат запишем обратно.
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

    // Выражения

    fn value(&mut self, expr: &Expr) -> VarId {
        self.value_as(expr, &Hint::default())
    }

    /// Значение для места, тип которого написан: там целое число из кода станет дробным,
    /// символ вариантом `enum`, а у лямбды проверим число параметров.
    fn value_as(&mut self, expr: &Expr, hint: &Hint) -> VarId {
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
            // Копия нужна, чтобы присваивание дальше в той же строке не изменило значение.
            ExprKind::Local(name) => match self.local(name) {
                Some((level, LocalKind::Var { id, cell, .. })) => {
                    let (id, cell) = (*id, *cell);
                    self.read(level, id, cell, span)
                }
                Some((_, LocalKind::Block { .. })) => {
                    let message = format!(
                        "блок нельзя сохранить, его можно только вызвать, `try {name}.call(...)`, \
                         или передать дальше, `&{name}`"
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
                // `-dbg(2)` то же, что `-2`.
                (Op::Minus, _) if self.literal(expr) == Literal::Int => {
                    InstrKind::Unary(UnaryOp::Neg, self.value_as(value, hint))
                }
                (Op::Minus, _) => InstrKind::Unary(UnaryOp::Neg, self.value(value)),
                (Op::Tilde, _) => InstrKind::Unary(UnaryOp::BitNot, self.value(value)),
                _ => InstrKind::Unary(UnaryOp::Not, self.condition(value)),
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
                let items = items.iter().map(|item| self.value_as(item, &hint));
                InstrKind::Array(items.collect())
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

    /// Что значит `Shop` или `Shop::Item`. `None`, если такого нет или это другое выражение.
    fn named(&self, expr: &Expr) -> Option<Named> {
        self.cx.find_path(self.scope, &path_names(expr)?).ok()
    }

    /// Значение константы, а для класса, модуля и неизвестного имени ошибка.
    fn constant(&mut self, expr: &Expr) -> InstrKind {
        let Some(path) = path_names(expr) else {
            let message = "перед `::` может быть только имя модуля или класса";
            self.cx.error(expr.span, message);
            return InstrKind::Nil;
        };
        let message = match self.cx.find_path(self.scope, &path) {
            Ok(Named::Const(id)) => return InstrKind::Const(id),
            Ok(Named::Class(id)) => self.cx.classes[id].not_a_value(),
            Ok(Named::Enum(id)) => self.cx.enums[id].not_a_value(),
            Ok(Named::Module(scope)) => {
                let name = &self.cx.scopes[scope].name;
                format!("`{name}` это модуль, а не значение. Функцию вызывают так: `{name}.имя`")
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

    /// То, что стоит перед точкой, `[ ]` или `<<`. Структуру здесь не копируем: её могут
    /// менять прямо на месте. Результат вызова и других выражений это уже копия.
    fn place(&mut self, expr: &Expr) -> VarId {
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
            // `try` ничего не меняет, поэтому структура остаётся на месте.
            ExprKind::Try(value) => {
                self.may_raise();
                return self.tried(|b| b.place(value));
            }
            _ => return self.value(expr),
        };
        self.emit(InstrKind::Place(Box::new(read)), span)
    }

    /// Может ли `receiver.name` быть полем. Остальное проверяет обычный вызов.
    fn may_be_field(&self, receiver: &Expr, name: &str) -> bool {
        // Результат `position!` это копия, как у вызова.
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
            self.cx.error(span, "число не помещается в `Int`");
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
        // В текст переводим, когда вычислены все вставки.
        for (part, piece) in parts.iter_mut().zip(pieces) {
            if matches!(piece, StrPiece::Value(_)) {
                *part = self.emit(InstrKind::Text(*part), span);
            }
        }
        InstrKind::Concat(parts)
    }

    fn binary(&mut self, op: Op, left: &Expr, right: &Expr, span: Span) -> VarId {
        let op = match op {
            Op::AndAnd | Op::OrOr => return self.logic(op, left, right, span),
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
        let left = if op == BinaryOp::Push {
            self.place(left)
        } else {
            self.value(left)
        };
        let right = self.value(right);
        let binary = InstrKind::Binary {
            op,
            left,
            right,
            literal,
        };
        self.emit(binary, span)
    }

    /// `&&` и `||`: правую часть вычисляем, только если она нужна.
    fn logic(&mut self, op: Op, left: &Expr, right: &Expr, span: Span) -> VarId {
        let result = self.var(None);
        let left_value = self.condition(left);
        self.emit_to(
            result,
            InstrKind::Unary(UnaryOp::Truth, left_value),
            left.span,
        );
        let more = self.block();
        let after = self.block();
        if op == Op::AndAnd {
            self.branch(result, more, after);
        } else {
            self.branch(result, after, more);
        }
        self.f.current = more;
        let right = self.condition(right);
        self.emit_to(result, InstrKind::Unary(UnaryOp::Truth, right), span);
        self.end(End::Jump(after));
        self.f.current = after;
        result
    }

    // Вызовы

    /// Любой вызов: функции, метода, лямбды, блока или `super`.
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
            _ => unreachable!("здесь только вызовы"),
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
        let values = args.iter().map(|arg| self.value(&arg.value)).collect();
        let block = self.method_block(name, block);
        let call = self.method_call(receiver, name, bang, values, args, block);
        self.guarded(bang, |b| {
            let value = b.emit(call, span);
            if bang {
                return b.not_nil(written_name, value, Some(receiver), span);
            }
            value
        })
    }

    /// Имя без скобок, которое не переменная: поле, метод или функция без аргументов или опечатка.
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

    /// Ошибка о переменной файла в значении константы, когда запускают тесты.
    fn file_var(&self, name: &str) -> Option<String> {
        self.file_vars.iter().any(|var| var == name).then(|| {
            let constant = name.to_uppercase();
            let place = if self.cx.in_console {
                "консоли"
            } else {
                "`dzyga test`"
            };
            format!(
                "`{name}` это переменная, а в {place} команды файла не выполняются. \
                 Сделай её тоже константой: `{constant} = ...`"
            )
        })
    }

    fn unknown_name(&mut self, name: &str, span: Span) -> InstrKind {
        let message = if self.assigned.iter().any(|new| new == name) {
            format!("переменной `{name}` ещё нет, она появится после этого присваивания")
        } else if let Some(message) = self.file_var(name) {
            message
        } else if let Some(message) = self.hidden(name) {
            message
        } else if let Some(hint) = ruby_hint(name) {
            hint
        } else {
            format!("`{name}` не знаю: нет ни переменной, ни функции с таким именем")
        };
        self.cx.error(span, message);
        InstrKind::Nil
    }

    fn call(&mut self, written: &str, args: &[Arg], block: Option<&BlockArg>, span: Span) -> VarId {
        let (name, bang) = split_bang(written);
        if written == "super!" {
            let message = "у `super` не бывает `!`, пиши `super ?? panic(\"...\")`";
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
                    let message = format!("у `{name}` нет параметра `{}`", label.name);
                    self.cx.error(arg.value.span, message);
                }
            }
        } else if self.own_field(name).is_some() {
            let message = if self.in_group() {
                format!("`{name}` это `let`, аргументов и блока у него нет")
            } else {
                no_field_args(name)
            };
            self.cx.error(span, message);
        } else if let Some(message) = self.hidden(name) {
            self.cx.error(span, message);
        } else {
            let message = ruby_hint(name).unwrap_or_else(|| format!("функции `{name}` нет"));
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
                let message = "у `panic` должен быть один аргумент: `panic \"текст\"`";
                self.cx.error(span, message);
                return self.emit(InstrKind::Nil, span);
            };
            let text = self.emit(InstrKind::Text(value), span);
            return self.emit(InstrKind::Panic(text), span);
        }
        // О другой ошибке в вызове уже сказали.
        let told = block.is_some() || args.iter().any(|arg| arg.name.is_some());
        let told = told || bang && name != "gets";
        if name == "exit" {
            return self.exit(&values, args, told, span);
        }
        if name == "gets" {
            for arg in args.iter().filter(|arg| arg.name.is_none()) {
                self.cx.error(arg.value.span, "у `gets` нет аргументов");
            }
            let line = self.emit(InstrKind::Gets, span);
            return self.banged(written, Bang::Optional, line, span);
        }
        // Правильный вызов `dbg` уже забрал `value_as`.
        if name == "dbg" {
            if !told {
                let message = "у `dbg` должен быть один обычный аргумент: `dbg(x)`";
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

    /// `exit` и `exit код`. `told` значит, что о другой ошибке в вызове уже сказали.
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
                    let message = "у `exit` один аргумент, это код выхода: `exit 1`";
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
        // Об именованном аргументе уже сказали.
        if let Some(arg) = args.iter().find(|arg| arg.name.is_none()) {
            self.cx.error(arg.value.span, "у `loop` нет аргументов");
        }
        match block {
            None => self.needs_block("loop", span),
            Some(BlockArg::Code(block)) if !block.params.is_empty() => {
                self.cx.error(block.span, "у блока `loop` нет параметров");
            }
            Some(BlockArg::Method(method)) => {
                let MethodName { name, span } = &**method;
                let message =
                    format!("у блока `loop` нет параметров, `&:{name}` вызвать не у чего");
                self.cx.error(*span, message);
            }
            Some(_) => {}
        }
        let source = block.and_then(|block| self.block_arg("loop", block, Some(0), None));
        if let (Some(block), Some(BlockSource::Value { .. })) = (block, &source) {
            let message = "лямбда не может остановить `loop`, напиши блок: `loop { ... }`";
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
        let message = format!("`{name}` нужен блок: `{{ ... }}` или `do ... end` после вызова");
        self.cx.error(span, message);
    }

    fn no_block(&mut self, name: &str, block: &BlockArg) {
        let message = format!("`{name}` блок не принимает");
        self.cx.error(block.span(), message);
        // Вызова с этим блоком всё равно не будет.
        self.f.raising_block = None;
    }

    /// `x.call(...)`, где `x` это блок, переменная с типом лямбды или любое другое значение.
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
                            "`{name}.call` внутри лямбды нельзя: она может жить дольше блока"
                        );
                        self.cx.error(span, message);
                        return self.emit(InstrKind::Nil, span);
                    }
                    if safe || bang {
                        let message = if safe {
                            format!("блок есть всегда, пиши через точку: `{name}.call(...)`")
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
            Some(ty) => self.typed_args(&format!("лямбды `{owner}`"), owner, Some(ty), args, span),
            None => args.iter().map(|arg| self.value(&arg.value)).collect(),
        };
        let block = self.method_block("call", block);
        let call = self.method_call(receiver, "call", bang, args_ready, args, block);
        self.guarded(bang, |b| {
            let value = b.emit_call(call, ty.as_deref(), span);
            if bang {
                return b.not_nil("call!", value, Some(receiver), span);
            }
            value
        })
    }

    /// Аргументы `call`, когда о блоке или лямбде известен тип. Без типа проверяем только имена.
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
                let message = format!("у `{name}.call` нет именованных аргументов");
                self.cx.error(arg.value.span, message);
            }
            let hint = ty.and_then(|ty| ty.params.get(i));
            values.push(self.value_as(&arg.value, hint.unwrap_or(&Hint::default())));
        }
        if let Some(ty) = ty
            && ty.params.len() != args.len()
        {
            let (need, given) = (ty.params.len(), args.len());
            let message = format!("у {what} параметров {need}, а аргументов здесь {given}");
            self.cx.error(span, message);
        }
        values
    }

    /// Вызов блока или лямбды. Если в типе результат `nil`, другого не будет.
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
            let message = format!("перед `{name}.call` нужен `try`: `try {name}.call(...)`");
            self.cx.error(span, message);
        }
        let what = format!("блока `{name}`");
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

    /// Блок для метода: сколько у него должно быть параметров, видно только при запуске.
    fn method_block(&mut self, name: &str, block: Option<&BlockArg>) -> Option<BlockSource> {
        self.block_arg(name, block?, None, None)
    }

    /// Блок после вызова `name` или значение после `&`. `None`, если передать его нельзя.
    /// `need` это сколько параметров нужно, если это известно. По нему проверяем `&block`.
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
                    let message =
                        format!("`&{own}` внутри лямбды нельзя: она может жить дольше блока");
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
                            "у блока `{own}` параметров {given}, а у блока для `{name}` \
                             должно быть {need}"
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
            // Число параметров проверяет `passed_block`, здесь нужен только результат.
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

    /// Лямбда написана там, где её тип известен: число параметров должно совпасть.
    fn check_lambda_params(&mut self, lambda: &Lambda, ty: &FunctionType, span: Span) {
        let (need, given) = (ty.params.len(), lambda.params.len());
        if need != given {
            let message = format!(
                "по типу у лямбды должно быть параметров {need}, а здесь {given}. \
                 Ненужный параметр пиши как `_`"
            );
            self.cx.error(span, message);
        }
    }

    /// Лямбда это отдельная функция IR. То, что она видит снаружи, лежит в ячейках.
    fn lambda(&mut self, lambda: &Lambda, ty: Option<&FunctionType>, span: Span) -> InstrKind {
        let index = self.cx.blocks.len();
        self.cx.blocks.push(None);
        let in_lambdas = self.cx.for_cells(&lambda.body, self.class);
        let mut code = Code::new(self.cx.first_block + index, in_lambdas);

        // Ячейки берём здесь, внутри лямбды они станут первыми переменными.
        let mut cells = Vec::new();
        let own = self.class.map(|id| self.cx.classes[id].clone());
        let is_own = |name: &str| own.as_ref().is_some_and(|class| class.has(name));
        let names = names(&lambda.body, &is_own);
        let names = names.into_iter().flat_map(|name| match self.def {
            Some(def) if name == SUPER => super_params(def),
            _ => vec![name],
        });
        for name in names.collect::<Vec<_>>() {
            let Some((level, kind)) = self.local(&name) else {
                continue;
            };
            let kind = match kind {
                LocalKind::Var { id, hint, .. } => {
                    let (id, hint) = (*id, hint.clone());
                    // Лямбда живёт дольше метода, а структура может исчезнуть или измениться.
                    cells.push(if name == SELF && self.in_struct() {
                        let object = self.object(span);
                        let copy = self.emit(InstrKind::Snapshot(object), span);
                        self.emit(InstrKind::NewCell(copy), span)
                    } else {
                        self.cell(level, id, span)
                    });
                    code.vars.push(Var {
                        name: Some(name.clone()),
                        ty: Ty::Dynamic,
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
        let params = &lambda.params;
        for param in params {
            let (start, end) = (param.span.start, param.span.start + param.name.len());
            self.check_name(&param.name, Span { start, end }, "параметр лямбды");
        }
        let typed = self.typed(params.iter());
        let wanted = typed.iter().enumerate();
        let wanted = wanted.filter_map(|(i, (_, hint, _))| Some((i, hint.wanted()?)));
        let wanted = wanted.collect();
        self.params(typed.into_iter());
        let value = self.tail(&lambda.body, &result, span);
        self.end(End::Return(value));
        let code = std::mem::replace(&mut self.f, around);
        self.outer = outer;
        self.place = place;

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

    /// `&:name` это блок `{ |x| x.name }`. Параметр называется `&:name`: такой переменной в
    /// программе быть не может.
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

    /// Тело блока языка это отдельная функция IR.
    fn code_block(&mut self, block: &CodeBlock, result: Hint) -> FuncId {
        // Место занимаем сразу: внутри могут быть другие блоки.
        let index = self.cx.blocks.len();
        self.cx.blocks.push(None);
        let names = self.f.in_lambdas.clone();
        let mut code = Code::new(self.cx.first_block + index, names);
        code.result = result.clone();
        self.outer.push(std::mem::replace(&mut self.f, code));

        self.check_slots(&block.params, "параметр блока");
        // У группы параметр скрытый: он называется, как она написана, таких имён не бывает.
        let names: Vec<String> = block.params.iter().map(slot_text).collect();
        let params = names.iter().map(String::as_str);
        self.params(params.map(|name| (name, Hint::default(), block.span)));
        for (param, slot) in block.params.iter().enumerate() {
            if is_group(slot) {
                self.declare_parts(slot, param);
            }
        }
        let value = self.tail(&block.body, &result, block.span);
        self.end(End::Return(value));

        let outer = self.outer.pop().expect("блок написан внутри функции");
        let code = std::mem::replace(&mut self.f, outer);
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
        let message = format!("в модуле `{}` нет функции `{name}`", module.name);
        self.cx.error(span, message);
        self.check_rest(name, args, block);
        self.emit(InstrKind::Nil, span)
    }

    /// `object` есть у метода: это его `self`. `written` это имя для ошибок, как в вызове
    /// вместе с `!`.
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
            return self.guarded(bang, |b| b.emit(call, span));
        }
        let mut rest = Some(given.rest);
        let mut ready: Vec<VarId> = object.into_iter().collect();
        for (param, value) in signature.params.iter().zip(given.params) {
            let value = match (value, param.default) {
                _ if param.rest => {
                    let items = rest.take().unwrap_or_default();
                    self.emit(InstrKind::Array(items), span)
                }
                (Some(value), _) => value,
                (None, Some(default)) => {
                    let call = InstrKind::Call {
                        func: default,
                        args: ready.clone(),
                        block: None,
                    };
                    // Это уже сам вызов: в `find!` такого аргумента не видно.
                    self.guarded(bang, |b| b.emit(call, span))
                }
                // Об этом уже сказали.
                (None, None) => self.emit(InstrKind::Nil, span),
            };
            ready.push(value);
        }
        let call = InstrKind::Call {
            func: signature.id,
            args: ready,
            block: self.passed_block(name, signature, block, span),
        };
        self.guarded(bang, |b| b.emit(call, span))
    }

    /// Проверяет аргументы и раздаёт их по параметрам. После `*items` место обычного аргумента
    /// неизвестно, поэтому `params` здесь заполнены не все, а остальное проверит сам вызов.
    fn arguments(&mut self, name: &str, signature: &Signature, args: &[Arg], span: Span) -> Given {
        let params = &signature.params;
        let rest = params.iter().position(|param| param.rest);
        let spread = args.iter().any(Arg::is_splat);
        let mut given = Given {
            params: vec![None; params.len()],
            rest: Vec::new(),
            written: Vec::new(),
        };
        let mut plain = 0;
        let mut after_splat = false;
        for arg in args {
            if arg.is_splat() {
                after_splat = true;
                given.written.push(self.value(&arg.value));
                continue;
            }
            let index = match &arg.name {
                None => {
                    plain += 1;
                    rest.map_or(plain - 1, |rest| rest.min(plain - 1))
                }
                Some(label) => params
                    .iter()
                    .position(|param| *param.name == *label.name)
                    .unwrap_or(params.len()),
            };
            let to_rest = rest == Some(index);
            // Сколько бы ни было элементов в `*items`, левее этого места аргумент не окажется.
            let known = !after_splat || arg.name.is_some() || to_rest;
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
                // Обычный аргумент занимает хотя бы этот параметр, с `*items` или без.
                (Some(slot @ None), _) => {
                    *slot = Some(value);
                    continue;
                }
                (Some(_), _) => format!("аргумент `{}` уже есть", params[index].name),
                (None, Some(label)) => {
                    if spread {
                        place = label.span();
                    }
                    format!("у `{name}` нет параметра `{}`", label.name)
                }
                (None, None) => {
                    format!("лишний аргумент: у `{name}` параметров {}", params.len())
                }
            };
            self.cx.error(place, problem);
        }

        for (i, (param, value)) in params.iter().zip(&given.params).enumerate() {
            let named = rest.is_some_and(|rest| i > rest);
            // Остальные может заполнить `*items`.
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
                "у блока для `{name}` должно быть параметров {need}, а здесь {given}. \
                 Ненужный параметр пиши как `_`"
            );
            self.cx.error(block.span, message);
        }
        if let (Some(ty), BlockArg::Method(method)) = (ty, block)
            && ty.params.len() != 1
        {
            let need = ty.params.len();
            let message = format!(
                "у блока для `{name}` должно быть параметров {need}, а у `&:{}` он один",
                method.name
            );
            self.cx.error(method.span, message);
        }
        // Лямбду из переменной проверим при запуске, а эта написана прямо здесь.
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

/// Аргументы вызова.
struct Given {
    /// По порядку параметров, у `*parts` здесь всегда пусто.
    params: Vec<Option<VarId>>,
    /// Элементы `*parts`.
    rest: Vec<VarId>,
    /// Все, как написаны в вызове.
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

/// Под этими именами параметры метода видит `super` без скобок. Настоящее имя может занять
/// переменная `for`, а `_` бывает несколько раз.
fn super_params(def: &Def) -> Vec<String> {
    let names = def.params.iter().enumerate();
    names.map(|(i, _)| format!("{SUPER}.{i}")).collect()
}

fn no_field_args(name: &str) -> String {
    format!("`{name}` это поле, аргументов и блока у него нет")
}

/// Как место написано в коде. Сложные части не повторяем.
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

/// Операция из `+=` и других составных присваиваний.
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
        _ => unreachable!("других присваиваний нет"),
    }
}

/// Что сделает `!` у значения с таким типом.
fn bang(ty: Option<&Type>) -> Bang {
    match ty.map(|ty| &ty.kind) {
        Some(TypeKind::Optional(_)) => Bang::Optional,
        _ => Bang::Useless,
    }
}

/// Объявление это или команда. Константа тоже объявление.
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

/// Место последней команды.
fn end_of(body: &[Expr]) -> Span {
    body.last()
        .map_or(Span { start: 0, end: 0 }, |last| last.span)
}
