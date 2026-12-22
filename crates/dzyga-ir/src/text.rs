//! Текстовый вид IR для тестов и отладки.
//! `x.0` это переменная из программы, `%1` промежуточное значение.

use std::fmt::{self, Display, Formatter};

use crate::{Block, End, Function, InstrKind, Program, UnaryOp, VarId};

impl Display for Program {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        for (i, function) in self.functions.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            let params: Vec<VarId> = (0..function.params).collect();
            let params = list(function, &params);
            writeln!(f, "fn {}({params})", function.name)?;
            for (id, block) in function.blocks.iter().enumerate() {
                writeln!(f, "b{id}:")?;
                self.write_block(f, function, block)?;
            }
        }
        Ok(())
    }
}

impl Program {
    fn write_block(&self, f: &mut Formatter, function: &Function, block: &Block) -> fmt::Result {
        let var = |id: &VarId| var(function, *id);
        for instr in &block.instrs {
            write!(f, "  {} = ", var(&instr.target))?;
            match &instr.kind {
                InstrKind::Nil => write!(f, "nil"),
                InstrKind::Bool(value) => write!(f, "{value}"),
                InstrKind::Int(value) => write!(f, "{value}"),
                InstrKind::Float(value) => write!(f, "{value:?}"),
                InstrKind::Symbol(name) => write!(f, ":{name}"),
                InstrKind::Str(text) => write!(f, "{text:?}"),
                InstrKind::Copy(from) => write!(f, "{}", var(from)),
                InstrKind::Const(id) => write!(f, "{}", self.constants[*id]),
                InstrKind::SetConst(id, value) => {
                    write!(f, "{} = {}", self.constants[*id], var(value))
                }
                InstrKind::Unary(op, value) => {
                    let op = match op {
                        UnaryOp::Neg => "-",
                        UnaryOp::Not => "!",
                        UnaryOp::Truth => "bool ",
                    };
                    write!(f, "{op}{}", var(value))
                }
                InstrKind::Binary(op, left, right) => {
                    write!(f, "{} {} {}", var(left), op.text(), var(right))
                }
                InstrKind::Concat(parts) => write!(f, "concat {}", list(function, parts)),
                InstrKind::Bound(value) => write!(f, "bound {}", var(value)),
                InstrKind::Call(id, args) => {
                    let name = &self.functions[*id].name;
                    write!(f, "call {name}({})", list(function, args))
                }
                InstrKind::Puts(args) => write!(f, "puts({})", list(function, args)),
                InstrKind::Panic(text) => write!(f, "panic({})", var(text)),
                InstrKind::Method {
                    receiver,
                    name,
                    args,
                } => write!(f, "{}.{name}({})", var(receiver), list(function, args)),
            }?;
            writeln!(f)?;
        }
        match &block.end {
            End::Jump(to) => writeln!(f, "  jump b{to}"),
            End::Branch { condition, yes, no } => {
                writeln!(f, "  if {} then b{yes} else b{no}", var(condition))
            }
            End::Return(value) => writeln!(f, "  return {}", var(value)),
        }
    }
}

fn var(function: &Function, id: VarId) -> String {
    match &function.vars[id].name {
        Some(name) => format!("{name}.{id}"),
        None => format!("%{id}"),
    }
}

fn list(function: &Function, ids: &[VarId]) -> String {
    let ids: Vec<String> = ids.iter().map(|id| var(function, *id)).collect();
    ids.join(", ")
}
