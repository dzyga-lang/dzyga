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
pub type EnumId = usize;
/// Номер области внутри функции.
pub type RegionId = usize;
/// Номер поля в объекте.
pub type FieldId = usize;

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    /// Сначала команды самого файла, потом готовые `loop`, `each`, `map`,
    /// `select` и `each` у `Hash`.
    /// Дальше функции и методы из файла, тела блоков языка и лямбды.
    pub functions: Vec<Function>,
    pub classes: Vec<Class>,
    pub enums: Vec<Enum>,
    /// Первая это `ARGS`, её значение есть ещё до первой команды.
    pub constants: Vec<Constant>,
    /// По порядку в файле. Обычный запуск их не выполняет.
    pub tests: Vec<Test>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Constant {
    /// Полное имя: `Shop::MAX`.
    pub name: String,
    /// Всё присваивание. У `ARGS` его нет.
    pub span: Option<Span>,
    /// Есть у константы из файла, который не запускали: функция, которая даёт ей значение.
    /// Её вызывает первое чтение.
    pub func: Option<FuncId>,
}

/// Один тест: что и в каком порядке для него выполнить.
#[derive(Clone, Debug, PartialEq)]
pub struct Test {
    /// Группы вокруг, снаружи внутрь. Первым параметром все части теста получают один объект
    /// последней из них. Без групп параметров у них нет.
    pub groups: Vec<ClassId>,
    pub name: String,
    /// От слова `test` или `it` до `end`.
    pub span: Span,
    pub name_span: Span,
    /// `before` в том порядке, в каком их выполняют.
    pub before: Vec<FuncId>,
    pub func: FuncId,
    /// `after` в том порядке, в каком их выполняют.
    pub after: Vec<FuncId>,
}

impl Program {
    pub const ARGS: ConstId = 0;

    pub const MAIN: FuncId = 0;
    pub const LOOP: FuncId = 1;
    pub const EACH: FuncId = 2;
    pub const MAP: FuncId = 3;
    pub const SELECT: FuncId = 4;
    /// `each` у `Hash`: в блок идут ключ и значение.
    pub const EACH_PAIR: FuncId = 5;
    /// С этого номера идёт код из файла.
    pub const FIRST_OWN: FuncId = 6;

    /// Названия групп вокруг теста и его самого через пробел.
    pub fn full_name(&self, test: &Test) -> String {
        let groups = test.groups.iter().map(|id| &*self.classes[*id].name);
        let names: Vec<&str> = groups.chain([test.name.as_str()]).collect();
        names.join(" ")
    }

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

/// Описание класса, структуры или `error`. По нему при запуске ищем имена после точки.
#[derive(Clone, Debug, PartialEq)]
pub struct Class {
    pub kind: ClassKind,
    /// Скрытый класс группы тестов: имя это её название, а поля это `let`.
    pub group: bool,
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
        ClassKind::Error => format!("ошибки `{name}`"),
    }
}

/// Описание `enum`.
#[derive(Clone, Debug, PartialEq)]
pub struct Enum {
    /// Полное имя: `Shop::Status`.
    pub name: Rc<str>,
    pub variants: Vec<Variant>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Variant {
    pub name: Rc<str>,
    /// Имена данных по порядку.
    pub data: Vec<Rc<str>>,
}

/// Ошибка здесь это текст и для ошибки до запуска, и для `panic`.
impl Enum {
    pub fn variant(&self, name: &str) -> Result<usize, String> {
        let found = self.variants.iter().position(|v| &*v.name == name);
        found.ok_or_else(|| format!("в `enum {}` нет варианта `{name}`", self.name))
    }

    /// Вариант без данных, который записан символом.
    pub fn by_symbol(&self, name: &str) -> Result<usize, String> {
        let id = self.variant(name)?;
        if self.variants[id].data.is_empty() {
            return Ok(id);
        }
        let path = &self.name;
        Err(format!(
            "у варианта `{name}` есть данные, пиши `{path}.{name}(...)`"
        ))
    }

    /// Вариант, с которым сравнивают символ через `==`.
    pub fn compared(&self, name: &str) -> Result<usize, String> {
        let id = self.variant(name)?;
        if self.variants[id].data.is_empty() {
            return Ok(id);
        }
        let pattern = self.pattern(id);
        Err(format!(
            "у варианта `{name}` есть данные, с символом его не сравнить. \
             Проверь его веткой `in {pattern}`"
        ))
    }

    /// Вариант из ветки `in`, где для данных написано `count` образцов.
    pub fn matched(&self, name: &str, count: usize) -> Result<usize, String> {
        let id = self.variant(name)?;
        let need = self.variants[id].data.len();
        if need == count {
            return Ok(id);
        }
        let pattern = self.pattern(id);
        Err(format!(
            "у варианта `{name}` данных {need}, а в ветке их {count}, пиши `{pattern}`"
        ))
    }

    /// Ветка, которая подходит этому варианту с любыми данными: `:paid(_)`.
    fn pattern(&self, id: usize) -> String {
        let variant = &self.variants[id];
        let data = vec!["_"; variant.data.len()].join(", ");
        if data.is_empty() {
            format!(":{}", variant.name)
        } else {
            format!(":{}({data})", variant.name)
        }
    }
}

/// Тип места, для которого в нём важно, что написано в коде: `2` или `:ok`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    Float,
    Enum(EnumId),
}

/// Что может сделать `!` после имени функции, метода или поля.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bang {
    /// Тип записан как `T?`: вместо `nil` будет `panic`.
    Optional,
    /// У функции или у этого же метода предка есть `raises`: вместо ошибки будет `panic`.
    Raises {
        /// Результат записан как `T?`: вместо `nil` тоже.
        optional: bool,
    },
    /// Ничего.
    #[default]
    Useless,
}

/// Ошибка здесь это текст и для ошибки до запуска, и для `panic`.
impl Bang {
    /// Можно ли написать `name!`.
    pub fn check(self, name: &str) -> Result<(), String> {
        match self {
            Self::Optional | Self::Raises { .. } => Ok(()),
            Self::Useless => Err(format!(
                "`!` после `{name}` ничего не меняет: тип там не `T?`. Пиши `{name}`"
            )),
        }
    }

    /// Вернёт ли вызов с `!` свой `nil` как есть.
    pub fn keeps_nil(self) -> bool {
        self == Self::Raises { optional: false }
    }

    /// Ошибка о `!` у вызова лямбды или блока. `call` это вызов, как он написан, без `!`.
    pub fn after_call(call: &str) -> String {
        format!("у `call` не бывает `!`, пиши `{call} ?? panic(\"...\")`")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: Rc<str>,
    pub access: Access,
    /// Класс, где поле объявлено. У повторённого поля это родитель.
    pub owner: ClassId,
    /// Есть, если написан тип `Float` или `enum`.
    pub wanted: Option<Wanted>,
    pub bang: Bang,
    /// Функция с выражением `lazy`, её параметр это `self`. У наследника может быть своя.
    pub lazy: Option<FuncId>,
}

impl Field {
    /// Почему поле нельзя менять снаружи.
    pub fn closed(&self) -> &'static str {
        if self.lazy.is_some() {
            "`lazy`"
        } else {
            "не `writable`"
        }
    }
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
    pub bang: Bang,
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
    /// Есть, если написан тип `Float` или `enum`.
    pub wanted: Option<Wanted>,
    /// Функция значения по умолчанию от `self` и предыдущих параметров.
    pub default: Option<FuncId>,
    /// `*parts`: массив из остальных аргументов, `wanted` это о его элементе. Параметры после
    /// него передают только по имени.
    pub rest: bool,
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
    /// Номера параметров лямбды, у которых написан `Float` или `enum`.
    pub wanted_params: Vec<(usize, Wanted)>,
    /// Сколько параметров должно быть у блока, который передают сюда. `None`, если блока нет
    /// или его тип не написан.
    pub block_params: Option<usize>,
    /// Есть у тела блока языка: функция, в тексте которой он написан.
    pub outer: Option<FuncId>,
    /// The type of the result. Types of parameters are in `vars`.
    pub result: Ty,
    pub vars: Vec<Var>,
    /// Части кода, выход из которых перехватывают. Внешняя всегда раньше внутренней.
    pub regions: Vec<Region>,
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
    /// The variable never gets a value: the code before it always leaves.
    Never,
    /// Тип известен только при запуске.
    Dynamic,
    Int,
    Float,
    Bool,
    Nil,
    /// Text for `puts` and `panic`.
    Text,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    /// Самая внутренняя область, в которой лежит блок.
    pub region: Option<RegionId>,
    pub instrs: Vec<Instr>,
    pub end: End,
}

/// Часть кода, выход из которой перехватывают. На обычный ход программы она ничего не
/// добавляет: в неё смотрим, только когда вызов вернул ошибку или его прерывают.
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    /// Область вокруг. Код самого перехвата лежит уже в ней.
    pub outer: Option<RegionId>,
    pub kind: RegionKind,
    /// Сколько обходов этого вызова начали до области. Остальные при переходе заканчиваем.
    pub walks: usize,
}

/// Что область перехватывает и в какой блок после этого перейти.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionKind {
    /// Только ошибку, и кладёт её в эту переменную.
    Rescue { error: VarId, handler: BlockId },
    /// Код, после которого выполняется `finally`: любой выход. Он ждёт, пока закончится тело.
    Finally { body: BlockId },
    /// Само тело `finally`. Ничего не перехватывает, но выход отсюда заменяет тот, который ждёт.
    /// `panic` заменить нельзя, он идёт дальше сам, а `exit` заменяет только `panic` или другой
    /// `exit`.
    FinallyBody,
    /// Сам вызов `find!`, без его аргументов: ошибка из него становится `panic`.
    Bang,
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
    /// Переход, который выходит из кода с `finally` или из самого `finally`.
    JumpOut(BlockId),
    /// То же для `return`.
    ReturnOut(VarId),
    /// Конец тела `finally`: продолжает выход, который ждал.
    Resume,
    /// `break` в блоке языка: прерывает вызов, которому передан блок, и даёт его результат.
    Break(VarId),
    /// `return` в блоке языка: завершает функцию, в тексте которой он написан.
    ReturnOuter(VarId),
    /// Бросает готовую ошибку. Её получает область вокруг, а если её нет, вызвавшая функция.
    Raise(VarId),
}

/// Переменная функции, внутри которой написан блок языка.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OuterVar {
    /// Сколько блоков языка между этим кодом и переменной, не меньше 1.
    pub level: usize,
    pub var: VarId,
}

/// Что взять из `Hash` при обходе. У массива и `Set` это всегда `Key`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemPart {
    Key,
    Value,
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

/// Что стоит в коде на месте значения.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Literal {
    /// Целое число.
    Int,
    /// Символ.
    Symbol,
    #[default]
    Other,
}

/// Как записаны аргументы. Какой метод или какую лямбду вызываем, видно только при запуске.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Written {
    /// Номера аргументов, где в коде стоит целое число.
    pub ints: Vec<usize>,
    /// Номера аргументов, где в коде стоит символ.
    pub symbols: Vec<usize>,
    /// Имена именованных аргументов по порядку. Они идут после обычных.
    pub labels: Vec<Rc<str>>,
}

impl Written {
    /// Добавляет аргумент с этим номером.
    pub fn add(&mut self, arg: usize, literal: Literal) {
        match literal {
            Literal::Int => self.ints.push(arg),
            Literal::Symbol => self.symbols.push(arg),
            Literal::Other => {}
        }
    }

    pub fn literal(&self, arg: usize) -> Literal {
        if self.ints.contains(&arg) {
            Literal::Int
        } else if self.symbols.contains(&arg) {
            Literal::Symbol
        } else {
            Literal::Other
        }
    }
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
        /// Что в коде стоит справа.
        literal: Literal,
    },
    /// Переводит значение в строку, как для вывода.
    Text(VarId),
    /// Переводит значение в строку, как внутри массива.
    Shown(VarId),
    /// Обычный вид объекта: его свой `to_s` не вызываем.
    Plain(VarId),
    /// `x.hash` у объекта: свой, а если его нет, то встроенный.
    Hash(VarId),
    /// Встроенный `hash` объекта: свой не вызываем.
    PlainHash(VarId),
    /// Тот же ли это объект.
    Same(VarId, VarId),
    /// Склеивает готовые строки.
    Concat(Vec<VarId>),
    /// Граница диапазона: то же значение, если это `Int`.
    Bound(VarId),
    /// Диапазон с этими границами, их уже проверил `Bound`.
    Range {
        /// `None` у `..5`
        start: Option<VarId>,
        /// `None` у `1..`
        end: Option<VarId>,
        exclusive: bool,
    },
    Array(Vec<VarId>),
    /// Новый `Hash` из этих ключей и значений.
    NewHash(Vec<(VarId, VarId)>),
    NewSet(Vec<VarId>),
    /// Новый массив из элементов этих массивов. Они больше никому не нужны и остаются пустыми.
    Join(Vec<VarId>),
    /// Новый `Set` из элементов этого массива.
    SetFrom(VarId),
    Tuple(Vec<VarId>),
    /// Останавливает программу, если это не кортеж из `count` частей. Результат никому не нужен.
    CheckTuple {
        value: VarId,
        count: usize,
        /// Есть у `a, b = ...`: места, как они написаны. Для массива `panic` покажет `a, b, *_`.
        places: Option<Rc<str>>,
    },
    /// То же для разбора с `*`: это массив или кортеж, и частей не меньше `count`.
    CheckParts {
        value: VarId,
        count: usize,
    },
    /// Копия части кортежа или массива с этим номером. Что она есть, уже проверил `CheckTuple`
    /// или `CheckParts`.
    Part {
        value: VarId,
        index: usize,
        /// Считаем с конца, у последней части номер 0.
        from_end: bool,
    },
    /// Новый массив из копий частей, кроме `before` первых и `after` последних.
    Rest {
        value: VarId,
        before: usize,
        after: usize,
    },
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
    /// Начинает обход массива, `Hash`, `Set` или диапазона, результат это его размер. До конца обхода размер не меняется.
    Walk {
        items: VarId,
        /// Есть, если в `for` два места: как они написаны, для текста `panic`.
        pair: Option<Rc<str>>,
    },
    /// Копия элемента с этим номером. Обход уже начали, номер меньше размера.
    Item {
        items: VarId,
        index: VarId,
        part: ItemPart,
    },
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
    /// Новый массив из элементов того, что стоит после `*` в вызове. Структуры в нём это копии.
    /// Элементов не больше, чем бывает аргументов.
    Splat(VarId),
    /// То же для `*` в `[ ]` и `Set[ ]`, без предела.
    Elements(VarId),
    /// Вызов, где есть `*items`: сколько в нём аргументов, видно только при запуске.
    Spread(Box<Spread>),
    /// Останавливает программу, если это структура: её `with` не бывает с `*`. Результат никому
    /// не нужен.
    CheckWith(VarId),
    /// Вариант `enum` с этими данными.
    Variant {
        of: EnumId,
        /// Номер варианта.
        variant: usize,
        data: Vec<VarId>,
    },
    // Проверки веток `in`. Результат `Bool`, значение чужого типа даёт `panic`.
    /// Равно ли значение литералу из ветки.
    IsLiteral {
        value: VarId,
        literal: VarId,
    },
    /// Лежит ли число в диапазоне из ветки, как у `include?`.
    InRange {
        value: VarId,
        range: VarId,
    },
    /// Тот ли это вариант или символ. `count` это сколько данных у него в ветке.
    IsVariant {
        value: VarId,
        name: Rc<str>,
        count: usize,
    },
    /// Структура ли это `class`, а если это класс, то его ли объект или объект наследника.
    IsClass {
        value: VarId,
        class: ClassId,
    },
    /// Та ли это ошибка. В `value` всегда ошибка: её поймал `rescue`.
    IsError {
        value: VarId,
        class: ClassId,
    },
    /// Данные варианта с этим номером. Какой это вариант, уже проверили.
    Data {
        value: VarId,
        index: usize,
    },
    /// Ни одна ветка не подошла этим значениям: останавливает программу.
    NoBranch {
        /// Функция, в которой стоят ветки. Нет у `case`.
        def: Option<Rc<str>>,
        values: Vec<VarId>,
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
        /// Что в коде стоит справа.
        literal: Literal,
    },
    /// То же значение, а если это `nil`, то `panic`.
    NotNil {
        value: VarId,
        /// Имя вызова вместе с `!`, для текста `panic`.
        name: Rc<str>,
        /// Есть, если метод выбирают при запуске: объект, у которого его вызвали. Можно ли
        /// вернуть `nil`, тоже видно только там.
        receiver: Option<VarId>,
    },
    /// Печатает готовую строку. Без неё печатает пустую.
    Puts(Option<VarId>),
    /// Ошибка для `raise`: запоминает его место, если её ещё не бросали. Другое значение
    /// останавливает программу.
    Raised(VarId),
    /// Останавливает программу, если `value` это `false` или `nil`. Место инструкции это
    /// условие. Результат `nil`.
    Assert {
        value: VarId,
        /// Есть, если условие это сравнение: обе его стороны, чтобы их показать.
        compared: Option<(BinaryOp, VarId, VarId)>,
    },
    /// Останавливает программу: блок `assert_raises` не бросил того, что ждали. Место инструкции
    /// это весь вызов.
    NoError {
        /// Имена типов через запятую.
        expected: Rc<str>,
        /// Ошибка, которую он бросил вместо этого.
        raised: Option<VarId>,
    },
    /// Останавливает программу с этой готовой строкой.
    Panic(VarId),
    /// Завершает программу с этим кодом. Если это не `Int`, то `panic`.
    Exit(VarId),
    /// Запись `dbg`: место инструкции, код из `expr` и готовая строка `text`.
    Dbg {
        /// Выражение внутри `dbg`.
        expr: Span,
        text: VarId,
    },
    /// Следующая строка ввода или `nil`.
    Gets,
    /// Метод ищем при запуске, по типу значения. Чтение поля через точку тоже здесь.
    Method {
        receiver: VarId,
        /// Без `!`.
        name: Rc<str>,
        /// Стоит ли после имени `!`: до вызова проверяем, что он там что-то меняет.
        bang: bool,
        args: Vec<VarId>,
        written: Written,
        block: Option<BlockSource>,
    },
}

/// Вызов с `*items`. За `Box`, чтобы остальные инструкции не стали больше.
#[derive(Clone, Debug, PartialEq)]
pub struct Spread {
    pub call: SpreadCall,
    pub args: Vec<VarId>,
    /// Номера аргументов с `*` по порядку. В этих переменных лежит то, что дал `Splat`.
    pub splats: Vec<usize>,
    /// Номера здесь тоже до раскладывания.
    pub written: Written,
    pub block: Option<BlockSource>,
}

/// Что вызвать с готовыми аргументами.
#[derive(Clone, Debug, PartialEq)]
pub enum SpreadCall {
    Function {
        func: FuncId,
        /// Для текста `panic`.
        name: Rc<str>,
        /// Есть у метода: его `self`.
        object: Option<VarId>,
        params: Vec<MethodParam>,
    },
    /// То же, что `InstrKind::Method`.
    Method {
        receiver: VarId,
        name: Rc<str>,
        bang: bool,
    },
    /// Блок, переданный функции на `level` блоков языка выше.
    Block { level: usize },
    /// Ничего: результат это массив из самих аргументов.
    Array,
}

impl InstrKind {
    /// Операция над готовыми значениями.
    pub fn binary(op: BinaryOp, left: VarId, right: VarId) -> Self {
        Self::Binary {
            op,
            left,
            right,
            literal: Literal::Other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
    /// `~`
    BitNot,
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
    /// `<<`: добавить элемент, а у `Int` сдвиг.
    Push,
    /// `>>`
    Shr,
    BitAnd,
    BitOr,
    BitXor,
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
            Self::Shr => ">>",
            Self::BitAnd => "&",
            Self::BitOr => "|",
            Self::BitXor => "^",
        }
    }
}

/// Ошибка до запуска и текст для `panic`. `title` это чей вызов, `named` говорит, что параметр
/// стоит после `*parts`.
pub fn missing_argument(title: &str, param: &str, named: bool) -> String {
    let advice = if named {
        format!(". Его передают по имени: `{param}: ...`")
    } else {
        String::new()
    };
    format!("в вызове {title} не хватает аргумента `{param}`{advice}")
}

/// То же, когда `*parts` передали как `parts: ...`.
pub fn rest_by_name(param: &str) -> String {
    format!("`*{param}` по имени не передать, пиши сами значения или массив со звёздочкой: `*list`")
}
