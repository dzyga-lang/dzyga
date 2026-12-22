use std::io::{self, Write};

use dzyga_ir::{BlockId, End, FuncId, InstrKind, Program, VarId};
use dzyga_syntax::{Error, Span};

use crate::ops;
use crate::value::Value;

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

/// Вызов функции, который сейчас выполняется.
struct Frame {
    func: FuncId,
    vars: Vec<Value>,
    block: BlockId,
    /// Следующая инструкция блока.
    next: usize,
    /// Куда вызвавшая функция запишет результат.
    target: VarId,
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
    let mut callers: Vec<Frame> = Vec::new();
    let mut frame = Frame::new(program, Program::MAIN, Vec::new(), 0);
    loop {
        let block = &program.functions[frame.func].blocks[frame.block];
        let Some(instr) = block.instrs.get(frame.next) else {
            match &block.end {
                End::Jump(to) => frame.block = *to,
                End::Branch { condition, yes, no } => {
                    let truth = frame.vars[*condition].truth();
                    frame.block = if truth { *yes } else { *no };
                }
                End::Return(value) => {
                    let value = frame.vars[*value].clone();
                    let Some(caller) = callers.pop() else {
                        return Ok(());
                    };
                    let target = frame.target;
                    frame = caller;
                    frame.vars[target] = value;
                    continue;
                }
            }
            frame.next = 0;
            continue;
        };
        frame.next += 1;

        let vars = &frame.vars;
        let value = match &instr.kind {
            InstrKind::Nil => Ok(Value::Nil),
            InstrKind::Bool(value) => Ok(Value::Bool(*value)),
            InstrKind::Int(value) => Ok(Value::Int(*value)),
            InstrKind::Float(value) => Ok(Value::Float(*value)),
            InstrKind::Symbol(name) => Ok(Value::Symbol(name.clone())),
            InstrKind::Str(text) => Ok(Value::Str(text.clone())),
            InstrKind::Copy(from) => Ok(vars[*from].clone()),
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
                let text: String = parts.iter().map(|id| vars[*id].to_string()).collect();
                Ok(Value::Str(text.into()))
            }
            InstrKind::Bound(value) => ops::bound(&vars[*value]),
            InstrKind::Puts(args) => {
                for id in args {
                    writeln!(out, "{}", vars[*id])?;
                }
                if args.is_empty() {
                    writeln!(out)?;
                }
                Ok(Value::Nil)
            }
            InstrKind::Panic(text) => Err(vars[*text].to_string()),
            InstrKind::Method {
                receiver,
                name,
                args,
            } => ops::method(&vars[*receiver], name, &frame.all(args)),
            InstrKind::Call(func, args) => {
                if callers.len() == MAX_CALLS {
                    return Err(panic(instr.span, "слишком глубокая рекурсия".into()));
                }
                let called = Frame::new(program, *func, frame.all(args), instr.target);
                callers.push(std::mem::replace(&mut frame, called));
                continue;
            }
        };
        frame.vars[instr.target] = value.map_err(|reason| panic(instr.span, reason))?;
    }
}

fn panic(span: Span, reason: String) -> Stop {
    let message = format!("panic: {reason}");
    Stop::Panic(Error { span, message })
}
