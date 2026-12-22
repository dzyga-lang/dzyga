use std::io::{self, Write};

use dzyga_ir::{BlockId, End, FuncId, InstrKind, Program, VarId};
use dzyga_syntax::Error;

use crate::ops;
use crate::value::{Value, Walk};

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

/// Блок языка, переданный в вызов.
#[derive(Clone, Copy)]
struct Passed {
    func: FuncId,
    /// Номер вызова в стеке, внутри которого блок написан. Блок не живёт дольше него.
    home: usize,
}

/// Вызов функции или блока, который сейчас выполняется.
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
            walks: Vec::new(),
        }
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
                block,
            } => {
                let receiver = &vars[*receiver];
                let args = frame.all(args);
                match array_function(receiver, name) {
                    Some(func) => {
                        let params = block.map(|id| program.functions[id].params);
                        match ops::check_block_method(name, args.len(), params) {
                            Ok(()) => {
                                let args = vec![receiver.clone()];
                                let mut called = Frame::new(program, func, args, instr.target);
                                called.passed = block.map(|func| Passed { func, home: top });
                                push(program, &mut frames, called)?;
                                continue;
                            }
                            Err(reason) => Err(reason),
                        }
                    }
                    None => match ops::method(receiver, name, &args) {
                        Ok(_) if block.is_some() => {
                            Err(format!("метод `{name}` блок не принимает"))
                        }
                        result => result,
                    },
                }
            }
            InstrKind::Call { func, args, block } => {
                let mut called = Frame::new(program, *func, frame.all(args), instr.target);
                called.passed = block.map(|func| Passed { func, home: top });
                push(program, &mut frames, called)?;
                continue;
            }
            InstrKind::CallBlock { level, args } => {
                let owner = home(&frames, top, *level);
                let passed = frames[owner].passed.expect("блок передали: это проверено");
                let need = program.functions[passed.func].params;
                if need == args.len() {
                    let args = frame.all(args);
                    let mut called = Frame::new(program, passed.func, args, instr.target);
                    called.home = Some(passed.home);
                    push(program, &mut frames, called)?;
                    continue;
                }
                let given = args.len();
                Err(format!(
                    "у блока параметров {need}, а передали аргументов {given}"
                ))
            }
        };
        match value {
            Ok(value) => frames[top].vars[instr.target] = value,
            Err(reason) => return Err(panic(program, &frames, reason)),
        }
    }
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
