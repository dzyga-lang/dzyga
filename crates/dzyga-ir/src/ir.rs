use std::rc::Rc;

use dzyga_syntax::Span;
pub use dzyga_syntax::ast::ClassKind;

/// Номер переменной внутри функции.
pub type VarId = usize;
/// Номер блока внутри функции.
pub type BlockId = usize;
pub type FuncId = usize;
pub type ConstId = usize;
pub type ClassId = usize;
/// Номер поля в объекте.
pub type FieldId = usize;

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    /// Сначала команды самого файла, потом готовые `loop`, `each`, `map` и `select`.
    /// Дальше функции и методы из файла, тела блоков языка и лямбды.
    pub functions: Vec<Function>,
    pub classes: Vec<Class>,
    /// Имена констант.
    pub constants: Vec<String>,
}

impl Program {
    pub const MAIN: FuncId = 0;
    pub const LOOP: FuncId = 1;
    pub const EACH: FuncId = 2;
    pub const MAP: FuncId = 3;
    pub const SELECT: FuncId = 4;
    /// С этого номера идёт код из файла.
    pub const FIRST_OWN: FuncId = 5;

    /// Сам ли это класс `ancestor` или его наследник.
    pub fn inherits(&self, class: ClassId, ancestor: ClassId) -> bool {
        self.line(class).any(|id| id == ancestor)
    }

    /// Есть ли у классов общий предок. Сам класс здесь тоже предок.
    pub fn related(&self, a: ClassId, b: ClassId) -> bool {
        self.line(a).last() == self.line(b).last()
    }

    /// Класс, его родитель, родитель родителя и так далее.
    fn line(&self, class: ClassId) -> impl Iterator<Item = ClassId> {
        std::iter::successors(Some(class), |id| self.classes[*id].parent)
    }

    /// Готовая функция: её инструкции не указывают на место в файле.
    pub fn is_builtin(func: FuncId) -> bool {
        (Self::LOOP..Self::FIRST_OWN).contains(&func)
    }
}

/// Описание класса или структуры. По нему при запуске ищем имена после точки.
#[derive(Clone, Debug, PartialEq)]
pub struct Class {
    pub kind: ClassKind,
    /// Полное имя: `Shop::Item`.
    pub name: Rc<str>,
    pub parent: Option<ClassId>,
    /// В этом порядке значения лежат в объекте. Сначала поля родителя с теми же номерами.
    pub fields: Vec<Field>,
    /// Вместе с методами родителя, которые класс не переопределил. Вместе с геттерами и сеттерами, у сеттера имя с `=` на конце. У оператора это сам
    /// оператор.
    pub methods: Vec<Method>,
    /// `def self.`: их вызывают напрямую, здесь они только для подсказки в `panic`.
    pub class_methods: Vec<ClassMethod>,
}

impl Class {
    pub fn is_struct(&self) -> bool {
        self.kind == ClassKind::Struct
    }

    /// Для текста `panic`, в родительном падеже: класса `User`.
    pub fn title(&self) -> String {
        title(self.kind, &self.name)
    }

    pub fn field(&self, name: &str) -> Option<FieldId> {
        self.fields.iter().position(|field| &*field.name == name)
    }

    pub fn method(&self, name: &str) -> Option<&Method> {
        self.methods.iter().find(|method| &*method.name == name)
    }

    pub fn setter(&self, field: &str) -> Option<&Method> {
        let is_setter = |method: &&Method| method.name.strip_suffix('=') == Some(field);
        self.methods.iter().find(is_setter)
    }
}

pub(crate) fn title(kind: ClassKind, name: &str) -> String {
    match kind {
        ClassKind::Class => format!("класса `{name}`"),
        ClassKind::Struct => format!("структуры `{name}`"),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: Rc<str>,
    pub access: Access,
    /// Класс, где поле объявлено. У повторённого поля это родитель.
    pub owner: ClassId,
    /// Написан ли тип `Float`.
    pub float: bool,
}

/// Что можно делать с полем вне текста класса.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    ReadWrite,
    Private,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Method {
    pub name: Rc<str>,
    pub private: bool,
    /// Класс, где метод с этим именем объявлен впервые.
    pub owner: ClassId,
    /// Первый параметр этой функции `self`, в `params` его нет.
    pub func: FuncId,
    pub params: Vec<MethodParam>,
    /// Нужен ли методу блок.
    pub block: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClassMethod {
    pub name: Rc<str>,
    pub private: bool,
    /// Класс, где метод с этим именем объявлен впервые.
    pub owner: ClassId,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MethodParam {
    pub name: Rc<str>,
    /// Написан ли тип `Float`.
    pub float: bool,
    /// Функция значения по умолчанию от `self` и предыдущих параметров.
    pub default: Option<FuncId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    pub name: String,
    /// Класс, в тексте которого написан этот код.
    pub class: Option<ClassId>,
    /// Есть у лямбды: сколько первых переменных это ячейки того, что она видит снаружи.
    pub cells: usize,
    /// Сколько следующих переменных это параметры.
    pub params: usize,
    /// Номера параметров лямбды, у которых написан `Float`.
    pub float_params: Vec<usize>,
    /// Сколько параметров должно быть у блока, который передают сюда. `None`, если блока нет
    /// или его тип не написан.
    pub block_params: Option<usize>,
    /// Есть у тела блока языка: функция, в тексте которой он написан.
    pub outer: Option<FuncId>,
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
    /// `break` в блоке языка: прерывает вызов, которому передан блок, и даёт его результат.
    Break(VarId),
    /// `return` в блоке языка: завершает функцию, в тексте которой он написан.
    ReturnOuter(VarId),
}

/// Переменная функции, внутри которой написан блок языка.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OuterVar {
    /// Сколько блоков языка между этим кодом и переменной, не меньше 1.
    pub level: usize,
    pub var: VarId,
}

/// Что передают в вызов как блок.
#[derive(Clone, Debug, PartialEq)]
pub enum BlockSource {
    /// Тело блока языка, написанного после вызова.
    Code(FuncId),
    /// `&f`. Лямбда ли это, видно только при запуске.
    Value {
        value: VarId,
        /// Результат лямбды заменяем на `nil`: так написано в типе переменной.
        discard: bool,
    },
    /// `&block`: блок, переданный функции на `level` блоков языка выше.
    Own { level: usize, discard: bool },
}

/// Как записаны аргументы. Какой метод или какую лямбду вызываем, видно только при запуске.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Written {
    /// Номера аргументов, где в коде стоит целое число.
    pub ints: Vec<usize>,
    /// Имена именованных аргументов по порядку. Они идут после обычных.
    pub labels: Vec<Rc<str>>,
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
    /// Значение переменной. Структуру копирует, как и остальные чтения: `Outer`, `Load`,
    /// `Const`, `Field`, `Index` и `Method`, если это чтение поля.
    Copy(VarId),
    /// Кладёт в переменную готовое значение. Оно больше никому не нужно, поэтому без копии.
    Move(VarId),
    Outer(OuterVar),
    /// То же чтение, но без копии: дальше будет точка, `[ ]` или `<<`. Структура остаётся
    /// там, где лежит, и вместе с ней помним, можно ли её менять.
    Place(Box<InstrKind>),
    /// `x.name` без аргументов, тоже без копии. Если это не поле, то обычный вызов.
    Member {
        object: VarId,
        name: Rc<str>,
        /// Как `x.name` написано в коде, для текста `panic`.
        path: Rc<str>,
    },
    /// Копия `self` структуры для лямбды. Менять её нельзя.
    Snapshot(VarId),
    /// Меняет внешнюю переменную, результат это её новое значение.
    SetOuter(OuterVar, VarId),
    /// Новая ячейка в куче с этим значением. Её видят и функция, и лямбды.
    NewCell(VarId),
    /// Значение из ячейки.
    Load(VarId),
    /// Меняет значение в ячейке, результат это новое значение.
    Store {
        cell: VarId,
        value: VarId,
    },
    /// Создаёт лямбду с этими ячейками.
    Lambda {
        func: FuncId,
        cells: Vec<VarId>,
    },
    Const(ConstId),
    /// Записывает константу, результат это её значение.
    SetConst(ConstId, VarId),
    Unary(UnaryOp, VarId),
    Binary {
        op: BinaryOp,
        left: VarId,
        right: VarId,
        /// Справа в коде стоит целое число.
        int: bool,
    },
    /// Переводит значение в строку, как для вывода.
    Text(VarId),
    /// Обычный вид объекта: его свой `to_s` не вызываем.
    Plain(VarId),
    /// Тот же ли это объект.
    Same(VarId, VarId),
    /// Склеивает готовые строки.
    Concat(Vec<VarId>),
    /// Граница диапазона в `for`: то же значение, если это `Int`.
    Bound(VarId),
    Array(Vec<VarId>),
    Index {
        target: VarId,
        args: Vec<VarId>,
        written: Written,
    },
    /// Заменяет элемент или вызывает свой `[]=`. Результат никому не нужен.
    SetIndex {
        target: VarId,
        /// Индексы, последним новое значение.
        args: Vec<VarId>,
        written: Written,
    },
    /// Начинает обход массива, результат это его размер. До конца обхода размер не меняется.
    Walk(VarId),
    /// Заканчивает последний обход, начатый в этом вызове функции.
    EndWalk,
    Call {
        func: FuncId,
        args: Vec<VarId>,
        block: Option<BlockSource>,
    },
    /// Вызывает блок, переданный функции на `level` блоков языка выше.
    CallBlock {
        level: usize,
        args: Vec<VarId>,
        /// Имён здесь нет: у `block.call` это ошибка до запуска.
        written: Written,
    },
    /// Новый объект, у полей ещё нет значений.
    New(ClassId),
    /// Проверяет, что у всех полей нового объекта есть значения. Результат это он сам.
    Ready(VarId),
    /// Само поле объекта этого класса, мимо геттера.
    Field {
        object: VarId,
        class: ClassId,
        field: FieldId,
    },
    /// Поле родителя по голому имени в наследнике, без копии: дальше будет точка, `[ ]` или
    /// `<<`. Геттер не вызывает, но если у поля есть сеттер, структуру в нём менять нельзя.
    ParentPlace {
        object: VarId,
        class: ClassId,
        field: FieldId,
    },
    /// Меняет само поле, мимо сеттера. Результат это новое значение.
    SetField {
        object: VarId,
        class: ClassId,
        field: FieldId,
        value: VarId,
    },
    /// `x.name = value`: сеттер или поле ищем при запуске.
    SetName {
        object: VarId,
        name: Rc<str>,
        value: VarId,
        /// Справа в коде стоит целое число.
        int: bool,
    },
    /// Печатает готовую строку. Без неё печатает пустую.
    Puts(Option<VarId>),
    /// Останавливает программу с этой готовой строкой.
    Panic(VarId),
    /// Метод ищем при запуске, по типу значения. Чтение поля через точку тоже здесь.
    Method {
        receiver: VarId,
        name: Rc<str>,
        args: Vec<VarId>,
        written: Written,
        block: Option<BlockSource>,
    },
}

impl InstrKind {
    /// Операция над готовыми значениями.
    pub fn binary(op: BinaryOp, left: VarId, right: VarId) -> Self {
        let int = false;
        Self::Binary {
            op,
            left,
            right,
            int,
        }
    }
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
    /// `<=>`
    Compare,
    /// `<<`
    Push,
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
            Self::Compare => "<=>",
            Self::Push => "<<",
        }
    }
}
