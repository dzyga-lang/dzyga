//! Дерево программы.

use crate::{Op, Span};

#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

pub type Body = Vec<Expr>;

#[derive(Clone, Debug, PartialEq)]
pub enum ExprKind {
    Nil,
    SelfRef,
    Bool(bool),
    Int(u64),
    Float(f64),
    Symbol(String),
    Str(Vec<StrPiece>),
    Array(Vec<Expr>),
    /// Переменная или параметр: парсер видел, где она появилась.
    Local(String),
    /// Другое имя без скобок: поле или метод без аргументов.
    Name(String),
    Const(String),
    /// `Http::Url`
    Path {
        scope: Box<Expr>,
        name: String,
    },
    Call {
        receiver: Option<Box<Expr>>,
        /// `x?.y`
        safe: bool,
        name: String,
        args: Vec<Arg>,
        block: Option<BlockArg>,
    },
    /// Вызов метода родителя.
    Super {
        /// `None` у `super` без скобок и аргументов: родителю уходят параметры метода.
        args: Option<Vec<Arg>>,
        block: Option<BlockArg>,
    },
    Index {
        target: Box<Expr>,
        args: Vec<Expr>,
    },
    /// `!x` или `-x`
    Unary {
        op: Op,
        value: Box<Expr>,
    },
    Binary {
        op: Op,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Range {
        start: Box<Expr>,
        /// `None` у открытого диапазона: `1..`
        end: Option<Box<Expr>>,
        exclusive: bool,
    },
    Try(Box<Expr>),
    /// `value rescue fallback`
    Rescue {
        value: Box<Expr>,
        fallback: Box<Expr>,
    },
    Assign {
        /// `Local`, `Name`, `Const`, `Index` или `Call` без аргументов.
        /// `Name` это новая переменная или поле своего класса.
        target: Box<Expr>,
        ty: Option<Type>,
        /// `Assign`, `PlusAssign` и другие.
        op: Op,
        value: Box<Expr>,
    },
    If {
        /// Условие и тело: `if`, потом все `elsif`.
        branches: Vec<(Expr, Body)>,
        otherwise: Option<Body>,
    },
    While {
        condition: Box<Expr>,
        body: Body,
    },
    For {
        name: String,
        name_span: Span,
        items: Box<Expr>,
        body: Body,
    },
    Return(Option<Box<Expr>>),
    /// Значение бывает только у блока, в цикле его нет.
    Break(Option<Box<Expr>>),
    Next(Option<Box<Expr>>),
    Def(Box<Def>),
    Class(Box<Class>),
    Module(Box<Module>),
    Lambda(Box<Lambda>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum StrPiece {
    Text(String),
    Value(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arg {
    /// Есть у именованного: `greeting: "Привет"`
    pub name: Option<String>,
    pub value: Expr,
}

/// Что передают в вызов как блок.
#[derive(Clone, Debug, PartialEq)]
pub enum BlockArg {
    /// `{ |n| ... }` или `do |n| ... end` после вызова.
    Code(Box<CodeBlock>),
    /// `&double`. Место вместе с `&`.
    Value { value: Box<Expr>, span: Span },
}

impl BlockArg {
    pub fn span(&self) -> Span {
        match self {
            Self::Code(block) => block.span,
            Self::Value { span, .. } => *span,
        }
    }
}

/// `->(a : Int, b) { ... }` или то же с `do ... end`.
#[derive(Clone, Debug, PartialEq)]
pub struct Lambda {
    /// Без `&block` и значений по умолчанию.
    pub params: Vec<Param>,
    pub body: Body,
}

/// Блок, который написан после вызова.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeBlock {
    pub params: Vec<BlockParam>,
    pub body: Body,
    /// От `{` или `do` до конца блока.
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockParam {
    pub name: String,
    pub span: Span,
}

/// `module Shop`
#[derive(Clone, Debug, PartialEq)]
pub struct Module {
    pub name: String,
    pub name_span: Span,
    /// Только функции, константы, классы, структуры и модули.
    pub body: Body,
}

/// Класс или структура.
#[derive(Clone, Debug, PartialEq)]
pub struct Class {
    pub kind: ClassKind,
    pub name: String,
    pub name_span: Span,
    /// `Animal` в `class Dog < Animal`. У структуры его не бывает.
    pub parent: Option<Parent>,
    /// По порядку в файле, имена не повторяются.
    pub fields: Vec<Field>,
    pub methods: Vec<Method>,
    /// Константы, классы и структуры прямо в теле, по порядку в файле.
    pub items: Body,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Parent {
    /// `Http::Client` это два имени.
    pub path: Vec<String>,
    pub span: Span,
}

/// Каким словом описан тип.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClassKind {
    Class,
    Struct,
}

/// `private name : String = ""`
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub mark: Option<(Mark, Span)>,
    pub ty: Type,
    pub default: Option<Expr>,
    /// Без пометки.
    pub span: Span,
}

/// Слово перед полем или методом.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Private,
    Writable,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Method {
    pub private: bool,
    /// `def self.guest`: метод самого класса, а не объекта.
    pub on_class: bool,
    pub def: Def,
    /// Без `private`.
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Def {
    /// У сеттера вместе с `=`: `email=`. У оператора это сам оператор: `+`, `[]=`.
    pub name: String,
    pub params: Vec<Param>,
    pub result: Option<Type>,
    pub raises: Vec<Type>,
    pub forall: Vec<String>,
    pub body: Body,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: String,
    /// `&block`
    pub block: bool,
    /// Обязателен в `strict`, это проверяют вместе с типами.
    pub ty: Option<Type>,
    pub default: Option<Expr>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Type {
    pub kind: TypeKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TypeKind {
    Nil,
    /// `Int`, `Array(T)`, `Http::Url`
    Named {
        path: Vec<String>,
        args: Vec<Type>,
    },
    /// `T?`
    Optional(Box<Type>),
    Tuple(Vec<Type>),
    /// `(Int, String) -> Bool`
    Function {
        params: Vec<Type>,
        result: Box<Type>,
        raises: Vec<Type>,
    },
}
