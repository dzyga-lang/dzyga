use std::io::{self, Write};
use std::rc::Rc;

use dzyga_ir::{BlockId, BlockSource, End, FuncId, InstrKind, Program, VarId, Written};
use dzyga_syntax::Error;

use crate::ops;
use crate::value::{Lambda, Value, Walk};

/// Сколько вызовов может быть друг в друге.
const MAX_CALLS: usize = 10_000;

/// Почему программа остановилась раньше конца.
#[derive(Debug)]
pub enum Stop {
    Panic(Error),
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
struct Passed {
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
struct Frame {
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
    /// Массивы, которые этот вызов сейчас обходит.
    walks: Vec<Walk>,
}

impl Frame {
    fn new(program: &Program, func: FuncId, mut args: Vec<Value>, target: VarId) -> Self {
        args.resize(program.functions[func].vars.len(), Value::Nil);
        Self {
            func,
            vars: args,
            block: 0,
            next: 0,
            target,
            passed: None,
            home: None,
            discard: false,
            walks: Vec::new(),
        }
    }

    /// Вызов лямбды. Число аргументов уже проверили.
    fn lambda(
        program: &Program,
        lambda: &Lambda,
        mut args: Vec<Value>,
        written: &Written,
        target: VarId,
    ) -> Self {
        for i in &program.functions[lambda.func].float_params {
            if written.ints.contains(i) {
                args[*i] = ops::exact_float(&args[*i]);
            }
        }
        let vars = lambda.cells.iter().cloned().chain(args).collect();
        Self::new(program, lambda.func, vars, target)
    }

    fn all(&self, ids: &[VarId]) -> Vec<Value> {
        ids.iter().map(|id| self.vars[*id].clone()).collect()
    }
}

/// Выполняет программу. Вывод сбрасывает перед выходом, в том числе при `panic`.
pub fn run(program: &Program, out: &mut dyn Write) -> Result<(), Stop> {
    let result = execute(program, out);
    let flushed = out.flush();
    result?;
    Ok(flushed?)
}

fn execute(program: &Program, out: &mut dyn Write) -> Result<(), Stop> {
    let mut constants: Vec<Option<Value>> = vec![None; program.constants.len()];
    // Свой стек вместо стека Rust: глубокая рекурсия не роняет процесс.
    let mut frames = vec![Frame::new(program, Program::MAIN, Vec::new(), 0)];
    loop {
        let top = frames.len() - 1;
        let frame = &mut frames[top];
        let block = &program.functions[frame.func].blocks[frame.block];
        let Some(instr) = block.instrs.get(frame.next) else {
            // Сколько вызовов останется, куда записать результат и сам результат.
            let (left, target, value) = match &block.end {
                End::Jump(to) => {
                    frame.block = *to;
                    frame.next = 0;
                    continue;
                }
                End::Branch { condition, yes, no } => {
                    let truth = frame.vars[*condition].truth();
                    frame.block = if truth { *yes } else { *no };
                    frame.next = 0;
                    continue;
                }
                End::Return(value) => (top, frame.target, frame.vars[*value].clone()),
                End::Break(value) => {
                    let value = frame.vars[*value].clone();
                    let home = frame.home.expect("`break` бывает только в блоке");
                    // Сразу над местом, где написан блок, стоит вызов, которому его передали.
                    (home + 1, frames[home + 1].target, value)
                }
                End::ReturnOuter(value) => {
                    let value = frame.vars[*value].clone();
                    let mut function = top;
                    while let Some(home) = frames[function].home {
                        function = home;
                    }
                    (function, frames[function].target, value)
                }
            };
            // Для `break` это вызов, которому передали блок, у него `discard` не бывает.
            let value = if frames[left].discard {
                Value::Nil
            } else {
                value
            };
            frames.truncate(left);
            let Some(caller) = frames.last_mut() else {
                return Ok(());
            };
            caller.vars[target] = value;
            continue;
        };
        frame.next += 1;

        let frame = &frames[top];
        let vars = &frame.vars;
        let value = match &instr.kind {
            InstrKind::Nil => Ok(Value::Nil),
            InstrKind::Bool(value) => Ok(Value::Bool(*value)),
            InstrKind::Int(value) => Ok(Value::Int(*value)),
            InstrKind::Float(value) => Ok(Value::Float(*value)),
            InstrKind::Symbol(name) => Ok(Value::Symbol(name.clone())),
            InstrKind::Str(text) => Ok(Value::Str(text.clone())),
            InstrKind::Copy(from) => Ok(vars[*from].clone()),
            InstrKind::Outer(from) => {
                let owner = home(&frames, top, from.level);
                Ok(frames[owner].vars[from.var].clone())
            }
            InstrKind::SetOuter(to, value) => {
                let value = vars[*value].clone();
                let owner = home(&frames, top, to.level);
                frames[owner].vars[to.var] = value.clone();
                Ok(value)
            }
            InstrKind::NewCell(value) => Ok(Value::cell(vars[*value].clone())),
            InstrKind::Load(cell) => Ok(vars[*cell].as_cell().get()),
            InstrKind::Store { cell, value } => {
                let value = vars[*value].clone();
                vars[*cell].as_cell().set(value.clone());
                Ok(value)
            }
            InstrKind::Lambda { func, cells } => {
                let (func, cells) = (*func, frame.all(cells));
                Ok(Value::Lambda(Rc::new(Lambda { func, cells })))
            }
            InstrKind::Const(id) => constants[*id].clone().ok_or_else(|| {
                let name = &program.constants[*id];
                format!("константа `{name}` ещё не получила значение")
            }),
            InstrKind::SetConst(id, value) => {
                constants[*id] = Some(vars[*value].clone());
                Ok(vars[*value].clone())
            }
            InstrKind::Unary(op, value) => ops::unary(*op, &vars[*value]),
            InstrKind::Binary(op, left, right) => ops::binary(*op, &vars[*left], &vars[*right]),
            InstrKind::Concat(parts) => {
                let parts = parts.iter().map(|id| vars[*id].text());
                let text: Result<String, String> = parts.collect();
                text.map(|text| Value::Str(text.into()))
            }
            InstrKind::Bound(value) => ops::bound(&vars[*value]),
            InstrKind::Array(items) => Ok(Value::array(frame.all(items))),
            InstrKind::Index { target, args } => ops::index(&vars[*target], &frame.all(args)),
            InstrKind::SetIndex {
                target,
                args,
                value,
            } => ops::set_index(&vars[*target], &frame.all(args), &vars[*value]),
            InstrKind::Walk(array) => match ops::walked(&vars[*array]) {
                Ok(array) => {
                    let (walk, size) = (Walk::new(array), ops::walked_size(array));
                    frames[top].walks.push(walk);
                    Ok(size)
                }
                Err(reason) => Err(reason),
            },
            InstrKind::EndWalk => {
                frames[top].walks.pop();
                Ok(Value::Nil)
            }
            InstrKind::Puts(args) => {
                let mut result = Ok(Value::Nil);
                for id in args {
                    match vars[*id].text() {
                        Ok(text) => writeln!(out, "{text}")?,
                        Err(reason) => {
                            result = Err(reason);
                            break;
                        }
                    }
                }
                if args.is_empty() {
                    writeln!(out)?;
                }
                result
            }
            InstrKind::Panic(text) => Err(vars[*text].text().unwrap_or_else(|reason| reason)),
            InstrKind::Method {
                receiver,
                name,
                args,
                written,
                block,
            } => {
                let receiver = &vars[*receiver];
                let args = frame.all(args);
                let method = Method {
                    receiver,
                    name,
                    args,
                    written,
                };
                let block = block.as_ref().map(|block| passed(&frames, top, block));
                match block.transpose().and_then(|b| method.call(program, b)) {
                    Ok(Called::Value(value)) => Ok(value),
                    Ok(Called::Frame(mut called)) => {
                        called.target = instr.target;
                        push(program, &mut frames, *called)?;
                        continue;
                    }
                    Err(reason) => Err(reason),
                }
            }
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
            } => {
                let owner = home(&frames, top, *level);
                let passed = frames[owner].passed.as_ref();
                let passed = passed.expect("блок передали: это проверено");
                match check_count(program, passed.func(), passed.what(), args.len()) {
                    Ok(()) => {
                        let args = frame.all(args);
                        let mut called = match &passed.code {
                            PassedCode::Block { func, home } => {
                                let mut called = Frame::new(program, *func, args, instr.target);
                                called.home = Some(*home);
                                called
                            }
                            PassedCode::Lambda(lambda) => {
                                Frame::lambda(program, lambda, args, written, instr.target)
                            }
                        };
                        called.discard = passed.discard;
                        push(program, &mut frames, called)?;
                        continue;
                    }
                    Err(reason) => Err(reason),
                }
            }
        };
        match value {
            Ok(value) => frames[top].vars[instr.target] = value,
            Err(reason) => return Err(panic(program, &frames, reason)),
        }
    }
}

/// Вызов метода, где всё уже вычислено.
struct Method<'a> {
    receiver: &'a Value,
    name: &'a str,
    args: Vec<Value>,
    written: &'a Written,
}

/// Метод либо сразу даёт результат, либо его надо выполнить.
enum Called {
    Value(Value),
    /// Куда записать результат, решает тот, кто вызвал.
    Frame(Box<Frame>),
}

impl Method<'_> {
    fn call(self, program: &Program, block: Option<Passed>) -> Result<Called, String> {
        let name = self.name;
        if let (Value::Lambda(lambda), "call") = (self.receiver, name) {
            if self.written.label.is_some() {
                return Err("у `call` нет именованных аргументов".into());
            }
            if block.is_some() {
                return Err(no_block(name));
            }
            check_count(program, lambda.func, "лямбды", self.args.len())?;
            let called = Frame::lambda(program, lambda, self.args, self.written, 0);
            return Ok(Called::Frame(Box::new(called)));
        }
        if let Some(func) = array_function(self.receiver, name) {
            if !self.args.is_empty() {
                return Err(format!("у метода `{name}` нет аргументов"));
            }
            if block.is_none() {
                return Err(format!("методу `{name}` нужен блок"));
            }
            let mut called = Frame::new(program, func, vec![self.receiver.clone()], 0);
            called.passed = accept(program, func, block)?;
            return Ok(Called::Frame(Box::new(called)));
        }
        let value = ops::method(self.receiver, name, &self.args)?;
        if block.is_some() {
            return Err(no_block(name));
        }
        Ok(Called::Value(value))
    }
}

fn no_block(name: &str) -> String {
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
fn accept(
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

/// Готовая функция для метода массива с блоком.
fn array_function(receiver: &Value, name: &str) -> Option<FuncId> {
    match (receiver, name) {
        (Value::Array(_), "each") => Some(Program::EACH),
        (Value::Array(_), "map") => Some(Program::MAP),
        (Value::Array(_), "select") => Some(Program::SELECT),
        _ => None,
    }
}

/// Номер вызова на `level` блоков языка выше.
fn home(frames: &[Frame], from: usize, level: usize) -> usize {
    (0..level).fold(from, |frame, _| {
        frames[frame].home.expect("над блоком языка есть функция")
    })
}

fn push(program: &Program, frames: &mut Vec<Frame>, called: Frame) -> Result<(), Stop> {
    if frames.len() > MAX_CALLS {
        return Err(panic(program, frames, "слишком глубокая рекурсия".into()));
    }
    frames.push(called);
    Ok(())
}

/// Место это инструкция, которая сейчас выполняется. У готовых функций места в файле нет,
/// поэтому для них берём место вызова.
fn panic(program: &Program, frames: &[Frame], reason: String) -> Stop {
    let mut frames = frames.iter().rev();
    let frame = frames
        .find(|frame| !Program::is_builtin(frame.func))
        .expect("первый вызов это команды файла");
    let block = &program.functions[frame.func].blocks[frame.block];
    let span = block.instrs[frame.next - 1].span;
    let message = format!("panic: {reason}");
    Stop::Panic(Error { span, message })
}
