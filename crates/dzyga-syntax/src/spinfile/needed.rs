//! The `spin` command.

use super::{fail, plain_text, whole, wrong_name};
use crate::{Error, Keyword, Op, Span, Token, TokenKind, Wanted, wrong_address};

const SPIN: &str = "write a spin like this: `spin \"http\", path: \"../http\"` or \
                    `spin \"http\", \"~> 1.2\", git: \"https://example.com/http\"`";

/// `spin "http", path: "../http"`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Needed {
    pub name: String,
    /// Where `"http"` is.
    pub name_span: Span,
    pub from: Origin,
    /// Where `"../http"` or the address is.
    pub from_span: Span,
    /// The version and its place, only for a spin from git.
    pub version: Option<(Wanted, Span)>,
    /// `force: true`: the project does not care what others ask for.
    pub is_forced: bool,
    /// The whole command.
    pub span: Span,
}

/// Where a spin is taken from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The path from the `Spinfile`.
    Path(String),
    /// The address of a git repository.
    Git(String),
}

pub fn read(line: &[Token], known: &[Needed]) -> Result<Needed, Error> {
    let (word, args) = line.split_first().expect("empty lines are skipped");
    let mut args = args.iter().filter(|t| t.kind != TokenKind::Newline);
    let is_op = |token: &Token, op| token.kind == TokenKind::Op(op);
    let Some(name) = args.next() else {
        return fail(word.span, SPIN);
    };
    let Some(text) = plain_text(name) else {
        return fail(name.span, SPIN);
    };
    let mut version: Option<(Wanted, Span)> = None;
    let mut from: Option<(Origin, Span)> = None;
    let mut is_forced = false;
    let mut last = name.span;
    let mut is_first = true;
    while let Some(comma) = args.next() {
        if !is_op(comma, Op::Comma) {
            return fail(comma.span, SPIN);
        }
        let Some(first) = args.next() else {
            return fail(comma.span, SPIN);
        };
        if matches!(first.kind, TokenKind::Str { .. }) && is_first {
            version = Some((read_version(first)?, first.span));
            last = first.span;
            is_first = false;
            continue;
        }
        is_first = false;
        let key = match &first.kind {
            TokenKind::Name(key) if matches!(&**key, "path" | "git" | "force") => &**key,
            _ => return fail(first.span, SPIN),
        };
        let Some(colon) = args.next() else {
            return fail(first.span, SPIN);
        };
        if !is_op(colon, Op::Colon) {
            return fail(colon.span, SPIN);
        }
        let Some(value) = args.next() else {
            return fail(colon.span, SPIN);
        };
        last = value.span;
        if key == "force" {
            if value.kind != TokenKind::Keyword(Keyword::True) || is_forced {
                return fail(value.span, "write it like this: `force: true`");
            }
            is_forced = true;
            continue;
        }
        if let Some((known, _)) = &from {
            let is_other = matches!(known, Origin::Path(_)) == (key == "git");
            let message = if is_other { BOTH } else { SPIN };
            return fail(first.span, message);
        }
        let Some(place) = plain_text(value).filter(|place| !place.is_empty()) else {
            return fail(value.span, SPIN);
        };
        let place = if key == "path" {
            Origin::Path(place)
        } else if let Some(problem) = wrong_address(&place) {
            return fail(value.span, problem);
        } else {
            Origin::Git(place)
        };
        from = Some((place, value.span));
    }
    let Some((from, from_span)) = from else {
        let message = match &version {
            Some((wanted, _)) => format!(
                "it is not known where to take this version from: `spin \"{text}\", \"{wanted}\", \
                 git: \"https://example.com/{text}\"`"
            ),
            None => SPIN.to_string(),
        };
        return fail(last, message);
    };
    if let (Origin::Path(_), Some((_, span))) = (&from, &version) {
        return fail(*span, BOTH);
    }
    if let Some(problem) = wrong_name(&text) {
        return fail(name.span, problem);
    }
    let span = whole(line);
    if known.iter().any(|spin| spin.name == text) {
        return fail(span, format!("spin `{text}` is already in this `Spinfile`"));
    }
    Ok(Needed {
        name: text,
        name_span: name.span,
        from,
        from_span,
        version,
        is_forced,
        span,
    })
}

const BOTH: &str = "a spin is taken from a folder, `path: \"../http\"`, or from git, `\"~> 1.2\", \
                    git: \"https://example.com/http\"`, and not both";

fn read_version(token: &Token) -> Result<Wanted, Error> {
    let wanted = plain_text(token).and_then(|text| Wanted::parse(&text));
    match wanted {
        Some(wanted) => Ok(wanted),
        None => fail(
            token.span,
            "write the version of a spin like this: `\"~> 1.2\"`, `\"1.2.0\"` or \
             `\">= 1.2, < 1.5\"`",
        ),
    }
}
