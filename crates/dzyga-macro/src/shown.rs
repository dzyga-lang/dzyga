//! The code after macros for a person: `dzyga expand`. It is only read, never run.

use dzyga_syntax::{Error, Sources, without_marks};

use crate::{Around, Env, Expander};

/// The text of the file with this number where every call of a macro is replaced with its code.
/// Call it when macros in the program have already been expanded without errors.
pub fn expanded_text(
    expander: &Expander,
    sources: &Sources,
    file: usize,
    env: &mut Env,
) -> Result<String, Vec<Error>> {
    let (text, _, _) = expander.text(sources, file, Around::default(), env, true)?;
    Ok(without_marks(&text).into_owned())
}

/// The spaces at the start of the last line.
pub fn indent(text: &str) -> &str {
    let line = &text[text.rfind('\n').map_or(0, |end| end + 1)..];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// Puts code without its own indentation after `to`, with the one that the last line there has.
pub fn insert(to: &mut String, code: &str) {
    let indent = indent(to).to_string();
    for (i, line) in code.split('\n').enumerate() {
        if i > 0 {
            to.push('\n');
            if !line.trim().is_empty() {
                to.push_str(&indent);
            }
        }
        to.push_str(line);
    }
}

/// Lines of code without empty ones around it and without common indentation.
pub fn flat(code: &str) -> String {
    let is_empty = |line: &&str| line.trim().is_empty();
    let lines: Vec<&str> = code.lines().collect();
    let before = lines.iter().take_while(|line| is_empty(line)).count();
    let after = lines.iter().rev().take_while(|line| is_empty(line)).count();
    let lines = &lines[before.min(lines.len() - after)..lines.len() - after];
    let full = lines.iter().filter(|line| !is_empty(line));
    let common = full.map(|line| indent(line).len()).min().unwrap_or(0);
    let lines = lines.iter().map(|line| line.get(common..).unwrap_or(""));
    lines.collect::<Vec<_>>().join("\n")
}

/// The part of the text without the indentation that its first line has there.
pub fn part(text: &str, start: usize, end: usize) -> String {
    let own = indent(&text[..start]).len();
    let mut lines = text[start..end].lines();
    let mut code = lines.next().unwrap_or_default().to_string();
    for line in lines {
        code.push('\n');
        let spaces = indent(line).len().min(own);
        code.push_str(&line[spaces..]);
    }
    code
}

/// `begin ... end` around this code.
pub fn block(code: &str) -> String {
    let mut text = "begin\n  ".to_string();
    insert(&mut text, code);
    text + "\nend"
}

/// The code of a macro as a value. `is_alone`: nothing around can stick to its operators.
pub fn value(code: &str, is_alone: bool) -> String {
    let last = code.lines().last().unwrap_or_default();
    let has_comment = last
        .match_indices('#')
        .any(|(at, _)| !last[at + 1..].starts_with('{'));
    if has_comment {
        return format!("({code}\n)");
    }
    if is_alone || is_simple(code) {
        return code.to_string();
    }
    format!("({code})")
}

/// Whether there are no operators outside brackets. A string is not looked into, so with one the
/// answer is always no.
fn is_simple(code: &str) -> bool {
    let mut depth = 0;
    for c in code.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '"' => return false,
            _ if depth > 0 => {}
            c if c.is_alphanumeric() || "_.:?!@".contains(c) => {}
            _ => return false,
        }
    }
    true
}

/// Whether the call is the whole right side of its line or everything between brackets.
pub fn is_alone(before: &str, after: &str) -> bool {
    let before = before[before.rfind('\n').map_or(0, |end| end + 1)..].trim();
    let after = after.lines().next().unwrap_or_default().trim_start();
    // A whole argument, an element or a value in a string.
    if before.ends_with(['(', '[', '{', ',']) && after.starts_with([')', ']', '}', ',']) {
        return true;
    }
    let is_start = before.is_empty() || before.ends_with(" =") || before == "return";
    is_start && (after.is_empty() || after.starts_with('#'))
}

/// Cuts everything up to the end of the line. Returns how much of `rest` is skipped.
pub fn drop_line(to: &mut String, rest: &str) -> usize {
    let line = rest.find('\n').map_or(rest.len(), |end| end + 1);
    let kept = to.trim_end_matches([' ', '\t']).len();
    let is_whole = kept == 0 || to[..kept].ends_with('\n');
    if !is_whole || !rest[..line].trim().is_empty() {
        return 0;
    }
    to.truncate(kept);
    line
}

/// The same for a declaration: of empty lines around it only the ones before it are left.
pub fn drop_declaration(to: &mut String, rest: &str) -> usize {
    let mut skipped = drop_line(to, rest);
    if skipped > 0 && (to.is_empty() || to.ends_with("\n\n")) {
        while let Some(end) = rest[skipped..].find('\n')
            && rest[skipped..skipped + end].trim().is_empty()
        {
            skipped += end + 1;
        }
    }
    skipped
}
