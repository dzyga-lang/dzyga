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
    /// `{"a" => 1}`: ключи и значения по порядку в коде.
    Hash(Vec<(Expr, Expr)>),
    /// `Set[1, 2]`
    Set(Vec<Expr>),
    /// `(a, b)`, частей две или больше.
    Tuple(Vec<Expr>),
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
    /// Вся цепочка, где есть `?.`, до самого конца: `a?.b.c[0]`. Если слева от `?.` стоит
    /// `nil`, её остаток пропускаем.
    Chain(Box<Expr>),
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
        /// `None` у `..5`. Хотя бы одна граница есть всегда.
        start: Option<Box<Expr>>,
        /// `None` у открытого диапазона: `1..`
        end: Option<Box<Expr>>,
        exclusive: bool,
    },
    Try(Box<Expr>),
    /// `*items` в вызове, `[ ]` и `Set[ ]`. Стоит только прямо в `Arg.value`, где у аргумента нет
    /// имени, и прямо в элементе.
    Splat(Box<Expr>),
    /// `condition ? yes : no`
    Ternary {
        condition: Box<Expr>,
        yes: Box<Expr>,
        no: Box<Expr>,
    },
    /// `value rescue fallback`
    Rescue {
        value: Box<Expr>,
        fallback: Box<Expr>,
    },
    Assign {
        /// `Local`, `Name`, `Const`, `Index` или `Call` без аргументов.
        /// `Name` это новая переменная или поле своего класса. `Chain` здесь не бывает.
        target: Box<Expr>,
        ty: Option<Type>,
        /// `Assign`, `PlusAssign` и другие.
        op: Op,
        value: Box<Expr>,
    },
    /// `a, (b, _) = value`. Мест два или больше, имена не повторяются, `Rest` не больше одного.
    Unpack {
        slots: Vec<Slot>,
        value: Box<Expr>,
    },
    If {
        /// Условие и тело: `if`, потом все `elsif`.
        branches: Vec<(Expr, Body)>,
        otherwise: Option<Body>,
    },
    Case {
        /// `None` у веток прямо в `def`: они сверяют его параметры.
        value: Option<Box<Expr>>,
        branches: Vec<Branch>,
    },
    While {
        condition: Box<Expr>,
        body: Body,
    },
    For {
        /// Одно или два: `for name, age in ages`. Имена не повторяются.
        slots: Vec<Slot>,
        items: Box<Expr>,
        body: Body,
    },
    Return(Option<Box<Expr>>),
    /// Значение бывает только у блока, в цикле его нет.
    Break(Option<Box<Expr>>),
    Next(Option<Box<Expr>>),
    /// Отдельная команда, то, что справа от `??`, `||` и `&&`, или часть `?:`.
    Raise(Box<Expr>),
    /// `begin ... end`. У `def`, блока и лямбды с `rescue` или `finally` в конце всё тело это
    /// одна такая команда.
    Begin(Box<Begin>),
    Def(Box<Def>),
    Class(Box<Class>),
    Enum(Box<Enum>),
    Module(Box<Module>),
    Lambda(Box<Lambda>),
    /// `assert a == b`, внутри условие. Всегда отдельная команда.
    Assert(Box<Expr>),
    /// `test "название" do ... end`, бывает только прямо в файле.
    Test(Box<Test>),
    /// `describe Account do ... end`, бывает только прямо в файле.
    Group(Box<Group>),
}

/// `test` или `it`. Своё место есть у всего теста: от слова до `end`.
#[derive(Clone, Debug, PartialEq)]
pub struct Test {
    /// Не пустое. В одной группе и прямо в файле не повторяется.
    pub name: String,
    pub name_span: Span,
    pub body: Body,
}

/// `describe` или `context`.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: GroupName,
    pub name_span: Span,
    /// По порядку в файле.
    pub items: Vec<GroupItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum GroupName {
    /// `describe "вход"`
    Text(String),
    /// `describe Shop::Cart`
    Path(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct GroupItem {
    pub kind: GroupItemKind,
    /// От первого слова до конца.
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum GroupItemKind {
    Let(Let),
    Before(Body),
    After(Body),
    Test(Test),
    Group(Group),
}

/// `let balance : Int = 100`. Чтение такого имени в дереве это `Name`.
#[derive(Clone, Debug, PartialEq)]
pub struct Let {
    /// В одной группе не повторяется.
    pub name: String,
    pub name_span: Span,
    pub ty: Option<Type>,
    pub value: Expr,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Begin {
    pub body: Body,
    /// По порядку в коде.
    pub rescues: Vec<RescuePart>,
    pub finally: Option<Body>,
}

/// `rescue e : NotFound, Timeout` с новой строки и команды после него.
#[derive(Clone, Debug, PartialEq)]
pub struct RescuePart {
    /// Новая переменная, видна только в `body`.
    pub name: Option<(String, Span)>,
    /// Хотя бы один.
    pub types: Vec<TypePath>,
    pub body: Body,
    /// От `rescue` до конца последнего типа.
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StrPiece {
    Text(String),
    Value(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arg {
    /// Есть у именованного: `greeting: "Привет"`
    pub name: Option<Label>,
    pub value: Expr,
}

impl Arg {
    /// Записан ли аргумент как `*items`.
    pub fn is_splat(&self) -> bool {
        matches!(self.value.kind, ExprKind::Splat(_))
    }
}

/// Имя аргумента в вызове.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    /// `Box<str>`, чтобы вместе с местом имя занимало столько же, сколько `String`.
    pub name: Box<str>,
    /// Где имя начинается.
    pub start: usize,
}

impl Label {
    pub fn span(&self) -> Span {
        Span {
            start: self.start,
            end: self.start + self.name.len(),
        }
    }
}

/// Что передают в вызов как блок.
#[derive(Clone, Debug, PartialEq)]
pub enum BlockArg {
    /// `{ |n| ... }` или `do |n| ... end` после вызова.
    Code(Box<CodeBlock>),
    /// `&double`. Место вместе с `&`.
    Value { value: Box<Expr>, span: Span },
    /// `&:name`: блок, который вызывает этот метод у своего параметра.
    Method(Box<MethodName>),
}

impl BlockArg {
    pub fn span(&self) -> Span {
        match self {
            Self::Code(block) => block.span,
            Self::Value { span, .. } => *span,
            Self::Method(method) => method.span,
        }
    }
}

/// `&:name` после вызова.
#[derive(Clone, Debug, PartialEq)]
pub struct MethodName {
    /// Вместе с `?` или `!`.
    pub name: String,
    /// Вместе с `&`.
    pub span: Span,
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
    pub params: Vec<Slot>,
    pub body: Body,
    /// От `{` или `do` до конца блока.
    pub span: Span,
}

/// Куда попадает значение: параметр блока, место в `for` или слева от `=` через запятую.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub kind: SlotKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SlotKind {
    /// `_`
    Skip,
    Name(String),
    /// `(a, b)` разбирает кортеж. Мест внутри два или больше.
    Group(Vec<Slot>),
    /// `*rest` или `*_` слева от `=`: всё, что не забрали другие места. У `*_` имени нет.
    Rest(Option<String>),
}

impl Slot {
    /// Все имена слева направо, вместе с теми, что в скобках. `_` сюда не входит.
    pub fn names(&self) -> Vec<(&str, Span)> {
        match &self.kind {
            SlotKind::Skip | SlotKind::Rest(None) => Vec::new(),
            SlotKind::Name(name) => vec![(name, self.span)],
            SlotKind::Rest(Some(name)) => {
                let start = self.span.end - name.len();
                vec![(name, Span { start, ..self.span })]
            }
            SlotKind::Group(slots) => slots.iter().flat_map(Self::names).collect(),
        }
    }
}

/// `in :paid(sum) if sum < total then ...`
#[derive(Clone, Debug, PartialEq)]
pub struct Branch {
    /// В `case` один, в `def` по одному на параметр.
    pub patterns: Vec<Pattern>,
    pub condition: Option<Expr>,
    pub body: Body,
}

/// С чем сверяют значение в ветке.
#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    pub kind: PatternKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PatternKind {
    /// `_`
    Any,
    /// Имя забирает любое значение.
    Name(String),
    /// Число, строка без вставок, `true`, `false` или `nil`.
    Literal(Expr),
    /// `:pending` и `:paid(sum)`. Без скобок данных нет.
    Variant { name: String, data: Vec<Pattern> },
    /// `Point(x: 0, y:)`
    Struct {
        path: TypePath,
        fields: Vec<FieldPattern>,
    },
    /// `d : Dog`
    Class {
        /// `None` у `_ : Dog`.
        name: Option<String>,
        path: TypePath,
    },
    /// `1 | 2..5`: подходит любой. Их два или больше, новых имён внутри нет.
    Either(Vec<Pattern>),
    /// `3..9`. Границы это целые числа, в том числе с минусом.
    Range {
        /// `None` у `..5`. Хотя бы одна граница есть всегда.
        start: Option<Box<Expr>>,
        /// `None` у `10..`
        end: Option<Box<Expr>>,
        exclusive: bool,
    },
}

impl Pattern {
    /// Первое новое имя в образце и его место.
    pub fn first_name(&self) -> Option<(&str, Span)> {
        match &self.kind {
            PatternKind::Name(name) => Some((name, self.span)),
            PatternKind::Class {
                name: Some(name), ..
            } => {
                let end = self.span.start + name.len();
                Some((name, Span { end, ..self.span }))
            }
            PatternKind::Variant { data, .. } => data.iter().find_map(Self::first_name),
            PatternKind::Struct { fields, .. } => {
                fields.iter().find_map(|field| field.pattern.first_name())
            }
            PatternKind::Any
            | PatternKind::Literal(_)
            | PatternKind::Class { name: None, .. }
            | PatternKind::Either(_)
            | PatternKind::Range { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldPattern {
    pub name: String,
    pub name_span: Span,
    /// У `y:` это имя `y`.
    pub pattern: Pattern,
}

/// `enum Payment`
#[derive(Clone, Debug, PartialEq)]
pub struct Enum {
    pub name: String,
    pub name_span: Span,
    /// Хотя бы один, имена не повторяются.
    pub variants: Vec<Variant>,
}

/// `paid(sum : Int)`
#[derive(Clone, Debug, PartialEq)]
pub struct Variant {
    pub name: String,
    pub data: Vec<VariantData>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VariantData {
    pub name: String,
    pub ty: Type,
}

/// `module Shop`
#[derive(Clone, Debug, PartialEq)]
pub struct Module {
    pub name: String,
    pub name_span: Span,
    /// Только функции, константы, классы, структуры, `enum`, `error` и модули.
    pub body: Body,
}

/// Класс, структура или `error`.
#[derive(Clone, Debug, PartialEq)]
pub struct Class {
    pub kind: ClassKind,
    pub name: String,
    pub name_span: Span,
    /// `Animal` в `class Dog < Animal`. У структуры и `error` его не бывает.
    pub parent: Option<TypePath>,
    /// По порядку в файле, имена не повторяются.
    pub fields: Vec<Field>,
    /// У `error` пусто, как и `items`.
    pub methods: Vec<Method>,
    /// Константы, классы, структуры, `enum` и `error` прямо в теле, по порядку в файле.
    pub items: Body,
    /// Где стоят строки с одним `private`, по порядку в файле.
    pub privates: Vec<Span>,
}

/// Имя типа не в сигнатуре: родитель класса или тип в ветке `in`.
#[derive(Clone, Debug, PartialEq)]
pub struct TypePath {
    /// `Http::Client` это два имени.
    pub path: Vec<String>,
    pub span: Span,
}

/// Каким словом описан тип.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClassKind {
    Class,
    Struct,
    Error,
}

/// `private name : String = ""`
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    /// `private` может стоять и отдельной строкой выше, тогда место указывает на неё.
    pub mark: Option<(Mark, Span)>,
    /// `lazy total : Int = ...`. Выражение тогда есть всегда, `writable` не бывает.
    pub lazy: bool,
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
    /// Где стоит `private`: перед `def` или отдельной строкой выше. На `def self.` строка не
    /// действует.
    pub private: Option<Span>,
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
    /// `*parts`: массив из остальных аргументов, `ty` это тип одного элемента. Такой параметр
    /// один.
    pub rest: bool,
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
