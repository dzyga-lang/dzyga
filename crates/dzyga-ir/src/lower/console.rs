//! Консоль: каждый ввод дописывает программу. Номера прежних функций, классов, `enum` и констант
//! не меняются, поэтому прежние значения работают дальше.

use std::rc::Rc;

use dzyga_syntax::ast::{ClassKind, Expr, ExprKind};
use dzyga_syntax::{Error, Sources, Span, Tree};

use super::classes::no_text;
use super::{
    Builder, Context, Hint, Item, LocalKind, Owner, Place, bodies, is_declaration, lower_in,
    lower_items,
};
use crate::{ConstId, End, FuncId, InstrKind, Program};

pub struct Console {
    cx: Context,
    program: Program,
    /// Переменные консоли в том порядке, в каком ввод получает их ячейки.
    vars: Vec<(String, Hint)>,
    /// Был ли ввод со своей функцией `assert_raises`: после него это обычное имя.
    own_check: bool,
}

pub struct Opened {
    /// Консоль или все ошибки проекта.
    pub console: Result<Console, Vec<Error>>,
    pub warnings: Vec<Error>,
}

pub struct Added {
    /// Функция ввода. Первыми параметрами она получает ячейки переменных консоли, прежних и новых.
    /// Возвращает текст последнего значения, а после объявления `nil`.
    pub func: Result<FuncId, Vec<Error>>,
    pub warnings: Vec<Error>,
}

impl Console {
    /// Консоль, в которой видны имена проекта. Команды его файлов проверены, но не выполняются.
    /// `Program::MAIN` вычисляет константы.
    pub fn open(trees: &[Tree], sources: &Sources) -> Opened {
        let mut cx = Context {
            in_console: true,
            ..Context::default()
        };
        let project = Some((sources, None));
        let program = lower_in(&mut cx, &bodies(trees), None, project, true);
        let warnings = std::mem::take(&mut cx.warnings);
        let console = program.map(|program| {
            // У групп тестов тоже есть номера классов.
            let groups = cx.classes.len();
            let no_text = || Rc::new(no_text(ClassKind::Class));
            cx.old_classes.resize_with(groups, no_text);
            Self {
                cx,
                program,
                vars: Vec::new(),
                own_check: false,
            }
        });
        Opened { console, warnings }
    }

    pub fn program(&self) -> &Program {
        &self.program
    }

    /// Имена переменных: с ними разбирают следующий ввод.
    pub fn vars(&self) -> Vec<String> {
        self.vars.iter().map(|(name, _)| name.clone()).collect()
    }

    /// Дописывает ввод. Если в нём есть ошибки, всё остаётся как было.
    pub fn add(&mut self, tree: &Tree) -> Added {
        let mut cx = self.cx.for_input(tree.start);
        let first = self.program.functions.len();
        let mut items = Vec::new();
        let mut next_id = first + 1;
        cx.collect_main(&tree.body, &mut items, &mut next_id);
        cx.finish_collect(&items, next_id);
        let span = Span {
            start: tree.start,
            end: tree.start,
        };
        let own_check = self.own_check || cx.has_own_check(span);
        if own_check {
            let file = cx.file(span);
            cx.own_checks.insert(file);
        }
        cx.check_no_tests(&tree.body);
        items.retain(|item| !matches!(item, Item::Test(..) | Item::Group(_)));

        let known = self.vars.len();
        let new = tree.locals[known..].iter();
        let new = new.map(|name| (name.clone(), Hint::default()));
        let mut vars: Vec<_> = self.vars.iter().cloned().chain(new).collect();
        let input = Builder::input(&mut cx, &tree.body, first, &mut vars, known);
        let functions = &mut self.program.functions;
        functions.push(input);
        lower_items(&mut cx, items, functions, &mut Vec::new());
        let checked = cx.check();
        let warnings = std::mem::take(&mut cx.warnings);
        cx.type_errors.clear();
        if let Err(errors) = checked {
            functions.truncate(first);
            let func = Err(errors);
            return Added { func, warnings };
        }

        let program = &mut self.program;
        let classes = cx.classes[program.classes.len()..].iter();
        program
            .classes
            .extend(classes.map(|class| class.describe()));
        let enums = cx.enums[program.enums.len()..].iter();
        program.enums.extend(enums.map(|info| info.about.clone()));
        let constants = &cx.constants[program.constants.len()..];
        program.constants.extend_from_slice(constants);
        self.cx = cx;
        self.vars = vars;
        self.own_check = own_check;
        Added {
            func: Ok(first),
            warnings,
        }
    }

    /// После выполнения ввода оставляет то, до чего оно дошло. `vars` говорит о каждой
    /// переменной по порядку, есть ли у неё значение, `has_value` то же о константе.
    pub fn keep(&mut self, vars: &[bool], has_value: impl Fn(ConstId) -> bool) {
        let mut kept = vars.iter();
        self.vars.retain(|_| kept.next() == Some(&true));
        // Место нужно совету дождаться, пока выполнение дойдёт до константы, а здесь не дойдёт.
        for (id, constant) in self.program.constants.iter_mut().enumerate() {
            if constant.span.is_some() && !has_value(id) {
                constant.span = None;
            }
        }
    }
}

impl Context {
    /// Имена те же, а всё остальное для ввода, который начинается с `start`.
    fn for_input(&self, start: usize) -> Self {
        let mut files = self.files.clone();
        files.push(start);
        Self {
            scopes: self.scopes.clone(),
            classes: self.classes.clone(),
            enums: self.enums.clone(),
            constants: self.constants.clone(),
            in_console: true,
            in_main: true,
            input: start,
            old_classes: self.old_classes.clone(),
            files,
            ..Self::default()
        }
    }

    fn check_no_tests(&mut self, body: &[Expr]) {
        for statement in body {
            if matches!(statement.kind, ExprKind::Test(_) | ExprKind::Group(_)) {
                let message = "тесты консоль не выполняет. Напиши их в файл и запусти: \
                               `dzyga test файл.dzg`";
                self.error(statement.span, message);
            }
        }
    }
}

impl Builder<'_> {
    /// Функция ввода. Из `vars` первые `known` уже были, остальным ввод даёт значения и здесь же
    /// получает то, что известно из их типов.
    fn input(
        cx: &mut Context,
        body: &[Expr],
        id: FuncId,
        vars: &mut [(String, Hint)],
        known: usize,
    ) -> crate::Function {
        let mut input = Builder::new(cx, Place::File, Owner::FILE, id, body);
        for (i, (name, hint)) in vars.iter().enumerate() {
            let cell = input.var(Some(name.clone()));
            if i < known {
                input.f.see_cell(name, cell, hint.clone());
            } else {
                input.f.given.insert(name.clone(), cell);
            }
        }
        let (last, before) = body.split_last().expect("пустой ввод не выполняют");
        for statement in before {
            input.statement(statement);
        }
        let is_constant = matches!(last.kind, ExprKind::Assign { .. });
        let result = if is_declaration(last) && !is_constant {
            input.statement(last);
            input.emit(InstrKind::Nil, last.span)
        } else {
            let value = input.value(last);
            input.emit(InstrKind::Shown(value), last.span)
        };
        input.end(End::Return(result));
        for (name, hint) in vars.iter_mut() {
            if let Some((_, LocalKind::Var { hint: known, .. })) = input.local(name) {
                *hint = known.clone();
            }
        }
        let mut function = input.finish("<console>".into(), 0);
        function.cells = vars.len();
        function
    }
}
