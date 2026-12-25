//! Whether two texts mean the same.
//!
//! Trees are compared by what `{:?}` prints without places. It has every part of the tree, also the
//! parts added later, and a walk over the tree would have to know them all.

use std::collections::HashSet;

use dzyga_syntax::{StrPart, Token, TokenKind, lex};

/// Everything written in the text except spaces and line ends, together with comments.
pub fn words(source: &str) -> Vec<String> {
    let mut found = Vec::new();
    add_words(&lex(source).tokens, &mut found);
    found
}

fn add_words(tokens: &[Token], found: &mut Vec<String>) {
    for token in tokens {
        match &token.kind {
            TokenKind::Newline => {}
            TokenKind::Str { tag, parts } => {
                found.push(format!("{tag:?}"));
                for part in parts {
                    match part {
                        StrPart::Text(text) => found.push(text.clone()),
                        StrPart::Code(code) => {
                            found.push("#{".into());
                            add_words(code, found);
                            found.push("}".into());
                        }
                    }
                }
            }
            kind => found.push(format!("{kind:?}")),
        }
    }
}

/// The printed tree without places and without the text of quotes: it is compared as words, and
/// spaces between them stay.
pub fn without_places(tree: &str) -> String {
    let mut text = String::with_capacity(tree.len() / 2);
    let mut rest = tree;
    while let Some(at) = rest.find([':', '"']) {
        let (before, after) = rest.split_at(at + 1);
        text.push_str(before);
        rest = after;
        if before.ends_with(':') {
            if text.ends_with("start:") || text.ends_with("end:") {
                rest = rest.trim_start_matches(|c: char| c == ' ' || c.is_ascii_digit());
            }
            continue;
        }
        let end = end_of_string(rest);
        if !text.ends_with(" code: \"") {
            text.push_str(&rest[..end]);
        }
        rest = &rest[end..];
    }
    text.push_str(rest);
    text
}

/// The place after the closing `"`. We are after the opening one.
fn end_of_string(text: &str) -> usize {
    let mut is_escaped = false;
    for (at, c) in text.char_indices() {
        match c {
            _ if is_escaped => is_escaped = false,
            '\\' => is_escaped = true,
            '"' => return at + 1,
            _ => {}
        }
    }
    text.len()
}

/// Where variables are read: `x -1` is a subtraction only if `x` is a variable.
pub fn locals(tree: &str) -> HashSet<usize> {
    // In a string of the program every `"` is printed as `\"`.
    let parts = tree.split("kind: Local(\"").skip(1);
    let starts = parts.filter_map(|part| {
        let (_, after) = part.split_once("\"), span: Span { start: ")?;
        let end = after.find(|c: char| !c.is_ascii_digit())?;
        after[..end].parse().ok()
    });
    starts.collect()
}
