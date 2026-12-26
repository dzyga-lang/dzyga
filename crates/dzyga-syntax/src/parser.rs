use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::iter::Peekable;
use std::sync::Arc;

use crate::ast::{
    Arg, Begin, BlockArg, Body, Borrow, Branch, Class, ClassKind, CodeBlock, Decorated, Decorator,
    Def, Enum, Example, Expect, Expected, Expr, ExprKind, Extend, Field, FieldPattern, Group,
    GroupItemKind, GroupName, Hook, Include, Label, Lambda, Let, Mark, Method, MethodName, Module,
    Param, Pattern, PatternKind, RescuePart, Slot, SlotKind, Stop, StrPiece, Stub, StubTypes, Test,
    TestOptions, TestSetup, Type, TypeKind, TypeParam, TypePath, Variant, VariantData,
};
use crate::docs::Written;
use crate::lexer::lex_as;
use crate::names::Origins;
use crate::{Error, Keyword, Op, Span, StrPart, Token, TokenKind, ast, ruby_hint};

mod config;
mod contracts;
mod factories;
mod helpers;
mod keyed;
mod macros;
mod meaning;
mod on_error;
pub mod patches;
mod rust;
mod singles;
mod supervisors;
mod tables;
pub mod timers;
mod type_names;
mod wrappers;

use wrappers::Inside;
pub use wrappers::{VALUE, indent, is_one_line};

pub use config::not_literal;
pub use macros::{CallPlace, Known, MacroArg, MacroCall, Macros};
pub use meaning::WORDS_FOR_MACROS;
use rust::is_without_body;

/// How many expressions can be nested in each other.
const MAX_DEPTH: usize = 128;
/// How many operators or calls can be in one chain.
const MAX_CHAIN: usize = 1000;

/// Words that start a declaration if a name comes next.
const DECLARATIONS: &[&str] = &["decorator", "extend", "patch", "use"];
/// Words before a field, a `def` or a declaration.
const MODIFIERS: &[&str] = &[
    "private", "internal", "writable", "lazy", "abstract", "secret", "key",
];
/// Words of tests. An own function with such a name stays a function, except in the word's own
/// place.
pub(crate) const TEST_WORDS: &[&str] = &[
    "assert",
    "describe",
    "context",
    "it",
    "let",
    "before",
    "after",
    "around",
    "before_worker",
    "test_setup",
    "stub",
    "should",
    "matcher",
    "shared_examples",
    "it_behaves_like",
    "factory",
];

/// The error about `borrow` before a type that cannot have it.
pub fn no_borrow(ty: &str) -> String {
    format!(
        "not supported yet: `borrow` with type `{ty}`, for now only with `Array(T)`, `Hash(K, V)`, \
         `Set(T)` and a `struct`"
    )
}

/// Nobody can take these names.
pub const BUILTIN_TYPES: &[&str] = &[
    "Int", "Float", "Bool", "String", "Symbol", "Array", "Hash", "Set", "Range", "Error",
    "Dynamic", "Future", "Type",
];
const ONLY_CAPITAL: &str = "only a name with a capital letter can come after `::`: `::Http`";
const BORROW_IN_A_CALL: &str = "`borrow` is not written in a call, only in the type of a \
                                parameter. Pass the array itself";

const INTERNAL: &str = "`internal` is only written before `class`, `struct`, `module`, `mixin`, `enum`, `type`, \
                        `actor` and `def`, directly in a file, a module or a type and never with `private`, \
                        and before `macro` and `decorator` directly in a file or a module";
const ACTOR_NAME: &str = "the name of an actor starts with a capital letter: `actor Account`";
const ONLY_IN_MIXIN: &str = "`abstract def` is only allowed in a `mixin`";
const NO_INCLUDE: &str = "`include` is only allowed in `class`, `struct`, `mixin`, `extend`, a group \
                          of tests and `test_setup`";
const ONLY_LOCALS: &str = "when there are several names to the left of `=`, they can only be variables, `_` and the same groups in parentheses";
const INT_BOUND: &str = "range bounds in a branch are integers, compare the rest in a condition: \
                         `in n if n <= ...`";
const NO_END: &str = "the end of the range is needed after `..`: `..5`";
const SPACES: &str = "spaces are needed around `?` and `:`: `a ? b : c`";
const NO_SECOND: &str = "`:` and a second value are needed after `?`: `a ? b : c`";
/// The translation to IR says the same about `Hash.new` and `Hash["a", 1]`.
const NEW_HASH: &str = "`Hash` is a built-in type, create it like this: `{\"a\" => 1}`, an empty \
                        one: `{}`";
const SHORT_TUPLE: &str = "a tuple has at least two values";
/// What a part of the code with its own `rescue` or `finally` but no `begin` was for `gone`.
const GUARDED: &str = "the body with `rescue` or `finally`";
const IN_MIXIN: &str = "directly in a mixin there can only be fields, `lazy`, `let`, \
                        `def`, `abstract def`, `include`, `macro` and a `private` line";
const IN_EXTENSION: &str = "an extension only adds methods: inside there can only be `def`, `include` and a \
                            `private` line";
const IN_DECORATOR: &str = "directly in a decorator there can only be fields and one `around do |call| ... end`, or only one \
     `mark do |method| ... end`";
const NEEDS_AROUND: &str = "a decorator needs one `around do |call| ... end`, or one \
                            `mark do |method| ... end` if it does not change the call";
const NO_LEAVING: &str = "there is no loop here, in `around` and `mark` use `return` to leave";
const IN_GROUP: &str = "directly in `describe` and `context` there can only be `it`, `let`, \
                        `before`, `after`, `around`, `describe`, `context`, `include`, \
                        `it_behaves_like`, `should` and calls of macros";
const IN_SETUP: &str = "directly in `test_setup` there can only be `timeout`, `before_worker`, \
                        `before`, `after`, `around` and `include`";
const TIMEOUT: &str = "`timeout` is a number of seconds more than zero, written right here";
const DEBUGGER: &str = "`debugger` is a separate command without arguments and a block";
const DECLARED_IN_STOP: &str =
    "nothing can be declared here: the program is stopped, write it in the file";
/// The name from `rescue e : NotFound`.
const RAISES: &str = "a command with `# => raises`";
const RESCUED: &str = "`rescue`";

/// Parses a file. If the text has no errors but parsing does, returns only the first one.
pub fn parse(source: &str) -> Result<Body, Vec<Error>> {
    parse_at(source, 0)
}

/// The same for a file that starts at `base`: all places are counted from there.
pub fn parse_at(source: &str, base: usize) -> Result<Body, Vec<Error>> {
    let macros = macro_names(source);
    let mut part = Part::new(source, base);
    if !macros.is_empty() {
        part.macros = Macros::Any(&macros);
    }
    let read = part.read().map_err(|broken| broken.errors)?;
    let trees = [read.tree];
    check_together(&trees)?;
    let [tree] = trees;
    Ok(tree.body)
}

/// The tree of one of the project files. When all are parsed, `check_together` checks them.
#[derive(Clone)]
pub struct Tree {
    /// The start of the file among the others.
    pub start: usize,
    pub body: Body,
    /// Variables visible after the last line, together with those known in advance.
    pub locals: Vec<String>,
    /// Where declarations with `internal` before them start, in the order of the file.
    pub internals: Vec<usize>,
    /// Reads of closed variables and `assert(...)` calls for which the file itself has no function
    /// or method.
    gone_reads: Vec<GoneRead>,
}

/// Why the text was not parsed.
#[derive(Debug)]
pub struct Broken {
    pub errors: Vec<Error>,
    /// The text ended too early: with more text it can become correct.
    pub unfinished: bool,
}

/// Parses one project file that starts at `base`.
pub fn parse_one(source: &str, base: usize) -> Result<Tree, Vec<Error>> {
    parse_part(source, base, &[]).map_err(|broken| broken.errors)
}

/// Parses a part of a program that is entered in parts. `locals` are variables from past parts.
pub fn parse_part(source: &str, base: usize, locals: &[String]) -> Result<Tree, Broken> {
    let mut part = Part::new(source, base);
    part.locals = locals;
    part.read().map(|read| read.tree)
}

/// The names of the macros declared in this text, wherever they are.
pub fn macro_names(source: &str) -> HashSet<String> {
    if !source.contains("macro") {
        return HashSet::new();
    }
    let tokens = without_comments(&lex_as(source, 0, false).tokens);
    let pairs = tokens.windows(2).filter_map(|pair| match &pair[1].kind {
        TokenKind::Name(name) if pair[0].kind == TokenKind::Keyword(Keyword::Macro) => {
            Some(name.clone())
        }
        _ => None,
    });
    pairs.collect()
}

/// Whether the text can have `use` with a module.
pub fn has_use(source: &str) -> bool {
    source
        .lines()
        .any(|line| line.trim_start().starts_with("use "))
}

/// Reads a text when it is not known yet which macros it sees, `macros` are the names of all of
/// them. A word of tests that some package has made a macro can still be the word here: it is more
/// likely a macro if `is_used`.
pub fn read_unsure<'a>(
    macros: &HashSet<String>,
    is_used: bool,
    part: impl Fn() -> Part<'a>,
) -> Result<Read, Broken> {
    let read = |names: &HashSet<String>| {
        let part = part();
        let macros = if macros.is_empty() {
            Macros::None
        } else {
            Macros::Any(names)
        };
        Part { macros, ..part }.read()
    };
    let is_word = |name: &&String| WORDS_FOR_MACROS.contains(&name.as_str());
    if !macros.iter().any(|name| is_word(&name)) {
        return read(macros);
    }
    let others: HashSet<String> = macros
        .iter()
        .filter(|name| !is_word(name))
        .cloned()
        .collect();
    let (first, second) = if is_used {
        (macros, &others)
    } else {
        (&others, macros)
    };
    read(first).or_else(|broken| {
        read(second).map_err(|other| if other.unfinished { other } else { broken })
    })
}

/// A text to parse and what is known about it.
pub struct Part<'a> {
    pub source: &'a str,
    /// Where the text starts among the others.
    pub base: usize,
    /// Variables that already exist.
    pub locals: &'a [String],
    pub macros: Macros<'a>,
    /// Whether the text came from macros: it can have names that a program cannot.
    pub is_expanded: bool,
    /// Whether it is an example from a comment. The tree is then one test without a name.
    pub is_example: bool,
    /// Set for code typed while the program is stopped at a `debugger`: what is around it.
    pub stop: Option<&'a Stop>,
    /// The names that macros wrote in the text.
    pub origins: Option<Origins>,
    /// Where the file itself starts: its `use` is there.
    pub file: usize,
    /// The spin of the file.
    pub spin: Option<usize>,
}

/// What was read from a text.
pub struct Read {
    pub tree: Tree,
    /// In the order of the text. If there are any, the tree is not whole.
    pub calls: Vec<MacroCall>,
    /// Names from `quote` that mean something else at their places, and their full names.
    pub full: Vec<(Span, String)>,
}

impl<'a> Part<'a> {
    pub fn new(source: &'a str, base: usize) -> Self {
        Self {
            source,
            base,
            locals: &[],
            macros: Macros::None,
            is_expanded: false,
            is_example: false,
            stop: None,
            origins: None,
            file: base,
            spin: None,
        }
    }

    pub fn read(self) -> Result<Read, Broken> {
        read_part(self)
    }
}

fn read_part(part: Part) -> Result<Read, Broken> {
    let Part {
        source,
        base,
        locals,
        macros,
        is_expanded,
        is_example,
        stop,
        origins,
        file,
        spin,
    } = part;
    let lexed = lex_as(source, base, is_expanded);
    if !lexed.errors.is_empty() {
        return Err(Broken {
            errors: lexed.errors,
            unfinished: lexed.unfinished,
        });
    }
    let mut state = macros::State::default();
    state.known = macros;
    let tokens = macros::fold(without_comments(&lexed.tokens), &mut state.holes);
    if let Some(origins) = &origins {
        state.made = meaning::made(&tokens, origins);
    }
    state.origins = origins;
    state.file = file;
    state.spin = spin;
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
        can_stub: false,
        stubs: Vec::new(),
        on_class: false,
        in_actor: false,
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
        contract: None,
        lambda_raises: true,
        lets: Vec::new(),
        tests: HashSet::new(),
        decorators: Vec::new(),
        internals: Vec::new(),
        top: 1,
        in_stop: false,
        in_patch: false,
        macros: state,
    };
    if let Some(stop) = stop {
        parser.stopped_at(stop);
    }
    let program = if is_example {
        parser.example(is_expanded)
    } else {
        parser.program()
    };
    let tree = program.and_then(|tree| {
        parser.no_lost_holes()?;
        Ok(tree)
    });
    match tree {
        Ok(tree) => Ok(Read {
            tree,
            calls: std::mem::take(&mut parser.macros.calls),
            full: std::mem::take(&mut parser.macros.full),
        }),
        Err(error) => Err(Broken {
            // An error at the very end of the code means that something else was expected next.
            unfinished: parser.ran_out.get() || error.span.start == base + source.len(),
            errors: vec![*parser.with_holes(error)],
        }),
    }
}

/// Checks reads of closed variables and `assert(...)`: such a name can be a function or a method
/// from any file. At most one error from each file.
pub fn check_together(trees: &[Tree]) -> Result<(), Vec<Error>> {
    check_from(trees, 0)
}

/// The same when the last tree was added to trees that are already checked.
pub fn check_last(trees: &[Tree]) -> Result<(), Vec<Error>> {
    check_from(trees, trees.len() - 1)
}

/// `first` is the number of the first tree that is not checked yet.
pub fn check_from(trees: &[Tree], first: usize) -> Result<(), Vec<Error>> {
    if trees[first..].iter().all(|tree| tree.gone_reads.is_empty()) {
        return Ok(());
    }
    let functions = functions_by_name(trees);
    let classes = classes_by_name(trees);
    let mut errors = Vec::new();
    for (file, tree) in trees.iter().enumerate().skip(first) {
        let is_known = |read: &&GoneRead| {
            let mut found = functions.get(&*read.name).into_iter().flatten();
            // The parser has already checked module functions from its own file. A second part of a
            // module in the same file is an error, the translation to IR will report it.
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

/// Seconds in `timeout`.
fn seconds(value: &Expr) -> Parsed<f64> {
    let seconds = match value.kind {
        ExprKind::Int(number) => number as f64,
        ExprKind::Float(number) => number,
        _ => 0.0,
    };
    if seconds > 0.0 {
        Ok(seconds)
    } else {
        fail(value.span, TIMEOUT)
    }
}

/// `[:db, :slow]`
fn tags(value: &Expr) -> Parsed<Vec<String>> {
    let items = match &value.kind {
        ExprKind::Array(items) => items.iter().map(|item| match &item.kind {
            ExprKind::Symbol(tag) => Some(tag.clone()),
            _ => None,
        }),
        _ => {
            return fail(
                value.span,
                "`tags:` is an array of symbols: `tags: [:db, :slow]`",
            );
        }
    };
    let tags: Option<Vec<String>> = items.collect();
    tags.map_or_else(
        || {
            fail(
                value.span,
                "`tags:` is an array of symbols: `tags: [:db, :slow]`",
            )
        },
        Ok,
    )
}

/// Words of tests that the file declares itself.
fn own_words(tokens: &[Token]) -> Vec<&'static str> {
    let mut own = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        if token.kind != TokenKind::Keyword(Keyword::Def) {
            continue;
        }
        // After `def self.` the name is two tokens further.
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
    /// The start of the file among the others. Only `text` takes text by place.
    base: usize,
    tokens: Vec<Token>,
    pos: usize,
    /// Where the code that we are reading now ends: the end of the file or of `#{}`.
    end: usize,
    /// The parse error is that the text ended, although its place is earlier.
    ran_out: Cell<bool>,
    /// Variables and parameters visible at this place.
    locals: Vec<String>,
    /// Variables from closed bodies and what that body was: "`if`" or "the block".
    gone: Vec<(String, &'static str)>,
    /// Where such a name was read outside. An error if it is not a function from the file.
    /// `assert(...)` is here too.
    gone_reads: Vec<GoneRead>,
    in_def: bool,
    /// Whether `stub` is allowed here.
    can_stub: bool,
    /// Of the test or the hook we are reading.
    stubs: Vec<StubTypes>,
    /// Inside `def self.`: there is no object there.
    on_class: bool,
    /// Directly in an actor, not in a class inside it.
    in_actor: bool,
    /// Names of the modules around, from outer to inner.
    modules: Vec<String>,
    /// Directly in a module. A class inside a module has `class_fields` instead.
    in_module: bool,
    /// The depth of what is written directly in a file, a module or a class.
    level: usize,
    /// Present inside a class: names of all its fields, also those below.
    class_fields: Option<Vec<String>>,
    /// The last name in the parent path of the class that we are reading now.
    parent: Option<String>,
    /// Loops, blocks and lambdas around, the last one is the closest.
    around: Vec<Around>,
    /// The word `do` here is not ours: a call without parentheses waits for it, or this is a loop
    /// header.
    no_do: bool,
    depth: usize,
    /// The number of the token that can start a call without parentheses.
    command_at: Option<usize>,
    /// The number of the token that starts a part of `?:`, if we are inside it.
    part_at: Option<usize>,
    /// The depth of statements directly in the body of a `case` branch, if we are in it.
    case_body: Option<usize>,
    /// The contract we are reading.
    contract: Option<contracts::Place>,
    /// Whether `raises` belongs to the lambda type. In a `def` result without parentheses these are
    /// the errors of the `def`.
    lambda_raises: bool,
    /// Which words from `TEST_WORDS` are declared in the file with `def`.
    own_words: Vec<&'static str>,
    /// Names of `let` from the groups around, also those below.
    lets: Vec<String>,
    /// Test names already seen in this group or directly in the file.
    tests: HashSet<String>,
    /// `@name` above the `def` that comes next.
    internals: Vec<usize>,
    decorators: Vec<Decorated>,
    /// The depth of what can be a test. Any code in a macro can.
    top: usize,
    /// Whether the code was typed at a `debugger`.
    in_stop: bool,
    /// In a method of a `patch`: `original` is there.
    in_patch: bool,
    macros: macros::State<'a>,
}

/// A read of a variable that is no longer here, or `assert(...)`.
#[derive(Clone)]
struct GoneRead {
    name: String,
    /// Modules around, from outer to inner.
    modules: Vec<String>,
    /// The parent and the mixins of the class whose text contains it: the name can come from there
    /// too.
    ancestors: Vec<String>,
    /// Whether it is in a class that is not read to the end yet. A nested class does not have the
    /// methods of the outer one.
    in_class: bool,
    error: Error,
}

/// What `break` and `next` belong to.
#[derive(Clone, Copy, PartialEq)]
enum Around {
    Loop,
    Block,
    /// Directly in a lambda they do not work.
    Lambda,
    /// Neither do they in `around` of a decorator.
    Decorator,
}

/// Whose slots we are reading: this decides which names can be taken.
#[derive(Clone, Copy, PartialEq)]
enum Owner {
    /// A name visible around cannot be taken.
    Block,
    /// A name from outside can be taken, inside the loop it is another variable.
    For,
    /// A variable that already exists gets a new value.
    Assign,
}

/// The arguments of a call.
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
            internals: std::mem::take(&mut self.internals),
            gone_reads: std::mem::take(&mut self.gone_reads),
        })
    }

    /// Statements up to the word that closes the body, or to the end of the file.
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

    /// The body of a construct. Variables created inside are not visible outside.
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

    /// Reads a part of the code where `do` can or cannot be given to a call.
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

    /// `end` for the construct that started with the word `word`.
    fn close(&mut self, word: Span) -> Parsed<()> {
        if self.eat_keyword(Keyword::End) {
            return Ok(());
        }
        if self.peek().is_none() {
            self.note_end();
            let name = self.text(word);
            return fail(word, format!("missing `end` for `{name}`"));
        }
        if self.at_handler() {
            return self.lost_handler();
        }
        if self.at_keyword(Keyword::In) {
            return self.lost_branch();
        }
        self.unexpected()
    }

    // Statements

    fn statement(&mut self) -> Parsed<Expr> {
        self.enter()?;
        let start = self.start();
        let visible = self.locals.len();
        self.macros.statement_at = Some(self.pos);
        self.no_dots_first()?;
        self.no_when()?;
        if self.at_op(Op::At) && !self.in_def && self.depth <= self.level {
            self.decorated()?;
        }
        if !self.in_def {
            self.internal(false)?;
        }
        let mut statement = match self.peek() {
            Some(TokenKind::Keyword(Keyword::Def)) => {
                let (def, span) = self.def()?;
                let kind = ExprKind::Def(Box::new(def));
                Expr { kind, span }
            }
            Some(TokenKind::Name(_)) if self.at_rust(self.pos) => self.rust_def()?,
            Some(TokenKind::Keyword(Keyword::While)) => self.while_loop()?,
            Some(TokenKind::Keyword(Keyword::For)) => self.for_loop()?,
            Some(TokenKind::Keyword(
                Keyword::Return | Keyword::Break | Keyword::Next | Keyword::Raise,
            )) => self.exit()?,
            Some(TokenKind::Name(word)) if is_debugger(word) => self.debugger()?,
            Some(TokenKind::Name(word)) if self.at_test_word(word) => self.test_word()?,
            _ if self.at_type_declaration() => self.type_declaration()?,
            _ if self.at_config() => self.config()?,
            _ if self.at_shared() => self.shared_table()?,
            _ if self.at_supervisor() => self.supervisor()?,
            _ if self.at_on_error() => self.on_error()?,
            Some(TokenKind::Name(word)) if self.at_extension(word) => self.extension()?,
            Some(TokenKind::Name(word)) if self.at_patch(word) => self.patch()?,
            Some(TokenKind::Keyword(Keyword::Macro)) if self.is_macro_place() => {
                self.macro_line()?
            }
            _ => self.assignment()?,
        };
        let declaration = matches!(
            statement.kind,
            ExprKind::Def(_)
                | ExprKind::Class(_)
                | ExprKind::Enum(_)
                | ExprKind::Module(_)
                | ExprKind::Extend(_)
                | ExprKind::Patch(_)
                | ExprKind::Use(_)
                | ExprKind::Decorator(_)
                | ExprKind::Macro(_)
                | ExprKind::Test(_)
                | ExprKind::TestSetup(_)
                | ExprKind::Group(_)
                | ExprKind::Shared(_)
                | ExprKind::Matcher(_)
                | ExprKind::Factory(_)
                | ExprKind::Config(_)
                | ExprKind::Table(_)
                | ExprKind::TypeName(_)
                | ExprKind::Supervisor(_)
                | ExprKind::OnError(_)
        );
        if self.in_stop {
            self.no_declaration(&statement, declaration)?;
        }
        if !declaration && let Some(word) = self.condition_word() {
            self.pos += 1;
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
                        "`{name}` is not visible anywhere else, write `{name} = {} ... then ... \
                         end`",
                        word.text()
                    ),
                );
            }
            if let ExprKind::Unpack { slots, .. } = &statement.kind {
                let created = &self.locals[visible..];
                let mut names = slots.iter().flat_map(Slot::names);
                if let Some((name, span)) = names.find(|(n, _)| created.iter().any(|c| c == n)) {
                    let message = format!("`{name}` is not visible anywhere else, create it above");
                    return fail(span, message);
                }
            }
            let condition = self.condition_after(word)?;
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

    /// Continues as if the code stood at this `debugger`.
    fn stopped_at(&mut self, stop: &Stop) {
        self.in_stop = true;
        self.class_fields.clone_from(&stop.fields);
        self.parent.clone_from(&stop.parent);
        self.modules.clone_from(&stop.modules);
        self.macros.types.clone_from(&stop.types);
        self.macros.file = stop.file;
        self.macros.spin = stop.spin;
        self.on_class = stop.on_class;
        self.own_words.extend(&stop.own_words);
    }

    fn debugger(&mut self) -> Parsed<Expr> {
        let word = self.span();
        if self.text(word).ends_with('!') {
            return fail(word, "write `debugger` without `!`");
        }
        self.pos += 1;
        match self.peek() {
            Some(TokenKind::Op(op)) if is_assign(*op) || matches!(op, Op::Colon | Op::Comma) => {
                return fail(word, taken("the variable"));
            }
            None | Some(TokenKind::Newline | TokenKind::Keyword(Keyword::If | Keyword::Unless)) => {
            }
            _ if self.at_body_end() => {}
            _ => return fail(word, DEBUGGER),
        }
        if self.in_stop {
            return fail(word, "the program is already stopped, `continue` goes on");
        }
        let stop = Stop {
            fields: self.class_fields.clone(),
            parent: self.parent.clone(),
            modules: self.modules.clone(),
            types: self.macros.types.clone(),
            file: self.macros.file,
            spin: self.macros.spin,
            on_class: self.on_class,
            own_words: self.own_words.clone(),
        };
        Ok(self.expr(word.start, ExprKind::Debugger(Arc::new(stop))))
    }

    /// A variable with this name could not be told from the command.
    fn not_debugger(&self, name: &str, span: Span, what: &str) -> Parsed<()> {
        if name != "debugger" {
            return Ok(());
        }
        fail(span, taken(what))
    }

    fn no_declaration(&self, statement: &Expr, is_declaration: bool) -> Parsed<()> {
        let is_constant = matches!(&statement.kind, ExprKind::Assign { target, .. }
            if matches!(target.kind, ExprKind::Const(_)));
        if is_declaration || is_constant {
            return fail(statement.span, DECLARED_IN_STOP);
        }
        Ok(())
    }

    // Separate from `statement`, so that nested statements take less stack.
    /// `return`, `break`, `next` or `raise`.
    /// An error if a line starts with `..`: that is how people continue the previous line.
    fn no_dots_first(&self) -> Parsed<()> {
        let first = self.pos == 0 || self.tokens[self.pos - 1].kind == TokenKind::Newline;
        if !(first && self.at_range()) {
            return Ok(());
        }
        let message = "a line cannot start with `..`: put the range in parentheses, `(..5)`, \
                       or move `..` to the previous line";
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
                Keyword::Class | Keyword::Struct | Keyword::Enum | Keyword::Module | Keyword::Mixin
            ))
        ) || self.is_error(self.pos)
            || self.is_actor(self.pos)
            || self.single(self.pos).is_some()
            || self.is_type_name(self.pos)
    }

    /// `class`, `struct`, `enum`, `module`, `mixin`, `actor` or `error`.
    fn type_declaration(&mut self) -> Parsed<Expr> {
        if let Some(single) = self.single(self.pos) {
            return self.single_actor(single);
        }
        if self.is_type_name(self.pos) {
            return self.type_name();
        }
        match self.peek() {
            Some(TokenKind::Keyword(Keyword::Class)) => self.class(ClassKind::Class),
            Some(TokenKind::Keyword(Keyword::Struct)) => self.class(ClassKind::Struct),
            Some(TokenKind::Keyword(Keyword::Enum)) => self.enumeration(),
            Some(TokenKind::Keyword(Keyword::Module)) => self.module(),
            Some(TokenKind::Keyword(Keyword::Mixin)) => self.class(ClassKind::Mixin),
            _ if self.is_actor(self.pos) => self.class(ClassKind::Actor),
            _ => self.class(ClassKind::Error),
        }
    }

    /// Whether `actor Account` starts at this token. In other places `actor` is an ordinary name.
    fn is_actor(&self, at: usize) -> bool {
        self.declares(at, "actor")
    }

    /// Whether `error NotFound` starts at this token. In other places `error` is an ordinary
    /// name, also in `error NotFound.new` and `error LIMIT, 5`.
    fn is_error(&self, at: usize) -> bool {
        self.declares(at, "error")
    }

    /// Whether this is `word`, and then the name of a type that is being declared.
    fn declares(&self, at: usize, word: &str) -> bool {
        let kind = |at: usize| self.tokens.get(at).map(|t| &t.kind);
        matches!(kind(at), Some(TokenKind::Name(name)) if name == word)
            && matches!(kind(at + 1), Some(TokenKind::Const(_)))
            && self.tokens[at + 1].space_before
            && !matches!(
                kind(at + 2),
                Some(TokenKind::Op(
                    Op::Dot | Op::SafeDot | Op::Comma | Op::LBracket
                ))
            )
    }

    /// `error timeout`, and then only fields and `end`: that is a declaration, not a call.
    fn is_error_in_lowercase(&self) -> bool {
        let kind = |at: usize| self.tokens.get(at).map(|t| &t.kind);
        let newline = Some(&TokenKind::Newline);
        if self.in_def
            || self.depth > self.level
            || !matches!(kind(self.pos), Some(TokenKind::Name(word)) if word == "error")
            || !matches!(kind(self.pos + 1), Some(TokenKind::Name(_)))
        {
            return false;
        }
        let mut at = self.pos + 2;
        if kind(at) == Some(&TokenKind::Op(Op::Less)) {
            at += 1;
            while matches!(
                kind(at),
                Some(TokenKind::Const(_) | TokenKind::Op(Op::ColonColon))
            ) {
                at += 1;
            }
        }
        if kind(at) != newline {
            return false;
        }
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

    // Errors

    fn raise(&mut self) -> Parsed<Expr> {
        let start = self.start();
        let value = self.raised(true)?;
        if self.at_op(Op::Comma) {
            let name = match value.kind {
                ExprKind::Const(_) | ExprKind::Path { .. } => self.text(value.span),
                _ => "NotFound",
            };
            let message = format!("the text is passed to `new`: `raise {name}.new(message: ...)`");
            return fail(self.span(), message);
        }
        Ok(self.expr(start, ExprKind::Raise(value)))
    }

    /// `raise` and the error after it. `command` says if a call without parentheses is allowed
    /// there.
    fn raised(&mut self, command: bool) -> Parsed<Box<Expr>> {
        let word = self.bump_span();
        if !self.starts_operand() {
            let message = "an error is needed after `raise`: `raise NotFound.new(...)`. To pass \
                           on one caught in `rescue e : Error`, write `raise e`";
            return fail(word, message);
        }
        let inside = command.then_some(self.pos);
        let outer = std::mem::replace(&mut self.command_at, inside);
        let value = Box::new(self.open_range()?);
        self.command_at = outer;
        if let ExprKind::Str(_) = value.kind {
            let message = "only an error can be raised, not a string. For a bug in the code there \
                           is `panic \"...\"`, for an expected failure declare your own `error`";
            return fail(value.span, message);
        }
        if self.at_keyword(Keyword::Rescue) {
            let message = "what is raised in a line cannot be caught in the same line";
            return fail(self.span(), message);
        }
        Ok(value)
    }

    // These functions are separate from `binary`, so that nested expressions take less stack.
    fn join(&self, op: Op, left: Expr, right: Box<Expr>) -> Expr {
        let start = left.span.start;
        let left = Box::new(left);
        self.expr(start, ExprKind::Binary { op, left, right })
    }

    fn two_comparisons(&self) -> Parsed<Expr> {
        let message = "two comparisons in a row are not allowed, join them with `&&`";
        fail(self.span(), message)
    }

    /// `left ?? raise e`, `left || raise e` or `left && raise e`, we are at `raise`. It gets
    /// everything up to the end of the expression.
    fn or_raise(&mut self, op: Op, left: Expr) -> Parsed<Expr> {
        self.enter()?;
        let raise = self.start();
        // In an argument a call without parentheses is not allowed here either.
        let first = self.pos + 1;
        let value = self.raised(self.command_at.is_some())?;
        if op != Op::Coalesce {
            self.no_logic_after_raise(first)?;
        }
        let right = Box::new(self.expr(raise, ExprKind::Raise(value)));
        self.depth -= 1;
        Ok(self.join(op, left, right))
    }

    /// `raise e` in one of the parts of `?:`.
    fn raise_in_part(&mut self) -> Parsed<Box<Expr>> {
        let start = self.start();
        let first = self.pos + 1;
        let outer = self.part_at.replace(first);
        let value = self.raised(false)?;
        self.part_at = outer;
        self.no_logic_after_raise(first)?;
        Ok(Box::new(self.expr(start, ExprKind::Raise(value))))
    }

    /// An error if what `raise` got has `&&`, `||` or `?:` outside parentheses: in Ruby
    /// `a && raise(e) || b` reads differently. `first` is the number of the token after `raise`.
    fn no_logic_after_raise(&self, first: usize) -> Parsed<()> {
        // How many brackets and bodies with `end` are open.
        let mut open = 0_usize;
        for at in first..self.pos {
            let before = &self.tokens[at - 1].kind;
            let label = self.tokens.get(at + 1);
            let label =
                label.is_some_and(|t| t.kind == TokenKind::Op(Op::Colon) && !t.space_before);
            // `x.end` and `if: 1` are names.
            if label || matches!(before, TokenKind::Op(Op::Dot | Op::SafeDot)) {
                continue;
            }
            match self.tokens[at].kind {
                TokenKind::Op(Op::LParen | Op::LBracket | Op::LBrace) => open += 1,
                TokenKind::Op(Op::RParen | Op::RBracket | Op::RBrace)
                | TokenKind::Keyword(Keyword::End) => open = open.saturating_sub(1),
                TokenKind::Keyword(word) if self.opens_body(at, word) => open += 1,
                TokenKind::Op(Op::AndAnd | Op::OrOr | Op::Question) if open == 0 => {
                    let message = "`raise` takes everything up to the end of the expression, so \
                                   put the part with it in parentheses: `(a && raise e) || b`";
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

    /// `rescue` or `finally` where they are not allowed.
    fn lost_handler<T>(&self) -> Parsed<T> {
        let word = self.text(self.span());
        let message = format!(
            "`{word}` is only allowed in `begin` and at the end of the body of `def` and `do ... \
             end`, write `begin` here"
        );
        fail(self.span(), message)
    }

    // Separate from `primary`, so that nested parentheses take less stack.
    fn begin(&mut self) -> Parsed<Expr> {
        let word = self.bump_span();
        let visible = self.locals.len();
        let body = self.statements()?;
        let begin = self.handlers(body, visible, "`begin`")?;
        self.close(word)?;
        Ok(self.expr(word.start, ExprKind::Begin(begin)))
    }

    /// The body of a `def`, block or lambda together with `rescue` and `finally` after it, if any.
    /// `visible` is how many variables there were before the body, `word` is what it will be called
    /// for the code outside.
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
        let end = last
            .expect("`rescue` or `finally` is already read")
            .span
            .end;
        let kind = ExprKind::Begin(begin);
        let span = Span { start, end };
        Ok(vec![Expr { kind, span }])
    }

    /// `rescue` and `finally` after a body. Variables from one part are not visible in the others.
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
                return fail(self.span(), format!("write `{name}` on a new line"));
            }
            if begin.finally.is_some() {
                let message = if name == "finally" {
                    "`finally` already exists here"
                } else {
                    "`finally` comes last, write `rescue` before it"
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
            let message =
                "there is no `else` here, add these lines to the end of the body, before `rescue`";
            return fail(self.span(), message);
        }
        Ok(begin)
    }

    /// `rescue e : NotFound, Timeout` and the statements after it.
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
                let message = format!("write the name before the type: `rescue {name} : {types}`");
                return fail(self.span(), message);
            }
            _ => return self.expected("new line"),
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

    /// Types separated by commas. `name` is the name before the first one, if any.
    fn rescue_types(&mut self, name: Option<&str>) -> Parsed<Vec<TypePath>> {
        let mut types = vec![self.type_path("error name")?];
        while self.eat_op(Op::Comma) {
            self.skip_newlines();
            if !(matches!(self.peek(), Some(TokenKind::Name(_))) && self.next_is(Op::Colon)) {
                types.push(self.type_path("error name")?);
                continue;
            }
            let span = self.bump_span();
            self.pos += 1;
            if let Some(TokenKind::Const(_) | TokenKind::Op(Op::ColonColon)) = self.peek() {
                types.push(self.type_path("error name")?);
            }
            let name = name.unwrap_or(self.text(span));
            let types = self.type_texts(&types);
            let message = format!(
                "`rescue` has one name, write it before the first type: `rescue {name} : {types}`"
            );
            return fail(span, message);
        }
        Ok(types)
    }

    fn type_texts(&self, types: &[TypePath]) -> String {
        let types: Vec<&str> = types.iter().map(|ty| self.text(ty.span)).collect();
        types.join(", ")
    }

    /// The name and `:` after `rescue`, if any.
    fn rescue_name(&mut self, rescue: Span) -> Parsed<Option<(String, Span)>> {
        let span = self.span();
        let name = match self.peek() {
            None | Some(TokenKind::Newline | TokenKind::Op(Op::FatArrow)) => {
                let message = "a type is needed after `rescue`: `rescue Error` catches any error, \
                               `rescue e : Error` also gives it a name";
                return fail(rescue, message);
            }
            Some(TokenKind::Name(name)) => name.clone(),
            _ => return Ok(None),
        };
        self.pos += 1;
        if !self.at_op(Op::Colon) {
            let message = format!("a type is needed after the name: `rescue {name} : Error`");
            return fail(span, message);
        }
        if !self.space_before() {
            let message = format!("a space is needed before the type: `rescue {name} : Error`");
            return fail(self.span(), message);
        }
        self.pos += 1;
        if name == "_" {
            let types = self.rescue_types(None)?;
            let types = self.type_texts(&types);
            return fail(
                span,
                format!("if the name is not needed, write `rescue {types}`"),
            );
        }
        if name.ends_with(['?', '!']) {
            return fail(span, "a variable name cannot have `?` or `!`");
        }
        self.not_a_field(&name, span, "the variable")?;
        self.bind(&name, span)?;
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
                let message = "`for` has at most two names, a tuple is unpacked in parentheses: \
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
        self.expected("new line")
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
        if self.in_stop && !self.around.contains(&Around::Lambda) {
            let message = "`return` does not work here: write `continue` to go on with the program";
            return fail(self.span_from(start), message);
        }
        Ok(self.expr(start, ExprKind::Return(value)))
    }

    /// The value after `return`, `break` or `next`, if any.
    fn optional_value(&mut self) -> Parsed<Option<Box<Expr>>> {
        if !self.starts_operand() && !self.at_range() {
            return Ok(None);
        }
        Ok(Some(Box::new(self.value()?)))
    }

    /// `break` or `next`.
    fn leave(&mut self, kind: fn(Option<Box<Expr>>) -> ExprKind) -> Parsed<Expr> {
        let word = self.bump_span();
        let Some(around) = self.around.last().copied() else {
            return fail(
                word,
                format!("`{}` outside a loop or a block", self.text(word)),
            );
        };
        if around == Around::Decorator {
            return fail(word, NO_LEAVING);
        }
        if around == Around::Lambda {
            let word_text = self.text(word);
            let message =
                format!("there is no `{word_text}` in a lambda, use `return` to leave it");
            return fail(word, message);
        }
        let value = self.optional_value()?;
        if value.is_some() && around == Around::Loop {
            let message = format!("`{}` can only have a value in a block", self.text(word));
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
                if self.is_question_name(self.pos) && self.is_tight_value(self.pos + 1) {
                    return self.name_with_question(self.pos);
                }
                let name = self.text(self.span());
                return fail(
                    colon.span,
                    format!("a space is needed before the type: `{name} : Int`"),
                );
            }
            let colon_span = colon.span;
            let target = self.primary()?;
            self.pos += 1;
            let ty = self.ty()?;
            if self.at_op(Op::Comma) && self.assigns_after_comma() {
                return fail(
                    colon_span,
                    "when there are several variables, their type is not written",
                );
            }
            if !self.at_op(Op::Assign) {
                return self.expected("`=` and variable value");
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

    /// The tokens of the statement from here to its end, without what is inside brackets.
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
                // After a comma the statement goes on on a new line.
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
                    | Keyword::Unless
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

    /// Whether this statement has a comma and after it `=`, `+=` or another assignment.
    fn assigns_after_comma(&self) -> bool {
        let rest = self.rest_of_command();
        let mut after = rest
            .iter()
            .skip_while(|t| t.kind != TokenKind::Op(Op::Comma));
        after.any(|t| matches!(t.kind, TokenKind::Op(op) if is_assign(op)))
    }

    /// Whether `a, b = t`, `(a, b), c = t` or `*a, b = t` starts here.
    fn at_unpack(&self) -> bool {
        match self.peek() {
            Some(TokenKind::Name(_)) => self.next_is(Op::Comma) && self.assigns_after_comma(),
            Some(TokenKind::Op(Op::LParen)) => {
                // The closing bracket comes right after: what is inside is skipped.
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
                return fail(
                    self.span(),
                    "there can only be one slot with `*` to the left of `=`",
                );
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
                    "`{}` works with one variable, for several there is only `=`",
                    op.text()
                );
                return fail(self.span(), message);
            }
            _ => return self.expected("`,` or `=`"),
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
        // As in `x = x`: the new variables do not exist on the right yet.
        names.retain(|name| !self.locals.contains(name));
        self.locals.extend(names);
        Ok(self.expr(start, ExprKind::Unpack { slots, value }))
    }

    /// `*rest` or `*_`, we are at `*`.
    fn rest_slot(&mut self, names: &mut Vec<String>) -> Parsed<Slot> {
        let start = self.bump_span().start;
        let span = self.span();
        match self.peek() {
            Some(TokenKind::Name(_)) => {}
            Some(TokenKind::Op(op)) if *op == Op::Comma || is_assign(*op) => {
                let message = "a name is needed after `*`, and `*_` skips what is not needed";
                return fail(self.span_from(start), message);
            }
            _ => {
                let message = "after `*` to the left of `=` there can only be a variable or `_`";
                return fail(Span { start, ..span }, message);
            }
        }
        let name = self.assigned_name().map_err(|mut error| {
            error.span.start = start;
            error
        })?;
        if names.contains(&name) {
            return fail(span, format!("`{name}` already exists here"));
        }
        let name = (name != "_").then_some(name);
        if let Some(name) = &name {
            self.bind(name, span)?;
        }
        names.extend(name.clone());
        Ok(Slot {
            kind: SlotKind::Rest(name),
            span: self.span_from(start),
        })
    }

    /// `*a = items`: there is nothing to unpack.
    fn only_rest(&self, slot: &Slot, value: Span) -> Parsed<Expr> {
        let mut message =
            "one more slot is needed to the left of `=` together with `*`".to_string();
        if let Some((name, _)) = slot.names().first() {
            let value = self.text(value);
            let value = if value.contains('\n') { "items" } else { value };
            message += &format!(", and `{name} = [*{value}]` makes a copy of a collection");
        }
        fail(slot.span, message)
    }

    /// `x = *items`: in Ruby this is an array.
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
        let message = format!("write a new array in brackets: `[{items}]`");
        fail(self.span(), message)
    }

    /// A name, `_` or a group in parentheses. `names` are the names already taken nearby.
    fn slot(&mut self, owner: Owner, names: &mut Vec<String>) -> Parsed<Slot> {
        let span = self.span();
        if self.at_op(Op::LParen) {
            return self.slot_group(owner, names);
        }
        let name = match owner {
            Owner::Block => self.new_param("block")?,
            Owner::For => {
                let name = self.name("a variable name is needed after `for`")?;
                no_bang(&name, span, "a variable")?;
                self.not_a_field(&name, span, "the variable")?;
                name
            }
            Owner::Assign => self.assigned_name()?,
        };
        if name == "_" {
            let kind = SlotKind::Skip;
            return Ok(Slot { kind, span });
        }
        // `new_param` has already found a repeat in a block.
        if owner != Owner::Block {
            if names.contains(&name) {
                return fail(span, format!("`{name}` already exists here"));
            }
            names.push(name.clone());
            self.bind(&name, span)?;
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
                let message = "`*` is not allowed in parentheses: they unpack a tuple, and it has \
                               as many parts as there are names";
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
            let message = "at least two names are needed in parentheses: they unpack a tuple";
            return fail(self.span_from(start), message);
        }
        self.depth -= 1;
        Ok(Slot {
            kind: SlotKind::Group(slots),
            span: self.span_from(start),
        })
    }

    /// A variable to the left of `=` when there are several of them.
    fn assigned_name(&mut self) -> Parsed<String> {
        let span = self.span();
        let name = self.name(ONLY_LOCALS)?;
        if name.ends_with(['?', '!']) {
            return fail(span, "a value cannot be assigned here");
        }
        if self.at_op(Op::Colon) {
            let message = "when there are several variables, their type is not written";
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
        self.not_a_field(&name, span, "the variable")?;
        Ok(name)
    }

    /// `1, 2` where one value is needed. `start` is the start of the first, we are after it.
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
            format!("put several values in parentheses: `{example}`"),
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
            let message = format!(
                "parentheses around all names to the left of `=` are not needed: `{names} = ...`"
            );
            return fail(target.span, message);
        }
        // `(x) = 1` and `user.name() = 1`. A parenthesis at the end of a type is fine.
        if ty.is_none() && self.tokens[self.pos - 1].kind == TokenKind::Op(Op::RParen) {
            return fail(target.span, "a value cannot be assigned here");
        }
        let mut new_local = None;
        if let ExprKind::Local(name) | ExprKind::Name(name) = &target.kind {
            self.not_a_let_target(name, target.span)?;
            if ty.is_some() {
                self.not_a_field(name, target.span, "the variable")?;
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
                return fail(target.span, format!("constant `{name}` cannot be changed"));
            }
            ExprKind::Const(_) | ExprKind::Index { .. } => {}
            ExprKind::Path { .. } => {
                let path = self.text(target.span);
                let message =
                    format!("constant `{path}` cannot be created or changed from outside");
                return fail(target.span, message);
            }
            ExprKind::Call {
                receiver: Some(_),
                safe: false,
                name,
                args,
                block: None,
            } if args.is_empty() && !name.ends_with(['?', '!']) => {}
            _ => return fail(target.span, "a value cannot be assigned here"),
        }
        self.pos += 1;
        self.skip_newlines();
        if op == Op::Assign {
            self.no_star_value()?;
        }
        let value = Box::new(if op == Op::Assign && self.at_stub(self.pos) {
            self.stub()?
        } else {
            self.value()?
        });
        let lead = self.text(Span {
            start,
            end: value.span.start,
        });
        self.no_loose_tuple(lead, value.span.start)?;
        // The name is visible only after the assignment: in `x = x` the right side is not this
        // variable yet.
        if let Some(name) = new_local
            && !self.locals.contains(&name)
            && !self.is_field(&name)
        {
            if ty.is_some() {
                self.bind_typed(&name);
            }
            self.bind(&name, target.span)?;
            self.locals.push(name);
        }
        let target = Box::new(target);
        Ok(self.expr(
            start,
            ExprKind::Assign {
                target,
                ty: ty.map(Box::new),
                op,
                value,
            },
        ))
    }

    /// Reads `internal` before a declaration if it is there. `is_private`: there is a line with
    /// `private` above.
    fn internal(&mut self, is_private: bool) -> Parsed<()> {
        if !matches!(self.peek(), Some(TokenKind::Name(word)) if word == "internal") {
            return Ok(());
        }
        let next = self.tokens.get(self.pos + 1);
        if next.is_some_and(|next| next.kind == TokenKind::Op(Op::At)) {
            return fail(self.span(), INTERNAL);
        }
        let Some(next) = next.filter(|next| {
            let kind = &next.kind;
            next.space_before
                && (matches!(
                    kind,
                    TokenKind::Keyword(
                        Keyword::Def
                            | Keyword::Class
                            | Keyword::Struct
                            | Keyword::Enum
                            | Keyword::Module
                            | Keyword::Mixin
                    )
                ) || self.is_actor(self.pos + 1)
                    || self.is_type_name(self.pos + 1)
                    || self.at_rust(self.pos + 1)
                    || self.single(self.pos + 1).is_some()
                    || (*kind == TokenKind::Keyword(Keyword::Macro)
                        || self.declares_decorator(self.pos + 1))
                        && self.class_fields.is_none()
                        && !self.is_loose())
        }) else {
            // Another declaration is refused below, and everything else is an ordinary name.
            return Ok(());
        };
        if is_private {
            return fail(self.span(), INTERNAL);
        }
        self.internals.push(next.span.start);
        self.pos += 1;
        Ok(())
    }

    /// Without this `patch App` would be read as the call `patch(App)`.
    fn reject_declaration(&self) -> Parsed<()> {
        let Some(TokenKind::Name(word)) = self.peek() else {
            return Ok(());
        };
        let word = word.as_str();
        let next = self.tokens.get(self.pos + 1);
        if self.is_error_in_lowercase() {
            let span = next.map_or(self.span(), |t| t.span);
            return fail(
                span,
                "the name of an error starts with a capital letter: `error NotFound`",
            );
        }
        if self.at_shared() {
            return fail(self.span(), tables::ONLY_IN_FILE);
        }
        if self.at_supervisor() {
            return fail(self.span(), supervisors::ONLY_IN_FILE);
        }
        if self.at_on_error() {
            return fail(self.span(), on_error::ONLY_IN_FILE);
        }
        if word == "actor"
            && !self.locals.iter().any(|name| name == word)
            && let Some(next) = next.filter(|t| t.space_before)
            && matches!(next.kind, TokenKind::Name(_))
        {
            return fail(next.span, ACTOR_NAME);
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
        if declares && word == "patch" {
            return fail(self.span(), "`patch` is only allowed directly in a file");
        }
        let taken = word == "test"
            && !self.locals.iter().any(|name| name == word)
            && next.is_some_and(|t| t.space_before && starts_expression(&t.kind));
        if declares && word == "abstract" && self.at_abstract() {
            return fail(self.span(), ONLY_IN_MIXIN);
        }
        if declares && word == "internal" {
            return fail(self.span(), INTERNAL);
        }
        if declares && word == "lazy" {
            return fail(self.span(), "`lazy` is only allowed on a class field");
        }
        if taken {
            return fail(self.span(), "`test` is only allowed directly in a file");
        }
        if declares && matches!(word, "extend" | "use" | "decorator") {
            if word == "extend" && self.in_module && !self.in_def {
                return self.unsupported(&format!("`{word}` inside a module"));
            }
            let place = if word == "decorator" {
                " or a module"
            } else {
                ""
            };
            let message = format!("`{word}` is only allowed directly in a file{place}");
            return fail(self.span(), message);
        }
        if declares && word == "secret" {
            return fail(
                self.span(),
                "`secret` is only allowed on a field of `config` or of its mixin",
            );
        }
        if declares {
            return self.unsupported(&format!("`{word}`"));
        }
        Ok(())
    }

    // Tests

    /// Whether a test, a group or `assert` starts here. `word` is the name we are at.
    fn at_test_word(&self, word: &str) -> bool {
        let Some(next) = self.tokens.get(self.pos + 1).filter(|t| t.space_before) else {
            return false;
        };
        let titled = matches!(next.kind, TokenKind::Str { .. } | TokenKind::Const(_))
            || self.at_root(self.pos + 1);
        let opens = |kind: &TokenKind| {
            [TokenKind::Keyword(Keyword::Do), TokenKind::Op(Op::LBrace)].contains(kind)
        };
        let is_local = || self.locals.iter().any(|name| name == word);
        let is_free = || !is_local() && !self.own_words.contains(&word);
        if self.is_macro_word(word) {
            return false;
        }
        match word {
            "after" if self.sets_timers() => false,
            "test" => starts_expression(&next.kind) && !is_local(),
            "stub" => self.at_stub(self.pos),
            "assert" => {
                let guarded =
                    matches!(next.kind, TokenKind::Keyword(Keyword::If | Keyword::Unless));
                !guarded && starts_expression(&next.kind) && !is_local()
            }
            "describe" => titled && (self.depth == self.top && self.at_group() || is_free()),
            "it" | "context" => titled && is_free(),
            "before" | "after" | "around" | "before_worker" => {
                let opens = opens(&next.kind);
                (opens || self.is_label(self.pos + 1, &["tag", "tags"])) && is_free()
            }
            "test_setup" => opens(&next.kind) && is_free(),
            "factory" => (titled || macros::is_hole_name(&next.kind)) && is_free(),
            "let" => self.at_let() && is_free(),
            _ => is_free() && self.at_helper(word),
        }
    }

    /// Whether a name and a value stand after the word `let`.
    fn at_let(&self) -> bool {
        let kind = |at: usize| self.tokens.get(self.pos + at).map(|t| &t.kind);
        let value = matches!(
            kind(2),
            None | Some(TokenKind::Newline | TokenKind::Op(Op::Assign | Op::Colon))
        );
        matches!(kind(1), Some(TokenKind::Name(_))) && value
    }

    /// Whether one of these words with `:` stands here.
    fn is_label(&self, at: usize, words: &[&str]) -> bool {
        let next = self.tokens.get(at + 1);
        matches!(self.tokens.get(at).map(|t| &t.kind), Some(TokenKind::Name(name))
            if words.contains(&name.as_str()))
            && next.is_some_and(|t| t.kind == TokenKind::Op(Op::Colon) && !t.space_before)
    }

    /// Whether `::Http` starts at this token.
    fn at_root(&self, at: usize) -> bool {
        self.after_root(at) != at
    }

    /// The number of the token after `::` that stands before a name.
    fn after_root(&self, at: usize) -> usize {
        let is_root = matches!(self.tokens.get(at..at + 2), Some([dots, name])
            if dots.kind == TokenKind::Op(Op::ColonColon)
                && matches!(name.kind, TokenKind::Const(_)));
        at + usize::from(is_root)
    }

    /// Whether there is a name or a string after `describe` and `do` or `tags:` right after them.
    fn at_group(&self) -> bool {
        let kind = |at: usize| self.tokens.get(at).map(|t| &t.kind);
        let mut at = self.after_root(self.pos + 1);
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
            || kind(at + 1) == Some(&TokenKind::Op(Op::Comma))
                && self.is_label(at + 2, &["tags", "timeout", "serial"])
    }

    /// A statement that starts with a word from `at_test_word`.
    fn test_word(&mut self) -> Parsed<Expr> {
        let start = self.start();
        let word = self.text(self.span());
        let kind = match word {
            "assert" => return self.assert(),
            "stub" => return self.stub(),
            "test" | "describe" | "test_setup" | "shared_examples" | "matcher" | "factory"
                if self.depth > self.top =>
            {
                return fail(
                    self.span(),
                    format!("`{word}` is only allowed directly in a file"),
                );
            }
            "test" => ExprKind::Test(Box::new(self.test()?)),
            "test_setup" => ExprKind::TestSetup(Box::new(self.test_setup()?)),
            "describe" => {
                let outer = std::mem::take(&mut self.locals);
                let outer_gone = std::mem::take(&mut self.gone);
                let group = self.group()?;
                self.locals = outer;
                self.gone = outer_gone;
                ExprKind::Group(Box::new(group))
            }
            "shared_examples" => {
                // Variables of the file are not visible inside, but are still there after it.
                let outer = std::mem::take(&mut self.locals);
                let outer_gone = std::mem::take(&mut self.gone);
                let shared = self.shared_examples()?;
                self.locals = outer;
                self.gone = outer_gone;
                shared
            }
            "matcher" => self.matcher()?,
            "factory" => ExprKind::Factory(Box::new(self.factory()?)),
            _ if self.is_loose() => return self.loose_group_line(),
            _ => {
                let message = match word {
                    "before_worker" => "`before_worker` is only allowed in `test_setup`".into(),
                    "before" | "after" | "around" => {
                        format!("`{word}` is only allowed in `describe` and `test_setup`")
                    }
                    _ => {
                        format!("`{word}` is only allowed inside `describe`, directly in the group")
                    }
                };
                return fail(self.span(), self.with_macros(message, word));
            }
        };
        Ok(self.expr(start, kind))
    }

    /// `assert` and the condition.
    fn assert(&mut self) -> Parsed<Expr> {
        let start = self.bump_span().start;
        let outer = self.command_at.replace(self.pos);
        let condition = Box::new(self.open_range()?);
        self.command_at = outer;
        match self.peek() {
            Some(TokenKind::Op(Op::Comma)) => {
                let message = "`assert` only has a condition, it has no text of its own";
                return fail(self.span(), message);
            }
            Some(TokenKind::Op(op)) if is_assign(*op) => {
                let message = "`assert` checks a condition, values are compared with `==`";
                return fail(self.span(), message);
            }
            Some(TokenKind::Keyword(Keyword::Rescue)) => {
                let rescue = self.bump_span();
                self.arg_value()?;
                let mut value = self.text(self.span_from(condition.span.start));
                if value.contains('\n') {
                    value = "load(5) rescue false";
                }
                let message =
                    format!("put a condition with `rescue` in parentheses: `assert ({value})`");
                return fail(rescue, message);
            }
            _ => {}
        }
        Ok(self.expr(start, ExprKind::Assert(condition)))
    }

    /// Whether `stub` stands here, and a path, a dot and a name after it.
    fn at_stub(&self, mut at: usize) -> bool {
        let kind = |at: usize| self.tokens.get(at).map(|t| &t.kind);
        let is_word = matches!(kind(at), Some(TokenKind::Name(name)) if name == "stub");
        if !is_word
            || !self.tokens.get(at + 1).is_some_and(|t| t.space_before)
            || self.locals.iter().any(|name| name == "stub")
        {
            return false;
        }
        at = self.after_root(at + 1);
        match kind(at) {
            Some(TokenKind::Const(_)) => {
                while kind(at + 1) == Some(&TokenKind::Op(Op::ColonColon))
                    && matches!(kind(at + 2), Some(TokenKind::Const(_)))
                {
                    at += 2;
                }
            }
            // A call of an own function: `stub user.name`.
            Some(TokenKind::Name(_)) if !self.own_words.contains(&"stub") => {}
            _ => return false,
        }
        kind(at + 1) == Some(&TokenKind::Op(Op::Dot))
            && matches!(kind(at + 2), Some(TokenKind::Name(_)))
    }

    /// `stub Http.get(url : String) : String`, the body and `end`.
    fn stub(&mut self) -> Parsed<Expr> {
        let word = self.bump_span();
        if !self.can_stub {
            let message = "`stub` is only allowed in a test, `before` and `around`, but not in a \
                           lambda and not in another `stub`";
            return fail(word, message);
        }
        if let Some(TokenKind::Name(_)) = self.peek() {
            self.pos += 2;
            return self.unsupported("`stub` of an object method");
        }
        let path = self.type_path("name with a capital letter")?;
        self.pos += 1;
        let name_span = self.span();
        let name = self.name("a function name is needed")?;
        let title = format!("{}.{name}", path.path.join("::"));
        let outer = std::mem::take(&mut self.locals);
        let params = if self.at_op(Op::LParen) && !self.space_before() {
            self.params()?
        } else {
            Vec::new()
        };
        if let Some(default) = params.iter().find_map(|param| param.default.as_ref()) {
            let message = format!(
                "`stub` cannot have default values, the ones of `{title}` work: write only the type"
            );
            return fail(default.span, message);
        }
        let own = std::mem::replace(&mut self.locals, outer);
        let mut result = None;
        if self.eat_op(Op::Colon) {
            self.lambda_raises = false;
            result = Some(self.ty()?);
            self.lambda_raises = true;
        }
        let raises = self.raises()?;
        if self.at_name("forall") {
            return self.unsupported("`stub` of a function with `forall`");
        }
        if !self.at_newline() {
            return self.expected("new line");
        }
        self.skip_newlines();
        if self.at_keyword(Keyword::In) {
            return self.unsupported("`in` branches of `stub`, use `case`");
        }
        let visible = self.locals.len();
        self.locals.extend(own);
        let kept = self.locals.len();
        self.can_stub = false;
        self.around.push(Around::Lambda);
        let body = self.statements()?;
        let body = self.guarded(body, kept, "the stub")?;
        self.around.pop();
        self.can_stub = true;
        self.close(word)?;
        self.forget_locals(kept, "the stub");
        self.locals.truncate(visible);
        let types = stub_types(title, &params, name_span);
        let stub = Stub {
            path: path.path,
            path_span: path.span,
            def: Def {
                name,
                name_span,
                params,
                result,
                raises,
                forall: Vec::new(),
                decorators: Vec::new(),
                contracts: Vec::new(),
                body,
            },
        };
        self.stubs.push(types);
        Ok(self.expr(word.start, ExprKind::Stub(Box::new(stub))))
    }

    /// `assert` and `stub` inside an expression. The name `name` is already read.
    fn inside_expression(&self, name: &str) -> Parsed<()> {
        if name == "stub" && self.at_stub(self.pos - 1) {
            let message = "`stub` is a separate statement, its value can only go to a variable: \
                           `sent = stub Http.get(...)`";
            return fail(self.tokens[self.pos - 1].span, message);
        }
        if name != "assert" || !self.space_before() || !self.peek().is_some_and(starts_argument) {
            return Ok(());
        }
        let span = self.tokens[self.pos - 1].span;
        let message = "`assert` is a separate statement, it is not allowed inside an expression";
        fail(span, message)
    }

    /// `assert(1 == 1)` when the file has no own function. It can be in another one, so
    /// `check_together` will report the error. The call is already read.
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
        let message = format!("write `assert` with a space: `assert {example}`");
        self.note_unknown(name, Error { span, message });
    }

    /// `test "name" do ... end`, we are at the first word.
    fn test(&mut self) -> Parsed<Test> {
        let word = self.bump_span();
        let (name, name_span) = self.title(word)?;
        if !self.tests.insert(name.clone()) {
            return fail(name_span, format!("test `{name}` already exists here"));
        }
        let options = self.test_options()?;
        self.open_body()?;
        let place = self.macros.enter_place(word.start);
        let body = self.stubbed(true, |p| p.test_body(word, None))?;
        self.macros.place = place;
        Ok(Test {
            stubs: std::mem::take(&mut self.stubs),
            name,
            name_span,
            options,
            body,
            example: None,
        })
    }

    /// The name in quotes after the word `word`.
    fn title(&mut self, word: Span) -> Parsed<(String, Span)> {
        let span = self.span();
        let word = self.text(word);
        let Some(TokenKind::Str { tag: None, parts }) = self.peek() else {
            let end = if word == "it_behaves_like" { "" } else { " do" };
            let message =
                format!("a name in quotes is needed after `{word}`: `{word} \"...\"{end}`");
            return fail(span, message);
        };
        let mut name = String::new();
        for part in parts {
            match part {
                StrPart::Text(text) => name.push_str(text),
                // The name will be ready when the macro is expanded.
                StrPart::Code(_) if self.in_quote() => {
                    let parts = parts.clone();
                    self.string(&parts)?;
                    self.pos += 1;
                    return Ok((self.text(span).to_string(), span));
                }
                StrPart::Code(_) => return fail(span, "the name cannot have `#{}`"),
            }
        }
        if name.is_empty() {
            return fail(span, "the name cannot be empty");
        }
        self.pos += 1;
        Ok((name, span))
    }

    /// `, tags: [:db], timeout: 60, serial: true` after the name of a test or a group.
    fn test_options(&mut self) -> Parsed<TestOptions> {
        const KNOWN: &str = "after the name there can only be `tags:`, `timeout:` and `serial:`";
        let mut options = TestOptions::default();
        let mut seen = HashSet::new();
        while self.eat_op(Op::Comma) {
            self.skip_newlines();
            let place = self.span();
            let name = self.text(place).to_string();
            if !self.at_label() || !["tags", "timeout", "serial"].contains(&&*name) {
                return fail(place, KNOWN);
            }
            if !seen.insert(name.clone()) {
                return fail(place, format!("`{name}:` is given twice"));
            }
            self.pos += 2;
            let value = self.with_do(false, Self::value)?;
            // The value will be ready when the macro is expanded.
            if self.has_hole(value.span) {
                continue;
            }
            match &*name {
                "tags" => options.tags = tags(&value)?,
                "timeout" => options.timeout = Some(seconds(&value)?),
                _ => {
                    let ExprKind::Bool(serial) = value.kind else {
                        return fail(value.span, "`serial:` is `true` or `false`");
                    };
                    options.serial = Some(serial);
                }
            }
        }
        Ok(options)
    }

    fn has_hole(&self, span: Span) -> bool {
        self.in_quote() && self.text(span).contains('$')
    }

    /// `do` before the body.
    fn open_body(&mut self) -> Parsed<()> {
        if !self.eat_keyword(Keyword::Do) {
            return self.expected("`do`");
        }
        if self.at_op(Op::Pipe) {
            return fail(self.span(), "this `do` cannot have parameters");
        }
        Ok(())
    }

    /// The statements of a test, `before` or `after` and `end`. Variables from outside are not
    /// visible in it, only its own parameter is.
    fn test_body(&mut self, word: Span, param: Option<&str>) -> Parsed<Body> {
        let own = param.map(String::from).into_iter().collect();
        let outer = std::mem::replace(&mut self.locals, own);
        let outer_gone = std::mem::take(&mut self.gone);
        let body = self.statements()?;
        let body = self.guarded(body, 0, "the test")?;
        self.close(word)?;
        self.locals = outer;
        self.gone = outer_gone;
        Ok(body)
    }

    /// The whole text is the body of a test.
    fn example(&mut self, is_expanded: bool) -> Parsed<Tree> {
        self.enter()?;
        let mut written = crate::docs::written(self.source, self.base)
            .into_iter()
            .peekable();
        let body = self.stubbed(true, |p| {
            p.with_do(true, |p| p.example_body(&mut written, is_expanded))
        })?;
        let body = self.guarded(body, 0, "the example")?;
        if self.at_keyword(Keyword::In) {
            return self.lost_branch();
        }
        if self.at_handler() {
            return self.lost_handler();
        }
        if self.peek().is_some() {
            return self.unexpected();
        }
        if let Some(lost) = written.next() {
            return Self::lost_result(&lost);
        }
        self.depth -= 1;
        let (start, end) = (self.base, self.end);
        let span = Span { start, end };
        let test = Test {
            name: String::new(),
            name_span: span,
            options: TestOptions::default(),
            stubs: std::mem::take(&mut self.stubs),
            body,
            example: Some(Example { errors: Vec::new() }),
        };
        let kind = ExprKind::Test(Box::new(test));
        Ok(Tree {
            start,
            body: vec![Expr { kind, span }],
            locals: Vec::new(),
            internals: Vec::new(),
            gone_reads: std::mem::take(&mut self.gone_reads),
        })
    }

    /// Commands of an example, each one with its `# =>`.
    fn example_body(
        &mut self,
        written: &mut Peekable<impl Iterator<Item = Written>>,
        is_expanded: bool,
    ) -> Parsed<Body> {
        let mut body = Vec::new();
        self.skip_newlines();
        while self.peek().is_some() && !self.at_body_end() {
            let start = self.start();
            let visible = self.locals.len();
            let command = self.statement()?;
            let end = self.span_from(start).end;
            if let Some(lost) = written.next_if(|written| written.span.start < end) {
                return Self::lost_result(&lost);
            }
            let mut rest = self.tokens[self.pos..].iter();
            let next = rest.find(|token| token.kind != TokenKind::Newline);
            let next = next.map_or(usize::MAX, |token| token.span.start);
            let is_here = |written: &Written| {
                let between = end - self.base..written.span.start - self.base;
                // The result of a macro ends with a new line, and the comment comes after it.
                !self.source[between].contains('\n') || is_expanded && written.span.start < next
            };
            let command = match written.next_if(is_here) {
                None => command,
                Some(written) => self.expect(command, written, visible)?,
            };
            body.push(command);
            if self.at_body_end() {
                break;
            }
            self.end_of_line()?;
            self.skip_newlines();
        }
        Ok(body)
    }

    /// `visible` is how many variables there were before the command.
    fn expect(&mut self, command: Expr, written: Written, visible: usize) -> Parsed<Expr> {
        let Written { span, text, start } = written;
        let after = text.strip_prefix("raises");
        let after = after.filter(|after| after.is_empty() || after.starts_with([' ', '\t']));
        let result = match after {
            None if text.is_empty() => {
                return fail(span, "write the value after `# =>`: `1 + 1  # => 2`");
            }
            None => Expected::Value(text),
            Some(after) => {
                let name = after.trim_start();
                let start = start + (text.len() - name.len());
                let end = start + name.len();
                let path = crate::docs::error_path(name, start)?;
                let span = Span { start, end };
                // The command did not end, so they have no values.
                self.forget_locals(visible, RAISES);
                Expected::Error(TypePath { path, span })
            }
        };
        let place = command.span;
        let expect = Expect {
            command,
            result,
            span,
        };
        let kind = ExprKind::Expect(Box::new(expect));
        Ok(Expr { kind, span: place })
    }

    fn lost_result<T>(written: &Written) -> Parsed<T> {
        let message = "`# =>` is written at the end of the last line of a command: `1 + 1  # => 2`";
        fail(written.span, message)
    }

    /// Reads code where `stub` is allowed or not.
    fn stubbed<T>(
        &mut self,
        allowed: bool,
        read: impl FnOnce(&mut Self) -> Parsed<T>,
    ) -> Parsed<T> {
        let outer = std::mem::replace(&mut self.can_stub, allowed);
        let result = read(self);
        self.can_stub = outer;
        result
    }

    /// `describe Account do ... end`, we are at the first word.
    fn group(&mut self) -> Parsed<Group> {
        self.enter()?;
        let word = self.bump_span();
        let is_path = matches!(self.peek(), Some(TokenKind::Const(_))) || self.at_root(self.pos);
        let (name, name_span) = if is_path {
            let path = self.type_path("name with a capital letter")?.in_file();
            (GroupName::Path(path.path), path.span)
        } else {
            let (name, span) = self.title(word)?;
            (GroupName::Text(name), span)
        };
        let options = self.test_options()?;
        self.open_body()?;
        let mut group = Group {
            name,
            name_span,
            options,
            class: helpers::hidden_class(ClassKind::Class, "", name_span, Vec::new()),
            included: None,
            items: Vec::new(),
        };
        self.group_body(word, &mut group)?;
        self.depth -= 1;
        Ok(group)
    }

    /// `test_setup do ... end`, we are at the first word.
    fn test_setup(&mut self) -> Parsed<TestSetup> {
        let word = self.bump_span();
        self.open_body()?;
        let mut setup = TestSetup {
            timeout: None,
            mixins: Vec::new(),
            test_class: helpers::hidden_class(ClassKind::Class, "", word, Vec::new()),
            workers: Vec::new(),
            hooks: Vec::new(),
        };
        let mut includes = Vec::new();
        self.skip_newlines();
        while self.peek().is_some() && !self.at_keyword(Keyword::End) {
            if self.at_keyword(Keyword::Include) {
                includes.push(self.tagged_include()?);
            } else {
                self.setup_item(&mut setup)?;
            }
            if self.at_keyword(Keyword::End) {
                break;
            }
            self.end_of_line()?;
            self.skip_newlines();
        }
        self.close(word)?;
        setup.mixins = helpers::setup_mixins(includes, word);
        Ok(setup)
    }

    /// One part of `test_setup`.
    fn setup_item(&mut self, setup: &mut TestSetup) -> Parsed<()> {
        let span = self.span();
        let word = match self.peek() {
            Some(TokenKind::Name(word)) if !self.is_ordinary() => word.clone(),
            _ => return fail(span, IN_SETUP),
        };
        match &*word {
            "timeout" => {
                if setup.timeout.is_some() {
                    return fail(span, "`timeout` is written twice");
                }
                self.pos += 1;
                if self.at_newline() || self.peek().is_none() {
                    return fail(span, format!("{TIMEOUT}: `timeout 30`"));
                }
                let value = self.value()?;
                setup.timeout = Some(seconds(&value)?);
            }
            "before_worker" => setup.workers.push(self.hook()?),
            "before" => setup.hooks.push(GroupItemKind::Before(self.hook()?)),
            "after" => setup.hooks.push(GroupItemKind::After(self.hook()?)),
            "around" => setup.hooks.push(GroupItemKind::Around(self.hook()?)),
            "order" => return self.unsupported("`order`"),
            _ => return fail(span, IN_SETUP),
        }
        Ok(())
    }

    /// `it = 5`, `before.call` and `let(5)` are ordinary code.
    fn is_ordinary(&self) -> bool {
        self.tokens.get(self.pos + 1).is_some_and(|t| {
            matches!(t.kind, TokenKind::Op(op) if op != Op::LBrace && (op != Op::LParen || !t.space_before))
        })
    }

    /// One part of a group, but not `include` or `let`. A call of a macro gives nothing.
    fn group_item(&mut self) -> Parsed<Option<GroupItemKind>> {
        let span = self.span();
        let word = match self.peek() {
            Some(TokenKind::Name(word)) => word.as_str(),
            _ if self.at_macro_line() => {
                self.macro_body_line()?;
                return Ok(None);
            }
            _ => return fail(span, IN_GROUP),
        };
        if self.at_hole_line() {
            self.pos += 1;
            return Ok(None);
        }
        let ordinary = self.is_ordinary() || self.is_macro_word(word);
        let item = match word {
            "test" if !ordinary => {
                let message = format!("{IN_GROUP}. Write a test here with `it`");
                return fail(span, message);
            }
            "it" if !ordinary => GroupItemKind::Test(self.test()?),
            "before" if !ordinary => GroupItemKind::Before(self.hook()?),
            "after" if !ordinary => GroupItemKind::After(self.hook()?),
            "around" if !ordinary => GroupItemKind::Around(self.hook()?),
            "describe" | "context" if !ordinary => GroupItemKind::Group(Box::new(self.group()?)),
            "should" if !ordinary => GroupItemKind::Should(self.should()?),
            "it_behaves_like" if !ordinary => GroupItemKind::Behaves(self.behaves()?),
            _ if self.at_macro_line() => {
                self.macro_body_line()?;
                return Ok(None);
            }
            _ => {
                self.needs_parens()?;
                return fail(span, IN_GROUP);
            }
        };
        Ok(Some(item))
    }

    /// `before do ... end`, `after`, `around` or `before_worker`, we are at the first word.
    fn hook(&mut self) -> Parsed<Hook> {
        let word = self.bump_span();
        let name = self.text(word).to_string();
        let opens = self.at_keyword(Keyword::Do)
            || self.at_op(Op::LBrace)
            || self.at_newline()
            || self.peek().is_none();
        let mut tag = None;
        if !opens {
            if name == "before_worker" {
                let message = "`before_worker` has no arguments: `before_worker do |number|`";
                return fail(self.span(), message);
            }
            let usage = format!("`{name}` can only have one tag: `{name} tag: :db do`");
            if !self.is_label(self.pos, &["tag"]) {
                return fail(self.span(), usage);
            }
            self.pos += 2;
            let value = self.with_do(false, Self::value)?;
            match value.kind {
                ExprKind::Symbol(symbol) => tag = Some(symbol),
                _ if self.has_hole(value.span) => {}
                _ => return fail(value.span, usage),
            }
            if self.at_op(Op::Comma) {
                return fail(self.span(), usage);
            }
        }
        let param = match &*name {
            "before" | "after" => {
                self.open_body()?;
                None
            }
            _ => self.hook_param(word)?,
        };
        let own = param.as_ref().map(|(name, _)| name.as_str());
        let can_stub = matches!(&*name, "before" | "around");
        let place = self.macros.enter_place(word.start);
        let body = self.stubbed(can_stub, |p| p.test_body(word, own))?;
        self.macros.place = place;
        Ok(Hook {
            stubs: std::mem::take(&mut self.stubs),
            word,
            tag,
            param,
            body,
        })
    }

    /// `do |example|` of `around` and `do |number|` of `before_worker`, which can go without it.
    fn hook_param(&mut self, word: Span) -> Parsed<Option<(String, Span)>> {
        let name = self.text(word).to_string();
        let is_around = name == "around";
        let param = if is_around { "example" } else { "number" };
        if !self.eat_keyword(Keyword::Do) {
            return self.expected("`do`");
        }
        if !self.eat_op(Op::Pipe) {
            if is_around {
                let message = "`around` needs a parameter for the test: `around do |example|`";
                return fail(word, message);
            }
            return Ok(None);
        }
        let span = self.span();
        let found = self.new_param("block")?;
        if !self.eat_op(Op::Pipe) {
            let message = format!("`{name}` has only one parameter: `{name} do |{param}|`");
            return fail(self.span(), message);
        }
        Ok(Some((found, span)))
    }

    /// `let balance : Int = 100`, we are at `let`.
    fn let_value(&mut self, known: &mut HashSet<String>) -> Parsed<Let> {
        let word = self.bump_span();
        let name_span = self.span();
        let name = match self.peek() {
            Some(TokenKind::Name(name)) if name != "_" => name.clone(),
            Some(TokenKind::Const(_)) => {
                let message = "the name of a `let` starts with a small letter: `let balance = 100`";
                return fail(name_span, message);
            }
            _ => {
                return fail(
                    word,
                    "a name and a value are needed after `let`: `let balance = 100`",
                );
            }
        };
        if name.ends_with(['?', '!']) {
            return fail(name_span, "a `let` name cannot have `?` or `!`");
        }
        if !known.insert(name.clone()) {
            let message = format!("`let {name}` already exists in this group");
            return fail(name_span, message);
        }
        self.pos += 1;
        let mut ty = None;
        if self.at_op(Op::Colon) {
            if !self.space_before() {
                let message = format!("a space is needed before the type: `let {name} : Int = 0`");
                return fail(self.span(), message);
            }
            self.pos += 1;
            ty = Some(self.ty()?);
        }
        if self.peek().is_none() || self.at_newline() || self.at_keyword(Keyword::End) {
            let span = self.span_from(word.start);
            let text = self.text(span);
            return fail(span, format!("`let` needs a value: `{text} = ...`"));
        }
        if !self.eat_op(Op::Assign) {
            return self.expected("`=` and value");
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

    /// Names of all `let` directly in the group whose body starts here. They are needed in advance:
    /// a test can be above.
    fn find_lets(&self) -> Vec<String> {
        let mut names = Vec::new();
        // How many brackets and bodies with `end` are open.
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

    /// A `let` cannot be written to.
    fn not_a_let_target(&self, name: &str, span: Span) -> Parsed<()> {
        if !self.is_let(name) {
            return Ok(());
        }
        let message = format!(
            "`{name}` is a `let`, it cannot be changed. Give another value in a `context`: \
             `let {name} = ...`"
        );
        fail(span, message)
    }

    // Functions

    /// A function or a method and the place from `def` to `end`.
    fn def(&mut self) -> Parsed<(Def, Span)> {
        let (_, def, span) = self.method(false)?;
        Ok((def, span))
    }

    /// The same and whether there was `self.` after `def`. `abstract def` ends with the first line.
    fn method(&mut self, is_abstract: bool) -> Parsed<(bool, Def, Span)> {
        let decorators = std::mem::take(&mut self.decorators);
        let word = self.bump_span();
        if self.in_def || self.depth > self.level {
            return fail(word, "`def` inside other code is not allowed");
        }
        self.on_class = self.def_self()?;
        let name_span = self.span();
        let mut name = match self.peek() {
            Some(TokenKind::Name(name)) => name.clone(),
            Some(TokenKind::Op(op)) if !is_punctuation(*op) => self.operator(*op)?,
            _ if self.on_class => return self.expected("method name"),
            _ => return self.expected("function name"),
        };
        let is_method = self.class_fields.is_some();
        let what = if is_method {
            "the method"
        } else {
            "the function"
        };

        self.not_a_macro(&name, name_span, what)?;
        self.pos += 1;
        let is_operator = !name.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '$'));
        if !is_operator && self.at_op(Op::Assign) && !self.space_before() {
            if self.class_fields.is_none() {
                let message = format!("setter `{name}=` is only allowed in a class");
                return fail(name_span, message);
            }
            if name.ends_with(['?', '!']) {
                return fail(name_span, "a setter name cannot have `?` or `!`");
            }
            self.pos += 1;
            name.push('=');
        }
        let name_span = self.span_from(name_span.start);
        let outer = std::mem::take(&mut self.locals);
        let outer_gone = std::mem::take(&mut self.gone);
        self.in_def = true;
        let params = if self.at_op(Op::LParen) && !self.space_before() {
            self.params()?
        } else {
            Vec::new()
        };
        self.macros.params.clone_from(&self.locals);
        let mut result = None;
        if self.eat_op(Op::Colon) {
            let start = self.start();
            self.lambda_raises = false;
            let ty = self.ty()?;
            self.lambda_raises = true;
            // For a type in parentheses the place starts after the parenthesis.
            if matches!(ty.kind, TypeKind::Function { .. }) && ty.span.start == start {
                let text = self.text(ty.span);
                return fail(
                    ty.span,
                    format!("put the lambda type in parentheses: `({text})`"),
                );
            }
            result = Some(ty);
        }
        let raises = self.raises()?;
        let forall = self.forall()?;
        if is_abstract {
            if self.peek().is_some() && !self.at_newline() {
                return self.expected("new line");
            }
            self.locals = outer;
            self.gone = outer_gone;
            self.in_def = false;
            let on_class = std::mem::take(&mut self.on_class);
            let def = Def {
                name,
                name_span,
                params,
                result,
                raises,
                forall,
                decorators,
                contracts: Vec::new(),
                body: Vec::new(),
            };
            return Ok((on_class, def, self.span_from(word.start)));
        }
        if !self.at_newline() {
            return self.expected("new line");
        }
        self.skip_newlines();
        let contracts = self.contracts(&name, result.is_some())?;
        let visible = self.locals.len();
        let body = if self.at_keyword(Keyword::In) {
            vec![self.def_branches(word, &params)?]
        } else {
            self.statements()?
        };
        let body = self.guarded(body, visible, "the function")?;
        self.close(word)?;
        self.locals = outer;
        self.gone = outer_gone;
        self.in_def = false;
        self.macros.params.clear();
        let on_class = std::mem::take(&mut self.on_class);
        let def = Def {
            name,
            name_span,
            params,
            result,
            raises,
            forall,
            decorators,
            contracts,
            body,
        };
        Ok((on_class, def, self.span_from(word.start)))
    }

    /// Reads `self.` after `def`, if it is there.
    fn def_self(&mut self) -> Parsed<bool> {
        // Without a dot the lexer takes `self` for an ordinary name.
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
                _ => "name",
            };
            let message = if self.in_module {
                format!("`self.` is not needed in a module, write `def {name}`")
            } else {
                "`def self.` is only allowed in a class or a struct".to_string()
            };
            return fail(self.span(), message);
        }
        self.pos += 1;
        if !self.eat_op(Op::Dot) {
            return self.expected("dot and method name");
        }
        Ok(true)
    }

    /// The operator after `def`. Stops at its last token.
    fn operator(&mut self, op: Op) -> Parsed<String> {
        let span = self.span();
        if self.class_fields.is_none() {
            return fail(span, "operators are only allowed in `class` and `struct`");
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
                    return fail(span, "write this operator without spaces: `[]`");
                }
                self.pos += 1;
                if self.next_is(Op::Assign) {
                    self.pos += 1;
                    if self.space_before() {
                        return fail(self.span(), "write this operator without spaces: `[]=`");
                    }
                    return Ok("[]=".into());
                }
                Ok("[]".into())
            }
            Op::NotEq => fail(span, "`!=` is not defined, it comes from `==`"),
            Op::Less | Op::LessEq | Op::Greater | Op::GreaterEq => fail(
                span,
                format!("`{text}` is not defined, it comes from `<=>`"),
            ),
            _ => fail(span, format!("operator `{text}` cannot be defined")),
        }
    }

    // Modules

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
                let message = "the name of a module starts with a capital letter: `module Shop`";
                return fail(name_span, message);
            }
            _ => return self.expected("module name"),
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
        // A name from a closed body can also be a function of this module.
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
        self.decorated()?;
        self.internal(false)?;
        match self.mark() {
            Some((Mark::Private, span)) => {
                return fail(span, "`private` is only allowed in a class or a struct");
            }
            Some((Mark::Writable, span)) => {
                return fail(span, "`writable` is only allowed on a field");
            }
            None => {}
        }
        if self.at_shared() {
            return self.shared_table();
        }
        if self.at_decorator() {
            let word = self.bump_span();
            return self.decorator(word);
        }
        self.reject_declaration()?;
        match self.peek() {
            Some(TokenKind::Keyword(Keyword::Def)) => {
                let (def, span) = self.def()?;
                let kind = ExprKind::Def(Box::new(def));
                Ok(Expr { kind, span })
            }
            _ if self.at_rust(self.pos) => self.rust_def(),
            _ if self.at_type_declaration() => self.type_declaration(),
            _ if self.at_config() => self.config(),
            _ if self.at_on_error() => self.on_error(),
            Some(TokenKind::Keyword(Keyword::Include)) => fail(self.span(), NO_INCLUDE),
            Some(TokenKind::Keyword(Keyword::Macro)) => self.macro_line(),
            _ if self.at_constant() => self.assignment(),
            _ if self.at_macro_line() => self.macro_body_line(),
            _ if self.at_contract("invariant") => fail(self.span(), contracts::NO_INVARIANT),
            Some(TokenKind::Name(_)) if self.needs_parens().is_err() => {
                Err(self.needs_parens().expect_err("this is checked"))
            }
            Some(TokenKind::Name(name)) if ruby_hint(name).is_some() => self.ruby_word(self.span()),
            _ => fail(
                self.span(),
                "directly in a module there can only be `def`, constants, classes, structs, actors, mixins, `enum`, `error`, `type`, `config`, `shared`, `macro`, `decorator` and modules",
            ),
        }
    }

    /// A name that starts with a capital letter, and then a type or an assignment.
    fn at_constant(&self) -> bool {
        let next = self.tokens.get(self.pos + 1).map(|t| &t.kind);
        matches!(self.peek(), Some(TokenKind::Const(_)))
            && matches!(next, Some(TokenKind::Op(op)) if *op == Op::Colon || is_assign(*op))
    }

    /// `module Shop::Cart` and `class Shop::Item` are not allowed. We are after the first name.
    fn no_path(&self, word: &str, first: &str) -> Parsed<()> {
        if !self.at_op(Op::ColonColon) {
            return Ok(());
        }
        let name = match self.tokens.get(self.pos + 1).map(|t| &t.kind) {
            Some(TokenKind::Const(name)) => name,
            _ => "Name",
        };
        fail(
            self.span(),
            format!(
                "the name here cannot have `::`, write `{word} {name}` inside `module {first}`"
            ),
        )
    }

    // Extensions

    /// Whether `extend Int` or `use TimeUnits` starts here. In other places these are ordinary
    /// names.
    fn at_extension(&self, word: &str) -> bool {
        let next = self.tokens.get(self.pos + 1);
        matches!(word, "extend" | "use" | "decorator")
            && next.is_some_and(|t| {
                t.space_before && matches!(t.kind, TokenKind::Const(_) | TokenKind::Name(_))
                    || word != "decorator" && t.space_before && self.at_root(self.pos + 1)
            })
            && !self.in_def
            && !self.in_module
            && self.class_fields.is_none()
            && self.depth <= self.level
    }

    fn extension(&mut self) -> Parsed<Expr> {
        let word = self.bump_span();
        if self.text(word) == "use" {
            let small = "the name of an extension or a module starts with a capital letter: \
                         `use TimeUnits`";
            let name = self.type_path_or(small, "name of an extension or a module")?;
            if self.at_op(Op::Comma) {
                let message = "one `use` takes one name, write the next one on its own line";
                return fail(self.span(), message);
            }
            return Ok(self.expr(word.start, ExprKind::Use(name)));
        }
        if self.text(word) == "decorator" {
            return self.decorator(word);
        }
        let small = "the name of a type starts with a capital letter: `extend Int`";
        let ty = self.declared_path("type name", small)?.in_file();
        let of_part = self.at_op(Op::LParen) || self.at_op(Op::Question);
        if of_part && !self.space_before() {
            let what = if self.at_op(Op::LParen) {
                "an extension for a type with parentheses, write only its name"
            } else {
                "an extension for a type with `?`"
            };
            return fail(ty.span, format!("not supported yet: {what}"));
        }
        let name = if matches!(self.peek(), Some(TokenKind::Name(word)) if word == "as") {
            self.pos += 1;
            let small =
                "the name of an extension starts with a capital letter: `extend Int as TimeUnits`";
            Some(self.extension_name(small)?)
        } else {
            None
        };
        self.newline_after_header()?;
        self.skip_newlines();

        let outer_parent = std::mem::replace(&mut self.parent, ty.path.last().cloned());
        let outer_fields = self.class_fields.replace(Vec::new());
        let outer_level = std::mem::replace(&mut self.level, self.depth + 1);
        let outer = std::mem::take(&mut self.locals);
        let outer_gone = std::mem::take(&mut self.gone);
        let outer_reads = self.gone_reads.len();
        let params: &[&str] = match &*ty.path.join("::") {
            "Array" | "Set" => &["T"],
            "Hash" => &["K", "V"],
            _ => &[],
        };
        let params = params.iter().map(|param| TypeParam {
            name: param.to_string(),
            span: ty.span,
        });
        let mut class = Class {
            kind: ClassKind::Class,
            single: None,
            key: None,
            idle_stop: None,
            name: ty.path.join("::"),
            name_span: ty.span,
            is_wrapper: false,
            params: params.collect(),
            parent: None,
            parent_args: Vec::new(),
            includes: Vec::new(),
            lets: Vec::new(),
            invariants: Vec::new(),
            fields: Vec::new(),
            methods: Vec::new(),
            items: Vec::new(),
            privates: Vec::new(),
        };
        while self.peek().is_some() && !self.at_keyword(Keyword::End) {
            self.extension_member(&mut class)?;
            self.end_of_line()?;
            self.skip_newlines();
        }
        self.close(word)?;
        self.locals = outer;
        self.gone = outer_gone;
        self.class_fields = outer_fields;
        self.parent = outer_parent;
        self.level = outer_level;
        let methods = class.methods.iter().map(|method| &*method.def.name);
        let methods: Vec<&str> = methods.collect();
        self.settle_reads(outer_reads, &methods, &class.includes);
        let extend = Extend { ty, name, class };
        Ok(self.expr(word.start, ExprKind::Extend(Box::new(extend))))
    }

    fn type_path_or(&mut self, small: &str, what: &str) -> Parsed<TypePath> {
        match self.peek() {
            Some(TokenKind::Name(_)) => fail(self.span(), small),
            _ => self.declared_path(what, small),
        }
    }

    fn extension_name(&mut self, small: &str) -> Parsed<TypeParam> {
        let span = self.span();
        match self.peek() {
            Some(TokenKind::Const(name)) => {
                let name = name.clone();
                self.pos += 1;
                Ok(TypeParam { name, span })
            }
            Some(TokenKind::Name(_)) => fail(span, small),
            _ => self.expected("extension name"),
        }
    }

    fn extension_member(&mut self, class: &mut Class) -> Parsed<()> {
        self.decorated()?;
        self.no_public()?;
        self.no_rust()?;
        self.internal(!class.privates.is_empty())?;
        let start = self.span();
        let mark = match self.mark() {
            Some((Mark::Writable, _)) => return fail(start, IN_EXTENSION),
            Some((Mark::Private, span)) => Some(span),
            None => None,
        };
        if let Some(span) = mark
            && (self.peek().is_none() || self.at_newline() || self.at_keyword(Keyword::End))
        {
            class.privates.push(span);
            return Ok(());
        }
        match self.peek() {
            Some(TokenKind::Keyword(Keyword::Def)) => {
                let word = self.span();
                let kind = |at: usize| self.tokens.get(self.pos + at).map(|t| &t.kind);
                let of_class = kind(1) == Some(&TokenKind::Keyword(Keyword::SelfKw))
                    && kind(2) == Some(&TokenKind::Op(Op::Dot));
                let is_setter = matches!(kind(1), Some(TokenKind::Name(_)))
                    && kind(2) == Some(&TokenKind::Op(Op::Assign))
                    && !self.tokens[self.pos + 2].space_before;
                if of_class || is_setter {
                    let what = if of_class { "`def self.`" } else { "a setter" };
                    let message = format!("{what} cannot be here: {IN_EXTENSION}");
                    return fail(word, message);
                }
                let (_, def, span) = self.method(false)?;
                class.methods.push(Method {
                    private: mark.or(class.privates.last().copied()),
                    on_class: false,
                    is_abstract: false,
                    def,
                    span,
                });
                Ok(())
            }
            Some(TokenKind::Keyword(Keyword::Include)) => {
                if let Some(span) = mark {
                    return fail(span, "`private` is not written before `include`");
                }
                let include = self.include()?;
                class.includes.push(include);
                Ok(())
            }
            _ if self.at_contract("invariant") => fail(self.span(), contracts::NO_INVARIANT),
            _ => fail(start, IN_EXTENSION),
        }
    }

    // Decorators

    /// The lines with `@name` above a `def`. The `def` itself takes them.
    fn decorated(&mut self) -> Parsed<()> {
        let mut last = self.span();
        while self.at_op(Op::At) {
            let start = self.start();
            let at = self.bump_span();
            let path_start = self.start();
            let path = self.decorator_module()?;
            // Without the dot.
            let path_end = match path.is_empty() {
                true => path_start,
                false => self.tokens[self.pos - 2].span.end,
            };
            let path_span = Span {
                start: path_start,
                end: path_end,
            };
            let name_span = self.span();
            let name = match self.peek() {
                Some(TokenKind::Name(name)) if !self.space_before() => name.clone(),
                Some(TokenKind::Const(name)) if !path.is_empty() => {
                    let message = format!(
                        "the name of a decorator starts with a small letter, found `{name}`"
                    );
                    return fail(name_span, message);
                }
                _ if !path.is_empty() => return self.expected("name of a decorator"),
                _ => {
                    let message = "the name of a decorator comes right after `@`: `@logged`";
                    return fail(at, message);
                }
            };
            if name.ends_with(['?', '!']) {
                return fail(name_span, "a decorator name cannot have `?` or `!`");
            }
            self.pos += 1;
            // `@count += 1`
            if path.is_empty()
                && matches!(self.peek(), Some(TokenKind::Op(_)))
                && !self.at_op(Op::LParen)
            {
                return fail(at, field_with_at(&name));
            }
            let args = self.call_args()?.unwrap_or_default();
            if let Some(block) = &args.block {
                return fail(block.span(), "a block cannot be given to a decorator");
            }
            for arg in &args.list {
                if !is_plain(&arg.value) {
                    let message = "an argument of a decorator can only be a literal, a constant or \
                                   a collection of them";
                    return fail(arg.value.span, message);
                }
            }
            let (path, is_own) = self.decorator_path(path_start, path, &name, name_span)?;
            last = self.span_from(start);
            self.decorators.push(Decorated {
                path,
                path_span,
                is_own,
                name,
                name_span,
                args: args.list,
                span: last,
            });
            if self.peek().is_some() && !self.at_newline() {
                return self.expected("new line");
            }
            self.skip_newlines();
        }
        let is_def = |at: usize| {
            let token = self.tokens.get(at).map(|token| &token.kind);
            token == Some(&TokenKind::Keyword(Keyword::Def)) || self.at_rust(at)
        };
        let is_private = matches!(self.peek(), Some(TokenKind::Name(word)) if word == "private" || word == "internal");
        if self.decorators.is_empty() || is_def(self.pos) || is_private && is_def(self.pos + 1) {
            return Ok(());
        }
        // The `def` can still come in the next line.
        self.note_end();
        fail(last, "a decorator is only allowed before `def`")
    }

    /// `Web::Admin.` between `@` and the name of a decorator. `::Web` has an empty name first.
    fn decorator_module(&mut self) -> Parsed<Vec<String>> {
        if self.space_before() {
            return Ok(Vec::new());
        }
        let mut path = Vec::new();
        if self.at_op(Op::ColonColon) {
            self.pos += 1;
            path.push(String::new());
        }
        loop {
            let span = self.span();
            let Some(TokenKind::Const(name)) = self.peek().cloned() else {
                return match self.peek() {
                    Some(TokenKind::Name(name)) if path.iter().any(|name| !name.is_empty()) => {
                        let module = path.join("::");
                        let message = format!(
                            "a decorator stands after its module with a dot: `@{module}.{name}`"
                        );
                        fail(span, message)
                    }
                    Some(TokenKind::Name(_)) if !path.is_empty() => fail(span, ONLY_CAPITAL),
                    _ if path.is_empty() => Ok(path),
                    _ => self.expected("name with a capital letter"),
                };
            };
            self.pos += 1;
            path.push(name.clone());
            if self.eat_op(Op::Dot) {
                return Ok(path);
            }
            if !self.eat_op(Op::ColonColon) {
                let message = format!(
                    "the name of a decorator starts with a small letter: `@logged`, or \
                     `@{name}.logged` for a decorator of a module"
                );
                return fail(span, message);
            }
        }
    }

    fn at_decorator(&self) -> bool {
        self.declares_decorator(self.pos)
    }

    /// Whether `decorator logged` starts at this token. A name with a capital letter is an error
    /// later.
    fn declares_decorator(&self, at: usize) -> bool {
        let next = self.tokens.get(at + 1);
        let word = self.tokens.get(at).map(|token| &token.kind);
        matches!(word, Some(TokenKind::Name(word)) if word == "decorator")
            && next.is_some_and(|t| {
                t.space_before && matches!(t.kind, TokenKind::Const(_) | TokenKind::Name(_))
            })
    }

    fn decorator(&mut self, word: Span) -> Parsed<Expr> {
        let name_span = self.span();
        let Some(TokenKind::Name(name)) = self.peek().cloned() else {
            let message = "the name of a decorator starts with a small letter: `decorator logged`";
            return fail(name_span, message);
        };
        if name.ends_with(['?', '!']) {
            return fail(name_span, "a decorator name cannot have `?` or `!`");
        }
        self.pos += 1;
        let outer = std::mem::take(&mut self.locals);
        let outer_gone = std::mem::take(&mut self.gone);
        let params = if self.at_op(Op::LParen) && !self.space_before() {
            self.params()?
        } else {
            Vec::new()
        };
        for param in &params {
            if param.block || param.rest || param.borrow.is_some() {
                let message = "a decorator cannot have `&block`, `*rest` and `borrow`";
                return fail(param.span, message);
            }
            if param.ty.is_none() {
                let name = &param.name;
                let message = format!("a parameter of a decorator needs a type: `{name} : Int`");
                return fail(param.span, message);
            }
        }
        self.newline_after_header()?;
        self.skip_newlines();
        let all_fields = self.find_fields();
        let mut fields: Vec<Field> = Vec::new();
        let mut around = None;
        while self.peek().is_some() && !self.at_keyword(Keyword::End) {
            let start = self.span();
            let is_mark = matches!(self.peek(), Some(TokenKind::Name(word)) if word == "mark");
            let at_around = matches!(self.peek(), Some(TokenKind::Name(word)) if word == "around");
            if (at_around || is_mark) && !self.next_is(Op::Colon) {
                if around.is_some() {
                    return fail(start, NEEDS_AROUND);
                }
                around = Some((is_mark, self.around(&all_fields)?));
            } else {
                let field = self.decorator_field(&params)?;
                if fields.iter().any(|known| known.name == field.name) {
                    let message = format!("field `{}` already exists", field.name);
                    return fail(field.span, message);
                }
                self.locals.push(field.name.clone());
                fields.push(field);
            }
            self.end_of_line()?;
            self.skip_newlines();
        }
        self.close(word)?;
        self.locals = outer;
        self.gone = outer_gone;
        let Some((is_mark, (call, call_span, body))) = around else {
            return fail(name_span, NEEDS_AROUND);
        };
        if let Some(field) = fields.first().filter(|_| is_mark) {
            let message = "a decorator with `mark` cannot have fields: they live between calls, and \
                           `mark` does not change the call";
            return fail(field.span, message);
        }
        let decorator = Decorator {
            name,
            name_span,
            params,
            fields,
            is_mark,
            call,
            call_span,
            body,
        };
        Ok(self.expr(word.start, ExprKind::Decorator(Box::new(decorator))))
    }

    /// `around do |call| ... end` or `mark do |method| ... end`: the name of the parameter, its place
    /// and the body. It sees all fields of the decorator as variables, also the ones below.
    fn around(&mut self, fields: &[String]) -> Parsed<(String, Span, Body)> {
        let word = self.bump_span();
        let (name, param, what) = match self.text(word) {
            "mark" => ("mark", "method", "method"),
            _ => ("around", "call", "call"),
        };
        if !self.at_keyword(Keyword::Do) {
            let place = if self.at_op(Op::LBrace) {
                self.span()
            } else {
                word
            };
            let message = format!("`{name}` is written like this: `{name} do |{param}| ... end`");
            return fail(place, message);
        }
        let open = self.bump_span();
        let visible = self.locals.len();
        for field in fields {
            if !self.locals.contains(field) {
                self.locals.push(field.clone());
            }
        }
        if !self.eat_op(Op::Pipe) {
            let message =
                format!("`{name}` needs a parameter for the {what}: `{name} do |{param}|`");
            return fail(word, message);
        }
        let call_span = self.span();
        let call = self.new_param("block")?;
        if !self.eat_op(Op::Pipe) {
            let message = format!("`{name}` has only one parameter: `{name} do |{param}|`");
            return fail(self.span(), message);
        }
        self.in_def = true;
        let body = self.closed_body(open, false, Around::Decorator)?;
        self.in_def = false;
        self.forget_locals(visible, "the block");
        Ok((call, call_span, body))
    }

    fn decorator_field(&mut self, params: &[Param]) -> Parsed<Field> {
        let start = self.span();
        let is_marked = self.mark().is_some()
            || matches!(self.peek(), Some(TokenKind::Name(word)) if word == "lazy")
                && matches!(
                    self.tokens.get(self.pos + 1).map(|token| &token.kind),
                    Some(TokenKind::Name(_))
                );
        if is_marked {
            let message = "a field of a decorator has no modifiers, only its `around` sees it: \
                           `count : Int = 0`";
            return fail(start, message);
        }
        if !matches!(self.peek(), Some(TokenKind::Name(_)))
            || !(self.next_is(Op::Colon) || self.next_is(Op::Assign))
        {
            return fail(start, IN_DECORATOR);
        }
        let field = self.field(None, false, ClassKind::Class)?;
        if field.default.is_none() {
            let name = &field.name;
            let message = format!("a field of a decorator needs a value: `{name} : Int = 0`");
            return fail(field.span, message);
        }
        if params.iter().any(|param| param.name == field.name) {
            let message = format!("`{}` is already a parameter of the decorator", field.name);
            return fail(start, message);
        }
        Ok(field)
    }

    /// Reads of closed names in a body that has just ended: a method of this body can have such a
    /// name, and so can its mixins.
    fn settle_reads(&mut self, first: usize, methods: &[&str], includes: &[Include]) {
        let reads = self.gone_reads.split_off(first);
        let mixins = includes.iter();
        let mixins: Vec<String> = mixins
            .filter_map(|include| include.mixin.path.last().cloned())
            .collect();
        for mut read in reads {
            if !(read.in_class && methods.contains(&&*read.name)) {
                if read.in_class {
                    read.ancestors.extend(mixins.iter().cloned());
                }
                read.in_class = false;
                self.gone_reads.push(read);
            }
        }
    }

    // Classes, structs and `error`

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
                    ClassKind::Class => {
                        "the name of a class starts with a capital letter: `class User`"
                    }
                    ClassKind::Struct => {
                        "the name of a struct starts with a capital letter: `struct Point`"
                    }
                    ClassKind::Error => {
                        "the name of an error starts with a capital letter: `error NotFound`"
                    }
                    ClassKind::Mixin => {
                        "the name of a mixin starts with a capital letter: `mixin Named`"
                    }
                    ClassKind::Actor => ACTOR_NAME,
                };
                return fail(name_span, message);
            }
            _ => {
                return self.expected(match kind {
                    ClassKind::Class => "class name",
                    ClassKind::Struct => "struct name",
                    ClassKind::Error => "error name",
                    ClassKind::Mixin => "mixin name",
                    ClassKind::Actor => "actor name",
                });
            }
        };
        self.pos += 1;
        self.no_path(self.text(word), &name)?;
        if kind == ClassKind::Error && self.at_op(Op::LParen) {
            let message = "`error` cannot have parameters, write the fields inside on a new line";
            return fail(self.span(), message);
        }
        if kind == ClassKind::Mixin {
            if self.at_op(Op::Less) {
                let message = "a mixin cannot have a parent, write `include` inside";
                return fail(self.span(), message);
            }
            if self.at_op(Op::LParen) {
                return self.unsupported("types in parentheses after the name of a mixin");
            }
        }
        if kind == ClassKind::Actor {
            if self.at_op(Op::Less) {
                return fail(self.span(), "an actor has no inheritance");
            }
            if self.at_op(Op::LParen) {
                return self.unsupported("types in parentheses after the name of an actor");
            }
        }
        let mut is_one_line = false;
        let mut wrapped = None;
        let mut unsure = None;
        let params = if kind == ClassKind::Struct {
            is_one_line = self.is_one_line(self.pos - 2);
            match self.struct_params(&name, !is_one_line)? {
                Inside::Params(params) => params,
                Inside::Value(ty) => {
                    wrapped = Some(ty);
                    Vec::new()
                }
                Inside::Unsure(param) => {
                    unsure = Some(param.clone());
                    vec![param]
                }
            }
        } else {
            self.type_params(&name)?
        };
        if kind == ClassKind::Struct && self.at_op(Op::Less) {
            return fail(self.span(), "`struct` has no inheritance");
        }
        let (parent, parent_args) = if self.eat_op(Op::Less) {
            let (parent, args) = self.parent(kind)?;
            (Some(parent), args)
        } else {
            (None, Vec::new())
        };
        if !is_one_line {
            self.newline_after_header()?;
            self.skip_newlines();
        }

        let last = parent.as_ref().and_then(|parent| parent.path.last());
        let outer_parent = std::mem::replace(&mut self.parent, last.cloned());
        let mut fields = if is_one_line {
            Vec::new()
        } else {
            self.find_fields()
        };
        if wrapped.is_some() || unsure.is_some() && fields.is_empty() {
            fields.push(wrappers::VALUE.into());
        }
        let outer_fields = self.class_fields.replace(fields);
        let outer_actor = std::mem::replace(&mut self.in_actor, kind == ClassKind::Actor);
        let outer_level = std::mem::replace(&mut self.level, self.depth + 1);
        let outer = std::mem::take(&mut self.locals);
        let outer_gone = std::mem::take(&mut self.gone);
        let outer_reads = self.gone_reads.len();
        self.macros.types.push(name.clone());
        let outer_place = self.macros.place.take();
        let visible_lets = self.lets.len();
        if kind == ClassKind::Mixin {
            self.lets.extend(self.find_lets());
        }
        let mut class = Class {
            kind,
            single: None,
            key: None,
            idle_stop: None,
            name,
            name_span,
            is_wrapper: false,
            params,
            parent,
            parent_args,
            includes: Vec::new(),
            lets: Vec::new(),
            invariants: Vec::new(),
            fields: Vec::new(),
            methods: Vec::new(),
            items: Vec::new(),
            privates: Vec::new(),
        };
        if let Some(ty) = wrapped {
            self.wrap(&mut class, ty);
        }
        if !is_one_line {
            while self.peek().is_some() && !self.at_keyword(Keyword::End) {
                self.member(&mut class)?;
                self.end_of_line()?;
                self.skip_newlines();
            }
            self.close(word)?;
        }
        if let Some(param) = unsure
            && !Self::is_generic(&class, &param)
        {
            class.params.clear();
            self.wrap(&mut class, wrappers::named(&param));
        }
        if !class.is_wrapper
            && kind == ClassKind::Struct
            && let Some(invariant) = class.invariants.first()
        {
            return fail(invariant.span, contracts::NO_INVARIANT_IN_STRUCT);
        }
        self.locals = outer;
        self.gone = outer_gone;
        self.in_actor = outer_actor;
        self.class_fields = outer_fields;
        self.parent = outer_parent;
        self.level = outer_level;
        self.macros.types.pop();
        self.macros.place = outer_place;
        self.lets.truncate(visible_lets);
        // A name from a closed body can also be a method of this class.
        let methods = class.methods.iter().map(|method| &*method.def.name);
        let methods: Vec<&str> = methods.collect();
        self.settle_reads(outer_reads, &methods, &class.includes);
        Ok(self.expr(word.start, ExprKind::Class(Box::new(class))))
    }

    /// `(T)` after the name of a type that is being declared.
    fn type_params(&mut self, name: &str) -> Parsed<Vec<TypeParam>> {
        let mut params: Vec<TypeParam> = Vec::new();
        if !self.eat_op(Op::LParen) {
            return Ok(params);
        }
        self.skip_newlines();
        while params.is_empty() || !self.at_op(Op::RParen) {
            let span = self.span();
            match self.peek() {
                Some(TokenKind::Const(param)) => params.push(TypeParam {
                    name: param.clone(),
                    span,
                }),
                Some(TokenKind::Name(_)) => {
                    let message = format!(
                        "the name of a type starts with a capital letter: `{name}(T)`. Fields are \
                         written inside, each on its own line"
                    );
                    return fail(span, message);
                }
                _ => return self.expected("type name"),
            }
            self.pos += 1;
            self.comma_or(Op::RParen)?;
        }
        self.pos += 1;
        Ok(params)
    }

    /// `Shop::Named`. `what` is what must be here, `small` is the error about a small letter.
    fn declared_path(&mut self, what: &str, small: &str) -> Parsed<TypePath> {
        let start = self.start();
        let mut path = self.path_start()?;
        loop {
            match self.peek() {
                Some(TokenKind::Const(name)) => path.push(name.clone()),
                Some(TokenKind::Name(_)) => return fail(self.span(), small),
                _ => return self.expected(what),
            }
            self.pos += 1;
            if !self.eat_op(Op::ColonColon) {
                break;
            }
        }
        let span = self.span_from(start);
        let path = self.rooted(start, path);
        Ok(TypePath { path, span })
    }

    /// The name after `<` and the types in its parentheses.
    fn parent(&mut self, kind: ClassKind) -> Parsed<(TypePath, Vec<Type>)> {
        let start = self.start();
        let is_error = kind == ClassKind::Error;
        let small = if is_error {
            "the name of a parent starts with a capital letter: `error Timeout < HttpError`"
        } else {
            "the name of a parent starts with a capital letter: `class Dog < Animal`"
        };
        let TypePath { path, .. } = self.declared_path("parent name", small)?;
        if is_error && self.at_op(Op::LParen) {
            return fail(self.span(), "an error has no types in parentheses");
        }
        let args = if self.at_op(Op::LParen) {
            self.type_list()?
        } else {
            Vec::new()
        };
        if self.at_op(Op::Comma) {
            return fail(
                self.span(),
                if is_error {
                    "an error can only have one parent"
                } else {
                    "a class can only have one parent"
                },
            );
        }
        let span = self.span_from(start);
        Ok((TypePath { path, span }, args))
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
                let message = "the name of an `enum` starts with a capital letter: `enum Status`";
                return fail(name_span, message);
            }
            _ => return self.expected("`enum` name"),
        };
        self.pos += 1;
        self.no_path("enum", &name)?;
        let params = self.type_params(&name)?;
        self.newline_after_header()?;
        self.skip_newlines();
        let mut variants: Vec<Variant> = Vec::new();
        while self.peek().is_some() && !self.at_keyword(Keyword::End) {
            let span = self.span();
            let variant = self.variant()?;
            if variants.iter().any(|known| known.name == variant.name) {
                return fail(span, format!("variant `{}` already exists", variant.name));
            }
            variants.push(variant);
            self.end_of_line()?;
            self.skip_newlines();
        }
        self.close(word)?;
        if variants.is_empty() {
            let message = format!("`enum {name}` needs at least one variant");
            return fail(self.span_from(word.start), message);
        }
        let kind = ExprKind::Enum(Box::new(Enum {
            name,
            name_span,
            params,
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
                return self.unsupported("methods in `enum`");
            }
            Some(TokenKind::Keyword(Keyword::Include)) => return fail(span, NO_INCLUDE),
            Some(TokenKind::Name(name)) if ends && name == "private" => {
                return fail(span, "`private` is only allowed in a class or a struct");
            }
            Some(TokenKind::Name(name)) if name.ends_with(['?', '!']) => {
                return fail(span, "a variant name cannot have `?` or `!`");
            }
            Some(TokenKind::Name(name)) if opens || ends => name.clone(),
            Some(TokenKind::Const(_)) if opens || ends => {
                return fail(
                    span,
                    "the name of a variant starts with a small letter: `ok`",
                );
            }
            _ => {
                return fail(
                    span,
                    "a variant is needed here, for example `ok` or `paid(sum : Int)`",
                );
            }
        };
        self.pos += 1;
        let mut data: Vec<VariantData> = Vec::new();
        if !opens {
            return Ok(Variant { name, data, span });
        }
        self.pos += 1;
        self.skip_newlines();
        while !self.eat_op(Op::RParen) {
            let span = self.span();
            if self.at_op(Op::Amp) {
                return fail(span, "a variant cannot store a block");
            }
            self.no_rest_mark("a variant")?;
            let field = self.name("a data name is needed")?;
            if data.iter().any(|known| known.name == field) {
                return fail(span, format!("`{field}` already exists in this variant"));
            }
            if !self.eat_op(Op::Colon) {
                let message = format!("a type is needed, for example `{field} : Int`");
                return fail(span, message);
            }
            let ty = self.ty()?;
            if self.at_op(Op::Assign) {
                let message = "variant data cannot have a default value";
                return fail(self.span(), message);
            }
            data.push(VariantData { name: field, ty });
            self.comma_or(Op::RParen)?;
        }
        if data.is_empty() {
            let message = format!("write a variant without data without parentheses: `{name}`");
            return fail(self.span_from(span.start), message);
        }
        let span = self.span_from(span.start);
        Ok(Variant { name, data, span })
    }

    // `in` branches

    /// `in` where branches are not allowed.
    fn lost_branch<T>(&self) -> Parsed<T> {
        let message = "`in` branches are only allowed in `case` and right after the `def` header, \
                       write `case` here";
        fail(self.span(), message)
    }

    /// Branches directly in `def` match its parameters. Their place is the word `def` itself.
    fn def_branches(&mut self, word: Span, params: &[Param]) -> Parsed<Expr> {
        let count = params.iter().filter(|param| !param.block).count();
        if count == 0 {
            let message = "there are no parameters, `in` branches have nothing to match";
            return fail(self.span(), message);
        }
        let branches = self.branches(Some(count))?;
        let value = None;
        Ok(Expr {
            kind: ExprKind::Case { value, branches },
            span: word,
        })
    }

    // Separate from `primary`, so that nested parentheses take less stack.
    fn case(&mut self) -> Parsed<Expr> {
        let word = self.bump_span();
        if self.at_newline() || self.peek().is_none() {
            return self.expected("value after `case`");
        }
        let value = Some(Box::new(self.value()?));
        if self.at_op(Op::Comma) {
            return fail(self.span(), "`case` can only have one value");
        }
        self.newline_after_header()?;
        self.skip_newlines();
        if self.peek().is_some() && !self.at_keyword(Keyword::In) {
            if self.at_name("when") {
                return self.ruby_word(self.span());
            }
            return self.expected("`in` branch");
        }
        let branches = self.with_do(true, |p| p.branches(None))?;
        self.close(word)?;
        Ok(self.expr(word.start, ExprKind::Case { value, branches }))
    }

    /// Branches up to `end`. `params` is the number of parameters of `def`, `case` has none.
    fn branches(&mut self, params: Option<usize>) -> Parsed<Vec<Branch>> {
        let mut branches = Vec::new();
        while self.at_keyword(Keyword::In) {
            branches.push(self.branch(params)?);
        }
        if self.at_keyword(Keyword::Else) {
            return fail(
                self.span(),
                "there is no `else` here, write `in _` for all other values",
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
                let message = "`case` has one value, so a branch has one pattern too";
                return fail(self.span(), message);
            }
            self.pos += 1;
            self.skip_newlines();
        }
        if let Some(count) = params
            && count != patterns.len()
        {
            let message = format!(
                "a branch needs one pattern for each parameter: parameters: {count}, patterns: {}",
                patterns.len()
            );
            return fail(self.span_from(start), message);
        }
        let visible = self.locals.len();
        self.locals.extend(names);
        let condition = match self.condition_word() {
            Some(word) => {
                self.pos += 1;
                Some(self.with_do(true, |parser| parser.condition_after(word))?)
            }
            None => None,
        };
        if !self.eat_keyword(Keyword::Then) && !self.at_newline() {
            return self.expected("`then` or new line");
        }
        let word = "the `in` branch";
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

    /// A pattern, also several joined with `|`. `names` are the names that this branch already
    /// has.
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
                    "a pattern with `|` cannot have new names: `{name}` would not always exist. \
                     Write `_` or separate `in` branches"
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

    /// A pattern without `|`.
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
            Some(TokenKind::Const(_) | TokenKind::Op(Op::ColonColon)) => {
                self.struct_pattern(names)?
            }
            Some(TokenKind::Str { tag: None, parts }) => {
                if parts.iter().any(|part| matches!(part, StrPart::Code(_))) {
                    return fail(self.span(), "a string after `in` cannot have `#{}`");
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
                return self.unsupported("unpacking arrays in an `in` branch");
            }
            Some(TokenKind::Op(Op::LParen)) => {
                return self.unsupported("unpacking tuples in an `in` branch");
            }
            Some(TokenKind::Op(Op::Range | Op::RangeExclusive)) => self.range_pattern(None)?,
            _ => return self.expected("pattern: value, name or `_`"),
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

    /// `3..9`, we are at `..`. `first` is what comes before it, and its place.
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

    /// `_`, `name` or `name : Dog`
    fn name_pattern(&mut self, name: String, names: &mut Vec<String>) -> Parsed<PatternKind> {
        let span = self.bump_span();
        let name = if name == "_" {
            None
        } else {
            self.branch_name(&name, span, names)?;
            self.bind(&name, span)?;
            Some(name)
        };
        if self.at_op(Op::Colon) {
            if !self.space_before() {
                let name = self.text(span);
                let message = format!("a space is needed before the type: `{name} : Dog`");
                return fail(self.span(), message);
            }
            self.pos += 1;
            let path = self.type_path("class name")?;
            return Ok(PatternKind::Class { name, path });
        }
        Ok(name.map_or(PatternKind::Any, PatternKind::Name))
    }

    /// A new variable of the branch. A name from outside can be taken, a field and a repeat cannot.
    fn branch_name(&self, name: &str, span: Span, names: &mut Vec<String>) -> Parsed<()> {
        if name.ends_with(['?', '!']) {
            return fail(span, "a variable name cannot have `?` or `!`");
        }
        self.not_a_field(name, span, "the variable")?;
        if names.iter().any(|known| known == name) {
            return fail(span, format!("`{name}` is already used in this branch"));
        }
        names.push(name.to_string());
        Ok(())
    }

    /// Patterns in parentheses after `:paid`, if there are parentheses.
    fn data_patterns(&mut self, name: &str, names: &mut Vec<String>) -> Parsed<Vec<Pattern>> {
        let mut data = Vec::new();
        if !self.at_op(Op::LParen) || self.space_before() {
            return Ok(data);
        }
        let start = self.bump_span().start;
        self.skip_newlines();
        while !self.eat_op(Op::RParen) {
            if self.at_label() {
                let message = "variant data goes in order, names are not written here";
                return fail(self.span(), message);
            }
            data.push(self.pattern(names)?);
            self.comma_or(Op::RParen)?;
        }
        if data.is_empty() {
            let message = format!("write a variant without data without parentheses: `:{name}`");
            return fail(self.span_from(start), message);
        }
        Ok(data)
    }

    /// A name and `:` right after it.
    fn at_label(&self) -> bool {
        let next = self.tokens.get(self.pos + 1);
        matches!(self.peek(), Some(TokenKind::Name(_)))
            && next.is_some_and(|t| t.kind == TokenKind::Op(Op::Colon) && !t.space_before)
    }

    /// `Point(x: 0, y:)`
    fn struct_pattern(&mut self, names: &mut Vec<String>) -> Parsed<PatternKind> {
        let path = self.type_path("struct name")?;
        let name = self.text(path.span).to_string();
        if self.at_op(Op::Dot) {
            let from = self
                .tokens
                .get(self.pos + 1)
                .map_or(self.end, |t| t.span.start);
            self.pos += 1;
            self.name("a name is needed after the dot")?;
            let mut end = self.tokens[self.pos - 1].span.end;
            if self.at_op(Op::LParen) && !self.space_before() {
                end = self.closing_bracket();
            }
            let pattern = self.text(Span { start: from, end });
            let message =
                format!("the name of the `enum` is not written in a branch: `:{pattern}`");
            return fail(Span { end, ..path.span }, message);
        }
        if !self.at_op(Op::LParen) || self.space_before() {
            return Ok(PatternKind::Const(path));
        }
        let open = self.bump_span().start;
        let mut fields: Vec<FieldPattern> = Vec::new();
        self.skip_newlines();
        while !self.eat_op(Op::RParen) {
            let name_span = self.span();
            let is_named = |field: &FieldPattern| field.is_named;
            if !self.at_label() || !fields.iter().all(is_named) {
                if !fields.is_empty() {
                    let message = format!(
                        "fields need names: `{name}(x: ...)`. Only a struct of one value takes a \
                         pattern without a name, and only one: `{name}(n)`"
                    );
                    return fail(name_span, message);
                }
                let pattern = self.pattern(names)?;
                fields.push(FieldPattern {
                    name: VALUE.into(),
                    name_span: pattern.span,
                    is_named: false,
                    pattern,
                });
                self.comma_or(Op::RParen)?;
                continue;
            }
            let field = self.name("a field name is needed")?;
            if fields.iter().any(|known| known.name == field) {
                return fail(
                    name_span,
                    format!("field `{field}` is already used in this branch"),
                );
            }
            self.pos += 1;
            let short = matches!(
                self.peek(),
                None | Some(TokenKind::Newline | TokenKind::Op(Op::Comma | Op::RParen))
            );
            let pattern = if short {
                self.branch_name(&field, name_span, names)?;
                self.bind_short(&field, name_span)?;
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
                is_named: true,
                pattern,
            });
            self.comma_or(Op::RParen)?;
        }
        if fields.is_empty() {
            let message = format!("name at least one field: `{name}(x: ...)`");
            return fail(self.span_from(open), message);
        }
        Ok(PatternKind::Struct { path, fields })
    }

    /// The start of a path. `::Http` looks from the top: such a path has an empty name first. Nobody
    /// can take the name of a built-in type, so `::Int` is just `Int`.
    fn path_start(&mut self) -> Parsed<Vec<String>> {
        if !self.at_op(Op::ColonColon) {
            return Ok(Vec::new());
        }
        self.pos += 1;
        match self.peek() {
            Some(TokenKind::Const(name)) if BUILTIN_TYPES.contains(&name.as_str()) => {
                Ok(Vec::new())
            }
            Some(TokenKind::Const(_)) => Ok(vec![String::new()]),
            Some(TokenKind::Name(_)) => fail(self.span(), ONLY_CAPITAL),
            _ => self.expected("name with a capital letter"),
        }
    }

    /// `::Http` in an expression, we are at `::`.
    fn root_name(&mut self, start: usize) -> Parsed<Expr> {
        if self.path_start()?.is_empty() {
            return self.primary();
        }
        if let Some(TokenKind::Const(name)) = self.peek() {
            let name = name.clone();
            if let Some(found) = self.rooted_top(start, name) {
                return Ok(found);
            }
        }
        let scope = Expr {
            kind: ExprKind::Const(String::new()),
            span: Span { start, end: start },
        };
        self.pos -= 1;
        self.path(start, scope)
    }

    /// A name that starts with a capital letter, `::` is allowed.
    fn type_path(&mut self, what: &str) -> Parsed<TypePath> {
        let start = self.start();
        let mut path = self.path_start()?;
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
        let path = self.rooted(start, path);
        Ok(TypePath {
            path,
            span: self.span_from(start),
        })
    }

    /// Where the bracket we are at ends. If it is not closed, then the bracket itself.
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
            format!("`{word}` inside other code is not allowed"),
        )
    }

    /// Names of the fields in the whole class body that starts here: lines `name : Type`.
    /// They are needed in advance, a method can be above a field.
    fn find_fields(&self) -> Vec<String> {
        let mut names = Vec::new();
        // How many brackets and bodies with `end` are open.
        let mut open = 0_usize;
        let mut line_start = true;
        // Inside the value of a field, after `=`.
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
                    } else if self.is_error(i) || self.is_actor(i) || self.single(i).is_some() {
                        open += 1;
                    } else if mark(name).is_some() || name == "lazy" || self.at_key(i) {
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

    /// Whether the value goes on on a new line if the old one ended with this token.
    fn goes_on(&self, last: usize) -> bool {
        let token = &self.tokens[last];
        match token.kind {
            TokenKind::Op(Op::Question | Op::Colon) => token.space_before,
            TokenKind::Op(op) => op == Op::Tilde || binary_power(op).is_some(),
            _ => false,
        }
    }

    /// Whether this word needs its own `end`. `if` and `unless` at the end of a statement do
    /// not.
    fn opens_body(&self, at: usize, word: Keyword) -> bool {
        match word {
            Keyword::Struct => !self.is_one_line(at),
            // `abstract def` and `rust def` have no body.
            Keyword::Def => {
                let before = at.checked_sub(1).map(|before| &self.tokens[before].kind);
                !matches!(before, Some(TokenKind::Name(word)) if is_without_body(word))
            }
            Keyword::Class
            | Keyword::Enum
            | Keyword::Module
            | Keyword::Mixin
            | Keyword::Macro
            | Keyword::While
            | Keyword::For
            | Keyword::Case
            | Keyword::Do
            | Keyword::Begin => true,
            Keyword::If | Keyword::Unless => match self.tokens[at - 1].kind {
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

    /// A field or a method together with its modifier, a constant or a type.
    fn member(&mut self, class: &mut Class) -> Parsed<()> {
        self.no_rust()?;
        if class.kind == ClassKind::Error {
            return self.error_member(class);
        }
        self.decorated()?;
        self.no_public()?;
        self.no_rust()?;
        self.internal(!class.privates.is_empty())?;
        let mark = self.mark();
        if let Some((kind, first)) = mark {
            if self.mark().is_some() {
                let second = self.tokens[self.pos - 1].span;
                let message = format!("there is already a modifier: `{}`", self.text(first));
                return fail(second, message);
            }
            if self.peek().is_none() || self.at_newline() || self.at_keyword(Keyword::End) {
                if kind == Mark::Private {
                    class.privates.push(first);
                    return Ok(());
                }
                return fail(
                    first,
                    "a field is needed after `writable`, for example `writable name : String`",
                );
            }
            if let Some(TokenKind::Symbol(name)) = self.peek() {
                let message = format!(
                    "a name is not written after `{}`: put it right before `def {name}` or the \
                     field",
                    self.text(first)
                );
                return fail(self.span(), message);
            }
        }
        if class.kind == ClassKind::Actor
            && let Some((Mark::Writable, span)) = mark
        {
            let message = "a field of an actor cannot be `writable`: from outside there are only \
                           methods";
            return fail(span, message);
        }
        if self.at_key(self.pos) {
            self.no_mark(mark, "`key`")?;
            return self.key(class);
        }
        if self.at_idle_stop() {
            self.no_mark(mark, "`idle_stop`")?;
            return self.idle_stop(class);
        }
        if class.kind == ClassKind::Mixin && self.at_abstract() {
            return self.abstract_method(mark, class);
        }
        if class.kind == ClassKind::Mixin && self.at_name("let") && self.at_let() {
            self.no_mark(mark, "`let`")?;
            let mut known = class.lets.iter().map(|one| one.name.clone()).collect();
            let value = self.let_value(&mut known)?;
            self.locals.clear();
            self.gone.clear();
            class.lets.push(value);
            return Ok(());
        }
        if class.kind == ClassKind::Struct
            && matches!(self.peek(), Some(TokenKind::Name(word)) if word == "lazy")
            && self.reject_declaration().is_err()
        {
            return fail(self.span(), "`struct` cannot have `lazy`");
        }
        if class.kind == ClassKind::Mixin
            && let Some(secret) = self.secret()
        {
            self.no_mark(mark, "`secret`")?;
            let above = class.privates.last().map(|span| (Mark::Private, *span));
            self.field_member(above, false, class)?;
            let field = class.fields.last_mut().expect("it was just added");
            field.secret = Some(secret);
            return self.setting(field);
        }
        if self.timer_member(mark, class)? {
            return Ok(());
        }
        let lazy = class.kind != ClassKind::Struct && self.lazy_mark(mark)?;
        self.reject_declaration()?;
        if self.at_config() {
            let message = "`config` is only allowed directly in a file and in a module";
            return fail(self.span(), message);
        }
        match self.peek() {
            Some(TokenKind::Keyword(Keyword::Def)) => {
                if let Some((Mark::Writable, span)) = mark {
                    return fail(span, "`writable` is only allowed on a field");
                }
                let word = self.span();
                let (on_class, def, span) = self.method(false)?;
                if on_class && class.kind == ClassKind::Mixin {
                    return fail(word, format!("a mixin cannot have `def self.`: {IN_MIXIN}"));
                }
                let above = class.privates.last().filter(|_| !on_class);
                class.methods.push(Method {
                    private: mark.map(|(_, span)| span).or(above.copied()),
                    on_class,
                    is_abstract: false,
                    def,
                    span,
                });
                Ok(())
            }
            Some(TokenKind::Keyword(Keyword::Include)) => {
                self.no_mark(mark, "`include`")?;
                if class.kind == ClassKind::Actor {
                    return self.unsupported("`include` in an actor");
                }
                let include = self.include()?;
                class.includes.push(include);
                Ok(())
            }
            Some(TokenKind::Keyword(Keyword::Mixin)) => fail(
                self.span(),
                "a mixin is only allowed directly in a file and in a module",
            ),
            Some(TokenKind::Keyword(Keyword::Module)) => fail(
                self.span(),
                "a module is only allowed directly in a file and in another module",
            ),
            _ if class.kind == ClassKind::Mixin
                && (self.at_type_declaration() || self.at_constant()) =>
            {
                self.not_a_member(class.kind)
            }
            _ if self.at_type_declaration() => {
                self.unmarked(mark)?;
                self.enter()?;
                class.items.push(self.type_declaration()?);
                self.depth -= 1;
                Ok(())
            }
            Some(TokenKind::Keyword(Keyword::Macro)) => {
                if class.kind != ClassKind::Mixin {
                    return self.no_macro_here();
                }
                self.no_mark(mark, "`macro`")?;
                self.enter()?;
                class.items.push(self.macro_line()?);
                self.depth -= 1;
                Ok(())
            }
            _ if mark.is_none() && !lazy && self.at_macro_line() => {
                class.items.push(self.macro_body_line()?);
                Ok(())
            }
            _ if self.at_contract("invariant") => {
                if lazy {
                    let word = self.tokens[self.pos - 1].span;
                    return fail(word, "`lazy` is only allowed on a field");
                }
                self.no_mark(mark, "`invariant`")?;
                self.invariant(class)
            }
            _ if self.at_constant() => {
                self.unmarked(mark)?;
                class.items.push(self.assignment()?);
                Ok(())
            }
            _ => {
                let above = class.privates.last().map(|span| (Mark::Private, *span));
                if let (Some(_), Some((Mark::Writable, span))) = (above, mark) {
                    let message = "the field is already `private`: there is a separate `private` \
                                   line above. For `writable` move the field above it";
                    return fail(span, message);
                }
                self.field_member(mark.or(above), lazy, class)
            }
        }
    }

    /// Whether `abstract def` is here. In other places `abstract` is an ordinary name.
    fn at_abstract(&self) -> bool {
        let next = self.tokens.get(self.pos + 1);
        matches!(self.peek(), Some(TokenKind::Name(word)) if word == "abstract")
            && next.is_some_and(|t| t.kind == TokenKind::Keyword(Keyword::Def))
    }

    /// `abstract def area : Int`
    fn abstract_method(&mut self, mark: Option<(Mark, Span)>, class: &mut Class) -> Parsed<()> {
        match mark {
            Some((Mark::Private, span)) => {
                let message = "`abstract def` cannot be `private`: the type gives this method, and \
                               the mixin must see it";
                return fail(span, message);
            }
            Some((Mark::Writable, span)) => {
                return fail(span, "`writable` is only allowed on a field");
            }
            None => {}
        }
        if !class.privates.is_empty() {
            let message = "`abstract def` cannot be `private`, and there is a separate `private` \
                           line above. Move it above that line";
            return fail(self.span(), message);
        }
        self.pos += 1;
        let word = self.span();
        let (on_class, def, span) = self.method(true)?;
        if on_class {
            return fail(word, format!("a mixin cannot have `def self.`: {IN_MIXIN}"));
        }
        class.methods.push(Method {
            private: None,
            on_class,
            is_abstract: true,
            def,
            span,
        });
        Ok(())
    }

    /// `include Shop::Named`
    fn include(&mut self) -> Parsed<Include> {
        let include = self.one_include()?;
        if self.at_op(Op::Comma) {
            let message = "one `include` takes one mixin, write the next one on its own line";
            return fail(self.span(), message);
        }
        Ok(include)
    }

    fn one_include(&mut self) -> Parsed<Include> {
        self.pos += 1;
        let mixin = self.declared_path(
            "mixin name",
            "the name of a mixin starts with a capital letter: `include Named`",
        )?;
        let args = if self.at_op(Op::LParen) {
            self.type_list()?
        } else {
            Vec::new()
        };
        Ok(Include { mixin, args })
    }

    /// `what` cannot have a modifier before it.
    fn no_mark(&self, mark: Option<(Mark, Span)>, what: &str) -> Parsed<()> {
        match mark {
            None => Ok(()),
            Some((_, span)) => {
                let word = self.text(span);
                fail(span, format!("`{word}` is not written before {what}"))
            }
        }
    }

    /// `public` and `protected` from Ruby. A field can have such a name: `public : Bool`.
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
        let message =
            format!("there is no `{word}` keyword. Everything above the `private` line is open");
        fail(self.span(), message)
    }

    /// `error` can only have fields without modifiers.
    fn error_member(&mut self, class: &mut Class) -> Parsed<()> {
        if let Some((_, span)) = self.mark() {
            let word = self.text(span);
            let message = format!(
                "`error` fields cannot have `{word}`: everyone sees them and they cannot be changed"
            );
            return fail(span, message);
        }
        if self.at_lazy() {
            let message = "`error` fields cannot have `lazy`: values are given in `new`";
            return fail(self.span(), message);
        }
        if self.at_keyword(Keyword::Include) {
            return fail(self.span(), NO_INCLUDE);
        }
        if self.at_contract("invariant") {
            return fail(self.span(), contracts::NO_INVARIANT);
        }
        self.field_member(None, false, class)
    }

    /// Whether the `lazy` modifier is here. A field can have such a name too: `lazy : Bool`.
    fn at_lazy(&self) -> bool {
        matches!(self.peek(), Some(TokenKind::Name(word)) if word == "lazy")
            && !self.next_is(Op::Colon)
            && !self.next_is(Op::Assign)
    }

    /// Reads `lazy` before a field, if it is there. `before` is the modifier before it.
    fn lazy_mark(&mut self, before: Option<(Mark, Span)>) -> Parsed<bool> {
        const ONLY_READ: &str =
            "`lazy` cannot be `writable`: such a field is only read from outside";
        if !self.at_lazy() {
            return Ok(false);
        }
        if let Some((Mark::Writable, _)) = before {
            return fail(self.span(), ONLY_READ);
        }
        let word = self.bump_span();
        if self.peek().is_none() || self.at_newline() || self.at_keyword(Keyword::End) {
            let message = "a field with a value is needed after `lazy`: `lazy total : Int = 5`";
            return fail(word, message);
        }
        match self.mark() {
            Some((Mark::Writable, span)) => return fail(span, ONLY_READ),
            Some((Mark::Private, span)) => {
                let message = "`private` comes first: `private lazy total : Int = 5`";
                return fail(span, message);
            }
            None => {}
        }
        if self.at_lazy() {
            return fail(self.span(), "there is already a modifier: `lazy`");
        }
        let keyword = matches!(self.peek(), Some(TokenKind::Keyword(_)));
        if (keyword && !self.next_is(Op::Colon)) || self.at_type_declaration() || self.at_constant()
        {
            return fail(word, "`lazy` is only allowed on a field");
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
                self.needs_parens()?;
                if class.is_wrapper && (self.next_is(Op::Colon) || self.next_is(Op::Assign)) {
                    return self.no_more_fields(class);
                }
                let mut field = self.field(mark, lazy, class.kind)?;
                if class.kind == ClassKind::Mixin && !lazy {
                    self.setting(&mut field)?;
                }
                if class.fields.iter().any(|known| known.name == field.name) {
                    let start = field.span.start;
                    let end = start + field.name.len();
                    let message = format!("field `{}` already exists", field.name);
                    return fail(Span { start, end }, message);
                }
                class.fields.push(field);
                Ok(())
            }
            Some(TokenKind::Keyword(word)) if self.next_is(Op::Colon) => {
                let message = format!(
                    "`{}` is a keyword, choose another name for the field",
                    word.text()
                );
                fail(self.span(), message)
            }
            _ => self.not_a_member(class.kind),
        }
    }

    /// A constant and a type cannot have a modifier before them.
    fn unmarked(&self, mark: Option<(Mark, Span)>) -> Parsed<()> {
        match mark {
            None => Ok(()),
            Some((Mark::Private, span)) => {
                fail(span, "`private` is only allowed on a field and `def`")
            }
            Some((Mark::Writable, span)) => fail(span, "`writable` is only allowed on a field"),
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
                "directly in a class there can only be fields, `def`, `include`, constants, classes, structs, actors, `enum`, `error` and `type`"
            }
            ClassKind::Struct => {
                "directly in a struct there can only be fields, `def`, `include`, constants, classes, structs, actors, `enum`, `error` and `type`"
            }
            ClassKind::Error => "`error` can only have fields, for example `id : Int`",
            ClassKind::Mixin => IN_MIXIN,
            ClassKind::Actor => {
                "directly in an actor there can only be fields, `def`, constants, classes, structs, actors, `enum`, `error` and `type`"
            }
        };
        fail(self.span(), message)
    }

    /// `private` or `writable`. A field can have such a name too: `writable : Bool`.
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
        let name = self.name("a field name is needed")?;
        if name.ends_with(['?', '!']) {
            return fail(name_span, "a field name cannot have `?` or `!`");
        }
        self.not_a_macro(&name, name_span, "the field")?;
        let colon = self.span();
        let spaced = self.space_before();
        if !self.eat_op(Op::Colon) {
            let word = if lazy { "lazy " } else { "" };
            let message = format!("a field needs a type, for example `{word}{name} : Int = 0`");
            return fail(name_span, message);
        }
        let ty_start = self.start();
        let ty = self.ty()?;
        if !spaced {
            let ty = self.text(self.span_from(ty_start));
            let message = format!("a space is needed before the type: `{name} : {ty}`");
            return fail(colon, message);
        }
        let default = if self.eat_op(Op::Assign) {
            self.skip_newlines();
            let value = self.value()?;
            let lead = self.text(Span {
                start: name_span.start,
                end: value.span.start,
            });
            self.no_loose_tuple(lead, value.span.start)?;
            Some(value)
        } else if lazy {
            let ty = self.text(self.span_from(ty_start));
            let message = format!("a `lazy` field needs a value: `lazy {name} : {ty} = ...`");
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
            env: None,
            secret: None,
            span: self.span_from(name_span.start),
        })
    }

    fn is_field(&self, name: &str) -> bool {
        let fields = self.class_fields.iter().flatten();
        fields.into_iter().any(|field| field == name)
    }

    /// The name of a field of the own class is taken: `what` cannot be called that.
    fn not_a_field(&self, name: &str, span: Span, what: &str) -> Parsed<()> {
        if name != "_" && self.is_field(name) {
            return fail(
                span,
                format!("`{name}` is a field, choose another name for {what}"),
            );
        }
        if self.is_let(name) {
            return fail(
                span,
                format!("`{name}` is a `let`, choose another name for {what}"),
            );
        }
        Ok(())
    }

    /// A variable never has the name of a field, so `name` is a parameter of the method.
    fn not_a_field_param(&self, name: &str, span: Span) -> Parsed<()> {
        if !self.is_field(name) {
            return Ok(());
        }
        let advice = if self.on_class {
            "Create a variable with another name".to_string()
        } else {
            format!("Write the field as `self.{name}`")
        };
        let message = format!("`{name}` is a parameter here, it cannot be changed. {advice}");
        fail(span, message)
    }

    fn params(&mut self) -> Parsed<Vec<Param>> {
        self.pos += 1;
        let mut params: Vec<Param> = Vec::new();
        self.skip_newlines();
        while !self.eat_op(Op::RParen) {
            let start = self.start();
            if params.last().is_some_and(|p| p.block) {
                return fail(self.span(), "the parameter with `&` must be last");
            }
            let block = self.eat_op(Op::Amp);
            let rest = !block && self.rest_mark(&params)?;
            self.no_group_param()?;
            let name_span = self.span();
            let name = self.name("a parameter name is needed")?;
            no_bang(&name, name_span, "a parameter")?;
            if name != "_" && self.locals.contains(&name) {
                let span = self.span_from(start);
                return fail(span, format!("parameter `{name}` already exists"));
            }
            self.not_a_macro(&name, name_span, "the parameter")?;
            self.not_debugger(&name, name_span, "the parameter")?;
            let colon = self.eat_op(Op::Colon);
            let borrow_span = self.span();
            let (borrow, ty) = if !colon {
                (None, None)
            } else if block || rest || !self.at_name("borrow") {
                (None, Some(self.ty()?))
            } else {
                let (borrow, ty) = self.borrowed_type()?;
                (Some(borrow), Some(ty))
            };
            if rest && self.at_op(Op::Assign) {
                let message = format!(
                    "`*{name}` cannot have a default value: without arguments it is an empty array"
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
                borrow,
                borrow_span,
                ty,
                default,
                span: self.span_from(start),
            });
            self.comma_or(Op::RParen)?;
        }
        Ok(params)
    }

    /// Reads `*` before the name of a parameter, if it is there.
    fn rest_mark(&mut self, params: &[Param]) -> Parsed<bool> {
        if !self.at_op(Op::Star) {
            return Ok(false);
        }
        if let Some(known) = params.iter().find(|param| param.rest) {
            let message = format!("a parameter with `*` already exists: `*{}`", known.name);
            return fail(self.span(), message);
        }
        self.pos += 1;
        Ok(true)
    }

    /// `*` before a name where it means nothing. `owner` is whose parameter it is.
    fn no_rest_mark(&self, owner: &str) -> Parsed<()> {
        if self.at_op(Op::Star) {
            let message =
                format!("`*` is only allowed on a parameter of `def`, {owner} cannot have it");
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
            // After a comma the next parameter can come: `f : Int -> A raises B, x : Int`.
            let more = self.tokens[self.pos..]
                .iter()
                .skip(1)
                .find(|t| t.kind != TokenKind::Newline)
                .is_some_and(|t| {
                    matches!(t.kind, TokenKind::Const(_) | TokenKind::Op(Op::ColonColon))
                });
            if !(more && self.eat_op(Op::Comma)) {
                return Ok(errors);
            }
            self.skip_newlines();
        }
    }

    fn forall(&mut self) -> Parsed<Vec<TypeParam>> {
        let mut names = Vec::new();
        if !self.eat_word("forall") {
            return Ok(names);
        }
        loop {
            let Some(TokenKind::Const(name)) = self.peek() else {
                return self.expected("type name");
            };
            names.push(TypeParam {
                name: name.clone(),
                span: self.span(),
            });
            self.pos += 1;
            if !self.eat_op(Op::Comma) {
                return Ok(names);
            }
            self.skip_newlines();
        }
    }

    // Types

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

    /// `borrow Array(T)` and `borrow mut Array(T)` of a parameter. A name can be a `struct` or
    /// something else: only the check of types knows this.
    fn borrowed_type(&mut self) -> Parsed<(Borrow, Type)> {
        self.pos += 1;
        let borrow = if self.eat_word("mut") {
            Borrow::Mut
        } else {
            Borrow::Read
        };
        let ty = self.ty()?;
        let is_right = match &ty.kind {
            TypeKind::Named { path, args } => match path.as_slice() {
                [name] => match name.as_str() {
                    "Array" | "Set" => args.len() == 1,
                    "Hash" => args.len() == 2,
                    "Int" | "Float" | "Bool" | "String" | "Symbol" | "Range" => false,
                    _ => true,
                },
                _ => true,
            },
            _ => false,
        };
        if !is_right {
            return fail(ty.span, no_borrow(self.text(ty.span)));
        }
        Ok((borrow, ty))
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
            return match word.as_str() {
                "move" => self.unsupported("`move`"),
                "mut" => fail(
                    self.span(),
                    "`mut` is only allowed after `borrow`: `borrow mut`",
                ),
                _ => fail(
                    self.span(),
                    "`borrow` is only allowed on an ordinary parameter of `def`: \
                     `def sum(items : borrow Array(Int))`",
                ),
            };
        }
        let mut path = self.path_start()?;
        loop {
            let Some(TokenKind::Const(name)) = self.peek() else {
                return self.expected("type");
            };
            path.push(name.clone());
            self.pos += 1;
            if !self.eat_op(Op::ColonColon) {
                break;
            }
        }
        let path = self.rooted(start, path);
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
            named: None,
        }
    }

    // Expressions, from weak operators to strong ones

    /// An expression that can start with a call without parentheses.
    fn value(&mut self) -> Parsed<Expr> {
        let start = self.start();
        let outer = self.command_at.replace(self.pos);
        let value = self.open_range()?;
        self.command_at = outer;
        if !self.eat_keyword(Keyword::Rescue) {
            return Ok(value);
        }
        let fallback = Box::new(self.arg_value()?);
        let value = Box::new(value);
        Ok(self.expr(start, ExprKind::Rescue { value, fallback }))
    }

    /// An argument: a call without parentheses is not allowed inside it.
    fn arg_value(&mut self) -> Parsed<Expr> {
        let outer = self.command_at.take();
        let value = self.open_range()?;
        self.command_at = outer;
        Ok(value)
    }

    /// The same as `range`, but a range can have no start: `..5`.
    fn open_range(&mut self) -> Parsed<Expr> {
        if self.at_range() {
            return self.range_to();
        }
        self.range()
    }

    /// A range, `?:` or something that binds tighter.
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

    // These functions are separate from `range`, so that nested expressions take less stack.

    fn at_range(&self) -> bool {
        self.at_op(Op::Range) || self.at_op(Op::RangeExclusive)
    }

    /// `start..end`, the start is already read.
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

    /// `..end`. Goes around `range`, otherwise nested parentheses run out of stack.
    fn range_to(&mut self) -> Parsed<Expr> {
        let exclusive = self.at_op(Op::RangeExclusive);
        let dots = self.bump_span();
        // `1..` at the end of a line is the whole range, but `..` without an end is not allowed.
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
            return fail(self.span(), "two ranges in a row are not allowed");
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

    /// `condition ? yes : no`, the condition is already read.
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

    /// The value after `?` or `:`. A call without parentheses is not allowed in it.
    fn ternary_part(&mut self) -> Parsed<Box<Expr>> {
        self.skip_newlines();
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

    /// Whether the `:` of `?:` is here. `question` is the place of `?`.
    fn ternary_colon(&self, question: Span) -> Parsed<()> {
        self.no_word_after_value()?;
        match self.peek() {
            Some(TokenKind::Op(Op::Colon)) => self.spaces_around(),
            Some(TokenKind::Symbol(_)) => fail(self.span(), SPACES),
            Some(TokenKind::Newline) => {
                let next = self.tokens.get(self.after_newlines());
                match next.map(|t| &t.kind) {
                    Some(TokenKind::Op(Op::Colon) | TokenKind::Symbol(_)) => {
                        let message = "the line has already ended, put `:` at the end of the \
                                       previous line: `a ? b :`";
                        fail(next.expect("there is a token").span, message)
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

    /// An error if there is no space on one of the sides of this sign.
    fn spaces_around(&self) -> Parsed<()> {
        if self.space_before() && self.space_after() {
            return Ok(());
        }
        fail(self.span(), SPACES)
    }

    /// `:` after a value that started at the token `first`. If the `?` of `?:` was read as a part
    /// of a name or as `?.`, we say so. Otherwise whoever read the value deals with `:`.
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
                    let message = "`?.` is a call with a check for `nil`, and in `a ? b : c` \
                                   spaces are needed around `?`";
                    return fail(self.tokens[at].span, message);
                }
                TokenKind::Name(_)
                    if open == 0
                        && self.is_question_name(at)
                        && (next.space_before && starts_argument(&next.kind)
                            || self.is_tight_value(at + 1)) =>
                {
                    return self.name_with_question(at);
                }
                _ => {}
            }
        }
        Ok(value)
    }

    /// What can stand right after `x?` and still be read as its continuation: `x?(1)`, `x?[1]`,
    /// `x?-1` or `:` in `x?:a : :b`.
    fn is_tight_value(&self, at: usize) -> bool {
        let next = self.tokens.get(at + 1);
        let tight = next.is_some_and(|t| !t.space_before && t.kind != TokenKind::Newline);
        match self.tokens[at].kind {
            TokenKind::Op(Op::LParen) => true,
            TokenKind::Op(Op::LBracket) => !self.tokens[at].space_before,
            TokenKind::Op(Op::Minus) => !self.tokens[at].space_before && tight,
            TokenKind::Op(Op::Colon) => {
                let second = self.tokens.get(at + 2);
                !self.tokens[at].space_before
                    && tight
                    && second.is_some_and(|t| t.space_before && t.kind == TokenKind::Op(Op::Colon))
            }
            _ => false,
        }
    }

    fn is_question_name(&self, at: usize) -> bool {
        matches!(&self.tokens[at].kind, TokenKind::Name(name) if name.ends_with('?'))
    }

    /// `ready? 1 : 2`: the `?` sign belongs to the name.
    fn name_with_question<T>(&self, at: usize) -> Parsed<T> {
        let span = self.tokens[at].span;
        let name = self.text(span);
        let short = name.trim_end_matches('?');
        let message = format!(
            "`{name}` is a name together with `?`, and in `a ? b : c` the `?` sign is separate, \
             with spaces. If the condition is `{name}`, write `{name} ? b : c`, and if it is \
             `{short}`, then `{short} ? b : c`"
        );
        fail(span, message)
    }

    /// Whether we are in a part of `?:` and not in brackets inside it.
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

    /// Whether there is a `:` with a space before it further in this line and in these brackets.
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

    /// Operators with a strength of at least `min`.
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
            let right = Box::new(self.binary(power + 1)?);
            left = self.join(op, left, right);
        }
        fail(self.span(), "expression is too long")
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

    /// A minus right before a number.
    fn at_negative_number(&self) -> bool {
        self.at_op(Op::Minus)
            && self.tokens.get(self.pos + 1).is_some_and(|t| {
                !t.space_before && matches!(t.kind, TokenKind::Int(_) | TokenKind::Float(_))
            })
    }

    /// Dots, indexes and calls after a value. A chain with `?.` is marked as a whole.
    fn postfix(&mut self) -> Parsed<Expr> {
        let mut safe_chain = false;
        let first = self.pos;
        let start = self.start();
        let mut expr = self.primary()?;
        for _ in 0..MAX_CHAIN {
            match self.link(first, start, expr, &mut safe_chain)? {
                Link::More(longer) => expr = longer,
                Link::Whole(whole) => return Ok(chained(whole, safe_chain)),
            }
        }
        fail(self.span(), "expression is too long")
    }

    /// The next part of a chain. Separate from `postfix`, so that nested expressions take less
    /// stack. `first` is the number of the token where the chain starts.
    fn link(
        &mut self,
        first: usize,
        start: usize,
        expr: Expr,
        safe_chain: &mut bool,
    ) -> Parsed<Link> {
        use Link::{More, Whole};
        // The next line can start with a dot.
        let next = self.after_newlines();
        if matches!(
            self.tokens.get(next).map(|t| &t.kind),
            Some(TokenKind::Op(Op::Dot | Op::SafeDot))
        ) {
            self.pos = next;
        }
        // A name without parentheses can turn out to be a call with arguments.
        let bare = match &expr.kind {
            ExprKind::Name(_) | ExprKind::Call { .. } => {
                matches!(self.tokens[self.pos - 1].kind, TokenKind::Name(_))
            }
            ExprKind::Super { args: None, .. } => matches!(
                self.tokens[self.pos - 1].kind,
                TokenKind::Keyword(Keyword::Super) | TokenKind::Name(_)
            ),
            _ => false,
        };
        let spaced = self.space_before();
        match self.peek() {
            Some(TokenKind::Op(op @ (Op::Dot | Op::SafeDot))) => {
                let safe = *op == Op::SafeDot;
                *safe_chain |= safe;
                self.after_dot(first, start, expr, safe).map(More)
            }
            // `puts ::Http::MAX` is a call.
            Some(TokenKind::Op(Op::ColonColon)) if !(bare && spaced && !self.space_after()) => {
                self.path(start, expr).map(More)
            }
            Some(TokenKind::Op(Op::LBracket)) if !(bare && spaced) => {
                self.index(start, expr).map(More)
            }
            Some(TokenKind::Op(Op::LParen))
                if !spaced && matches!(expr.kind, ExprKind::Const(_) | ExprKind::Path { .. }) =>
            {
                self.applied(start, expr).map(More)
            }
            Some(TokenKind::Op(Op::LBrace)) if matches!(expr.kind, ExprKind::Local(_)) => {
                let name = self.text(expr.span);
                let message = format!("`{name}` is a variable, a block cannot be passed to it");
                fail(self.span(), message)
            }
            Some(TokenKind::Op(Op::LBrace)) if takes_block(&expr.kind) => {
                self.with_block(start, expr).map(More)
            }
            Some(TokenKind::Keyword(Keyword::Do)) if !self.no_do && takes_block(&expr.kind) => {
                self.with_block(start, expr).map(More)
            }
            Some(TokenKind::Op(Op::Minus)) if bare && spaced && !self.space_after() => {
                self.unclear_minus(expr.span).map(Whole)
            }
            // `foo & x` is an operator, and `foo &x` is a call with a lambda.
            Some(TokenKind::Op(Op::Amp)) if self.space_after() => Ok(Whole(expr)),
            Some(kind) if bare && spaced && starts_argument(kind) => {
                self.no_and()?;
                if self.command_at != Some(first) {
                    return self.no_parens(expr.span).map(Whole);
                }
                self.command(start, expr).map(Whole)
            }
            _ => Ok(Whole(expr)),
        }
    }

    /// `target[...]`, separate from `postfix` also because of the stack.
    fn index(&mut self, start: usize, target: Expr) -> Parsed<Expr> {
        // The translation to IR deals with `Hash["a", 1]`.
        let hash = matches!(&target.kind, ExprKind::Const(name) if name == "Hash");
        let args = match self.list(Op::RBracket) {
            Err(_) if hash && self.at_op(Op::FatArrow) => return fail(target.span, NEW_HASH),
            args => args?,
        };
        if hash && args.is_empty() {
            return fail(target.span, NEW_HASH);
        }
        if args.is_empty() {
            return fail(self.span_from(start), "`[]` needs an index");
        }
        let target = Box::new(target);
        Ok(self.expr(start, ExprKind::Index { target, args }))
    }

    /// A call without parentheses where it is not allowed. We are at the first argument.
    fn no_parens(&self, callee: Span) -> Parsed<Expr> {
        // `puts x.abs until x > 3`
        if let Some(TokenKind::Name(name)) = self.peek()
            && name == "until"
            && !self.locals.contains(name)
            && self.value_follows(self.pos + 1)
        {
            return self.ruby_word(self.span());
        }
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
        if name == "borrow" && matches!(self.peek(), Some(TokenKind::Name(_))) {
            return fail(callee, BORROW_IN_A_CALL);
        }
        fail(
            callee,
            format!("parentheses are needed here: `{name}(...)`"),
        )
    }

    // Separate from `postfix`, so that nested expressions take less stack.
    /// The call of a function that a name from a `quote` means, the name is already read.
    fn full_function_call(&mut self, start: usize, name: &str) -> Parsed<Option<Expr>> {
        let span = self.tokens[self.pos - 1].span;
        let Some(module) = self.full_function(name, span) else {
            return Ok(None);
        };
        let args = self.call_args()?.unwrap_or_default();
        let kind = ExprKind::Call {
            receiver: Some(Box::new(module)),
            safe: false,
            name: name.to_string(),
            args: args.list,
            block: args.block,
        };
        Ok(Some(self.expr(start, kind)))
    }

    fn after_dot(
        &mut self,
        first: usize,
        start: usize,
        receiver: Expr,
        safe: bool,
    ) -> Parsed<Expr> {
        self.pos += 1;
        self.skip_newlines();
        if matches!(receiver.kind, ExprKind::Const(_) | ExprKind::Path { .. })
            && let Some(call) = self.full_macro_call(first, &receiver)?
        {
            return Ok(call);
        }
        if let Some(TokenKind::Const(name)) = self.peek()
            && matches!(receiver.kind, ExprKind::Const(_) | ExprKind::Path { .. })
        {
            let scope = self.text(receiver.span);
            let message =
                format!("a name with a capital letter is taken with `::`: `{scope}::{name}`");
            return fail(self.span(), message);
        }
        let name = self.name("a name is needed after the dot")?;
        if let Some(ty) = self.type_arg(&name) {
            return Ok(self.with_type(start, receiver, safe, name, ty));
        }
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

    /// The type in `x.as(Int?)` and `x.to(Array(Int))`, we are at the parenthesis. If it is not one
    /// type or if it is just a name, nothing is read: these are ordinary arguments.
    fn type_arg(&mut self, name: &str) -> Option<Box<Type>> {
        if !matches!(name, "as" | "to") || !self.at_op(Op::LParen) || self.space_before() {
            return None;
        }
        let before = self.position();
        let raises = std::mem::replace(&mut self.lambda_raises, true);
        self.pos += 1;
        self.skip_newlines();
        let ty = self.ty().ok();
        self.skip_newlines();
        let is_whole = self.eat_op(Op::RParen);
        self.lambda_raises = raises;
        let is_name = |ty: &Type| match &ty.kind {
            TypeKind::Named { args, .. } => args.is_empty(),
            kind => *kind == TypeKind::Nil,
        };
        let ty = ty.filter(|ty| is_whole && !is_name(ty));
        if ty.is_none() {
            self.go_back(before);
        }
        ty.map(Box::new)
    }

    /// `x.as(Int?)`
    fn with_type(
        &self,
        start: usize,
        receiver: Expr,
        safe: bool,
        name: String,
        ty: Box<Type>,
    ) -> Expr {
        let value = Expr {
            span: ty.span,
            kind: ExprKind::Type(ty),
        };
        let kind = ExprKind::Call {
            receiver: Some(Box::new(receiver)),
            safe,
            name,
            args: vec![Arg { name: None, value }],
            block: None,
        };
        self.expr(start, kind)
    }

    /// `Stack(Int)`, we are at the parenthesis. A dot must follow.
    fn applied(&mut self, start: usize, name: Expr) -> Parsed<Expr> {
        let open = self.span();
        let text = self.text(name.span).to_string();
        let args = match self.type_list() {
            Ok(args) if !args.is_empty() => args,
            _ => {
                let message = format!(
                    "types are needed in parentheses after `{text}`: `{text}(Int)`. Create an \
                     object like this: `{text}.new(...)`"
                );
                return fail(open, message);
            }
        };
        let Some(path) = meaning::path_of(&name) else {
            let message = "only the name of a module or a class can stand before `::`";
            return fail(name.span, message);
        };
        let ty = self.type_from(start, TypeKind::Named { path, args });
        if !self.at_op(Op::Dot) {
            let ty = self.text(ty.span);
            let message = format!(
                "`{ty}` is a type, not a value. Create an object like this: `{ty}.new(...)`"
            );
            return fail(self.span_from(start), message);
        }
        Ok(self.expr(start, ExprKind::Applied(Box::new(ty))))
    }

    /// `Http::Url`, we are at `::`.
    fn path(&mut self, start: usize, scope: Expr) -> Parsed<Expr> {
        self.pos += 1;
        let name = match self.peek() {
            Some(TokenKind::Const(name)) => name.clone(),
            Some(TokenKind::Name(name)) => {
                let scope = self.text(scope.span);
                let message = format!("a call is written with a dot: `{scope}.{name}`");
                return fail(self.span(), message);
            }
            _ => return self.expected("name with a capital letter"),
        };
        self.pos += 1;
        let scope = Box::new(scope);
        Ok(self.expr(start, ExprKind::Path { scope, name }))
    }

    // Words from Ruby

    fn at_name(&self, name: &str) -> bool {
        matches!(self.peek(), Some(TokenKind::Name(found)) if found == name)
    }

    /// Whether there is a value here after a space, as in `foo 1`.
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

    /// An error with a word that we do not have and its replacement.
    fn ruby_word<T>(&self, word: Span) -> Parsed<T> {
        fail(word, ruby_hint(self.text(word)).unwrap_or_default())
    }

    /// The same where the word looks like a call without parentheses of an own function with that
    /// name.
    fn ruby_call<T>(&self, word: Span) -> Parsed<T> {
        let name = self.text(word);
        let hint = ruby_hint(name).unwrap_or_default();
        fail(
            word,
            format!(
                "{hint}. Call your own function with this name with parentheses: `{name}(...)`"
            ),
        )
    }

    /// `until x`, the word itself is already read. Looking for the name later is too late: the extra
    /// `end` would be found first.
    fn no_until(&self, name: &str) -> Parsed<()> {
        if name == "until" && !self.is_field(name) && self.value_follows(self.pos) {
            return self.ruby_call(self.tokens[self.pos - 1].span);
        }
        Ok(())
    }

    /// `try x` from old code, the word itself is already read. A call `try 5` and a macro with this
    /// name are not allowed either.
    fn no_try(&self, name: &str) -> Parsed<()> {
        let is_old = name == "try"
            && !self.locals.iter().any(|local| local == name)
            && !self.is_field(name)
            && (self.value_follows(self.pos) || self.at_op(Op::At) || self.whole_if_follows());
        if is_old {
            return self.ruby_call(self.tokens[self.pos - 1].span);
        }
        Ok(())
    }

    /// `if a then 1 else 2 end` and not `if` at the end of a line.
    fn whole_if_follows(&self) -> bool {
        let line = self.tokens[self.pos..].iter().map(|token| &token.kind);
        let mut line = line.take_while(|kind| **kind != TokenKind::Newline);
        matches!(
            line.next(),
            Some(TokenKind::Keyword(Keyword::If | Keyword::Unless))
        ) && line.any(|kind| *kind == TokenKind::Keyword(Keyword::Then))
    }

    /// `ready and go`: `and` or `or` between a name and a value.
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

    /// `when 1` at the start of a line directly in the body of a `case` branch.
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

    /// A word from Ruby after a finished expression: an ordinary name cannot be here.
    fn no_word_after_value(&self) -> Parsed<()> {
        match self.peek() {
            Some(TokenKind::Name(name)) if matches!(name.as_str(), "until" | "and" | "or") => {
                self.ruby_word(self.span())
            }
            _ => Ok(()),
        }
    }

    fn unclear_minus(&self, callee: Span) -> Parsed<Expr> {
        let name = self.text(callee);
        if name.ends_with('?') && !self.in_part() && self.colon_ahead() {
            return self.name_with_question(self.pos - 1);
        }
        if ruby_hint(name).is_some() {
            return self.ruby_call(callee);
        }
        let right = self
            .tokens
            .get(self.pos + 1)
            .map_or("1", |t| self.text(t.span));
        fail(
            self.span(),
            format!("unclear minus, write `{name} - {right}` or `{name}(-{right})`"),
        )
    }

    /// A call without parentheses: `puts x, y`.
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
        if let ExprKind::Call {
            receiver: None,
            name,
            ..
        } = &call.kind
        {
            self.note_contract_word(name, start);
            self.note_timer_word(name, start);
        }
        match &mut call.kind {
            ExprKind::Call {
                args: list, block, ..
            } => {
                *list = args.list;
                *block = args.block;
            }
            ExprKind::Super {
                args: list, block, ..
            } => {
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

    /// A name followed by arguments or a block is a call.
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
            _ => return fail(callee.span, "this cannot be called"),
        };
        Ok(Expr {
            kind,
            span: callee.span,
        })
    }

    // Blocks

    /// A call together with the block that starts here.
    fn with_block(&mut self, start: usize, callee: Expr) -> Parsed<Expr> {
        if matches!(callee.kind, ExprKind::Super { args: None, .. }) {
            let word = super_word(&callee.kind);
            let message =
                format!("`{word}` with a block needs parentheses: `{word}(...) {{ ... }}`");
            return fail(self.span(), message);
        }
        let mut call = self.make_call(callee)?;
        let name = match &call.kind {
            ExprKind::Call { name, .. } => name.clone(),
            kind => super_word(kind).to_string(),
        };
        if let ExprKind::Call { block, .. } | ExprKind::Super { block, .. } = &mut call.kind {
            if block.is_some() {
                return fail(self.span(), "this call already has a block");
            }
            let open = self.pos;
            self.macros.loose_block = self.at_keyword(Keyword::Do) && self.takes_loose_block(&name);
            let code = match self.code_block() {
                Err(_) if self.at_hash_arrow(open) => {
                    let message = format!(
                        "`{{` after a call opens a block, put a `Hash` in parentheses: \
                         `{name}({{...}})`"
                    );
                    return fail(self.tokens[open].span, message);
                }
                code => code?,
            };
            *block = Some(BlockArg::Code(Box::new(code)));
        }
        Ok(self.expr(start, call.kind))
    }

    /// Whether we tripped over `=>` in the very first statement of the block opened at `open`.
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

    /// `{ |a, b| ... }` or `do |a, b| ... end`
    fn code_block(&mut self) -> Parsed<CodeBlock> {
        let braces = self.at_op(Op::LBrace);
        let open = self.bump_span();
        let visible = self.locals.len();
        let params = self.block_params()?;
        let body = self.closed_body(open, braces, Around::Block)?;
        self.forget_locals(visible, "the block");
        Ok(CodeBlock {
            params,
            body,
            span: self.span_from(open.start),
        })
    }

    /// Statements and `}` or `end` after them. `open` is `{` or `do`, it is already read.
    fn closed_body(&mut self, open: Span, braces: bool, around: Around) -> Parsed<Body> {
        let visible = self.locals.len();
        self.around.push(around);
        let is_loose = std::mem::take(&mut self.macros.loose_block);
        let mut body = if is_loose {
            self.loose_body()?
        } else {
            self.statements()?
        };
        if !braces {
            let word = if around == Around::Lambda {
                "the lambda"
            } else {
                "the block"
            };
            body = self.guarded(body, visible, word)?;
        }
        self.around.pop();
        if self.at_keyword(Keyword::In) {
            return self.lost_branch();
        }
        if self.at_handler() {
            let word = self.text(self.span());
            let message = format!(
                "`{{ }}` cannot have `{word}`, write `do ... end` or put it inside `begin`"
            );
            return fail(self.span(), message);
        }
        if !braces && !self.at_closing_bracket() {
            self.close(open)?;
        } else if !(braces && self.eat_op(Op::RBrace)) {
            self.note_end();
            let (end, start) = if braces { ("}", "{") } else { ("end", "do") };
            return fail(open, format!("missing `{end}` for `{start}`"));
        }
        Ok(body)
    }

    /// `->(a : Int, b) { ... }` or `->(a : Int, b) do ... end`
    fn lambda(&mut self) -> Parsed<Expr> {
        let arrow = self.bump_span();
        if !self.at_op(Op::LParen) {
            return fail(arrow, "a lambda needs parentheses: `->() { ... }`");
        }
        let visible = self.locals.len();
        let params = self.lambda_params()?;
        let braces = self.at_op(Op::LBrace);
        // `do` is taken even where it cannot be given to a call: it surely belongs to the lambda.
        if !braces && !self.at_keyword(Keyword::Do) {
            return self.expected("lambda body, `{ ... }` or `do ... end`");
        }
        let open = self.bump_span();
        let body = self.stubbed(false, |p| p.closed_body(open, braces, Around::Lambda))?;
        self.forget_locals(visible, "the lambda");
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
            self.no_rest_mark("a lambda")?;
            let name = self.new_param("lambda")?;
            let ty = if self.eat_op(Op::Colon) {
                Some(self.ty()?)
            } else {
                None
            };
            if self.at_op(Op::Assign) {
                let message = "a lambda parameter cannot have a default value";
                return fail(self.span(), message);
            }
            params.push(Param {
                name,
                block: false,
                rest: false,
                borrow: None,
                borrow_span: self.span_from(start),
                ty,
                default: None,
                span: self.span_from(start),
            });
            self.comma_or(Op::RParen)?;
        }
        Ok(params)
    }

    /// `(a, b)` in the parameters of a `def` and a lambda.
    fn no_group_param(&self) -> Parsed<()> {
        if self.at_op(Op::LParen) {
            return self.unsupported("unpacking tuples in the parameters of `def` and a lambda");
        }
        Ok(())
    }

    /// The name of a block or lambda parameter. A name visible around cannot be taken.
    fn new_param(&mut self, owner: &str) -> Parsed<String> {
        let span = self.span();
        let name = self.name("a parameter name is needed")?;
        no_bang(&name, span, "a parameter")?;
        if name != "_" && self.locals.contains(&name) {
            let message =
                format!("`{name}` already exists, choose another name for the {owner} parameter");
            return fail(span, message);
        }
        self.not_a_field(&name, span, &format!("the {owner} parameter"))?;
        self.bind(&name, span)?;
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
            self.no_rest_mark("a block")?;
            params.push(self.slot(Owner::Block, &mut Vec::new())?);
            if self.eat_op(Op::Pipe) {
                return Ok(params);
            }
            if !self.eat_op(Op::Comma) {
                return self.expected("`,` or `|`");
            }
        }
    }

    /// Arguments in parentheses, if the parenthesis comes right after.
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
            return fail(block.span(), "the argument with `&` must be last");
        }
        if self.at_op(Op::Amp) {
            args.block = Some(self.block_value()?);
            return Ok(());
        }
        if let Some(name) = self.label()? {
            return self.named_arg(name, &mut args.list);
        }
        let star = self.star()?;
        let value = match star {
            Some(_) => self.arg_value()?,
            None => self.type_or_value()?,
        };
        self.plain_arg(star, value, &mut args.list)
    }

    // These functions are separate from `arg`, so that nested calls take less stack.

    /// The name of an argument if `name:` comes next. The name itself is not read yet.
    fn label(&self) -> Parsed<Option<String>> {
        self.no_passing_word()?;
        let next = self.tokens.get(self.pos + 1);
        if !next.is_some_and(|t| t.kind == TokenKind::Op(Op::Colon) && !t.space_before) {
            return Ok(None);
        }
        if self.is_question_name(self.pos) && self.is_tight_value(self.pos + 1) {
            return self.name_with_question(self.pos);
        }
        Ok(match self.peek() {
            Some(TokenKind::Name(name)) => Some(name.clone()),
            Some(TokenKind::Keyword(word)) => Some(word.text().to_string()),
            _ => None,
        })
    }

    /// `f(move a)`: one of these words between the start of an argument and a value.
    fn no_passing_word(&self) -> Parsed<()> {
        let Some(TokenKind::Name(word)) = self.peek() else {
            return Ok(());
        };
        let next = self.tokens.get(self.pos + 1).map(|t| &t.kind);
        // `f(move and x)` is about `and`.
        let ruby = matches!(next, Some(TokenKind::Name(name))
            if matches!(name.as_str(), "and" | "or" | "until"));
        if ["borrow", "mut", "move"].contains(&word.as_str())
            && !self.locals.contains(word)
            && !ruby
            && self.value_follows(self.pos + 1)
        {
            if word == "borrow" {
                return fail(self.span(), BORROW_IN_A_CALL);
            }
            return self.unsupported(&format!("`{word}`"));
        }
        Ok(())
    }

    /// The value of an argument. `Array(Int)` and `Int?` are types here.
    fn type_or_value(&mut self) -> Parsed<Expr> {
        if !self.at_whole_type() {
            return self.arg_value();
        }
        let before = self.position();
        let raises = std::mem::replace(&mut self.lambda_raises, true);
        let ty = self.ty().ok();
        self.lambda_raises = raises;
        match ty.filter(|_| self.at_arg_end()) {
            Some(ty) => Ok(Expr {
                span: ty.span,
                kind: ExprKind::Type(Box::new(ty)),
            }),
            None => {
                self.go_back(before);
                self.arg_value()
            }
        }
    }

    /// Whether a name with a capital letter comes next with `(` or `?` right after it.
    fn at_whole_type(&self) -> bool {
        let mut at = self.after_root(self.pos);
        let op = |at: usize| match self.tokens.get(at) {
            Some(Token {
                kind: TokenKind::Op(op),
                space_before: false,
                ..
            }) => Some(*op),
            _ => None,
        };
        loop {
            if !matches!(
                self.tokens.get(at).map(|token| &token.kind),
                Some(TokenKind::Const(_))
            ) {
                return false;
            }
            match op(at + 1) {
                Some(Op::ColonColon) => at += 2,
                Some(Op::LParen | Op::Question) => return true,
                _ => return false,
            }
        }
    }

    /// Whether the value of an argument can end here.
    fn at_arg_end(&self) -> bool {
        matches!(
            self.peek(),
            None | Some(
                TokenKind::Newline
                    | TokenKind::Op(Op::Comma | Op::RParen | Op::RBrace | Op::RBracket)
                    | TokenKind::Keyword(
                        Keyword::Do
                            | Keyword::End
                            | Keyword::If
                            | Keyword::Unless
                            | Keyword::Rescue
                    )
            )
        )
    }

    /// Where the parser is, to try to read the same another way.
    fn position(&self) -> (usize, usize, bool) {
        (self.pos, self.depth, self.ran_out.get())
    }

    fn go_back(&mut self, (pos, depth, ran_out): (usize, usize, bool)) {
        self.pos = pos;
        self.depth = depth;
        self.ran_out.set(ran_out);
    }

    /// Reads `*` before an argument, if it is there, and returns its place.
    fn star(&mut self) -> Parsed<Option<usize>> {
        if !self.at_op(Op::Star) {
            return Ok(None);
        }
        let star = self.bump_span();
        if !self.peek().is_some_and(starts_expression) {
            return fail(star, "a collection is needed after `*`: `*items`");
        }
        Ok(Some(star.start))
    }

    /// The value that had `*` before it, if there is a `star`.
    fn starred(&self, star: Option<usize>, value: Expr) -> Expr {
        match star {
            Some(start) => self.expr(start, ExprKind::Splat(Box::new(value))),
            None => value,
        }
    }

    /// A positional argument that is already read. `star` is the place of the `*` before it.
    fn plain_arg(&self, star: Option<usize>, value: Expr, args: &mut Vec<Arg>) -> Parsed<()> {
        let value = self.starred(star, value);
        if args.last().is_some_and(|a| a.name.is_some()) {
            return fail(
                value.span,
                "a positional argument after a named one is not allowed",
            );
        }
        args.push(Arg { name: None, value });
        Ok(())
    }

    /// `name: value`, we are at the name.
    fn named_arg(&mut self, name: String, args: &mut Vec<Arg>) -> Parsed<()> {
        self.new_label(&name, args)?;
        let start = self.start();
        let value = if self.at_short_arg() {
            self.short_arg()?
        } else {
            self.pos += 2;
            self.no_passing_word()?;
            self.type_or_value()?
        };
        let name = name.into();
        let name = Some(Label { name, start });
        args.push(Arg { name, value });
        Ok(())
    }

    fn new_label(&self, name: &str, args: &[Arg]) -> Parsed<()> {
        let known = |a: &Arg| a.name.as_ref().is_some_and(|known| *known.name == *name);
        if args.iter().any(known) {
            return fail(self.span(), format!("argument `{name}` is given twice"));
        }
        Ok(())
    }

    /// `name:` without a value is the same as `name: name`.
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

    /// `&double` or `&:name`
    fn block_value(&mut self) -> Parsed<BlockArg> {
        let start = self.bump_span().start;
        if self.at_op(Op::Colon) || matches!(self.peek(), Some(TokenKind::Symbol(_))) {
            return self.block_method(start);
        }
        self.no_macro_value()?;
        let value = Box::new(self.arg_value()?);
        let span = self.span_from(start);
        Ok(BlockArg::Value { value, span })
    }

    /// `&:name`, `&` is already read.
    fn block_method(&mut self, start: usize) -> Parsed<BlockArg> {
        let name = match self.peek() {
            Some(TokenKind::Symbol(name))
                if !name.starts_with(|c: char| c.is_ascii_uppercase()) =>
            {
                name.clone()
            }
            _ => {
                let message = "a method name with a small letter is needed after `&:`: `&:name`";
                return fail(self.span(), message);
            }
        };
        self.pos += 1;
        let span = self.span_from(start);
        Ok(BlockArg::Method(Box::new(MethodName { name, span })))
    }

    /// Expressions separated by commas in brackets.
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

    /// The same for `[ ]` and `Set[ ]`: there can be `*` before an element.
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

    /// After a list element comes a comma and the next element, or the closing bracket.
    /// If the bracket is on a new line, a comma before it is allowed.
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
        self.expected(&format!("`,` or `{}`", close.text()))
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
            TokenKind::Const(name) => {
                self.no_hole(&name)?;
                self.note_outside(&name, self.span());
                self.rooted_const(start, name)
            }
            TokenKind::Op(Op::ColonColon) => return self.root_name(start),
            TokenKind::Keyword(Keyword::Nil) => ExprKind::Nil,
            TokenKind::Keyword(Keyword::True) => ExprKind::Bool(true),
            TokenKind::Keyword(Keyword::False) => ExprKind::Bool(false),
            TokenKind::Keyword(Keyword::SelfKw) => ExprKind::SelfRef,
            TokenKind::Keyword(Keyword::If) => return self.if_value(),
            TokenKind::Keyword(Keyword::Unless) => return self.unless_value(),
            TokenKind::Keyword(Keyword::Case) => return self.case(),
            TokenKind::Keyword(Keyword::Begin) => return self.begin(),
            TokenKind::Str { tag: None, parts } => ExprKind::Str(self.string(&parts)?),
            TokenKind::Str {
                tag: Some(tag),
                parts,
            } => return self.tagged_string(&tag, &parts),
            TokenKind::Name(name) => return self.name_or_call(start, name),
            TokenKind::Keyword(Keyword::Super) => return self.super_call(start, false),
            // `-2` is one number: `-2.abs` gives 2.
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
                let message = "put a range without a start in parentheses here: `(..5)`";
                return fail(self.span(), message);
            }
            TokenKind::Op(Op::LBrace) => return self.hash(),
            TokenKind::Op(Op::Arrow) => return self.lambda(),
            TokenKind::Op(Op::Dollar) => return self.lone_dollar(),
            TokenKind::Keyword(
                Keyword::Class | Keyword::Struct | Keyword::Enum | Keyword::Module | Keyword::Mixin,
            ) => {
                return self.nested_declaration();
            }
            TokenKind::Keyword(Keyword::Include) => return fail(self.span(), NO_INCLUDE),
            TokenKind::Keyword(Keyword::Macro) => return self.no_macro_here(),
            TokenKind::Keyword(Keyword::Quote) => return self.quote(),
            TokenKind::Keyword(Keyword::Raise) => {
                return fail(
                    self.span(),
                    "`raise` is a separate statement, inside an expression it is only allowed \
                     after `??`, `||`, `&&` and in `a ? b : c`",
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
            let message = format!(
                "write a variant with data with the name of its `enum`, for example \
                 `Payment.{name}{data}`"
            );
            return fail(span, message);
        }
        Ok(self.expr(span.start, ExprKind::Symbol(name)))
    }

    // Separate from `primary`, so that nested parentheses take less stack.
    fn name_or_call(&mut self, start: usize, name: String) -> Parsed<Expr> {
        if is_debugger(&name) {
            return fail(self.span(), DEBUGGER);
        }
        if self.in_patch && self.in_def && name == patches::ORIGINAL && !self.locals.contains(&name)
        {
            return self.super_call(start, true);
        }
        self.pos += 1;
        self.no_hole(&name)?;
        self.no_try(&name)?;
        if self.contract.is_some()
            && let Some(old) = self.contract_name(start, &name)?
        {
            return Ok(old);
        }
        if let Some(call) = self.macro_call(&name)? {
            return Ok(call);
        }
        if let Some(call) = self.full_function_call(start, &name)? {
            return Ok(call);
        }
        if name == "after"
            && !self.locals.contains(&name)
            && let Some(timer) = self.after(start)?
        {
            return Ok(timer);
        }
        let kind = if let Some(args) = self.call_args()? {
            let end = start + name.len();
            self.note_outside(&name, Span { start, end });
            self.note_assert_call(&name, start);
            self.note_contract_word(&name, start);
            ExprKind::Call {
                receiver: None,
                safe: false,
                name,
                args: args.list,
                block: args.block,
            }
        } else if self.locals.contains(&name) {
            self.note_read(&name);
            ExprKind::Local(name)
        } else {
            self.note_outside(&name, self.tokens[self.pos - 1].span);
            self.inside_expression(&name)?;
            self.no_until(&name)?;
            self.note_gone(&name, start);
            self.note_result(&name, start);
            ExprKind::Name(name)
        };
        Ok(self.expr(start, kind))
    }

    /// `super` and `original`.
    fn super_call(&mut self, start: usize, is_original: bool) -> Parsed<Expr> {
        self.pos += 1;
        let kind = match self.call_args()? {
            Some(args) => ExprKind::Super {
                args: Some(args.list),
                block: args.block,
                is_original,
            },
            None => ExprKind::Super {
                args: None,
                block: None,
                is_original,
            },
        };
        Ok(self.expr(start, kind))
    }

    fn note_gone(&mut self, name: &str, start: usize) {
        let Some((_, word)) = self.gone.iter().rev().find(|(gone, _)| gone == name) else {
            return;
        };
        let hint = match *word {
            "`if`" => format!("Write `{name} = if ...` or create it before `if`"),
            "`unless`" => format!("Write `{name} = unless ...` or create it before `unless`"),
            GUARDED => "Put the code in `begin` and create it before that".to_string(),
            RAISES => "After the error it has no value".to_string(),
            RESCUED => "The error is only visible in this `rescue`".to_string(),
            word => format!("Create it before {word}"),
        };
        let error = Error {
            span: self.span_from(start),
            message: format!("`{name}` is created inside {word} and is not visible here. {hint}"),
        };
        self.note_unknown(name, error);
    }

    /// An error if there is no such function or method in the other files either.
    fn note_unknown(&mut self, name: &str, error: Error) {
        self.gone_reads.push(GoneRead {
            name: name.to_string(),
            modules: self.modules.clone(),
            ancestors: self.parent.iter().cloned().collect(),
            in_class: self.class_fields.is_some(),
            error,
        });
    }

    /// The name turned out to be a new variable or a call with arguments, not a read.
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

    // `tuple` and `hash` change `no_do` themselves: a closure for `with_do` would take stack.

    /// `(a, b)`, the first value is already read.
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

    /// `Set[1, 2]`, we are at `Set`.
    fn set(&mut self) -> Parsed<Expr> {
        let start = self.bump_span().start;
        if self.space_before() {
            return fail(
                self.span(),
                "no space is needed between `Set` and `[`: `Set[...]`",
            );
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

    /// An error if there is `a:` instead of a key. `open` is the number of the `{` token.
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
            "there is no `{{{name}: ...}}` form: write the key as `\"{name}\" => ...` or create a \
             `struct`"
        );
        fail(self.span(), message)
    }

    /// Reads `=>` after a key.
    fn hash_arrow(&mut self, open: usize, key: Span) -> Parsed<()> {
        if self.eat_op(Op::FatArrow) {
            self.skip_newlines();
            return self.hash_goes_on(open);
        }
        self.hash_goes_on(open)?;
        match self.peek() {
            Some(TokenKind::Op(Op::Colon)) => {
                let message = format!("`=>` is needed after the key: `{} => ...`", self.text(key));
                fail(self.span(), message)
            }
            Some(TokenKind::Op(Op::Comma | Op::RBrace)) => {
                let message = "in a `Hash` the key is followed by `=>` and a value, \
                               and values without keys are stored in a `Set`: `Set[1, 2]`";
                fail(key, message)
            }
            _ => self.expected("`=>` and value"),
        }
    }

    /// An error if `{` is not closed: the code ended, an outer bracket closed or a new line
    /// started, and there is no `}` further.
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
            return fail(self.tokens[open].span, "missing `}` for `{`");
        }
        Ok(())
    }

    /// Whether the bracket with this number has a pair.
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
                return self.expected("`then` or new line");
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

    /// `unless c` is `if !(c)`.
    fn unless_value(&mut self) -> Parsed<Expr> {
        let word = self.bump_span();
        let condition = self.condition_after(Keyword::Unless)?;
        if !self.eat_keyword(Keyword::Then) && !self.at_newline() {
            return self.expected("`then` or new line");
        }
        let branches = vec![(condition, self.body("`unless`")?)];
        if self.at_keyword(Keyword::Elsif) {
            return fail(self.span(), "`unless` has no `elsif`, write `if !(...)`");
        }
        let otherwise = if self.eat_keyword(Keyword::Else) {
            Some(self.body("`unless`")?)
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

    /// `if` or `unless` if we are at it.
    fn condition_word(&self) -> Option<Keyword> {
        match self.peek() {
            Some(TokenKind::Keyword(word @ (Keyword::If | Keyword::Unless))) => Some(*word),
            _ => None,
        }
    }

    /// The condition after `if` or `unless`, the word itself is already read. `!` of `unless` has
    /// the place of the condition: that is what the user has written.
    fn condition_after(&mut self, word: Keyword) -> Parsed<Expr> {
        let value = self.value()?;
        if word != Keyword::Unless {
            return Ok(value);
        }
        let span = value.span;
        let kind = ExprKind::Unary {
            op: Op::Bang,
            value: Box::new(value),
        };
        Ok(Expr { kind, span })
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
            // A block of several lines needs the line breaks inside, at the edges they are extra.
            let is_code = |t: &Token| t.kind != TokenKind::Newline;
            code.truncate(code.iter().rposition(is_code).map_or(0, |last| last + 1));
            code.drain(..code.iter().position(is_code).unwrap_or(0));
            let Some(last) = code.last() else {
                return fail(string, "`#{}` needs an expression");
            };
            let end = last.span.end;
            pieces.push(StrPiece::Value(self.interpolation(code, end)?));
        }
        Ok(pieces)
    }

    /// The value in `#{}`. It is read with the same parser: its variables are the same. The tokens
    /// are others, so everything that counts them is put back, after an error too: `with_block`
    /// looks at the tokens after it.
    fn interpolation(&mut self, code: Vec<Token>, end: usize) -> Parsed<Expr> {
        let end = std::mem::replace(&mut self.end, end);
        let tokens = std::mem::replace(&mut self.tokens, code);
        let pos = std::mem::take(&mut self.pos);
        let command_at = self.command_at.take();
        let part_at = self.part_at.take();
        let case_body = self.case_body.take();
        let statement_at = self.macros.statement_at.take();
        let mut value = self.with_do(true, Self::value);
        if value.is_ok() && self.peek().is_some() {
            value = self.unexpected();
        }
        self.end = end;
        self.tokens = tokens;
        self.pos = pos;
        self.command_at = command_at;
        self.part_at = part_at;
        self.case_body = case_body;
        self.macros.statement_at = statement_at;
        value
    }

    /// Remembers for the error that the text ended, if it did.
    fn note_end(&self) {
        if self.peek().is_none() {
            self.note_code_end();
        }
    }

    /// The same when there is surely no more code. The end of `#{}` is not the end of the text.
    fn note_code_end(&self) {
        self.ran_out.set(self.end == self.base + self.source.len());
    }

    // Tokens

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

    /// A word reserved only in its own place.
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

    /// Whether an expression comes next. `if` and `unless` do not count: they are a condition at the
    /// end of a line.
    fn starts_operand(&self) -> bool {
        self.condition_word().is_none() && self.peek().is_some_and(starts_expression)
    }

    // Places and errors

    /// The place of the current token, empty at the end of the file.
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

    /// From `start` to the end of the last token read.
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
            return fail(self.span(), "code nested too deep");
        }
        Ok(())
    }

    fn found(&self) -> String {
        match self.peek() {
            None => "end of code".to_string(),
            Some(TokenKind::Newline) => "end of line".to_string(),
            Some(TokenKind::Str { .. }) => "string".to_string(),
            Some(_) => format!("`{}`", self.text(self.span())),
        }
    }

    fn unexpected<T>(&self) -> Parsed<T> {
        if self.at_op(Op::At) {
            let name = match self.tokens.get(self.pos + 1) {
                Some(Token {
                    kind: TokenKind::Name(name),
                    space_before: false,
                    ..
                }) => name,
                _ => return fail(self.span(), "unexpected `@`"),
            };
            return fail(self.span(), field_with_at(name));
        }
        self.no_word_after_value()?;
        if self.at_op(Op::Question) {
            let message = "put `?` on the same line as the condition: `a ? b : c`";
            return fail(self.span(), message);
        }
        // `x?1:2`
        if !self.space_before()
            && self.peek().is_some_and(starts_expression)
            && self.is_question_name(self.pos - 1)
        {
            return self.name_with_question(self.pos - 1);
        }
        let hint = self.lost_body().unwrap_or_default();
        fail(self.span(), format!("unexpected {}{hint}", self.found()))
    }

    fn expected<T>(&self, what: &str) -> Parsed<T> {
        self.no_word_after_value()?;
        fail(
            self.span(),
            format!("expected {what}, found {}", self.found()),
        )
    }

    fn unsupported<T>(&self, what: &str) -> Parsed<T> {
        fail(self.span(), format!("not supported yet: {what}"))
    }
}

fn fail<T>(span: Span, message: impl Into<String>) -> Parsed<T> {
    Err(Box::new(Error {
        span,
        message: message.into(),
    }))
}

/// A chain of dots, indexes and calls after one more step.
enum Link {
    More(Expr),
    /// Nothing else belongs to it.
    Whole(Expr),
}

/// A finished chain. `safe` says whether it has `?.`.
fn chained(expr: Expr, safe: bool) -> Expr {
    if !safe {
        return expr;
    }
    let span = expr.span;
    let kind = ExprKind::Chain(Box::new(expr));
    Expr { kind, span }
}

/// `@name` in an expression: people write fields like this in Ruby.
fn field_with_at(name: &str) -> String {
    format!("a field is written without `@`: `{name}`")
}

/// Whether it is a literal, a constant or a collection of them.
fn is_plain(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Symbol(_)
        | ExprKind::Bool(_)
        | ExprKind::Nil
        | ExprKind::Const(_) => true,
        ExprKind::Unary { value, .. } => {
            matches!(value.kind, ExprKind::Int(_) | ExprKind::Float(_))
        }
        ExprKind::Path { scope, .. } => is_plain(scope),
        ExprKind::Str(pieces) => pieces
            .iter()
            .all(|piece| matches!(piece, StrPiece::Text(_))),
        ExprKind::Array(items) | ExprKind::Set(items) | ExprKind::Tuple(items) => {
            items.iter().all(is_plain)
        }
        ExprKind::Hash(pairs) => pairs
            .iter()
            .all(|(key, value)| is_plain(key) && is_plain(value)),
        _ => false,
    }
}

/// `5` or `-5`.
fn is_int(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Int(_) => true,
        ExprKind::Unary { value, .. } => matches!(value.kind, ExprKind::Int(_)),
        _ => false,
    }
}

fn taken(what: &str) -> String {
    format!("`debugger` stops the program, choose another name for {what}")
}

fn is_debugger(word: &str) -> bool {
    matches!(word, "debugger" | "debugger!")
}

/// Only a function can have `!` in its name.
fn no_bang(name: &str, span: Span, owner: &str) -> Parsed<()> {
    if name.ends_with('!') {
        return fail(span, format!("{owner} name cannot have `!`"));
    }
    Ok(())
}

/// Whether there is a function with this name directly in this body.
fn has_def(body: &[Expr], name: &str) -> bool {
    body.iter()
        .any(|e| matches!(&e.kind, ExprKind::Def(def) if def.name == name))
}

/// Where a function is declared.
struct FunctionPlace<'a> {
    file: usize,
    /// Modules around, from outer to inner.
    modules: Vec<&'a str>,
}

impl FunctionPlace<'_> {
    /// Whether it is visible without the module name in code inside these modules.
    fn is_visible_in(&self, modules: &[String]) -> bool {
        self.modules.len() <= modules.len() && self.modules.iter().zip(modules).all(|(a, b)| a == b)
    }
}

/// All functions of files and modules by name.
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

/// All classes of the program by the last name. Only the translation to IR knows which of those
/// with the same name is needed.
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

/// Whether an ancestor can have such a field or method. A subclass does not see `private`. If
/// the answer is wrong, the translation to IR reports the unknown name, and circular inheritance
/// too.
fn is_inherited(classes: &HashMap<&str, Vec<&Class>>, read: &GoneRead) -> bool {
    let mut seen = HashSet::new();
    let mut next: Vec<&str> = read.ancestors.iter().map(String::as_str).collect();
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
            let mixins = class.includes.iter().map(|include| &include.mixin);
            let ancestors = class.parent.iter().chain(mixins);
            let ancestors = ancestors.filter_map(|path| path.path.last());
            next.extend(ancestors.map(String::as_str));
        }
    }
    false
}

/// The word of this call of another method.
fn super_word(callee: &ExprKind) -> &'static str {
    match callee {
        ExprKind::Super {
            is_original: true, ..
        } => patches::ORIGINAL,
        _ => "super",
    }
}

/// Whether a block can come after this. `with_block` reports `super` without parentheses.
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

/// Signs that do not look like an operator after `def`.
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

/// The strength of an operator, more means stronger.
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
                | Keyword::Unless
                | Keyword::Case
                | Keyword::Begin
                | Keyword::Raise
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
                | Op::ColonColon
        ),
        TokenKind::Comment(_) | TokenKind::Newline => false,
    }
}

/// Whether an argument of a call without parentheses can start with this token.
fn starts_argument(kind: &TokenKind) -> bool {
    // `foo - 1` is a subtraction, `foo if x` is a condition, `foo { }` is a block.
    let other = matches!(
        kind,
        TokenKind::Op(Op::Minus | Op::LBrace) | TokenKind::Keyword(Keyword::If | Keyword::Unless)
    );
    // `&double` is a lambda in place of a block, `arg` reads it.
    starts_expression(kind) && !other || *kind == TokenKind::Op(Op::Amp)
}

/// What the program sees of `stub Http.get(url : String)`: a class with the field `url` and a class
/// with `calls`.
fn stub_types(title: String, params: &[Param], place: Span) -> StubTypes {
    let named = |name: &str, args: Vec<Type>| Type {
        kind: TypeKind::Named {
            path: vec![name.into()],
            args,
        },
        span: place,
        named: None,
    };
    let expr = |kind: ExprKind| Expr { kind, span: place };
    let class = |name: String, fields: Vec<Field>, methods: Vec<Method>| Class {
        kind: ClassKind::Class,
        single: None,
        key: None,
        idle_stop: None,
        name,
        name_span: place,
        is_wrapper: false,
        params: Vec::new(),
        parent: None,
        parent_args: Vec::new(),
        includes: Vec::new(),
        lets: Vec::new(),
        invariants: Vec::new(),
        fields,
        methods,
        items: Vec::new(),
        privates: Vec::new(),
    };
    let fields = params
        .iter()
        .filter(|param| !param.block && param.name != "_");
    let fields = fields.map(|param| {
        // It has to be written only in an ordinary file.
        let ty = param
            .ty
            .clone()
            .unwrap_or_else(|| named("Dynamic", Vec::new()));
        Field {
            name: param.name.clone(),
            mark: None,
            lazy: false,
            ty: if param.rest {
                named("Array", vec![ty])
            } else {
                ty
            },
            default: None,
            env: None,
            secret: None,
            span: param.span,
        }
    });
    let call = class(title.clone(), fields.collect(), Vec::new());
    let calls = named("Array", vec![named(&call.name, Vec::new())]);
    let field = Field {
        name: "calls".into(),
        mark: Some((Mark::Private, place)),
        lazy: false,
        ty: calls.clone(),
        default: None,
        env: None,
        secret: None,
        span: place,
    };
    // Every time it is a new array.
    let read = expr(ExprKind::Name("calls".into()));
    let read = expr(ExprKind::Splat(Box::new(read)));
    let method = Method {
        private: None,
        on_class: false,
        is_abstract: false,
        def: Def {
            name: "calls".into(),
            name_span: place,
            params: Vec::new(),
            result: Some(calls),
            raises: Vec::new(),
            forall: Vec::new(),
            decorators: Vec::new(),
            contracts: Vec::new(),
            body: vec![expr(ExprKind::Array(vec![read]))],
        },
        span: place,
    };
    let result = class(format!("stub {title}"), vec![field], vec![method]);
    StubTypes { call, result }
}
