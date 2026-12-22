//! Перевод дерева в IR. Здесь же проверяем имена и аргументы.

use std::collections::HashMap;
use std::rc::Rc;

use dzyga_syntax::ast::{
    Arg, Body, CodeBlock, Def, Expr, ExprKind, Param, StrPiece, Type, TypeKind,
};
use dzyga_syntax::{Error, Op, Span};

use crate::builtins::builtins;
use crate::{
    BinaryOp, Block, BlockId, ConstId, End, FuncId, Function, Instr, InstrKind, OuterVar, Program,
    Ty, UnaryOp, Var, VarId,
};

const BUILTINS: &[&str] = &["puts", "panic", "loop"];
/// Встроенные функции следующих этапов.
const LATER_FUNCTIONS: &[&str] = &["gets", "exit", "dbg"];

fn is_builtin(name: &str) -> bool {
    BUILTINS.contains(&name) || LATER_FUNCTIONS.contains(&name)
}

pub struct Lowered {
    /// Программа или все найденные ошибки по порядку в файле.
    pub program: Result<Program, Vec<Error>>,
    /// Предупреждения запуску не мешают.
    pub warnings: Vec<Error>,
}

/// Переводит дерево, которое дал `dzyga_syntax::parse`.
pub fn lower(body: &[Expr]) -> Lowered {
    let mut cx = Context::default();
    let defs = cx.collect(body);

    let mut main = Builder::new(&mut cx, None, Program::MAIN);
    for statement in body {
        main.statement(statement);
    }
    let nil = main.emit(InstrKind::Nil, end_of(body));
    main.end(End::Return(nil));
    let mut functions = vec![main.finish("<main>".into(), 0)];
    functions.extend(builtins());
    for def in defs {
        lower_def(&mut cx, def, &mut functions);
    }
    let blocks = std::mem::take(&mut cx.blocks);
    functions.extend(blocks.into_iter().map(|b| b.expect("тело блока готово")));

    cx.errors.sort_by_key(|error| error.span.start);
    cx.warnings.sort_by_key(|warning| warning.span.start);
    let program = if cx.errors.is_empty() {
        Ok(Program {
            functions,
            constants: cx.constants,
        })
    } else {
        Err(cx.errors)
    };
    Lowered {
        program,
        warnings: cx.warnings,
    }
}

fn lower_def(cx: &mut Context, def: &Def, functions: &mut Vec<Function>) {
    let params: Vec<_> = def.params.iter().filter(|p| !p.block).collect();
    let mut function = Builder::with_params(cx, def, functions.len(), &params);
    if let Some(block) = def.params.iter().find(|p| p.block) {
        let kind = LocalKind::Block(block_type(block.ty.as_ref()));
        let name = block.name.clone();
        function.f.locals.push(Local { name, kind });
    }
    let end = end_of(&def.body);
    let result = if def.result.is_some() {
        function.tail(&def.body, float_depth(def.result.as_ref()), end)
    } else {
        for statement in &def.body {
            function.statement(statement);
        }
        function.emit(InstrKind::Nil, end)
    };
    function.end(End::Return(result));
    functions.push(function.finish(def.name.clone(), params.len()));

    // Значение по умолчанию это отдельная функция от предыдущих параметров.
    for (i, param) in params.iter().enumerate() {
        let Some(default) = &param.default else {
            continue;
        };
        let mut function = Builder::with_params(cx, def, functions.len(), &params[..i]);
        let value = function.value_as(default, float_depth(param.ty.as_ref()));
        function.end(End::Return(value));
        functions.push(function.finish(format!("{}.{}", def.name, param.name), i));
    }
}

/// То, что известно обо всём файле.
#[derive(Default)]
struct Context {
    functions: HashMap<String, Rc<Signature>>,
    constants: Vec<String>,
    errors: Vec<Error>,
    warnings: Vec<Error>,
    /// Тела блоков языка. `None`, пока тело ещё переводим.
    blocks: Vec<Option<Function>>,
    /// Номер первого из них: они идут после всех функций.
    first_block: FuncId,
    /// Сколько `block.call` уже встретили. По нему видно, нужен ли `try`.
    block_calls: usize,
}

struct Signature {
    id: FuncId,
    params: Vec<ParamInfo>,
    /// Есть у функции с `&block`.
    block: Option<Option<Rc<BlockType>>>,
}

/// Тип, написанный у `&block`.
struct BlockType {
    params: Vec<Float>,
    result: Float,
    /// Результат `nil`, что бы ни стояло в конце блока.
    nil: bool,
}

/// Где целое число из кода становится `Float`: `Some(0)` само число, `Some(1)` числа
/// прямо в `[ ]`, `Some(2)` в массивах внутри него и так далее.
type Float = Option<usize>;

struct ParamInfo {
    name: String,
    float: Float,
    default: Option<FuncId>,
}

impl Context {
    /// Собирает функции и константы: ими можно пользоваться и выше их описания.
    fn collect<'a>(&mut self, body: &'a [Expr]) -> Vec<&'a Def> {
        let mut defs = Vec::new();
        let mut next_id = Program::FIRST_OWN;
        for statement in body {
            match &statement.kind {
                ExprKind::Def(def) => {
                    defs.push(&**def);
                    let signature = self.signature(def, &mut next_id);
                    if is_builtin(&def.name) {
                        let message =
                            format!("`{}` это встроенная функция, назови свою иначе", def.name);
                        self.error(statement.span, message);
                    }
                    if self.functions.contains_key(&def.name) {
                        let message = format!("функция `{}` уже есть", def.name);
                        self.error(statement.span, message);
                    } else {
                        self.functions.insert(def.name.clone(), Rc::new(signature));
                    }
                }
                ExprKind::Assign { target, .. } => {
                    let ExprKind::Const(name) = &target.kind else {
                        continue;
                    };
                    if self.constant(name).is_some() {
                        let message = format!("константа `{name}` уже есть, менять её нельзя");
                        self.error(statement.span, message);
                    } else {
                        self.constants.push(name.clone());
                    }
                }
                _ => {}
            }
        }
        self.first_block = next_id;
        defs
    }

    /// Номера раздаём в том же порядке, в каком `lower_def` добавляет функции.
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
                block = Some(block_type(param.ty.as_ref()));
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
                float: float_depth(param.ty.as_ref()),
                default: param.default.as_ref().map(|_| take_id()),
            });
        }
        Signature { id, params, block }
    }

    fn constant(&self, name: &str) -> Option<ConstId> {
        self.constants.iter().position(|known| known == name)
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
        float: Float,
    },
    /// Параметр `&block`.
    Block(Option<Rc<BlockType>>),
}

struct Loop {
    after: BlockId,
    next: BlockId,
}

/// Собирает одну функцию и блоки языка внутри неё.
struct Builder<'a> {
    cx: &'a mut Context,
    /// `None` у команд самого файла.
    def: Option<&'a Def>,
    /// То, что собираем сейчас: сама функция или тело блока языка.
    f: Code,
    /// Код, внутри которого написан `f`, снаружи внутрь.
    outer: Vec<Code>,
}

/// Одна функция IR.
struct Code {
    id: FuncId,
    vars: Vec<Var>,
    blocks: Vec<(Vec<Instr>, Option<End>)>,
    current: BlockId,
    locals: Vec<Local>,
    loops: Vec<Loop>,
    /// Сколько тел `if`, `while` и `for` открыто.
    nested: usize,
    /// Сколько `try` стоит слева от этого места. `try` снаружи блока языка сюда не входит.
    tries: usize,
    /// Становится ли число в конце блока языка дробным.
    result: Float,
}

impl Code {
    fn new(id: FuncId) -> Self {
        Self {
            id,
            vars: Vec::new(),
            blocks: vec![(Vec::new(), None)],
            current: 0,
            locals: Vec::new(),
            loops: Vec::new(),
            nested: 0,
            tries: 0,
            result: None,
        }
    }

    fn finish(self, name: String, params: usize, outer: Option<FuncId>) -> Function {
        let blocks = self.blocks.into_iter().map(|(instrs, end)| Block {
            instrs,
            end: end.expect("у каждого блока есть переход"),
        });
        Function {
            name,
            params,
            outer,
            vars: self.vars,
            blocks: blocks.collect(),
        }
    }
}

impl<'a> Builder<'a> {
    fn new(cx: &'a mut Context, def: Option<&'a Def>, id: FuncId) -> Self {
        Self {
            cx,
            def,
            f: Code::new(id),
            outer: Vec::new(),
        }
    }

    fn with_params(cx: &'a mut Context, def: &'a Def, id: FuncId, params: &[&Param]) -> Self {
        let mut builder = Self::new(cx, Some(def), id);
        for param in params {
            builder.declare(&param.name, float_depth(param.ty.as_ref()));
        }
        builder
    }

    fn finish(self, name: String, params: usize) -> Function {
        self.f.finish(name, params, None)
    }

    // Блоки и инструкции

    fn block(&mut self) -> BlockId {
        self.f.blocks.push((Vec::new(), None));
        self.f.blocks.len() - 1
    }

    /// Заканчивает текущий блок. После `return`, `break` и `next` он уже закончен.
    fn end(&mut self, end: End) {
        self.f.blocks[self.f.current].1.get_or_insert(end);
    }

    fn branch(&mut self, condition: VarId, yes: BlockId, no: BlockId) {
        self.end(End::Branch { condition, yes, no });
    }

    fn var(&mut self, name: Option<String>) -> VarId {
        let ty = Ty::Dynamic;
        self.f.vars.push(Var { name, ty });
        self.f.vars.len() - 1
    }

    fn emit(&mut self, kind: InstrKind, span: Span) -> VarId {
        let target = self.var(None);
        self.emit_to(target, kind, span);
        target
    }

    /// Код после `return`, `break` и `next` проверяем, но в IR он не попадает.
    fn emit_to(&mut self, target: VarId, kind: InstrKind, span: Span) {
        let (instrs, end) = &mut self.f.blocks[self.f.current];
        if end.is_none() {
            instrs.push(Instr { target, kind, span });
        }
    }

    // Переменные

    fn declare(&mut self, name: &str, float: Float) -> VarId {
        let id = self.var(Some(name.to_string()));
        let name = name.to_string();
        let kind = LocalKind::Var { id, float };
        self.f.locals.push(Local { name, kind });
        id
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

    fn write(&mut self, level: usize, var: VarId, value: VarId, span: Span) {
        if level == 0 {
            self.emit_to(var, InstrKind::Copy(value), span);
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
            } => self.if_else(branches, otherwise.as_ref(), None, None, expr.span),
            ExprKind::While { condition, body } => self.while_loop(condition, body),
            ExprKind::For { name, items, body } => self.for_loop(name, items, body, expr.span),
            ExprKind::Return(value) => self.return_value(value.as_deref(), expr.span),
            // Без цикла вокруг они относятся к блоку языка, остальное не пропускает парсер.
            ExprKind::Break(value) => {
                let end = match self.f.loops.last() {
                    Some(around) => End::Jump(around.after),
                    None => End::Break(self.optional(value.as_deref(), None, expr.span)),
                };
                self.end(end);
            }
            ExprKind::Next(value) => {
                let end = match self.f.loops.last() {
                    Some(around) => End::Jump(around.next),
                    None => {
                        let float = self.f.result;
                        End::Return(self.optional(value.as_deref(), float, expr.span))
                    }
                };
                self.end(end);
            }
            // Функции уже собраны.
            ExprKind::Def(_) => {}
            _ => {
                self.value(expr);
            }
        }
    }

    /// Значение, а если его не написали, то `nil`.
    fn optional(&mut self, value: Option<&Expr>, float: Float, span: Span) -> VarId {
        match value {
            Some(value) => self.value_as(value, float),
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
    fn tail(&mut self, body: &[Expr], float: Float, end: Span) -> VarId {
        let Some((last, before)) = body.split_last() else {
            return self.emit(InstrKind::Nil, end);
        };
        for statement in before {
            self.statement(statement);
        }
        self.value_as(last, float)
    }

    /// `result` это переменная для значения `if`, если оно нужно.
    fn if_else(
        &mut self,
        branches: &[(Expr, Body)],
        otherwise: Option<&Body>,
        result: Option<VarId>,
        float: Float,
        span: Span,
    ) {
        let after = self.block();
        for (condition, body) in branches {
            let condition = self.value(condition);
            let yes = self.block();
            let no = self.block();
            self.branch(condition, yes, no);
            self.f.current = yes;
            self.branch_body(body, result, float, span);
            self.end(End::Jump(after));
            self.f.current = no;
        }
        self.branch_body(otherwise.unwrap_or(&Vec::new()), result, float, span);
        self.end(End::Jump(after));
        self.f.current = after;
    }

    fn branch_body(&mut self, body: &Body, result: Option<VarId>, float: Float, span: Span) {
        let Some(result) = result else {
            return self.body(body);
        };
        let value = self.scoped(|b| b.tail(body, float, span));
        self.emit_to(result, InstrKind::Copy(value), span);
    }

    fn while_loop(&mut self, condition: &Expr, body: &Body) {
        let check = self.block();
        let pass = self.block();
        let after = self.block();
        self.end(End::Jump(check));
        self.f.current = check;
        let condition = self.value(condition);
        self.branch(condition, pass, after);
        self.f.current = pass;
        self.f.loops.push(Loop { after, next: check });
        self.body(body);
        self.f.loops.pop();
        self.end(End::Jump(check));
        self.f.current = after;
    }

    fn for_loop(&mut self, name: &str, items: &Expr, body: &Body, span: Span) {
        // Для массива `first` это номер элемента, а `last` размер.
        let (array, first, last, exclusive) = match &items.kind {
            ExprKind::Range {
                start,
                end,
                exclusive,
            } => {
                let first = self.bound(start);
                let last = end.as_ref().map(|end| self.bound(end));
                (None, first, last, *exclusive)
            }
            _ => {
                let array = self.value(items);
                let size = self.emit(InstrKind::Walk(array), items.span);
                let first = self.emit(InstrKind::Int(0), items.span);
                (Some(array), first, Some(size), true)
            }
        };
        if name != "_" && self.local(name).is_some() {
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
        let counter = self.emit(InstrKind::Copy(first), items.span);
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
            let more = self.emit(InstrKind::Binary(op, counter, last), items.span);
            self.branch(more, pass, after);
        } else {
            self.end(End::Jump(pass));
        }

        self.f.current = pass;
        self.f.loops.push(Loop { after, next: step });
        self.scoped(|b| {
            let var = b.declare(name, None);
            let item = match array {
                Some(target) => InstrKind::Index {
                    target,
                    args: vec![counter],
                },
                None => InstrKind::Copy(counter),
            };
            b.emit_to(var, item, items.span);
            b.body(body);
        });
        self.f.loops.pop();
        self.end(End::Jump(step));

        self.f.current = step;
        if let (Some(last), false) = (last, exclusive) {
            // Конец может быть самым большим `Int`, поэтому сначала сравниваем.
            let done = self.emit(InstrKind::Binary(BinaryOp::Eq, counter, last), items.span);
            let more = self.block();
            self.branch(done, after, more);
            self.f.current = more;
        }
        let one = self.emit(InstrKind::Int(1), items.span);
        let next = InstrKind::Binary(BinaryOp::Add, counter, one);
        self.emit_to(counter, next, items.span);
        self.end(End::Jump(check));
        self.f.current = after;
        if array.is_some() {
            self.emit(InstrKind::EndWalk, items.span);
        }
    }

    fn bound(&mut self, expr: &Expr) -> VarId {
        let value = self.value(expr);
        self.emit(InstrKind::Bound(value), expr.span)
    }

    fn return_value(&mut self, value: Option<&Expr>, span: Span) {
        let ty = self.def.and_then(|def| def.result.as_ref());
        let problem = match (self.def, ty, value) {
            (None, ..) => Some("`return` вне функции"),
            (_, None, Some(_)) => {
                Some("`return` со значением, а тип результата не написан: `def имя(...) : Тип`")
            }
            (_, Some(_), None) => {
                Some("у функции есть тип результата, напиши значение: `return значение`")
            }
            _ => None,
        };
        if let Some(message) = problem {
            self.cx.error(span, message);
        }
        let value = value.map(|value| self.value_as(value, float_depth(ty)));
        let result = match value {
            Some(value) if ty.is_some() => value,
            _ => self.emit(InstrKind::Nil, span),
        };
        self.end(if self.outer.is_empty() {
            End::Return(result)
        } else {
            End::ReturnOuter(result)
        });
    }

    fn assign(
        &mut self,
        target: &Expr,
        ty: Option<&Type>,
        op: Op,
        value: &Expr,
        span: Span,
    ) -> VarId {
        if op == Op::CoalesceAssign {
            self.cx.unsupported(span, "`??=`");
            return self.value(value);
        }
        let name = match &target.kind {
            ExprKind::Local(name) | ExprKind::Name(name) => name,
            ExprKind::Const(name) => {
                let value = self.value_as(value, float_depth(ty));
                if self.def.is_some() || self.f.nested > 0 || !self.outer.is_empty() {
                    let message =
                        "константу создаём прямо в файле, а не внутри `def`, `if`, цикла или блока";
                    self.cx.error(target.span, message);
                    return value;
                }
                let id = self.cx.constant(name).expect("константы уже собраны");
                return self.emit(InstrKind::SetConst(id, value), span);
            }
            ExprKind::Index {
                target: array,
                args,
            } => return self.assign_index(array, args, target.span, op, value, span),
            _ => {
                self.cx.unsupported(target.span, "поля");
                return self.value(value);
            }
        };

        let known = match target.kind {
            ExprKind::Local(_) => match self.local(name) {
                Some((level, LocalKind::Var { id, float })) => {
                    if ty.is_some() {
                        *float = float_depth(ty);
                    }
                    Some((level, *id, *float))
                }
                Some((_, LocalKind::Block(_))) => {
                    let message = format!("блок `{name}` заменить нельзя");
                    self.cx.error(target.span, message);
                    return self.value(value);
                }
                None => None,
            },
            _ => None,
        };
        if op == Op::Assign {
            let float = known.map_or(float_depth(ty), |(.., float)| float);
            let value = self.value_as(value, float);
            // Новое имя видно только после присваивания.
            let (level, var, _) = known.unwrap_or_else(|| (0, self.declare(name, float), float));
            self.write(level, var, value, span);
            return value;
        }

        let Some((level, var, _)) = known else {
            let message = format!("переменной `{name}` ещё нет, сначала напиши `{name} = ...`");
            self.cx.error(target.span, message);
            return self.value(value);
        };
        let old = read(level, var);
        let old = self.emit(old, target.span);
        let value = self.value(value);
        let new = self.emit(InstrKind::Binary(compound(op), old, value), span);
        self.write(level, var, new, span);
        new
    }

    /// `items[i] = x` и `items[i] += x`: массив и индекс вычисляем один раз.
    fn assign_index(
        &mut self,
        array: &Expr,
        args: &[Expr],
        place: Span,
        op: Op,
        value: &Expr,
        span: Span,
    ) -> VarId {
        let target = self.value(array);
        let args: Vec<VarId> = args.iter().map(|arg| self.value(arg)).collect();
        let value = if op == Op::Assign {
            self.value(value)
        } else {
            let read = InstrKind::Index {
                target,
                args: args.clone(),
            };
            let old = self.emit(read, place);
            let value = self.value(value);
            self.emit(InstrKind::Binary(compound(op), old, value), span)
        };
        let write = InstrKind::SetIndex {
            target,
            args,
            value,
        };
        self.emit(write, place)
    }

    // Выражения

    fn value(&mut self, expr: &Expr) -> VarId {
        self.value_as(expr, None)
    }

    /// Значение для места, где ждут `Float`, если `float`: целое число из кода станет дробным.
    fn value_as(&mut self, expr: &Expr, float: Float) -> VarId {
        let span = expr.span;
        let kind = match &expr.kind {
            ExprKind::Nil => InstrKind::Nil,
            ExprKind::Bool(value) => InstrKind::Bool(*value),
            ExprKind::Int(value) => self.int(*value, false, float, span),
            ExprKind::Float(value) => InstrKind::Float(*value),
            ExprKind::Symbol(name) => InstrKind::Symbol(name.as_str().into()),
            ExprKind::Str(pieces) => self.string(pieces, span),
            // Копия нужна, чтобы присваивание дальше в той же строке не изменило значение.
            ExprKind::Local(name) => match self.local(name) {
                Some((level, LocalKind::Var { id, .. })) => {
                    let id = *id;
                    read(level, id)
                }
                Some((_, LocalKind::Block(_))) => {
                    let message = format!(
                        "блок нельзя сохранить или передать, его можно только вызвать: \
                         `try {name}.call(...)`"
                    );
                    self.cx.error(span, message);
                    InstrKind::Nil
                }
                None => self.unknown_name(name, span),
            },
            ExprKind::Name(name) => return self.bare_name(name, span),
            ExprKind::Const(name) => match self.cx.constant(name) {
                Some(id) => InstrKind::Const(id),
                None => {
                    self.cx.error(span, format!("константы `{name}` нет"));
                    InstrKind::Nil
                }
            },
            ExprKind::Unary { op, value } => match (op, &value.kind) {
                (Op::Minus, ExprKind::Int(value)) => self.int(*value, true, float, span),
                (Op::Minus, ExprKind::Float(value)) => InstrKind::Float(-value),
                (Op::Minus, _) => InstrKind::Unary(UnaryOp::Neg, self.value(value)),
                _ => InstrKind::Unary(UnaryOp::Not, self.value(value)),
            },
            ExprKind::Binary { op, left, right } => return self.binary(*op, left, right, span),
            ExprKind::Call {
                receiver: None,
                name,
                args,
                block,
                ..
            } => return self.call(name, args, block.as_deref(), span),
            ExprKind::Call { safe: true, .. } => self.unsupported(span, "`?.`"),
            ExprKind::Call {
                receiver: Some(receiver),
                name,
                args,
                block,
                ..
            } => {
                if name == "call"
                    && let ExprKind::Local(owner) = &receiver.kind
                    && let Some((level, LocalKind::Block(ty))) = self.local(owner)
                {
                    let ty = ty.clone();
                    return self.call_block(owner, level, ty, args, block.as_deref(), span);
                }
                InstrKind::Method {
                    receiver: self.value(receiver),
                    args: args.iter().map(|arg| self.value(&arg.value)).collect(),
                    name: name.as_str().into(),
                    block: block.as_ref().map(|block| self.code_block(block, None)),
                }
            }
            ExprKind::If {
                branches,
                otherwise,
            } => {
                let result = self.var(None);
                self.if_else(branches, otherwise.as_ref(), Some(result), float, span);
                return result;
            }
            ExprKind::Assign {
                target,
                ty,
                op,
                value,
            } => return self.assign(target, ty.as_ref(), *op, value, span),
            ExprKind::While { .. }
            | ExprKind::For { .. }
            | ExprKind::Return(_)
            | ExprKind::Break(_)
            | ExprKind::Next(_)
            | ExprKind::Def(_) => {
                self.statement(expr);
                InstrKind::Nil
            }
            ExprKind::SelfRef => self.unsupported(span, "`self`"),
            ExprKind::Array(items) => {
                let float = float.and_then(|depth| depth.checked_sub(1));
                let items = items.iter().map(|item| self.value_as(item, float));
                InstrKind::Array(items.collect())
            }
            ExprKind::Path { .. } => self.unsupported(span, "`::`"),
            ExprKind::Index { target, args } => InstrKind::Index {
                target: self.value(target),
                args: args.iter().map(|arg| self.value(arg)).collect(),
            },
            ExprKind::Range { .. } => self.unsupported(span, "диапазоны вне `for`"),
            ExprKind::Try(value) => {
                let calls = self.cx.block_calls;
                self.f.tries += 1;
                let value = self.value_as(value, float);
                self.f.tries -= 1;
                if self.cx.block_calls == calls {
                    self.cx.unsupported(span, "`try`");
                }
                return value;
            }
            ExprKind::Rescue { .. } => self.unsupported(span, "`rescue`"),
        };
        self.emit(kind, span)
    }

    fn unsupported(&mut self, span: Span, what: &str) -> InstrKind {
        self.cx.unsupported(span, what);
        InstrKind::Nil
    }

    fn int(&mut self, value: u64, negative: bool, float: Float, span: Span) -> InstrKind {
        let wide = i128::from(value);
        let Ok(value) = i64::try_from(if negative { -wide } else { wide }) else {
            self.cx.error(span, "число не помещается в `Int`");
            return InstrKind::Nil;
        };
        if float == Some(0) {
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
        InstrKind::Concat(parts.collect())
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
            Op::Shl => BinaryOp::Push,
            _ => {
                let kind = self.unsupported(span, &format!("`{}`", op.text()));
                return self.emit(kind, span);
            }
        };
        let left = self.value(left);
        let right = self.value(right);
        self.emit(InstrKind::Binary(op, left, right), span)
    }

    /// `&&` и `||`: правую часть вычисляем, только если она нужна.
    fn logic(&mut self, op: Op, left: &Expr, right: &Expr, span: Span) -> VarId {
        let result = self.var(None);
        let left_value = self.value(left);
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
        let right = self.value(right);
        self.emit_to(result, InstrKind::Unary(UnaryOp::Truth, right), span);
        self.end(End::Jump(after));
        self.f.current = after;
        result
    }

    // Вызовы

    /// Имя без скобок, которое не переменная: функция без аргументов или опечатка.
    fn bare_name(&mut self, name: &str, span: Span) -> VarId {
        let known = self.cx.functions.contains_key(name) || BUILTINS.contains(&name);
        if known || LATER_FUNCTIONS.contains(&name) {
            return self.call(name, &[], None, span);
        }
        let kind = self.unknown_name(name, span);
        self.emit(kind, span)
    }

    fn unknown_name(&mut self, name: &str, span: Span) -> InstrKind {
        let message = format!("`{name}` не знаю: нет ни переменной, ни функции с таким именем");
        self.cx.error(span, message);
        InstrKind::Nil
    }

    fn call(&mut self, name: &str, args: &[Arg], block: Option<&CodeBlock>, span: Span) -> VarId {
        if let Some(signature) = self.cx.functions.get(name).cloned() {
            return self.call_function(name, &signature, args, block, span);
        }
        let values: Vec<VarId> = args.iter().map(|arg| self.value(&arg.value)).collect();
        if BUILTINS.contains(&name) {
            for arg in args {
                if let Some(label) = &arg.name {
                    let message = format!("у `{name}` нет параметра `{label}`");
                    self.cx.error(arg.value.span, message);
                }
            }
        } else if LATER_FUNCTIONS.contains(&name) {
            self.cx.unsupported(span, &format!("`{name}`"));
        } else {
            self.cx.error(span, format!("функции `{name}` нет"));
        }
        let code = block.map(|block| self.code_block(block, None));
        if name == "loop" {
            return self.loop_forever(args, block, code, span);
        }
        if let Some(block) = block
            && BUILTINS.contains(&name)
        {
            self.no_block(name, block);
        }
        let kind = match values[..] {
            [text] if name == "panic" => InstrKind::Panic(text),
            _ => InstrKind::Puts(values),
        };
        if name == "panic" && args.len() != 1 {
            let message = "у `panic` должен быть один аргумент: `panic \"текст\"`";
            self.cx.error(span, message);
        }
        self.emit(kind, span)
    }

    fn loop_forever(
        &mut self,
        args: &[Arg],
        block: Option<&CodeBlock>,
        code: Option<FuncId>,
        span: Span,
    ) -> VarId {
        // Об именованном аргументе уже сказали.
        if let Some(arg) = args.iter().find(|arg| arg.name.is_none()) {
            self.cx.error(arg.value.span, "у `loop` нет аргументов");
        }
        match block {
            None => self.needs_block("loop", span),
            Some(block) if !block.params.is_empty() => {
                self.cx.error(block.span, "у блока `loop` нет параметров");
            }
            Some(_) => {}
        }
        let call = InstrKind::Call {
            func: Program::LOOP,
            args: Vec::new(),
            block: code,
        };
        self.emit(call, span)
    }

    fn needs_block(&mut self, name: &str, span: Span) {
        let message = format!("`{name}` нужен блок: `{{ ... }}` или `do ... end` после вызова");
        self.cx.error(span, message);
    }

    fn no_block(&mut self, name: &str, block: &CodeBlock) {
        let message = format!("`{name}` блок не принимает");
        self.cx.error(block.span, message);
    }

    /// `block.call(...)`
    fn call_block(
        &mut self,
        name: &str,
        level: usize,
        ty: Option<Rc<BlockType>>,
        args: &[Arg],
        block: Option<&CodeBlock>,
        span: Span,
    ) -> VarId {
        self.cx.block_calls += 1;
        if self.f.tries == 0 {
            let message = format!("перед `{name}.call` нужен `try`: `try {name}.call(...)`");
            self.cx.error(span, message);
        }
        let mut values = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            if arg.name.is_some() {
                let message = format!("у `{name}.call` нет именованных аргументов");
                self.cx.error(arg.value.span, message);
            }
            let float = ty.as_ref().and_then(|ty| *ty.params.get(i)?);
            values.push(self.value_as(&arg.value, float));
        }
        if let Some(ty) = &ty
            && ty.params.len() != args.len()
        {
            let (need, given) = (ty.params.len(), args.len());
            let message = format!("у блока `{name}` параметров {need}, а аргументов здесь {given}");
            self.cx.error(span, message);
        }
        if let Some(block) = block {
            self.code_block(block, None);
            self.no_block(&format!("{name}.call"), block);
        }
        let call = InstrKind::CallBlock {
            level,
            args: values,
        };
        let result = self.emit(call, span);
        if ty.is_some_and(|ty| ty.nil) {
            return self.emit(InstrKind::Nil, span);
        }
        result
    }

    /// Тело блока языка это отдельная функция IR.
    fn code_block(&mut self, block: &CodeBlock, result: Float) -> FuncId {
        // Место занимаем сразу: внутри могут быть другие блоки.
        let index = self.cx.blocks.len();
        self.cx.blocks.push(None);
        let mut code = Code::new(self.cx.first_block + index);
        code.result = result;
        self.outer.push(std::mem::replace(&mut self.f, code));

        for param in &block.params {
            self.declare(param, None);
        }
        let value = self.tail(&block.body, result, block.span);
        self.end(End::Return(value));

        let outer = self.outer.pop().expect("блок написан внутри функции");
        let code = std::mem::replace(&mut self.f, outer);
        let id = code.id;
        let name = format!("<block{}>", index + 1);
        let function = code.finish(name, block.params.len(), Some(self.f.id));
        self.cx.blocks[index] = Some(function);
        id
    }

    fn call_function(
        &mut self,
        name: &str,
        signature: &Signature,
        args: &[Arg],
        block: Option<&CodeBlock>,
        span: Span,
    ) -> VarId {
        let params = &signature.params;
        let mut values: Vec<Option<VarId>> = vec![None; params.len()];
        for (i, arg) in args.iter().enumerate() {
            let index = match &arg.name {
                None => i,
                Some(label) => params
                    .iter()
                    .position(|param| param.name == *label)
                    .unwrap_or(params.len()),
            };
            let float = params.get(index).and_then(|param| param.float);
            let value = self.value_as(&arg.value, float);
            let problem = match (values.get_mut(index), &arg.name) {
                (Some(slot @ None), _) => {
                    *slot = Some(value);
                    continue;
                }
                (Some(_), _) => format!("аргумент `{}` уже есть", params[index].name),
                (None, Some(label)) => format!("у `{name}` нет параметра `{label}`"),
                (None, None) => {
                    format!("лишний аргумент: у `{name}` параметров {}", params.len())
                }
            };
            self.cx.error(arg.value.span, problem);
        }

        let mut ready: Vec<VarId> = Vec::new();
        for (param, value) in params.iter().zip(values) {
            let value = match (value, param.default) {
                (Some(value), _) => value,
                (None, Some(default)) => {
                    let call = InstrKind::Call {
                        func: default,
                        args: ready.clone(),
                        block: None,
                    };
                    self.emit(call, span)
                }
                (None, None) => {
                    let message =
                        format!("в вызове `{name}` не хватает аргумента `{}`", param.name);
                    self.cx.error(span, message);
                    self.emit(InstrKind::Nil, span)
                }
            };
            ready.push(value);
        }
        let call = InstrKind::Call {
            func: signature.id,
            args: ready,
            block: self.passed_block(name, signature, block, span),
        };
        self.emit(call, span)
    }

    fn passed_block(
        &mut self,
        name: &str,
        signature: &Signature,
        block: Option<&CodeBlock>,
        span: Span,
    ) -> Option<FuncId> {
        let ty = signature.block.as_ref().and_then(|ty| ty.as_deref());
        let Some(block) = block else {
            if signature.block.is_some() {
                self.needs_block(name, span);
            }
            return None;
        };
        if signature.block.is_none() {
            self.no_block(name, block);
        }
        if let Some(ty) = ty
            && ty.params.len() != block.params.len()
        {
            let (need, given) = (ty.params.len(), block.params.len());
            let message = format!(
                "у блока для `{name}` должно быть параметров {need}, а здесь {given}. \
                 Ненужный параметр пиши как `_`"
            );
            self.cx.error(block.span, message);
        }
        Some(self.code_block(block, ty.and_then(|ty| ty.result)))
    }
}

fn read(level: usize, var: VarId) -> InstrKind {
    if level == 0 {
        InstrKind::Copy(var)
    } else {
        InstrKind::Outer(OuterVar { level, var })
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
        _ => unreachable!("других присваиваний нет"),
    }
}

/// Написан ли в типе `Float` и сколько `Array` вокруг него. `?` не считаем.
fn float_depth(ty: Option<&Type>) -> Float {
    match &ty?.kind {
        TypeKind::Named { path, args } => match (path.as_slice(), args.as_slice()) {
            ([name], []) if name == "Float" => Some(0),
            ([name], [item]) if name == "Array" => Some(float_depth(Some(item))? + 1),
            _ => None,
        },
        TypeKind::Optional(ty) => float_depth(Some(ty)),
        _ => None,
    }
}

fn block_type(ty: Option<&Type>) -> Option<Rc<BlockType>> {
    let TypeKind::Function { params, result, .. } = &ty?.kind else {
        return None;
    };
    Some(Rc::new(BlockType {
        params: params.iter().map(|ty| float_depth(Some(ty))).collect(),
        result: float_depth(Some(result)),
        nil: result.kind == TypeKind::Nil,
    }))
}

/// Место последней команды.
fn end_of(body: &[Expr]) -> Span {
    body.last()
        .map_or(Span { start: 0, end: 0 }, |last| last.span)
}
