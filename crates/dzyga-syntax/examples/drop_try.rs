//! Removes the word `try` from old code, it changes nothing any more.
//!
//! ```bash
//! cargo run -p dzyga-syntax --example drop_try -- --check main.dzg README.md   # only shows
//! cargo run -p dzyga-syntax --example drop_try -- main.dzg README.md
//! ```
//!
//! In `.dzg` it changes code and examples in comments, in `.md` blocks of code, in `.rs` string
//! literals that read as Dzyga. The tree without `try` must stay the same, otherwise the code is
//! left as it is. Everything to look at by hand is printed.

use std::ops::Range;
use std::process::ExitCode;

use dzyga_syntax::{Keyword, Op, StrPart, Token, TokenKind, lex, parse_one};

/// What to look at by hand: the place in the text and why.
type Notes = Vec<(usize, String)>;

/// Places to cut out of the text.
type Cuts = Vec<Range<usize>>;

fn main() -> ExitCode {
    let mut paths: Vec<String> = std::env::args().skip(1).collect();
    let all = paths.len();
    paths.retain(|path| path != "--check");
    let is_check = paths.len() < all;
    if paths.is_empty() {
        eprintln!("usage: drop_try [--check] FILE...");
        return ExitCode::from(2);
    }
    let mut code = ExitCode::SUCCESS;
    for path in paths {
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => {
                eprintln!("{path}: {e}");
                code = ExitCode::FAILURE;
                continue;
            }
        };
        let (cuts, mut notes) = match path.rsplit('.').next() {
            Some("rs") => in_rust(&text),
            Some("md") => in_markdown(&text),
            _ => in_program(&text),
        };
        notes.sort();
        for (at, note) in notes {
            let line = text[..at].matches('\n').count() + 1;
            println!("{path}:{line}: {note}");
        }
        let words = cuts
            .iter()
            .filter(|cut| text[(*cut).clone()].contains("try"));
        let words = words.count();
        if words == 0 {
            continue;
        }
        println!("{path}: removed {words}");
        if !is_check && let Err(e) = std::fs::write(&path, cut(&text, &cuts)) {
            eprintln!("{path}: {e}");
            code = ExitCode::FAILURE;
        }
    }
    code
}

fn cut(text: &str, cuts: &[Range<usize>]) -> String {
    let mut cuts = cuts.to_vec();
    cuts.sort_by_key(|cut| cut.start);
    let (mut result, mut from) = (String::new(), 0);
    for cut in cuts {
        result += &text[from..cut.start];
        from = cut.end;
    }
    result + &text[from..]
}

fn moved(cuts: Cuts, by: usize) -> impl Iterator<Item = Range<usize>> {
    cuts.into_iter()
        .map(move |cut| cut.start + by..cut.end + by)
}

// Dzyga

/// A file: its code and its comments.
fn in_program(text: &str) -> (Cuts, Notes) {
    let (mut cuts, mut notes) = (Cuts::new(), Notes::new());
    match in_code(text) {
        Ok(found) => cuts = found,
        Err(note) => notes.push(note),
    }
    // Lines of comments that stand in a row, the place of each `#`.
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for token in lex(text).tokens {
        let TokenKind::Comment(comment) = &token.kind else {
            continue;
        };
        let at = token.span.start;
        let line = text[..at].rfind('\n').map_or(0, |i| i + 1);
        let is_code = comment.starts_with("#   ") && text[line..at].trim().is_empty();
        if !is_code {
            if has_word(comment) {
                notes.push((at, format!("a comment: {comment}")));
            }
            continue;
        }
        let end_of_last = rows.last().and_then(|row| row.last()).map(|last| {
            let end = text[*last..].find('\n').unwrap_or(0);
            last + end + 1
        });
        match rows.last_mut() {
            Some(row) if end_of_last == Some(line) => row.push(at),
            _ => rows.push(vec![at]),
        }
    }
    for row in rows {
        let (first, last) = (row[0], row[row.len() - 1]);
        let end = text[last..].find('\n').map_or(text.len(), |i| last + i);
        // Spaces instead of `#`, so all places stay.
        let mut code = text[first..end].to_string();
        for at in row {
            code.replace_range(at - first..=at - first, " ");
        }
        if !has_word(&code) {
            continue;
        }
        match in_code(&code) {
            Ok(found) => cuts.extend(moved(found, first)),
            Err((at, note)) => notes.push((first + at, format!("an example: {note}"))),
        }
    }
    (cuts, notes)
}

/// Whether there is the word `try` in the text.
fn has_word(text: &str) -> bool {
    let is_part = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices("try").any(|(at, word)| {
        !text[..at].ends_with(is_part) && !text[at + word.len()..].starts_with(is_part)
    })
}

/// Code that parses. The error is where it cannot be changed and why.
fn in_code(code: &str) -> Result<Cuts, (usize, String)> {
    let lexed = lex(code);
    let (words, brackets) = find(code, &lexed.tokens);
    let Some(first) = words.first() else {
        return Ok(Cuts::new());
    };
    let Ok(old) = tree(code) else {
        return Err((first.start, "the code does not parse".into()));
    };
    let is_same = |cuts: &Cuts| tree(&cut(code, cuts)).is_ok_and(|new| new == old);
    let all: Cuts = words.iter().chain(&brackets).cloned().collect();
    if is_same(&all) {
        return Ok(all);
    }
    if is_same(&words) {
        return Ok(words);
    }
    // One word at a time, to name the one to blame.
    let wrong = words.iter().find(|word| !is_same(&vec![(*word).clone()]));
    let at = wrong.unwrap_or(first).start;
    Err((at, "without `try` the code means something else".into()))
}

/// Places of `try` together with the space after it, and of the parentheses that are not needed
/// after that.
fn find(code: &str, tokens: &[Token]) -> (Cuts, Cuts) {
    let (mut words, mut brackets) = (Cuts::new(), Cuts::new());
    add(code, tokens, &mut words, &mut brackets);
    (words, brackets)
}

fn add(code: &str, tokens: &[Token], words: &mut Cuts, brackets: &mut Cuts) {
    for (i, token) in tokens.iter().enumerate() {
        if let TokenKind::Str { parts, .. } = &token.kind {
            for part in parts {
                if let StrPart::Code(tokens) = part {
                    add(code, tokens, words, brackets);
                }
            }
        }
        let before = i.checked_sub(1).map(|i| &tokens[i]);
        if !is_keyword(token) || before.is_some_and(is_before_name) {
            continue;
        }
        let Some(next) = tokens.get(i + 1) else {
            continue;
        };
        let end = token.span.end;
        let is_label = matches!(next.kind, TokenKind::Op(Op::Colon)) && !next.space_before;
        if is_label || matches!(next.kind, TokenKind::Newline | TokenKind::Comment(_)) {
            continue;
        }
        let spaces = code[end..].len() - code[end..].trim_start_matches(' ').len();
        words.push(token.span.start..end + spaces);
        let Some(open) = before.filter(|open| is_op(open, Op::LParen)) else {
            continue;
        };
        // After a name without a space it is a call.
        let is_call = i > 1 && !open.space_before && is_value_end(&tokens[i - 2]);
        if let Some(close) = end_of_chain(&tokens[i + 1..]).filter(|_| !is_call) {
            brackets.push(open.span.start..open.span.end);
            brackets.push(close.span.start..close.span.end);
        }
    }
}

fn is_keyword(token: &Token) -> bool {
    token.kind == TokenKind::Keyword(Keyword::Try)
}

fn is_op(token: &Token, op: Op) -> bool {
    token.kind == TokenKind::Op(op)
}

/// After it `try` is a name: `user.try`, `def try`.
fn is_before_name(token: &Token) -> bool {
    let is_dot =
        matches!(&token.kind, TokenKind::Op(op) if op.text().ends_with('.') && op.text() != "..");
    is_dot || token.kind == TokenKind::Keyword(Keyword::Def)
}

fn is_value_end(token: &Token) -> bool {
    match &token.kind {
        TokenKind::Name(_) | TokenKind::Const(_) => true,
        TokenKind::Op(op) => matches!(op, Op::RParen | Op::RBracket | Op::Bang | Op::Question),
        _ => false,
    }
}

/// `)` after one chain of calls. There are no spaces in it outside brackets.
fn end_of_chain(tokens: &[Token]) -> Option<&Token> {
    let mut depth = 0;
    for (i, token) in tokens.iter().enumerate() {
        if depth == 0 && is_op(token, Op::RParen) {
            return (i > 0).then_some(token);
        }
        if let TokenKind::Op(op) = token.kind {
            match op {
                Op::LParen | Op::LBracket => depth += 1,
                Op::RParen | Op::RBracket => depth -= 1,
                _ if depth > 0 => {}
                _ if matches!(op.text(), "." | "?." | "::" | "!" | "?") && i > 0 => {}
                _ => return None,
            }
        }
        if depth == 0 && i > 0 && token.space_before {
            return None;
        }
    }
    None
}

// Trees

/// What `{:?}` prints for the tree, without places and without `Try`.
fn tree(code: &str) -> Result<String, ()> {
    let tree = parse_one(code, 0).map_err(|_| ())?;
    Ok(without_try(&without_places(&format!("{:?}", tree.body))))
}

fn without_places(tree: &str) -> String {
    let (mut result, mut rest) = (String::new(), tree);
    while let Some(at) = rest.find(['"', ':']) {
        result += &rest[..=at];
        let is_string = rest[at..].starts_with('"');
        rest = &rest[at + 1..];
        if is_string {
            let end = end_of_string(rest);
            if result.ends_with(" code: \"") {
                // The text of `quote`: only its words matter.
                let words = rest[..end].replace("try", "");
                result.extend(words.chars().filter(|c| !matches!(c, ' ' | '(' | ')')));
            } else {
                result += &rest[..end];
            }
            rest = &rest[end..];
        } else if result.ends_with("start:") || result.ends_with("end:") {
            rest = rest.trim_start_matches(|c: char| c == ' ' || c.is_ascii_digit());
        }
    }
    result + rest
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

const SPAN: &str = "Span { start:, end:}";

/// `Expr { kind: Try { word: .., value: Expr { .. } }, span: .. }` becomes the inner `Expr`.
fn without_try(tree: &str) -> String {
    let start = format!("Expr {{ kind: Try {{ word: {SPAN}, value: ");
    let end = format!(" }}, span: {SPAN} }}");
    let mut text = tree.to_string();
    // From the last one, so there are no others inside.
    while let Some(at) = text.rfind(&start) {
        let value = at + start.len();
        let after = value + end_of_node(&text[value..]);
        assert!(text[after..].starts_with(&end), "{}", &text[after..]);
        text.replace_range(after..after + end.len(), "");
        text.replace_range(at..value, "");
    }
    text
}

/// The place after `}` of the node that starts here.
fn end_of_node(text: &str) -> usize {
    let (mut depth, mut at) = (0, 0);
    while let Some(next) = text[at..].find(['{', '}', '"']) {
        at += next + 1;
        match &text[at - 1..at] {
            "{" => depth += 1,
            "}" if depth == 1 => return at,
            "}" => depth -= 1,
            _ => at += end_of_string(&text[at..]),
        }
    }
    text.len()
}

// Markdown

/// Blocks of code with the language `ruby`: Dzyga is shown with its colors.
fn in_markdown(text: &str) -> (Cuts, Notes) {
    let (mut cuts, mut notes) = (Cuts::new(), Notes::new());
    let (mut at, mut block) = (0, None);
    for line in text.split_inclusive('\n') {
        let (start, fence) = (at, line.trim().strip_prefix("```"));
        at += line.len();
        match (fence, block) {
            (Some(language), None) => block = Some((at, language)),
            (Some(_), Some((from, language))) => {
                block = None;
                let code = &text[from..start];
                if !matches!(language, "ruby" | "dzyga" | "dzg") {
                    if has_word(code) {
                        notes.push((from, "a block with `try` that is not code".into()));
                    }
                    continue;
                }
                let (found, inside) = in_program(code);
                cuts.extend(moved(found, from));
                notes.extend(inside.into_iter().map(|(at, note)| (from + at, note)));
            }
            (None, None) if has_word(line) => notes.push((start, format!("text: {}", line.trim()))),
            (None, _) => {}
        }
    }
    (cuts, notes)
}

// Rust

/// String literals that read as Dzyga. The code around them and the escapes stay.
fn in_rust(text: &str) -> (Cuts, Notes) {
    let (mut cuts, mut notes) = (Cuts::new(), Notes::new());
    for Literal {
        start,
        value,
        places,
    } in literals(text)
    {
        if !has_word(&value) {
            continue;
        }
        let line = value.trim().lines().find(|line| has_word(line));
        let line = line.unwrap_or_default().trim();
        let found = match in_code(&value) {
            Ok(found) => found,
            Err(_) => {
                // A part of a program or a text with `{name}`.
                let lexed = lex(&value);
                let (words, _) = find(&value, &lexed.tokens);
                if !lexed.errors.is_empty() || words.is_empty() || tree(&value).is_ok() {
                    notes.push((start, format!("not changed: {line}")));
                    continue;
                }
                notes.push((start, format!("changed without a check: {line}")));
                words
            }
        };
        if found.is_empty() {
            notes.push((start, format!("not changed: {line}")));
        }
        for cut in found {
            // Each character on its own: there can be a line break of the literal between them.
            let inside = places.iter().filter(|(at, _)| cut.contains(at));
            cuts.extend(inside.map(|(_, place)| place.clone()));
        }
    }
    (join(cuts), notes)
}

/// Places that stand next to each other become one.
fn join(mut cuts: Cuts) -> Cuts {
    cuts.sort_by_key(|cut| cut.start);
    let mut joined = Cuts::new();
    for cut in cuts {
        match joined.last_mut() {
            Some(last) if last.end == cut.start => last.end = cut.end,
            _ => joined.push(cut),
        }
    }
    joined
}

struct Literal {
    start: usize,
    value: String,
    /// Where each character is: in the value and in the file.
    places: Vec<(usize, Range<usize>)>,
}

fn literals(text: &str) -> Vec<Literal> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        let is_word = text[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
        let hashes = rest.strip_prefix('r').filter(|_| !is_word);
        let hashes = hashes.map(|rest| rest.len() - rest.trim_start_matches('#').len());
        let raw = hashes.filter(|count| rest[1 + count..].starts_with('"'));
        if rest.starts_with("//") {
            at += rest.find('\n').unwrap_or(rest.len());
        } else if let Some(count) = raw {
            let from = at + count + 2;
            let end = format!("\"{}", "#".repeat(count));
            let length = text[from..].find(&end).unwrap_or(text.len() - from);
            let value = text[from..from + length].to_string();
            let places = value.char_indices();
            let places = places.map(|(i, c)| (i, from + i..from + i + c.len_utf8()));
            let places = places.collect();
            found.push(Literal {
                start: at,
                value,
                places,
            });
            at = from + length + end.len();
        } else if c == '"' {
            let literal = literal(text, at);
            at = literal.1;
            found.push(literal.0);
        } else if c == '\'' {
            at += character(rest);
        } else {
            at += c.len_utf8();
        }
    }
    found
}

/// `'"'` and `'\''`, or a lifetime.
fn character(text: &str) -> usize {
    let mut chars = text.char_indices().skip(1);
    let first = chars.next();
    if first.is_some_and(|(_, c)| c == '\\') {
        chars.next();
        return chars.find(|(_, c)| *c == '\'').map_or(1, |(at, _)| at + 1);
    }
    match chars.next() {
        Some((at, '\'')) => at + 1,
        _ => 1,
    }
}

/// A literal with escapes and the place after it.
fn literal(text: &str, start: usize) -> (Literal, usize) {
    let (mut value, mut places) = (String::new(), Vec::new());
    let mut at = start + 1;
    while let Some(c) = text[at..].chars().next() {
        let from = at;
        at += c.len_utf8();
        if c == '"' {
            break;
        }
        let mut c = c;
        if c == '\\' {
            let next = text[at..].chars().next().unwrap_or_default();
            at += next.len_utf8();
            c = match next {
                '\n' => {
                    at += text[at..].len() - text[at..].trim_start().len();
                    continue;
                }
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                '0' => '\0',
                'x' => {
                    at += 2;
                    '?'
                }
                'u' => {
                    at += text[at..].find('}').map_or(0, |i| i + 1);
                    '?'
                }
                other => other,
            };
        }
        places.push((value.len(), from..at));
        value.push(c);
    }
    (
        Literal {
            start,
            value,
            places,
        },
        at,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn program(old: &str, new: &str) {
        let (cuts, notes) = in_program(old);
        assert_eq!(cut(old, &cuts), new);
        assert_eq!(notes, []);
    }

    #[test]
    fn word_and_parentheses() {
        program("puts try find(1)", "puts find(1)");
        program("try  load()\ntry x.y", "load()\nx.y");
        program("a = (try find(1)).size", "a = find(1).size");
        program("puts (try x[0]) + 1", "puts x[0] + 1");
        program("(try a * b).size", "(a * b).size");
        program("f(try x)", "f(x)");
        program("f(1, (try x))", "f(1, x)");
        program("try [1].map { |n| try f(n) }", "[1].map { |n| f(n) }");
        program("x = try try f(1)", "x = f(1)");
    }

    #[test]
    fn strings() {
        program("puts \"try later\"", "puts \"try later\"");
        program("puts \"a #{try find(1)} try\"", "puts \"a #{find(1)} try\"");
        program(
            "puts \"#{\"#{(try f(1)).a}\"}\"",
            "puts \"#{\"#{f(1).a}\"}\"",
        );
    }

    #[test]
    fn names() {
        program("user.try\ndef try\nend", "user.try\ndef try\nend");
        program("user?.try(1)", "user?.try(1)");
    }

    #[test]
    fn quotes() {
        program(
            "macro m(x)\n  quote\n    puts try f($x)\n  end\nend",
            "macro m(x)\n  quote\n    puts f($x)\n  end\nend",
        );
    }

    #[test]
    fn comments() {
        program(
            "# Finds it.\n#\n#   x = try find(1)\n#   x.size  # => 5\ndef find(id : Int)\nend",
            "# Finds it.\n#\n#   x = find(1)\n#   x.size  # => 5\ndef find(id : Int)\nend",
        );
        let text = "x = 1  # `try` is not needed";
        let (cuts, notes) = in_program(text);
        assert_eq!(cuts, []);
        assert_eq!(notes, [(7, "a comment: # `try` is not needed".to_string())]);
    }

    /// Without `try` it is `(puts - 3).abs` or an error.
    #[test]
    fn another_meaning() {
        for code in ["puts try -3.abs", "a = try 1\nputs try -3.abs"] {
            let (cuts, notes) = in_program(code);
            assert_eq!(cuts, []);
            let at = code.rfind("try").unwrap();
            let note = "without `try` the code means something else";
            assert_eq!(notes, [(at, note.to_string())]);
        }
        let (cuts, notes) = in_program("puts try (");
        assert_eq!((cuts.len(), notes.len()), (0, 1));
    }

    #[test]
    fn markdown() {
        let old = "Write `try`.\n\n```ruby\nputs try f(1)\n```\n\n```\nuse try here\n```\n";
        let (cuts, notes) = in_markdown(old);
        assert_eq!(cut(old, &cuts), old.replace("puts try", "puts"));
        let places: Vec<usize> = notes.iter().map(|(at, _)| *at).collect();
        assert_eq!(places, [0, old.find("use").unwrap()]);
    }

    #[test]
    fn rust() {
        let old = r##"// "try f(1)"
let quote = '"';
fn f<'a>(x: &'a str) {}
let a = "puts \"é\\n\"\nputs try f(1)\n\
         x = (try f(2)).size";
let b = r#"puts try f("a")"#;
let c = format!("{START}try f({id})");
let d = "put `try` in the middle";
let e = "try ";
let g = "puts try -3.abs";"##;
        let new = r##"// "try f(1)"
let quote = '"';
fn f<'a>(x: &'a str) {}
let a = "puts \"é\\n\"\nputs f(1)\n\
         x = f(2).size";
let b = r#"puts f("a")"#;
let c = format!("{START}f({id})");
let d = "put `try` in the middle";
let e = "try ";
let g = "puts try -3.abs";"##;
        let (cuts, notes) = in_rust(old);
        assert_eq!(cut(old, &cuts), new);
        let notes: Vec<_> = notes.iter().map(|(_, note)| note.as_str()).collect();
        assert_eq!(
            notes,
            [
                "changed without a check: {START}try f({id})",
                "not changed: put `try` in the middle",
                "not changed: try",
                "not changed: puts try -3.abs",
            ]
        );
    }
}
