use std::rc::Rc;

use dzyga_syntax::Span;

/// Номер переменной внутри функции.
pub type VarId = usize;
/// Номер блока внутри функции.
pub type BlockId = usize;
pub type FuncId = usize;
pub type ConstId = usize;

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    /// Первая функция это команды самого файла.
    pub functions: Vec<Function>,
    /// Имена констант.
    pub constants: Vec<String>,
}

impl Program {
    pub const MAIN: FuncId = 0;
}

#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    pub name: String,
    /// Сколько первых переменных это параметры.
    pub params: usize,
    pub vars: Vec<Var>,
    /// Выполнение начинается с первого блока.
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Var {
    /// Есть у переменных из программы, у промежуточных значений нет.
    pub name: Option<String>,
    pub ty: Ty,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    /// Тип известен только при запуске.
    Dynamic,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub instrs: Vec<Instr>,
    pub end: End,
}

/// Чем кончается блок.
#[derive(Clone, Debug, PartialEq)]
pub enum End {
    Jump(BlockId),
    Branch {
        condition: VarId,
        yes: BlockId,
        no: BlockId,
    },
    Return(VarId),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Instr {
    /// Куда записать результат.
    pub target: VarId,
    pub kind: InstrKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum InstrKind {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Symbol(Rc<str>),
    Str(Rc<str>),
    Copy(VarId),
    Const(ConstId),
    /// Записывает константу, результат это её значение.
    SetConst(ConstId, VarId),
    Unary(UnaryOp, VarId),
    Binary(BinaryOp, VarId, VarId),
    /// Строка со вставками: значения переводятся в текст и склеиваются.
    Concat(Vec<VarId>),
    /// Граница диапазона в `for`: то же значение, если это `Int`.
    Bound(VarId),
    Call(FuncId, Vec<VarId>),
    Puts(Vec<VarId>),
    /// Останавливает программу с этим текстом.
    Panic(VarId),
    /// Метод ищем при запуске, по типу значения.
    Method {
        receiver: VarId,
        name: Rc<str>,
        args: Vec<VarId>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
    /// Перевод в `Bool` по правилам условия.
    Truth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    WrappingAdd,
    WrappingSub,
    WrappingMul,
    Eq,
    NotEq,
    Less,
    LessEq,
    Greater,
    GreaterEq,
}

impl BinaryOp {
    /// Как операция пишется в программе.
    pub fn text(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::Rem => "%",
            Self::WrappingAdd => "+%",
            Self::WrappingSub => "-%",
            Self::WrappingMul => "*%",
            Self::Eq => "==",
            Self::NotEq => "!=",
            Self::Less => "<",
            Self::LessEq => "<=",
            Self::Greater => ">",
            Self::GreaterEq => ">=",
        }
    }
}
