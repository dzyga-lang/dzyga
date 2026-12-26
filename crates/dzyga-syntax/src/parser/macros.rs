//! Macros: `macro`, `quote` with `$` in it, and calls of macros.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use super::meaning::{Made, WORDS_FOR_MACROS};
use super::patches::Targets;
use super::{
    Around, Class, ClassKind, Expr, ExprKind, Parsed, Parser, ast, fail, is_assign, ruby_hint,
    starts_argument,
};
use crate::ast::{Macro, MacroParam, Quote};
use crate::names::{Meaning, Names, Origins};
use crate::{Error, Keyword, Op, Span, StrPart, Token, TokenKind};

const ONLY_IN_MACRO: &str = "`quote` is only allowed in `macro`";
const QUOTE_IN_QUOTE: &str = "`quote` inside `quote` is not allowed: put the inner one in a \
                              variable above and insert it with `$name`";
const WRONG_PLACE: &str =
    "`macro` is only allowed directly in a file, in a module and in a `mixin`";
const NO_GLOBALS: &str = "there are no global variables, `$` is only allowed inside `quote`";
const ONLY_IN_QUOTE: &str = "`$` is only allowed inside `quote`";
/// How many times a quote is read again with another kind of a name for one of its holes.
const MAX_FLIPS: usize = 64;

/// What the parser knows about macros.
#[derive(Clone, Copy, Default)]
pub enum Macros<'a> {
    /// There are none.
    #[default]
    None,
    /// The first look at the files: these names are declared somewhere, where they are visible is
    /// not known yet.
    Any(&'a HashSet<String>),
    /// Calls of these are read as calls of macros.
    Known(&'a Known),
}

/// Macros that calls can name. A macro is its number.
#[derive(Clone, Debug, Default)]
pub struct Known {
    /// What a type or a mixin sees besides, by its full path.
    pub types: HashMap<Vec<String>, HashMap<String, usize>>,
    /// The same for groups, tests and their hooks, by the place where they start.
    pub places: HashMap<usize, Rc<HashMap<String, usize>>>,
    /// Where the declarations start and end: they are already read.
    pub declared: HashMap<usize, usize>,
    /// Everything that the program declares, with the macros of modules and files.
    pub names: Rc<Names>,
    /// What the patches of the program fix.
    pub targets: Rc<Targets>,
}

/// Where the result of a macro goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallPlace {
    /// A statement or a line in the body of a type or a module.
    Line,
    /// Before `if` at the end of a line.
    Guarded,
    /// Inside an expression.
    Value,
}

/// A call of a macro. A call inside another one is not here.
#[derive(Clone, Debug)]
pub struct MacroCall {
    pub id: usize,
    pub name: String,
    pub name_span: Span,
    /// The name and the arguments.
    pub head: Span,
    /// The same with the block.
    pub whole: Span,
    pub args: Vec<MacroArg>,
    /// The code between `do` and `end`.
    pub block: Option<Span>,
    pub place: CallPlace,
    /// Directly in the body of a type.
    pub in_type: bool,
}

#[derive(Clone, Debug)]
pub struct MacroArg {
    pub name: Option<(String, Span)>,
    pub value: Expr,
    /// The whole text of the value: for `(1)` the place of the expression is the same.
    pub span: Span,
}

/// `$name` or `$(...)`. The parser sees a name in its place.
pub(super) struct Hole {
    /// Together with `$`.
    span: Span,
    /// The code in parentheses. For `$name` the name.
    code: Vec<Token>,
    is_name: bool,
    place: ast::HolePlace,
    /// Whether it is inside a quote.
    is_quoted: bool,
}

/// What is known about the quote that is being read.
#[derive(Default)]
struct Quoted {
    names: Vec<ast::QuoteName>,
    /// Variables with types directly in the quote: in a type they are fields.
    fields: HashSet<String>,
    level: usize,
}

#[derive(Default)]
pub(super) struct State<'a> {
    pub known: Macros<'a>,
    pub holes: Vec<Hole>,
    /// Names without a dot in the body of the macro that is being read. They are not variables.
    outside: Option<Vec<(String, Span)>>,
    quote: Option<Quoted>,
    /// Quotes of the macro that is being read.
    quotes: Vec<Arc<Quote>>,
    pub calls: Vec<MacroCall>,
    /// Classes around, from outer to inner.
    pub types: Vec<String>,
    /// The closest group, test or hook around from `Known::places`.
    pub place: Option<usize>,
    /// The number of the token that starts the current statement.
    pub statement_at: Option<usize>,
    /// Parameters of the `def` around: in a quote they keep their names.
    pub params: Vec<String>,
    /// How many quotes and blocks of macros are around. There can be any code in them, whether it
    /// fits is seen when the macro is expanded.
    loose: usize,
    /// The next `do` block belongs to a macro.
    pub loose_block: bool,
    /// The names that macros wrote. `None` for the text of a file itself.
    pub origins: Option<Origins>,
    pub made: Made,
    /// Where the file itself starts and its spin.
    pub file: usize,
    pub spin: Option<usize>,
    /// Names from `quote` that mean something else here, and their full names.
    pub full: Vec<(Span, String)>,
}

/// What a nested piece of code does not see. It is put back after it.
struct Outside {
    level: usize,
    top: usize,
    in_def: bool,
    on_class: bool,
    in_module: bool,
    class_fields: Option<Vec<String>>,
    around: Vec<Around>,
    tests: HashSet<String>,
}

impl State<'_> {
    /// We are in the body of a group, a test or a hook that starts here. Returns the place around.
    pub fn enter_place(&mut self, start: usize) -> Option<usize> {
        let outer = self.place;
        if let Macros::Known(known) = self.known
            && known.places.contains_key(&start)
        {
            self.place = Some(start);
        }
        outer
    }
}

/// Whether the line above is not finished: `2 *`. The last line break is already in `tokens`.
fn goes_on(tokens: &[Token]) -> bool {
    let last = tokens.iter().rfind(|t| t.kind != TokenKind::Newline);
    // `|` here ends the parameters of a block.
    last.is_some_and(|token| match &token.kind {
        TokenKind::Op(op) => !matches!(
            op,
            Op::RParen
                | Op::RBracket
                | Op::RBrace
                | Op::LBrace
                | Op::Pipe
                | Op::Bang
                | Op::Question
        ),
        _ => false,
    })
}

/// Whether the end of `tokens` is in a pattern after `in`: `1 | 2`. The same signs are also in
/// expressions and around the parameters of a block.
fn is_in_pattern(tokens: &[Token]) -> bool {
    for (i, token) in tokens.iter().enumerate().rev() {
        match &token.kind {
            TokenKind::Keyword(Keyword::In) => {
                // `for x in 1..$n`
                let line = tokens[..i].iter().rev();
                let mut line = line.take_while(|t| t.kind != TokenKind::Newline);
                return !line.any(|t| t.kind == TokenKind::Keyword(Keyword::For));
            }
            TokenKind::Keyword(Keyword::Then | Keyword::If | Keyword::Do) => return false,
            TokenKind::Newline => {
                let before = tokens[..i].last().map(|t| &t.kind);
                if !matches!(before, Some(TokenKind::Op(Op::Pipe) | TokenKind::Newline)) {
                    return false;
                }
            }
            _ => {}
        }
    }
    false
}

/// Puts a name in place of every `$name` and `$(...)`.
pub(super) fn fold(tokens: Vec<Token>, holes: &mut Vec<Hole>) -> Vec<Token> {
    let has_holes = |token: &Token| match &token.kind {
        TokenKind::Op(Op::Dollar) => true,
        TokenKind::Str { parts, .. } => parts.iter().any(|part| matches!(part, StrPart::Code(_))),
        _ => false,
    };
    if !tokens.iter().any(has_holes) {
        return tokens;
    }
    let mut folded: Vec<Token> = Vec::with_capacity(tokens.len());
    let mut at = 0;
    while let Some(token) = tokens.get(at) {
        let mut token = token.clone();
        at += 1;
        if let TokenKind::Str { parts, .. } = &mut token.kind {
            for part in parts {
                if let StrPart::Code(code) = part {
                    fold_code(code, holes);
                }
            }
        }
        let Some((code, next, is_name)) = hole_code(&tokens, &token, at) else {
            folded.push(token);
            continue;
        };
        at = next;
        let end = tokens[at - 1].span.end;
        let span = Span {
            start: token.span.start,
            end,
        };
        let (before, after) = (folded.last(), tokens.get(at));
        let number = format!("${}", holes.len());
        let kind = if is_plain_name(before, after) {
            TokenKind::Name(number)
        } else {
            TokenKind::Const(number)
        };
        let is_edge = |token: Option<&Token>| token.is_none_or(|t| t.kind == TokenKind::Newline);
        let before = before.map(|token| &token.kind);
        let place = ast::HolePlace {
            in_string: None,
            is_line: is_edge(folded.last()) && is_edge(after) && !goes_on(&folded),
            in_pattern: match before {
                Some(TokenKind::Keyword(Keyword::In)) => true,
                Some(TokenKind::Op(Op::Pipe | Op::Range | Op::RangeExclusive)) => {
                    is_in_pattern(&folded)
                }
                _ => false,
            },
            is_declared: after
                .is_some_and(|t| t.kind == TokenKind::Op(Op::LParen) && !t.space_before),
        };
        holes.push(Hole {
            span,
            code: code.to_vec(),
            is_name,
            place,
            is_quoted: false,
        });
        folded.push(Token {
            kind,
            span,
            space_before: token.space_before,
        });
    }
    folded
}

/// The same for the code in `#{}`.
fn fold_code(code: &mut Vec<Token>, holes: &mut Vec<Hole>) {
    let first = holes.len();
    let tokens = std::mem::take(code);
    let inside = tokens.iter().filter(|t| t.kind != TokenKind::Newline);
    let edges = inside.fold(None, |edges: Option<Span>, token| {
        let start = edges.map_or(token.span.start, |edges| edges.start);
        let end = token.span.end;
        Some(Span { start, end })
    });
    *code = fold(tokens, holes);
    // The hole comes after the ones inside it.
    if let (Some(hole), Some(edges)) = (holes[first..].last_mut(), edges)
        && hole.span == edges
    {
        hole.place.in_string = Some(edges);
    }
}

/// The code of the hole after `$` and the number of the token after it. `true` for `$name`.
fn hole_code<'a>(
    tokens: &'a [Token],
    dollar: &Token,
    at: usize,
) -> Option<(&'a [Token], usize, bool)> {
    let next = tokens.get(at).filter(|next| !next.space_before)?;
    if dollar.kind != TokenKind::Op(Op::Dollar) {
        return None;
    }
    match next.kind {
        TokenKind::Name(_) => Some((&tokens[at..=at], at + 1, true)),
        TokenKind::Op(Op::LParen) => {
            let mut open = 0_usize;
            for (i, token) in tokens.iter().enumerate().skip(at) {
                match token.kind {
                    TokenKind::Op(Op::LParen) => open += 1,
                    TokenKind::Op(Op::RParen) => open -= 1,
                    _ => {}
                }
                if open == 0 {
                    return Some((&tokens[at + 1..i], i + 1, false));
                }
            }
            None
        }
        _ => None,
    }
}

/// Whether a name with a small letter is more likely here than a type or a value.
fn is_plain_name(before: Option<&Token>, after: Option<&Token>) -> bool {
    let is_type = matches!(
        before.map(|token| &token.kind),
        Some(
            TokenKind::Keyword(
                Keyword::Class
                    | Keyword::Struct
                    | Keyword::Enum
                    | Keyword::Module
                    | Keyword::Mixin
                    | Keyword::Include
            ) | TokenKind::Op(Op::Less | Op::ColonColon | Op::Arrow)
        )
    ) || before.is_some_and(|t| t.kind == TokenKind::Op(Op::Colon) && t.space_before);
    if is_type {
        return false;
    }
    let is_named = matches!(
        before.map(|token| &token.kind),
        Some(
            TokenKind::Keyword(Keyword::Def | Keyword::For)
                | TokenKind::Op(Op::Dot | Op::SafeDot | Op::Pipe)
        )
    );
    is_named
        || after.is_some_and(|token| match token.kind {
            TokenKind::Op(Op::LParen) => !token.space_before,
            TokenKind::Op(Op::LBrace | Op::Colon) | TokenKind::Keyword(Keyword::Do) => true,
            TokenKind::Op(op) => is_assign(op),
            _ => false,
        })
}

/// Whether it is a `$name` in a quote.
pub(super) fn is_hole_name(kind: &TokenKind) -> bool {
    matches!(kind, TokenKind::Name(name) | TokenKind::Const(name) if is_hole(name))
}

pub(super) fn is_hole(name: &str) -> bool {
    name.starts_with('$')
}

impl Parser<'_> {
    // Declarations

    /// `macro name(params, &body)`, we are at the first word.
    pub(super) fn macro_line(&mut self) -> Parsed<Expr> {
        let start = self.start();
        if let Macros::Known(known) = self.macros.known
            && let Some(end) = known.declared.get(&start)
        {
            while self.peek().is_some() && self.start() < *end {
                self.pos += 1;
            }
            return Ok(self.expr(start, ExprKind::Nil));
        }
        if self.macros.loose > 0 {
            return self.no_macro_here();
        }
        self.macro_declaration()
    }

    /// Whether `macro` can be declared here as a statement.
    pub(super) fn is_macro_place(&self) -> bool {
        !self.in_def
            && self.class_fields.is_none()
            && self.depth <= self.level
            && self.macros.outside.is_none()
    }

    pub(super) fn no_macro_here<T>(&self) -> Parsed<T> {
        fail(self.span(), WRONG_PLACE)
    }

    fn macro_declaration(&mut self) -> Parsed<Expr> {
        let word = self.bump_span();
        let name_span = self.span();
        let name = match self.peek() {
            Some(TokenKind::Name(name)) => name.clone(),
            Some(TokenKind::Keyword(word)) => {
                let message = format!(
                    "`{}` is a keyword, a macro cannot be called that",
                    word.text()
                );
                return fail(name_span, message);
            }
            Some(TokenKind::Const(name)) => {
                let message =
                    format!("the name of a macro starts with a small letter, found `{name}`");
                return fail(name_span, message);
            }
            _ => return self.expected("macro name"),
        };
        if name.ends_with('!') {
            return fail(name_span, "a macro name cannot have `!`");
        }
        self.pos += 1;
        let (params, block) = if self.at_op(Op::LParen) && !self.space_before() {
            self.macro_params()?
        } else {
            (Vec::new(), None)
        };
        if !self.at_newline() {
            return self.expected("new line");
        }
        let names = params.iter().chain(&block).map(|param| param.name.clone());
        let locals = std::mem::replace(&mut self.locals, names.collect());
        let gone = std::mem::take(&mut self.gone);
        let reads = self.gone_reads.len();
        let fields = self.class_fields.take();
        let parent = self.parent.take();
        self.in_def = true;
        self.macros.outside = Some(Vec::new());
        let visible = self.locals.len();
        let body = self.statements()?;
        let body = self.guarded(body, visible, "the macro")?;
        self.close(word)?;
        self.in_def = false;
        self.class_fields = fields;
        self.parent = parent;
        self.locals = locals;
        self.gone = gone;
        self.gone_reads.truncate(reads);
        let declared = Macro {
            name,
            name_span,
            params,
            block,
            body,
            outside: self.macros.outside.take().unwrap_or_default(),
            quotes: std::mem::take(&mut self.macros.quotes),
            span: self.span_from(word.start),
        };
        Ok(self.expr(word.start, ExprKind::Macro(Box::new(declared))))
    }

    fn macro_params(&mut self) -> Parsed<(Vec<MacroParam>, Option<MacroParam>)> {
        let mut params: Vec<MacroParam> = Vec::new();
        let mut block: Option<MacroParam> = None;
        self.pos += 1;
        self.skip_newlines();
        while !self.eat_op(Op::RParen) {
            let start = self.start();
            if let Some(block) = &block {
                return fail(block.span, "the parameter with `&` must be last");
            }
            if self.at_op(Op::Star) {
                return fail(self.span(), "a macro cannot have a parameter with `*`");
            }
            let is_block = self.eat_op(Op::Amp);
            let name_span = self.span();
            let name = self.name("a parameter name is needed")?;
            let span = self.span_from(start);
            if name.ends_with(['?', '!']) {
                return fail(name_span, "a parameter name cannot have `?` or `!`");
            }
            self.not_debugger(&name, name_span, "the parameter")?;
            if params.iter().any(|known| known.name == name) {
                return fail(span, format!("parameter `{name}` already exists"));
            }
            if self.at_op(Op::Colon) {
                let message = "parameters of a macro have no types: a macro gets code";
                return fail(span, message);
            }
            if self.at_op(Op::Assign) {
                return fail(span, "parameters of a macro have no default values");
            }
            let param = MacroParam { name, span };
            if is_block {
                block = Some(param);
            } else {
                params.push(param);
            }
            self.comma_or(Op::RParen)?;
        }
        Ok((params, block))
    }

    // `quote` and `$`

    pub(super) fn in_quote(&self) -> bool {
        self.macros.quote.is_some()
    }

    /// `quote`, the code and `end`.
    pub(super) fn quote(&mut self) -> Parsed<Expr> {
        let word = self.span();
        if self.macros.quote.is_some() {
            return fail(word, QUOTE_IN_QUOTE);
        }
        if self.macros.outside.is_none() {
            return fail(word, ONLY_IN_MACRO);
        }
        self.pos += 1;
        if !self.at_newline() {
            return self.expected("new line");
        }
        let start = self.tokens[self.pos].span.end;
        let first = self.pos;
        let (body, end) = self.quoted_with_flips(word)?;
        let after = self.pos;
        let single = match &body[..] {
            [only] => self.is_single(only, first),
            _ => false,
        };
        let state = self.macros.quote.take().unwrap_or_default();
        let mut holes = Vec::new();
        for id in 0..self.macros.holes.len() {
            let hole = &self.macros.holes[id];
            if hole.span.start < start || hole.span.start >= end {
                continue;
            }
            self.macros.holes[id].is_quoted = true;
            holes.push(self.hole(id)?);
        }
        // `interpolation` puts the place back, this only makes it clear.
        self.pos = after;
        let is_line = |hole: &ast::Hole| hole.place.is_line && hole.place.in_string.is_none();
        let has_line = holes.iter().any(is_line);
        let quote = Quote {
            code: self.text(Span { start, end }).to_string(),
            start,
            holes,
            names: state.names,
            is_value: single && !has_line,
            is_empty: body.is_empty(),
        };
        let quote = Arc::new(quote);
        self.macros.quotes.push(quote.clone());
        Ok(self.expr(word.start, ExprKind::Quote(quote)))
    }

    /// Whether this can be put in parentheses.
    fn is_single(&self, only: &Expr, first: usize) -> bool {
        match &only.kind {
            // `x if y` and `x unless y`
            ExprKind::If { .. } => {
                let token = self.tokens[first..]
                    .iter()
                    .find(|t| t.kind != TokenKind::Newline);
                token.is_some_and(|t| {
                    matches!(t.kind, TokenKind::Keyword(Keyword::If | Keyword::Unless))
                })
            }
            ExprKind::Assign { .. }
            | ExprKind::Unpack { .. }
            | ExprKind::While { .. }
            | ExprKind::For { .. }
            | ExprKind::Return(_)
            | ExprKind::Break(_)
            | ExprKind::Next(_)
            | ExprKind::Raise(_)
            | ExprKind::Def(_)
            | ExprKind::Class(_)
            | ExprKind::Enum(_)
            | ExprKind::Module(_)
            | ExprKind::Decorator(_)
            | ExprKind::Extend(_)
            | ExprKind::Patch(_)
            | ExprKind::Use(_)
            | ExprKind::Macro(_)
            | ExprKind::Assert(_)
            | ExprKind::Expect(_)
            | ExprKind::Debugger(_)
            | ExprKind::RustCode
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
            | ExprKind::Timer(_) => false,
            _ => true,
        }
    }

    /// Reads the code of a quote. What stands in a hole is not known, so if a name with a small
    /// letter does not fit there, a name with a capital letter is tried, and the other way round.
    fn quoted_with_flips(&mut self, word: Span) -> Parsed<(Vec<Expr>, usize)> {
        let first = self.pos;
        let depth = self.depth;
        let mut flipped = HashSet::new();
        let mut best: Option<Box<Error>> = None;
        loop {
            let error = match self.quoted(word) {
                Ok(found) => return Ok(found),
                Err(error) => error,
            };
            let place = error.span.start;
            if best.as_ref().is_none_or(|best| place > best.span.start) {
                best = Some(error);
            }
            let candidate = self.tokens.iter().enumerate().skip(first).rev().find(|(at, token)| {
                token.span.start <= place
                    && matches!(&token.kind, TokenKind::Name(name) | TokenKind::Const(name) if is_hole(name))
                    && !flipped.contains(at)
            });
            let candidate = candidate.map(|(at, _)| at);
            let (Some(at), true) = (candidate, flipped.len() < MAX_FLIPS) else {
                return Err(best.expect("there has been an error"));
            };
            flipped.insert(at);
            let kind = &mut self.tokens[at].kind;
            *kind = match std::mem::replace(kind, TokenKind::Newline) {
                TokenKind::Name(name) => TokenKind::Const(name),
                TokenKind::Const(name) => TokenKind::Name(name),
                other => other,
            };
            self.pos = first;
            self.depth = depth;
        }
    }

    /// The code of a quote and where it ends.
    fn quoted(&mut self, word: Span) -> Parsed<(Vec<Expr>, usize)> {
        let locals = std::mem::take(&mut self.locals);
        let gone = std::mem::take(&mut self.gone);
        let lets = std::mem::take(&mut self.lets);
        let tests = std::mem::take(&mut self.tests);
        let reads = self.gone_reads.len();
        let around = self.loosen();
        self.macros.quote = Some(Quoted {
            level: self.level,
            ..Quoted::default()
        });
        let mut read = self.with_do(true, Self::loose_list);
        let end = self.start();
        if read.is_ok()
            && let Err(error) = self.close(word)
        {
            read = Err(error);
        }
        self.tighten(around);
        self.locals = locals;
        self.gone = gone;
        self.lets = lets;
        self.tests = tests;
        self.gone_reads.truncate(reads);
        self.decorators.clear();
        self.command_at = None;
        self.contract = None;
        self.macros.params.clear();
        read.map(|body| (body, end))
    }

    /// The code in the hole. It belongs to the macro, not to the quote.
    fn hole(&mut self, id: usize) -> Parsed<ast::Hole> {
        let hole = &self.macros.holes[id];
        let (span, place, is_name) = (hole.span, hole.place, hole.is_name);
        let code = hole.code.clone();
        let value = if is_name {
            let token = &code[0];
            let TokenKind::Name(name) = &token.kind else {
                return fail(token.span, "a name is needed after `$`");
            };
            if !self.locals.contains(name) {
                let message = format!(
                    "unknown name `{name}`: the macro has no parameter and no variable called that"
                );
                return fail(token.span, message);
            }
            Expr {
                kind: ExprKind::Local(name.clone()),
                span: token.span,
            }
        } else {
            let mut code = code;
            let is_code = |t: &Token| t.kind != TokenKind::Newline;
            code.truncate(code.iter().rposition(is_code).map_or(0, |last| last + 1));
            code.drain(..code.iter().position(is_code).unwrap_or(0));
            let Some(last) = code.last() else {
                return fail(span, "an expression is needed in `$()`");
            };
            let end = last.span.end;
            self.interpolation(code, end)?
        };
        Ok(ast::Hole {
            span,
            is_name: !is_name,
            place,
            value,
        })
    }

    /// An error if this name stands for `$` and we are not in a quote.
    pub(super) fn no_hole(&self, name: &str) -> Parsed<()> {
        if !is_hole(name) || self.macros.quote.is_some() {
            return Ok(());
        }
        let id: usize = name[1..].parse().unwrap_or_default();
        self.lost_hole(&self.macros.holes[id])
    }

    fn lost_hole(&self, hole: &Hole) -> Parsed<()> {
        let start = hole.span.start;
        let span = Span {
            start,
            end: start + 1,
        };
        let is_global = hole.is_name && self.macros.outside.is_none();
        fail(span, if is_global { NO_GLOBALS } else { ONLY_IN_QUOTE })
    }

    /// `$` where the parser did not look for it, for example after `def`.
    pub(super) fn no_lost_holes(&self) -> Parsed<()> {
        if !matches!(self.macros.known, Macros::Known(_))
            && let Some(hole) = self.macros.holes.iter().find(|hole| !hole.is_quoted)
        {
            return self.lost_hole(hole);
        }
        Ok(())
    }

    /// A single `$` with nothing right after it.
    pub(super) fn lone_dollar<T>(&self) -> Parsed<T> {
        let message = if self.macros.quote.is_some() {
            "a name or a parenthesis is needed right after `$`: `$name`, `$(expression)`"
        } else {
            ONLY_IN_QUOTE
        };
        fail(self.span(), message)
    }

    /// The error with the code of the holes in place of their numbers.
    pub(super) fn with_holes(&self, mut error: Box<Error>) -> Box<Error> {
        if error.message.contains("`$") {
            for (id, hole) in self.macros.holes.iter().enumerate().rev() {
                let number = format!("`${id}`");
                error.message = error
                    .message
                    .replace(&number, &format!("`{}`", self.text(hole.span)));
            }
        }
        error
    }

    // Any code

    /// From here any code is allowed: whether it fits is seen when the macro is expanded.
    fn loosen(&mut self) -> Outside {
        self.macros.loose += 1;
        let level = self.depth + 1;
        let fields = self.class_fields.clone().unwrap_or_default();
        Outside {
            level: std::mem::replace(&mut self.level, level),
            top: std::mem::replace(&mut self.top, level),
            in_def: std::mem::take(&mut self.in_def),
            on_class: std::mem::take(&mut self.on_class),
            in_module: std::mem::take(&mut self.in_module),
            class_fields: self.class_fields.replace(fields),
            around: std::mem::replace(&mut self.around, vec![Around::Block]),
            tests: std::mem::take(&mut self.tests),
        }
    }

    fn tighten(&mut self, around: Outside) {
        self.macros.loose -= 1;
        self.level = around.level;
        self.top = around.top;
        self.in_def = around.in_def;
        self.on_class = around.on_class;
        self.in_module = around.in_module;
        self.class_fields = around.class_fields;
        self.around = around.around;
        self.tests = around.tests;
    }

    /// The code of a block given to a macro.
    pub(super) fn loose_body(&mut self) -> Parsed<Vec<Expr>> {
        let around = self.loosen();
        let body = self.with_do(true, Self::loose_list)?;
        self.tighten(around);
        Ok(body)
    }

    /// Statements and lines from the body of a type.
    fn loose_list(&mut self) -> Parsed<Vec<Expr>> {
        let mut body = Vec::new();
        self.skip_newlines();
        while self.peek().is_some() && !self.at_body_end() {
            if self.at_member() {
                let start = self.start();
                self.loose_member()?;
                body.push(self.expr(start, ExprKind::Return(None)));
            } else {
                body.push(self.statement()?);
            }
            if self.at_body_end() {
                break;
            }
            self.end_of_line()?;
            self.skip_newlines();
        }
        Ok(body)
    }

    /// Whether a line starts here that is only written in the body of a type.
    fn at_member(&self) -> bool {
        let next = self.tokens.get(self.pos + 1);
        let next_kind = next.map(|t| &t.kind);
        match self.peek() {
            Some(TokenKind::Keyword(Keyword::Include)) => true,
            Some(TokenKind::Name(word))
                if matches!(&**word, "private" | "writable" | "lazy" | "abstract")
                    && !self.locals.contains(word) =>
            {
                matches!(
                    next_kind,
                    None | Some(
                        TokenKind::Newline
                            | TokenKind::Name(_)
                            | TokenKind::Const(_)
                            | TokenKind::Keyword(Keyword::Def | Keyword::End)
                    )
                )
            }
            Some(TokenKind::Name(_)) => {
                let is_typed =
                    next.is_some_and(|t| t.kind == TokenKind::Op(Op::Colon) && t.space_before);
                let rest = self.rest_of_command();
                is_typed
                    && !rest
                        .iter()
                        .any(|t| matches!(t.kind, TokenKind::Op(op) if is_assign(op)))
            }
            _ => false,
        }
    }

    /// Whether the whole line is `$name`.
    pub(super) fn at_hole_line(&self) -> bool {
        let next = self.tokens.get(self.pos + 1);
        self.in_quote()
            && matches!(self.peek(), Some(TokenKind::Name(name) | TokenKind::Const(name)) if is_hole(name))
            && next.is_none_or(|t| t.kind == TokenKind::Newline)
    }

    /// Whether this is the code of a macro: any code is allowed there.
    pub(super) fn is_loose(&self) -> bool {
        self.macros.loose > 0
    }

    fn loose_member(&mut self) -> Parsed<()> {
        if self.at_keyword(Keyword::Include) {
            // It can belong to `test_setup`.
            return self.tagged_include().map(|_| ());
        }
        let is_abstract = self.at_abstract()
            || matches!(self.tokens.get(self.pos + 1).map(|t| &t.kind),
                Some(TokenKind::Name(word)) if word == "abstract");
        let kind = if is_abstract {
            ClassKind::Mixin
        } else {
            ClassKind::Class
        };
        let nowhere = self.span();
        let mut class = Class {
            kind,
            single: None,
            key: None,
            idle_stop: None,
            name: String::new(),
            name_span: nowhere,
            is_wrapper: false,
            params: Vec::new(),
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
        // `method` looks at the depth, and a line of a class is as deep as the class.
        let level = self.level;
        self.level = self.depth;
        self.member(&mut class)?;
        self.level = level;
        Ok(())
    }

    // Names

    /// A new variable. A quote gives it a name that cannot be written in a program.
    pub(super) fn bind(&mut self, name: &str, span: Span) -> Parsed<()> {
        self.not_a_macro(name, span, "the variable")?;
        self.not_debugger(name, span, "the variable")?;
        self.note_name(name, span, false);
        Ok(())
    }

    /// The same when `name:` creates the variable and names a field too.
    pub(super) fn bind_short(&mut self, name: &str, span: Span) -> Parsed<()> {
        self.not_a_macro(name, span, "the variable")?;
        self.not_debugger(name, span, "the variable")?;
        self.note_name(name, span, true);
        Ok(())
    }

    /// A variable directly in a quote that has a type can be a field.
    pub(super) fn bind_typed(&mut self, name: &str) {
        let depth = self.depth;
        if let Some(quote) = &mut self.macros.quote
            && depth == quote.level
        {
            quote.fields.insert(name.to_string());
        }
    }

    /// A read of a variable, the name is already read.
    pub(super) fn note_read(&mut self, name: &str) {
        if self.macros.quote.is_none() {
            return;
        }
        let span = self.tokens[self.pos - 1].span;
        let is_short = self.at_op(Op::Colon) && !self.space_before();
        self.note_name(name, span, is_short);
    }

    fn note_name(&mut self, name: &str, span: Span, is_short: bool) {
        if is_hole(name) || name == "_" || self.macros.params.iter().any(|param| param == name) {
            return;
        }
        if let Some(quote) = &mut self.macros.quote {
            quote.names.push(ast::QuoteName {
                span,
                is_short,
                is_field: quote.fields.contains(name),
            });
        }
    }

    /// A name without a dot that is not a variable. In the body of a macro there are few of them.
    pub(super) fn note_outside(&mut self, name: &str, span: Span) {
        if self.macros.quote.is_none()
            && let Some(outside) = &mut self.macros.outside
        {
            outside.push((name.to_string(), span));
        }
    }

    // Calls

    /// The macro that this name means here without `use`.
    pub(super) fn visible_macro(&self, name: &str) -> Option<usize> {
        let Macros::Known(known) = self.macros.known else {
            return None;
        };
        if self.class_fields.is_some()
            && !known.types.is_empty()
            && let Some(own) = known.types.get(&self.body_path())
            && let Some(id) = own.get(name)
        {
            return Some(*id);
        }
        let place = self.macros.place.and_then(|at| known.places.get(&at));
        if let Some(id) = place.and_then(|own| own.get(name)) {
            return Some(*id);
        }
        let path = self.body_path();
        known.names.own_macro(self.here(&path), name)
    }

    /// The name of a visible macro is taken: `what` cannot be called that.
    pub(super) fn not_a_macro(&self, name: &str, span: Span, what: &str) -> Parsed<()> {
        if self.visible_macro(name).is_none() {
            return Ok(());
        }
        fail(
            span,
            format!("`{name}` is a macro, choose another name for {what}"),
        )
    }

    /// `&twice`, we are after `&`.
    pub(super) fn no_macro_value(&self) -> Parsed<()> {
        let Some(TokenKind::Name(name)) = self.peek() else {
            return Ok(());
        };
        if self.macro_named(name, self.start()).is_none() {
            return Ok(());
        }
        fail(
            self.span(),
            format!("`{name}` is a macro, it is not a value"),
        )
    }

    /// Whether a `do` block after this call can have any code.
    pub(super) fn takes_loose_block(&self, name: &str) -> bool {
        self.macros.loose > 0
            || matches!(self.macros.known, Macros::Any(names)
                // `Spec.it "works" do` in a file where `it` is a word.
                if names.contains(name) || is_word(name))
    }

    /// Whether a line of a type or a module starts here that calls a macro.
    pub(super) fn at_macro_line(&self) -> bool {
        if matches!(self.peek(), Some(TokenKind::Str { tag: Some(_), .. }))
            || self.at_full_macro_line()
        {
            return true;
        }
        let Some(TokenKind::Name(name)) = self.peek() else {
            return false;
        };
        (self.can_be_macro(name) || self.macros.loose > 0 && ruby_hint(name).is_none())
            && self.is_call_shaped(self.pos)
    }

    /// Whether a macro with this name is visible here, or can be if it is not known yet.
    fn can_be_macro(&self, name: &str) -> bool {
        match self.macros.known {
            Macros::None => false,
            Macros::Any(names) => names.contains(name),
            Macros::Known(_) => self.macro_named(name, self.start()).is_some(),
        }
    }

    /// `at` is the number of the token with the name.
    pub(super) fn is_call_shaped(&self, at: usize) -> bool {
        let Some(next) = self.tokens.get(at + 1) else {
            return false;
        };
        match &next.kind {
            TokenKind::Op(Op::LParen) => !next.space_before || self.value_follows(at + 1),
            TokenKind::Keyword(Keyword::Do) => true,
            TokenKind::Op(Op::LBrace) => true,
            _ => self.value_follows(at + 1),
        }
    }

    /// The line itself, we are at the name.
    pub(super) fn macro_body_line(&mut self) -> Parsed<Expr> {
        self.enter()?;
        self.macros.statement_at = Some(self.pos);
        let line = self.with_do(true, Self::value)?;
        self.depth -= 1;
        Ok(line)
    }

    /// `timestamps` alone in the body of a type.
    pub(super) fn needs_parens(&self) -> Parsed<()> {
        let next = self.tokens.get(self.pos + 1).map(|t| &t.kind);
        if let Some(TokenKind::Name(name)) = self.peek()
            && matches!(next, None | Some(TokenKind::Newline))
            && self.can_be_macro(name)
        {
            let message = format!("write a call of a macro here with parentheses: `{name}()`");
            return fail(self.span(), message);
        }
        Ok(())
    }

    /// The call if the name before us is a macro.
    pub(super) fn macro_call(&mut self, name: &str) -> Parsed<Option<Expr>> {
        if !matches!(self.macros.known, Macros::Known(_)) {
            return Ok(None);
        }
        let first = self.pos - 1;
        let Some(id) = self.called(name, self.tokens[first].span)? else {
            return Ok(None);
        };
        self.whole_macro_call(id, name, first).map(Some)
    }

    /// The macro that a call by a bare name means.
    fn called(&self, name: &str, span: Span) -> Parsed<Option<usize>> {
        match self.macro_named(name, span.start) {
            Some(Meaning::Macro(id)) => Ok(Some(id)),
            Some(Meaning::Several(names)) => {
                let names: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
                let message = format!(
                    "several `use` have macro `{name}`, write its full name: {}",
                    names.join(" or ")
                );
                fail(span, message)
            }
            _ => Ok(None),
        }
    }

    /// `Spec.it "works" do ... end`, we are at the name. `first` is the number of the token where
    /// the chain starts.
    pub(super) fn full_macro_call(
        &mut self,
        first: usize,
        receiver: &Expr,
    ) -> Parsed<Option<Expr>> {
        match self.peek().cloned() {
            Some(TokenKind::Name(name)) => {
                let Some(id) = self.macro_of(receiver, &name, self.span())? else {
                    return Ok(None);
                };
                self.pos += 1;
                self.whole_macro_call(id, &name, first).map(Some)
            }
            Some(TokenKind::Str {
                tag: Some(tag),
                parts,
            }) => {
                let whole = self.span();
                let end = whole.start + tag.len();
                let span = Span { end, ..whole };
                let id = match self.macros.known {
                    Macros::Known(_) => self.macro_of(receiver, &tag, span)?,
                    Macros::Any(names) if names.contains(&tag) || is_word(&tag) => Some(0),
                    _ if self.macros.quote.is_some() => Some(0),
                    _ => None,
                };
                let Some(id) = id else {
                    return fail(span, no_tag(&tag));
                };
                self.tagged_call(id, &tag, &parts, first).map(Some)
            }
            _ => Ok(None),
        }
    }

    /// `sql"id = #{id}"`: a call of a macro with one argument.
    pub(super) fn tagged_string(&mut self, tag: &str, parts: &[StrPart]) -> Parsed<Expr> {
        let start = self.start();
        let name_span = Span {
            start,
            end: start + tag.len(),
        };
        self.note_outside(tag, name_span);
        let id = match self.macros.known {
            Macros::Known(_) => self.called(tag, name_span)?,
            // Which macro it is will be seen later.
            Macros::Any(names) if names.contains(tag) => Some(0),
            _ if self.macros.quote.is_some() => Some(0),
            _ => None,
        };
        let Some(id) = id else {
            return fail(name_span, self.with_macros(no_tag(tag), tag));
        };
        self.tagged_call(id, tag, parts, self.pos)
    }

    /// The call itself, we are at the string. `first` is the number of the token where it starts.
    fn tagged_call(
        &mut self,
        id: usize,
        tag: &str,
        parts: &[StrPart],
        first: usize,
    ) -> Parsed<Expr> {
        let string = self.span();
        let name_span = Span {
            start: string.start,
            end: string.start + tag.len(),
        };
        let string = Span {
            start: name_span.end,
            end: string.end,
        };
        let whole = Span {
            start: self.tokens[first].span.start,
            end: string.end,
        };
        let is_statement = self.macros.statement_at == Some(first);
        let calls = self.macros.calls.len();
        let pieces = self.string(parts)?;
        self.pos += 1;
        let value = Expr {
            kind: ExprKind::Str(pieces),
            span: string,
        };
        self.macros.calls.truncate(calls);
        if matches!(self.macros.known, Macros::Known(_)) {
            self.macros.calls.push(MacroCall {
                id,
                name: tag.to_string(),
                name_span,
                head: whole,
                whole,
                args: vec![MacroArg {
                    name: None,
                    value: value.clone(),
                    span: string,
                }],
                block: None,
                place: self.call_place(is_statement),
                in_type: is_statement
                    && !self.in_def
                    && !self.in_stop
                    && self.class_fields.is_some(),
            });
        }
        let kind = ExprKind::Call {
            receiver: None,
            safe: false,
            name: tag.to_string(),
            args: vec![ast::Arg { name: None, value }],
            block: None,
        };
        Ok(self.expr(whole.start, kind))
    }

    /// The name is already read.
    /// `first` is the number of the token where the call starts: `Spec` in `Spec.it`.
    fn whole_macro_call(&mut self, id: usize, name: &str, first: usize) -> Parsed<Expr> {
        let start = self.tokens[first].span.start;
        let name_span = self.tokens[self.pos - 1].span;
        let is_full = first < self.pos - 1;
        if !is_full
            && matches!(self.peek(), Some(TokenKind::Op(op)) if is_assign(*op) || *op == Op::Colon)
        {
            self.not_a_macro(name, name_span, "the variable")?;
            self.not_debugger(name, name_span, "the variable")?;
        }
        let is_statement = self.macros.statement_at == Some(first);
        let calls = self.macros.calls.len();
        let args = if self.at_op(Op::LParen) && !self.space_before() {
            self.pos += 1;
            self.with_do(true, |p| {
                let mut args = Vec::new();
                p.skip_newlines();
                while !p.eat_op(Op::RParen) {
                    p.macro_arg(&mut args)?;
                    p.comma_or(Op::RParen)?;
                }
                Ok(args)
            })?
        } else if self.command_at == Some(first)
            && self.space_before()
            && self.peek().is_some_and(starts_argument)
        {
            self.with_do(false, |p| {
                let mut args = Vec::new();
                loop {
                    p.macro_arg(&mut args)?;
                    if !p.eat_op(Op::Comma) {
                        return Ok(args);
                    }
                    p.skip_newlines();
                }
            })?
        } else {
            Vec::new()
        };
        let head = self.span_from(start);
        let block = self.macro_block(name)?;
        let whole = self.span_from(start);
        self.macros.calls.truncate(calls);
        self.macros.calls.push(MacroCall {
            id,
            name: name.to_string(),
            name_span,
            head,
            whole,
            args,
            block,
            place: self.call_place(is_statement),
            in_type: is_statement && !self.in_def && !self.in_stop && self.class_fields.is_some(),
        });
        let kind = ExprKind::Call {
            receiver: None,
            safe: false,
            name: name.to_string(),
            args: Vec::new(),
            block: None,
        };
        Ok(self.expr(start, kind))
    }

    /// We are after the call.
    fn call_place(&self, is_statement: bool) -> CallPlace {
        let next = self.tokens.get(self.after_newlines()).map(|t| &t.kind);
        if !is_statement || matches!(next, Some(TokenKind::Op(Op::Dot | Op::SafeDot))) {
            return CallPlace::Value;
        }
        match self.peek() {
            Some(TokenKind::Keyword(Keyword::If | Keyword::Unless)) => CallPlace::Guarded,
            None | Some(TokenKind::Newline) => CallPlace::Line,
            _ if self.at_body_end() => CallPlace::Line,
            _ => CallPlace::Value,
        }
    }

    fn macro_arg(&mut self, args: &mut Vec<MacroArg>) -> Parsed<()> {
        if self.at_op(Op::Star) {
            return self.unsupported("`*` in a call of a macro");
        }
        if self.at_op(Op::Amp) {
            return self.unsupported("`&` in a call of a macro");
        }
        let label = self.label()?;
        let name = match label {
            None => None,
            Some(name) => {
                let span = self.span();
                let known = |arg: &MacroArg| arg.name.as_ref().is_some_and(|(n, _)| *n == name);
                if args.iter().any(known) {
                    return fail(span, format!("argument `{name}` is given twice"));
                }
                if self.at_short_arg() {
                    let value = self.short_arg()?;
                    args.push(MacroArg {
                        name: Some((name, span)),
                        value,
                        span,
                    });
                    return Ok(());
                }
                self.pos += 2;
                Some((name, span))
            }
        };
        let start = self.start();
        let value = self.type_or_value()?;
        let span = self.span_from(start);
        if name.is_none() && args.last().is_some_and(|arg| arg.name.is_some()) {
            let message = "a positional argument after a named one is not allowed";
            return fail(span, message);
        }
        args.push(MacroArg { name, value, span });
        Ok(())
    }

    /// The code between `do` and `end`, if there is a block.
    fn macro_block(&mut self, name: &str) -> Parsed<Option<Span>> {
        if self.at_op(Op::LBrace) {
            let message = format!("a macro gets its block with `do`: `{name} do ... end`");
            return fail(self.span(), message);
        }
        if self.no_do || !self.at_keyword(Keyword::Do) {
            return Ok(None);
        }
        let open = self.bump_span();
        if self.at_op(Op::Pipe) {
            return self.unsupported("parameters of a block given to a macro");
        }
        let visible = self.locals.len();
        let first = self.pos;
        self.loose_body()?;
        let last = self.pos;
        if !self.at_closing_bracket() {
            self.close(open)?;
        } else {
            return self.unexpected();
        }
        self.forget_locals(visible, "the block");
        let is_code = |token: &&Token| token.kind != TokenKind::Newline;
        let mut inside = self.tokens[first..last].iter();
        let start = inside.find(is_code).map_or(open.end, |t| t.span.start);
        let mut inside = self.tokens[first..last].iter().rev();
        let end = inside.find(is_code).map_or(start, |t| t.span.end);
        Ok(Some(Span { start, end }))
    }
}

fn is_word(name: &str) -> bool {
    WORDS_FOR_MACROS.contains(&name)
}

fn no_tag(tag: &str) -> String {
    format!("there is no macro `{tag}`. If it is a function, a space is needed: `{tag} \"...\"`")
}
