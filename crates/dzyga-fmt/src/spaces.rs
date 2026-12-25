//! Spaces between two tokens of one line.

use dzyga_syntax::{Keyword, Op, Token, TokenKind, lex};

use crate::nesting::Role;

/// A token and what is known about it.
#[derive(Clone, Copy)]
pub struct Place<'a> {
    pub token: &'a Token,
    pub role: Role,
    pub text: &'a str,
}

/// How many spaces are needed between neighbors. Where a space changes the meaning, as in `foo [1]`
/// and `foo[1]`, and where the formatter does not know the code, it stays as it is.
pub fn between(left: Place, right: Place, hash_spaces: bool) -> usize {
    let had = usize::from(right.token.space_before);
    let needed = rule(left, right, usize::from(hash_spaces)).unwrap_or(had);
    // `x? .y` without the space is `x ?.y`.
    if needed == 0 && had == 1 && !can_touch(left.text, right.text) {
        return 1;
    }
    needed
}

/// `None`: as it is.
fn rule(left: Place, right: Place, hash_spaces: usize) -> Option<usize> {
    use Role::{
        BeforeType, Between, BlockClose, BlockOpen, HashClose, HashOpen, Lambda, ParamsClose,
        ParamsOpen, Prefix, Range,
    };
    let (before, after) = (sign(left), sign(right));
    match (before, after) {
        (Some(Op::LParen | Op::LBracket), _) | (_, Some(Op::RParen | Op::RBracket)) => {
            return Some(0);
        }
        _ => {}
    }
    match (left.role, right.role) {
        (BlockOpen, BlockClose) | (HashOpen, HashClose) => return Some(0),
        (HashOpen, _) | (_, HashClose) => return Some(hash_spaces),
        (_, BlockOpen | BlockClose | ParamsOpen) if after != Some(Op::Comma) => return Some(1),
        (BlockOpen | ParamsClose, _) => return Some(1),
        (ParamsOpen, _) | (_, ParamsClose) => return Some(0),
        (BeforeType, _) | (_, BeforeType) => return Some(1),
        _ => {}
    }
    match (before, after) {
        (_, Some(Op::Comma)) => return Some(0),
        (Some(Op::Comma), _) => return Some(1),
        (Some(Op::Dollar), _) => return None,
        // `puts ::Http` and `puts :: Http` differ.
        (Some(Op::ColonColon), _) if left.token.space_before => return None,
        (_, Some(Op::ColonColon)) if left.role == Between || is_word(left) => return Some(1),
        (Some(Op::Dot | Op::SafeDot | Op::ColonColon | Op::At), _)
        | (_, Some(Op::Dot | Op::SafeDot)) => return Some(0),
        // Outside of parameters `name: 1` and `name : String` differ.
        (_, Some(Op::Colon | Op::ColonColon | Op::Question)) => return None,
        (Some(Op::Colon), _) => return Some(1),
        (Some(Op::Question), _) if left.token.space_before => return Some(1),
        _ => {}
    }
    match (left.role, right.role) {
        (Prefix, _) => Some(0),
        (Between, _) | (_, Between) => Some(1),
        (Range, _) if is_word(right) => Some(1),
        (Range, _) | (_, Range) => Some(0),
        (Lambda, _) => Some(usize::from(after != Some(Op::LParen))),
        // `if(x)`, but `super(x)` and `super (x)` differ.
        _ if is_word(left) || is_word(right) => Some(1),
        _ => None,
    }
}

fn sign(place: Place) -> Option<Op> {
    match place.token.kind {
        TokenKind::Op(op) => Some(op),
        _ => None,
    }
}

/// A word that is not a value itself.
fn is_word(place: Place) -> bool {
    let TokenKind::Keyword(word) = place.token.kind else {
        return false;
    };
    !matches!(
        word,
        Keyword::Nil
            | Keyword::True
            | Keyword::False
            | Keyword::SelfKw
            | Keyword::Super
            | Keyword::End
    )
}

/// Whether two texts without a space between them are the same two tokens.
fn can_touch(left: &str, right: &str) -> bool {
    let kinds = |text: &str| -> Vec<TokenKind> {
        let tokens = lex(text).tokens.into_iter();
        tokens.map(|token| token.kind).collect()
    };
    let mut apart = kinds(left);
    apart.extend(kinds(right));
    kinds(&format!("{left}{right}")) == apart
}
