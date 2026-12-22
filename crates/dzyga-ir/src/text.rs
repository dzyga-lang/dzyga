//! Текстовый вид IR для тестов и отладки.
//! `x.0` это переменная из программы, `%1` промежуточное значение.
//! `^1 x.0` это переменная на один блок языка выше. Готовые функции вроде `each` не показываем.

use std::fmt::{self, Display, Formatter};

use crate::{Block, End, FuncId, Function, InstrKind, OuterVar, Program, UnaryOp, VarId};

impl Display for Program {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        for (id, function) in self.functions.iter().enumerate() {
            if Self::is_builtin(id) {
                continue;
            }
            if id != Self::MAIN {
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
                InstrKind::Outer(from) => write!(f, "{}", self.outer_var(function, *from)),
                InstrKind::SetOuter(to, value) => {
                    write!(f, "{} = {}", self.outer_var(function, *to), var(value))
                }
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
                InstrKind::Array(items) => write!(f, "[{}]", list(function, items)),
                InstrKind::Index { target, args } => {
                    write!(f, "{}[{}]", var(target), list(function, args))
                }
                InstrKind::SetIndex {
                    target,
                    args,
                    value,
                } => {
                    let args = list(function, args);
                    write!(f, "{}[{args}] = {}", var(target), var(value))
                }
                InstrKind::Walk(array) => write!(f, "walk {}", var(array)),
                InstrKind::EndWalk => write!(f, "end walk"),
                InstrKind::Call { func, args, block } => {
                    let name = &self.functions[*func].name;
                    let block = self.passed(*block);
                    write!(f, "call {name}({}){block}", list(function, args))
                }
                InstrKind::CallBlock { level, args } => {
                    write!(f, "call ^{level} block({})", list(function, args))
                }
                InstrKind::Puts(args) => write!(f, "puts({})", list(function, args)),
                InstrKind::Panic(text) => write!(f, "panic({})", var(text)),
                InstrKind::Method {
                    receiver,
                    name,
                    args,
                    block,
                } => {
                    let block = self.passed(*block);
                    let args = list(function, args);
                    write!(f, "{}.{name}({args}){block}", var(receiver))
                }
            }?;
            writeln!(f)?;
        }
        match &block.end {
            End::Jump(to) => writeln!(f, "  jump b{to}"),
            End::Branch { condition, yes, no } => {
                writeln!(f, "  if {} then b{yes} else b{no}", var(condition))
            }
            End::Return(value) => writeln!(f, "  return {}", var(value)),
            End::Break(value) => writeln!(f, "  break {}", var(value)),
            End::ReturnOuter(value) => writeln!(f, "  return outer {}", var(value)),
        }
    }

    fn outer_var(&self, function: &Function, outer: OuterVar) -> String {
        let mut owner = function;
        for _ in 0..outer.level {
            let id = owner.outer.expect("над блоком языка есть функция");
            owner = &self.functions[id];
        }
        format!("^{} {}", outer.level, var(owner, outer.var))
    }

    fn passed(&self, block: Option<FuncId>) -> String {
        block.map_or(String::new(), |id| {
            format!(" {{ {} }}", self.functions[id].name)
        })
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
