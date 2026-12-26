//! What the editor learns from the text alone: indents, colors and what stands before the cursor.

use std::fmt::Write;

use dzyga_syntax::{Keyword, Op, StrPart, Token, TokenKind, indent, lex};

/// One level.
pub const INDENT: &str = "  ";

/// Words that start a type with its own `end`. The language has them only in this place.
const DECLARATIONS: [&str; 6] = [
    "actor",
    "error",
    "extend",
    "decorator",
    "matcher",
    "supervisor",
];

/// How many bodies and brackets are open at the end of this text.
pub fn depth(text: &str) -> usize {
    depth_of(text, &lex(text).tokens)
}

/// `tokens` are from this text.
fn depth_of(text: &str, tokens: &[Token]) -> usize {
    let is_one_line = |at| dzyga_syntax::is_one_line(tokens, at, |place| indent(text, place));
    let mut depth = 0_usize;
    for (at, token) in tokens.iter().enumerate() {
        match &token.kind {
            TokenKind::Op(Op::LParen | Op::LBracket | Op::LBrace) => depth += 1,
            TokenKind::Op(Op::RParen | Op::RBracket | Op::RBrace) => {
                depth = depth.saturating_sub(1);
            }
            _ if is_only_name(tokens, at) => {}
            TokenKind::Keyword(Keyword::Struct) if is_one_line(at) => {}
            TokenKind::Keyword(Keyword::End) => depth = depth.saturating_sub(1),
            _ if opens_body(tokens, at) => depth += 1,
            _ => {}
        }
    }
    depth
}

fn is_op(token: Option<&Token>, ops: &[Op]) -> bool {
    matches!(token, Some(Token { kind: TokenKind::Op(op), .. }) if ops.contains(op))
}

/// `x.class`, `def end` and `if: 1`: the word means nothing special here.
fn is_only_name(tokens: &[Token], at: usize) -> bool {
    let before = at.checked_sub(1).map(|before| &tokens[before]);
    let after = tokens.get(at + 1);
    is_op(before, &[Op::Dot, Op::SafeDot])
        || before.is_some_and(|token| token.kind == TokenKind::Keyword(Keyword::Def))
        || is_op(after, &[Op::Colon]) && after.is_some_and(|colon| !colon.space_before)
}

/// Whether this word needs its own `end`.
fn opens_body(tokens: &[Token], at: usize) -> bool {
    let before = at.checked_sub(1).map(|before| &tokens[before].kind);
    let is_first = matches!(before, None | Some(TokenKind::Newline));
    match &tokens[at].kind {
        // `abstract def` and `rust def` have no body.
        TokenKind::Keyword(Keyword::Def) => {
            !matches!(before, Some(TokenKind::Name(word)) if word == "abstract" || word == "rust")
        }
        TokenKind::Keyword(
            Keyword::Class
            | Keyword::Struct
            | Keyword::Enum
            | Keyword::Module
            | Keyword::Mixin
            | Keyword::Macro
            | Keyword::Quote
            | Keyword::While
            | Keyword::For
            | Keyword::Case
            | Keyword::Do
            | Keyword::Begin,
        ) => true,
        // `if` and `unless` at the end of a statement do not.
        TokenKind::Keyword(Keyword::If | Keyword::Unless) => match before {
            None | Some(TokenKind::Newline) => true,
            Some(TokenKind::Op(op)) => !matches!(
                op,
                Op::RParen | Op::RBracket | Op::RBrace | Op::Range | Op::RangeExclusive
            ),
            Some(TokenKind::Keyword(before)) => matches!(
                before,
                Keyword::Then | Keyword::Else | Keyword::Do | Keyword::Finally | Keyword::Begin
            ),
            _ => false,
        },
        // `sent = stub Http.get : String`
        TokenKind::Name(word) if word == "stub" => {
            matches!(
                tokens.get(at + 1).map(|token| &token.kind),
                Some(TokenKind::Const(_))
            )
        }
        TokenKind::Name(word) if DECLARATIONS.contains(&word.as_str()) => {
            // `single actor A` and `internal actor A`.
            let goes_after = |before: &str| match before {
                "internal" => true,
                "single" | "main" => word == "actor",
                _ => false,
            };
            let starts =
                is_first || matches!(before, Some(TokenKind::Name(word)) if goes_after(word));
            let next = tokens.get(at + 1).map(|token| &token.kind);
            starts && matches!(next, Some(TokenKind::Name(_) | TokenKind::Const(_)))
        }
        TokenKind::Name(word) if word == "config" || word == "patch" => {
            let next = tokens.get(at + 1).map(|token| &token.kind);
            is_first && matches!(next, Some(TokenKind::Const(_)))
        }
        TokenKind::Name(word) if word == "on" => {
            let next = tokens.get(at + 1).map(|token| &token.kind);
            is_first && matches!(next, Some(TokenKind::Symbol(_))) && is_in_config(&tokens[..at])
        }
        _ => false,
    }
}

/// Whether the text after these tokens is right in the body of `config`. There are no words with
/// their own `end` in it but `on`.
fn is_in_config(before: &[Token]) -> bool {
    let mut ends = 0;
    for (at, token) in before.iter().enumerate().rev() {
        match &token.kind {
            TokenKind::Keyword(Keyword::End) => ends += 1,
            TokenKind::Keyword(Keyword::True | Keyword::False | Keyword::Nil) => {}
            TokenKind::Keyword(_) => return false,
            TokenKind::Name(word) if word == "on" => {
                let next = before.get(at + 1).map(|token| &token.kind);
                ends -= i32::from(matches!(next, Some(TokenKind::Symbol(_))));
            }
            TokenKind::Name(word) if word == "config" && opens_body(before, at) => {
                return ends == 0;
            }
            _ => {}
        }
    }
    false
}

/// The indent of a new line after this text.
pub fn next_indent(before: &str) -> String {
    INDENT.repeat(depth(before))
}

/// What the line before the cursor becomes when this letter is typed, if the letter ends a word or
/// a bracket that stands one level out. `None` if the line is already there.
pub fn dedented(before: &str, letter: char) -> Option<String> {
    let start = before.rfind('\n').map_or(0, |at| at + 1);
    let word = format!("{}{letter}", &before[start..]);
    let own = word.trim_start_matches(' ');
    let is_closing = matches!(
        own,
        "end" | "else" | "elsif" | "rescue" | "finally" | ")" | "]" | "}"
    );
    if !is_closing || matches!(at_cursor(before).0, Around::Text) {
        return None;
    }
    let indent = INDENT.len() * depth(&before[..start]).saturating_sub(1);
    (word.len() - own.len() > indent).then(|| format!("{:indent$}{own}", ""))
}

/// The text with colors from the palette of the terminal.
pub fn colored(text: &str) -> String {
    let mut parts = Vec::new();
    color_tokens(&lex(text).tokens, &mut parts);
    let mut result = String::with_capacity(text.len() * 2);
    let mut end = 0;
    for (from, to, color) in parts {
        result += &text[end..from];
        let _ = write!(result, "\x1b[{color}m{}\x1b[0m", &text[from..to]);
        end = to;
    }
    result + &text[end..]
}

const MAGENTA: u8 = 35;
const GREEN: u8 = 32;
const CYAN: u8 = 36;
const YELLOW: u8 = 33;
const GRAY: u8 = 90;

/// Pieces of the text in order: where each one starts and ends, and its color.
fn color_tokens(tokens: &[Token], parts: &mut Vec<(usize, usize, u8)>) {
    for at in 0..tokens.len() {
        color_token(tokens, at, parts);
    }
}

fn color_token(tokens: &[Token], at: usize, parts: &mut Vec<(usize, usize, u8)>) {
    let span = tokens[at].span;
    let color = match &tokens[at].kind {
        TokenKind::Keyword(_) if !is_only_name(tokens, at) => MAGENTA,
        TokenKind::Name(_) if opens_body(tokens, at) => MAGENTA,
        TokenKind::Const(_) => YELLOW,
        TokenKind::Int(_) | TokenKind::Float(_) => CYAN,
        TokenKind::Symbol(_) => GREEN,
        TokenKind::Comment(_) => GRAY,
        TokenKind::Str { parts: inside, .. } => {
            let mut start = span.start;
            for part in inside {
                let StrPart::Code(code) = part else { continue };
                for (at, token) in code.iter().enumerate() {
                    parts.push((start, token.span.start, GREEN));
                    color_token(code, at, parts);
                    start = token.span.end;
                }
            }
            parts.push((start, span.end, GREEN));
            return;
        }
        _ => return,
    };
    parts.push((span.start, span.end, color));
}

/// What Tab has to complete.
#[derive(Debug, PartialEq)]
pub enum Around {
    /// Inside a string or a comment, or right after a number: nothing.
    Text,
    /// A name on its own.
    Name,
    /// A name after `.`, `?.` or `::`.
    After {
        dot: Op,
        /// The expression before it.
        receiver: std::ops::Range<usize>,
    },
}

/// Where the cursor at the end of this text is, and where the word before it starts.
pub fn at_cursor(before: &str) -> (Around, usize) {
    let lexed = lex(before);
    let end = before.len();
    let mut tokens = &lexed.tokens[..];
    let (mut last, start) = loop {
        let Some(last) = tokens.last().filter(|token| token.span.end == end) else {
            return (Around::Name, end);
        };
        match &last.kind {
            TokenKind::Str { parts, .. } => match parts.last() {
                // The code inside `#{` that is not closed yet.
                Some(StrPart::Code(code))
                    if code.last().is_some_and(|token| token.span.end == end) =>
                {
                    tokens = code;
                }
                _ => return (Around::Text, end),
            },
            TokenKind::Name(_) | TokenKind::Const(_) | TokenKind::Keyword(_) => {
                break (tokens.len() - 1, last.span.start);
            }
            TokenKind::Op(_) | TokenKind::Newline => break (tokens.len(), end),
            _ => return (Around::Text, end),
        }
    };
    let Some(dot) = last.checked_sub(1).map(|dot| &tokens[dot]) else {
        return (Around::Name, start);
    };
    let TokenKind::Op(op @ (Op::Dot | Op::SafeDot | Op::ColonColon)) = dot.kind else {
        return (Around::Name, start);
    };
    last -= 1;
    match receiver(&tokens[..last]) {
        // `::` with nothing before it: names from the top.
        _ if op == Op::ColonColon && is_root(tokens, last) => {
            let receiver = dot.span.start..dot.span.start;
            (Around::After { dot: op, receiver }, start)
        }
        Some(first) => {
            let receiver = tokens[first].span.start..dot.span.start;
            (Around::After { dot: op, receiver }, start)
        }
        None => (Around::Text, start),
    }
}

/// Whether this `::` starts a path: `::Http`, `puts ::Http`.
fn is_root(tokens: &[Token], at: usize) -> bool {
    let before = at.checked_sub(1).map(|before| &tokens[before]);
    !before.is_some_and(|before| {
        matches!(before.kind, TokenKind::Const(_)) && !tokens[at].space_before
    })
}

/// The first token of the expression that these tokens end with.
fn receiver(tokens: &[Token]) -> Option<usize> {
    let mut first = tokens.len();
    loop {
        first = operand(&tokens[..first])?;
        let before = first.checked_sub(1).map(|before| &tokens[before]);
        if is_op(before, &[Op::ColonColon]) && is_root(tokens, first - 1) {
            return Some(first - 1);
        }
        if !is_op(before, &[Op::Dot, Op::SafeDot, Op::ColonColon]) {
            return Some(first);
        }
        first -= 1;
    }
}

/// The same without what is before the last dot.
fn operand(tokens: &[Token]) -> Option<usize> {
    let mut at = tokens.len().checked_sub(1)?;
    loop {
        match &tokens[at].kind {
            TokenKind::Op(close @ (Op::RParen | Op::RBracket | Op::RBrace)) => {
                let open = opening(tokens, at)?;
                let before = open.checked_sub(1);
                // `f(1)`, `a[1]` and `f { ... }`, but `f [1]` and `f (1)` have their own values.
                let is_call = before.is_some_and(|before| {
                    let is_near = !tokens[open].space_before || *close == Op::RBrace;
                    is_near && ends_value(tokens, before)
                });
                match before {
                    Some(before) if is_call => at = before,
                    _ => return Some(open),
                }
            }
            TokenKind::Op(_) | TokenKind::Newline | TokenKind::Comment(_) => return None,
            TokenKind::Keyword(
                Keyword::SelfKw | Keyword::Nil | Keyword::True | Keyword::False | Keyword::Super,
            ) => return Some(at),
            TokenKind::Keyword(_) if !is_only_name(tokens, at) => return None,
            _ => return Some(at),
        }
    }
}

/// Whether arguments or a block can come right after this token.
fn ends_value(tokens: &[Token], at: usize) -> bool {
    match tokens[at].kind {
        TokenKind::Name(_) | TokenKind::Const(_) => true,
        TokenKind::Op(op) => matches!(op, Op::RParen | Op::RBracket | Op::RBrace),
        TokenKind::Keyword(_) => is_only_name(tokens, at),
        _ => false,
    }
}

/// The bracket that this one closes.
fn opening(tokens: &[Token], close: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for (at, token) in tokens[..=close].iter().enumerate().rev() {
        match token.kind {
            TokenKind::Op(Op::RParen | Op::RBracket | Op::RBrace) => depth += 1,
            TokenKind::Op(Op::LParen | Op::LBracket | Op::LBrace) => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// Names that this text itself gives values to: parameters and variables of an input that is not
/// finished. The second answer is whether the end of the text is inside a `def`, where variables
/// of the console are not visible.
pub fn own_names(before: &str) -> (Vec<String>, bool) {
    let tokens = lex(before).tokens;
    let mut names = Vec::new();
    let mut in_pipes = false;
    let mut last_def = None;
    for (at, token) in tokens.iter().enumerate() {
        let before = at.checked_sub(1).map(|before| &tokens[before]);
        match &token.kind {
            TokenKind::Op(Op::Pipe) => {
                let opens = before.is_some_and(|token| {
                    [TokenKind::Keyword(Keyword::Do), TokenKind::Op(Op::LBrace)]
                        .contains(&token.kind)
                });
                in_pipes = opens;
            }
            TokenKind::Keyword(Keyword::Def) => last_def = Some(at),
            TokenKind::Name(name) => {
                let is_loop =
                    before.is_some_and(|token| token.kind == TokenKind::Keyword(Keyword::For));
                let after = tokens.get(at + 1);
                let is_own = !is_op(before, &[Op::Dot, Op::SafeDot])
                    && is_op(after, &[Op::Colon, Op::Assign]);
                if in_pipes || is_loop || is_own {
                    names.push(name.clone());
                }
            }
            _ => {}
        }
    }
    let in_def = last_def.is_some_and(|at| depth_of(before, &tokens[at..]) > 0);
    (names, in_def)
}

#[cfg(test)]
mod tests;
