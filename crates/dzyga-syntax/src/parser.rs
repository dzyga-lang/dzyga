use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use crate::ast::{
    Arg, Begin, BlockArg, Body, Branch, Class, ClassKind, CodeBlock, Def, Enum, Expr, ExprKind,
    Field, FieldPattern, Group, GroupItem, GroupItemKind, GroupName, Label, Lambda, Let, Mark,
    Method, MethodName, Module, Param, Pattern, PatternKind, RescuePart, Slot, SlotKind, StrPiece,
    Test, Type, TypeKind, TypePath, Variant, VariantData,
};
use crate::{Error, Keyword, Op, Span, StrPart, Token, TokenKind, lex_at, ruby_hint};

/// Сколько выражений можно вложить друг в друга.
const MAX_DEPTH: usize = 128;
/// Сколько операторов или вызовов может быть в одной цепочке.
const MAX_CHAIN: usize = 1000;

/// Слова, с которых начинается объявление, если дальше имя.
const DECLARATIONS: &[&str] = &[
    "actor",
    "single",
    "main",
    "config",
    "supervisor",
    "decorator",
    "extend",
    "patch",
    "use",
    "shared",
];
/// Слова перед полем, `def` или объявлением.
const MODIFIERS: &[&str] = &[
    "private", "internal", "writable", "lazy", "abstract", "secret", "key",
];
/// Слова тестов. Своя функция с таким именем остаётся функцией, если это не само место слова.
const TEST_WORDS: &[&str] = &[
    "assert", "describe", "context", "it", "let", "before", "after",
];

const ONLY_LOCALS: &str = "когда слева от `=` несколько имён, это могут быть только переменные, `_` и такие же группы в скобках";
const INT_BOUND: &str = "границы диапазона в ветке это целые числа, остальное сравни в условии: \
                         `in n if n <= ...`";
const NO_END: &str = "после `..` нужен конец диапазона: `..5`";
const SPACES: &str = "вокруг `?` и `:` нужны пробелы: `a ? b : c`";
const NO_SECOND: &str = "после `?` нужны `:` и второе значение: `a ? b : c`";
const SHORT_TUPLE: &str = "в кортеже минимум два значения";
/// Чем была для `gone` часть кода, у которой свои `rescue` или `finally`, но нет `begin`.
const GUARDED: &str = "тела с `rescue` или `finally`";
const IN_GROUP: &str = "прямо в `describe` и `context` могут быть только `it`, `let`, `before`, \
                        `after`, `describe` и `context`";
/// Имя из `rescue e : NotFound`.
const RESCUED: &str = "`rescue`";

/// Разбирает файл. Если ошибок нет в тексте, но есть в разборе, вернёт только первую.
pub fn parse(source: &str) -> Result<Body, Vec<Error>> {
    parse_at(source, 0)
}

/// То же для файла, который начинается с `base`: оттуда считаем все места.
pub fn parse_at(source: &str, base: usize) -> Result<Body, Vec<Error>> {
    let trees = [parse_one(source, base)?];
    check_together(&trees)?;
    let [tree] = trees;
    Ok(tree.body)
}

/// Дерево одного из файлов проекта. Когда разобраны все, их проверяет `check_together`.
pub struct Tree {
    /// Начало файла среди остальных.
    pub start: usize,
    pub body: Body,
    /// Переменные, которые видны после последней строки, вместе с известными заранее.
    pub locals: Vec<String>,
    /// Чтения закрытых переменных и вызовы `assert(...)`, для которых в самом файле нет функции или
    /// метода.
    gone_reads: Vec<GoneRead>,
}

/// Почему текст не разобрали.
#[derive(Debug)]
pub struct Broken {
    pub errors: Vec<Error>,
    /// Не хватило текста: с продолжением он может стать верным.
    pub unfinished: bool,
}

/// Разбирает один файл проекта, который начинается с `base`.
pub fn parse_one(source: &str, base: usize) -> Result<Tree, Vec<Error>> {
    parse_part(source, base, &[]).map_err(|broken| broken.errors)
}

/// Разбирает часть программы, которую вводят по частям. `locals` это переменные из прошлых частей.
pub fn parse_part(source: &str, base: usize, locals: &[String]) -> Result<Tree, Broken> {
    let lexed = lex_at(source, base);
    if !lexed.errors.is_empty() {
        return Err(Broken {
            errors: lexed.errors,
            unfinished: lexed.unfinished,
        });
    }
    let tokens = without_comments(&lexed.tokens);
    let mut parser = Parser {
        source,
        base,
        own_words: own_words(&tokens),
        tokens,
        pos: 0,
        end: base + source.len(),
        ran_out: Cell::new(false),
        locals: locals.to_vec(),
        gone: Vec::new(),
        gone_reads: Vec::new(),
        in_def: false,
        on_class: false,
        modules: Vec::new(),
        in_module: false,
        level: 1,
        class_fields: None,
        parent: None,
        around: Vec::new(),
        no_do: false,
        depth: 0,
        command_at: None,
        part_at: None,
        case_body: None,
        lambda_raises: true,
        lets: Vec::new(),
        tests: HashSet::new(),
    };
    parser.program().map_err(|error| Broken {
        // Ошибка в самом конце кода значит, что дальше ждали что-то ещё.
        unfinished: parser.ran_out.get() || error.span.start == base + source.len(),
        errors: vec![*error],
    })
}

/// Проверяет чтения закрытых переменных и `assert(...)`: такое имя может быть функцией или методом
/// из любого файла. От каждого файла не больше одной ошибки.
pub fn check_together(trees: &[Tree]) -> Result<(), Vec<Error>> {
    check_from(trees, 0)
}

/// То же, когда к проверенным деревьям добавили последнее.
pub fn check_last(trees: &[Tree]) -> Result<(), Vec<Error>> {
    check_from(trees, trees.len() - 1)
}

/// `first` это номер первого дерева, которое ещё не проверяли.
fn check_from(trees: &[Tree], first: usize) -> Result<(), Vec<Error>> {
    if trees[first..].iter().all(|tree| tree.gone_reads.is_empty()) {
        return Ok(());
    }
    let functions = functions_by_name(trees);
    let classes = classes_by_name(trees);
    let mut errors = Vec::new();
    for (file, tree) in trees.iter().enumerate().skip(first) {
        let is_known = |read: &&GoneRead| {
            let mut found = functions.get(&*read.name).into_iter().flatten();
            // Функции модулей из своего файла уже проверил парсер. Вторая часть модуля в том же
            // файле это ошибка, о ней скажет перевод в IR.
            found.any(|function| {
                function.is_visible_in(&read.modules)
                    && (function.modules.is_empty() || function.file != file)
            }) || is_inherited(&classes, read)
        };
        let unknown = tree.gone_reads.iter().find(|read| !is_known(read));
        errors.extend(unknown.map(|read| read.error.clone()));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

fn without_comments(tokens: &[Token]) -> Vec<Token> {
    let code = tokens
        .iter()
        .filter(|t| !matches!(t.kind, TokenKind::Comment(_)));
    code.cloned().collect()
}

/// Слова тестов, которые файл объявляет сам.
fn own_words(tokens: &[Token]) -> Vec<&'static str> {
    let mut own = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        if token.kind != TokenKind::Keyword(Keyword::Def) {
            continue;
        }
        // После `def self.` имя стоит на два токена дальше.
        let dot = tokens.get(at + 2).map(|t| &t.kind) == Some(&TokenKind::Op(Op::Dot));
        let name = tokens.get(if dot { at + 3 } else { at + 1 });
        if let Some(TokenKind::Name(name)) = name.map(|t| &t.kind) {
            own.extend(TEST_WORDS.iter().filter(|word| *word == name));
        }
    }
    own
}

type Parsed<T> = Result<T, Box<Error>>;

struct Parser<'a> {
    source: &'a str,
    /// Начало файла среди остальных. Текст по месту берёт только `text`.
    base: usize,
    tokens: Vec<Token>,
    pos: usize,
    /// Где кончается код, который сейчас читаем: конец файла или `#{}`.
    end: usize,
    /// Ошибка разбора в том, что кончился текст, хотя её место раньше.
    ran_out: Cell<bool>,
    /// Переменные и параметры, видимые в этом месте.
    locals: Vec<String>,
    /// Переменные из уже закрытых тел и чем было это тело: `if` в кавычках или `блока`.
    gone: Vec<(String, &'static str)>,
    /// Где такое имя прочитали снаружи. Ошибка, если это не функция из файла. Здесь же `assert(...)`.
    gone_reads: Vec<GoneRead>,
    in_def: bool,
    /// Внутри `def self.`: объекта там нет.
    on_class: bool,
    /// Имена модулей вокруг, снаружи внутрь.
    modules: Vec<String>,
    /// Прямо в модуле. У класса внутри модуля вместо этого есть `class_fields`.
    in_module: bool,
    /// Глубина, на которой стоит то, что написано прямо в файле, модуле или классе.
    level: usize,
    /// Есть внутри класса: имена всех его полей, и тех, что ниже.
    class_fields: Option<Vec<String>>,
    /// Последнее имя в пути родителя у класса, который сейчас читаем.
    parent: Option<String>,
    /// Циклы, блоки и лямбды вокруг, последний самый близкий.
    around: Vec<Around>,
    /// Слово `do` здесь не наше: его ждёт вызов без скобок, или это заголовок цикла.
    no_do: bool,
    depth: usize,
    /// Номер токена, с которого можно начать вызов без скобок.
    command_at: Option<usize>,
    /// Номер токена, с которого начинается часть `?:`, если мы внутри неё.
    part_at: Option<usize>,
    /// Глубина команд прямо в теле ветки `case`, если мы в нём.
    case_body: Option<usize>,
    /// Относится ли `raises` к типу лямбды. В результате `def` без скобок это ошибки `def`.
    lambda_raises: bool,
    /// Какие слова из `TEST_WORDS` в файле объявлены через `def`.
    own_words: Vec<&'static str>,
    /// Имена `let` из групп вокруг, и тех, что ниже.
    lets: Vec<String>,
    /// Названия тестов, которые уже встретились в этой группе или прямо в файле.
    tests: HashSet<String>,
}

/// Чтение переменной, которой здесь уже нет, или `assert(...)`.
struct GoneRead {
    name: String,
    /// Модули вокруг, снаружи внутрь.
    modules: Vec<String>,
    /// Родитель класса, в тексте которого оно стоит: имя может быть и оттуда.
    parent: Option<String>,
    /// Стоит ли оно в классе, который ещё не дочитали. Во вложенном классе методов внешнего нет.
    in_class: bool,
    error: Error,
}

/// К чему относятся `break` и `next`.
#[derive(Clone, Copy, PartialEq)]
enum Around {
    Loop,
    Block,
    /// Прямо в лямбде они не работают.
    Lambda,
}

/// Чьи места читаем: от этого зависит, какие имена можно занять.
#[derive(Clone, Copy, PartialEq)]
enum Owner {
    /// Имя, которое видно вокруг, занять нельзя.
    Block,
    /// Имя снаружи занять можно, внутри цикла это другая переменная.
    For,
    /// Переменная, которая уже есть, получит новое значение.
    Assign,
}

/// Аргументы вызова.
#[derive(Default)]
struct Args {
    list: Vec<Arg>,
    /// `&double`
    block: Option<BlockArg>,
}

impl Parser<'_> {
    fn program(&mut self) -> Parsed<Tree> {
        let body = self.statements()?;
        if self.at_keyword(Keyword::In) {
            return self.lost_branch();
        }
        if self.at_handler() {
            return self.lost_handler();
        }
        if self.peek().is_some() {
            return self.unexpected();
        }
        Ok(Tree {
            start: self.base,
            body,
            locals: std::mem::take(&mut self.locals),
            gone_reads: std::mem::take(&mut self.gone_reads),
        })
    }

    /// Команды до слова, которое закрывает тело, или до конца файла.
    fn statements(&mut self) -> Parsed<Body> {
        self.with_do(true, Self::statement_list)
    }

    fn statement_list(&mut self) -> Parsed<Body> {
        let mut body = Vec::new();
        self.skip_newlines();
        while self.peek().is_some() && !self.at_body_end() {
            body.push(self.statement()?);
            if self.at_body_end() {
                break;
            }
            self.end_of_line()?;
            self.skip_newlines();
        }
        Ok(body)
    }

    /// Тело конструкции. Переменные, созданные внутри, снаружи не видны.
    fn body(&mut self, word: &'static str) -> Parsed<Body> {
        let visible = self.locals.len();
        let body = self.statements()?;
        self.forget_locals(visible, word);
        Ok(body)
    }

    fn forget_locals(&mut self, visible: usize, word: &'static str) {
        let names = self.locals.drain(visible..);
        self.gone.extend(names.map(|name| (name, word)));
    }

    fn at_body_end(&self) -> bool {
        let word = matches!(
            self.peek(),
            Some(TokenKind::Keyword(
                Keyword::End
                    | Keyword::Else
                    | Keyword::Elsif
                    | Keyword::Rescue
                    | Keyword::Finally
                    | Keyword::In
            ))
        );
        word || self.at_closing_bracket()
    }

    /// Читает часть кода, где `do` можно или нельзя отдать вызову.
    fn with_do<T>(
        &mut self,
        allowed: bool,
        read: impl FnOnce(&mut Self) -> Parsed<T>,
    ) -> Parsed<T> {
        let outer = std::mem::replace(&mut self.no_do, !allowed);
        let result = read(self);
        self.no_do = outer;
        result
    }

    fn end_of_line(&mut self) -> Parsed<()> {
        match self.peek() {
            None => Ok(()),
            Some(TokenKind::Newline) => {
                self.pos += 1;
                Ok(())
            }
            Some(_) => self.unexpected(),
        }
    }

    /// `end` для конструкции, которая началась со слова `word`.
    fn close(&mut self, word: Span) -> Parsed<()> {
        if self.eat_keyword(Keyword::End) {
            return Ok(());
        }
        if self.peek().is_none() {
            self.note_end();
            let name = self.text(word);
            return fail(word, format!("не хватает `end` для `{name}`"));
        }
        if self.at_handler() {
            return self.lost_handler();
        }
        if self.at_keyword(Keyword::In) {
            return self.lost_branch();
        }
        self.unexpected()
    }

    // Команды

    fn statement(&mut self) -> Parsed<Expr> {
        self.enter()?;
        let start = self.start();
        let visible = self.locals.len();
        self.no_dots_first()?;
        self.no_when()?;
        let mut statement = match self.peek() {
            Some(TokenKind::Keyword(Keyword::Def)) => {
                let (def, span) = self.def()?;
                let kind = ExprKind::Def(Box::new(def));
                Expr { kind, span }
            }
            Some(TokenKind::Keyword(Keyword::While)) => self.while_loop()?,
            Some(TokenKind::Keyword(Keyword::For)) => self.for_loop()?,
            Some(TokenKind::Keyword(
                Keyword::Return | Keyword::Break | Keyword::Next | Keyword::Raise,
            )) => self.exit()?,
            Some(TokenKind::Name(word)) if self.at_test_word(word) => self.test_word()?,
            _ if self.at_type_declaration() => self.type_declaration()?,
            _ => self.assignment()?,
        };
        let declaration = matches!(
            statement.kind,
            ExprKind::Def(_)
                | ExprKind::Class(_)
                | ExprKind::Enum(_)
                | ExprKind::Module(_)
                | ExprKind::Test(_)
                | ExprKind::Group(_)
        );
        if !declaration && self.eat_keyword(Keyword::If) {
            if let ExprKind::Assign {
                target,
                op: Op::Assign,
                ..
            } = &statement.kind
                && let ExprKind::Name(name) = &target.kind
                && !self.is_field(name)
            {
                return fail(
                    target.span,
                    format!(
                        "`{name}` больше нигде не видна, напиши `{name} = if ... then ... end`"
                    ),
                );
            }
            if let ExprKind::Unpack { slots, .. } = &statement.kind {
                let created = &self.locals[visible..];
                let mut names = slots.iter().flat_map(Slot::names);
                if let Some((name, span)) = names.find(|(n, _)| created.iter().any(|c| c == n)) {
                    let message = format!("`{name}` больше нигде не видна, создай её выше");
                    return fail(span, message);
                }
            }
            let condition = self.value()?;
            statement = Expr {
                kind: ExprKind::If {
                    branches: vec![(condition, vec![statement])],
                    otherwise: None,
                },
                span: self.span_from(start),
            };
        }
        self.depth -= 1;
        Ok(statement)
    }

    // Отдельно от `statement`, чтобы вложенные команды занимали меньше стека.
    /// `return`, `break`, `next` или `raise`.
    /// Ошибка, если строка начинается с `..`: так пишут продолжение прошлой строки.
    fn no_dots_first(&self) -> Parsed<()> {
        let first = self.pos == 0 || self.tokens[self.pos - 1].kind == TokenKind::Newline;
        if !(first && self.at_range()) {
            return Ok(());
        }
        let message = "строка не может начинаться с `..`: возьми диапазон в скобки, `(..5)`, \
                       или перенеси `..` на прошлую строку";
        fail(self.span(), message)
    }

    fn exit(&mut self) -> Parsed<Expr> {
        match self.peek() {
            Some(TokenKind::Keyword(Keyword::Break)) => self.leave(ExprKind::Break),
            Some(TokenKind::Keyword(Keyword::Next)) => self.leave(ExprKind::Next),
            Some(TokenKind::Keyword(Keyword::Raise)) => self.raise(),
            _ => self.return_value(),
        }
    }

    fn at_type_declaration(&self) -> bool {
        matches!(
            self.peek(),
            Some(TokenKind::Keyword(
                Keyword::Class | Keyword::Struct | Keyword::Enum | Keyword::Module
            ))
        ) || self.is_error(self.pos)
    }

    /// `class`, `struct`, `enum`, `module` или `error`.
    fn type_declaration(&mut self) -> Parsed<Expr> {
        match self.peek() {
            Some(TokenKind::Keyword(Keyword::Class)) => self.class(ClassKind::Class),
            Some(TokenKind::Keyword(Keyword::Struct)) => self.class(ClassKind::Struct),
            Some(TokenKind::Keyword(Keyword::Enum)) => self.enumeration(),
            Some(TokenKind::Keyword(Keyword::Module)) => self.module(),
            _ => self.class(ClassKind::Error),
        }
    }

    /// Начинается ли с этого токена `error NotFound`. В остальных местах `error` это обычное
    /// имя, в том числе в `error NotFound.new` и `error LIMIT, 5`.
    fn is_error(&self, at: usize) -> bool {
        let kind = |at: usize| self.tokens.get(at).map(|t| &t.kind);
        matches!(kind(at), Some(TokenKind::Name(word)) if word == "error")
            && matches!(kind(at + 1), Some(TokenKind::Const(_)))
            && self.tokens[at + 1].space_before
            && !matches!(
                kind(at + 2),
                Some(TokenKind::Op(
                    Op::Dot | Op::SafeDot | Op::Comma | Op::LBracket
                ))
            )
    }

    /// `error timeout`, а дальше только поля и `end`: так объявляют, а не вызывают.
    fn is_error_in_lowercase(&self) -> bool {
        let kind = |at: usize| self.tokens.get(at).map(|t| &t.kind);
        let newline = Some(&TokenKind::Newline);
        if self.in_def
            || self.depth > self.level
            || !matches!(kind(self.pos), Some(TokenKind::Name(word)) if word == "error")
            || !matches!(kind(self.pos + 1), Some(TokenKind::Name(_)))
            || kind(self.pos + 2) != newline
        {
            return false;
        }
        let mut at = self.pos + 2;
        loop {
            while kind(at) == newline {
                at += 1;
            }
            let field = matches!(kind(at), Some(TokenKind::Name(_)))
                && kind(at + 1) == Some(&TokenKind::Op(Op::Colon));
            if !field {
                return kind(at) == Some(&TokenKind::Keyword(Keyword::End));
            }
            while kind(at).is_some_and(|kind| *kind != TokenKind::Newline) {
                at += 1;
            }
        }
    }

    // Ошибки

    fn raise(&mut self) -> Parsed<Expr> {
        let start = self.start();
        let value = self.raised(true)?;
        if self.at_op(Op::Comma) {
            let name = match value.kind {
                ExprKind::Const(_) | ExprKind::Path { .. } => self.text(value.span),
                _ => "NotFound",
            };
            let message = format!("текст передают в `new`: `raise {name}.new(message: ...)`");
            return fail(self.span(), message);
        }
        Ok(self.expr(start, ExprKind::Raise(value)))
    }

    /// `raise` и ошибка после него. `command` говорит, можно ли там вызов без скобок.
    fn raised(&mut self, command: bool) -> Parsed<Box<Expr>> {
        let word = self.bump_span();
        if !self.starts_operand() {
            let message = "после `raise` нужна ошибка: `raise NotFound.new(...)`. Пойманную в \
                           `rescue e : Error` бросают дальше так: `raise e`";
            return fail(word, message);
        }
        let inside = command.then_some(self.pos);
        let outer = std::mem::replace(&mut self.command_at, inside);
        let value = Box::new(self.try_value()?);
        self.command_at = outer;
        if let ExprKind::Str(_) = value.kind {
            let message = "бросают только ошибку, а не строку. Для ошибки в коде есть \
                           `panic \"...\"`, для ожидаемой объяви свою `error`";
            return fail(value.span, message);
        }
        if self.at_keyword(Keyword::Rescue) {
            let message = "ловить в той же строке то, что сам бросил, нельзя";
            return fail(self.span(), message);
        }
        Ok(value)
    }

    // Эти функции отдельно от `binary`, чтобы вложенные выражения занимали меньше стека.
    fn join(&self, op: Op, left: Expr, right: Box<Expr>) -> Expr {
        let start = left.span.start;
        let left = Box::new(left);
        self.expr(start, ExprKind::Binary { op, left, right })
    }

    fn two_comparisons(&self) -> Parsed<Expr> {
        let message = "два сравнения подряд писать нельзя, соедини их через `&&`";
        fail(self.span(), message)
    }

    fn try_inside(&self) -> Parsed<Expr> {
        let message = "`try` посередине выражения берём в скобки: `(try ...)`";
        fail(self.span(), message)
    }

    /// `left ?? raise e`, `left || raise e` или `left && raise e`, стоим на `raise`. Ему
    /// достаётся всё до конца выражения.
    fn or_raise(&mut self, op: Op, left: Expr) -> Parsed<Expr> {
        self.enter()?;
        let raise = self.start();
        // В аргументе вызов без скобок писать нельзя и здесь.
        let first = self.pos + 1;
        let value = self.raised(self.command_at.is_some())?;
        if op != Op::Coalesce {
            self.no_logic_after_raise(first)?;
        }
        let right = Box::new(self.expr(raise, ExprKind::Raise(value)));
        self.depth -= 1;
        Ok(self.join(op, left, right))
    }

    /// `raise e` в одной из частей `?:`.
    fn raise_in_part(&mut self) -> Parsed<Box<Expr>> {
        let start = self.start();
        let first = self.pos + 1;
        let outer = self.part_at.replace(first);
        let value = self.raised(false)?;
        self.part_at = outer;
        self.no_logic_after_raise(first)?;
        Ok(Box::new(self.expr(start, ExprKind::Raise(value))))
    }

    /// Ошибка, если в том, что досталось `raise`, вне скобок есть `&&`, `||` или `?:`: в Ruby
    /// `a && raise(e) || b` читается иначе. `first` это номер токена после `raise`.
    fn no_logic_after_raise(&self, first: usize) -> Parsed<()> {
        // Сколько скобок и тел с `end` открыто.
        let mut open = 0_usize;
        for at in first..self.pos {
            let before = &self.tokens[at - 1].kind;
            let label = self.tokens.get(at + 1);
            let label =
                label.is_some_and(|t| t.kind == TokenKind::Op(Op::Colon) && !t.space_before);
            // `x.end` и `if: 1` это имена.
            if label || matches!(before, TokenKind::Op(Op::Dot | Op::SafeDot)) {
                continue;
            }
            match self.tokens[at].kind {
                TokenKind::Op(Op::LParen | Op::LBracket | Op::LBrace) => open += 1,
                TokenKind::Op(Op::RParen | Op::RBracket | Op::RBrace)
                | TokenKind::Keyword(Keyword::End) => open = open.saturating_sub(1),
                TokenKind::Keyword(word) if self.opens_body(at, word) => open += 1,
                TokenKind::Op(Op::AndAnd | Op::OrOr | Op::Question) if open == 0 => {
                    let message = "`raise` забирает всё до конца выражения, поэтому часть с ним \
                                   возьми в скобки: `(a && raise e) || b`";
                    return fail(self.tokens[at].span, message);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn at_handler(&self) -> bool {
        self.at_keyword(Keyword::Rescue) || self.at_keyword(Keyword::Finally)
    }

    /// `rescue` или `finally` там, где их не бывает.
    fn lost_handler<T>(&self) -> Parsed<T> {
        let word = self.text(self.span());
        let message = format!(
            "`{word}` бывает в `begin` и в конце тела `def` и `do ... end`, здесь напиши `begin`"
        );
        fail(self.span(), message)
    }

    // Отдельно от `primary`, чтобы вложенные скобки занимали меньше стека.
    fn begin(&mut self) -> Parsed<Expr> {
        let word = self.bump_span();
        let visible = self.locals.len();
        let body = self.statements()?;
        let begin = self.handlers(body, visible, "`begin`")?;
        self.close(word)?;
        Ok(self.expr(word.start, ExprKind::Begin(begin)))
    }

    /// Тело `def`, блока или лямбды вместе с `rescue` и `finally` после него, если они есть.
    /// `visible` это сколько переменных было до тела, `word` чем оно станет для кода снаружи.
    fn guarded(&mut self, body: Body, visible: usize, word: &'static str) -> Parsed<Body> {
        if !self.at_handler() {
            return Ok(body);
        }
        let start = body.first().map_or(self.start(), |first| first.span.start);
        let gone = self.gone.len();
        let begin = self.handlers(body, visible, GUARDED)?;
        for (_, inside) in &mut self.gone[gone..] {
            if *inside == GUARDED {
                *inside = word;
            }
        }
        let mut read = self.tokens[..self.pos].iter().rev();
        let last = read.find(|t| t.kind != TokenKind::Newline);
        let end = last.expect("`rescue` или `finally` уже прочитали").span.end;
        let kind = ExprKind::Begin(begin);
        let span = Span { start, end };
        Ok(vec![Expr { kind, span }])
    }

    /// `rescue` и `finally` после тела. Переменные из одной части в других не видны.
    fn handlers(&mut self, body: Body, visible: usize, word: &'static str) -> Parsed<Box<Begin>> {
        self.forget_locals(visible, word);
        let mut begin = Box::new(Begin {
            body,
            rescues: Vec::new(),
            finally: None,
        });
        while self.at_handler() {
            let name = self.text(self.span());
            if self.tokens[self.pos - 1].kind != TokenKind::Newline {
                return fail(self.span(), format!("`{name}` пишем с новой строки"));
            }
            if begin.finally.is_some() {
                let message = if name == "finally" {
                    "`finally` здесь уже есть"
                } else {
                    "`finally` идёт последним, `rescue` пишем до него"
                };
                return fail(self.span(), message);
            }
            if self.eat_keyword(Keyword::Finally) {
                begin.finally = Some(self.body(word)?);
            } else {
                begin.rescues.push(self.rescue(word)?);
            }
        }
        if self.at_keyword(Keyword::Else) {
            let message = "`else` здесь нет, допиши эти строки в конец тела, до `rescue`";
            return fail(self.span(), message);
        }
        Ok(begin)
    }

    /// `rescue e : NotFound, Timeout` и команды после него.
    fn rescue(&mut self, word: &'static str) -> Parsed<RescuePart> {
        let rescue = self.bump_span();
        let name = self.rescue_name(rescue)?;
        let first = name.as_ref().map(|(name, _)| name.as_str());
        let types = self.rescue_types(first)?;
        let span = self.span_from(rescue.start);
        match self.peek() {
            None | Some(TokenKind::Newline) => {}
            Some(TokenKind::Op(Op::FatArrow)) => {
                let name = match self.tokens.get(self.pos + 1).map(|t| &t.kind) {
                    Some(TokenKind::Name(name)) => name,
                    _ => "e",
                };
                let types = self.type_texts(&types);
                let message = format!("имя пишем перед типом: `rescue {name} : {types}`");
                return fail(self.span(), message);
            }
            _ => return self.expected("новая строка"),
        }
        let visible = self.locals.len();
        self.locals
            .extend(name.iter().map(|(name, _)| name.clone()));
        let body = self.body(word)?;
        self.forget_locals(visible, RESCUED);
        Ok(RescuePart {
            name,
            types,
            body,
            span,
        })
    }

    /// Типы через запятую. `name` это имя перед первым, если оно есть.
    fn rescue_types(&mut self, name: Option<&str>) -> Parsed<Vec<TypePath>> {
        let mut types = vec![self.type_path("имя ошибки")?];
        while self.eat_op(Op::Comma) {
            self.skip_newlines();
            if !(matches!(self.peek(), Some(TokenKind::Name(_))) && self.next_is(Op::Colon)) {
                types.push(self.type_path("имя ошибки")?);
                continue;
            }
            let span = self.bump_span();
            self.pos += 1;
            if let Some(TokenKind::Const(_)) = self.peek() {
                types.push(self.type_path("имя ошибки")?);
            }
            let name = name.unwrap_or(self.text(span));
            let types = self.type_texts(&types);
            let message = format!(
                "имя у `rescue` одно, пиши его перед первым типом: `rescue {name} : {types}`"
            );
            return fail(span, message);
        }
        Ok(types)
    }

    fn type_texts(&self, types: &[TypePath]) -> String {
        let types: Vec<&str> = types.iter().map(|ty| self.text(ty.span)).collect();
        types.join(", ")
    }

    /// Имя и `:` после `rescue`, если они есть.
    fn rescue_name(&mut self, rescue: Span) -> Parsed<Option<(String, Span)>> {
        let span = self.span();
        let name = match self.peek() {
            None | Some(TokenKind::Newline | TokenKind::Op(Op::FatArrow)) => {
                let message = "после `rescue` нужен тип: `rescue Error` ловит любую ошибку, \
                               `rescue e : Error` ещё и даёт ей имя";
                return fail(rescue, message);
            }
            Some(TokenKind::Name(name)) => name.clone(),
            _ => return Ok(None),
        };
        self.pos += 1;
        if !self.at_op(Op::Colon) {
            let message = format!("после имени нужен тип: `rescue {name} : Error`");
            return fail(span, message);
        }
        if !self.space_before() {
            let message = format!("перед типом нужен пробел: `rescue {name} : Error`");
            return fail(self.span(), message);
        }
        self.pos += 1;
        if name == "_" {
            let types = self.rescue_types(None)?;
            let types = self.type_texts(&types);
            return fail(span, format!("если имя не нужно, пиши `rescue {types}`"));
        }
        if name.ends_with(['?', '!']) {
            return fail(span, "у переменной в имени не бывает `?` и `!`");
        }
        self.not_a_field(&name, span, "переменную")?;
        Ok(Some((name, span)))
    }

    fn while_loop(&mut self) -> Parsed<Expr> {
        let word = self.bump_span();
        let condition = Box::new(self.with_do(false, Self::value)?);
        self.newline_after_header()?;
        let body = self.loop_body("`while`")?;
        self.close(word)?;
        Ok(self.expr(word.start, ExprKind::While { condition, body }))
    }

    fn for_loop(&mut self) -> Parsed<Expr> {
        let word = self.bump_span();
        let mut names = Vec::new();
        let mut slots = vec![self.slot(Owner::For, &mut names)?];
        while self.eat_op(Op::Comma) {
            self.skip_newlines();
            if slots.len() == 2 {
                let message = "в `for` не больше двух имён, кортеж разбирают в скобках: \
                               `for (a, b, c) in ...`";
                return fail(self.span(), message);
            }
            slots.push(self.slot(Owner::For, &mut names)?);
        }
        if !self.eat_keyword(Keyword::In) {
            return self.expected("`in`");
        }
        let items = Box::new(self.with_do(false, Self::value)?);
        self.newline_after_header()?;
        let visible = self.locals.len();
        self.locals.extend(names);
        if slots.iter().any(|slot| slot.kind == SlotKind::Skip) {
            self.locals.push("_".to_string());
        }
        let body = self.loop_body("`for`")?;
        self.forget_locals(visible, "`for`");
        self.close(word)?;
        Ok(self.expr(word.start, ExprKind::For { slots, items, body }))
    }

    fn newline_after_header(&mut self) -> Parsed<()> {
        if self.at_newline() {
            return Ok(());
        }
        self.expected("новая строка")
    }

    fn loop_body(&mut self, word: &'static str) -> Parsed<Body> {
        self.around.push(Around::Loop);
        let body = self.body(word)?;
        self.around.pop();
        Ok(body)
    }

    fn return_value(&mut self) -> Parsed<Expr> {
        let start = self.bump_span().start;
        let value = self.optional_value()?;
        if let Some(value) = &value {
            self.no_loose_tuple("return ", value.span.start)?;
        }
        Ok(self.expr(start, ExprKind::Return(value)))
    }

    /// Значение после `return`, `break` или `next`, если оно есть.
    fn optional_value(&mut self) -> Parsed<Option<Box<Expr>>> {
        if !self.starts_operand() && !self.at_range() {
            return Ok(None);
        }
        Ok(Some(Box::new(self.value()?)))
    }

    /// `break` или `next`.
    fn leave(&mut self, kind: fn(Option<Box<Expr>>) -> ExprKind) -> Parsed<Expr> {
        let word = self.bump_span();
        let Some(around) = self.around.last().copied() else {
            return fail(word, format!("`{}` вне цикла и блока", self.text(word)));
        };
        if around == Around::Lambda {
            let word_text = self.text(word);
            let message = format!("`{word_text}` в лямбде нет, выйти из неё можно через `return`");
            return fail(word, message);
        }
        let value = self.optional_value()?;
        if value.is_some() && around == Around::Loop {
            let message = format!("значение у `{}` бывает только в блоке", self.text(word));
            return fail(self.span_from(word.start), message);
        }
        if let Some(value) = &value {
            let lead = format!("{} ", self.text(word));
            self.no_loose_tuple(&lead, value.span.start)?;
        }
        Ok(self.expr(word.start, kind(value)))
    }

    fn assignment(&mut self) -> Parsed<Expr> {
        self.reject_declaration()?;
        let start = self.start();
        if let Some(TokenKind::Name(_) | TokenKind::Const(_)) = self.peek()
            && let Some(colon) = self.tokens.get(self.pos + 1)
            && colon.kind == TokenKind::Op(Op::Colon)
        {
            if !colon.space_before {
                let name = self.text(self.span());
                return fail(
                    colon.span,
                    format!("перед типом нужен пробел: `{name} : Int`"),
                );
            }
            let colon_span = colon.span;
            let target = self.primary()?;
            self.pos += 1;
            let ty = self.ty()?;
            if self.at_op(Op::Comma) && self.assigns_after_comma() {
                return fail(colon_span, "когда переменных несколько, тип у них не пишем");
            }
            if !self.at_op(Op::Assign) {
                return self.expected("`=` и значение переменной");
            }
            return self.assign(start, target, Some(ty));
        }
        if self.at_unpack() {
            return self.unpack();
        }
        let target = self.value()?;
        match self.peek() {
            Some(TokenKind::Op(op)) if is_assign(*op) => self.assign(start, target, None),
            Some(TokenKind::Op(Op::Comma)) if self.assigns_after_comma() => {
                fail(target.span, ONLY_LOCALS)
            }
            _ => {
                self.no_loose_tuple("", start)?;
                Ok(target)
            }
        }
    }

    /// Токены команды отсюда и до её конца, без того, что внутри скобок.
    fn rest_of_command(&self) -> Vec<&Token> {
        let mut found: Vec<&Token> = Vec::new();
        let mut open = 0_usize;
        for token in &self.tokens[self.pos..] {
            let outside = open == 0;
            match &token.kind {
                TokenKind::Op(Op::LParen | Op::LBracket | Op::LBrace) => open += 1,
                TokenKind::Op(Op::RParen | Op::RBracket | Op::RBrace) => {
                    if outside {
                        break;
                    }
                    open -= 1;
                    if open == 0 {
                        found.push(token);
                    }
                }
                // После запятой команда продолжается на новой строке.
                TokenKind::Newline if outside => {
                    if found
                        .last()
                        .is_none_or(|t| t.kind != TokenKind::Op(Op::Comma))
                    {
                        break;
                    }
                    continue;
                }
                TokenKind::Keyword(
                    Keyword::If
                    | Keyword::Do
                    | Keyword::Then
                    | Keyword::In
                    | Keyword::Else
                    | Keyword::Elsif
                    | Keyword::Rescue
                    | Keyword::Finally
                    | Keyword::End,
                ) if outside => break,
                _ => {}
            }
            if outside {
                found.push(token);
            }
        }
        found
    }

    /// Есть ли в этой команде запятая, а после неё `=`, `+=` или другое присваивание.
    fn assigns_after_comma(&self) -> bool {
        let rest = self.rest_of_command();
        let mut after = rest
            .iter()
            .skip_while(|t| t.kind != TokenKind::Op(Op::Comma));
        after.any(|t| matches!(t.kind, TokenKind::Op(op) if is_assign(op)))
    }

    /// Начинается ли здесь `a, b = t`, `(a, b), c = t` или `*a, b = t`.
    fn at_unpack(&self) -> bool {
        match self.peek() {
            Some(TokenKind::Name(_)) => self.next_is(Op::Comma) && self.assigns_after_comma(),
            Some(TokenKind::Op(Op::LParen)) => {
                // Дальше сразу идёт закрывающая скобка: то, что внутри, пропущено.
                let after = self.rest_of_command().get(2).map(|t| &t.kind);
                after == Some(&TokenKind::Op(Op::Comma)) && self.assigns_after_comma()
            }
            Some(TokenKind::Op(Op::Star)) => {
                let rest = self.rest_of_command();
                rest.iter()
                    .any(|t| matches!(t.kind, TokenKind::Op(op) if is_assign(op)))
            }
            _ => false,
        }
    }

    /// `a, (b, _), *rest = t`
    fn unpack(&mut self) -> Parsed<Expr> {
        let start = self.start();
        let mut names = Vec::new();
        let mut slots: Vec<Slot> = Vec::new();
        loop {
            if !self.at_op(Op::Star) {
                slots.push(self.slot(Owner::Assign, &mut names)?);
            } else if slots.iter().any(|s| matches!(s.kind, SlotKind::Rest(_))) {
                return fail(self.span(), "слева от `=` бывает только одно место с `*`");
            } else {
                slots.push(self.rest_slot(&mut names)?);
            }
            if !self.eat_op(Op::Comma) {
                break;
            }
            self.skip_newlines();
        }
        match self.peek() {
            Some(TokenKind::Op(Op::Assign)) => self.pos += 1,
            Some(TokenKind::Op(op)) if is_assign(*op) => {
                let message = format!(
                    "`{}` работает с одной переменной, для нескольких есть только `=`",
                    op.text()
                );
                return fail(self.span(), message);
            }
            _ => return self.expected("`,` или `=`"),
        }
        self.skip_newlines();
        self.no_star_value()?;
        let value = Box::new(self.value()?);
        let lead = self.text(Span {
            start,
            end: value.span.start,
        });
        self.no_loose_tuple(lead, value.span.start)?;
        if let [only] = &slots[..] {
            return self.only_rest(only, value.span);
        }
        // Как в `x = x`: справа новых переменных ещё нет.
        names.retain(|name| !self.locals.contains(name));
        self.locals.extend(names);
        Ok(self.expr(start, ExprKind::Unpack { slots, value }))
    }

    /// `*rest` или `*_`, стоим на `*`.
    fn rest_slot(&mut self, names: &mut Vec<String>) -> Parsed<Slot> {
        let start = self.bump_span().start;
        let span = self.span();
        match self.peek() {
            Some(TokenKind::Name(_)) => {}
            Some(TokenKind::Op(op)) if *op == Op::Comma || is_assign(*op) => {
                let message = "после `*` нужно имя, а ненужное пропускает `*_`";
                return fail(self.span_from(start), message);
            }
            _ => {
                let message = "после `*` слева от `=` бывает только переменная или `_`";
                return fail(Span { start, ..span }, message);
            }
        }
        let name = self.assigned_name().map_err(|mut error| {
            error.span.start = start;
            error
        })?;
        if names.contains(&name) {
            return fail(span, format!("`{name}` здесь уже есть"));
        }
        let name = (name != "_").then_some(name);
        names.extend(name.clone());
        Ok(Slot {
            kind: SlotKind::Rest(name),
            span: self.span_from(start),
        })
    }

    /// `*a = items`: разбирать нечего.
    fn only_rest(&self, slot: &Slot, value: Span) -> Parsed<Expr> {
        let mut message = "вместе с `*` слева от `=` нужно ещё одно место".to_string();
        if let Some((name, _)) = slot.names().first() {
            let value = self.text(value);
            let value = if value.contains('\n') { "items" } else { value };
            message += &format!(", а копию коллекции даёт `{name} = [*{value}]`");
        }
        fail(slot.span, message)
    }

    /// `x = *items`: в Ruby это массив.
    fn no_star_value(&self) -> Parsed<()> {
        let next = self.tokens.get(self.pos + 1);
        if !self.at_op(Op::Star) || !next.is_some_and(|t| starts_expression(&t.kind)) {
            return Ok(());
        }
        let start = self.start();
        let end = self.rest_of_command().last().map_or(start, |t| t.span.end);
        let mut items = self.text(Span { start, end });
        if items.contains('\n') {
            items = "*items";
        }
        let message = format!("новый массив пишем в скобках: `[{items}]`");
        fail(self.span(), message)
    }

    /// Имя, `_` или группа в скобках. `names` это имена, которые уже заняты рядом.
    fn slot(&mut self, owner: Owner, names: &mut Vec<String>) -> Parsed<Slot> {
        let span = self.span();
        if self.at_op(Op::LParen) {
            return self.slot_group(owner, names);
        }
        let name = match owner {
            Owner::Block => self.new_param("блока")?,
            Owner::For => {
                let name = self.name("после `for` нужно имя переменной")?;
                no_bang(&name, span, "переменной")?;
                self.not_a_field(&name, span, "переменную")?;
                name
            }
            Owner::Assign => self.assigned_name()?,
        };
        if name == "_" {
            let kind = SlotKind::Skip;
            return Ok(Slot { kind, span });
        }
        // Повтор в блоке уже нашёл `new_param`.
        if owner != Owner::Block {
            if names.contains(&name) {
                return fail(span, format!("`{name}` здесь уже есть"));
            }
            names.push(name.clone());
        }
        let kind = SlotKind::Name(name);
        Ok(Slot { kind, span })
    }

    fn slot_group(&mut self, owner: Owner, names: &mut Vec<String>) -> Parsed<Slot> {
        self.enter()?;
        let start = self.bump_span().start;
        self.skip_newlines();
        let mut slots = Vec::new();
        while !self.eat_op(Op::RParen) {
            if self.at_op(Op::Star) {
                let message = "`*` в скобках не бывает: они разбирают кортеж, и частей в нём \
                               столько, сколько имён";
                return fail(self.span(), message);
            }
            slots.push(self.slot(owner, names)?);
            if slots.len() == 1 && self.at_op(Op::Comma) && self.next_is(Op::RParen) {
                self.pos += 1;
                continue;
            }
            self.comma_or(Op::RParen)?;
        }
        if slots.len() < 2 {
            let message = "в скобках минимум два имени: они разбирают кортеж";
            return fail(self.span_from(start), message);
        }
        self.depth -= 1;
        Ok(Slot {
            kind: SlotKind::Group(slots),
            span: self.span_from(start),
        })
    }

    /// Переменная слева от `=`, когда их там несколько.
    fn assigned_name(&mut self) -> Parsed<String> {
        let span = self.span();
        let name = self.name(ONLY_LOCALS)?;
        if name.ends_with(['?', '!']) {
            return fail(span, "сюда нельзя присвоить значение");
        }
        if self.at_op(Op::Colon) {
            let message = "когда переменных несколько, тип у них не пишем";
            return fail(self.span(), message);
        }
        let ends = match self.peek() {
            Some(TokenKind::Op(op)) => matches!(op, Op::Comma | Op::RParen) || is_assign(*op),
            other => matches!(other, None | Some(TokenKind::Newline)),
        };
        if !ends {
            return fail(span, ONLY_LOCALS);
        }
        self.not_a_let_target(&name, span)?;
        if self.locals.contains(&name) {
            self.not_a_field_param(&name, span)?;
        }
        self.not_a_field(&name, span, "переменную")?;
        Ok(name)
    }

    /// `1, 2` там, где нужно одно значение. `start` это начало первого, стоим после него.
    fn no_loose_tuple(&self, lead: &str, start: usize) -> Parsed<()> {
        if !self.at_op(Op::Comma) {
            return Ok(());
        }
        let rest = self.rest_of_command();
        let end = match rest.last() {
            Some(last) if last.kind != TokenKind::Op(Op::Comma) => last.span.end,
            _ => return self.unexpected(),
        };
        let span = Span { start, end };
        let mut example = format!("{lead}({})", self.text(span));
        if example.contains('\n') {
            example = "(a, b)".to_string();
        }
        fail(
            span,
            format!("несколько значений берём в скобки: `{example}`"),
        )
    }

    fn assign(&mut self, start: usize, target: Expr, ty: Option<Type>) -> Parsed<Expr> {
        let op = match self.peek() {
            Some(TokenKind::Op(op)) => *op,
            _ => return self.unexpected(),
        };
        if let ExprKind::Tuple(items) = &target.kind
            && let [first, .., last] = &items[..]
        {
            let names = self.text(Span {
                start: first.span.start,
                end: last.span.end,
            });
            let message = format!("слева от `=` скобки вокруг всех имён не нужны: `{names} = ...`");
            return fail(target.span, message);
        }
        // `(x) = 1` и `user.name() = 1`. Скобка в конце типа не мешает.
        if ty.is_none() && self.tokens[self.pos - 1].kind == TokenKind::Op(Op::RParen) {
            return fail(target.span, "сюда нельзя присвоить значение");
        }
        let mut new_local = None;
        if let ExprKind::Local(name) | ExprKind::Name(name) = &target.kind {
            self.not_a_let_target(name, target.span)?;
            if ty.is_some() {
                self.not_a_field(name, target.span, "переменную")?;
            }
            if matches!(target.kind, ExprKind::Local(_)) {
                self.not_a_field_param(name, target.span)?;
            }
        }
        match &target.kind {
            ExprKind::Local(name) | ExprKind::Name(name) if !name.ends_with(['?', '!']) => {
                if op == Op::Assign {
                    self.forget_gone_read(target.span);
                    new_local = Some(name.clone());
                }
            }
            ExprKind::Const(name) if op != Op::Assign => {
                return fail(target.span, format!("константу `{name}` менять нельзя"));
            }
            ExprKind::Const(_) | ExprKind::Index { .. } => {}
            ExprKind::Path { .. } => {
                let path = self.text(target.span);
                let message = format!("константу `{path}` снаружи ни создать, ни изменить нельзя");
                return fail(target.span, message);
            }
            ExprKind::Call {
                receiver: Some(_),
                safe: false,
                name,
                args,
                block: None,
            } if args.is_empty() && !name.ends_with(['?', '!']) => {}
            _ => return fail(target.span, "сюда нельзя присвоить значение"),
        }
        self.pos += 1;
        self.skip_newlines();
        if op == Op::Assign {
            self.no_star_value()?;
        }
        let value = Box::new(self.value()?);
        let lead = self.text(Span {
            start,
            end: value.span.start,
        });
        self.no_loose_tuple(lead, value.span.start)?;
        // Имя видно только после присваивания: в `x = x` справа ещё не эта переменная.
        if let Some(name) = new_local
            && !self.locals.contains(&name)
            && !self.is_field(&name)
        {
            self.locals.push(name);
        }
        let target = Box::new(target);
        Ok(self.expr(
            start,
            ExprKind::Assign {
                target,
                ty,
                op,
                value,
            },
        ))
    }

    /// Без этого `actor Account` прочитали бы как вызов `actor(Account)`.
    fn reject_declaration(&self) -> Parsed<()> {
        let Some(TokenKind::Name(word)) = self.peek() else {
            return Ok(());
        };
        let word = word.as_str();
        let next = self.tokens.get(self.pos + 1);
        if self.is_error_in_lowercase() {
            let span = next.map_or(self.span(), |t| t.span);
            return fail(span, "имя ошибки пишем с большой буквы: `error NotFound`");
        }
        let name_follows = next.is_some_and(|t| {
            t.space_before
                && matches!(
                    t.kind,
                    TokenKind::Name(_)
                        | TokenKind::Const(_)
                        | TokenKind::Keyword(
                            Keyword::Def
                                | Keyword::Class
                                | Keyword::Struct
                                | Keyword::Enum
                                | Keyword::Module
                                | Keyword::Mixin
                                | Keyword::Macro
                        )
                )
        });
        let declares = name_follows && (DECLARATIONS.contains(&word) || MODIFIERS.contains(&word));
        let taken = ["test", "stub"].contains(&word)
            && !self.locals.iter().any(|name| name == word)
            && next.is_some_and(|t| t.space_before && starts_expression(&t.kind));
        if declares && word == "lazy" {
            return fail(self.span(), "`lazy` бывает только у поля класса");
        }
        if taken && word == "test" {
            return fail(self.span(), "`test` бывает только прямо в файле");
        }
        if declares || taken {
            return self.unsupported(&format!("`{word}`"));
        }
        Ok(())
    }

    // Тесты

    /// Начинается ли здесь тест, группа или `assert`. `word` это имя, на котором стоим.
    fn at_test_word(&self, word: &str) -> bool {
        let Some(next) = self.tokens.get(self.pos + 1).filter(|t| t.space_before) else {
            return false;
        };
        let titled = matches!(next.kind, TokenKind::Str { .. } | TokenKind::Const(_));
        let is_local = || self.locals.iter().any(|name| name == word);
        let is_free = || !is_local() && !self.own_words.contains(&word);
        match word {
            "test" => starts_expression(&next.kind) && !is_local(),
            "assert" => {
                let condition = next.kind != TokenKind::Keyword(Keyword::If);
                condition && starts_expression(&next.kind) && !is_local()
            }
            "describe" => titled && (self.depth == 1 && self.at_group() || is_free()),
            "it" | "context" => titled && is_free(),
            "before" | "after" => {
                let opens = [TokenKind::Keyword(Keyword::Do), TokenKind::Op(Op::LBrace)];
                opens.contains(&next.kind) && is_free()
            }
            "let" => {
                let after = self.tokens.get(self.pos + 2).map(|t| &t.kind);
                let value = matches!(
                    after,
                    None | Some(TokenKind::Newline | TokenKind::Op(Op::Assign | Op::Colon))
                );
                matches!(next.kind, TokenKind::Name(_)) && value && is_free()
            }
            _ => false,
        }
    }

    /// Стоит ли после `describe` имя или строка, а сразу за ними `do`.
    fn at_group(&self) -> bool {
        let kind = |at: usize| self.tokens.get(at).map(|t| &t.kind);
        let mut at = self.pos + 1;
        match kind(at) {
            Some(TokenKind::Str { tag: None, .. }) => {}
            Some(TokenKind::Const(_)) => {
                while kind(at + 1) == Some(&TokenKind::Op(Op::ColonColon))
                    && matches!(kind(at + 2), Some(TokenKind::Const(_)))
                {
                    at += 2;
                }
            }
            _ => return false,
        }
        kind(at + 1) == Some(&TokenKind::Keyword(Keyword::Do))
    }

    /// Команда, которая начинается со слова из `at_test_word`.
    fn test_word(&mut self) -> Parsed<Expr> {
        let start = self.start();
        let word = self.text(self.span());
        let kind = match word {
            "assert" => return self.assert(),
            "test" | "describe" if self.depth > 1 => {
                return fail(self.span(), format!("`{word}` бывает только прямо в файле"));
            }
            "test" => ExprKind::Test(Box::new(self.test()?)),
            "describe" => {
                let outer = std::mem::take(&mut self.locals);
                let outer_gone = std::mem::take(&mut self.gone);
                let group = self.group()?;
                self.locals = outer;
                self.gone = outer_gone;
                ExprKind::Group(Box::new(group))
            }
            _ => {
                let message = format!("`{word}` бывает только внутри `describe`, прямо в группе");
                return fail(self.span(), message);
            }
        };
        Ok(self.expr(start, kind))
    }

    /// `assert` и условие.
    fn assert(&mut self) -> Parsed<Expr> {
        let start = self.bump_span().start;
        let outer = self.command_at.replace(self.pos);
        let condition = Box::new(self.try_value()?);
        self.command_at = outer;
        match self.peek() {
            Some(TokenKind::Op(Op::Comma)) => {
                let message = "у `assert` только условие, своего текста у него нет";
                return fail(self.span(), message);
            }
            Some(TokenKind::Op(op)) if is_assign(*op) => {
                let message = "`assert` проверяет условие, сравнивают через `==`";
                return fail(self.span(), message);
            }
            Some(TokenKind::Keyword(Keyword::Rescue)) => {
                let rescue = self.bump_span();
                self.arg_value()?;
                let mut value = self.text(self.span_from(condition.span.start));
                if value.contains('\n') {
                    value = "try load(5) rescue false";
                }
                let message = format!("условие с `rescue` берём в скобки: `assert ({value})`");
                return fail(rescue, message);
            }
            _ => {}
        }
        Ok(self.expr(start, ExprKind::Assert(condition)))
    }

    /// `assert` и `stub` внутри выражения. Имя `name` уже прочитали.
    fn inside_expression(&self, name: &str) -> Parsed<()> {
        if !matches!(name, "assert" | "stub")
            || !self.space_before()
            || !self.peek().is_some_and(starts_argument)
        {
            return Ok(());
        }
        let span = self.tokens[self.pos - 1].span;
        if name == "stub" {
            return fail(span, "пока не умею `stub`");
        }
        let message = "`assert` это отдельная команда, внутри выражения её не пишут";
        fail(span, message)
    }

    /// `assert(1 == 1)`, когда в файле своей функции нет. Она может быть в другом, поэтому об
    /// ошибке скажет `check_together`. Вызов уже прочитали.
    fn note_assert_call(&mut self, name: &str, start: usize) {
        if name != "assert" || self.own_words.contains(&name) {
            return;
        }
        let span = self.span_from(start);
        let text = self.text(span);
        let condition = text["assert(".len()..text.len() - 1].trim();
        let example = if condition.is_empty() || condition.contains('\n') {
            "a == b"
        } else {
            condition
        };
        let message = format!("`assert` пишем через пробел: `assert {example}`");
        self.note_unknown(name, Error { span, message });
    }

    /// `test "название" do ... end`, стоим на первом слове.
    fn test(&mut self) -> Parsed<Test> {
        let word = self.bump_span();
        let (name, name_span) = self.title(word)?;
        if !self.tests.insert(name.clone()) {
            return fail(name_span, format!("тест `{name}` здесь уже есть"));
        }
        self.open_body()?;
        let body = self.test_body(word)?;
        Ok(Test {
            name,
            name_span,
            body,
        })
    }

    /// Название в кавычках после слова `word`.
    fn title(&mut self, word: Span) -> Parsed<(String, Span)> {
        let span = self.span();
        let word = self.text(word);
        let Some(TokenKind::Str { tag: None, parts }) = self.peek() else {
            let message = format!("после `{word}` нужно название в кавычках: `{word} \"...\" do`");
            return fail(span, message);
        };
        let mut name = String::new();
        for part in parts {
            match part {
                StrPart::Text(text) => name.push_str(text),
                StrPart::Code(_) => return fail(span, "в названии не бывает `#{}`"),
            }
        }
        if name.is_empty() {
            return fail(span, "название не может быть пустым");
        }
        self.pos += 1;
        Ok((name, span))
    }

    /// `do` после названия.
    fn open_body(&mut self) -> Parsed<()> {
        if self.eat_op(Op::Comma) {
            self.skip_newlines();
            if self.at_label() {
                let name = self.text(self.span());
                return self.unsupported(&format!("`{name}:` после названия"));
            }
            return self.unsupported("аргументы после названия");
        }
        if !self.eat_keyword(Keyword::Do) {
            return self.expected("`do`");
        }
        if self.at_op(Op::Pipe) {
            return fail(self.span(), "параметров у этого `do` не бывает");
        }
        Ok(())
    }

    /// Команды теста, `before` или `after` и `end`. Переменных снаружи в нём не видно.
    fn test_body(&mut self, word: Span) -> Parsed<Body> {
        let outer = std::mem::take(&mut self.locals);
        let outer_gone = std::mem::take(&mut self.gone);
        let body = self.statements()?;
        let body = self.guarded(body, 0, "теста")?;
        self.close(word)?;
        self.locals = outer;
        self.gone = outer_gone;
        Ok(body)
    }

    /// `describe Account do ... end`, стоим на первом слове.
    fn group(&mut self) -> Parsed<Group> {
        self.enter()?;
        let word = self.bump_span();
        let (name, name_span) = if let Some(TokenKind::Const(_)) = self.peek() {
            let path = self.type_path("имя с большой буквы")?;
            (GroupName::Path(path.path), path.span)
        } else {
            let (name, span) = self.title(word)?;
            (GroupName::Text(name), span)
        };
        self.open_body()?;
        let visible = self.lets.len();
        self.lets.extend(self.find_lets());
        let outer_tests = std::mem::take(&mut self.tests);
        let mut lets = HashSet::new();
        let mut items = Vec::new();
        self.skip_newlines();
        while self.peek().is_some() && !self.at_keyword(Keyword::End) {
            let start = self.start();
            let kind = self.group_item(&mut lets)?;
            // Переменные из значения `let` дальше не видны.
            self.locals.clear();
            self.gone.clear();
            let span = self.span_from(start);
            items.push(GroupItem { kind, span });
            if self.at_keyword(Keyword::End) {
                break;
            }
            self.end_of_line()?;
            self.skip_newlines();
        }
        self.close(word)?;
        self.lets.truncate(visible);
        self.tests = outer_tests;
        self.depth -= 1;
        Ok(Group {
            name,
            name_span,
            items,
        })
    }

    /// Одна часть группы. `lets` это имена `let`, которые в ней уже встретились.
    fn group_item(&mut self, lets: &mut HashSet<String>) -> Parsed<GroupItemKind> {
        let span = self.span();
        let word = match self.peek() {
            Some(TokenKind::Name(word)) => word.as_str(),
            _ => return fail(span, IN_GROUP),
        };
        // `it = 5`, `before.call` и `let(5)` это обычный код.
        let next = self.tokens.get(self.pos + 1);
        let ordinary = next.is_some_and(|t| {
            matches!(t.kind, TokenKind::Op(op) if op != Op::LBrace && (op != Op::LParen || !t.space_before))
        });
        match word {
            "test" if !ordinary => {
                let message = format!("{IN_GROUP}. Тест здесь пишут через `it`");
                fail(span, message)
            }
            "it" if !ordinary => Ok(GroupItemKind::Test(self.test()?)),
            "let" if !ordinary => Ok(GroupItemKind::Let(self.let_value(lets)?)),
            "before" if !ordinary => Ok(GroupItemKind::Before(self.hook()?)),
            "after" if !ordinary => Ok(GroupItemKind::After(self.hook()?)),
            "describe" | "context" if !ordinary => Ok(GroupItemKind::Group(self.group()?)),
            _ => fail(span, IN_GROUP),
        }
    }

    /// `before do ... end` или `after do ... end`, стоим на первом слове.
    fn hook(&mut self) -> Parsed<Body> {
        let word = self.bump_span();
        if self.at_keyword(Keyword::Do)
            || self.at_op(Op::LBrace)
            || self.at_newline()
            || self.peek().is_none()
        {
            self.open_body()?;
            return self.test_body(word);
        }
        if self.at_label() {
            let name = self.text(self.span());
            return self.unsupported(&format!("`{name}:` у `{}`", self.text(word)));
        }
        self.unsupported(&format!("аргументы у `{}`", self.text(word)))
    }

    /// `let balance : Int = 100`, стоим на `let`.
    fn let_value(&mut self, known: &mut HashSet<String>) -> Parsed<Let> {
        let word = self.bump_span();
        let name_span = self.span();
        let name = match self.peek() {
            Some(TokenKind::Name(name)) if name != "_" => name.clone(),
            Some(TokenKind::Const(_)) => {
                let message = "имя `let` пишем с маленькой буквы: `let balance = 100`";
                return fail(name_span, message);
            }
            _ => {
                return fail(
                    word,
                    "после `let` нужны имя и значение: `let balance = 100`",
                );
            }
        };
        if name.ends_with(['?', '!']) {
            return fail(name_span, "у `let` в имени не бывает `?` и `!`");
        }
        if !known.insert(name.clone()) {
            let message = format!("`let {name}` в этой группе уже есть");
            return fail(name_span, message);
        }
        self.pos += 1;
        let mut ty = None;
        if self.at_op(Op::Colon) {
            if !self.space_before() {
                let message = format!("перед типом нужен пробел: `let {name} : Int = 0`");
                return fail(self.span(), message);
            }
            self.pos += 1;
            ty = Some(self.ty()?);
        }
        if self.peek().is_none() || self.at_newline() || self.at_keyword(Keyword::End) {
            let span = self.span_from(word.start);
            let text = self.text(span);
            return fail(span, format!("у `let` нужно значение: `{text} = ...`"));
        }
        if !self.eat_op(Op::Assign) {
            return self.expected("`=` и значение");
        }
        self.skip_newlines();
        let value = self.with_do(true, Self::value)?;
        let lead = self.text(Span {
            start: word.start,
            end: value.span.start,
        });
        self.no_loose_tuple(lead, value.span.start)?;
        Ok(Let {
            name,
            name_span,
            ty,
            value,
        })
    }

    /// Имена всех `let` прямо в группе, тело которой начинается здесь. Они нужны заранее:
    /// тест может стоять выше.
    fn find_lets(&self) -> Vec<String> {
        let mut names = Vec::new();
        // Сколько скобок и тел с `end` открыто.
        let mut open = 0_usize;
        let mut line_start = true;
        for (i, token) in self.tokens.iter().enumerate().skip(self.pos) {
            let next = self.tokens.get(i + 1);
            let label = next.is_some_and(|t| t.kind == TokenKind::Op(Op::Colon) && !t.space_before);
            match &token.kind {
                TokenKind::Newline => {
                    line_start = true;
                    continue;
                }
                TokenKind::Name(word) if line_start && open == 0 && word == "let" => {
                    if let Some(TokenKind::Name(name)) = next.map(|t| &t.kind) {
                        names.push(name.clone());
                    }
                }
                TokenKind::Op(Op::LParen | Op::LBracket | Op::LBrace) => open += 1,
                TokenKind::Keyword(word) if !label && self.opens_body(i, *word) => open += 1,
                TokenKind::Op(Op::RParen | Op::RBracket | Op::RBrace)
                | TokenKind::Keyword(Keyword::End)
                    if !label =>
                {
                    if open == 0 {
                        break;
                    }
                    open -= 1;
                }
                _ => {}
            }
            line_start = false;
        }
        names
    }

    fn is_let(&self, name: &str) -> bool {
        self.lets.iter().any(|known| known == name)
    }

    /// В `let` записать нельзя.
    fn not_a_let_target(&self, name: &str, span: Span) -> Parsed<()> {
        if !self.is_let(name) {
            return Ok(());
        }
        let message = format!(
            "`{name}` это `let`, менять его нельзя. Другое значение дают в `context`: \
             `let {name} = ...`"
        );
        fail(span, message)
    }

    // Функции

    /// Функция или метод и место от `def` до `end`.
    fn def(&mut self) -> Parsed<(Def, Span)> {
        let (_, def, span) = self.method()?;
        Ok((def, span))
    }

    /// То же и был ли после `def` `self.`.
    fn method(&mut self) -> Parsed<(bool, Def, Span)> {
        let word = self.bump_span();
        if self.in_def || self.depth > self.level {
            return fail(word, "`def` внутри другого кода писать нельзя");
        }
        self.on_class = self.def_self()?;
        let name_span = self.span();
        let mut name = match self.peek() {
            Some(TokenKind::Name(name)) => name.clone(),
            Some(TokenKind::Op(op)) if !is_punctuation(*op) => self.operator(*op)?,
            _ if self.on_class => return self.expected("имя метода"),
            _ => return self.expected("имя функции"),
        };
        if let Some(base) = name.strip_suffix('!') {
            let message = format!("`{name}` не объявляют: он сам получается из `def {base}`");
            return fail(name_span, message);
        }
        self.pos += 1;
        let is_operator = !name.starts_with(|c: char| c.is_alphabetic() || c == '_');
        if !is_operator && self.at_op(Op::Assign) && !self.space_before() {
            if self.class_fields.is_none() {
                let message = format!("сеттер `{name}=` бывает только в классе");
                return fail(name_span, message);
            }
            if name.ends_with('?') {
                return fail(name_span, "у сеттера в имени не бывает `?` и `!`");
            }
            self.pos += 1;
            name.push('=');
        }
        let outer = std::mem::take(&mut self.locals);
        let outer_gone = std::mem::take(&mut self.gone);
        self.in_def = true;
        let params = if self.at_op(Op::LParen) && !self.space_before() {
            self.params()?
        } else {
            Vec::new()
        };
        let mut result = None;
        if self.eat_op(Op::Colon) {
            let start = self.start();
            self.lambda_raises = false;
            let ty = self.ty()?;
            self.lambda_raises = true;
            // У типа в скобках место начинается после скобки.
            if matches!(ty.kind, TypeKind::Function { .. }) && ty.span.start == start {
                let text = self.text(ty.span);
                return fail(ty.span, format!("тип лямбды берём в скобки: `({text})`"));
            }
            result = Some(ty);
        }
        let raises = self.raises()?;
        let forall = self.forall()?;
        if !self.at_newline() {
            return self.expected("новая строка");
        }
        self.skip_newlines();
        if let Some(TokenKind::Name(word)) = self.peek()
            && ["requires", "ensures"].contains(&word.as_str())
            && let Some(next) = self.tokens.get(self.pos + 1)
            && next.space_before
            && starts_expression(&next.kind)
        {
            return self.unsupported(&format!("`{word}`"));
        }
        let visible = self.locals.len();
        let body = if self.at_keyword(Keyword::In) {
            vec![self.def_branches(word, &params)?]
        } else {
            self.statements()?
        };
        let body = self.guarded(body, visible, "функции")?;
        self.close(word)?;
        self.locals = outer;
        self.gone = outer_gone;
        self.in_def = false;
        let on_class = std::mem::take(&mut self.on_class);
        let def = Def {
            name,
            params,
            result,
            raises,
            forall,
            body,
        };
        Ok((on_class, def, self.span_from(word.start)))
    }

    /// Читает `self.` после `def`, если он там есть.
    fn def_self(&mut self) -> Parsed<bool> {
        // Без точки лексер считает `self` обычным именем.
        let found = match self.peek() {
            Some(TokenKind::Keyword(Keyword::SelfKw)) => true,
            Some(TokenKind::Name(name)) => name == "self",
            _ => false,
        };
        if !found {
            return Ok(false);
        }
        if self.class_fields.is_none() {
            let name = match self.tokens.get(self.pos + 2).map(|t| &t.kind) {
                Some(TokenKind::Name(name)) if self.next_is(Op::Dot) => name,
                _ => "имя",
            };
            let message = if self.in_module {
                format!("в модуле `self.` не нужен, пиши `def {name}`")
            } else {
                "`def self.` бывает только в классе и структуре".to_string()
            };
            return fail(self.span(), message);
        }
        self.pos += 1;
        if !self.eat_op(Op::Dot) {
            return self.expected("точка и имя метода");
        }
        Ok(true)
    }

    /// Оператор после `def`. Останавливается на его последнем токене.
    fn operator(&mut self, op: Op) -> Parsed<String> {
        let span = self.span();
        if self.class_fields.is_none() {
            return fail(span, "операторы бывают только в `class` и `struct`");
        }
        let text = op.text();
        match op {
            Op::Plus
            | Op::Minus
            | Op::Star
            | Op::Slash
            | Op::Percent
            | Op::EqEq
            | Op::Compare
            | Op::Shl => Ok(text.into()),
            Op::LBracket => {
                let tight = |t: Option<&Token>, op: Op| {
                    t.is_some_and(|t| t.kind == TokenKind::Op(op) && !t.space_before)
                };
                if !tight(self.tokens.get(self.pos + 1), Op::RBracket) {
                    return fail(span, "этот оператор пишем слитно: `[]`");
                }
                self.pos += 1;
                if self.next_is(Op::Assign) {
                    self.pos += 1;
                    if self.space_before() {
                        return fail(self.span(), "этот оператор пишем слитно: `[]=`");
                    }
                    return Ok("[]=".into());
                }
                Ok("[]".into())
            }
            Op::NotEq => fail(span, "`!=` не определяют, он получается из `==`"),
            Op::Less | Op::LessEq | Op::Greater | Op::GreaterEq => fail(
                span,
                format!("`{text}` не определяют, он получается из `<=>`"),
            ),
            _ => fail(span, format!("оператор `{text}` определить нельзя")),
        }
    }

    // Модули

    fn module(&mut self) -> Parsed<Expr> {
        let word = self.span();
        if self.in_def || self.depth > self.level {
            return self.nested_declaration();
        }
        self.pos += 1;
        let name_span = self.span();
        let name = match self.peek() {
            Some(TokenKind::Const(name)) => name.clone(),
            Some(TokenKind::Name(_)) => {
                let message = "имя модуля пишем с большой буквы: `module Shop`";
                return fail(name_span, message);
            }
            _ => return self.expected("имя модуля"),
        };
        self.pos += 1;
        self.no_path("module", &name)?;
        self.newline_after_header()?;
        self.skip_newlines();

        let outer = std::mem::take(&mut self.locals);
        let outer_gone = std::mem::take(&mut self.gone);
        let outer_reads = self.gone_reads.len();
        let outer_module = std::mem::replace(&mut self.in_module, true);
        self.modules.push(name.clone());
        let outer_level = std::mem::replace(&mut self.level, self.depth + 1);
        let mut body = Vec::new();
        while self.peek().is_some() && !self.at_keyword(Keyword::End) {
            self.enter()?;
            body.push(self.module_member()?);
            self.depth -= 1;
            self.end_of_line()?;
            self.skip_newlines();
        }
        self.close(word)?;
        self.locals = outer;
        self.gone = outer_gone;
        self.modules.pop();
        self.in_module = outer_module;
        self.level = outer_level;
        // Имя из закрытого тела может быть и функцией этого модуля.
        let reads = self.gone_reads.split_off(outer_reads);
        let unknown = reads.into_iter().filter(|read| !has_def(&body, &read.name));
        self.gone_reads.extend(unknown);
        let module = Module {
            name,
            name_span,
            body,
        };
        Ok(self.expr(word.start, ExprKind::Module(Box::new(module))))
    }

    fn module_member(&mut self) -> Parsed<Expr> {
        match self.mark() {
            Some((Mark::Private, span)) => {
                return fail(span, "`private` бывает только в классе и структуре");
            }
            Some((Mark::Writable, span)) => return fail(span, "`writable` бывает только у поля"),
            None => {}
        }
        self.reject_declaration()?;
        match self.peek() {
            Some(TokenKind::Keyword(Keyword::Def)) => {
                let (def, span) = self.def()?;
                let kind = ExprKind::Def(Box::new(def));
                Ok(Expr { kind, span })
            }
            _ if self.at_type_declaration() => self.type_declaration(),
            Some(TokenKind::Keyword(
                word @ (Keyword::Mixin | Keyword::Macro | Keyword::Include),
            )) => self.unsupported(&format!("`{}` внутри модуля", word.text())),
            _ if self.at_constant() => self.assignment(),
            Some(TokenKind::Name(name)) if ruby_hint(name).is_some() => self.ruby_word(self.span()),
            _ => fail(
                self.span(),
                "прямо в модуле могут быть только `def`, константы, классы, структуры, `enum`, `error` и модули",
            ),
        }
    }

    /// Имя с большой буквы, а за ним тип или присваивание.
    fn at_constant(&self) -> bool {
        let next = self.tokens.get(self.pos + 1).map(|t| &t.kind);
        matches!(self.peek(), Some(TokenKind::Const(_)))
            && matches!(next, Some(TokenKind::Op(op)) if *op == Op::Colon || is_assign(*op))
    }

    /// `module Shop::Cart` и `class Shop::Item` так не пишут. Стоим после первого имени.
    fn no_path(&self, word: &str, first: &str) -> Parsed<()> {
        if !self.at_op(Op::ColonColon) {
            return Ok(());
        }
        let name = match self.tokens.get(self.pos + 1).map(|t| &t.kind) {
            Some(TokenKind::Const(name)) => name,
            _ => "Имя",
        };
        fail(
            self.span(),
            format!("в имени здесь нет `::`, пиши `{word} {name}` внутри `module {first}`"),
        )
    }

    // Классы, структуры и `error`

    fn class(&mut self, kind: ClassKind) -> Parsed<Expr> {
        let word = self.span();
        if self.in_def || self.depth > self.level {
            return self.nested_declaration();
        }
        self.pos += 1;
        let name_span = self.span();
        let name = match self.peek() {
            Some(TokenKind::Const(name)) => name.clone(),
            Some(TokenKind::Name(_)) => {
                let message = match kind {
                    ClassKind::Class => "имя класса пишем с большой буквы: `class User`",
                    ClassKind::Struct => "имя структуры пишем с большой буквы: `struct Point`",
                    ClassKind::Error => "имя ошибки пишем с большой буквы: `error NotFound`",
                };
                return fail(name_span, message);
            }
            _ => {
                return self.expected(match kind {
                    ClassKind::Class => "имя класса",
                    ClassKind::Struct => "имя структуры",
                    ClassKind::Error => "имя ошибки",
                });
            }
        };
        self.pos += 1;
        self.no_path(self.text(word), &name)?;
        if kind == ClassKind::Struct && self.at_op(Op::Less) {
            return fail(self.span(), "у `struct` нет наследования");
        }
        if kind == ClassKind::Error {
            if self.at_op(Op::Less) {
                return fail(self.span(), "у `error` не бывает родителя");
            }
            if self.at_op(Op::LParen) {
                let message = "у `error` не бывает параметров, поля пишем внутри с новой строки";
                return fail(self.span(), message);
            }
        }
        if self.at_op(Op::LParen) {
            return self.unsupported(if kind == ClassKind::Class {
                "классы с параметрами"
            } else {
                "структуры с параметрами"
            });
        }
        let parent = if self.eat_op(Op::Less) {
            Some(self.parent()?)
        } else {
            None
        };
        self.newline_after_header()?;
        self.skip_newlines();

        let last = parent.as_ref().and_then(|parent| parent.path.last());
        let outer_parent = std::mem::replace(&mut self.parent, last.cloned());
        let fields = self.find_fields();
        let outer_fields = self.class_fields.replace(fields);
        let outer_level = std::mem::replace(&mut self.level, self.depth + 1);
        let outer = std::mem::take(&mut self.locals);
        let outer_gone = std::mem::take(&mut self.gone);
        let outer_reads = self.gone_reads.len();
        let mut class = Class {
            kind,
            name,
            name_span,
            parent,
            fields: Vec::new(),
            methods: Vec::new(),
            items: Vec::new(),
            privates: Vec::new(),
        };
        while self.peek().is_some() && !self.at_keyword(Keyword::End) {
            self.member(&mut class)?;
            self.end_of_line()?;
            self.skip_newlines();
        }
        self.close(word)?;
        self.locals = outer;
        self.gone = outer_gone;
        self.class_fields = outer_fields;
        self.parent = outer_parent;
        self.level = outer_level;
        // Имя из закрытого тела может быть и методом этого класса.
        let reads = self.gone_reads.split_off(outer_reads);
        let is_method = |name: &str| class.methods.iter().any(|m| m.def.name == name);
        for mut read in reads {
            if !(read.in_class && is_method(&read.name)) {
                read.in_class = false;
                self.gone_reads.push(read);
            }
        }
        Ok(self.expr(word.start, ExprKind::Class(Box::new(class))))
    }

    /// Имя после `<`.
    fn parent(&mut self) -> Parsed<TypePath> {
        let start = self.start();
        let mut path = Vec::new();
        loop {
            match self.peek() {
                Some(TokenKind::Const(name)) => path.push(name.clone()),
                Some(TokenKind::Name(_)) => {
                    let message = "имя родителя пишем с большой буквы: `class Dog < Animal`";
                    return fail(self.span(), message);
                }
                _ => return self.expected("имя родителя"),
            }
            self.pos += 1;
            if !self.eat_op(Op::ColonColon) {
                break;
            }
        }
        match self.peek() {
            Some(TokenKind::Op(Op::LParen)) => self.unsupported("родителя с параметрами"),
            Some(TokenKind::Op(Op::Comma)) => {
                fail(self.span(), "у класса может быть только один родитель")
            }
            _ => Ok(TypePath {
                path,
                span: self.span_from(start),
            }),
        }
    }

    // `enum`

    fn enumeration(&mut self) -> Parsed<Expr> {
        let word = self.span();
        if self.in_def || self.depth > self.level {
            return self.nested_declaration();
        }
        self.pos += 1;
        let name_span = self.span();
        let name = match self.peek() {
            Some(TokenKind::Const(name)) => name.clone(),
            Some(TokenKind::Name(_)) => {
                let message = "имя `enum` пишем с большой буквы: `enum Status`";
                return fail(name_span, message);
            }
            _ => return self.expected("имя `enum`"),
        };
        self.pos += 1;
        self.no_path("enum", &name)?;
        if self.at_op(Op::LParen) {
            return self.unsupported("`enum` с параметрами");
        }
        self.newline_after_header()?;
        self.skip_newlines();
        let mut variants: Vec<Variant> = Vec::new();
        while self.peek().is_some() && !self.at_keyword(Keyword::End) {
            let span = self.span();
            let variant = self.variant()?;
            if variants.iter().any(|known| known.name == variant.name) {
                return fail(span, format!("вариант `{}` уже есть", variant.name));
            }
            variants.push(variant);
            self.end_of_line()?;
            self.skip_newlines();
        }
        self.close(word)?;
        if variants.is_empty() {
            let message = format!("в `enum {name}` нужен хотя бы один вариант");
            return fail(self.span_from(word.start), message);
        }
        let kind = ExprKind::Enum(Box::new(Enum {
            name,
            name_span,
            variants,
        }));
        Ok(self.expr(word.start, kind))
    }

    fn variant(&mut self) -> Parsed<Variant> {
        let span = self.span();
        let next = self.tokens.get(self.pos + 1);
        let opens = next.is_some_and(|t| t.kind == TokenKind::Op(Op::LParen) && !t.space_before);
        let ends = matches!(
            next.map(|t| &t.kind),
            None | Some(TokenKind::Newline | TokenKind::Keyword(Keyword::End))
        );
        let name = match self.peek() {
            Some(TokenKind::Keyword(Keyword::Def)) => {
                return self.unsupported("методы в `enum`");
            }
            Some(TokenKind::Name(name)) if ends && name == "private" => {
                return fail(span, "`private` бывает только в классе и структуре");
            }
            Some(TokenKind::Name(name)) if name.ends_with(['?', '!']) => {
                return fail(span, "у варианта в имени не бывает `?` и `!`");
            }
            Some(TokenKind::Name(name)) if opens || ends => name.clone(),
            Some(TokenKind::Const(_)) if opens || ends => {
                return fail(span, "имя варианта пишем с маленькой буквы: `ok`");
            }
            _ => {
                return fail(
                    span,
                    "здесь нужен вариант, например `ok` или `paid(sum : Int)`",
                );
            }
        };
        self.pos += 1;
        let mut data: Vec<VariantData> = Vec::new();
        if !opens {
            return Ok(Variant { name, data });
        }
        self.pos += 1;
        self.skip_newlines();
        while !self.eat_op(Op::RParen) {
            let span = self.span();
            if self.at_op(Op::Amp) {
                return fail(span, "в варианте нельзя хранить блок");
            }
            self.no_rest_mark("варианта")?;
            let field = self.name("нужно имя данных")?;
            if data.iter().any(|known| known.name == field) {
                return fail(span, format!("`{field}` в этом варианте уже есть"));
            }
            if !self.eat_op(Op::Colon) {
                let message = format!("нужен тип, например `{field} : Int`");
                return fail(span, message);
            }
            let ty = self.ty()?;
            if self.at_op(Op::Assign) {
                let message = "у данных варианта не бывает значения по умолчанию";
                return fail(self.span(), message);
            }
            data.push(VariantData { name: field, ty });
            self.comma_or(Op::RParen)?;
        }
        if data.is_empty() {
            let message = format!("вариант без данных пишем без скобок: `{name}`");
            return fail(self.span_from(span.start), message);
        }
        Ok(Variant { name, data })
    }

    // Ветки `in`

    /// `in` там, где веток не бывает.
    fn lost_branch<T>(&self) -> Parsed<T> {
        let message =
            "ветки `in` бывают в `case` и сразу после заголовка `def`, здесь напиши `case`";
        fail(self.span(), message)
    }

    /// Ветки прямо в `def` сверяют его параметры. Местом у них само слово `def`.
    fn def_branches(&mut self, word: Span, params: &[Param]) -> Parsed<Expr> {
        let count = params.iter().filter(|param| !param.block).count();
        if count == 0 {
            let message = "параметров нет, сверять в ветках `in` нечего";
            return fail(self.span(), message);
        }
        let branches = self.branches(Some(count))?;
        let value = None;
        Ok(Expr {
            kind: ExprKind::Case { value, branches },
            span: word,
        })
    }

    // Отдельно от `primary`, чтобы вложенные скобки занимали меньше стека.
    fn case(&mut self) -> Parsed<Expr> {
        let word = self.bump_span();
        if self.at_newline() || self.peek().is_none() {
            return self.expected("значение после `case`");
        }
        let value = Some(Box::new(self.value()?));
        if self.at_op(Op::Comma) {
            return fail(self.span(), "у `case` может быть только одно значение");
        }
        self.newline_after_header()?;
        self.skip_newlines();
        if self.peek().is_some() && !self.at_keyword(Keyword::In) {
            if self.at_name("when") {
                return self.ruby_word(self.span());
            }
            return self.expected("ветка `in`");
        }
        let branches = self.with_do(true, |p| p.branches(None))?;
        self.close(word)?;
        Ok(self.expr(word.start, ExprKind::Case { value, branches }))
    }

    /// Ветки до `end`. `params` это число параметров у `def`, в `case` его нет.
    fn branches(&mut self, params: Option<usize>) -> Parsed<Vec<Branch>> {
        let mut branches = Vec::new();
        while self.at_keyword(Keyword::In) {
            branches.push(self.branch(params)?);
        }
        if self.at_keyword(Keyword::Else) {
            return fail(
                self.span(),
                "`else` здесь нет, для остальных значений пиши `in _`",
            );
        }
        Ok(branches)
    }

    fn branch(&mut self, params: Option<usize>) -> Parsed<Branch> {
        self.pos += 1;
        let start = self.start();
        let mut patterns = Vec::new();
        let mut names = Vec::new();
        loop {
            patterns.push(self.pattern(&mut names)?);
            if !self.at_op(Op::Comma) {
                break;
            }
            if params.is_none() {
                let message = "у `case` одно значение, поэтому и образец в ветке один";
                return fail(self.span(), message);
            }
            self.pos += 1;
            self.skip_newlines();
        }
        if let Some(count) = params
            && count != patterns.len()
        {
            let message = format!(
                "в ветке нужно по образцу на параметр: параметров {count}, а образцов {}",
                patterns.len()
            );
            return fail(self.span_from(start), message);
        }
        let visible = self.locals.len();
        self.locals.extend(names);
        let condition = if self.eat_keyword(Keyword::If) {
            Some(self.with_do(true, Self::value)?)
        } else {
            None
        };
        if !self.eat_keyword(Keyword::Then) && !self.at_newline() {
            return self.expected("`then` или новая строка");
        }
        let word = "ветки `in`";
        let outer = self.case_body.take();
        if params.is_none() {
            self.case_body = Some(self.depth + 1);
        }
        let body = self.body(word)?;
        self.case_body = outer;
        self.forget_locals(visible, word);
        Ok(Branch {
            patterns,
            condition,
            body,
        })
    }

    /// Образец, в том числе несколько через `|`. `names` это имена, которые уже есть в этой
    /// ветке.
    fn pattern(&mut self, names: &mut Vec<String>) -> Parsed<Pattern> {
        let first = self.one_pattern(names)?;
        if !self.at_op(Op::Pipe) {
            return Ok(first);
        }
        let start = first.span.start;
        let mut patterns = vec![first];
        loop {
            if let Some((name, span)) = patterns.last().and_then(Pattern::first_name) {
                let message = format!(
                    "в образце с `|` новых имён не бывает: `{name}` было бы не всегда. \
                     Пиши `_` или отдельные ветки `in`"
                );
                return fail(span, message);
            }
            if !self.eat_op(Op::Pipe) {
                break;
            }
            self.skip_newlines();
            patterns.push(self.one_pattern(names)?);
        }
        Ok(Pattern {
            kind: PatternKind::Either(patterns),
            span: self.span_from(start),
        })
    }

    /// Образец без `|`.
    fn one_pattern(&mut self, names: &mut Vec<String>) -> Parsed<Pattern> {
        self.enter()?;
        let start = self.start();
        let mut kind = match self.peek().cloned() {
            Some(TokenKind::Name(name)) => self.name_pattern(name, names)?,
            Some(TokenKind::Symbol(name)) => {
                self.pos += 1;
                let data = self.data_patterns(&name, names)?;
                PatternKind::Variant { name, data }
            }
            Some(TokenKind::Const(_)) => self.struct_pattern(names)?,
            Some(TokenKind::Str { tag: None, parts }) => {
                if parts.iter().any(|part| matches!(part, StrPart::Code(_))) {
                    return fail(self.span(), "в строке после `in` не бывает `#{}`");
                }
                PatternKind::Literal(self.primary()?)
            }
            Some(
                TokenKind::Int(_)
                | TokenKind::Float(_)
                | TokenKind::Keyword(Keyword::Nil | Keyword::True | Keyword::False),
            ) => PatternKind::Literal(self.primary()?),
            Some(TokenKind::Op(Op::Minus)) if self.at_negative_number() => {
                PatternKind::Literal(self.primary()?)
            }
            Some(TokenKind::Op(Op::LBracket)) => {
                return self.unsupported("разбирать массивы в ветке `in`");
            }
            Some(TokenKind::Op(Op::LParen)) => {
                return self.unsupported("разбирать кортежи в ветке `in`");
            }
            Some(TokenKind::Op(Op::Range | Op::RangeExclusive)) => self.range_pattern(None)?,
            _ => return self.expected("образец: значение, имя или `_`"),
        };
        if self.at_range() && !matches!(kind, PatternKind::Range { .. }) {
            kind = self.range_pattern(Some((kind, self.span_from(start))))?;
        }
        self.depth -= 1;
        Ok(Pattern {
            kind,
            span: self.span_from(start),
        })
    }

    /// `3..9`, стоим на `..`. `first` это то, что перед ним, и его место.
    fn range_pattern(&mut self, first: Option<(PatternKind, Span)>) -> Parsed<PatternKind> {
        let start = match first {
            None => None,
            Some((PatternKind::Literal(value), _)) if is_int(&value) => Some(Box::new(value)),
            Some((_, place)) => return fail(place, INT_BOUND),
        };
        let exclusive = self.at_op(Op::RangeExclusive);
        let dots = self.bump_span();
        let end = if !self.starts_operand() {
            if start.is_none() {
                return fail(dots, NO_END);
            }
            None
        } else if matches!(self.peek(), Some(TokenKind::Int(_))) || self.at_negative_number() {
            let end = self.primary()?;
            if !is_int(&end) {
                return fail(end.span, INT_BOUND);
            }
            Some(Box::new(end))
        } else {
            return fail(self.span(), INT_BOUND);
        };
        Ok(PatternKind::Range {
            start,
            end,
            exclusive,
        })
    }

    /// `_`, `name` или `name : Dog`
    fn name_pattern(&mut self, name: String, names: &mut Vec<String>) -> Parsed<PatternKind> {
        let span = self.bump_span();
        let name = if name == "_" {
            None
        } else {
            self.branch_name(&name, span, names)?;
            Some(name)
        };
        if self.at_op(Op::Colon) {
            if !self.space_before() {
                let name = self.text(span);
                let message = format!("перед типом нужен пробел: `{name} : Dog`");
                return fail(self.span(), message);
            }
            self.pos += 1;
            let path = self.type_path("имя класса")?;
            return Ok(PatternKind::Class { name, path });
        }
        Ok(name.map_or(PatternKind::Any, PatternKind::Name))
    }

    /// Новая переменная ветки. Имя снаружи занять можно, поле и повтор нельзя.
    fn branch_name(&self, name: &str, span: Span, names: &mut Vec<String>) -> Parsed<()> {
        if name.ends_with(['?', '!']) {
            return fail(span, "у переменной в имени не бывает `?` и `!`");
        }
        self.not_a_field(name, span, "переменную")?;
        if names.iter().any(|known| known == name) {
            return fail(span, format!("`{name}` в этой ветке уже есть"));
        }
        names.push(name.to_string());
        Ok(())
    }

    /// Образцы в скобках после `:paid`, если скобки есть.
    fn data_patterns(&mut self, name: &str, names: &mut Vec<String>) -> Parsed<Vec<Pattern>> {
        let mut data = Vec::new();
        if !self.at_op(Op::LParen) || self.space_before() {
            return Ok(data);
        }
        let start = self.bump_span().start;
        self.skip_newlines();
        while !self.eat_op(Op::RParen) {
            if self.at_label() {
                let message = "данные варианта идут по порядку, имена здесь не пишем";
                return fail(self.span(), message);
            }
            data.push(self.pattern(names)?);
            self.comma_or(Op::RParen)?;
        }
        if data.is_empty() {
            let message = format!("вариант без данных пишем без скобок: `:{name}`");
            return fail(self.span_from(start), message);
        }
        Ok(data)
    }

    /// Имя и `:` вплотную.
    fn at_label(&self) -> bool {
        let next = self.tokens.get(self.pos + 1);
        matches!(self.peek(), Some(TokenKind::Name(_)))
            && next.is_some_and(|t| t.kind == TokenKind::Op(Op::Colon) && !t.space_before)
    }

    /// `Point(x: 0, y:)`
    fn struct_pattern(&mut self, names: &mut Vec<String>) -> Parsed<PatternKind> {
        let path = self.type_path("имя структуры")?;
        let name = self.text(path.span).to_string();
        if self.at_op(Op::Dot) {
            let from = self
                .tokens
                .get(self.pos + 1)
                .map_or(self.end, |t| t.span.start);
            self.pos += 1;
            self.name("после точки нужно имя")?;
            let mut end = self.tokens[self.pos - 1].span.end;
            if self.at_op(Op::LParen) && !self.space_before() {
                end = self.closing_bracket();
            }
            let pattern = self.text(Span { start: from, end });
            let message = format!("в ветке имя `enum` не пишем: `:{pattern}`");
            return fail(Span { end, ..path.span }, message);
        }
        if !self.at_op(Op::LParen) || self.space_before() {
            let message =
                format!("константу в ветке не пишем, сравни в условии: `in n if n == {name}`");
            return fail(path.span, message);
        }
        let open = self.bump_span().start;
        let mut fields: Vec<FieldPattern> = Vec::new();
        self.skip_newlines();
        while !self.eat_op(Op::RParen) {
            let name_span = self.span();
            if !self.at_label() {
                let message = format!("у полей нужны имена: `{name}(x: ...)`");
                return fail(name_span, message);
            }
            let field = self.name("нужно имя поля")?;
            if fields.iter().any(|known| known.name == field) {
                return fail(name_span, format!("поле `{field}` в этой ветке уже есть"));
            }
            self.pos += 1;
            let short = matches!(
                self.peek(),
                None | Some(TokenKind::Newline | TokenKind::Op(Op::Comma | Op::RParen))
            );
            let pattern = if short {
                self.branch_name(&field, name_span, names)?;
                Pattern {
                    kind: PatternKind::Name(field.clone()),
                    span: name_span,
                }
            } else {
                self.pattern(names)?
            };
            fields.push(FieldPattern {
                name: field,
                name_span,
                pattern,
            });
            self.comma_or(Op::RParen)?;
        }
        if fields.is_empty() {
            let message = format!("назови хотя бы одно поле: `{name}(x: ...)`");
            return fail(self.span_from(open), message);
        }
        Ok(PatternKind::Struct { path, fields })
    }

    /// Имя с большой буквы, можно с `::`.
    fn type_path(&mut self, what: &str) -> Parsed<TypePath> {
        let start = self.start();
        let mut path = Vec::new();
        loop {
            let Some(TokenKind::Const(name)) = self.peek() else {
                return self.expected(what);
            };
            path.push(name.clone());
            self.pos += 1;
            if !self.eat_op(Op::ColonColon) {
                break;
            }
        }
        Ok(TypePath {
            path,
            span: self.span_from(start),
        })
    }

    /// Где кончается скобка, перед которой стоим. Если её не закрыли, то сама скобка.
    fn closing_bracket(&self) -> usize {
        let mut open = 0_usize;
        for token in &self.tokens[self.pos..] {
            match token.kind {
                TokenKind::Op(Op::LParen) => open += 1,
                TokenKind::Op(Op::RParen) => open -= 1,
                _ => {}
            }
            if open == 0 {
                return token.span.end;
            }
        }
        self.span().end
    }

    fn nested_declaration<T>(&self) -> Parsed<T> {
        let word = self.text(self.span());
        fail(
            self.span(),
            format!("`{word}` внутри другого кода писать нельзя"),
        )
    }

    /// Имена полей во всём теле класса, которое начинается здесь: строки `имя : Тип`.
    /// Они нужны заранее, метод может стоять выше поля.
    fn find_fields(&self) -> Vec<String> {
        let mut names = Vec::new();
        // Сколько скобок и тел с `end` открыто.
        let mut open = 0_usize;
        let mut line_start = true;
        // Внутри значения поля, после `=`.
        let mut in_value = false;
        let mut last = self.pos;
        for (i, token) in self.tokens.iter().enumerate().skip(self.pos) {
            let next = self.tokens.get(i + 1);
            let colon = next.is_some_and(|t| t.kind == TokenKind::Op(Op::Colon));
            let label = colon && next.is_some_and(|t| !t.space_before);
            match &token.kind {
                TokenKind::Newline => {
                    line_start = !(in_value && self.goes_on(last));
                    continue;
                }
                TokenKind::Name(name) if line_start && open == 0 => {
                    in_value = false;
                    if colon {
                        names.push(name.clone());
                    } else if self.is_error(i) {
                        open += 1;
                    } else if mark(name).is_some() || name == "lazy" {
                        continue;
                    }
                }
                TokenKind::Op(Op::LParen | Op::LBracket | Op::LBrace) => open += 1,
                TokenKind::Keyword(word) if !label && self.opens_body(i, *word) => open += 1,
                TokenKind::Op(Op::RParen | Op::RBracket | Op::RBrace)
                | TokenKind::Keyword(Keyword::End)
                    if !label =>
                {
                    if open == 0 {
                        break;
                    }
                    open -= 1;
                }
                TokenKind::Op(Op::Assign) if open == 0 => in_value = true,
                _ => {}
            }
            line_start = false;
            last = i;
        }
        names
    }

    /// Продолжается ли значение на новой строке, если старая кончилась этим токеном.
    fn goes_on(&self, last: usize) -> bool {
        let token = &self.tokens[last];
        match token.kind {
            TokenKind::Op(Op::Question | Op::Colon) => token.space_before,
            TokenKind::Op(op) => op == Op::Tilde || binary_power(op).is_some(),
            _ => false,
        }
    }

    /// Нужен ли этому слову свой `end`. `if` в конце команды он не нужен.
    fn opens_body(&self, at: usize, word: Keyword) -> bool {
        match word {
            Keyword::Def
            | Keyword::Class
            | Keyword::Struct
            | Keyword::Enum
            | Keyword::Module
            | Keyword::Mixin
            | Keyword::Macro
            | Keyword::While
            | Keyword::For
            | Keyword::Case
            | Keyword::Do
            | Keyword::Begin => true,
            Keyword::If => match self.tokens[at - 1].kind {
                TokenKind::Newline => true,
                TokenKind::Op(op) => !matches!(
                    op,
                    Op::RParen | Op::RBracket | Op::RBrace | Op::Range | Op::RangeExclusive
                ),
                TokenKind::Keyword(before) => !matches!(
                    before,
                    Keyword::End
                        | Keyword::Nil
                        | Keyword::True
                        | Keyword::False
                        | Keyword::SelfKw
                        | Keyword::Super
                        | Keyword::Return
                        | Keyword::Break
                        | Keyword::Next
                ),
                _ => false,
            },
            _ => false,
        }
    }

    /// Поле или метод вместе с пометкой, константа или тип.
    fn member(&mut self, class: &mut Class) -> Parsed<()> {
        if class.kind == ClassKind::Error {
            return self.error_member(class);
        }
        self.no_public()?;
        let mark = self.mark();
        if let Some((kind, first)) = mark {
            if self.mark().is_some() {
                let second = self.tokens[self.pos - 1].span;
                let message = format!("пометка уже есть: `{}`", self.text(first));
                return fail(second, message);
            }
            if self.peek().is_none() || self.at_newline() || self.at_keyword(Keyword::End) {
                if kind == Mark::Private {
                    class.privates.push(first);
                    return Ok(());
                }
                return fail(
                    first,
                    "после `writable` нужно поле, например `writable name : String`",
                );
            }
            if let Some(TokenKind::Symbol(name)) = self.peek() {
                let message = format!(
                    "имя после `{}` не пишут: поставь его перед самим `def {name}` или полем",
                    self.text(first)
                );
                return fail(self.span(), message);
            }
        }
        if class.kind == ClassKind::Struct
            && matches!(self.peek(), Some(TokenKind::Name(word)) if word == "lazy")
            && self.reject_declaration().is_err()
        {
            return fail(self.span(), "у `struct` нет `lazy`");
        }
        let lazy = class.kind == ClassKind::Class && self.lazy_mark(mark)?;
        self.reject_declaration()?;
        // Чем названо место, если конструкции в нём пока нет.
        let inside = if class.kind == ClassKind::Class {
            "внутри класса"
        } else {
            "внутри структуры"
        };
        match self.peek() {
            Some(TokenKind::Keyword(Keyword::Def)) => {
                if let Some((Mark::Writable, span)) = mark {
                    return fail(span, "`writable` бывает только у поля");
                }
                let (on_class, def, span) = self.method()?;
                let above = class.privates.last().filter(|_| !on_class);
                class.methods.push(Method {
                    private: mark.map(|(_, span)| span).or(above.copied()),
                    on_class,
                    def,
                    span,
                });
                Ok(())
            }
            Some(TokenKind::Keyword(Keyword::Module)) => fail(
                self.span(),
                "модуль бывает только прямо в файле и в другом модуле",
            ),
            _ if self.at_type_declaration() => {
                self.unmarked(mark)?;
                self.enter()?;
                class.items.push(self.type_declaration()?);
                self.depth -= 1;
                Ok(())
            }
            Some(TokenKind::Keyword(
                word @ (Keyword::Mixin | Keyword::Macro | Keyword::Include),
            )) => self.unsupported(&format!("`{}` {inside}", word.text())),
            _ if self.at_constant() => {
                self.unmarked(mark)?;
                class.items.push(self.assignment()?);
                Ok(())
            }
            _ => {
                let above = class.privates.last().map(|span| (Mark::Private, *span));
                if let (Some(_), Some((Mark::Writable, span))) = (above, mark) {
                    let message = "поле уже `private`: выше стоит `private` отдельной строкой. \
                                   Для `writable` перенеси поле выше неё";
                    return fail(span, message);
                }
                self.field_member(mark.or(above), lazy, class)
            }
        }
    }

    /// `public` и `protected` из Ruby. Поле с таким именем бывает: `public : Bool`.
    fn no_public(&self) -> Parsed<()> {
        let Some(TokenKind::Name(word)) = self.peek() else {
            return Ok(());
        };
        let next = self.tokens.get(self.pos + 1).map(|t| &t.kind);
        let alone = matches!(
            next,
            None | Some(
                TokenKind::Newline
                    | TokenKind::Symbol(_)
                    | TokenKind::Keyword(Keyword::Def | Keyword::End)
            )
        );
        if !(alone && matches!(&**word, "public" | "protected")) {
            return Ok(());
        }
        let message = format!("`{word}` в языке нет: открытое пиши выше строки `private`");
        fail(self.span(), message)
    }

    /// В `error` бывают только поля без пометок.
    fn error_member(&mut self, class: &mut Class) -> Parsed<()> {
        if let Some((_, span)) = self.mark() {
            let word = self.text(span);
            let message =
                format!("у полей `error` не бывает `{word}`: их видно всем и менять нельзя");
            return fail(span, message);
        }
        if self.at_lazy() {
            let message = "у полей `error` не бывает `lazy`: значения дают в `new`";
            return fail(self.span(), message);
        }
        self.field_member(None, false, class)
    }

    /// Стоит ли здесь пометка `lazy`. Поле с таким именем тоже бывает: `lazy : Bool`.
    fn at_lazy(&self) -> bool {
        matches!(self.peek(), Some(TokenKind::Name(word)) if word == "lazy")
            && !self.next_is(Op::Colon)
            && !self.next_is(Op::Assign)
    }

    /// Читает `lazy` перед полем, если он там есть. `before` это пометка перед ним.
    fn lazy_mark(&mut self, before: Option<(Mark, Span)>) -> Parsed<bool> {
        const ONLY_READ: &str = "`lazy` не бывает `writable`: снаружи такое поле только читают";
        if !self.at_lazy() {
            return Ok(false);
        }
        if let Some((Mark::Writable, _)) = before {
            return fail(self.span(), ONLY_READ);
        }
        let word = self.bump_span();
        if self.peek().is_none() || self.at_newline() || self.at_keyword(Keyword::End) {
            let message = "после `lazy` нужно поле со значением: `lazy total : Int = 5`";
            return fail(word, message);
        }
        match self.mark() {
            Some((Mark::Writable, span)) => return fail(span, ONLY_READ),
            Some((Mark::Private, span)) => {
                let message = "`private` пишут первым: `private lazy total : Int = 5`";
                return fail(span, message);
            }
            None => {}
        }
        if self.at_lazy() {
            return fail(self.span(), "пометка уже есть: `lazy`");
        }
        let keyword = matches!(self.peek(), Some(TokenKind::Keyword(_)));
        if (keyword && !self.next_is(Op::Colon)) || self.at_type_declaration() || self.at_constant()
        {
            return fail(word, "`lazy` бывает только у поля");
        }
        Ok(true)
    }

    fn field_member(
        &mut self,
        mark: Option<(Mark, Span)>,
        lazy: bool,
        class: &mut Class,
    ) -> Parsed<()> {
        match self.peek() {
            Some(TokenKind::Name(_)) => {
                let field = self.field(mark, lazy, class.kind)?;
                if class.fields.iter().any(|known| known.name == field.name) {
                    let start = field.span.start;
                    let end = start + field.name.len();
                    let message = format!("поле `{}` уже есть", field.name);
                    return fail(Span { start, end }, message);
                }
                class.fields.push(field);
                Ok(())
            }
            Some(TokenKind::Keyword(word)) if self.next_is(Op::Colon) => {
                let message = format!("`{}` это слово языка, назови поле иначе", word.text());
                fail(self.span(), message)
            }
            _ => self.not_a_member(class.kind),
        }
    }

    /// Перед константой и типом пометки не бывает.
    fn unmarked(&self, mark: Option<(Mark, Span)>) -> Parsed<()> {
        match mark {
            None => Ok(()),
            Some((Mark::Private, span)) => fail(span, "`private` бывает только у поля и `def`"),
            Some((Mark::Writable, span)) => fail(span, "`writable` бывает только у поля"),
        }
    }

    fn not_a_member<T>(&self, kind: ClassKind) -> Parsed<T> {
        if let Some(TokenKind::Name(name)) = self.peek()
            && ruby_hint(name).is_some()
        {
            return self.ruby_word(self.span());
        }
        let message = match kind {
            ClassKind::Class => {
                "прямо в классе могут быть только поля, `def`, константы, классы, структуры, `enum` и `error`"
            }
            ClassKind::Struct => {
                "прямо в структуре могут быть только поля, `def`, константы, классы, структуры, `enum` и `error`"
            }
            ClassKind::Error => "в `error` бывают только поля, например `id : Int`",
        };
        fail(self.span(), message)
    }

    /// `private` или `writable`. Поле с таким именем тоже бывает: `writable : Bool`.
    fn mark(&mut self) -> Option<(Mark, Span)> {
        let Some(TokenKind::Name(word)) = self.peek() else {
            return None;
        };
        let mark = mark(word)?;
        if self.next_is(Op::Colon) {
            return None;
        }
        Some((mark, self.bump_span()))
    }

    fn next_is(&self, op: Op) -> bool {
        let next = self.tokens.get(self.pos + 1);
        next.is_some_and(|t| t.kind == TokenKind::Op(op))
    }

    fn field(&mut self, mark: Option<(Mark, Span)>, lazy: bool, kind: ClassKind) -> Parsed<Field> {
        let name_span = self.span();
        let ends = matches!(
            self.tokens.get(self.pos + 1).map(|t| &t.kind),
            None | Some(TokenKind::Newline)
        );
        if !(ends || self.next_is(Op::Colon) || self.next_is(Op::Assign)) {
            return self.not_a_member(kind);
        }
        let name = self.name("нужно имя поля")?;
        if name.ends_with(['?', '!']) {
            return fail(name_span, "у поля в имени не бывает `?` и `!`");
        }
        let colon = self.span();
        let spaced = self.space_before();
        if !self.eat_op(Op::Colon) {
            let word = if lazy { "lazy " } else { "" };
            let message = format!("у поля нужен тип, например `{word}{name} : Int = 0`");
            return fail(name_span, message);
        }
        let ty_start = self.start();
        let ty = self.ty()?;
        if !spaced {
            let ty = self.text(self.span_from(ty_start));
            let message = format!("перед типом нужен пробел: `{name} : {ty}`");
            return fail(colon, message);
        }
        let default = if self.eat_op(Op::Assign) {
            self.skip_newlines();
            Some(self.value()?)
        } else if lazy {
            let ty = self.text(self.span_from(ty_start));
            let message = format!("у поля `lazy` нужно значение: `lazy {name} : {ty} = ...`");
            return fail(name_span, message);
        } else {
            None
        };
        Ok(Field {
            name,
            mark,
            lazy,
            ty,
            default,
            span: self.span_from(name_span.start),
        })
    }

    fn is_field(&self, name: &str) -> bool {
        let fields = self.class_fields.iter().flatten();
        fields.into_iter().any(|field| field == name)
    }

    /// Имя поля своего класса занято: `what` так назвать нельзя.
    fn not_a_field(&self, name: &str, span: Span, what: &str) -> Parsed<()> {
        if name != "_" && self.is_field(name) {
            return fail(span, format!("`{name}` это поле, назови {what} иначе"));
        }
        if self.is_let(name) {
            return fail(span, format!("`{name}` это `let`, назови {what} иначе"));
        }
        Ok(())
    }

    /// Переменной с именем поля не бывает, значит, `name` это параметр метода.
    fn not_a_field_param(&self, name: &str, span: Span) -> Parsed<()> {
        if !self.is_field(name) {
            return Ok(());
        }
        let advice = if self.on_class {
            "Заведи переменную с другим именем".to_string()
        } else {
            format!("Поле пиши через `self.{name}`")
        };
        let message = format!("`{name}` здесь параметр, менять его нельзя. {advice}");
        fail(span, message)
    }

    fn params(&mut self) -> Parsed<Vec<Param>> {
        self.pos += 1;
        let mut params: Vec<Param> = Vec::new();
        self.skip_newlines();
        while !self.eat_op(Op::RParen) {
            let start = self.start();
            if params.last().is_some_and(|p| p.block) {
                return fail(self.span(), "параметр с `&` должен быть последним");
            }
            let block = self.eat_op(Op::Amp);
            let rest = !block && self.rest_mark(&params)?;
            self.no_group_param()?;
            let name_span = self.span();
            let name = self.name("нужно имя параметра")?;
            no_bang(&name, name_span, "параметра")?;
            if name != "_" && self.locals.contains(&name) {
                let span = self.span_from(start);
                return fail(span, format!("параметр `{name}` уже есть"));
            }
            let ty = if self.eat_op(Op::Colon) {
                Some(self.ty()?)
            } else {
                None
            };
            if rest && self.at_op(Op::Assign) {
                let message = format!(
                    "у `*{name}` не бывает значения по умолчанию: без аргументов это пустой массив"
                );
                return fail(self.span(), message);
            }
            let default = if self.eat_op(Op::Assign) {
                self.skip_newlines();
                Some(self.arg_value()?)
            } else {
                None
            };
            self.locals.push(name.clone());
            params.push(Param {
                name,
                block,
                rest,
                ty,
                default,
                span: self.span_from(start),
            });
            self.comma_or(Op::RParen)?;
        }
        Ok(params)
    }

    /// Читает `*` перед именем параметра, если он там есть.
    fn rest_mark(&mut self, params: &[Param]) -> Parsed<bool> {
        if !self.at_op(Op::Star) {
            return Ok(false);
        }
        if let Some(known) = params.iter().find(|param| param.rest) {
            let message = format!("параметр с `*` уже есть: `*{}`", known.name);
            return fail(self.span(), message);
        }
        self.pos += 1;
        Ok(true)
    }

    /// `*` перед именем там, где он ничего не значит. `owner` это чей это параметр.
    fn no_rest_mark(&self, owner: &str) -> Parsed<()> {
        if self.at_op(Op::Star) {
            let message = format!("`*` бывает только у параметра `def`, у {owner} его нет");
            return fail(self.span(), message);
        }
        Ok(())
    }

    fn raises(&mut self) -> Parsed<Vec<Type>> {
        let mut errors = Vec::new();
        if !self.eat_word("raises") {
            return Ok(errors);
        }
        loop {
            errors.push(self.named_type()?);
            // После запятой может идти следующий параметр: `f : Int -> A raises B, x : Int`.
            let more = self.tokens[self.pos..]
                .iter()
                .skip(1)
                .find(|t| t.kind != TokenKind::Newline)
                .is_some_and(|t| matches!(t.kind, TokenKind::Const(_)));
            if !(more && self.eat_op(Op::Comma)) {
                return Ok(errors);
            }
            self.skip_newlines();
        }
    }

    fn forall(&mut self) -> Parsed<Vec<String>> {
        let mut names = Vec::new();
        if !self.eat_word("forall") {
            return Ok(names);
        }
        loop {
            let Some(TokenKind::Const(name)) = self.peek() else {
                return self.expected("имя типа");
            };
            names.push(name.clone());
            self.pos += 1;
            if !self.eat_op(Op::Comma) {
                return Ok(names);
            }
            self.skip_newlines();
        }
    }

    // Типы

    fn ty(&mut self) -> Parsed<Type> {
        self.enter()?;
        let start = self.start();
        let ty = if self.at_op(Op::LParen) {
            let mut items = self.type_list()?;
            if self.at_op(Op::Arrow) {
                self.function_type(start, items)?
            } else if items.len() == 1 {
                let item = items.remove(0);
                self.optional(start, item)
            } else if items.is_empty() {
                return self.expected("`->`");
            } else {
                let tuple = self.type_from(start, TypeKind::Tuple(items));
                self.optional(start, tuple)
            }
        } else {
            let named = self.named_type()?;
            self.optional(start, named)
        };
        let ty = if self.at_op(Op::Arrow) {
            self.function_type(start, vec![ty])?
        } else {
            ty
        };
        self.depth -= 1;
        Ok(ty)
    }

    fn function_type(&mut self, start: usize, params: Vec<Type>) -> Parsed<Type> {
        self.pos += 1;
        self.skip_newlines();
        let result = Box::new(self.ty()?);
        let raises = if self.lambda_raises {
            self.raises()?
        } else {
            Vec::new()
        };
        let kind = TypeKind::Function {
            params,
            result,
            raises,
        };
        Ok(self.type_from(start, kind))
    }

    fn type_list(&mut self) -> Parsed<Vec<Type>> {
        self.pos += 1;
        let outer = std::mem::replace(&mut self.lambda_raises, true);
        let mut items = Vec::new();
        self.skip_newlines();
        while !self.eat_op(Op::RParen) {
            items.push(self.ty()?);
            self.comma_or(Op::RParen)?;
        }
        self.lambda_raises = outer;
        Ok(items)
    }

    fn named_type(&mut self) -> Parsed<Type> {
        let start = self.start();
        if self.eat_keyword(Keyword::Nil) {
            return Ok(self.type_from(start, TypeKind::Nil));
        }
        if let Some(TokenKind::Name(word)) = self.peek()
            && ["borrow", "mut", "move"].contains(&word.as_str())
        {
            return self.unsupported(&format!("`{word}`"));
        }
        let mut path = Vec::new();
        loop {
            let Some(TokenKind::Const(name)) = self.peek() else {
                return self.expected("тип");
            };
            path.push(name.clone());
            self.pos += 1;
            if !self.eat_op(Op::ColonColon) {
                break;
            }
        }
        let args = if self.at_op(Op::LParen) && !self.space_before() {
            self.type_list()?
        } else {
            Vec::new()
        };
        Ok(self.type_from(start, TypeKind::Named { path, args }))
    }

    fn optional(&mut self, start: usize, ty: Type) -> Type {
        if self.eat_op(Op::Question) {
            return self.type_from(start, TypeKind::Optional(Box::new(ty)));
        }
        ty
    }

    fn type_from(&self, start: usize, kind: TypeKind) -> Type {
        Type {
            kind,
            span: self.span_from(start),
        }
    }

    // Выражения, от слабых операторов к сильным

    /// Выражение, которое может начаться с вызова без скобок.
    fn value(&mut self) -> Parsed<Expr> {
        let start = self.start();
        let outer = self.command_at.replace(self.pos);
        let value = self.try_value()?;
        self.command_at = outer;
        if !self.eat_keyword(Keyword::Rescue) {
            return Ok(value);
        }
        let fallback = Box::new(self.arg_value()?);
        let value = Box::new(value);
        Ok(self.expr(start, ExprKind::Rescue { value, fallback }))
    }

    /// Аргумент: вызов без скобок внутри него писать нельзя.
    fn arg_value(&mut self) -> Parsed<Expr> {
        let outer = self.command_at.take();
        let value = self.try_value()?;
        self.command_at = outer;
        Ok(value)
    }

    fn try_value(&mut self) -> Parsed<Expr> {
        if self.at_range() {
            return self.range_to();
        }
        if !self.at_keyword(Keyword::Try) {
            return self.range();
        }
        self.enter()?;
        let start = self.start();
        let leads = self.command_at == Some(self.pos);
        self.pos += 1;
        if leads {
            self.command_at = Some(self.pos);
        }
        let value = Box::new(self.try_value()?);
        self.depth -= 1;
        Ok(self.expr(start, ExprKind::Try(value)))
    }

    /// Диапазон, `?:` или то, что связывается сильнее.
    fn range(&mut self) -> Parsed<Expr> {
        let first = self.pos;
        let value = self.binary(0)?;
        match self.peek() {
            Some(TokenKind::Op(Op::Range | Op::RangeExclusive)) => self.range_from(value),
            Some(TokenKind::Op(Op::Question)) => self.ternary(value),
            Some(TokenKind::Op(Op::Colon)) => self.lost_question(first, value),
            _ => Ok(value),
        }
    }

    // Эти функции отдельно от `range`, чтобы вложенные выражения занимали меньше стека.

    fn at_range(&self) -> bool {
        self.at_op(Op::Range) || self.at_op(Op::RangeExclusive)
    }

    /// `start..end`, начало уже прочитали.
    fn range_from(&mut self, start: Expr) -> Parsed<Expr> {
        let exclusive = self.at_op(Op::RangeExclusive);
        self.pos += 1;
        let end = if self.starts_operand() {
            Some(Box::new(self.binary(0)?))
        } else {
            None
        };
        self.range_end(start.span.start, Some(Box::new(start)), end, exclusive)
    }

    /// `..end`. Минует `range`, иначе вложенным скобкам не хватает стека.
    fn range_to(&mut self) -> Parsed<Expr> {
        let exclusive = self.at_op(Op::RangeExclusive);
        let dots = self.bump_span();
        // `1..` в конце строки это весь диапазон, а `..` без конца не бывает.
        self.skip_newlines();
        if !self.starts_operand() {
            self.note_end();
            return fail(dots, NO_END);
        }
        let end = Box::new(self.binary(0)?);
        self.range_end(dots.start, None, Some(end), exclusive)
    }

    fn range_end(
        &mut self,
        first: usize,
        start: Option<Box<Expr>>,
        end: Option<Box<Expr>>,
        exclusive: bool,
    ) -> Parsed<Expr> {
        if self.at_range() {
            return fail(self.span(), "два диапазона подряд писать нельзя");
        }
        let kind = ExprKind::Range {
            start,
            end,
            exclusive,
        };
        let range = self.expr(first, kind);
        if self.at_op(Op::Question) {
            return self.ternary(range);
        }
        Ok(range)
    }

    /// `condition ? yes : no`, условие уже прочитали.
    fn ternary(&mut self, condition: Expr) -> Parsed<Expr> {
        self.enter()?;
        let question = self.span();
        self.spaces_around()?;
        self.pos += 1;
        let yes = self.ternary_part()?;
        self.ternary_colon(question)?;
        self.pos += 1;
        let no = self.ternary_part()?;
        self.depth -= 1;
        let start = condition.span.start;
        let condition = Box::new(condition);
        Ok(self.expr(start, ExprKind::Ternary { condition, yes, no }))
    }

    /// Значение после `?` или `:`. Вызов без скобок в нём писать нельзя.
    fn ternary_part(&mut self) -> Parsed<Box<Expr>> {
        self.skip_newlines();
        if self.at_keyword(Keyword::Try) {
            return self.try_inside().map(Box::new);
        }
        if self.at_keyword(Keyword::Raise) {
            return self.raise_in_part();
        }
        let command = self.command_at.take();
        let outer = self.part_at.replace(self.pos);
        let value = if self.at_range() {
            self.range_to()?
        } else {
            self.range()?
        };
        let value = Box::new(value);
        self.part_at = outer;
        self.command_at = command;
        Ok(value)
    }

    /// Стоит ли здесь `:` от `?:`. `question` это место `?`.
    fn ternary_colon(&self, question: Span) -> Parsed<()> {
        self.no_word_after_value()?;
        match self.peek() {
            Some(TokenKind::Op(Op::Colon)) => self.spaces_around(),
            Some(TokenKind::Symbol(_)) => fail(self.span(), SPACES),
            Some(TokenKind::Newline) => {
                let next = self.tokens.get(self.after_newlines());
                match next.map(|t| &t.kind) {
                    Some(TokenKind::Op(Op::Colon) | TokenKind::Symbol(_)) => {
                        let message = "строка уже закончилась, поставь `:` в конце предыдущей \
                                       строки: `a ? b :`";
                        fail(next.expect("токен есть").span, message)
                    }
                    _ => fail(question, NO_SECOND),
                }
            }
            _ => {
                self.note_end();
                fail(question, NO_SECOND)
            }
        }
    }

    /// Ошибка, если с одной из сторон этого знака нет пробела.
    fn spaces_around(&self) -> Parsed<()> {
        if self.space_before() && self.space_after() {
            return Ok(());
        }
        fail(self.span(), SPACES)
    }

    /// `:` после значения, которое началось с токена `first`. Если `?` от `?:` прочитали как
    /// часть имени или `?.`, говорим об этом. Иначе `:` разберёт тот, кто читал значение.
    fn lost_question(&self, first: usize, value: Expr) -> Parsed<Expr> {
        if self.part_at == Some(first) {
            return Ok(value);
        }
        let mut open = 0_usize;
        for at in first..self.pos {
            let next = &self.tokens[at + 1];
            match self.tokens[at].kind {
                TokenKind::Op(Op::LParen | Op::LBracket | Op::LBrace) => open += 1,
                TokenKind::Op(Op::RParen | Op::RBracket | Op::RBrace) => open -= 1,
                TokenKind::Op(Op::SafeDot)
                    if open == 0
                        && self.tokens[at].space_before
                        && self.tokens[at - 1].kind != TokenKind::Newline =>
                {
                    let message = "`?.` это вызов с проверкой на `nil`, а в `a ? b : c` вокруг \
                                   `?` нужны пробелы";
                    return fail(self.tokens[at].span, message);
                }
                TokenKind::Name(_)
                    if open == 0
                        && self.is_question_name(at)
                        && (next.space_before && starts_argument(&next.kind)
                            || next.kind == TokenKind::Op(Op::LParen)) =>
                {
                    return self.name_with_question(at);
                }
                _ => {}
            }
        }
        Ok(value)
    }

    fn is_question_name(&self, at: usize) -> bool {
        matches!(&self.tokens[at].kind, TokenKind::Name(name) if name.ends_with('?'))
    }

    /// `ready? 1 : 2`: знак `?` относится к имени.
    fn name_with_question<T>(&self, at: usize) -> Parsed<T> {
        let span = self.tokens[at].span;
        let name = self.text(span);
        let short = name.trim_end_matches('?');
        let message = format!(
            "`{name}` это имя вместе с `?`, а в `a ? b : c` знак `?` стоит отдельно, с пробелами. \
             Если условие это `{name}`, пиши `{name} ? b : c`, а если `{short}`, то `{short} ? b : c`"
        );
        fail(span, message)
    }

    /// Стоим ли в части `?:`, а не в скобках внутри неё.
    fn in_part(&self) -> bool {
        let Some(part) = self.part_at else {
            return false;
        };
        let mut open = 0_usize;
        for token in &self.tokens[part..self.pos] {
            match token.kind {
                TokenKind::Op(Op::LParen | Op::LBracket | Op::LBrace) => open += 1,
                TokenKind::Op(Op::RParen | Op::RBracket | Op::RBrace) => open -= 1,
                _ => {}
            }
        }
        open == 0
    }

    /// Есть ли дальше в этой строке и в этих скобках `:` с пробелом перед ним.
    fn colon_ahead(&self) -> bool {
        let mut open = 0_usize;
        for token in &self.tokens[self.pos..] {
            match token.kind {
                TokenKind::Newline => return false,
                TokenKind::Op(Op::LParen | Op::LBracket | Op::LBrace) => open += 1,
                TokenKind::Op(Op::RParen | Op::RBracket | Op::RBrace) => {
                    if open == 0 {
                        return false;
                    }
                    open -= 1;
                }
                TokenKind::Op(Op::Comma) if open == 0 => return false,
                TokenKind::Op(Op::Colon) if open == 0 && token.space_before => return true,
                _ => {}
            }
        }
        false
    }

    /// Операторы с силой не меньше `min`.
    fn binary(&mut self, min: u8) -> Parsed<Expr> {
        let mut left = self.unary()?;
        let mut compared = None;
        for _ in 0..MAX_CHAIN {
            let Some(TokenKind::Op(op)) = self.peek() else {
                return Ok(left);
            };
            let op = *op;
            let Some(power) = binary_power(op).filter(|p| *p >= min) else {
                return Ok(left);
            };
            if compared == Some(power) {
                return self.two_comparisons();
            }
            compared = is_comparison(op).then_some(power);
            self.pos += 1;
            self.skip_newlines();
            if matches!(op, Op::Coalesce | Op::OrOr | Op::AndAnd) && self.at_keyword(Keyword::Raise)
            {
                return self.or_raise(op, left);
            }
            if self.at_keyword(Keyword::Try) {
                return self.try_inside();
            }
            let right = Box::new(self.binary(power + 1)?);
            left = self.join(op, left, right);
        }
        fail(self.span(), "слишком длинное выражение")
    }

    fn unary(&mut self) -> Parsed<Expr> {
        self.enter()?;
        let start = self.start();
        let expr = match self.peek() {
            Some(TokenKind::Op(op @ (Op::Bang | Op::Minus | Op::Tilde)))
                if !self.at_negative_number() =>
            {
                let op = *op;
                self.pos += 1;
                if op == Op::Tilde {
                    self.skip_newlines();
                }
                let value = Box::new(self.unary()?);
                self.expr(start, ExprKind::Unary { op, value })
            }
            _ => self.postfix()?,
        };
        self.depth -= 1;
        Ok(expr)
    }

    /// Минус вплотную к числу.
    fn at_negative_number(&self) -> bool {
        self.at_op(Op::Minus)
            && self.tokens.get(self.pos + 1).is_some_and(|t| {
                !t.space_before && matches!(t.kind, TokenKind::Int(_) | TokenKind::Float(_))
            })
    }

    /// Точки, индексы и вызовы после значения. Цепочку с `?.` отмечаем целиком.
    fn postfix(&mut self) -> Parsed<Expr> {
        let mut safe_chain = false;
        let first = self.pos;
        let start = self.start();
        let mut expr = self.primary()?;
        for _ in 0..MAX_CHAIN {
            // Следующая строка может начинаться с точки.
            let next = self.after_newlines();
            if matches!(
                self.tokens.get(next).map(|t| &t.kind),
                Some(TokenKind::Op(Op::Dot | Op::SafeDot))
            ) {
                self.pos = next;
            }
            // Имя без скобок может оказаться вызовом с аргументами.
            let bare = match &expr.kind {
                ExprKind::Name(_) | ExprKind::Call { .. } => {
                    matches!(self.tokens[self.pos - 1].kind, TokenKind::Name(_))
                }
                ExprKind::Super { args: None, .. } => {
                    self.tokens[self.pos - 1].kind == TokenKind::Keyword(Keyword::Super)
                }
                _ => false,
            };
            let spaced = self.space_before();
            match self.peek() {
                Some(TokenKind::Op(op @ (Op::Dot | Op::SafeDot))) => {
                    let safe = *op == Op::SafeDot;
                    safe_chain |= safe;
                    expr = self.after_dot(start, expr, safe)?;
                }
                Some(TokenKind::Op(Op::ColonColon)) => expr = self.path(start, expr)?,
                Some(TokenKind::Op(Op::LBracket)) if !(bare && spaced) => {
                    expr = self.index(start, expr)?;
                }
                Some(TokenKind::Op(Op::LParen))
                    if !spaced
                        && matches!(expr.kind, ExprKind::Const(_) | ExprKind::Path { .. }) =>
                {
                    return self.unsupported("тип с параметрами в выражении");
                }
                Some(TokenKind::Op(Op::LBrace)) if matches!(expr.kind, ExprKind::Local(_)) => {
                    let name = self.text(expr.span);
                    let message = format!("`{name}` это переменная, блок ей передать нельзя");
                    return fail(self.span(), message);
                }
                Some(TokenKind::Op(Op::LBrace)) if takes_block(&expr.kind) => {
                    expr = self.with_block(start, expr)?;
                }
                Some(TokenKind::Keyword(Keyword::Do)) if !self.no_do && takes_block(&expr.kind) => {
                    expr = self.with_block(start, expr)?;
                }
                Some(TokenKind::Op(Op::Minus)) if bare && spaced && !self.space_after() => {
                    return self.unclear_minus(expr.span);
                }
                // `foo & x` это оператор, а `foo &x` вызов с лямбдой.
                Some(TokenKind::Op(Op::Amp)) if self.space_after() => {
                    return Ok(chained(expr, safe_chain));
                }
                Some(kind) if bare && spaced && starts_argument(kind) => {
                    self.no_and()?;
                    if self.command_at != Some(first) {
                        return self.no_parens(expr.span);
                    }
                    let call = self.command(start, expr)?;
                    return Ok(chained(call, safe_chain));
                }
                _ => return Ok(chained(expr, safe_chain)),
            }
        }
        fail(self.span(), "слишком длинное выражение")
    }

    /// `target[...]`, отдельно от `postfix` тоже ради стека.
    fn index(&mut self, start: usize, target: Expr) -> Parsed<Expr> {
        let args = self.list(Op::RBracket)?;
        if args.is_empty() {
            return fail(self.span_from(start), "в `[]` нужен индекс");
        }
        let target = Box::new(target);
        Ok(self.expr(start, ExprKind::Index { target, args }))
    }

    /// Вызов без скобок там, где он не разрешён. Стоим на первом аргументе.
    fn no_parens(&self, callee: Span) -> Parsed<Expr> {
        let name = self.text(callee);
        let in_part = self.in_part();
        if in_part && matches!(self.peek(), Some(TokenKind::Symbol(_))) && !self.next_is(Op::Colon)
        {
            return fail(self.span(), SPACES);
        }
        if !in_part && name.ends_with('?') && self.colon_ahead() {
            return self.name_with_question(self.pos - 1);
        }
        if ruby_hint(name).is_some() {
            return self.ruby_call(callee);
        }
        fail(callee, format!("здесь нужны скобки: `{name}(...)`"))
    }

    // Отдельно от `postfix`, чтобы вложенные выражения занимали меньше стека.
    fn after_dot(&mut self, start: usize, receiver: Expr, safe: bool) -> Parsed<Expr> {
        self.pos += 1;
        self.skip_newlines();
        if let Some(TokenKind::Const(name)) = self.peek()
            && matches!(receiver.kind, ExprKind::Const(_) | ExprKind::Path { .. })
        {
            let scope = self.text(receiver.span);
            let message = format!("имя с большой буквы берут через `::`: `{scope}::{name}`");
            return fail(self.span(), message);
        }
        let name = self.name("после точки нужно имя")?;
        let args = self.call_args()?.unwrap_or_default();
        let kind = ExprKind::Call {
            receiver: Some(Box::new(receiver)),
            safe,
            name,
            args: args.list,
            block: args.block,
        };
        Ok(self.expr(start, kind))
    }

    /// `Http::Url`, стоим на `::`.
    fn path(&mut self, start: usize, scope: Expr) -> Parsed<Expr> {
        self.pos += 1;
        let name = match self.peek() {
            Some(TokenKind::Const(name)) => name.clone(),
            Some(TokenKind::Name(name)) => {
                let scope = self.text(scope.span);
                let message = format!("вызывают через точку: `{scope}.{name}`");
                return fail(self.span(), message);
            }
            _ => return self.expected("имя с большой буквы"),
        };
        self.pos += 1;
        let scope = Box::new(scope);
        Ok(self.expr(start, ExprKind::Path { scope, name }))
    }

    // Слова из Ruby

    fn at_name(&self, name: &str) -> bool {
        matches!(self.peek(), Some(TokenKind::Name(found)) if found == name)
    }

    /// Стоит ли здесь через пробел значение, как в `foo 1`.
    fn value_follows(&self, at: usize) -> bool {
        let Some(token) = self.tokens.get(at) else {
            return false;
        };
        let close = self
            .tokens
            .get(at + 1)
            .is_some_and(|t| !t.space_before && t.kind != TokenKind::Newline);
        token.space_before
            && match token.kind {
                TokenKind::Op(Op::Minus | Op::Amp) => close,
                ref kind => starts_argument(kind),
            }
    }

    /// Ошибка со словом, которого у нас нет, и его заменой.
    fn ruby_word<T>(&self, word: Span) -> Parsed<T> {
        fail(word, ruby_hint(self.text(word)).unwrap_or_default())
    }

    /// То же там, где слово похоже на вызов без скобок своей функции с таким именем.
    fn ruby_call<T>(&self, word: Span) -> Parsed<T> {
        let name = self.text(word);
        let hint = ruby_hint(name).unwrap_or_default();
        fail(
            word,
            format!("{hint}. Свою функцию с таким именем вызывай со скобками: `{name}(...)`"),
        )
    }

    /// `unless x` и `until x`, само слово уже прочитали. Имя искать поздно: раньше нашёлся бы
    /// лишний `end`.
    fn no_unless(&self, name: &str) -> Parsed<()> {
        if matches!(name, "unless" | "until")
            && !self.is_field(name)
            && self.value_follows(self.pos)
        {
            return self.ruby_call(self.tokens[self.pos - 1].span);
        }
        Ok(())
    }

    /// `ready and go`: `and` или `or` между именем и значением.
    fn no_and(&self) -> Parsed<()> {
        if let Some(TokenKind::Name(name)) = self.peek()
            && matches!(name.as_str(), "and" | "or")
            && !self.locals.contains(name)
            && self.value_follows(self.pos + 1)
        {
            return self.ruby_word(self.span());
        }
        Ok(())
    }

    /// `when 1` с начала строки прямо в теле ветки `case`.
    fn no_when(&self) -> Parsed<()> {
        if self.case_body == Some(self.depth)
            && self.at_name("when")
            && self.tokens[self.pos - 1].kind == TokenKind::Newline
            && !self.locals.iter().any(|name| name == "when")
            && self.value_follows(self.pos + 1)
        {
            return self.ruby_call(self.span());
        }
        Ok(())
    }

    /// Слово из Ruby после законченного выражения: обычного имени здесь быть не может.
    fn no_word_after_value(&self) -> Parsed<()> {
        match self.peek() {
            Some(TokenKind::Name(name))
                if matches!(name.as_str(), "unless" | "until" | "and" | "or") =>
            {
                self.ruby_word(self.span())
            }
            _ => Ok(()),
        }
    }

    fn unclear_minus(&self, callee: Span) -> Parsed<Expr> {
        let name = self.text(callee);
        let right = self
            .tokens
            .get(self.pos + 1)
            .map_or("1", |t| self.text(t.span));
        fail(
            self.span(),
            format!("непонятный минус, напиши `{name} - {right}` или `{name}(-{right})`"),
        )
    }

    /// Вызов без скобок: `puts x, y`.
    fn command(&mut self, start: usize, callee: Expr) -> Parsed<Expr> {
        let args = self.with_do(false, |p| {
            let mut args = Args::default();
            loop {
                p.arg(&mut args)?;
                if !p.eat_op(Op::Comma) {
                    return Ok(args);
                }
                p.skip_newlines();
            }
        })?;
        let mut call = self.make_call(callee)?;
        match &mut call.kind {
            ExprKind::Call {
                args: list, block, ..
            } => {
                *list = args.list;
                *block = args.block;
            }
            ExprKind::Super { args: list, block } => {
                *list = Some(args.list);
                *block = args.block;
            }
            _ => {}
        }
        if !self.no_do && self.at_keyword(Keyword::Do) {
            return self.with_block(start, call);
        }
        Ok(self.expr(start, call.kind))
    }

    /// Имя, после которого идут аргументы или блок, это вызов.
    fn make_call(&mut self, callee: Expr) -> Parsed<Expr> {
        let kind = match callee.kind {
            ExprKind::Call { .. } | ExprKind::Super { .. } => callee.kind,
            ExprKind::Name(name) => {
                self.forget_gone_read(callee.span);
                ExprKind::Call {
                    receiver: None,
                    safe: false,
                    name,
                    args: Vec::new(),
                    block: None,
                }
            }
            _ => return fail(callee.span, "это нельзя вызвать"),
        };
        Ok(Expr {
            kind,
            span: callee.span,
        })
    }

    // Блоки

    /// Вызов вместе с блоком, который начинается здесь.
    fn with_block(&mut self, start: usize, callee: Expr) -> Parsed<Expr> {
        if matches!(callee.kind, ExprKind::Super { args: None, .. }) {
            let message = "у `super` с блоком нужны скобки: `super(...) { ... }`";
            return fail(self.span(), message);
        }
        let mut call = self.make_call(callee)?;
        let name = match &call.kind {
            ExprKind::Call { name, .. } => name.clone(),
            _ => "super".to_string(),
        };
        if let ExprKind::Call { block, .. } | ExprKind::Super { block, .. } = &mut call.kind {
            if block.is_some() {
                return fail(self.span(), "у этого вызова блок уже есть");
            }
            let open = self.pos;
            let code = match self.code_block() {
                Err(_) if self.at_hash_arrow(open) => {
                    let message = format!(
                        "`{{` после вызова открывает блок, `Hash` берём в скобки: `{name}({{...}})`"
                    );
                    return fail(self.tokens[open].span, message);
                }
                code => code?,
            };
            *block = Some(BlockArg::Code(Box::new(code)));
        }
        Ok(self.expr(start, call.kind))
    }

    /// Споткнулись ли о `=>` в первой же команде блока, который открыт в `open`.
    fn at_hash_arrow(&self, open: usize) -> bool {
        let inside = self.tokens[open + 1..self.pos.max(open + 1)].iter();
        let mut inside = inside.skip_while(|t| t.kind == TokenKind::Newline);
        let mut depth = 0_i32;
        self.tokens[open].kind == TokenKind::Op(Op::LBrace)
            && self.at_op(Op::FatArrow)
            && self.tokens[open + 1].kind != TokenKind::Op(Op::Pipe)
            && inside.all(|t| {
                match t.kind {
                    TokenKind::Op(Op::LParen | Op::LBracket | Op::LBrace) => depth += 1,
                    TokenKind::Op(Op::RParen | Op::RBracket | Op::RBrace) => depth -= 1,
                    _ => {}
                }
                depth > 0 || t.kind != TokenKind::Newline
            })
            && depth == 0
    }

    /// `{ |a, b| ... }` или `do |a, b| ... end`
    fn code_block(&mut self) -> Parsed<CodeBlock> {
        let braces = self.at_op(Op::LBrace);
        let open = self.bump_span();
        let visible = self.locals.len();
        let params = self.block_params()?;
        let body = self.closed_body(open, braces, Around::Block)?;
        self.forget_locals(visible, "блока");
        Ok(CodeBlock {
            params,
            body,
            span: self.span_from(open.start),
        })
    }

    /// Команды и `}` или `end` после них. `open` это `{` или `do`, его уже прочитали.
    fn closed_body(&mut self, open: Span, braces: bool, around: Around) -> Parsed<Body> {
        let visible = self.locals.len();
        self.around.push(around);
        let mut body = self.statements()?;
        if !braces {
            let word = if around == Around::Lambda {
                "лямбды"
            } else {
                "блока"
            };
            body = self.guarded(body, visible, word)?;
        }
        self.around.pop();
        if self.at_keyword(Keyword::In) {
            return self.lost_branch();
        }
        if self.at_handler() {
            let word = self.text(self.span());
            let message =
                format!("`{word}` в `{{ }}` не бывает, напиши `do ... end` или внутри `begin`");
            return fail(self.span(), message);
        }
        if !braces && !self.at_closing_bracket() {
            self.close(open)?;
        } else if !(braces && self.eat_op(Op::RBrace)) {
            self.note_end();
            let (end, start) = if braces { ("}", "{") } else { ("end", "do") };
            return fail(open, format!("не хватает `{end}` для `{start}`"));
        }
        Ok(body)
    }

    /// `->(a : Int, b) { ... }` или `->(a : Int, b) do ... end`
    fn lambda(&mut self) -> Parsed<Expr> {
        let arrow = self.bump_span();
        if !self.at_op(Op::LParen) {
            return fail(arrow, "у лямбды нужны скобки: `->() { ... }`");
        }
        let visible = self.locals.len();
        let params = self.lambda_params()?;
        let braces = self.at_op(Op::LBrace);
        // `do` берём и там, где вызову его отдать нельзя: он точно относится к лямбде.
        if !braces && !self.at_keyword(Keyword::Do) {
            return self.expected("тело лямбды, `{ ... }` или `do ... end`");
        }
        let open = self.bump_span();
        let body = self.closed_body(open, braces, Around::Lambda)?;
        self.forget_locals(visible, "лямбды");
        let lambda = Lambda { params, body };
        Ok(self.expr(arrow.start, ExprKind::Lambda(Box::new(lambda))))
    }

    fn lambda_params(&mut self) -> Parsed<Vec<Param>> {
        self.pos += 1;
        let mut params = Vec::new();
        self.skip_newlines();
        while !self.eat_op(Op::RParen) {
            let start = self.start();
            self.no_group_param()?;
            self.no_rest_mark("лямбды")?;
            let name = self.new_param("лямбды")?;
            let ty = if self.eat_op(Op::Colon) {
                Some(self.ty()?)
            } else {
                None
            };
            if self.at_op(Op::Assign) {
                let message = "у параметра лямбды не бывает значения по умолчанию";
                return fail(self.span(), message);
            }
            params.push(Param {
                name,
                block: false,
                rest: false,
                ty,
                default: None,
                span: self.span_from(start),
            });
            self.comma_or(Op::RParen)?;
        }
        Ok(params)
    }

    /// `(a, b)` в параметрах `def` и лямбды.
    fn no_group_param(&self) -> Parsed<()> {
        if self.at_op(Op::LParen) {
            return self.unsupported("разбирать кортежи в параметрах `def` и лямбды");
        }
        Ok(())
    }

    /// Имя параметра блока или лямбды. Имя, которое видно вокруг, занять нельзя.
    fn new_param(&mut self, owner: &str) -> Parsed<String> {
        let span = self.span();
        let name = self.name("нужно имя параметра")?;
        no_bang(&name, span, "параметра")?;
        if name != "_" && self.locals.contains(&name) {
            let message = format!("`{name}` уже есть, назови параметр {owner} иначе");
            return fail(span, message);
        }
        self.not_a_field(&name, span, &format!("параметр {owner}"))?;
        self.locals.push(name.clone());
        Ok(name)
    }

    fn at_closing_bracket(&self) -> bool {
        matches!(
            self.peek(),
            Some(TokenKind::Op(Op::RBrace | Op::RParen | Op::RBracket))
        )
    }

    fn block_params(&mut self) -> Parsed<Vec<Slot>> {
        let mut params = Vec::new();
        if !self.eat_op(Op::Pipe) {
            return Ok(params);
        }
        loop {
            self.no_rest_mark("блока")?;
            params.push(self.slot(Owner::Block, &mut Vec::new())?);
            if self.eat_op(Op::Pipe) {
                return Ok(params);
            }
            if !self.eat_op(Op::Comma) {
                return self.expected("`,` или `|`");
            }
        }
    }

    /// Аргументы в скобках, если скобка стоит вплотную.
    fn call_args(&mut self) -> Parsed<Option<Args>> {
        if !self.at_op(Op::LParen) || self.space_before() {
            return Ok(None);
        }
        self.pos += 1;
        self.with_do(true, |p| {
            let mut args = Args::default();
            p.skip_newlines();
            while !p.eat_op(Op::RParen) {
                p.arg(&mut args)?;
                p.comma_or(Op::RParen)?;
            }
            Ok(Some(args))
        })
    }

    fn arg(&mut self, args: &mut Args) -> Parsed<()> {
        if let Some(block) = &args.block {
            return fail(block.span(), "аргумент с `&` должен быть последним");
        }
        if self.at_op(Op::Amp) {
            args.block = Some(self.block_value()?);
            return Ok(());
        }
        if let Some(name) = self.label()? {
            return self.named_arg(name, &mut args.list);
        }
        let star = self.star()?;
        let value = self.arg_value()?;
        self.plain_arg(star, value, &mut args.list)
    }

    // Эти функции отдельно от `arg`, чтобы вложенные вызовы занимали меньше стека.

    /// Имя аргумента, если дальше стоит `имя:`. Само имя ещё не прочитано.
    fn label(&self) -> Parsed<Option<String>> {
        let next = self.tokens.get(self.pos + 1);
        if self.peek() == Some(&TokenKind::Name("move".to_string()))
            && next.is_some_and(|t| t.space_before && matches!(t.kind, TokenKind::Name(_)))
        {
            return self.unsupported("`move`");
        }
        if !next.is_some_and(|t| t.kind == TokenKind::Op(Op::Colon) && !t.space_before) {
            return Ok(None);
        }
        Ok(match self.peek() {
            Some(TokenKind::Name(name)) => Some(name.clone()),
            Some(TokenKind::Keyword(word)) => Some(word.text().to_string()),
            _ => None,
        })
    }

    /// Читает `*` перед аргументом, если он там есть, и отдаёт его место.
    fn star(&mut self) -> Parsed<Option<usize>> {
        if !self.at_op(Op::Star) {
            return Ok(None);
        }
        let star = self.bump_span();
        if !self.peek().is_some_and(starts_expression) {
            return fail(star, "после `*` нужна коллекция: `*items`");
        }
        Ok(Some(star.start))
    }

    /// Значение, перед которым была `*`, если `star` есть.
    fn starred(&self, star: Option<usize>, value: Expr) -> Expr {
        match star {
            Some(start) => self.expr(start, ExprKind::Splat(Box::new(value))),
            None => value,
        }
    }

    /// Обычный аргумент, который уже прочитали. `star` это место `*` перед ним.
    fn plain_arg(&self, star: Option<usize>, value: Expr, args: &mut Vec<Arg>) -> Parsed<()> {
        let value = self.starred(star, value);
        if args.last().is_some_and(|a| a.name.is_some()) {
            return fail(value.span, "обычный аргумент после именованного нельзя");
        }
        args.push(Arg { name: None, value });
        Ok(())
    }

    /// `name: value`, стоим на имени.
    fn named_arg(&mut self, name: String, args: &mut Vec<Arg>) -> Parsed<()> {
        self.new_label(&name, args)?;
        let start = self.start();
        let value = if self.at_short_arg() {
            self.short_arg()?
        } else {
            self.pos += 2;
            self.arg_value()?
        };
        let name = name.into();
        let name = Some(Label { name, start });
        args.push(Arg { name, value });
        Ok(())
    }

    fn new_label(&self, name: &str, args: &[Arg]) -> Parsed<()> {
        let known = |a: &Arg| a.name.as_ref().is_some_and(|known| *known.name == *name);
        if args.iter().any(known) {
            return fail(self.span(), format!("аргумент `{name}` уже есть"));
        }
        Ok(())
    }

    /// `name:` без значения то же, что `name: name`.
    fn at_short_arg(&self) -> bool {
        matches!(
            self.tokens.get(self.pos + 2).map(|t| &t.kind),
            None | Some(
                TokenKind::Newline
                    | TokenKind::Op(Op::Comma | Op::RParen | Op::RBrace)
                    | TokenKind::Keyword(Keyword::End)
            )
        )
    }

    fn short_arg(&mut self) -> Parsed<Expr> {
        let value = self.primary()?;
        self.pos += 1;
        Ok(value)
    }

    /// `&double` или `&:name`
    fn block_value(&mut self) -> Parsed<BlockArg> {
        let start = self.bump_span().start;
        if self.at_op(Op::Colon) || matches!(self.peek(), Some(TokenKind::Symbol(_))) {
            return self.block_method(start);
        }
        let value = Box::new(self.arg_value()?);
        let span = self.span_from(start);
        Ok(BlockArg::Value { value, span })
    }

    /// `&:name`, `&` уже прочитали.
    fn block_method(&mut self, start: usize) -> Parsed<BlockArg> {
        let name = match self.peek() {
            Some(TokenKind::Symbol(name))
                if !name.starts_with(|c: char| c.is_ascii_uppercase()) =>
            {
                name.clone()
            }
            _ => {
                let message = "после `&:` нужно имя метода с маленькой буквы: `&:name`";
                return fail(self.span(), message);
            }
        };
        self.pos += 1;
        let span = self.span_from(start);
        Ok(BlockArg::Method(Box::new(MethodName { name, span })))
    }

    /// Выражения через запятую в скобках.
    fn list(&mut self, close: Op) -> Parsed<Vec<Expr>> {
        self.pos += 1;
        self.with_do(true, |p| {
            let mut items = Vec::new();
            p.skip_newlines();
            while !p.eat_op(close) {
                items.push(p.arg_value()?);
                p.comma_or(close)?;
            }
            Ok(items)
        })
    }

    /// То же для `[ ]` и `Set[ ]`: перед элементом может быть `*`.
    fn items(&mut self) -> Parsed<Vec<Expr>> {
        self.pos += 1;
        self.with_do(true, |p| {
            let mut items = Vec::new();
            p.skip_newlines();
            while !p.eat_op(Op::RBracket) {
                let star = p.star()?;
                let value = p.arg_value()?;
                items.push(p.starred(star, value));
                p.comma_or(Op::RBracket)?;
            }
            Ok(items)
        })
    }

    /// После элемента списка идёт запятая и следующий элемент или закрывающая скобка.
    /// Если скобка на новой строке, запятая перед ней разрешена.
    fn comma_or(&mut self, close: Op) -> Parsed<()> {
        if self.eat_op(Op::Comma) {
            let one_line = !self.at_newline();
            self.skip_newlines();
            if one_line && self.at_op(close) {
                return self.unexpected();
            }
            return Ok(());
        }
        self.skip_newlines();
        if self.at_op(close) {
            return Ok(());
        }
        self.expected(&format!("`,` или `{}`", close.text()))
    }

    fn primary(&mut self) -> Parsed<Expr> {
        let start = self.start();
        let Some(kind) = self.peek().cloned() else {
            return self.unexpected();
        };
        let kind = match kind {
            TokenKind::Int(value) => ExprKind::Int(value),
            TokenKind::Float(value) => ExprKind::Float(value),
            TokenKind::Symbol(name) => return self.symbol(name),
            TokenKind::Const(name) if name == "Set" && self.next_is(Op::LBracket) => {
                return self.set();
            }
            TokenKind::Const(name) => ExprKind::Const(name),
            TokenKind::Keyword(Keyword::Nil) => ExprKind::Nil,
            TokenKind::Keyword(Keyword::True) => ExprKind::Bool(true),
            TokenKind::Keyword(Keyword::False) => ExprKind::Bool(false),
            TokenKind::Keyword(Keyword::SelfKw) => ExprKind::SelfRef,
            TokenKind::Keyword(Keyword::If) => return self.if_value(),
            TokenKind::Keyword(Keyword::Case) => return self.case(),
            TokenKind::Keyword(Keyword::Begin) => return self.begin(),
            TokenKind::Str { tag: None, parts } => ExprKind::Str(self.string(&parts)?),
            TokenKind::Str { tag: Some(tag), .. } => {
                return self.unsupported(&format!("макрос `{tag}\"...\"`"));
            }
            TokenKind::Name(name) => return self.name_or_call(start, name),
            TokenKind::Keyword(Keyword::Super) => return self.super_call(start),
            // `-2` это одно число: `-2.abs` даёт 2.
            TokenKind::Op(Op::Minus) if self.at_negative_number() => {
                self.pos += 1;
                let value = Box::new(self.primary()?);
                let op = Op::Minus;
                return Ok(self.expr(start, ExprKind::Unary { op, value }));
            }
            TokenKind::Op(Op::LParen) => return self.parens(),
            TokenKind::Op(Op::LBracket) => {
                let items = self.items()?;
                return Ok(self.expr(start, ExprKind::Array(items)));
            }
            TokenKind::Op(Op::Range | Op::RangeExclusive) => {
                let message = "диапазон без начала здесь берём в скобки: `(..5)`";
                return fail(self.span(), message);
            }
            TokenKind::Op(Op::LBrace) => return self.hash(),
            TokenKind::Op(Op::Arrow) => return self.lambda(),
            TokenKind::Op(op @ (Op::At | Op::Dollar)) => {
                return self.unsupported(&format!("`{}`", op.text()));
            }
            TokenKind::Keyword(
                Keyword::Class | Keyword::Struct | Keyword::Enum | Keyword::Module,
            ) => {
                return self.nested_declaration();
            }
            TokenKind::Keyword(
                word @ (Keyword::Mixin | Keyword::Macro | Keyword::Quote | Keyword::Include),
            ) => return self.unsupported(&format!("`{}`", word.text())),
            TokenKind::Keyword(Keyword::Raise) => {
                return fail(
                    self.span(),
                    "`raise` это отдельная команда, внутри выражения её пишут только после `??`, \
                     `||`, `&&` и в `a ? b : c`",
                );
            }
            _ => return self.unexpected(),
        };
        self.pos += 1;
        Ok(self.expr(start, kind))
    }

    fn symbol(&mut self, name: String) -> Parsed<Expr> {
        let span = self.bump_span();
        if self.at_op(Op::LParen) && !self.space_before() {
            let data = self.text(Span {
                start: span.end,
                end: self.closing_bracket(),
            });
            let message =
                format!("вариант с данными пишем с именем `enum`, например `Payment.{name}{data}`");
            return fail(span, message);
        }
        Ok(self.expr(span.start, ExprKind::Symbol(name)))
    }

    // Отдельно от `primary`, чтобы вложенные скобки занимали меньше стека.
    fn name_or_call(&mut self, start: usize, name: String) -> Parsed<Expr> {
        self.pos += 1;
        let kind = if let Some(args) = self.call_args()? {
            self.note_assert_call(&name, start);
            ExprKind::Call {
                receiver: None,
                safe: false,
                name,
                args: args.list,
                block: args.block,
            }
        } else if self.locals.contains(&name) {
            ExprKind::Local(name)
        } else {
            self.inside_expression(&name)?;
            self.no_unless(&name)?;
            self.note_gone(&name, start);
            ExprKind::Name(name)
        };
        Ok(self.expr(start, kind))
    }

    fn super_call(&mut self, start: usize) -> Parsed<Expr> {
        self.pos += 1;
        let kind = match self.call_args()? {
            Some(args) => ExprKind::Super {
                args: Some(args.list),
                block: args.block,
            },
            None => ExprKind::Super {
                args: None,
                block: None,
            },
        };
        Ok(self.expr(start, kind))
    }

    fn note_gone(&mut self, name: &str, start: usize) {
        let Some((_, word)) = self.gone.iter().rev().find(|(gone, _)| gone == name) else {
            return;
        };
        let hint = match *word {
            "`if`" => format!("Напиши `{name} = if ...` или создай её до `if`"),
            GUARDED => "Возьми код в `begin` и создай её до него".to_string(),
            RESCUED => "Ошибку видно только в этом `rescue`".to_string(),
            word => format!("Создай её до {word}"),
        };
        let error = Error {
            span: self.span_from(start),
            message: format!("`{name}` создана внутри {word} и здесь не видна. {hint}"),
        };
        self.note_unknown(name, error);
    }

    /// Ошибка, если такой функции или метода не окажется и в других файлах.
    fn note_unknown(&mut self, name: &str, error: Error) {
        self.gone_reads.push(GoneRead {
            name: name.to_string(),
            modules: self.modules.clone(),
            parent: self.parent.clone(),
            in_class: self.class_fields.is_some(),
            error,
        });
    }

    /// Имя оказалось новой переменной или вызовом с аргументами, а не чтением.
    fn forget_gone_read(&mut self, name: Span) {
        self.gone_reads.retain(|read| read.error.span != name);
    }

    fn parens(&mut self) -> Parsed<Expr> {
        let start = self.bump_span().start;
        self.skip_newlines();
        if self.eat_op(Op::RParen) {
            return fail(self.span_from(start), SHORT_TUPLE);
        }
        let mut value = self.with_do(true, Self::value)?;
        if self.at_op(Op::Comma) {
            return self.tuple(start, value);
        }
        self.skip_newlines();
        if !self.eat_op(Op::RParen) {
            return self.expected("`)`");
        }
        value.span = self.span_from(start);
        Ok(value)
    }

    // `tuple` и `hash` сами меняют `no_do`: замыкание для `with_do` занимало бы стек.

    /// `(a, b)`, первое значение уже прочитали.
    fn tuple(&mut self, start: usize, first: Expr) -> Parsed<Expr> {
        let mut items = vec![first];
        if self.next_is(Op::RParen) {
            self.pos += 2;
            return fail(self.span_from(start), SHORT_TUPLE);
        }
        let outer = std::mem::replace(&mut self.no_do, false);
        self.comma_or(Op::RParen)?;
        while !self.eat_op(Op::RParen) {
            items.push(self.arg_value()?);
            self.comma_or(Op::RParen)?;
        }
        self.no_do = outer;
        if items.len() < 2 {
            return fail(self.span_from(start), SHORT_TUPLE);
        }
        Ok(self.expr(start, ExprKind::Tuple(items)))
    }

    /// `Set[1, 2]`, стоим на `Set`.
    fn set(&mut self) -> Parsed<Expr> {
        let start = self.bump_span().start;
        if self.space_before() {
            return fail(self.span(), "между `Set` и `[` пробел не нужен: `Set[...]`");
        }
        let items = self.items()?;
        Ok(self.expr(start, ExprKind::Set(items)))
    }

    /// `{"a" => 1}`
    fn hash(&mut self) -> Parsed<Expr> {
        let open = self.pos;
        self.pos += 1;
        let outer = std::mem::replace(&mut self.no_do, false);
        let mut pairs = Vec::new();
        self.skip_newlines();
        while !self.eat_op(Op::RBrace) {
            self.before_key(open)?;
            let key = self.arg_value()?;
            self.hash_arrow(open, key.span)?;
            pairs.push((key, self.arg_value()?));
            self.hash_goes_on(open)?;
            self.comma_or(Op::RBrace)?;
        }
        self.no_do = outer;
        Ok(self.expr(self.tokens[open].span.start, ExprKind::Hash(pairs)))
    }

    /// Ошибка, если вместо ключа стоит `a:`. `open` это номер токена `{`.
    fn before_key(&self, open: usize) -> Parsed<()> {
        self.hash_goes_on(open)?;
        let next = self.tokens.get(self.pos + 1);
        let label = next.is_some_and(|t| t.kind == TokenKind::Op(Op::Colon) && !t.space_before);
        let word = matches!(
            self.peek(),
            Some(TokenKind::Name(_) | TokenKind::Const(_) | TokenKind::Keyword(_))
        );
        if !(label && word) {
            return Ok(());
        }
        let name = self.text(self.span());
        let message = format!(
            "записи `{{{name}: ...}}` нет: пиши ключ `\"{name}\" => ...` или заведи `struct`"
        );
        fail(self.span(), message)
    }

    /// Читает `=>` после ключа.
    fn hash_arrow(&mut self, open: usize, key: Span) -> Parsed<()> {
        if self.eat_op(Op::FatArrow) {
            self.skip_newlines();
            return self.hash_goes_on(open);
        }
        self.hash_goes_on(open)?;
        match self.peek() {
            Some(TokenKind::Op(Op::Colon)) => {
                let message = format!("после ключа нужно `=>`: `{} => ...`", self.text(key));
                fail(self.span(), message)
            }
            Some(TokenKind::Op(Op::Comma | Op::RBrace)) => {
                let message = "у `Hash` после ключа идёт `=>` и значение, \
                               а значения без ключей хранит `Set`: `Set[1, 2]`";
                fail(key, message)
            }
            _ => self.expected("`=>` и значение"),
        }
    }

    /// Ошибка, если `{` не закрыли: код кончился, закрылась скобка снаружи или пошла новая
    /// строка, а `}` дальше нет.
    fn hash_goes_on(&self, open: usize) -> Parsed<()> {
        let next = self.tokens.get(self.after_newlines()).map(|t| &t.kind);
        let lost = match next {
            None | Some(TokenKind::Op(Op::RParen | Op::RBracket)) => true,
            Some(TokenKind::Op(Op::RBrace | Op::Comma)) => false,
            _ => self.at_newline() && !self.is_closed(open),
        };
        if lost {
            if next.is_none() {
                self.note_code_end();
            }
            return fail(self.tokens[open].span, "не хватает `}` для `{`");
        }
        Ok(())
    }

    /// Есть ли у скобки с этим номером пара.
    fn is_closed(&self, open: usize) -> bool {
        let mut depth = 0_usize;
        for token in &self.tokens[open..] {
            match token.kind {
                TokenKind::Op(Op::LParen | Op::LBracket | Op::LBrace) => depth += 1,
                TokenKind::Op(Op::RParen | Op::RBracket | Op::RBrace) => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return true;
            }
        }
        false
    }

    fn if_value(&mut self) -> Parsed<Expr> {
        let word = self.span();
        let mut branches = Vec::new();
        while branches.is_empty() || self.at_keyword(Keyword::Elsif) {
            self.pos += 1;
            let condition = self.value()?;
            if !self.eat_keyword(Keyword::Then) && !self.at_newline() {
                return self.expected("`then` или новая строка");
            }
            branches.push((condition, self.body("`if`")?));
        }
        let otherwise = if self.eat_keyword(Keyword::Else) {
            Some(self.body("`if`")?)
        } else {
            None
        };
        self.close(word)?;
        let kind = ExprKind::If {
            branches,
            otherwise,
        };
        Ok(self.expr(word.start, kind))
    }

    fn string(&mut self, parts: &[StrPart]) -> Parsed<Vec<StrPiece>> {
        let string = self.span();
        let mut pieces = Vec::new();
        for part in parts {
            let code = match part {
                StrPart::Text(text) => {
                    pieces.push(StrPiece::Text(text.clone()));
                    continue;
                }
                StrPart::Code(code) => code,
            };
            let mut code = without_comments(code);
            // Переносы внутри нужны блоку из нескольких строк, по краям они лишние.
            let is_code = |t: &Token| t.kind != TokenKind::Newline;
            code.truncate(code.iter().rposition(is_code).map_or(0, |last| last + 1));
            code.drain(..code.iter().position(is_code).unwrap_or(0));
            let Some(last) = code.last() else {
                return fail(string, "в `#{}` нужно выражение");
            };
            // Читаем вставку тем же парсером: переменные в ней те же.
            let end = std::mem::replace(&mut self.end, last.span.end);
            let tokens = std::mem::replace(&mut self.tokens, code);
            let pos = std::mem::take(&mut self.pos);
            let value = self.with_do(true, Self::value)?;
            if self.peek().is_some() {
                return self.unexpected();
            }
            self.end = end;
            self.tokens = tokens;
            self.pos = pos;
            pieces.push(StrPiece::Value(value));
        }
        Ok(pieces)
    }

    /// Запоминает для ошибки, что текст кончился, если это так.
    fn note_end(&self) {
        if self.peek().is_none() {
            self.note_code_end();
        }
    }

    /// То же, когда кода дальше точно нет. Конец `#{}` это не конец текста.
    fn note_code_end(&self) {
        self.ran_out.set(self.end == self.base + self.source.len());
    }

    // Токены

    fn peek(&self) -> Option<&TokenKind> {
        self.tokens.get(self.pos).map(|t| &t.kind)
    }

    fn at_op(&self, op: Op) -> bool {
        self.peek() == Some(&TokenKind::Op(op))
    }

    fn at_keyword(&self, keyword: Keyword) -> bool {
        self.peek() == Some(&TokenKind::Keyword(keyword))
    }

    fn at_newline(&self) -> bool {
        self.peek() == Some(&TokenKind::Newline)
    }

    fn eat_op(&mut self, op: Op) -> bool {
        let found = self.at_op(op);
        self.pos += usize::from(found);
        found
    }

    fn eat_keyword(&mut self, keyword: Keyword) -> bool {
        let found = self.at_keyword(keyword);
        self.pos += usize::from(found);
        found
    }

    /// Слово, занятое только в своём месте.
    fn eat_word(&mut self, word: &str) -> bool {
        let found = matches!(self.peek(), Some(TokenKind::Name(name)) if name == word);
        self.pos += usize::from(found);
        found
    }

    fn name(&mut self, message: &str) -> Parsed<String> {
        let Some(TokenKind::Name(name)) = self.peek() else {
            return fail(self.span(), message);
        };
        let name = name.clone();
        self.pos += 1;
        Ok(name)
    }

    fn skip_newlines(&mut self) {
        self.pos = self.after_newlines();
    }

    fn after_newlines(&self) -> usize {
        let mut pos = self.pos;
        while self
            .tokens
            .get(pos)
            .is_some_and(|t| t.kind == TokenKind::Newline)
        {
            pos += 1;
        }
        pos
    }

    fn space_before(&self) -> bool {
        self.tokens.get(self.pos).is_some_and(|t| t.space_before)
    }

    fn space_after(&self) -> bool {
        self.tokens
            .get(self.pos + 1)
            .is_none_or(|t| t.space_before || t.kind == TokenKind::Newline)
    }

    /// Есть ли дальше выражение. `if` не считаем: это условие в конце строки.
    fn starts_operand(&self) -> bool {
        !self.at_keyword(Keyword::If) && self.peek().is_some_and(starts_expression)
    }

    // Места и ошибки

    /// Место текущего токена, в конце файла пустое.
    fn span(&self) -> Span {
        let end = Span {
            start: self.end,
            end: self.end,
        };
        self.tokens.get(self.pos).map_or(end, |t| t.span)
    }

    fn start(&self) -> usize {
        self.span().start
    }

    fn bump_span(&mut self) -> Span {
        let span = self.span();
        self.pos += 1;
        span
    }

    /// От `start` до конца последнего прочитанного токена.
    fn span_from(&self, start: usize) -> Span {
        let end = self.tokens[self.pos - 1].span.end;
        Span { start, end }
    }

    fn expr(&self, start: usize, kind: ExprKind) -> Expr {
        Expr {
            kind,
            span: self.span_from(start),
        }
    }

    fn text(&self, span: Span) -> &str {
        &self.source[span.start - self.base..span.end - self.base]
    }

    fn enter(&mut self) -> Parsed<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return fail(self.span(), "слишком глубокая вложенность");
        }
        Ok(())
    }

    fn found(&self) -> String {
        match self.peek() {
            None => "конец кода".to_string(),
            Some(TokenKind::Newline) => "конец строки".to_string(),
            Some(TokenKind::Str { .. }) => "строка".to_string(),
            Some(_) => format!("`{}`", self.text(self.span())),
        }
    }

    fn unexpected<T>(&self) -> Parsed<T> {
        self.no_word_after_value()?;
        if self.at_op(Op::Question) {
            let message = "`?` ставь в той же строке, что и условие: `a ? b : c`";
            return fail(self.span(), message);
        }
        // `x?1:2`
        if !self.space_before()
            && self.peek().is_some_and(starts_expression)
            && self.is_question_name(self.pos - 1)
        {
            return self.name_with_question(self.pos - 1);
        }
        fail(self.span(), format!("не ждали здесь: {}", self.found()))
    }

    fn expected<T>(&self, what: &str) -> Parsed<T> {
        self.no_word_after_value()?;
        fail(
            self.span(),
            format!("нужно: {what}, а здесь {}", self.found()),
        )
    }

    fn unsupported<T>(&self, what: &str) -> Parsed<T> {
        fail(self.span(), format!("пока не умею {what}"))
    }
}

fn fail<T>(span: Span, message: impl Into<String>) -> Parsed<T> {
    Err(Box::new(Error {
        span,
        message: message.into(),
    }))
}

/// Готовая цепочка. `safe` говорит, есть ли в ней `?.`.
fn chained(expr: Expr, safe: bool) -> Expr {
    if !safe {
        return expr;
    }
    let span = expr.span;
    let kind = ExprKind::Chain(Box::new(expr));
    Expr { kind, span }
}

/// `5` или `-5`.
fn is_int(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Int(_) => true,
        ExprKind::Unary { value, .. } => matches!(value.kind, ExprKind::Int(_)),
        _ => false,
    }
}

/// Имя с `!` это уже вызов, поэтому назвать так переменную или параметр нельзя.
fn no_bang(name: &str, span: Span, owner: &str) -> Parsed<()> {
    if name.ends_with('!') {
        return fail(span, format!("у {owner} в имени не бывает `!`"));
    }
    Ok(())
}

/// Есть ли прямо в этом теле функция с таким именем.
fn has_def(body: &[Expr], name: &str) -> bool {
    body.iter()
        .any(|e| matches!(&e.kind, ExprKind::Def(def) if def.name == name))
}

/// Где объявлена функция.
struct FunctionPlace<'a> {
    file: usize,
    /// Модули вокруг, снаружи внутрь.
    modules: Vec<&'a str>,
}

impl FunctionPlace<'_> {
    /// Видна ли она без имени модуля в коде внутри этих модулей.
    fn is_visible_in(&self, modules: &[String]) -> bool {
        self.modules.len() <= modules.len() && self.modules.iter().zip(modules).all(|(a, b)| a == b)
    }
}

/// Все функции файлов и модулей по имени.
fn functions_by_name(trees: &[Tree]) -> HashMap<&str, Vec<FunctionPlace<'_>>> {
    let mut functions: HashMap<&str, Vec<FunctionPlace>> = HashMap::new();
    for (file, tree) in trees.iter().enumerate() {
        let mut bodies: Vec<(Vec<&str>, &[Expr])> = vec![(Vec::new(), &tree.body)];
        while let Some((modules, body)) = bodies.pop() {
            for expr in body {
                match &expr.kind {
                    ExprKind::Def(def) => {
                        let modules = modules.clone();
                        let place = FunctionPlace { file, modules };
                        functions.entry(&def.name).or_default().push(place);
                    }
                    ExprKind::Module(module) => {
                        let mut inside = modules.clone();
                        inside.push(&module.name);
                        bodies.push((inside, &module.body));
                    }
                    _ => {}
                }
            }
        }
    }
    functions
}

/// Все классы программы по последнему имени. Какой из одноимённых нужен, знает только перевод
/// в IR.
fn classes_by_name(trees: &[Tree]) -> HashMap<&str, Vec<&Class>> {
    let mut classes: HashMap<&str, Vec<&Class>> = HashMap::new();
    let mut bodies: Vec<&[Expr]> = trees.iter().map(|tree| &*tree.body).collect();
    while let Some(body) = bodies.pop() {
        for expr in body {
            match &expr.kind {
                ExprKind::Class(class) => {
                    classes.entry(&class.name).or_default().push(class);
                    bodies.push(&class.items);
                }
                ExprKind::Module(module) => bodies.push(&module.body),
                _ => {}
            }
        }
    }
    classes
}

/// Может ли такое поле или метод быть у предка. `private` наследнику не видно. Если решили
/// неправильно, о неизвестном имени скажет перевод в IR, как и о наследовании по кругу.
fn is_inherited(classes: &HashMap<&str, Vec<&Class>>, read: &GoneRead) -> bool {
    let mut seen = HashSet::new();
    let mut next: Vec<&str> = read.parent.as_deref().into_iter().collect();
    while let Some(name) = next.pop() {
        if !seen.insert(name) {
            continue;
        }
        for class in classes.get(name).into_iter().flatten() {
            let is_private = |field: &Field| matches!(field.mark, Some((Mark::Private, _)));
            let mut fields = class.fields.iter();
            let mut methods = class.methods.iter();
            if fields.any(|field| field.name == read.name && !is_private(field))
                || methods.any(|method| method.def.name == read.name && method.private.is_none())
            {
                return true;
            }
            let parent = class.parent.as_ref().and_then(|parent| parent.path.last());
            next.extend(parent.map(String::as_str));
        }
    }
    false
}

/// Может ли после этого стоять блок. О `super` без скобок скажет `with_block`.
fn takes_block(callee: &ExprKind) -> bool {
    matches!(
        callee,
        ExprKind::Name(_) | ExprKind::Call { .. } | ExprKind::Super { .. }
    )
}

fn mark(word: &str) -> Option<Mark> {
    match word {
        "private" => Some(Mark::Private),
        "writable" => Some(Mark::Writable),
        _ => None,
    }
}

/// Знаки, которые не похожи на оператор после `def`.
fn is_punctuation(op: Op) -> bool {
    matches!(
        op,
        Op::LParen | Op::RParen | Op::RBracket | Op::LBrace | Op::RBrace | Op::Comma | Op::Colon
    )
}

fn is_assign(op: Op) -> bool {
    matches!(
        op,
        Op::Assign
            | Op::PlusAssign
            | Op::MinusAssign
            | Op::StarAssign
            | Op::SlashAssign
            | Op::PercentAssign
            | Op::AmpAssign
            | Op::PipeAssign
            | Op::CaretAssign
            | Op::ShlAssign
            | Op::ShrAssign
            | Op::CoalesceAssign
    )
}

fn is_comparison(op: Op) -> bool {
    matches!(
        op,
        Op::Less | Op::LessEq | Op::Greater | Op::GreaterEq | Op::EqEq | Op::NotEq | Op::Compare
    )
}

/// Сила оператора, больше значит сильнее.
fn binary_power(op: Op) -> Option<u8> {
    Some(match op {
        Op::OrOr => 0,
        Op::AndAnd => 1,
        Op::EqEq | Op::NotEq | Op::Compare => 2,
        Op::Less | Op::LessEq | Op::Greater | Op::GreaterEq => 3,
        Op::Coalesce => 4,
        Op::Pipe | Op::Caret => 5,
        Op::Amp => 6,
        Op::Shl | Op::Shr => 7,
        Op::Plus | Op::Minus | Op::WrappingPlus | Op::WrappingMinus => 8,
        Op::Star | Op::Slash | Op::Percent | Op::WrappingStar => 9,
        _ => return None,
    })
}

fn starts_expression(kind: &TokenKind) -> bool {
    match kind {
        TokenKind::Name(_)
        | TokenKind::Const(_)
        | TokenKind::Int(_)
        | TokenKind::Float(_)
        | TokenKind::Symbol(_)
        | TokenKind::Str { .. } => true,
        TokenKind::Keyword(word) => matches!(
            word,
            Keyword::Nil
                | Keyword::True
                | Keyword::False
                | Keyword::SelfKw
                | Keyword::Super
                | Keyword::If
                | Keyword::Case
                | Keyword::Begin
                | Keyword::Raise
                | Keyword::Try
                | Keyword::Quote
        ),
        TokenKind::Op(op) => matches!(
            op,
            Op::LParen
                | Op::LBracket
                | Op::LBrace
                | Op::Minus
                | Op::Bang
                | Op::Tilde
                | Op::Arrow
                | Op::Dollar
        ),
        TokenKind::Comment(_) | TokenKind::Newline => false,
    }
}

/// Может ли с этого токена начаться аргумент вызова без скобок.
fn starts_argument(kind: &TokenKind) -> bool {
    // `foo - 1` это вычитание, `foo if x` условие, `foo { }` блок.
    let other = matches!(
        kind,
        TokenKind::Op(Op::Minus | Op::LBrace) | TokenKind::Keyword(Keyword::If)
    );
    // `&double` это лямбда вместо блока, её читает `arg`.
    starts_expression(kind) && !other || *kind == TokenKind::Op(Op::Amp)
}
