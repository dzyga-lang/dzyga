//! Strings: their text stays, the code in `#{}` is formatted, and lines of a long string move
//! together with the line where it starts.

use dzyga_syntax::{StrPart, Token, TokenKind, lex};

/// Takes the code out of `source`: the text of every `#{}` in one line is replaced with what `code`
/// gives. `base` is where the string starts in the whole text.
pub fn with_code(
    source: &str,
    base: usize,
    parts: &[StrPart],
    code: impl Fn(&[Token]) -> Option<String>,
) -> String {
    let mut text = String::with_capacity(source.len());
    let mut done = 0;
    for part in parts {
        let StrPart::Code(tokens) = part else {
            continue;
        };
        let (Some(first), Some(last)) = (tokens.first(), tokens.last()) else {
            continue;
        };
        let (start, end) = (first.span.start - base, last.span.end - base);
        let Some(new) = code(tokens) else {
            continue;
        };
        text.push_str(source[done..start].trim_end_matches([' ', '\t']));
        text.push_str(&new);
        let rest = &source[end..];
        done = end + rest.len() - rest.trim_start_matches([' ', '\t']).len();
    }
    text.push_str(&source[done..]);
    text
}

/// Moves the lines of a `"""` string by `shift` spaces. Their shared indent is not a part of the
/// text, so the text stays the same.
pub fn moved(text: &str, shift: isize) -> String {
    let tokens = lex(text).tokens;
    let Some(TokenKind::Str { parts, .. }) = tokens.first().map(|token| &token.kind) else {
        return text.to_string();
    };
    let codes = parts.iter().filter_map(|part| match part {
        StrPart::Code(tokens) => {
            let (first, last) = (tokens.first()?, tokens.last()?);
            Some(first.span.start..last.span.end)
        }
        StrPart::Text(_) => None,
    });
    let codes: Vec<_> = codes.collect();
    let breaks = text.match_indices('\n').map(|(at, _)| at + 1);
    // A line inside `#{}` has no indent of the text.
    let starts = breaks.filter(|at| !codes.iter().any(|code| code.contains(at)));
    let lines = starts.map(|at| {
        let line = text[at..].split('\n').next().unwrap_or_default();
        let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
        let spaces = line.len() - line.trim_start_matches(' ').len();
        let is_last = &line[indent..] == "\"\"\"";
        (at, indent, spaces, line.len() == indent, is_last)
    });
    let lines: Vec<_> = lines.collect();
    let filled = lines.iter().filter(|(.., blank, last)| !blank && !last);
    let common = filled.clone().map(|(_, indent, ..)| *indent).min();
    let spaces = filled.map(|(_, _, spaces, ..)| *spaces).min().unwrap_or(0);
    let common = common.unwrap_or(0);
    let less = shift.min(0).unsigned_abs();
    let more = shift.max(0).unsigned_abs();
    let mut moved = String::with_capacity(text.len());
    let mut done = 0;
    for (at, indent, own, is_blank, is_last) in lines {
        moved.push_str(&text[done..at]);
        done = at;
        if is_blank && indent <= common {
            // Nothing of it gets into the text.
            done += indent;
            continue;
        }
        let less = less.min(if is_last { own } else { spaces.min(own) });
        done += less;
        moved.push_str(&" ".repeat(more));
    }
    moved.push_str(&text[done..]);
    moved
}
