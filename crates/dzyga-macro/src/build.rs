//! The new text: the code of a quote with everything that `$` puts into it.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;

use dzyga_interp::{Code, Value};
use dzyga_syntax::ast::{Expr, ExprKind, Hole, Quote, StrPiece};
use dzyga_syntax::{Copied, Keyword, MARK, Op, Span};

use crate::shown;

/// A piece of the new text and what in it came from the old one.
#[derive(Default)]
pub struct Built {
    pub text: String,
    pub copies: Vec<Copied>,
    /// Names from `$(...)`.
    pub names: Vec<Span>,
}

impl Built {
    pub fn copy(&mut self, text: &str, from: usize) {
        if !text.is_empty() {
            self.copies.push(Copied {
                start: self.text.len(),
                len: text.len(),
                from,
            });
            self.text.push_str(text);
        }
    }

    pub fn append(&mut self, other: Self) {
        let shift = self.text.len();
        self.text.push_str(&other.text);
        let copies = other.copies.into_iter().map(|part| Copied {
            start: part.start + shift,
            ..part
        });
        self.copies.extend(copies);
        let names = other.names.into_iter().map(|name| Span {
            start: name.start + shift,
            end: name.end + shift,
        });
        self.names.extend(names);
    }
}

/// The code of an argument or from `#{}` in it, and its place.
pub type Piece = (Expr, Span);

/// Puts together the result of one call.
pub struct Builder<'a> {
    pub quotes: &'a HashMap<usize, Arc<Quote>>,
    pub pieces: &'a [Piece],
    /// The block of the call.
    pub block: Option<Span>,
    /// The text with the call and where it starts.
    pub text: &'a str,
    pub base: usize,
    /// The number for variables of the next quote.
    pub number: &'a Cell<usize>,
    /// The text is for a person: it has indentation and no extra parentheses.
    pub is_shown: bool,
}

/// Why something cannot be inserted. It is shown at the call.
type Outcome<T> = Result<T, String>;

impl Builder<'_> {
    pub fn quote_text(&self, id: usize) -> &Quote {
        self.quotes.get(&id).expect("every quote is known")
    }

    /// The code of the quote. `in_type`: it is a line in the body of a type, and a variable with a
    /// type is a field there.
    pub fn quote(&self, id: usize, values: &[Value], in_type: bool) -> Outcome<Built> {
        let quote = self.quote_text(id);
        let number = self.number.get();
        self.number.set(number + 1);
        let mut built = Built::default();
        let mut done = 0;
        let mut names = quote.names.clone();
        names.retain(|name| !(in_type && name.is_field));
        names.sort_by_key(|name| name.span.start);
        names.dedup_by_key(|name| name.span.start);
        let mut names = names.into_iter().peekable();
        let holes = quote.holes.iter().zip(values).map(Some).chain([None]);
        for next in holes {
            let until = next.map_or(usize::MAX, |(hole, _)| hole.span.start);
            while let Some(name) = names.next_if(|name| name.span.start < until) {
                let (start, end) = (name.span.start - quote.start, name.span.end - quote.start);
                built.text.push_str(&quote.code[done..end]);
                if name.is_short {
                    built.text.push_str(": ");
                    built.text.push_str(&quote.code[start..end]);
                }
                built.text.push(MARK);
                built.text.push_str(&number.to_string());
                done = end;
                if name.is_short {
                    // The colon is already there.
                    done += quote.code[end..].find(':').map_or(0, |colon| colon + 1);
                }
            }
            let Some((hole, value)) = next else {
                break;
            };
            let start = hole.span.start - quote.start;
            let end = hole.span.end - quote.start;
            if hole.place.in_string.is_some()
                && !hole.is_name
                && let Some(text) = literal_of(value).as_ref().and_then(plain_text)
            {
                let before = quote.code[..start].trim_end();
                let open = before.len() - "#{".len();
                let after = &quote.code[end..];
                let close = end + after.find('}').map_or(0, |close| close + 1);
                built.text.push_str(&quote.code[done..open]);
                built.text.push_str(&escaped(&text));
                done = close;
                continue;
            }
            built.text.push_str(&quote.code[done..start]);
            if hole.is_name {
                let start = built.text.len();
                built.text.push_str(&self.name(hole, value)?);
                let end = built.text.len();
                built.names.push(Span { start, end });
            } else {
                let in_type = in_type && hole.place.is_line;
                self.piece(&mut built, hole, value, in_type)?;
            }
            done = end;
        }
        built.text.push_str(&quote.code[done..]);
        Ok(built)
    }

    /// The name from `$(...)`.
    fn name(&self, hole: &Hole, value: &Value) -> Outcome<String> {
        let literal = literal_of(value);
        let name = match &literal {
            Some(Value::Str(name) | Value::Symbol(name)) => name,
            Some(other) => {
                let text = code(other).unwrap_or_else(|_| other.type_name().to_string());
                return Err(format!(
                    "`{text}` cannot be a name, a string or a symbol is needed in `$(...)`"
                ));
            }
            None => {
                return Err(format!(
                    "{} cannot be a name, a string or a symbol is needed in `$(...)`",
                    value.type_name()
                ));
            }
        };
        let is_setter = hole.place.is_declared && name.ends_with('=');
        let plain = if is_setter {
            &name[..name.len() - 1]
        } else {
            name
        };
        if !is_name(plain) || is_keyword(plain) {
            return Err(format!("`{name}` cannot be a name"));
        }
        Ok(name.to_string())
    }

    /// The code or the value from `$name`.
    fn piece(&self, to: &mut Built, hole: &Hole, value: &Value, in_type: bool) -> Outcome<()> {
        let place = hole.place;
        match value.inner() {
            Value::Code(piece) => match &**piece {
                Code::Arg { id, .. } => {
                    let (expr, span) = &self.pieces[*id];
                    let text = &self.text[span.start - self.base..span.end - self.base];
                    // `puts [1].map do ... end` gives the block to `puts`.
                    let ends_with_block =
                        matches!(expr.kind, ExprKind::Call { .. }) && text.ends_with("end");
                    let raw =
                        place.is_line || place.in_pattern || is_whole(expr) && !ends_with_block;
                    self.wrapped(to, *span, if raw { ("", "") } else { ("(", ")") });
                }
                Code::Block => {
                    let span = self.block.expect("the block is given: this is checked");
                    let around = if self.is_shown && !place.is_line {
                        let (start, end) = (span.start - self.base, span.end - self.base);
                        let code = shown::block(&shown::part(self.text, start, end));
                        shown::insert(&mut to.text, &code);
                        return Ok(());
                    } else if place.is_line {
                        ("", "")
                    } else {
                        ("(begin\n", "\nend)")
                    };
                    self.wrapped(to, span, around);
                }
                Code::Quote { id, values } => {
                    let inside = self.quote(*id, values, in_type)?;
                    if self.is_shown {
                        let mut code = shown::flat(&inside.text);
                        if !place.is_line {
                            code = if self.quote_text(*id).is_value {
                                shown::value(&code, false)
                            } else {
                                shown::block(&code)
                            };
                        }
                        shown::insert(&mut to.text, &code);
                    } else if place.is_line {
                        to.append(inside);
                    } else {
                        self.value(to, *id, inside);
                    }
                }
            },
            Value::Array(_) if has_code(value) => {
                // As a separate line these are statements, in an expression an array.
                let (open, comma, close) = if place.is_line {
                    ("", "\n", "")
                } else {
                    ("[", ", ", "]")
                };
                let indent = shown::indent(&to.text).to_string();
                to.text.push_str(open);
                for (i, item) in value.items().unwrap_or_default().iter().enumerate() {
                    if i > 0 {
                        if self.is_shown && place.is_line {
                            to.text.push('\n');
                            to.text.push_str(&indent);
                        } else {
                            to.text.push_str(comma);
                        }
                    }
                    self.piece(to, hole, item, in_type)?;
                }
                to.text.push_str(close);
            }
            literal => {
                let text = code(literal)?;
                if text.starts_with('-') && !place.in_pattern {
                    to.text.push_str(&format!("({text})"));
                } else {
                    to.text.push_str(&text);
                }
            }
        }
        Ok(())
    }

    /// The code of a quote inside an expression.
    pub fn value(&self, to: &mut Built, id: usize, inside: Built) {
        // The last line can end with a comment.
        let (open, close) = if self.quote_text(id).is_value {
            ("(", "\n)")
        } else {
            ("(begin\n", "\nend)")
        };
        to.text.push_str(open);
        to.append(inside);
        to.text.push_str(close);
    }

    fn wrapped(&self, to: &mut Built, span: Span, (open, close): (&str, &str)) {
        let (from, end) = (span.start - self.base, span.end - self.base);
        to.text.push_str(open);
        if self.is_shown {
            shown::insert(&mut to.text, &shown::part(self.text, from, end));
        } else {
            to.copy(&self.text[from..end], from);
        }
        to.text.push_str(close);
    }
}

fn has_code(value: &Value) -> bool {
    let items = value.items().unwrap_or_default();
    items.iter().any(|item| match item.inner() {
        Value::Code(_) => true,
        Value::Array(_) => has_code(item),
        _ => false,
    })
}

/// Whether the expression stays whole without parentheses.
fn is_whole(expr: &Expr) -> bool {
    matches!(
        expr.kind,
        ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Str(_)
            | ExprKind::Symbol(_)
            | ExprKind::Bool(_)
            | ExprKind::Nil
            | ExprKind::SelfRef
            | ExprKind::Name(_)
            | ExprKind::Local(_)
            | ExprKind::Const(_)
            | ExprKind::Path { .. }
            | ExprKind::Applied(_)
            | ExprKind::Type(_)
            | ExprKind::Call { .. }
            | ExprKind::Index { .. }
            | ExprKind::Array(_)
            | ExprKind::Set(_)
            | ExprKind::Tuple(_)
    )
}

/// The value of a literal: a number, a string without `#{}`, a symbol, `true`, `false`, `nil` or an
/// array of them.
pub fn literal(expr: &Expr) -> Option<Value> {
    Some(match &expr.kind {
        ExprKind::Nil => Value::Nil,
        ExprKind::Bool(value) => Value::Bool(*value),
        ExprKind::Int(value) => Value::Int(i64::try_from(*value).ok()?),
        ExprKind::Float(value) => Value::Float(*value),
        ExprKind::Symbol(name) => Value::Symbol(name.as_str().into()),
        ExprKind::Str(pieces) => {
            let mut text = String::new();
            for piece in pieces {
                match piece {
                    StrPiece::Text(part) => text.push_str(part),
                    StrPiece::Value(_) => return None,
                }
            }
            Value::Str(text.into())
        }
        ExprKind::Unary {
            op: Op::Minus,
            value,
        } => match value.kind {
            ExprKind::Int(value) => Value::Int(0_i64.checked_sub_unsigned(value)?),
            ExprKind::Float(value) => Value::Float(-value),
            _ => return None,
        },
        ExprKind::Array(items) => {
            let items: Option<Vec<Value>> = items.iter().map(literal).collect();
            Value::array(items?)
        }
        _ => return None,
    })
}

/// The ready value: also the value of an argument that is a literal.
fn literal_of(value: &Value) -> Option<Value> {
    match value.inner() {
        Value::Code(piece) => match &**piece {
            Code::Arg { value, .. } => value.clone(),
            _ => None,
        },
        Value::Array(_) if has_code(value) => None,
        value => Some(value.clone()),
    }
}

/// The value as it looks in a string.
fn plain_text(value: &Value) -> Option<String> {
    match value {
        Value::Nil => Some(String::new()),
        Value::Str(text) | Value::Symbol(text) => Some(text.to_string()),
        _ => code(value).ok(),
    }
}

/// The value as it is written in a program.
fn code(value: &Value) -> Outcome<String> {
    Ok(match value.inner() {
        Value::Nil => "nil".into(),
        Value::Bool(value) => value.to_string(),
        Value::Int(value) => value.to_string(),
        Value::Float(value) if value.is_finite() => dzyga_runtime::float_text(*value),
        Value::Float(_) => return Err("this `Float` cannot be written as a number".into()),
        Value::Symbol(name) if is_name(name.strip_suffix('!').unwrap_or(name)) => {
            format!(":{name}")
        }
        Value::Symbol(name) => return Err(format!("symbol `{name}` cannot be written in code")),
        Value::Str(text) => format!("\"{}\"", escaped(text)),
        Value::Array(_) => {
            let items = value.items().unwrap_or_default();
            let items: Result<Vec<String>, String> = items.iter().map(code).collect();
            format!("[{}]", items?.join(", "))
        }
        other => {
            return Err(format!(
                "`{}` cannot be inserted with `$`, only code, numbers, strings, symbols, `true`, \
                 `false`, `nil` and arrays of them",
                other.type_name()
            ));
        }
    })
}

/// The text inside quotes.
fn escaped(text: &str) -> String {
    let mut code = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' => code.push_str("\\n"),
            '\r' => code.push_str("\\r"),
            '\t' => code.push_str("\\t"),
            '"' | '\\' | '#' => {
                code.push('\\');
                code.push(c);
            }
            c => code.push(c),
        }
    }
    code
}

fn is_name(name: &str) -> bool {
    let name = name.strip_suffix('?').unwrap_or(name);
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_keyword(name: &str) -> bool {
    Keyword::ALL.iter().any(|word| word.text() == name)
}
