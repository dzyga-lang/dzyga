//! The `allow_dynamic` command.

use super::{fail, plain_text, whole};
use crate::{Error, Keyword, Op, Span, Token, TokenKind};

const RIGHT: &str = "write it like this: `allow_dynamic false` or `allow_dynamic false, except: \
                     [\"mocks\"]`";

/// `None` if dynamic spins are allowed, otherwise names of the ones that still are and their
/// places.
pub fn read(line: &[Token]) -> Result<Option<Vec<(String, Span)>>, Error> {
    let line: Vec<&Token> = line
        .iter()
        .filter(|t| t.kind != TokenKind::Newline)
        .collect();
    let is_op = |token: &Token, op| token.kind == TokenKind::Op(op);
    let (word, args) = line.split_first().expect("empty lines are skipped");
    let Some((value, rest)) = args.split_first() else {
        return fail(word.span, RIGHT);
    };
    let is_allowed = value.kind == TokenKind::Keyword(Keyword::True);
    if !is_allowed && value.kind != TokenKind::Keyword(Keyword::False) {
        return fail(value.span, RIGHT);
    }
    if rest.is_empty() {
        return Ok((!is_allowed).then(Vec::new));
    }
    // The first token that is not in its place.
    let mut rest = rest.iter();
    let mut last = value.span;
    let mut next = |is_right: &dyn Fn(&Token) -> bool| match rest.next() {
        Some(token) if is_right(token) => {
            last = token.span;
            Ok(*token)
        }
        Some(token) => fail(token.span, RIGHT),
        None => fail(last, RIGHT),
    };
    next(&|token| is_op(token, Op::Comma) && !is_allowed)?;
    next(&|token| matches!(&token.kind, TokenKind::Name(name) if name == "except"))?;
    next(&|token| is_op(token, Op::Colon))?;
    next(&|token| is_op(token, Op::LBracket))?;
    let mut names = Vec::new();
    loop {
        let name = next(&|token| plain_text(token).is_some_and(|name| !name.is_empty()))?;
        names.push((plain_text(name).expect("it was just checked"), name.span));
        let end = next(&|token| is_op(token, Op::Comma) || is_op(token, Op::RBracket))?;
        if is_op(end, Op::RBracket) {
            break;
        }
    }
    match rest.next() {
        Some(extra) => fail(extra.span, RIGHT),
        None => Ok(Some(names)),
    }
}

/// A second command.
pub fn again<T>(line: &[Token]) -> Result<T, Error> {
    fail(whole(line), "`allow_dynamic` in `Spinfile` already exists")
}
