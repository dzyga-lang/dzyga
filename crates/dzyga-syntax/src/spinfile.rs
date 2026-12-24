use crate::{Error, Op, Span, StrPart, Token, TokenKind, lex};

/// The language version that the command understands.
const VERSION: &str = "0.1";
/// `Spinfile` commands that will appear later.
const LATER: &[&str] = &["spin", "environments", "config"];

/// Checks the text of `Spinfile`. It is the first of the files, so places are counted from zero.
/// If the text has no errors but the commands do, returns only the first one.
pub fn parse_spinfile(source: &str) -> Result<(), Vec<Error>> {
    let mut lexed = lex(source);
    if !lexed.errors.is_empty() {
        return Err(lexed.errors);
    }
    lexed
        .tokens
        .retain(|token| !matches!(token.kind, TokenKind::Comment(_)));
    let lines = lexed.tokens.split(|token| token.kind == TokenKind::Newline);
    let mut has_version = false;
    for line in lines.filter(|line| !line.is_empty()) {
        command(line, has_version).map_err(|error| vec![error])?;
        has_version = true;
    }
    Ok(())
}

/// Checks one command. Only the language version can be correct.
fn command(line: &[Token], has_version: bool) -> Result<(), Error> {
    let (word, args) = line.split_first().expect("empty lines are skipped");
    let name = match &word.kind {
        TokenKind::Name(name) => name.as_str(),
        _ => "",
    };
    if LATER.contains(&name) {
        return fail(word.span, format!("not supported yet: `{name}`"));
    }
    if name != "dzyga" {
        let message =
            format!("`Spinfile` can only have the language version: `dzyga \"{VERSION}\"`");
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
fn whole(tokens: &[Token]) -> Span {
    Span {
        start: tokens[0].span.start,
        end: tokens[tokens.len() - 1].span.end,
    }
}

fn fail<T>(span: Span, message: impl Into<String>) -> Result<T, Error> {
    let message = message.into();
    Err(Error { span, message })
}
