//! Methods of strings and reading them by index. A character is a Unicode code point, and all the
//! numbers here count characters, not bytes.

use crate::ops::{self, Outcome};
use crate::range::{Owner, Range};
use crate::value::Value;

/// The names of the methods.
pub const METHODS: &[&str] = &[
    "to_i",
    "to_f",
    "strip",
    "downcase",
    "upcase",
    "size",
    "empty?",
    "chars",
    "lines",
    "split",
    "include?",
    "start_with?",
    "end_with?",
    "index",
    "sub",
    "gsub",
    "ljust",
    "rjust",
];

/// What `strip` removes and `split` without an argument splits by.
const SPACES: [char; 4] = [' ', '\t', '\n', '\r'];

/// The longest result of `ljust`, `rjust` and `*` in bytes. The system can agree to give more memory
/// than it has, so we do not wait for its refusal.
const MAX_BYTES: u128 = 1_000_000_000;

/// Calls one of `METHODS`.
pub fn method(text: &str, name: &str, args: &[Value]) -> Outcome {
    let (min, max) = match name {
        "split" => (0, 1),
        "include?" | "start_with?" | "end_with?" | "index" => (1, 1),
        "sub" | "gsub" => (2, 2),
        "ljust" | "rjust" => (1, 2),
        _ => (0, 0),
    };
    check_count(name, args.len(), min, max)?;
    let part = |at: usize| string(name, &args[at]);
    Ok(match name {
        "to_i" => ops::parse_int(text).map_or(Value::Nil, Value::Int),
        "to_f" => ops::parse_float(text).map_or(Value::Nil, Value::Float),
        "strip" => Value::Str(text.trim_matches(SPACES).into()),
        "downcase" => Value::Str(text.to_lowercase().into()),
        "upcase" => Value::Str(text.to_uppercase().into()),
        "size" => ops::size(text.chars().count()),
        "empty?" => Value::Bool(text.is_empty()),
        "chars" => chars(text),
        "lines" => Value::array(text.lines().map(|line| Value::Str(line.into())).collect()),
        "split" if args.is_empty() => split(text, " "),
        "split" => split(text, part(0)?),
        "include?" => Value::Bool(text.contains(part(0)?)),
        "start_with?" => Value::Bool(text.starts_with(part(0)?)),
        "end_with?" => Value::Bool(text.ends_with(part(0)?)),
        "index" => {
            let place = text.find(part(0)?);
            place.map_or(Value::Nil, |place| ops::size(text[..place].chars().count()))
        }
        "sub" => Value::Str(text.replacen(part(0)?, part(1)?, 1).into()),
        "gsub" => Value::Str(text.replace(part(0)?, part(1)?).into()),
        "ljust" | "rjust" => {
            let Value::Int(width) = args[0] else {
                return Err(wrong_type(name, "Int", &args[0]));
            };
            let fill = if args.len() == 2 { part(1)? } else { " " };
            let padding = padding(text, name, width, fill)?;
            let text = if name == "ljust" {
                format!("{text}{padding}")
            } else {
                format!("{padding}{text}")
            };
            Value::Str(text.into())
        }
        _ => unreachable!("the name is in `METHODS`"),
    })
}

/// `text[args]`
pub fn index(text: &str, args: &[Value]) -> Outcome {
    let [index] = args else {
        let given = args.len();
        return Err(format!("a string takes one index, got: {given}"));
    };
    match index {
        Value::Range(part) => slice(text, part),
        Value::Int(index) => {
            let found = usize::try_from(*index).ok().and_then(|at| nth(text, at));
            found.map(one).ok_or_else(|| {
                let size = text.chars().count();
                format!("there is no character with index {index}, the string size is {size}")
            })
        }
        _ => {
            let ty = index.type_name();
            Err(format!("the string index is `{ty}`, expected `Int`"))
        }
    }
}

/// The string argument of a method.
pub fn string<'a>(name: &str, value: &'a Value) -> Result<&'a str, String> {
    match value {
        Value::Str(text) => Ok(text),
        _ => Err(wrong_type(name, "String", value)),
    }
}

/// Checks how many arguments a method has got.
pub fn check_count(name: &str, given: usize, min: usize, max: usize) -> Result<(), String> {
    if (min..=max).contains(&given) {
        return Ok(());
    }
    let count = match (min, max) {
        (0, 0) => "no arguments",
        (0, _) => "at most one argument",
        (1, 1) => "one argument",
        (1, _) => "one or two arguments",
        _ => "two arguments",
    };
    Err(format!("method `{name}` takes {count}"))
}

fn wrong_type(name: &str, expected: &str, value: &Value) -> String {
    let ty = value.type_name();
    format!("method `{name}` expected `{expected}`, got `{ty}`")
}

fn one(char: char) -> Value {
    Value::Str(char.encode_utf8(&mut [0; 4]).into())
}

/// In ASCII the number of a character is the number of its byte.
fn nth(text: &str, at: usize) -> Option<char> {
    if text.is_ascii() {
        text.as_bytes().get(at).map(|byte| char::from(*byte))
    } else {
        text.chars().nth(at)
    }
}

fn slice(text: &str, part: &Range) -> Outcome {
    let part = part.slice(text.chars().count(), Owner::String)?;
    let part = if text.is_ascii() {
        &text[part]
    } else {
        // The end of the string is a place too.
        let mut places = text.char_indices().map(|(place, _)| place);
        let start = places.nth(part.start).unwrap_or(text.len());
        let end = match part.len() {
            0 => start,
            size => places.nth(size - 1).unwrap_or(text.len()),
        };
        &text[start..end]
    };
    Ok(Value::Str(part.into()))
}

fn chars(text: &str) -> Value {
    Value::array(text.chars().map(one).collect())
}

/// As in Ruby, empty parts at the end are dropped, and a space means any number of `SPACES`.
fn split(text: &str, separator: &str) -> Value {
    let mut parts: Vec<&str> = match separator {
        "" => return chars(text),
        " " => text.split(SPACES).filter(|part| !part.is_empty()).collect(),
        _ => text.split(separator).collect(),
    };
    while parts.last().is_some_and(|part| part.is_empty()) {
        parts.pop();
    }
    Value::array(
        parts
            .into_iter()
            .map(|part| Value::Str(part.into()))
            .collect(),
    )
}

/// `text * count`
pub fn repeat(text: &str, count: i64) -> Outcome {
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
    Ok(Value::Str(text.repeat(times).into()))
}

/// What to add to the text so that it has `width` characters.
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
