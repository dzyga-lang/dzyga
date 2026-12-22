//! Перевод дерева в IR. Здесь же проверяем имена и аргументы.

use std::collections::HashMap;
use std::rc::Rc;

use dzyga_syntax::ast::{Arg, Body, Def, Expr, ExprKind, Param, StrPiece, Type, TypeKind};
use dzyga_syntax::{Error, Op, Span};

use crate::{
    BinaryOp, Block, BlockId, ConstId, End, FuncId, Function, Instr, InstrKind, Program, Ty,
    UnaryOp, Var, VarId,
};

const BUILTINS: &[&str] = &["puts", "panic"];
/// Встроенные функции следующих этапов.
const LATER_FUNCTIONS: &[&str] = &["gets", "exit", "loop", "dbg"];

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

    let mut main = Builder::new(&mut cx, None);
    for statement in body {
        main.statement(statement);
    }
    let nil = main.emit(InstrKind::Nil, end_of(body));
    main.end(End::Return(nil));
    let mut functions = vec![main.finish("<main>".into(), 0)];
    for def in defs {
        lower_def(&mut cx, def, &mut functions);
    }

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
    let mut function = Builder::with_params(cx, def, &params);
    let end = end_of(&def.body);
    let result = if def.result.is_some() {
        function.tail(&def.body, is_float(def.result.as_ref()), end)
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
        let mut function = Builder::with_params(cx, def, &params[..i]);
        let value = function.value_as(default, is_float(param.ty.as_ref()));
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
}

struct Signature {
    id: FuncId,
    params: Vec<ParamInfo>,
}

struct ParamInfo {
    name: String,
    float: bool,
    default: Option<FuncId>,
}

impl Context {
    /// Собирает функции и константы: ими можно пользоваться и выше их описания.
    fn collect<'a>(&mut self, body: &'a [Expr]) -> Vec<&'a Def> {
        let mut defs = Vec::new();
        let mut next_id = Program::MAIN + 1;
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
        for param in &def.params {
            if param.block {
                self.unsupported(param.span, "блоки");
                continue;
            }
            params.push(ParamInfo {
                name: param.name.clone(),
                float: is_float(param.ty.as_ref()),
                default: param.default.as_ref().map(|_| take_id()),
            });
        }
        Signature { id, params }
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
    var: VarId,
    /// Написан ли у неё тип `Float`.
    float: bool,
}

struct Loop {
    after: BlockId,
    next: BlockId,
}

/// Собирает одну функцию.
struct Builder<'a> {
    cx: &'a mut Context,
    /// `None` у команд самого файла.
    def: Option<&'a Def>,
    vars: Vec<Var>,
    blocks: Vec<(Vec<Instr>, Option<End>)>,
    current: BlockId,
    locals: Vec<Local>,
    loops: Vec<Loop>,
    /// Сколько тел `if`, `while` и `for` открыто.
    nested: usize,
}

impl<'a> Builder<'a> {
    fn new(cx: &'a mut Context, def: Option<&'a Def>) -> Self {
        Self {
            cx,
            def,
            vars: Vec::new(),
            blocks: vec![(Vec::new(), None)],
            current: 0,
            locals: Vec::new(),
            loops: Vec::new(),
            nested: 0,
        }
    }

    fn with_params(cx: &'a mut Context, def: &'a Def, params: &[&Param]) -> Self {
        let mut builder = Self::new(cx, Some(def));
        for param in params {
            builder.declare(&param.name, is_float(param.ty.as_ref()));
        }
        builder
    }

    fn finish(self, name: String, params: usize) -> Function {
        let blocks = self.blocks.into_iter().map(|(instrs, end)| Block {
            instrs,
            end: end.expect("у каждого блока есть переход"),
        });
        Function {
            name,
            params,
            vars: self.vars,
            blocks: blocks.collect(),
        }
    }

    // Блоки и инструкции

    fn block(&mut self) -> BlockId {
        self.blocks.push((Vec::new(), None));
        self.blocks.len() - 1
    }

    /// Заканчивает текущий блок. После `return`, `break` и `next` он уже закончен.
    fn end(&mut self, end: End) {
        self.blocks[self.current].1.get_or_insert(end);
    }

    fn branch(&mut self, condition: VarId, yes: BlockId, no: BlockId) {
        self.end(End::Branch { condition, yes, no });
    }

    fn var(&mut self, name: Option<String>) -> VarId {
        let ty = Ty::Dynamic;
        self.vars.push(Var { name, ty });
        self.vars.len() - 1
    }

    fn emit(&mut self, kind: InstrKind, span: Span) -> VarId {
        let target = self.var(None);
        self.emit_to(target, kind, span);
        target
    }

    /// Код после `return`, `break` и `next` проверяем, но в IR он не попадает.
    fn emit_to(&mut self, target: VarId, kind: InstrKind, span: Span) {
        let (instrs, end) = &mut self.blocks[self.current];
        if end.is_none() {
            instrs.push(Instr { target, kind, span });
        }
    }

    // Переменные

    fn declare(&mut self, name: &str, float: bool) -> VarId {
        let var = self.var(Some(name.to_string()));
        let name = name.to_string();
        self.locals.push(Local { name, var, float });
        var
    }

    fn local(&mut self, name: &str) -> Option<&mut Local> {
        self.locals.iter_mut().rev().find(|l| l.name == name)
    }

    // Команды

    /// Команда, значение которой не нужно.
    fn statement(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::If {
                branches,
                otherwise,
            } => self.if_else(branches, otherwise.as_ref(), None, false, expr.span),
            ExprKind::While { condition, body } => self.while_loop(condition, body),
            ExprKind::For { name, items, body } => self.for_loop(name, items, body, expr.span),
            ExprKind::Return(value) => self.return_value(value.as_deref(), expr.span),
            // Парсер не пропускает их вне цикла.
            ExprKind::Break => self.end(End::Jump(self.loops[self.loops.len() - 1].after)),
            ExprKind::Next => self.end(End::Jump(self.loops[self.loops.len() - 1].next)),
            // Функции уже собраны.
            ExprKind::Def(_) => {}
            _ => {
                self.value(expr);
            }
        }
    }

    /// Тело конструкции. Переменные, созданные внутри, снаружи не видны.
    fn scoped<T>(&mut self, code: impl FnOnce(&mut Self) -> T) -> T {
        let visible = self.locals.len();
        self.nested += 1;
        let result = code(self);
        self.nested -= 1;
        self.locals.truncate(visible);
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
    fn tail(&mut self, body: &[Expr], float: bool, end: Span) -> VarId {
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
        float: bool,
        span: Span,
    ) {
        let after = self.block();
        for (condition, body) in branches {
            let condition = self.value(condition);
            let yes = self.block();
            let no = self.block();
            self.branch(condition, yes, no);
            self.current = yes;
            self.branch_body(body, result, float, span);
            self.end(End::Jump(after));
            self.current = no;
        }
        self.branch_body(otherwise.unwrap_or(&Vec::new()), result, float, span);
        self.end(End::Jump(after));
        self.current = after;
    }

    fn branch_body(&mut self, body: &Body, result: Option<VarId>, float: bool, span: Span) {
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
        self.current = check;
        let condition = self.value(condition);
        self.branch(condition, pass, after);
        self.current = pass;
        self.loops.push(Loop { after, next: check });
        self.body(body);
        self.loops.pop();
        self.end(End::Jump(check));
        self.current = after;
    }

    fn for_loop(&mut self, name: &str, items: &Expr, body: &Body, span: Span) {
        let (first, last, exclusive) = match &items.kind {
            ExprKind::Range {
                start,
                end,
                exclusive,
            } => {
                let first = self.bound(start);
                let last = end.as_ref().map(|end| self.bound(end));
                (first, last, *exclusive)
            }
            ExprKind::Array(_) => (self.value(items), None, false),
            _ => {
                self.cx
                    .unsupported(items.span, "`for` не по диапазону, пиши `for n in 1..5`");
                (self.value(items), None, false)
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

        self.current = check;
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

        self.current = pass;
        self.loops.push(Loop { after, next: step });
        self.scoped(|b| {
            let var = b.declare(name, false);
            b.emit_to(var, InstrKind::Copy(counter), items.span);
            b.body(body);
        });
        self.loops.pop();
        self.end(End::Jump(step));

        self.current = step;
        if let (Some(last), false) = (last, exclusive) {
            // Конец может быть самым большим `Int`, поэтому сначала сравниваем.
            let done = self.emit(InstrKind::Binary(BinaryOp::Eq, counter, last), items.span);
            let more = self.block();
            self.branch(done, after, more);
            self.current = more;
        }
        let one = self.emit(InstrKind::Int(1), items.span);
        let next = InstrKind::Binary(BinaryOp::Add, counter, one);
        self.emit_to(counter, next, items.span);
        self.end(End::Jump(check));
        self.current = after;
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
        let value = value.map(|value| self.value_as(value, is_float(ty)));
        let result = match value {
            Some(value) if ty.is_some() => value,
            _ => self.emit(InstrKind::Nil, span),
        };
        self.end(End::Return(result));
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
                let value = self.value_as(value, is_float(ty));
                if self.def.is_some() || self.nested > 0 {
                    let message =
                        "константу создаём прямо в файле, а не внутри `def`, `if` или цикла";
                    self.cx.error(target.span, message);
                    return value;
                }
                let id = self.cx.constant(name).expect("константы уже собраны");
                return self.emit(InstrKind::SetConst(id, value), span);
            }
            ExprKind::Index { .. } => {
                self.cx.unsupported(target.span, "индексы");
                return self.value(value);
            }
            _ => {
                self.cx.unsupported(target.span, "поля");
                return self.value(value);
            }
        };

        let known = match target.kind {
            ExprKind::Local(_) => self.local(name).map(|local| {
                local.float = ty.map_or(local.float, |ty| is_float(Some(ty)));
                (local.var, local.float)
            }),
            _ => None,
        };
        if op == Op::Assign {
            let float = known.map_or(is_float(ty), |(_, float)| float);
            let value = self.value_as(value, float);
            // Новое имя видно только после присваивания.
            let var = known.map_or_else(|| self.declare(name, float), |(var, _)| var);
            self.emit_to(var, InstrKind::Copy(value), span);
            return value;
        }

        let Some((var, _)) = known else {
            let message = format!("переменной `{name}` ещё нет, сначала напиши `{name} = ...`");
            self.cx.error(target.span, message);
            return self.value(value);
        };
        let op = match op {
            Op::PlusAssign => BinaryOp::Add,
            Op::MinusAssign => BinaryOp::Sub,
            Op::StarAssign => BinaryOp::Mul,
            Op::SlashAssign => BinaryOp::Div,
            Op::PercentAssign => BinaryOp::Rem,
            _ => unreachable!("других присваиваний нет"),
        };
        let old = self.emit(InstrKind::Copy(var), target.span);
        let value = self.value(value);
        let new = self.emit(InstrKind::Binary(op, old, value), span);
        self.emit_to(var, InstrKind::Copy(new), span);
        new
    }

    // Выражения

    fn value(&mut self, expr: &Expr) -> VarId {
        self.value_as(expr, false)
    }

    /// Значение для места, где ждут `Float`, если `float`: целое число из кода станет дробным.
    fn value_as(&mut self, expr: &Expr, float: bool) -> VarId {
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
                Some(local) => InstrKind::Copy(local.var),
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
                ..
            } => return self.call(name, args, span),
            ExprKind::Call { safe: true, .. } => self.unsupported(span, "`?.`"),
            ExprKind::Call {
                receiver: Some(receiver),
                name,
                args,
                ..
            } => InstrKind::Method {
                receiver: self.value(receiver),
                args: args.iter().map(|arg| self.value(&arg.value)).collect(),
                name: name.as_str().into(),
            },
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
            | ExprKind::Break
            | ExprKind::Next
            | ExprKind::Def(_) => {
                self.statement(expr);
                InstrKind::Nil
            }
            ExprKind::SelfRef => self.unsupported(span, "`self`"),
            ExprKind::Array(_) => self.unsupported(span, "массивы"),
            ExprKind::Path { .. } => self.unsupported(span, "`::`"),
            ExprKind::Index { .. } => self.unsupported(span, "индексы"),
            ExprKind::Range { .. } => self.unsupported(span, "диапазоны вне `for`"),
            ExprKind::Try(_) => self.unsupported(span, "`try`"),
            ExprKind::Rescue { .. } => self.unsupported(span, "`rescue`"),
        };
        self.emit(kind, span)
    }

    fn unsupported(&mut self, span: Span, what: &str) -> InstrKind {
        self.cx.unsupported(span, what);
        InstrKind::Nil
    }

    fn int(&mut self, value: u64, negative: bool, float: bool, span: Span) -> InstrKind {
        let wide = i128::from(value);
        let Ok(value) = i64::try_from(if negative { -wide } else { wide }) else {
            self.cx.error(span, "число не помещается в `Int`");
            return InstrKind::Nil;
        };
        if float {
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
        self.current = more;
        let right = self.value(right);
        self.emit_to(result, InstrKind::Unary(UnaryOp::Truth, right), span);
        self.end(End::Jump(after));
        self.current = after;
        result
    }

    // Вызовы

    /// Имя без скобок, которое не переменная: функция без аргументов или опечатка.
    fn bare_name(&mut self, name: &str, span: Span) -> VarId {
        let known = self.cx.functions.contains_key(name) || BUILTINS.contains(&name);
        if known || LATER_FUNCTIONS.contains(&name) {
            return self.call(name, &[], span);
        }
        let kind = self.unknown_name(name, span);
        self.emit(kind, span)
    }

    fn unknown_name(&mut self, name: &str, span: Span) -> InstrKind {
        let message = format!("`{name}` не знаю: нет ни переменной, ни функции с таким именем");
        self.cx.error(span, message);
        InstrKind::Nil
    }

    fn call(&mut self, name: &str, args: &[Arg], span: Span) -> VarId {
        if let Some(signature) = self.cx.functions.get(name).cloned() {
            return self.call_function(name, &signature, args, span);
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

    fn call_function(
        &mut self,
        name: &str,
        signature: &Signature,
        args: &[Arg],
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
            let float = params.get(index).is_some_and(|param| param.float);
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
                (None, Some(default)) => self.emit(InstrKind::Call(default, ready.clone()), span),
                (None, None) => {
                    let message =
                        format!("в вызове `{name}` не хватает аргумента `{}`", param.name);
                    self.cx.error(span, message);
                    self.emit(InstrKind::Nil, span)
                }
            };
            ready.push(value);
        }
        self.emit(InstrKind::Call(signature.id, ready), span)
    }
}

/// Написан ли тип `Float` или `Float?`.
fn is_float(ty: Option<&Type>) -> bool {
    match ty.map(|ty| &ty.kind) {
        Some(TypeKind::Named { path, args }) => path == &["Float"] && args.is_empty(),
        Some(TypeKind::Optional(ty)) => is_float(Some(ty)),
        _ => false,
    }
}

/// Место последней команды.
fn end_of(body: &[Expr]) -> Span {
    body.last()
        .map_or(Span { start: 0, end: 0 }, |last| last.span)
}
