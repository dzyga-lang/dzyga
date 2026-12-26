//! Methods of strings. A character is a Unicode code point, and all the numbers here count
//! characters, not bytes. The names and the types of arguments are already checked.

use crate::range::{Owner, Range};

/// What `strip` removes and `split` without an argument splits by.
const SPACES: [char; 4] = [' ', '\t', '\n', '\r'];

/// The longest result of `ljust`, `rjust` and `*` in bytes. The system can agree to give more memory
/// than it has, so we do not wait for its refusal.
const MAX_BYTES: u128 = 1_000_000_000;

/// An optional sign and digits.
pub fn parse_int(text: &str) -> Option<i64> {
    text.parse().ok()
}

/// The number is written as in a program: `42`, `1.5`, `1e5`. There can be a sign before it.
pub fn parse_float(text: &str) -> Option<f64> {
    let number = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (number, power) = match number.split_once(['e', 'E']) {
        Some((number, power)) => (number, power.strip_prefix(['+', '-']).unwrap_or(power)),
        None => (number, "0"),
    };
    let (whole, fraction) = number.split_once('.').unwrap_or((number, "0"));
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    if !(digits(whole) && digits(fraction) && digits(power)) {
        return None;
    }
    text.parse().ok().filter(|value: &f64| value.is_finite())
}

pub fn strip(text: &str) -> &str {
    text.trim_matches(SPACES)
}

pub fn size(text: &str) -> i64 {
    int(text.chars().count())
}

/// The number of the first character of `part`.
pub fn index(text: &str, part: &str) -> Option<i64> {
    text.find(part).map(|place| size(&text[..place]))
}

pub fn chars(text: &str) -> impl Iterator<Item = &str> {
    text.char_indices()
        .map(|(place, char)| &text[place..place + char.len_utf8()])
}

/// As in Ruby, empty parts at the end are dropped, and a space means any number of `SPACES`.
pub fn split<'a>(text: &'a str, separator: &str) -> Vec<&'a str> {
    let mut parts: Vec<&str> = match separator {
        "" => return chars(text).collect(),
        " " => text.split(SPACES).filter(|part| !part.is_empty()).collect(),
        _ => text.split(separator).collect(),
    };
    while parts.last().is_some_and(|part| part.is_empty()) {
        parts.pop();
    }
    parts
}

/// `text[index]`
pub fn at(text: &str, index: i64) -> Result<&str, String> {
    let found = usize::try_from(index).ok().and_then(|at| nth(text, at));
    found.ok_or_else(|| {
        let size = size(text);
        format!("there is no character with index {index}, the string size is {size}")
    })
}

/// In ASCII the number of a character is the number of its byte.
fn nth(text: &str, at: usize) -> Option<&str> {
    if text.is_ascii() {
        text.get(at..at.checked_add(1)?)
    } else {
        chars(text).nth(at)
    }
}

/// `text[1..3]`
pub fn slice<'a>(text: &'a str, part: &Range) -> Result<&'a str, String> {
    let part = part.slice(text.chars().count(), Owner::String)?;
    if text.is_ascii() {
        return Ok(&text[part]);
    }
    // The end of the string is a place too.
    let mut places = text.char_indices().map(|(place, _)| place);
    let start = places.nth(part.start).unwrap_or(text.len());
    let end = match part.len() {
        0 => start,
        size => places.nth(size - 1).unwrap_or(text.len()),
    };
    Ok(&text[start..end])
}

/// `text * count`
pub fn repeat(text: &str, count: i64) -> Result<String, String> {
    let Ok(times) = u64::try_from(count) else {
        return Err(format!(
            "`*`: a string cannot be repeated {count} times, the number is negative"
        ));
    };
    if u128::from(times) * text.len() as u128 > MAX_BYTES {
        return Err(format!("`*`: the result is longer than {MAX_BYTES} bytes"));
    }
    // An empty string fits any number of times.
    let times = if text.is_empty() { 0 } else { times };
    let times = usize::try_from(times).expect("it is not more than `MAX_BYTES`");
    Ok(text.repeat(times))
}

/// The methods `ljust` and `rjust`: the text with something added so that it has `width`
/// characters.
pub fn pad(text: &str, name: &str, width: i64, fill: &str) -> Result<String, String> {
    let padding = padding(text, name, width, fill)?;
    Ok(match name {
        "ljust" => [text, &padding].concat(),
        _ => [&padding, text].concat(),
    })
}

fn padding(text: &str, name: &str, width: i64, fill: &str) -> Result<String, String> {
    let fill_size = fill.chars().count();
    if fill_size == 0 {
        return Err(format!("`{name}`: the string to pad with is empty"));
    }
    let size = text.chars().count();
    let Some(missing) = usize::try_from(width)
        .ok()
        .and_then(|w| w.checked_sub(size))
    else {
        return Ok(String::new());
    };
    let (whole, rest) = (missing / fill_size, missing % fill_size);
    let tail: String = fill.chars().take(rest).collect();
    let bytes = whole as u128 * fill.len() as u128 + (tail.len() + text.len()) as u128;
    if bytes > MAX_BYTES {
        return Err(format!(
            "`{name}`: the result is longer than {MAX_BYTES} bytes"
        ));
    }
    Ok(fill.repeat(whole) + &tail)
}

/// The string as it is written in code: this is how it looks inside other values.
pub fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for (i, c) in text.char_indices() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '#' if text[i..].starts_with("#{") => out.push_str("\\#"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn int(count: usize) -> i64 {
    i64::try_from(count).expect("memory cannot hold that many characters")
}
