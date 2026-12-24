use crate::{Error, Op, Span, StrPart, Token, TokenKind, lex};

/// Версия языка, которую понимает команда.
const VERSION: &str = "0.1";
/// Команды `Spinfile`, которые появятся позже.
const LATER: &[&str] = &["spin", "environments", "config"];

/// Проверяет текст `Spinfile`. Он стоит первым среди файлов, поэтому места считаем с нуля.
/// Если ошибок нет в тексте, но есть в командах, вернёт только первую.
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

/// Проверяет одну команду. Верной может быть только версия языка.
fn command(line: &[Token], has_version: bool) -> Result<(), Error> {
    let (word, args) = line.split_first().expect("пустые строки пропустили");
    let name = match &word.kind {
        TokenKind::Name(name) => name.as_str(),
        _ => "",
    };
    if LATER.contains(&name) {
        return fail(word.span, format!("пока не умею `{name}`"));
    }
    if name != "dzyga" {
        let message = format!("в `Spinfile` может быть только версия языка: `dzyga \"{VERSION}\"`");
        return fail(whole(line), message);
    }
    if has_version {
        return fail(whole(line), "версия языка в `Spinfile` уже есть");
    }

    let wrong = format!("версию языка пишем так: `dzyga \"{VERSION}\"`");
    let Some((version, rest)) = args.split_first() else {
        return fail(word.span, wrong);
    };
    let Some(text) = plain_text(version) else {
        return fail(whole(args), wrong);
    };
    match rest {
        [] => {}
        // Показываем на лишнее значение, а не на запятую перед ним.
        [comma, more @ ..] if comma.kind == TokenKind::Op(Op::Comma) && !more.is_empty() => {
            return fail(whole(more), wrong);
        }
        _ => return fail(whole(rest), wrong),
    }
    if !is_version(&text) {
        let message = format!("версия языка это два числа через точку: `dzyga \"{VERSION}\"`");
        return fail(version.span, message);
    }
    if text != VERSION {
        let message = format!(
            "проект написан на Dzyga {text}, а эта команда понимает только {VERSION}: `dzyga \"{VERSION}\"`"
        );
        return fail(version.span, message);
    }
    Ok(())
}

/// Текст строки без вставок. `None`, если это что-то другое.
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

/// От первого токена до последнего.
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
