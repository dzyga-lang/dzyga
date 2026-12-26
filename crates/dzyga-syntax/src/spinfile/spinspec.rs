//! `http.spinspec`, what the author says about a spin.

use super::{fail, language, next_line, plain_text, whole, wrong_name};
use crate::{Error, Op, Span, Token, TokenKind, Version, lex_at};

/// What `http.spinspec` says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spinspec {
    pub name: String,
    pub name_span: Span,
    pub version: Version,
    pub version_span: Span,
    pub license: String,
}

/// Every command and how to write it.
const COMMANDS: [(&str, &str); 4] = [
    ("name", "`name \"http\"`"),
    ("version", "`version \"1.2.0\"`"),
    ("dzyga", "`dzyga \"0.1\"`"),
    ("license", "`license \"MIT\"`"),
];

/// Reads the text of a file that starts at `start`. If the text has no errors but the commands do,
/// returns only the first one.
pub fn parse_spinspec_at(source: &str, start: usize) -> Result<Spinspec, Vec<Error>> {
    let mut lexed = lex_at(source, start);
    if !lexed.errors.is_empty() {
        return Err(lexed.errors);
    }
    lexed
        .tokens
        .retain(|token| !matches!(token.kind, TokenKind::Comment(_)));
    read(&lexed.tokens, start).map_err(|error| vec![error])
}

fn read(mut rest: &[Token], start: usize) -> Result<Spinspec, Error> {
    let mut found: [Option<(String, Span)>; 4] = Default::default();
    while let Some(line) = next_line(&mut rest) {
        let (word, args) = line.split_first().expect("empty lines are skipped");
        let known = COMMANDS
            .iter()
            .position(|(name, _)| matches!(&word.kind, TokenKind::Name(word) if word == name));
        let Some(number) = known else {
            let all = COMMANDS.map(|(_, example)| example).join(", ");
            return fail(
                whole(line),
                format!("a description of a spin can only have {all}"),
            );
        };
        let (name, example) = COMMANDS[number];
        if found[number].is_some() {
            return fail(whole(line), format!("`{name}` is already here"));
        }
        if name == "dzyga" {
            language(word, args)?;
            found[number] = Some((String::new(), word.span));
            continue;
        }
        let wrong = format!("write it like this: {example}");
        let (value, extra) = match args {
            [] => return fail(word.span, wrong),
            [value, extra @ ..] => (value, extra),
        };
        if let Some(extra) = extra.iter().find(|t| t.kind != TokenKind::Op(Op::Comma)) {
            return fail(extra.span, wrong);
        }
        let text = plain_text(value).filter(|text| extra.is_empty() && !text.trim().is_empty());
        let Some(text) = text else {
            return fail(value.span, wrong);
        };
        found[number] = Some((text, value.span));
    }
    if let Some(missing) = found.iter().position(Option::is_none) {
        let span = Span { start, end: start };
        let (_, example) = COMMANDS[missing];
        return fail(span, format!("the description of the spin needs {example}"));
    }
    let [name, version, _, license] = found.map(|value| value.expect("nothing is missing"));
    let ((name, name_span), (version, version_span)) = (name, version);
    if let Some(problem) = wrong_name(&name) {
        return fail(name_span, problem);
    }
    let Some(version) = Version::parse(&version) else {
        let message =
            "a version has three numbers: `version \"1.2.0\"` or `version \"1.2.0-beta\"`";
        return fail(version_span, message);
    };
    Ok(Spinspec {
        name,
        name_span,
        version,
        version_span,
        license: license.0,
    })
}
