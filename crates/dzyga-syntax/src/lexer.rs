use crate::{Error, Keyword, Op, Span, StrPart, Token, TokenKind};

/// How many strings with `#{}` can be nested in each other.
const MAX_NESTING: usize = 64;

/// Between the name of a variable from a macro and its number. Nobody can write it in a program.
pub const MARK: char = '\u{E000}';

pub struct Lexed {
    pub tokens: Vec<Token>,
    pub errors: Vec<Error>,
    /// All errors are only about the text having ended: a `"""` or an interpolation in it is not
    /// closed.
    pub unfinished: bool,
}

/// Splits a program into tokens. Goes on after an error to show all of them at once.
pub fn lex(source: &str) -> Lexed {
    lex_at(source, 0)
}

/// The same for a file that starts at `base`: all places are counted from there.
pub fn lex_at(source: &str, base: usize) -> Lexed {
    lex_as(source, base, false)
}

/// The same. A text that came from macros can have names with `MARK`, and `#{}` in it can go on to
/// a new line.
pub(crate) fn lex_as(source: &str, base: usize, is_expanded: bool) -> Lexed {
    let mut lexer = Lexer {
        is_expanded,
        source,
        base,
        pos: 0,
        nesting: 0,
        errors: Vec::new(),
        ran_out: 0,
    };
    let (tokens, _) = lexer.tokens(Until::Eof);
    Lexed {
        tokens,
        unfinished: lexer.ran_out > 0 && lexer.ran_out == lexer.errors.len(),
        errors: lexer.errors,
    }
}

/// Where the code that we are reading now ends.
#[derive(Clone, Copy, PartialEq)]
enum Until {
    Eof,
    /// The closing bracket of `#{}`.
    Brace {
        /// In a string with single `"` quotes the interpolation does not go on to a new line.
        single_line: bool,
    },
}

struct Lexer<'a> {
    is_expanded: bool,
    source: &'a str,
    /// The start of the file among the others.
    base: usize,
    /// The place in `source`.
    pos: usize,
    nesting: usize,
    errors: Vec<Error>,
    /// How many of these errors more text would fix.
    ran_out: usize,
}

impl<'a> Lexer<'a> {
    /// The second value: whether we reached the end given in `until`.
    fn tokens(&mut self, until: Until) -> (Vec<Token>, bool) {
        let mut tokens: Vec<Token> = Vec::new();
        let mut braces = 0;
        loop {
            let before_space = self.pos;
            self.eat_while(|c| c == ' ' || c == '\t');
            let start = self.pos;
            let Some(c) = self.peek() else {
                return (tokens, until == Until::Eof);
            };
            if let Until::Brace { single_line } = until {
                if c == '}' && braces == 0 {
                    return (tokens, true);
                }
                if single_line && self.newline_len() > 0 {
                    return (tokens, false);
                }
            }
            let Some(kind) = self.token(c, tokens.last()) else {
                continue;
            };
            match kind {
                TokenKind::Op(Op::LBrace) => braces += 1,
                TokenKind::Op(Op::RBrace) if braces > 0 => braces -= 1,
                _ => {}
            }
            tokens.push(Token {
                kind,
                span: self.span_from(start),
                space_before: before_space != start,
            });
        }
    }

    /// Reads one token. `None`: there is an error here, it is already recorded.
    fn token(&mut self, c: char, prev: Option<&Token>) -> Option<TokenKind> {
        let newline = self.newline_len();
        if newline > 0 {
            self.pos += newline;
            return Some(TokenKind::Newline);
        }
        match c {
            '#' => {
                let start = self.pos;
                while self.peek().is_some() && self.newline_len() == 0 {
                    self.bump();
                }
                Some(TokenKind::Comment(self.source[start..self.pos].to_string()))
            }
            '"' => Some(self.string(None)),
            '0'..='9' => self.number(),
            ':' if self.starts_symbol(prev) => {
                self.bump();
                Some(TokenKind::Symbol(self.name().to_string()))
            }
            c if is_name_start(c) => Some(self.word(prev)),
            c if c.is_alphabetic() => {
                let start = self.pos;
                self.eat_while(|c| c.is_alphanumeric() || c == '_');
                let name = &self.source[start..self.pos];
                self.error(
                    start,
                    format!("names are written in Latin letters, found `{name}`"),
                );
                None
            }
            _ => self.op(),
        }
    }

    fn word(&mut self, prev: Option<&Token>) -> TokenKind {
        let name = self.name();
        // After a dot and after `def` any word is a name. The exception: `def self.guest`.
        let any_word_is_name = match prev.map(|t| &t.kind) {
            Some(TokenKind::Op(Op::Dot | Op::SafeDot)) => true,
            Some(TokenKind::Keyword(Keyword::Def)) => {
                !(name == "self" && self.rest().starts_with('.'))
            }
            _ => false,
        };
        if !any_word_is_name && let Some(keyword) = Keyword::ALL.iter().find(|k| k.text() == name) {
            return TokenKind::Keyword(*keyword);
        }
        if name.starts_with(|c: char| c.is_ascii_uppercase()) {
            return TokenKind::Const(name.to_string());
        }
        if self.peek() == Some('"') && !name.ends_with(['?', '!']) {
            return self.string(Some(name.to_string()));
        }
        TokenKind::Name(name.to_string())
    }

    /// A name together with `?` or `!` at the end.
    fn name(&mut self) -> &'a str {
        let start = self.pos;
        self.eat_while(is_name_char);
        if self.is_expanded && self.peek() == Some(MARK) {
            self.bump();
            self.eat_while(|c| c.is_ascii_digit());
        }
        // For types `?` is a separate sign: `User?`.
        if !self.source[start..].starts_with(|c: char| c.is_ascii_uppercase()) {
            let mut rest = self.rest().chars();
            match (rest.next(), rest.next()) {
                // `x?.y` is a safe call, `x??y` is a default value.
                (Some('?'), Some('.' | '?')) => {}
                // `a!=b` is a comparison.
                (Some('!'), Some('=')) => {}
                (Some('?' | '!'), _) => self.pos += 1,
                _ => {}
            }
        }
        let source = self.source;
        &source[start..self.pos]
    }

    /// `:ok` is a symbol, but in `name: 1` and `a::b` the colon is separate.
    fn starts_symbol(&self, prev: Option<&Token>) -> bool {
        let glued_to_value = prev.is_some_and(|t| {
            t.span.end == self.base + self.pos
                && matches!(
                    t.kind,
                    TokenKind::Name(_)
                        | TokenKind::Const(_)
                        | TokenKind::Keyword(_)
                        | TokenKind::Str { .. }
                        | TokenKind::Op(Op::RParen | Op::RBracket)
                )
        });
        !glued_to_value && self.rest()[1..].starts_with(is_name_start)
    }

    fn number(&mut self) -> Option<TokenKind> {
        let start = self.pos;
        for (prefix, radix) in [("0x", 16), ("0b", 2), ("0o", 8)] {
            if self.rest().starts_with(prefix) {
                return self.prefixed(prefix, radix);
            }
        }
        self.eat_while(|c| c.is_ascii_digit() || c == '_');
        // A float only if there is a digit after the dot: otherwise it is `1..5` or `1.minutes`.
        let mut rest = self.rest().chars();
        let mut float = rest.next() == Some('.') && rest.next().is_some_and(|c| c.is_ascii_digit());
        if float {
            self.bump();
            self.eat_while(|c| c.is_ascii_digit() || c == '_');
        }
        // The exponent: `1e5`, `1.5e-3`.
        if let Some(power) = self.rest().strip_prefix('e') {
            let digits = power.strip_prefix(['-', '+']).unwrap_or(power);
            if digits.starts_with(|c: char| c.is_ascii_digit()) {
                float = true;
                self.pos += self.rest().len() - digits.len();
                self.eat_while(|c| c.is_ascii_digit() || c == '_');
            }
        }
        let text = self.number_text(start)?;
        let digits = text.replace('_', "");
        if matches!(digits.as_bytes(), [b'0', b'0'..=b'9', ..]) {
            self.extra_zero(start, &digits, float);
            return None;
        }
        if float {
            let value: f64 = digits.parse().expect("a float");
            if value.is_infinite() {
                self.error(start, "the float is too big");
                return None;
            }
            return Some(TokenKind::Float(value));
        }
        self.int(start, &digits, 10)
    }

    /// In Ruby `010` is 8, in other languages it is 10. So there is no such notation.
    fn extra_zero(&mut self, start: usize, digits: &str, float: bool) {
        let whole = digits.find(|c: char| !c.is_ascii_digit());
        let (whole, tail) = digits.split_at(whole.unwrap_or(digits.len()));
        let short = match whole.trim_start_matches('0') {
            "" => "0",
            short => short,
        };
        let octal = !float && short != "0" && short.bytes().all(|c| c < b'8');
        let advice = if octal {
            format!(" or, for an octal number, `0o{short}`")
        } else {
            String::new()
        };
        self.error(
            start,
            format!("extra zero at the start of the number, write `{short}{tail}`{advice}"),
        );
    }

    /// A number with `0x`, `0b` or `0o` at the start.
    fn prefixed(&mut self, prefix: &str, radix: u32) -> Option<TokenKind> {
        let start = self.pos;
        self.pos += prefix.len();
        let digits_start = self.pos;
        self.eat_while(|c| c.is_digit(radix) || c == '_');
        if self.pos == digits_start && !self.peek().is_some_and(char::is_alphanumeric) {
            self.error(start, format!("digits are needed after `{prefix}`"));
            return None;
        }
        let text = self.number_text(start)?;
        self.int(start, &text[prefix.len()..].replace('_', ""), radix)
    }

    /// The text of the number if nothing is stuck to it and every `_` is in the right place.
    fn number_text(&mut self, start: usize) -> Option<&'a str> {
        let source = self.source;
        if self.peek().is_some_and(char::is_alphanumeric) {
            self.eat_while(|c| c.is_alphanumeric() || c == '_');
            let text = &source[start..self.pos];
            self.error(start, format!("cannot read number `{text}`"));
            return None;
        }
        let text = &source[start..self.pos];
        let hex = text.strip_prefix("0x");
        let is_digit = |c: char| c.is_digit(if hex.is_some() { 16 } else { 10 });
        let digits = hex.or(text.strip_prefix("0b")).or(text.strip_prefix("0o"));
        let mut parts = digits.unwrap_or(text).split('_').peekable();
        let mut first = true;
        while let Some(part) = parts.next() {
            let bad_start = !first && !part.starts_with(is_digit);
            let bad_end = parts.peek().is_some() && !part.ends_with(is_digit);
            if bad_start || bad_end {
                self.error(start, "`_` in a number is only allowed between digits");
                return None;
            }
            first = false;
        }
        Some(text)
    }

    fn int(&mut self, start: usize, digits: &str, radix: u32) -> Option<TokenKind> {
        match u64::from_str_radix(digits, radix) {
            Ok(value) => Some(TokenKind::Int(value)),
            Err(_) => {
                self.error(start, "the integer is too big");
                None
            }
        }
    }

    fn op(&mut self) -> Option<TokenKind> {
        let start = self.pos;
        // There are no such operators, but other languages have them. Otherwise we would read two
        // signs.
        for (text, message) in [
            ("||=", "there is no `||=` operator, write `??=`"),
            ("**", "there is no `**` operator"),
            ("&.", "there is no `&.` operator, write `?.`"),
            (
                "=~",
                "there is no `=~` operator. `~` flips the bits, it needs a space before it: `x = \
                 ~y`",
            ),
            ("!~", "there is no `!~` operator"),
        ] {
            if self.rest().starts_with(text) {
                self.pos += text.len();
                self.error(start, message);
                return None;
            }
        }
        if let Some(op) = Op::ALL.iter().find(|op| self.rest().starts_with(op.text())) {
            self.pos += op.text().len();
            return Some(TokenKind::Op(*op));
        }
        let c = self.bump()?;
        let message = match c {
            '\'' => "strings are written in double quotes".to_string(),
            c if c.is_control() || c.is_whitespace() => {
                format!("extra character U+{:04X}", c as u32)
            }
            c => format!("unexpected character `{c}`"),
        };
        self.error(start, message);
        None
    }

    fn string(&mut self, tag: Option<String>) -> TokenKind {
        let open = self.pos;
        let triple = self.rest().starts_with("\"\"\"");
        let quote = if triple { "\"\"\"" } else { "\"" };
        self.pos += quote.len();

        let mut parts = Vec::new();
        let mut text = String::new();
        let mut indents = Vec::new();
        if triple && self.newline_len() > 0 {
            self.pos += self.newline_len();
            indents.push(self.indent(parts.len(), &mut text));
        }
        loop {
            if self.rest().starts_with(quote) {
                self.pos += quote.len();
                break;
            }
            let newline = self.newline_len();
            if self.peek().is_none() || (newline > 0 && !triple) {
                self.ran_out += usize::from(triple);
                self.errors.push(Error {
                    span: self.span(open, open + quote.len()),
                    message: format!("the string is not closed, `{quote}` is needed"),
                });
                break;
            }
            if newline > 0 {
                self.pos += newline;
                text.push('\n');
                indents.push(self.indent(parts.len(), &mut text));
            } else if self.rest().starts_with("#{") {
                parts.push(StrPart::Text(std::mem::take(&mut text)));
                parts.push(StrPart::Code(
                    self.interpolation(!triple && !self.is_expanded),
                ));
            } else if self.peek() == Some('\\') {
                self.escape(&mut text);
            } else {
                text.extend(self.bump());
            }
        }
        parts.push(StrPart::Text(text));
        remove_indent(&mut parts, &indents);
        parts.retain(|part| !matches!(part, StrPart::Text(text) if text.is_empty()));
        TokenKind::Str { tag, parts }
    }

    fn interpolation(&mut self, single_line: bool) -> Vec<Token> {
        let start = self.pos;
        self.pos += "#{".len();
        if self.nesting == MAX_NESTING {
            self.error(start, "too many nested strings");
            self.pos = self.source.len();
            return Vec::new();
        }
        self.nesting += 1;
        let (tokens, closed) = self.tokens(Until::Brace { single_line });
        self.nesting -= 1;
        if closed {
            self.pos += "}".len();
        } else {
            self.ran_out += usize::from(!single_line);
            self.errors.push(Error {
                span: self.span(start, start + "#{".len()),
                message: "the interpolation is not closed, `}` is needed".to_string(),
            });
        }
        tokens
    }

    fn escape(&mut self, text: &mut String) {
        let start = self.pos;
        self.bump();
        if self.newline_len() > 0 {
            self.error(start, "a character is needed after `\\`");
            return;
        }
        match self.bump() {
            Some('n') => text.push('\n'),
            Some('r') => text.push('\r'),
            Some('t') => text.push('\t'),
            Some(c @ ('"' | '\\' | '#')) => text.push(c),
            Some(c) => self.error(
                start,
                format!("unknown `\\{c}`, there are `\\n`, `\\r`, `\\t`, `\\\"`, `\\\\` and `\\#`"),
            ),
            // `string` will notice the unclosed string.
            None => {}
        }
    }

    /// Reads the indent at the start of a line inside `"""` and remembers where it is.
    fn indent(&mut self, part: usize, text: &mut String) -> Indent {
        let start = self.pos;
        self.eat_while(|c| c == ' ' || c == '\t');
        let offset = text.len();
        text.push_str(&self.source[start..self.pos]);
        Indent {
            part,
            offset,
            len: self.pos - start,
            blank: self.newline_len() > 0 || self.rest().starts_with("\"\"\""),
            last: self.rest().starts_with("\"\"\""),
        }
    }

    fn rest(&self) -> &'a str {
        &self.source[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn eat_while(&mut self, accept: impl Fn(char) -> bool) {
        while self.peek().is_some_and(&accept) {
            self.bump();
        }
    }

    /// The length of the line break at this place, 0 if there is none.
    fn newline_len(&self) -> usize {
        match self.rest().as_bytes() {
            [b'\n', ..] => 1,
            [b'\r', b'\n', ..] => 2,
            _ => 0,
        }
    }

    fn span_from(&self, start: usize) -> Span {
        self.span(start, self.pos)
    }

    /// The place among all files from the place in `source`.
    fn span(&self, start: usize, end: usize) -> Span {
        Span {
            start: self.base + start,
            end: self.base + end,
        }
    }

    fn error(&mut self, start: usize, message: impl Into<String>) {
        self.errors.push(Error {
            span: self.span_from(start),
            message: message.into(),
        });
    }
}

/// The indent of one line inside `"""`.
struct Indent {
    part: usize,
    offset: usize,
    len: usize,
    /// The line has only spaces, or `"""` comes right after.
    blank: bool,
    /// The spaces before the closing `"""` are not a part of the text.
    last: bool,
}

/// Removes the indent shared by all lines that are not empty.
fn remove_indent(parts: &mut [StrPart], indents: &[Indent]) {
    let filled = indents.iter().filter(|i| !i.blank);
    let common = filled.map(|i| i.len).min().unwrap_or(0);
    // From the end, so that the places of the earlier indents do not shift.
    for indent in indents.iter().rev() {
        if let StrPart::Text(text) = &mut parts[indent.part] {
            let len = if indent.last {
                indent.len
            } else {
                indent.len.min(common)
            };
            text.replace_range(indent.offset..indent.offset + len, "");
        }
    }
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}
