use crate::{Error, Keyword, Op, Span, StrPart, Token, TokenKind};

/// Сколько строк с `#{}` можно вложить друг в друга.
const MAX_NESTING: usize = 64;

pub struct Lexed {
    pub tokens: Vec<Token>,
    pub errors: Vec<Error>,
    /// Все ошибки только о том, что кончился текст: не закрыта `"""` или вставка в ней.
    pub unfinished: bool,
}

/// Разбивает программу на токены. После ошибки идёт дальше, чтобы показать все сразу.
pub fn lex(source: &str) -> Lexed {
    lex_at(source, 0)
}

/// То же для файла, который начинается с `base`: оттуда считаем все места.
pub fn lex_at(source: &str, base: usize) -> Lexed {
    let mut lexer = Lexer {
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

/// Где заканчивается код, который сейчас читаем.
#[derive(Clone, Copy, PartialEq)]
enum Until {
    Eof,
    /// Закрывающая скобка `#{}`.
    Brace {
        /// В строке с одной кавычкой вставка не переходит на новую строку.
        single_line: bool,
    },
}

struct Lexer<'a> {
    source: &'a str,
    /// Начало файла среди остальных.
    base: usize,
    /// Место в `source`.
    pos: usize,
    nesting: usize,
    errors: Vec<Error>,
    /// Сколько из этих ошибок исправит продолжение текста.
    ran_out: usize,
}

impl<'a> Lexer<'a> {
    /// Второе значение: дошли ли до конца, заданного в `until`.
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

    /// Читает один токен. `None`: здесь ошибка, она уже записана.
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
                self.error(start, format!("имена пишем латиницей, а здесь `{name}`"));
                None
            }
            _ => self.op(),
        }
    }

    fn word(&mut self, prev: Option<&Token>) -> TokenKind {
        let name = self.name();
        // После точки и после `def` любое слово это имя. Исключение: `def self.guest`.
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

    /// Имя вместе с `?` или `!` на конце.
    fn name(&mut self) -> &'a str {
        let start = self.pos;
        self.eat_while(is_name_char);
        // У типов `?` это отдельный знак: `User?`.
        if !self.source[start..].starts_with(|c: char| c.is_ascii_uppercase()) {
            let mut rest = self.rest().chars();
            match (rest.next(), rest.next()) {
                // `x?.y` это безопасный вызов, `x??y` значение по умолчанию.
                (Some('?'), Some('.' | '?')) => {}
                // `a!=b` это сравнение.
                (Some('!'), Some('=')) => {}
                (Some('?' | '!'), _) => self.pos += 1,
                _ => {}
            }
        }
        let source = self.source;
        &source[start..self.pos]
    }

    /// `:ok` это символ, а в `name: 1` и `a::b` двоеточие отдельно.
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
        // Дробное, только если после точки цифра: иначе это `1..5` или `1.minutes`.
        let mut rest = self.rest().chars();
        let mut float = rest.next() == Some('.') && rest.next().is_some_and(|c| c.is_ascii_digit());
        if float {
            self.bump();
            self.eat_while(|c| c.is_ascii_digit() || c == '_');
        }
        // Степень: `1e5`, `1.5e-3`.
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
            let value: f64 = digits.parse().expect("дробное число");
            if value.is_infinite() {
                self.error(start, "слишком большое дробное число");
                return None;
            }
            return Some(TokenKind::Float(value));
        }
        self.int(start, &digits, 10)
    }

    /// В Ruby `010` это 8, в других языках 10. Поэтому такой записи нет.
    fn extra_zero(&mut self, start: usize, digits: &str, float: bool) {
        let whole = digits.find(|c: char| !c.is_ascii_digit());
        let (whole, tail) = digits.split_at(whole.unwrap_or(digits.len()));
        let short = match whole.trim_start_matches('0') {
            "" => "0",
            short => short,
        };
        let octal = !float && short != "0" && short.bytes().all(|c| c < b'8');
        let advice = if octal {
            format!(", восьмеричное число пиши `0o{short}`")
        } else {
            String::new()
        };
        self.error(
            start,
            format!("лишний ноль в начале числа, пиши `{short}{tail}`{advice}"),
        );
    }

    /// Число с `0x`, `0b` или `0o` в начале.
    fn prefixed(&mut self, prefix: &str, radix: u32) -> Option<TokenKind> {
        let start = self.pos;
        self.pos += prefix.len();
        let digits_start = self.pos;
        self.eat_while(|c| c.is_digit(radix) || c == '_');
        if self.pos == digits_start && !self.peek().is_some_and(char::is_alphanumeric) {
            self.error(start, format!("после `{prefix}` нужны цифры"));
            return None;
        }
        let text = self.number_text(start)?;
        self.int(start, &text[prefix.len()..].replace('_', ""), radix)
    }

    /// Текст числа, если к нему ничего не прилипло и `_` стоят правильно.
    fn number_text(&mut self, start: usize) -> Option<&'a str> {
        let source = self.source;
        if self.peek().is_some_and(char::is_alphanumeric) {
            self.eat_while(|c| c.is_alphanumeric() || c == '_');
            let text = &source[start..self.pos];
            self.error(start, format!("не понимаю число `{text}`"));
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
                self.error(start, "`_` в числе ставим только между цифрами");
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
                self.error(start, "слишком большое целое число");
                None
            }
        }
    }

    fn op(&mut self) -> Option<TokenKind> {
        let start = self.pos;
        // Таких операторов нет, но в других языках они есть. Иначе прочитали бы два знака.
        for (text, message) in [
            ("||=", "оператора `||=` нет, пиши `??=`"),
            ("**", "оператора `**` нет"),
            ("&.", "оператора `&.` нет, пиши `?.`"),
            (
                "=~",
                "оператора `=~` нет. Биты меняет `~`, перед ним нужен пробел: `x = ~y`",
            ),
            ("!~", "оператора `!~` нет"),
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
            '\'' => "строки пишем в двойных кавычках".to_string(),
            c if c.is_control() || c.is_whitespace() => {
                format!("лишний символ U+{:04X}", c as u32)
            }
            c => format!("не понимаю символ `{c}`"),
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
                    message: format!("строка не закрыта, нужна `{quote}`"),
                });
                break;
            }
            if newline > 0 {
                self.pos += newline;
                text.push('\n');
                indents.push(self.indent(parts.len(), &mut text));
            } else if self.rest().starts_with("#{") {
                parts.push(StrPart::Text(std::mem::take(&mut text)));
                parts.push(StrPart::Code(self.interpolation(!triple)));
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
            self.error(start, "слишком много вложенных строк");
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
                message: "вставка не закрыта, нужна `}`".to_string(),
            });
        }
        tokens
    }

    fn escape(&mut self, text: &mut String) {
        let start = self.pos;
        self.bump();
        if self.newline_len() > 0 {
            self.error(start, "после `\\` нужен символ");
            return;
        }
        match self.bump() {
            Some('n') => text.push('\n'),
            Some('t') => text.push('\t'),
            Some(c @ ('"' | '\\' | '#')) => text.push(c),
            Some(c) => self.error(
                start,
                format!("не знаю `\\{c}`, есть `\\n`, `\\t`, `\\\"`, `\\\\` и `\\#`"),
            ),
            // Незакрытую строку заметит `string`.
            None => {}
        }
    }

    /// Читает отступ в начале строки внутри `"""` и запоминает, где он лежит.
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

    /// Длина перевода строки в этом месте, 0 если его нет.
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

    /// Место среди всех файлов по месту в `source`.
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

/// Отступ одной строки внутри `"""`.
struct Indent {
    part: usize,
    offset: usize,
    len: usize,
    /// В строке только пробелы, или дальше сразу `"""`.
    blank: bool,
}

/// Убирает отступ, общий для всех непустых строк.
fn remove_indent(parts: &mut [StrPart], indents: &[Indent]) {
    let filled = indents.iter().filter(|i| !i.blank);
    let common = filled.map(|i| i.len).min().unwrap_or(0);
    // С конца, чтобы не сбить места предыдущих отступов.
    for indent in indents.iter().rev() {
        if let StrPart::Text(text) = &mut parts[indent.part] {
            let len = if indent.blank { indent.len } else { common };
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
