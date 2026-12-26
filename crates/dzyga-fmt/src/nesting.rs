//! What is inside what: how deep every line is and what every sign does.

use std::collections::HashSet;
use std::ops::Range;

use dzyga_syntax::{Keyword, Op, Token, TokenKind, is_one_line};

/// What a sign does where one sign can do several things.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Nothing special: spaces around it stay as they are.
    Plain,
    /// It belongs to the value after it: `-x`, `*items`, `&block`, `..5`.
    Prefix,
    /// It stands between two values.
    Between,
    /// `..` between two values.
    Range,
    /// `->` of a lambda.
    Lambda,
    BlockOpen,
    BlockClose,
    HashOpen,
    HashClose,
    /// `|` before the parameters of a block.
    ParamsOpen,
    ParamsClose,
    /// `:` between the name of a parameter or a function and its type.
    BeforeType,
}

pub struct Line {
    /// The numbers of its tokens, there is at least one.
    pub tokens: Range<usize>,
    /// How many empty lines are above it.
    pub blanks: usize,
    /// How deep it is, in steps of the indent.
    pub level: usize,
    /// If it is a branch, the first token of the `case` or `def` that it belongs to.
    pub branch_of: Option<usize>,
}

pub struct Nesting {
    pub lines: Vec<Line>,
    pub roles: Vec<Role>,
    /// Whether the token is in a `quote`. The tree says nothing about spaces there.
    pub quoted: Vec<bool>,
    /// Whether every `end` and every bracket has found its pair. If not, `level` means nothing.
    pub is_clear: bool,
}

/// `column` gives how far a token is from the start of its line. `locals` are the places where
/// variables are read.
pub fn read(
    tokens: &[Token],
    locals: &HashSet<usize>,
    indent_branches: bool,
    column: impl Fn(&Token) -> usize,
) -> Nesting {
    // How deep the line of this place is.
    let indent = |place: usize| {
        let at = tokens.partition_point(|token| token.span.start <= place) - 1;
        let is_end = |token: &Token| token.kind == TokenKind::Newline;
        let first = tokens[..at]
            .iter()
            .rposition(is_end)
            .map_or(0, |end| end + 1);
        column(&tokens[first])
    };
    let one_line = (0..tokens.len()).filter(|at| {
        tokens[*at].kind == TokenKind::Keyword(Keyword::Struct) && is_one_line(tokens, *at, indent)
    });
    let mut reader = Reader {
        tokens,
        one_line: one_line.collect(),
        locals,
        indent_branches,
        frames: Vec::new(),
        roles: vec![Role::Plain; tokens.len()],
        header: None,
        after_params: None,
        is_clear: true,
    };
    let mut quoted = vec![false; tokens.len()];
    let mut lines = split(tokens);
    // The last token with code in the lines above.
    let mut last = None;
    // Comments wait for the line of code below them.
    let mut waiting = Vec::new();
    for number in 0..lines.len() {
        let all = lines[number].tokens.clone();
        let code = all.clone().filter(|at| !is_comment(&tokens[*at]));
        let code: Vec<usize> = code.collect();
        let Some(first) = code.first().copied() else {
            waiting.push(number);
            continue;
        };
        let inside = reader.inside();
        let level = reader.level(first, last);
        for one in waiting.drain(..) {
            let is_deeper = column(&tokens[lines[one].tokens.start]) > column(&tokens[first]);
            let is_in_body = is_deeper && reader.leaves_body(first) || reader.closes(first);
            lines[one].level = if is_in_body { inside } else { level };
        }
        lines[number].level = level;
        if reader.at_branch(first) {
            lines[number].branch_of = reader.frames.last().map(|frame| frame.start);
        }
        reader.line(&code, last, level, &mut quoted);
        last = code.last().copied();
    }
    let inside = reader.inside();
    for one in waiting {
        lines[one].level = inside;
    }
    Nesting {
        lines,
        quoted,
        is_clear: reader.is_clear && reader.frames.is_empty(),
        roles: reader.roles,
    }
}

fn split(tokens: &[Token]) -> Vec<Line> {
    let mut lines = Vec::new();
    let (mut start, mut blanks) = (0, 0);
    for at in 0..=tokens.len() {
        if tokens.get(at).is_some_and(|t| t.kind != TokenKind::Newline) {
            continue;
        }
        if start == at {
            blanks += 1;
        } else {
            lines.push(Line {
                tokens: start..at,
                blanks,
                level: 0,
                branch_of: None,
            });
            blanks = 0;
        }
        start = at + 1;
    }
    lines
}

/// Something that is open: a bracket or a body with `end`.
struct Frame {
    kind: Kind,
    /// The number of the token that opens it.
    start: usize,
    /// The level of the line that the closing word or bracket goes back to.
    level: usize,
    /// We are after an `in` directly in it.
    in_branch: bool,
    /// Parentheses with names and their types: `def f(n : Int)`.
    has_types: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// `( )`, `[ ]` and `{ }` of a hash: values with commas between them.
    Values,
    /// `{ }` with statements.
    Block,
    /// A body with `end`.
    Body,
    Case,
    Config,
    Quote,
}

impl Kind {
    fn has_end(self) -> bool {
        !matches!(self, Self::Values | Self::Block)
    }
}

struct Reader<'a> {
    tokens: &'a [Token],
    /// Every `struct OrderId(Int)` without a body.
    one_line: HashSet<usize>,
    locals: &'a HashSet<usize>,
    indent_branches: bool,
    frames: Vec<Frame>,
    roles: Vec<Role>,
    /// We are after the word of a declaration like `def`, before its parameters. The number is how
    /// much is open there: the name can have its own parentheses, `def $("a#{b}")(n : Int)`.
    header: Option<usize>,
    /// The `)` of the last parameters with types.
    after_params: Option<usize>,
    is_clear: bool,
}

impl Reader<'_> {
    fn kind(&self, at: usize) -> Option<&TokenKind> {
        self.tokens.get(at).map(|token| &token.kind)
    }

    fn is_op(&self, at: usize, op: Op) -> bool {
        self.kind(at) == Some(&TokenKind::Op(op))
    }

    fn is_name(&self, at: usize, name: &str) -> bool {
        matches!(self.kind(at), Some(TokenKind::Name(found)) if found == name)
    }

    fn space_before(&self, at: usize) -> bool {
        self.tokens.get(at).is_some_and(|token| token.space_before)
    }

    /// The word, if it is a word of the language here and not a name: `if: 1`.
    fn keyword(&self, at: usize) -> Option<Keyword> {
        let is_label = self.is_op(at + 1, Op::Colon) && !self.space_before(at + 1);
        match self.kind(at) {
            // `a ? nil: b` does not exist, spaces are needed there.
            Some(TokenKind::Keyword(word)) if !is_label => Some(*word),
            _ => None,
        }
    }

    // Levels

    /// The level of a new statement or a new value here.
    fn inside(&self) -> usize {
        let Some(frame) = self.frames.last() else {
            return 0;
        };
        let branch = usize::from(frame.in_branch);
        branches(frame, self.indent_branches) + branch
    }

    /// Whether the line that starts here closes what is open.
    fn closes(&self, first: usize) -> bool {
        self.keyword(first) == Some(Keyword::End)
            || matches!(
                self.kind(first),
                Some(TokenKind::Op(Op::RParen | Op::RBracket | Op::RBrace))
            )
    }

    /// `else`, `rescue` and others: the body goes on after them.
    fn divides(&self, first: usize) -> bool {
        let word = self.keyword(first);
        matches!(
            word,
            Some(Keyword::Else | Keyword::Elsif | Keyword::Rescue | Keyword::Finally)
        )
    }

    fn at_branch(&self, first: usize) -> bool {
        self.keyword(first) == Some(Keyword::In)
    }

    fn leaves_body(&self, first: usize) -> bool {
        self.closes(first) || self.divides(first) || self.at_branch(first)
    }

    /// The level of the line that starts here. `last` is the last token with code above it.
    fn level(&mut self, first: usize, last: Option<usize>) -> usize {
        let (closes, divides) = (self.closes(first), self.divides(first));
        let at_branch = self.at_branch(first);
        let indent_branches = self.indent_branches;
        let Some(frame) = self.frames.last_mut() else {
            return usize::from(self.goes_on(first, last));
        };
        if closes || divides {
            if divides {
                frame.in_branch = false;
            }
            return frame.level;
        }
        if at_branch && frame.kind.has_end() {
            frame.in_branch = true;
            return branches(frame, indent_branches);
        }
        self.inside() + usize::from(self.goes_on(first, last))
    }

    /// Whether the line that starts here continues the one above.
    fn goes_on(&self, first: usize, last: Option<usize>) -> bool {
        if self.is_op(first, Op::Dot) || self.is_op(first, Op::SafeDot) {
            return true;
        }
        let Some(last) = last else {
            return false;
        };
        let in_values = self.frames.last().is_some_and(|f| f.kind == Kind::Values);
        match self.kind(last) {
            Some(TokenKind::Op(Op::Comma)) => !in_values,
            Some(TokenKind::Op(Op::Dot | Op::SafeDot)) => true,
            // `a ?` and `b :` of a condition, not the type `Int?` and not `name:`.
            Some(TokenKind::Op(Op::Question | Op::Colon)) => {
                self.space_before(last) || self.roles[last] == Role::BeforeType
            }
            _ => self.roles[last] == Role::Between,
        }
    }

    // Tokens

    /// Reads the tokens with code of one line.
    fn line(&mut self, code: &[usize], last: Option<usize>, level: usize, quoted: &mut [bool]) {
        let goes_on = self.goes_on(code[0], last);
        // Where a body opened in this line will be closed.
        let mut level = level;
        let start = code[0];
        let word = if goes_on {
            None
        } else {
            self.declaration(code)
        };
        self.header = None;
        for (i, &at) in code.iter().enumerate() {
            let before = i.checked_sub(1).map(|i| code[i]);
            quoted[at] = self.frames.iter().any(|frame| frame.kind == Kind::Quote);
            if let Some(kind) = self.opened(at, before) {
                self.open(kind, at, level);
            } else if word == Some(at) || self.at_stub(at) {
                let is_config = self.is_name(at, "config");
                self.open(if is_config { Kind::Config } else { Kind::Body }, at, level);
                let words = ["decorator", "matcher", "stub"];
                if words.iter().any(|word| self.is_name(at, word)) {
                    self.header = Some(self.frames.len());
                }
            } else if self.keyword(at) == Some(Keyword::End) {
                level = self.close(Kind::has_end, level, start == at);
                quoted[at] = self.frames.iter().any(|frame| frame.kind == Kind::Quote);
            } else {
                self.sign(at, before, &mut level, start);
            }
            // `abstract def` opens nothing.
            if self.keyword(at) == Some(Keyword::Def) {
                self.header = Some(self.frames.len());
            }
        }
    }

    fn open(&mut self, kind: Kind, start: usize, level: usize) {
        self.frames.push(Frame {
            kind,
            start,
            level,
            in_branch: false,
            has_types: false,
        });
    }

    /// Closes the last frame and returns the level for what is opened after it in the same line.
    fn close(&mut self, fits: impl Fn(Kind) -> bool, level: usize, is_first: bool) -> usize {
        match self.frames.pop() {
            Some(frame) if fits(frame.kind) => {
                if is_first {
                    level
                } else {
                    frame.level.min(level)
                }
            }
            _ => {
                self.is_clear = false;
                level
            }
        }
    }

    /// What the word opens, if after it there is a body with `end`.
    fn opened(&self, at: usize, before: Option<usize>) -> Option<Kind> {
        Some(match self.keyword(at)? {
            Keyword::Struct if self.one_line.contains(&at) => return None,
            Keyword::Class
            | Keyword::Struct
            | Keyword::Enum
            | Keyword::Module
            | Keyword::Mixin
            | Keyword::Macro
            | Keyword::While
            | Keyword::For
            | Keyword::Do
            | Keyword::Begin => Kind::Body,
            Keyword::Def
                if !before
                    .is_some_and(|at| self.is_name(at, "abstract") || self.is_name(at, "rust")) =>
            {
                Kind::Body
            }
            Keyword::Quote => Kind::Quote,
            Keyword::Case => Kind::Case,
            Keyword::If | Keyword::Unless if self.starts_value(before) => Kind::Body,
            _ => return None,
        })
    }

    /// Whether `if` after this token is a whole condition with `end` and not `x if y`.
    fn starts_value(&self, before: Option<usize>) -> bool {
        let Some(before) = before else {
            return true;
        };
        match self.kind(before) {
            Some(TokenKind::Keyword(word)) => matches!(
                word,
                Keyword::Then
                    | Keyword::Else
                    | Keyword::Do
                    | Keyword::Begin
                    | Keyword::Raise
                    | Keyword::Rescue
                    | Keyword::If
                    | Keyword::Unless
                    | Keyword::Elsif
                    | Keyword::While
                    | Keyword::Case
                    | Keyword::In
            ),
            Some(TokenKind::Op(Op::Range | Op::RangeExclusive)) => false,
            Some(TokenKind::Op(_)) => !self.ends_value(before),
            _ => false,
        }
    }

    /// The word of a declaration at the start of the line that has a body without `do`.
    fn declaration(&self, code: &[usize]) -> Option<usize> {
        let is_mark = |at: &usize| {
            ["private", "internal", "single", "main"]
                .iter()
                .any(|word| self.is_name(*at, word))
        };
        let at = *code.iter().find(|at| !is_mark(at))?;
        let Some(TokenKind::Name(word)) = self.kind(at) else {
            return None;
        };
        if !self.space_before(at + 1) {
            return None;
        }
        let in_def = self.frames.last().map(|frame| frame.kind);
        let name = self.after_root(at + 1);
        let next = self.kind(name)?;
        let is_type = matches!(next, TokenKind::Const(_));
        let after = self.kind(name + 1);
        let is_member = matches!(
            after,
            Some(TokenKind::Op(Op::Dot | Op::SafeDot | Op::LBracket))
        );
        let is_list = after == Some(&TokenKind::Op(Op::Comma));
        let is_header = matches!(
            after,
            None | Some(TokenKind::Newline | TokenKind::Comment(_))
        ) || self.is_op(at + 2, Op::LParen) && !self.space_before(at + 2);
        let opens = match word.as_str() {
            "actor" | "error" | "supervisor" => is_type && !is_member && !is_list,
            "config" | "patch" => is_type && !is_member,
            "extend" => is_type && !is_member && !is_list,
            "decorator" | "matcher" => matches!(next, TokenKind::Name(_)) && is_header,
            "on" => matches!(next, TokenKind::Symbol(_)) && in_def == Some(Kind::Config),
            _ => false,
        };
        opens.then_some(at)
    }

    /// The number of the token after `::` that starts a path from the top: `::Http`.
    fn after_root(&self, at: usize) -> usize {
        let is_root = self.is_op(at, Op::ColonColon) && !self.space_before(at + 1);
        at + usize::from(is_root)
    }

    /// `stub Http.get(...)`. It can stand after `=`.
    fn at_stub(&self, at: usize) -> bool {
        if !self.is_name(at, "stub")
            || !self.space_before(at + 1)
            || self.locals.contains(&self.tokens[at].span.start)
        {
            return false;
        }
        let mut at = self.after_root(at + 1);
        if !matches!(self.kind(at), Some(TokenKind::Const(_))) {
            return false;
        }
        while self.is_op(at + 1, Op::ColonColon)
            && matches!(self.kind(at + 2), Some(TokenKind::Const(_)))
        {
            at += 2;
        }
        self.is_op(at + 1, Op::Dot) && matches!(self.kind(at + 2), Some(TokenKind::Name(_)))
    }

    /// Finds out what a sign does. `before` is the token to the left in the same line.
    fn sign(&mut self, at: usize, before: Option<usize>, level: &mut usize, start: usize) {
        let Some(TokenKind::Op(op)) = self.kind(at) else {
            return;
        };
        let op = *op;
        if self.is_method_name(at) {
            return;
        }
        let after_value = before.is_some_and(|before| self.ends_value(before));
        let is_first = start == at;
        self.roles[at] = match op {
            Op::LParen | Op::LBracket => {
                let has_types = op == Op::LParen && self.starts_types(at, before, start);
                self.open(Kind::Values, at, *level);
                if let Some(frame) = self.frames.last_mut() {
                    frame.has_types = has_types;
                }
                Role::Plain
            }
            Op::LBrace => {
                let is_block = after_value || before.is_some_and(|b| self.is_op(b, Op::Arrow));
                let (kind, role) = match is_block {
                    true => (Kind::Block, Role::BlockOpen),
                    false => (Kind::Values, Role::HashOpen),
                };
                self.open(kind, at, *level);
                role
            }
            Op::RParen | Op::RBracket => {
                if self.frames.last().is_some_and(|frame| frame.has_types) {
                    self.after_params = Some(at);
                }
                *level = self.close(|kind| kind == Kind::Values, *level, is_first);
                Role::Plain
            }
            Op::RBrace => {
                let is_block = self.frames.last().is_some_and(|f| f.kind == Kind::Block);
                *level = self.close(|kind| !kind.has_end(), *level, is_first);
                if is_block {
                    Role::BlockClose
                } else {
                    Role::HashClose
                }
            }
            Op::Pipe => self.pipe(before),
            Op::Bang | Op::Tilde => Role::Prefix,
            Op::Arrow => {
                let after_name = before
                    .is_some_and(|before| matches!(self.kind(before), Some(TokenKind::Name(_))));
                if after_value && !after_name {
                    Role::Between
                } else {
                    Role::Lambda
                }
            }
            Op::Range | Op::RangeExclusive if after_value => Role::Range,
            Op::Range | Op::RangeExclusive => Role::Prefix,
            Op::Minus | Op::Star | Op::Amp => {
                if after_value && !self.is_argument(op, at, before) {
                    Role::Between
                } else {
                    Role::Prefix
                }
            }
            Op::Colon if self.is_before_type(at, before) => {
                self.header = None;
                Role::BeforeType
            }
            // `def f = g(a: 1)`
            Op::Assign => {
                self.header = None;
                Role::Between
            }
            Op::Comma
            | Op::Dot
            | Op::SafeDot
            | Op::Colon
            | Op::ColonColon
            | Op::Question
            | Op::Dollar
            | Op::At => Role::Plain,
            _ => Role::Between,
        };
    }

    fn at_header(&self) -> bool {
        self.header == Some(self.frames.len())
    }

    /// Whether there are names with types in these parentheses: parameters or the data of a variant
    /// of an `enum`.
    fn starts_types(&mut self, at: usize, before: Option<usize>, start: usize) -> bool {
        let Some(before) = before else {
            return false;
        };
        if self.at_header() {
            if self.is_op(before, Op::Dollar) {
                return false;
            }
            self.header = None;
            return true;
        }
        let in_enum = self.frames.last().is_some_and(|frame| {
            self.kind(frame.start) == Some(&TokenKind::Keyword(Keyword::Enum))
        });
        let is_variant = in_enum
            && before == start
            && !self.space_before(at)
            && matches!(self.kind(before), Some(TokenKind::Name(_)));
        is_variant || self.is_op(before, Op::Arrow)
    }

    /// In these places both `n: Int` and `n : Int` are a name and its type. In others a colon without
    /// a space is a mistake or the name of an argument: `f(n: 1)`.
    fn is_before_type(&self, at: usize, before: Option<usize>) -> bool {
        let is_table = at >= 2
            && self.is_name(at - 2, "shared")
            && matches!(self.kind(at - 1), Some(TokenKind::Const(_)));
        self.at_header()
            || is_table
            || before.is_some() && before == self.after_params
            || self.frames.last().is_some_and(|frame| frame.has_types)
    }

    /// `puts -x` and `each &block`: the sign is glued only to what is after it, and the name before
    /// it is not a variable.
    fn is_argument(&self, op: Op, at: usize, before: Option<usize>) -> bool {
        let is_call = before.is_some_and(|before| {
            matches!(self.kind(before), Some(TokenKind::Name(_)))
                && !self.locals.contains(&self.tokens[before].span.start)
        });
        op != Op::Star
            && is_call
            && self.space_before(at)
            && !self.space_before(at + 1)
            && self.kind(at + 1) != Some(&TokenKind::Newline)
    }

    /// `|` opens the parameters of a block, closes them or stands between two values.
    fn pipe(&self, before: Option<usize>) -> Role {
        let Some(before) = before else {
            return Role::Between;
        };
        if self.roles[before] == Role::BlockOpen || self.keyword(before) == Some(Keyword::Do) {
            return Role::ParamsOpen;
        }
        let mut open = 0_usize;
        for at in (0..=before).rev() {
            match self.kind(at) {
                Some(TokenKind::Newline) => return Role::Between,
                Some(TokenKind::Op(Op::RParen)) => open += 1,
                Some(TokenKind::Op(Op::LParen)) if open == 0 => return Role::Between,
                Some(TokenKind::Op(Op::LParen)) => open -= 1,
                Some(TokenKind::Op(Op::Comma)) | Some(TokenKind::Name(_)) => {}
                Some(TokenKind::Op(Op::Pipe)) if self.roles[at] == Role::ParamsOpen => {
                    return Role::ParamsClose;
                }
                _ => return Role::Between,
            }
        }
        Role::Between
    }

    /// The sign is a part of a name after `def` or a dot: `def ==(other)`, `def email=(value)`.
    fn is_method_name(&self, at: usize) -> bool {
        let is_def = |at: Option<usize>| {
            at.is_some_and(|at| {
                self.kind(at) == Some(&TokenKind::Keyword(Keyword::Def)) || self.is_op(at, Op::Dot)
            })
        };
        let Some(before) = at.checked_sub(1) else {
            return false;
        };
        if self.is_op(at, Op::LParen) {
            return false;
        }
        let is_setter = self.is_op(at, Op::Assign)
            && !self.space_before(at)
            && matches!(self.kind(before), Some(TokenKind::Name(_)))
            && self.kind(self.def_before(before)) == Some(&TokenKind::Keyword(Keyword::Def));
        let is_index = [1, 2].iter().any(|back| {
            let first = at.checked_sub(*back);
            first.is_some_and(|first| {
                self.is_op(first, Op::LBracket)
                    && self.is_op(first + 1, Op::RBracket)
                    && is_def(first.checked_sub(1))
            })
        });
        is_def(Some(before)) || is_setter || is_index
    }

    /// The token before a method name and `self.`.
    fn def_before(&self, name: usize) -> usize {
        match name.checked_sub(1) {
            Some(dot) if self.is_op(dot, Op::Dot) => dot.saturating_sub(2),
            Some(before) => before,
            None => name,
        }
    }

    /// Whether a value or a type ends with this token.
    fn ends_value(&self, at: usize) -> bool {
        match self.kind(at) {
            Some(TokenKind::Keyword(word)) => matches!(
                word,
                Keyword::End
                    | Keyword::Nil
                    | Keyword::True
                    | Keyword::False
                    | Keyword::SelfKw
                    | Keyword::Super
            ),
            Some(TokenKind::Op(Op::RParen | Op::RBracket | Op::RBrace)) => true,
            // The type `Int?`.
            Some(TokenKind::Op(Op::Question)) => !self.space_before(at),
            Some(TokenKind::Op(_) | TokenKind::Newline | TokenKind::Comment(_)) | None => false,
            Some(_) => true,
        }
    }
}

/// The level of `in` directly in this frame.
fn branches(frame: &Frame, indent_branches: bool) -> usize {
    let is_flat = frame.kind == Kind::Case && !indent_branches;
    frame.level + usize::from(!is_flat)
}

fn is_comment(token: &Token) -> bool {
    matches!(token.kind, TokenKind::Comment(_))
}
