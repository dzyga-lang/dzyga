use std::io::{self, Read, Write};
use std::rc::Rc;

use dzyga_ir::{
    Bang, BlockId, BlockSource, ClassId, ClassKind, ConstId, End, FuncId, InstrKind, Program,
    RegionKind, Spread, SpreadCall, VarId, Written,
};
use dzyga_syntax::{Error, Sources, Span};

use crate::assert::{Failed, no_error};
use crate::branches;
use crate::equal;
use crate::hash;
use crate::input::Input;
use crate::keys;
use crate::lazy::{self, Pending};
use crate::ops;
use crate::output::Output;
use crate::range::Range;
use crate::spread;
use crate::steps::{
    Steps, arrange, binary, call_method, index, member, plain, set_index, set_name, shown, text,
};
use crate::table::Kind;
use crate::value::{Lambda, Lock, Object, Raised, Value, Variant, Walk};

/// Сколько вызовов может быть друг в друге.
const MAX_CALLS: usize = 10_000;

/// То, что программа получает снаружи и куда пишет.
pub struct Env<'a> {
    /// Файлы программы: по ним `dbg` называет место и выражение.
    pub sources: &'a Sources,
    /// Аргументы программы: `ARGS`.
    pub args: Vec<String>,
    /// Ввод для `gets`.
    pub input: &'a mut dyn Read,
    pub out: &'a mut dyn Write,
    /// Поток ошибок для `dbg`.
    pub errors: &'a mut dyn Write,
}

/// Почему программа остановилась раньше конца.
#[derive(Debug)]
pub enum Stop {
    Panic(Error),
    /// Ошибка программы, которую никто не поймал. Место это её первый `raise`.
    Raised(Error),
    /// `exit` с этим кодом. Место это сам вызов `exit`.
    Exit {
        code: u8,
        span: Span,
    },
    /// Не получилось записать вывод.
    Output(io::Error),
}

impl From<io::Error> for Stop {
    fn from(error: io::Error) -> Self {
        Self::Output(error)
    }
}

/// То, что передали в вызов как блок.
#[derive(Clone)]
pub struct Passed {
    code: PassedCode,
    /// Результат заменяем на `nil`: так написано в типе у того, кто передал.
    discard: bool,
}

#[derive(Clone)]
enum PassedCode {
    Block {
        func: FuncId,
        /// Номер вызова в стеке, внутри которого блок написан. Блок не живёт дольше него.
        home: usize,
    },
    Lambda(Rc<Lambda>),
}

impl Passed {
    fn func(&self) -> FuncId {
        match &self.code {
            PassedCode::Block { func, .. } => *func,
            PassedCode::Lambda(lambda) => lambda.func,
        }
    }

    /// Как назвать в тексте `panic`, в родительном падеже.
    fn what(&self) -> &'static str {
        match self.code {
            PassedCode::Block { .. } => "блока",
            PassedCode::Lambda(_) => "лямбды",
        }
    }
}

/// Вызов функции, блока или лямбды, который сейчас выполняется.
pub struct Frame {
    /// Есть у служебного вызова: его ведёт интерпретатор, своего кода у него нет.
    /// Результат каждого шага приходит в первую переменную.
    steps: Option<Box<Steps>>,
    func: FuncId,
    vars: Vec<Value>,
    block: BlockId,
    /// Следующая инструкция блока.
    next: usize,
    /// Куда вызвавшая функция запишет результат.
    target: VarId,
    /// Блок языка, который передали в этот вызов.
    passed: Option<Passed>,
    /// У тела блока языка: номер вызова, внутри которого блок написан.
    home: Option<usize>,
    /// Вместо результата вызвавшая функция получит `nil`.
    discard: bool,
    /// Коллекции, которые этот вызов сейчас обходит.
    walks: Vec<Walk>,
    /// Выходы, которые ждут конца своего `finally`. Последний ждёт самый внутренний.
    waiting: Vec<Exit>,
    /// Есть у вызова выражения `lazy` и функции константы: то, что он считает.
    pending: Option<Box<Pending>>,
}

impl Frame {
    pub fn new(program: &Program, func: FuncId, mut args: Vec<Value>, target: VarId) -> Self {
        args.resize(program.functions[func].vars.len(), Value::Nil);
        Self {
            steps: None,
            func,
            vars: args,
            block: 0,
            next: 0,
            target,
            passed: None,
            home: None,
            discard: false,
            walks: Vec::new(),
            waiting: Vec::new(),
            pending: None,
        }
    }

    pub fn with_block(mut self, passed: Option<Passed>) -> Self {
        self.passed = passed;
        self
    }

    pub fn with_pending(mut self, pending: Pending) -> Self {
        self.pending = Some(Box::new(pending));
        self
    }

    pub fn steps(steps: Steps) -> Self {
        Self {
            steps: Some(Box::new(steps)),
            func: Program::MAIN,
            vars: vec![Value::Nil],
            block: 0,
            next: 0,
            target: 0,
            passed: None,
            home: None,
            discard: false,
            walks: Vec::new(),
            waiting: Vec::new(),
            pending: None,
        }
    }

    /// Вызов лямбды. Число аргументов уже проверили.
    fn lambda(
        program: &Program,
        lambda: &Lambda,
        mut args: Vec<Value>,
        written: &Written,
        target: VarId,
    ) -> Result<Self, String> {
        for (i, wanted) in &program.functions[lambda.func].wanted_params {
            let value = std::mem::replace(&mut args[*i], Value::Nil);
            args[*i] = ops::typed(program, Some(*wanted), value, written.literal(*i))?;
        }
        let vars = lambda.cells.iter().cloned().chain(args).collect();
        Ok(Self::new(program, lambda.func, vars, target))
    }

    /// Что получит вызвавшая функция.
    fn result(&self, value: VarId) -> Value {
        if self.discard {
            Value::Nil
        } else {
            self.vars[value].clone()
        }
    }

    /// Ищет от внутренней области к внешней ту, которая перехватит этот выход, и переходит в неё.
    /// Если такой нет, отдаёт выход для вызова ниже: из `finally` он мог смениться.
    fn catch(&mut self, program: &Program, mut exit: Exit) -> Option<Exit> {
        // У служебного вызова своего кода нет, а значит, и областей.
        if let Some(steps) = &self.steps {
            return Some(match &**steps {
                Steps::Assert(failed) => broken_assert(program, failed, &exit),
                _ => exit,
            });
        }
        let function = &program.functions[self.func];
        let mut next = function.blocks[self.block].region;
        loop {
            if let Exit::Jump(to) = exit
                && function.blocks[to].region == next
            {
                self.go(to);
                return None;
            }
            let Some(id) = next else {
                return Some(exit);
            };
            let region = &function.regions[id];
            match (region.kind, exit) {
                (RegionKind::Rescue { error, handler }, Exit::Raise(value)) => {
                    self.vars[error] = value;
                    self.walks.truncate(region.walks);
                    self.go(handler);
                    return None;
                }
                (RegionKind::Bang, Exit::Raise(Value::Error(error))) => {
                    // В области только сам вызов, он сейчас и выполняется.
                    let span = function.blocks[self.block].instrs[self.next - 1].span;
                    let message = format!("panic: {}", error.title(program));
                    exit = Exit::Panic(Error { span, message });
                }
                (RegionKind::Rescue { .. } | RegionKind::Bang, other) => exit = other,
                (RegionKind::Finally { body }, exit) => {
                    self.waiting.push(exit);
                    self.walks.truncate(region.walks);
                    self.go(body);
                    return None;
                }
                (RegionKind::FinallyBody, new) => {
                    let old = self.waiting.pop();
                    let old = old.expect("в `finally` входят только с выходом");
                    exit = match (&old, &new) {
                        (Exit::Panic(_), _) | (_, Exit::Resume) => old,
                        (Exit::Quit { .. }, Exit::Panic(_) | Exit::Quit { .. }) => new,
                        (Exit::Quit { .. }, _) => old,
                        _ => new,
                    };
                }
            }
            next = region.outer;
        }
    }

    fn go(&mut self, to: BlockId) {
        self.block = to;
        self.next = 0;
    }

    fn all(&self, ids: &[VarId]) -> Vec<Value> {
        ids.iter().map(|id| self.vars[*id].clone()).collect()
    }
}

/// Выполняет программу. Вывод сбрасывает перед выходом, в том числе при `panic` и `exit`.
pub fn run(program: &Program, env: Env) -> Result<(), Stop> {
    let mut input = Input::new(env.input);
    let mut output = Output {
        out: env.out,
        errors: env.errors,
        sources: env.sources,
    };
    let mut constants = no_constants(program, env.args);
    let main = Program::MAIN;
    let result = execute(
        program,
        main,
        Vec::new(),
        &mut constants,
        &mut input,
        &mut output,
    )
    .map(|_| ());
    let flushed = output.out.flush();
    // О `panic` и ошибке сказать важнее, а `exit 0` не должен скрыть, что вывод пропал.
    if matches!(result, Ok(()) | Err(Stop::Exit { .. })) {
        flushed?;
    }
    result
}

/// Значения констант до запуска: есть только `ARGS`.
pub fn no_constants(program: &Program, args: Vec<String>) -> Vec<Option<Value>> {
    let mut constants = vec![None; program.constants.len()];
    let args = args.into_iter().map(|arg| Value::Str(arg.into()));
    constants[Program::ARGS] = Some(Value::array(args.collect()));
    constants
}

/// Выполняет функцию с этими аргументами и всё, что она вызовет. Даёт её результат.
pub fn execute(
    program: &Program,
    func: FuncId,
    args: Vec<Value>,
    constants: &mut [Option<Value>],
    input: &mut Input,
    output: &mut Output,
) -> Result<Value, Stop> {
    // Свой стек вместо стека Rust: глубокая рекурсия не роняет процесс.
    let mut frames = vec![Frame::new(program, func, args, 0)];
    loop {
        let top = frames.len() - 1;
        let frame = &mut frames[top];
        if let Some(steps) = &mut frame.steps {
            let result = std::mem::replace(&mut frame.vars[0], Value::Nil);
            let target = frame.target;
            match steps.next(program, result) {
                Ok(Step::Call(called)) => push(program, &mut frames, *called)?,
                Ok(Step::Last(mut called)) => {
                    called.target = target;
                    frames.pop();
                    push(program, &mut frames, *called)?;
                }
                Ok(Step::Done(value)) => {
                    frames.pop();
                    let caller = frames.last_mut().expect("служебный вызов не первый");
                    caller.vars[target] = value;
                }
                Ok(Step::Fail(error)) => {
                    frames.pop();
                    leave(program, &mut frames, Exit::Panic(error))?;
                }
                Err(reason) => {
                    let exit = panic(program, &frames, reason);
                    leave(program, &mut frames, exit)?;
                }
            }
            continue;
        }
        let block = &program.functions[frame.func].blocks[frame.block];
        let Some(instr) = block.instrs.get(frame.next) else {
            match &block.end {
                End::Jump(to) => frame.go(*to),
                End::Branch { condition, yes, no } => {
                    let truth = frame.vars[*condition].truth();
                    frame.go(if truth { *yes } else { *no });
                }
                End::Return(value) => {
                    let (target, value) = (frame.target, frame.result(*value));
                    let pending = frame.pending.take();
                    frames.pop();
                    let Some(caller) = frames.last_mut() else {
                        return Ok(value);
                    };
                    if let Some(pending) = pending {
                        pending.store(value);
                        // Значение уже есть: повторяем то же чтение.
                        caller.next -= 1;
                    } else {
                        caller.vars[target] = value;
                    }
                }
                End::JumpOut(to) => leave(program, &mut frames, Exit::Jump(*to))?,
                End::ReturnOut(value) => {
                    let (last, value) = (top, frame.vars[*value].clone());
                    leave(program, &mut frames, Exit::Result { last, value })?;
                }
                End::Resume => leave(program, &mut frames, Exit::Resume)?,
                End::Break(value) => {
                    let value = frame.vars[*value].clone();
                    let home = frame.home.expect("`break` бывает только в блоке");
                    // Сразу над местом, где написан блок, стоит вызов, которому его передали.
                    let last = home + 1;
                    leave(program, &mut frames, Exit::Result { last, value })?;
                }
                End::ReturnOuter(value) => {
                    let value = frame.vars[*value].clone();
                    let mut last = top;
                    while let Some(home) = frames[last].home {
                        last = home;
                    }
                    leave(program, &mut frames, Exit::Result { last, value })?;
                }
                End::Raise(error) => {
                    let exit = Exit::Raise(frame.vars[*error].clone());
                    leave(program, &mut frames, exit)?;
                }
            }
            continue;
        };
        frame.next += 1;

        let frame = &frames[top];
        let vars = &frame.vars;
        let (kind, place) = as_read(&instr.kind);
        let value = match kind {
            InstrKind::Nil => Ok(Value::Nil),
            InstrKind::Bool(value) => Ok(Value::Bool(*value)),
            InstrKind::Int(value) => Ok(Value::Int(*value)),
            InstrKind::Float(value) => Ok(Value::Float(*value)),
            InstrKind::Symbol(name) => Ok(Value::Symbol(name.clone())),
            InstrKind::Str(text) => Ok(Value::Str(text.clone())),
            InstrKind::Copy(from) => read(vars[*from].clone(), place, None),
            InstrKind::Move(from) => Ok(vars[*from].clone()),
            InstrKind::Outer(from) => {
                let owner = home(&frames, top, from.level);
                read(frames[owner].vars[from.var].clone(), place, None)
            }
            InstrKind::SetOuter(to, value) => {
                let value = vars[*value].clone();
                let owner = home(&frames, top, to.level);
                frames[owner].vars[to.var] = value.clone();
                Ok(value)
            }
            InstrKind::NewCell(value) => Ok(Value::cell(vars[*value].clone())),
            InstrKind::Load(cell) => read(vars[*cell].as_cell().get(), place, None),
            InstrKind::Store { cell, value } => {
                let value = vars[*value].clone();
                vars[*cell].as_cell().set(value.clone());
                Ok(value)
            }
            InstrKind::Lambda { func, cells } => {
                let (func, cells) = (*func, frame.all(cells));
                Ok(Value::Lambda(Rc::new(Lambda { func, cells })))
            }
            InstrKind::Snapshot(value) => {
                vars[*value].copy().map(|copy| copy.at(Some(Lock::Lambda)))
            }
            InstrKind::Const(id) => match &constants[*id] {
                Some(value) => read(value.clone(), place, Some(Lock::Constant(*id))),
                None => match start_constant(program, &frames, output.sources, *id, instr.span) {
                    Ok(called) => {
                        push(program, &mut frames, called)?;
                        continue;
                    }
                    Err(reason) => Err(reason),
                },
            },
            InstrKind::SetConst(id, value) => match vars[*value].object_inside() {
                None => {
                    constants[*id] = Some(vars[*value].clone());
                    Ok(vars[*value].clone())
                }
                Some(class) => {
                    let name = &program.constants[*id].name;
                    Err(format!(
                        "в константу `{name}` нельзя положить объект класса `{class}`"
                    ))
                }
            },
            InstrKind::Unary(op, value) => ops::unary(*op, &vars[*value]),
            InstrKind::Concat(parts) => {
                let text: String = parts.iter().map(|id| vars[*id].as_str()).collect();
                Ok(Value::Str(text.into()))
            }
            InstrKind::Bound(value) => ops::bound(&vars[*value]),
            InstrKind::Range {
                start,
                end,
                exclusive,
            } => {
                let bound = |id: &Option<VarId>| id.map(|id| &vars[id]);
                Ok(Range::value(bound(start), bound(end), *exclusive))
            }
            InstrKind::Array(items) => Ok(Value::array(frame.all(items))),
            InstrKind::Tuple(parts) => Ok(Value::tuple(frame.all(parts))),
            InstrKind::Splat(value) => spread::splat(&vars[*value]),
            InstrKind::Elements(value) => spread::elements(&vars[*value]),
            InstrKind::Join(arrays) => spread::join(vars, arrays),
            InstrKind::CheckWith(value) => match vars[*value].inner() {
                Value::Struct(_) => {
                    Err("в `with` не бывает `*`, пиши поля: `имя: значение`".into())
                }
                _ => Ok(Value::Nil),
            },
            InstrKind::CheckTuple {
                value,
                count,
                places,
            } => ops::check_tuple(&vars[*value], *count, places.as_deref()),
            InstrKind::CheckParts { value, count } => spread::check_parts(&vars[*value], *count),
            InstrKind::Part {
                value,
                index,
                from_end,
            } => spread::part(&vars[*value], *index, *from_end),
            InstrKind::Rest {
                value,
                before,
                after,
            } => spread::rest(&vars[*value], *before, *after),
            InstrKind::Walk { items, pair } => match ops::walk(&vars[*items], pair.as_deref()) {
                Ok(walk) => {
                    let size = walk.size();
                    frames[top].walks.push(walk);
                    Ok(size)
                }
                Err(reason) => Err(reason),
            },
            InstrKind::Item { items, index, part } => {
                let item = ops::item(&vars[*items], &vars[*index], *part);
                item.and_then(|item| item.copy())
            }
            InstrKind::EndWalk => {
                frames[top].walks.pop();
                Ok(Value::Nil)
            }
            InstrKind::Variant { of, variant, data } => {
                Ok(Variant::value(program, *of, *variant, frame.all(data)))
            }
            InstrKind::IsLiteral { value, literal } => {
                branches::is_literal(program, &vars[*value], &vars[*literal])
            }
            InstrKind::InRange { value, range } => branches::in_range(&vars[*value], &vars[*range]),
            InstrKind::IsVariant { value, name, count } => {
                branches::is_variant(program, &vars[*value], name, *count)
            }
            InstrKind::IsClass { value, class } => {
                branches::is_class(program, &vars[*value], *class)
            }
            InstrKind::IsError { value, class } => {
                Ok(Value::Bool(vars[*value].as_object().class == *class))
            }
            InstrKind::Data { value, index } => match &vars[*value] {
                Value::Variant(variant) => variant.data[*index].copy(),
                _ => unreachable!("это вариант: ветка уже проверила"),
            },
            InstrKind::NoBranch { def, values } => Err(branches::no_branch(
                program,
                def.as_deref(),
                &frame.all(values),
            )),
            InstrKind::New(class) => {
                let object = Rc::new(Object::new(program, *class));
                Ok(match program.classes[*class].kind {
                    // Пока `new` не закончился, структуру меняют на месте, в том числе сеттеры.
                    ClassKind::Struct => Value::Struct(object).at(None),
                    ClassKind::Error => Raised::draft(object),
                    ClassKind::Class => Value::Object(object),
                })
            }
            InstrKind::Ready(object) => {
                let value = vars[*object].inner();
                let object = value.as_object();
                match object.missing(program) {
                    None => Ok(value.clone()),
                    Some(field) => {
                        let class = &program.classes[object.class];
                        let (name, class) = (&class.fields[field].name, &class.name);
                        Err(format!(
                            "после `{class}.new` у поля `{name}` нет значения: сеттер его не записал"
                        ))
                    }
                }
            }
            InstrKind::Field { object, field, .. } => {
                let target = &vars[*object];
                let object = target.as_object();
                match object.value(*field) {
                    Some(value) => read(value, place, target.lock()),
                    None => match lazy::start(program, object, *field) {
                        Ok(called) => {
                            push(program, &mut frames, called)?;
                            continue;
                        }
                        Err(reason) => Err(reason),
                    },
                }
            }
            InstrKind::ParentPlace { object, field, .. } => {
                let object = vars[*object].as_object();
                let class = &program.classes[object.class];
                let name = &class.fields[*field].name;
                let setter = class.setter(name);
                let lock = setter.map(|_| Lock::Setter(format!("self.{name}").into()));
                match object.value(*field) {
                    Some(value) => Ok(value.at(lock)),
                    None => match lazy::start(program, object, *field) {
                        Ok(called) => {
                            push(program, &mut frames, called)?;
                            continue;
                        }
                        Err(reason) => Err(reason),
                    },
                }
            }
            InstrKind::SetField {
                object,
                field,
                value,
                ..
            } => {
                let value = vars[*value].clone();
                let (place, object) = (&vars[*object], vars[*object].as_object());
                match place.lock() {
                    Some(lock) => Err(lock.message(program, object.class, *field)),
                    None => {
                        object.set(*field, value.clone());
                        Ok(value)
                    }
                }
            }
            InstrKind::NotNil {
                value,
                name,
                receiver,
            } => match (&vars[*value], receiver) {
                (Value::Nil, Some(object)) if keeps_nil(program, &vars[*object], name) => {
                    Ok(Value::Nil)
                }
                (Value::Nil, _) => Err(format!("`{name}` вместо значения получил `nil`")),
                (value, _) => Ok(value.clone()),
            },
            InstrKind::Puts(text) => {
                writeln!(output.out, "{}", text.map_or("", |id| vars[id].as_str()))?;
                Ok(Value::Nil)
            }
            InstrKind::Dbg { expr, text } => {
                output.dbg(instr.span, *expr, vars[*text].as_str())?;
                Ok(Value::Nil)
            }
            InstrKind::Gets => {
                // Иначе вопрос появился бы после ответа. На каждой строке сбрасывать дорого.
                if input.may_wait() {
                    output.out.flush()?;
                }
                input.line()
            }
            InstrKind::Raised(value) => match vars[*value].inner() {
                Value::Error(error) if error.place.is_none() => {
                    Ok(Raised::value(error.object.clone(), Some(instr.span)))
                }
                Value::Error(error) => Ok(Value::Error(error.clone())),
                other => {
                    let ty = other.type_name();
                    Err(format!("после `raise` нужна ошибка, а это `{ty}`"))
                }
            },
            InstrKind::Assert { value, .. } if vars[*value].truth() => Ok(Value::Nil),
            InstrKind::Assert { value, compared } => {
                let (op, values) = match *compared {
                    Some((op, left, right)) => (Some(op), vec![left, right]),
                    None => (None, vec![*value]),
                };
                let failed = Failed::new(instr.span, op, frame.all(&values));
                // Место для него есть всегда: иначе вместо `assert` сказали бы о рекурсии.
                frames.push(Frame::steps(Steps::Assert(failed)));
                continue;
            }
            InstrKind::NoError { expected, raised } => {
                let raised = raised.map(|error| &vars[error]);
                let message = no_error(program, output.sources, instr.span, expected, raised);
                let span = instr.span;
                leave(program, &mut frames, Exit::Panic(Error { span, message }))?;
                continue;
            }
            InstrKind::Panic(text) => Err(vars[*text].as_str().into()),
            InstrKind::Exit(code) => match vars[*code].inner() {
                Value::Int(code) => {
                    // Система хранит только младшие 8 бит.
                    let exit = Exit::Quit {
                        code: *code as u8,
                        span: instr.span,
                    };
                    leave(program, &mut frames, exit)?;
                    continue;
                }
                other => {
                    let ty = other.type_name();
                    Err(format!("код в `exit` это `Int`, а здесь `{ty}`"))
                }
            },
            InstrKind::Place(_) => unreachable!("внутри `Place` обычное чтение"),
            InstrKind::Same(left, right) => {
                let same = equal::same(&vars[*left], &vars[*right]);
                Ok(Value::Bool(same))
            }
            InstrKind::PlainHash(value) => Ok(hash::plain(&vars[*value])),
            InstrKind::Text(_)
            | InstrKind::Shown(_)
            | InstrKind::Plain(_)
            | InstrKind::Hash(_)
            | InstrKind::NewHash(_)
            | InstrKind::NewSet(_)
            | InstrKind::SetFrom(_)
            | InstrKind::Binary { .. }
            | InstrKind::Index { .. }
            | InstrKind::SetIndex { .. }
            | InstrKind::SetName { .. }
            | InstrKind::Member { .. }
            | InstrKind::Spread(_)
            | InstrKind::Method { .. } => match call(program, &frames, kind, place) {
                Ok(Called::Value(value)) => Ok(value),
                Ok(Called::Frame(mut called)) => {
                    called.target = instr.target;
                    push(program, &mut frames, *called)?;
                    continue;
                }
                Err(reason) => Err(reason),
            },
            InstrKind::Call { func, args, block } => {
                let mut called = Frame::new(program, *func, frame.all(args), instr.target);
                let block = block.as_ref().map(|block| passed(&frames, top, block));
                match block.transpose().and_then(|b| accept(program, *func, b)) {
                    Ok(block) => {
                        called.passed = block;
                        push(program, &mut frames, called)?;
                        continue;
                    }
                    Err(reason) => Err(reason),
                }
            }
            InstrKind::CallBlock {
                level,
                args,
                written,
            } => match call_block(program, &frames, *level, frame.all(args), written) {
                Ok(mut called) => {
                    called.target = instr.target;
                    push(program, &mut frames, called)?;
                    continue;
                }
                Err(reason) => Err(reason),
            },
        };
        match value {
            Ok(value) => frames[top].vars[instr.target] = value,
            Err(reason) => {
                let exit = panic(program, &frames, reason);
                leave(program, &mut frames, exit)?;
            }
        }
    }
}

/// Выход, который прерывает вызовы или проходит через `finally`.
enum Exit {
    /// Переход в блок того же вызова.
    Jump(BlockId),
    /// Конец тела `finally`: дальше идёт выход, который ждал.
    Resume,
    /// `break` и `return` из блока языка, `return` через `finally`: `value` становится
    /// результатом вызова с номером `last`, он прерывается последним.
    Result {
        last: usize,
        value: Value,
    },
    /// Ошибка программы.
    Raise(Value),
    Panic(Error),
    /// `exit` с этим кодом.
    Quit {
        code: u8,
        span: Span,
    },
}

/// Код программы прервал показ значений: проверка всё равно не прошла.
fn broken_assert(program: &Program, failed: &Failed, exit: &Exit) -> Exit {
    let reason = match exit {
        Exit::Panic(error) => error.message.clone(),
        Exit::Quit { code, .. } => format!("сработал `exit {code}`"),
        Exit::Raise(Value::Error(error)) => error.title(program),
        Exit::Raise(_) | Exit::Result { .. } | Exit::Jump(_) | Exit::Resume => {
            unreachable!("из своего вызова выходят только `panic`, `exit` и ошибка")
        }
    };
    Exit::Panic(failed.broken(&reason))
}

/// Снимает вызовы по одному, пока выход не дойдёт до места или его не перехватит область.
/// После этого программа идёт дальше с верхнего вызова. `Err` это конец программы.
fn leave(program: &Program, frames: &mut Vec<Frame>, mut exit: Exit) -> Result<(), Stop> {
    while let Some(frame) = frames.last_mut() {
        let Some(further) = frame.catch(program, exit) else {
            return Ok(());
        };
        exit = match (further, &frame.pending) {
            (Exit::Raise(Value::Error(error)), Some(pending)) => {
                Exit::Panic(pending.escaped(program, &error))
            }
            (further, _) => further,
        };
        let (target, discard) = (frame.target, frame.discard);
        // Вместе с вызовом заканчиваются его обходы, поиск ключа и вычисление `lazy`.
        frames.pop();
        if let Exit::Result { last, value } = &exit
            && *last == frames.len()
        {
            let caller = frames.last_mut();
            let caller = caller.expect("блок написан внутри вызова, который кто-то вызвал");
            caller.vars[target] = if discard { Value::Nil } else { value.clone() };
            return Ok(());
        }
    }
    Err(match exit {
        Exit::Panic(error) => Stop::Panic(error),
        Exit::Quit { code, span } => Stop::Exit { code, span },
        Exit::Raise(Value::Error(error)) => Stop::Raised(Error {
            span: error.place.expect("место записал `raise`"),
            message: error.title(program),
        }),
        Exit::Raise(_) => unreachable!("бросают только ошибку: `Raised` уже проверил"),
        Exit::Result { .. } => unreachable!("вызов, который прерывают, есть в стеке"),
        Exit::Jump(_) | Exit::Resume => unreachable!("они не выходят из своего вызова"),
    })
}

/// Вызов, который даст значение константе, или текст `panic`.
#[cold]
fn start_constant(
    program: &Program,
    frames: &[Frame],
    sources: &Sources,
    id: ConstId,
    span: Span,
) -> Result<Frame, String> {
    let computing = frames.iter().filter_map(|frame| match &frame.pending {
        Some(pending) => match **pending {
            Pending::Constant(id) => Some(id),
            Pending::Field(_) => None,
        },
        None => None,
    });
    lazy::start_constant(program, sources, id, span, computing)
}

/// Само чтение и нужно ли от него место, а не значение.
fn as_read(kind: &InstrKind) -> (&InstrKind, bool) {
    match kind {
        InstrKind::Place(read) => (read, true),
        _ => (kind, false),
    }
}

/// То, что прочитали: копия для нового места или само место.
pub fn read(value: Value, place: bool, lock: Option<Lock>) -> ops::Outcome {
    if place {
        Ok(value.at(lock))
    } else {
        value.copy()
    }
}

/// Инструкции, которым может понадобиться код программы.
fn call(
    program: &Program,
    frames: &[Frame],
    kind: &InstrKind,
    place: bool,
) -> Result<Called, String> {
    let top = frames.len() - 1;
    let frame = &frames[top];
    let class = program.functions[frame.func].class;
    match kind {
        InstrKind::Text(value) => text(program, &frame.vars[*value]),
        InstrKind::Shown(value) => shown(program, &frame.vars[*value]),
        InstrKind::Plain(value) => plain(program, &frame.vars[*value]),
        InstrKind::Hash(value) => hash::hash(program, &frame.vars[*value]),
        InstrKind::NewHash(pairs) => {
            let pairs = pairs.iter().map(|(key, value)| {
                let (key, value) = (&frame.vars[*key], &frame.vars[*value]);
                (key.clone(), value.clone())
            });
            keys::build(program, Kind::Hash, pairs.collect())
        }
        InstrKind::NewSet(items) => new_set(program, frame.all(items)),
        InstrKind::SetFrom(array) => match &frame.vars[*array] {
            Value::Array(array) => new_set(program, array.items.take()),
            _ => unreachable!("элементы для `Set` уже собраны в массив"),
        },
        InstrKind::Binary {
            op,
            left,
            right,
            literal,
        } => {
            let (left, right) = (&frame.vars[*left], &frame.vars[*right]);
            binary(program, *op, left, right, *literal)
        }
        InstrKind::Index {
            target,
            args,
            written,
        } => {
            let target = &frame.vars[*target];
            index(program, target, frame.all(args), written, place)
        }
        InstrKind::SetIndex {
            target,
            args,
            written,
        } => set_index(program, &frame.vars[*target], frame.all(args), written),
        InstrKind::Member { object, name, path } => {
            member(program, &frame.vars[*object], name, path, class)
        }
        InstrKind::SetName {
            object,
            name,
            value,
            literal,
        } => {
            let value = &frame.vars[*value];
            set_name(program, &frame.vars[*object], name, value, *literal, class)
        }
        InstrKind::Method {
            receiver,
            name,
            bang,
            args,
            written,
            block,
        } => {
            let block = block.as_ref().map(|block| passed(frames, top, block));
            let method = MethodCall {
                receiver: &frame.vars[*receiver],
                name,
                bang: *bang,
                args: frame.all(args),
                written,
                block: block.transpose()?,
                class,
            };
            method.call(program)
        }
        InstrKind::Spread(spread) => spread_call(program, frames, spread),
        _ => unreachable!("остальные инструкции выполняет `execute`"),
    }
}

/// `block.call(...)`: блок, переданный функции на `level` блоков языка выше.
fn call_block(
    program: &Program,
    frames: &[Frame],
    level: usize,
    args: Vec<Value>,
    written: &Written,
) -> Result<Frame, String> {
    let owner = home(frames, frames.len() - 1, level);
    let passed = frames[owner].passed.as_ref();
    let passed = passed.expect("блок передали: это проверено");
    if let Err(reason) = check_count(program, passed.func(), passed.what(), args.len()) {
        return Err(reason + &unpack_hint(program, passed, &args));
    }
    let mut called = match &passed.code {
        PassedCode::Block { func, home } => {
            let mut called = Frame::new(program, *func, args, 0);
            called.home = Some(*home);
            called
        }
        PassedCode::Lambda(lambda) => Frame::lambda(program, lambda, args, written, 0)?,
    };
    called.discard = passed.discard;
    Ok(called)
}

/// Вызов, где есть `*items`.
fn spread_call(program: &Program, frames: &[Frame], spread: &Spread) -> Result<Called, String> {
    let top = frames.len() - 1;
    let frame = &frames[top];
    let (args, written) = spread::unfold(&frame.vars, spread)?;
    let block = spread.block.as_ref();
    let block = block.map(|block| passed(frames, top, block)).transpose()?;
    match &spread.call {
        SpreadCall::Function {
            func,
            name,
            object,
            params,
        } => {
            let rest = arrange(program, params, &format!("`{name}`"), args, &written)?;
            let steps = Steps::Method {
                func: *func,
                ready: object.iter().map(|id| frame.vars[*id].clone()).collect(),
                rest,
                passed: accept(program, *func, block)?,
                waits: false,
            };
            Ok(Called::Frame(Box::new(Frame::steps(steps))))
        }
        SpreadCall::Method {
            receiver,
            name,
            bang,
        } => {
            let method = MethodCall {
                receiver: &frame.vars[*receiver],
                name,
                bang: *bang,
                args,
                written: &written,
                block,
                class: program.functions[frame.func].class,
            };
            method.call(program)
        }
        SpreadCall::Block { level } => {
            let called = call_block(program, frames, *level, args, &written)?;
            Ok(Called::Frame(Box::new(called)))
        }
        SpreadCall::Array => Ok(Called::Value(Value::array(args))),
    }
}

/// Вызов метода, где всё уже вычислено.
pub struct MethodCall<'a> {
    pub receiver: &'a Value,
    /// Без `!`.
    pub name: &'a str,
    /// Стоит ли после имени `!`.
    pub bang: bool,
    pub args: Vec<Value>,
    pub written: &'a Written,
    pub block: Option<Passed>,
    /// Класс, в тексте которого написан вызов.
    pub class: Option<ClassId>,
}

/// Инструкция либо сразу даёт результат, либо надо выполнить код программы.
pub enum Called {
    Value(Value),
    /// Куда записать результат, решает тот, кто вызвал.
    Frame(Box<Frame>),
}

/// Что служебному вызову делать дальше.
pub enum Step {
    /// Выполнить этот вызов и вернуться.
    Call(Box<Frame>),
    /// Выполнить этот вызов вместо себя.
    Last(Box<Frame>),
    Done(Value),
    /// Остановить программу: это бывает только у `assert`.
    Fail(Error),
}

impl MethodCall<'_> {
    pub fn call(self, program: &Program) -> Result<Called, String> {
        let name = self.name;
        if let Some(object) = self.receiver.object() {
            return call_method(program, object, self);
        }
        let receiver = self.receiver.inner();
        if self.bang {
            check_bang(receiver, name)?;
        }
        if let (Value::Lambda(lambda), "call") = (receiver, name) {
            if !self.written.labels.is_empty() {
                return Err("у `call` нет именованных аргументов".into());
            }
            if self.block.is_some() {
                return Err(no_block(name));
            }
            check_count(program, lambda.func, "лямбды", self.args.len())?;
            let called = Frame::lambda(program, lambda, self.args, self.written, 0)?;
            return Ok(Called::Frame(Box::new(called)));
        }
        if let Some(func) = block_function(receiver, name) {
            if !self.args.is_empty() {
                return Err(no_args(name));
            }
            let Some(block) = self.block else {
                return Err(needs_block(name));
            };
            let hint = items_hint(program, &block, receiver);
            let block = accept(program, func, Some(block)).map_err(|reason| reason + &hint)?;
            let called = Frame::new(program, func, vec![receiver.clone()], 0).with_block(block);
            return Ok(Called::Frame(Box::new(called)));
        }
        if name == "to_s" {
            return self.into_text(program);
        }
        if name == "hash" {
            return self.into_hash(program);
        }
        if let (Value::Array(array), "include?", [wanted]) = (receiver, name, &self.args[..]) {
            if self.block.is_some() {
                return Err(no_block(name));
            }
            return equal::include(program, array, wanted);
        }
        if let (Value::Hash(table) | Value::Set(table), [key]) = (receiver, &self.args[..])
            && let Some(action) = keys::method(table.kind, name)
        {
            if self.block.is_some() {
                return Err(no_block(name));
            }
            return keys::start(program, table, key.clone(), action);
        }
        let value = ops::method(receiver, name, &self.args)?;
        if self.block.is_some() {
            return Err(no_block(name));
        }
        Ok(Called::Value(value))
    }

    /// `bang` это что `!` может сделать у найденного метода или поля.
    pub fn check_bang(&self, bang: Bang) -> Result<(), String> {
        if self.bang {
            bang.check(self.name)?;
        }
        Ok(())
    }

    pub fn into_text(self, program: &Program) -> Result<Called, String> {
        self.check_empty()?;
        text(program, self.receiver)
    }

    pub fn into_hash(self, program: &Program) -> Result<Called, String> {
        self.check_empty()?;
        hash::hash(program, self.receiver)
    }

    /// У метода нет ни аргументов, ни блока.
    fn check_empty(&self) -> Result<(), String> {
        if !self.args.is_empty() {
            return Err(no_args(self.name));
        }
        if self.block.is_some() {
            return Err(no_block(self.name));
        }
        Ok(())
    }
}

/// Меняет ли что-то `!` у встроенного метода. О методе, которого нет, скажет сам вызов.
fn check_bang(receiver: &Value, name: &str) -> Result<(), String> {
    if let (Value::Lambda(_), "call") = (receiver, name) {
        return Err(Bang::after_call("f.call(...)"));
    }
    let bang = match (receiver, name) {
        (Value::Array(_), "first" | "last")
        | (Value::Str(_), "to_i" | "to_f")
        | (Value::Hash(_), "delete") => Bang::Optional,
        _ => Bang::Useless,
    };
    let known = matches!(name, "to_s" | "hash")
        || block_function(receiver, name).is_some()
        || ops::methods(receiver).contains(&name);
    if known { bang.check(name) } else { Ok(()) }
}

/// Может ли метод объекта, который вызвали как `written`, вернуть `nil` и с `!`.
fn keeps_nil(program: &Program, receiver: &Value, written: &str) -> bool {
    let Some(object) = receiver.object() else {
        return false;
    };
    let name = written
        .strip_suffix('!')
        .expect("здесь только вызовы с `!`");
    let method = program.classes[object.class].method(name);
    method.is_some_and(|method| method.bang.keeps_nil())
}

fn no_args(name: &str) -> String {
    format!("у метода `{name}` нет аргументов")
}

pub fn needs_block(name: &str) -> String {
    format!("методу `{name}` нужен блок")
}

pub fn no_block(name: &str) -> String {
    format!("метод `{name}` блок не принимает")
}

/// Блок или лямбда, которую передают из вызова `top`.
fn passed(frames: &[Frame], top: usize, block: &BlockSource) -> Result<Passed, String> {
    match block {
        BlockSource::Code(func) => {
            let (func, home) = (*func, top);
            let code = PassedCode::Block { func, home };
            let discard = false;
            Ok(Passed { code, discard })
        }
        BlockSource::Value { value, discard } => match &frames[top].vars[*value] {
            Value::Lambda(lambda) => Ok(Passed {
                code: PassedCode::Lambda(lambda.clone()),
                discard: *discard,
            }),
            other => {
                let ty = other.type_name();
                Err(format!("после `&` нужна лямбда, а это `{ty}`"))
            }
        },
        // Место, где написан блок, не меняется, поэтому `break` прервёт первую функцию.
        BlockSource::Own { level, discard } => {
            let own = frames[home(frames, top, *level)].passed.clone();
            let mut own = own.expect("блок передали: это проверено");
            own.discard |= discard;
            Ok(own)
        }
    }
}

/// Подходит ли блок функции `func` по числу параметров.
pub fn accept(
    program: &Program,
    func: FuncId,
    block: Option<Passed>,
) -> Result<Option<Passed>, String> {
    let function = &program.functions[func];
    if let (Some(block), Some(need)) = (&block, function.block_params) {
        let given = program.functions[block.func()].params;
        if need != given {
            let (what, name) = (block.what(), &function.name);
            let need = match need {
                0 => "не должно быть параметров".into(),
                1 => "должен быть один параметр".into(),
                _ => format!("должно быть параметров {need}"),
            };
            return Err(format!("у {what} для `{name}` {need}, а здесь {given}"));
        }
    }
    Ok(block)
}

/// Проверяет число аргументов в вызове блока или лямбды.
fn check_count(program: &Program, func: FuncId, what: &str, given: usize) -> Result<(), String> {
    let need = program.functions[func].params;
    if need == given {
        return Ok(());
    }
    Err(format!(
        "у {what} параметров {need}, а передали аргументов {given}"
    ))
}

/// Совет, когда в блок пришёл один кортеж, а параметров столько, сколько в нём частей.
fn unpack_hint(program: &Program, passed: &Passed, args: &[Value]) -> String {
    let function = &program.functions[passed.func()];
    match (&passed.code, args) {
        (PassedCode::Block { .. }, [Value::Tuple(tuple)])
            if tuple.parts.len() == function.params =>
        {
            let params = function.vars[..function.params].iter();
            let names: Vec<&str> = params
                .map(|var| var.name.as_deref().unwrap_or("_"))
                .collect();
            format!(". Кортеж разбирают в скобках: `|({})|`", names.join(", "))
        }
        _ => String::new(),
    }
}

/// Совет для блока, который получит элементы этой коллекции. Есть ли там кортежи, судим по
/// первому.
fn items_hint(program: &Program, passed: &Passed, items: &Value) -> String {
    let first = match items {
        Value::Array(array) => array.items.borrow().first().cloned(),
        Value::Set(table) => table.sample(),
        Value::Hash(_) => return ". `Hash` даёт ключ и значение: `|key, value|`".into(),
        _ => None,
    };
    first.map_or(String::new(), |first| {
        unpack_hint(program, passed, &[first])
    })
}

fn new_set(program: &Program, items: Vec<Value>) -> Result<Called, String> {
    let pairs = items.into_iter().map(|item| (item, Value::Nil));
    keys::build(program, Kind::Set, pairs.collect())
}

/// Готовая функция для метода коллекции с блоком.
fn block_function(receiver: &Value, name: &str) -> Option<FuncId> {
    match (receiver, name) {
        (Value::Array(_) | Value::Set(_) | Value::Range(_), "each") => Some(Program::EACH),
        (Value::Hash(_), "each") => Some(Program::EACH_PAIR),
        (Value::Array(_) | Value::Range(_), "map") => Some(Program::MAP),
        (Value::Array(_) | Value::Range(_), "select") => Some(Program::SELECT),
        _ => None,
    }
}

/// Номер вызова на `level` блоков языка выше.
fn home(frames: &[Frame], from: usize, level: usize) -> usize {
    (0..level).fold(from, |frame, _| {
        frames[frame].home.expect("над блоком языка есть функция")
    })
}

/// Начинает вызов. Если он не помещается, это `panic`.
fn push(program: &Program, frames: &mut Vec<Frame>, called: Frame) -> Result<(), Stop> {
    if frames.len() > MAX_CALLS {
        let exit = panic(program, frames, "слишком глубокая рекурсия".into());
        return leave(program, frames, exit);
    }
    frames.push(called);
    Ok(())
}

/// Место это инструкция, которая сейчас выполняется. У готовых функций места в файле нет,
/// поэтому для них берём место вызова. У служебных вызовов тоже.
fn panic(program: &Program, frames: &[Frame], reason: String) -> Exit {
    let mut frames = frames.iter().rev();
    let frame = frames
        .find(|frame| frame.steps.is_none() && !Program::is_builtin(frame.func))
        .expect("первый вызов это код из файла");
    let block = &program.functions[frame.func].blocks[frame.block];
    let span = block.instrs[frame.next - 1].span;
    let message = format!("panic: {reason}");
    Exit::Panic(Error { span, message })
}
