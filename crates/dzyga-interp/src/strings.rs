//! Methods of strings and reading them by index: checks the arguments, the work itself is in
//! `dzyga_runtime::strings`.

use dzyga_runtime::error_kind::ErrorKind;
use dzyga_runtime::strings;

use crate::fault::Fault;
use crate::ops::Outcome;
use crate::value::Value;

/// The names of the methods.
pub const METHODS: &[&str] = &[
    "to_i",
    "to_f",
    "to_i!",
    "to_f!",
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

/// The result of `to_i!` and `to_f!`.
fn number(text: &str, name: &str, value: Option<Value>) -> Outcome {
    let reason = || Fault::new(ErrorKind::Parse, dzyga_runtime::not_a_number(name, text));
    value.ok_or_else(reason)
}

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
        "to_i" => strings::parse_int(text).map_or(Value::Nil, Value::Int),
        "to_f" => strings::parse_float(text).map_or(Value::Nil, Value::Float),
        "to_i!" => number(text, name, strings::parse_int(text).map(Value::Int))?,
        "to_f!" => number(text, name, strings::parse_float(text).map(Value::Float))?,
        "strip" => Value::Str(strings::strip(text).into()),
        "downcase" => Value::Str(text.to_lowercase().into()),
        "upcase" => Value::Str(text.to_uppercase().into()),
        "size" => Value::Int(strings::size(text)),
        "empty?" => Value::Bool(text.is_empty()),
        "chars" => array(strings::chars(text)),
        "lines" => array(text.lines()),
        "split" if args.is_empty() => array(strings::split(text, " ")),
        "split" => array(strings::split(text, part(0)?)),
        "include?" => Value::Bool(text.contains(part(0)?)),
        "start_with?" => Value::Bool(text.starts_with(part(0)?)),
        "end_with?" => Value::Bool(text.ends_with(part(0)?)),
        "index" => strings::index(text, part(0)?).map_or(Value::Nil, Value::Int),
        "sub" => Value::Str(text.replacen(part(0)?, part(1)?, 1).into()),
        "gsub" => Value::Str(text.replace(part(0)?, part(1)?).into()),
        "ljust" | "rjust" => {
            let Value::Int(width) = args[0] else {
                return Err(Fault::new(
                    ErrorKind::Type,
                    wrong_type(name, "Int", &args[0]),
                ));
            };
            let fill = if args.len() == 2 { part(1)? } else { " " };
            let text = strings::pad(text, name, width, fill);
            Value::Str(text.map_err(Fault::of(ErrorKind::Call))?.into())
        }
        _ => unreachable!("the name is in `METHODS`"),
    })
}

/// `text[args]`
pub fn index(text: &str, args: &[Value]) -> Outcome {
    let [index] = args else {
        let given = args.len();
        return Err(Fault::new(
            ErrorKind::Call,
            format!("a string takes one index, got: {given}"),
        ));
    };
    let part = match index {
        Value::Range(part) => strings::slice(text, &part.plain()),
        Value::Int(index) => strings::at(text, *index),
        _ => {
            let ty = index.type_name();
            return Err(Fault::new(
                ErrorKind::Type,
                format!("the string index is `{ty}`, expected `Int`"),
            ));
        }
    };
    let part = part.map_err(Fault::of(ErrorKind::Index))?;
    Ok(Value::Str(part.into()))
}

/// The string argument of a method.
pub fn string<'a>(name: &str, value: &'a Value) -> Result<&'a str, Fault> {
    match value {
        Value::Str(text) => Ok(text),
        _ => Err(Fault::new(
            ErrorKind::Type,
            wrong_type(name, "String", value),
        )),
    }
}

/// Checks how many arguments a method has got.
pub fn check_count(name: &str, given: usize, min: usize, max: usize) -> Result<(), Fault> {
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
    Err(Fault::new(
        ErrorKind::Call,
        format!("method `{name}` takes {count}"),
    ))
}

fn wrong_type(name: &str, expected: &str, value: &Value) -> String {
    let ty = value.type_name();
    format!("method `{name}` expected `{expected}`, got `{ty}`")
}

fn array<'a>(parts: impl IntoIterator<Item = &'a str>) -> Value {
    let parts = parts.into_iter().map(|part| Value::Str(part.into()));
    Value::array(parts.collect())
}
