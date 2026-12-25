use crate::{Error, Op, Span, StrPart, Style, Token, TokenKind, lex};

/// The language version that the command understands.
const VERSION: &str = "0.1";
/// Environments that the commands start programs in, so every project has them.
const ENVIRONMENTS: [&str; 3] = ["development", "test", "production"];

const LIST: &str = "write the environments like this: `environments :development, :test, \
                    :production`, their names have only small letters, digits and `_`";

/// What `Spinfile` says about the project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spinfile {
    pub environments: Vec<String>,
    /// How `dzyga fmt` writes the code.
    pub format: Style,
}

impl Default for Spinfile {
    /// The same as for an empty one.
    fn default() -> Self {
        Self {
            environments: ENVIRONMENTS.map(String::from).to_vec(),
            format: Style::default(),
        }
    }
}

/// Reads the text of `Spinfile`. It is the first of the files, so places are counted from zero.
/// If the text has no errors but the commands do, returns only the first one.
pub fn parse_spinfile(source: &str) -> Result<Spinfile, Vec<Error>> {
    let mut lexed = lex(source);
    if !lexed.errors.is_empty() {
        return Err(lexed.errors);
    }
    lexed
        .tokens
        .retain(|token| !matches!(token.kind, TokenKind::Comment(_)));
    let mut rest = &lexed.tokens[..];
    let mut has_version = false;
    let mut environments = None;
    let mut format = None;
    while let Some(line) = next_line(&mut rest) {
        let (word, args) = line.split_first().expect("empty lines are skipped");
        let read = match &word.kind {
            TokenKind::Name(name) if name == "environments" && environments.is_some() => {
                fail(whole(line), "`environments` in `Spinfile` already exist")
            }
            TokenKind::Name(name) if name == "environments" => {
                read_environments(word, args).map(|names| environments = Some(names))
            }
            TokenKind::Name(name) if name == "format" && format.is_some() => {
                fail(whole(line), "`format` in `Spinfile` already exists")
            }
            TokenKind::Name(name) if name == "format" => {
                Style::read(line, &mut rest).map(|style| format = Some(style))
            }
            _ => command(line, has_version).map(|()| has_version = true),
        };
        read.map_err(|error| vec![error])?;
    }
    let default = Spinfile::default();
    Ok(Spinfile {
        environments: environments.unwrap_or(default.environments),
        format: format.unwrap_or(default.format),
    })
}

/// Takes a command from the start. After a comma it goes on on the next line.
pub(crate) fn next_line<'a>(rest: &mut &'a [Token]) -> Option<&'a [Token]> {
    let start = rest.iter().position(|t| t.kind != TokenKind::Newline)?;
    let tokens = &rest[start..];
    let mut after_comma = false;
    let end = tokens.iter().position(|token| {
        let is_end = token.kind == TokenKind::Newline && !after_comma;
        after_comma = token.kind == TokenKind::Op(Op::Comma)
            || after_comma && token.kind == TokenKind::Newline;
        is_end
    });
    let (line, after) = tokens.split_at(end.unwrap_or(tokens.len()));
    *rest = after;
    // The file can end after a comma.
    let last = line.iter().rposition(|t| t.kind != TokenKind::Newline)?;
    Some(&line[..=last])
}

fn read_environments(word: &Token, args: &[Token]) -> Result<Vec<String>, Error> {
    let mut names: Vec<String> = Vec::new();
    let mut args = args.iter().filter(|token| token.kind != TokenKind::Newline);
    let mut last = word;
    loop {
        let Some(token) = args.next() else {
            return fail(last.span, LIST);
        };
        let TokenKind::Symbol(name) = &token.kind else {
            return fail(token.span, LIST);
        };
        let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
        // `:"test"` has quotes.
        let is_short = token.span.end - token.span.start == name.len() + 1;
        if !is_short || !name.chars().all(is_plain) {
            return fail(token.span, LIST);
        }
        if names.contains(name) {
            let message = format!("environment `:{name}` is already in the list");
            return fail(token.span, message);
        }
        names.push(name.clone());
        last = match args.next() {
            None => break,
            Some(comma) if comma.kind == TokenKind::Op(Op::Comma) => comma,
            Some(other) => return fail(other.span, LIST),
        };
    }
    let missing = ENVIRONMENTS
        .iter()
        .find(|name| !names.iter().any(|n| n == *name));
    if let Some(name) = missing {
        let message = format!(
            "`:{name}` is not in the list, and commands start programs in `:development`, `:test` \
             and `:production`"
        );
        return fail(word.span, message);
    }
    Ok(names)
}

/// Checks a command that is not `environments` or `format`. Only the language version can be correct.
fn command(line: &[Token], has_version: bool) -> Result<(), Error> {
    let (word, args) = line.split_first().expect("empty lines are skipped");
    let name = match &word.kind {
        TokenKind::Name(name) => name.as_str(),
        _ => "",
    };
    if name == "spin" {
        return fail(word.span, format!("not supported yet: `{name}`"));
    }
    if name != "dzyga" {
        let message = format!(
            "`Spinfile` can only have the language version, `dzyga \"{VERSION}\"`, \
             `environments` and `format`"
        );
        return fail(whole(line), message);
    }
    if has_version {
        return fail(
            whole(line),
            "the language version in `Spinfile` already exists",
        );
    }

    let wrong = format!("write the language version like this: `dzyga \"{VERSION}\"`");
    let Some((version, rest)) = args.split_first() else {
        return fail(word.span, wrong);
    };
    let Some(text) = plain_text(version) else {
        return fail(whole(args), wrong);
    };
    match rest {
        [] => {}
        // Point at the extra value, not at the comma before it.
        [comma, more @ ..] if comma.kind == TokenKind::Op(Op::Comma) && !more.is_empty() => {
            return fail(whole(more), wrong);
        }
        _ => return fail(whole(rest), wrong),
    }
    if !is_version(&text) {
        let message =
            format!("the language version is two numbers with a dot: `dzyga \"{VERSION}\"`");
        return fail(version.span, message);
    }
    if text != VERSION {
        let message = format!(
            "the project is written in Dzyga {text}, but this command only understands {VERSION}: \
             `dzyga \"{VERSION}\"`"
        );
        return fail(version.span, message);
    }
    Ok(())
}

/// The text of a string without interpolation. `None` if it is something else.
fn plain_text(token: &Token) -> Option<String> {
    let TokenKind::Str { tag: None, parts } = &token.kind else {
        return None;
    };
    let parts = parts.iter().map(|part| match part {
        StrPart::Text(text) => Some(text.as_str()),
        StrPart::Code(_) => None,
    });
    parts.collect()
}

fn is_version(text: &str) -> bool {
    let is_number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    text.split_once('.')
        .is_some_and(|(major, minor)| is_number(major) && is_number(minor))
}

/// From the first token to the last.
pub(crate) fn whole(tokens: &[Token]) -> Span {
    Span {
        start: tokens[0].span.start,
        end: tokens[tokens.len() - 1].span.end,
    }
}

pub(crate) fn fail<T>(span: Span, message: impl Into<String>) -> Result<T, Error> {
    let message = message.into();
    Err(Error { span, message })
}
