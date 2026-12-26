//! What a text consists of when spaces do not matter.

use crate::{StrPart, Token, TokenKind, lex};

/// Everything written in the text except spaces and line ends, together with comments if they are
/// needed.
pub fn words(source: &str, with_comments: bool) -> Vec<String> {
    words_of(&lex(source).tokens, with_comments)
}

/// The same for a text that is already divided into tokens.
pub fn words_of(tokens: &[Token], with_comments: bool) -> Vec<String> {
    let mut found = Vec::new();
    add_words(tokens, with_comments, &mut found);
    found
}

fn add_words(tokens: &[Token], with_comments: bool, found: &mut Vec<String>) {
    for token in tokens {
        match &token.kind {
            TokenKind::Newline => {}
            TokenKind::Comment(_) if !with_comments => {}
            TokenKind::Str { tag, parts } => {
                found.push(format!("{tag:?}"));
                for part in parts {
                    match part {
                        StrPart::Text(text) => found.push(text.clone()),
                        StrPart::Code(code) => {
                            found.push("#{".into());
                            add_words(code, with_comments, found);
                            found.push("}".into());
                        }
                    }
                }
            }
            kind => found.push(format!("{kind:?}")),
        }
    }
}
