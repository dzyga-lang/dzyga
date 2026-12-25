//! A range of integers: `1..3`, `1...3`, `1..` without an end and `..3` without a start.

use std::cmp::Ordering;
use std::fmt;
use std::rc::Rc;

use crate::ops::{self, Outcome, int_with_float};
use crate::value::Value;

/// Ranges are equal when they are written the same way, not when they have the same numbers.
#[derive(Debug, PartialEq, Eq, Hash)]
pub struct Range {
    /// `None` for `..3`
    pub start: Option<i64>,
    /// `None` for `1..`
    pub end: Option<i64>,
    /// `1...3`
    pub exclusive: bool,
}

impl fmt::Display for Range {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let dots = if self.exclusive { "..." } else { ".." };
        let bound = |bound: Option<i64>| bound.map_or(String::new(), |bound| bound.to_string());
        write!(f, "{}{dots}{}", bound(self.start), bound(self.end))
    }
}

/// What a slice is taken from.
#[derive(Clone, Copy)]
pub enum Owner {
    Array,
    String,
}

impl Owner {
    fn word(self) -> &'static str {
        match self {
            Self::Array => "array",
            Self::String => "string",
        }
    }

    /// The name of a variable for the advice in an error.
    fn example(self) -> &'static str {
        match self {
            Self::Array => "items",
            Self::String => "text",
        }
    }
}

impl Range {
    /// `Bound` has already checked the bounds.
    pub fn value(start: Option<&Value>, end: Option<&Value>, exclusive: bool) -> Value {
        let int = |value: &Value| match value {
            Value::Int(n) => *n,
            _ => unreachable!("a bound is always `Int`"),
        };
        Value::Range(Rc::new(Self {
            start: start.map(int),
            end: end.map(int),
            exclusive,
        }))
    }

    /// The first and the last number when counting from `start` to `end`. `None` if there are none.
    fn edges(&self, start: i64, end: i64) -> Option<(i64, i64)> {
        let last = if self.exclusive {
            end.checked_sub(1)?
        } else {
            end
        };
        (start <= last).then_some((start, last))
    }

    /// The start. A range without one never gets here: it cannot be iterated.
    fn first(&self) -> i64 {
        self.start.expect("iteration always begins from a start")
    }

    /// How many times the loop will run. A number that does not fit in `Int` cannot be reached.
    pub fn passes(&self) -> i64 {
        let count = self.end.map(|end| count(self.edges(self.first(), end)));
        count.map_or(i64::MAX, |count| i64::try_from(count).unwrap_or(i64::MAX))
    }

    /// The number at this position in the iteration. Without an end they can run out.
    pub fn item(&self, index: i64) -> Outcome {
        let item = self.first().checked_add(index).map(Value::Int);
        item.ok_or_else(|| format!("`Int` overflow: {} + 1", i64::MAX))
    }

    /// The numbers of the elements that get into a slice of an array or a string of this size.
    pub fn slice(&self, size: usize, owner: Owner) -> Result<std::ops::Range<usize>, String> {
        let word = owner.word();
        if let Some(advice) = self.positive_form(owner) {
            return Err(format!(
                "slice `{self}` has a negative bound, but there is no counting from the end, \
                 the {word} size is {size}. Write `{advice}`"
            ));
        }
        let first = self.start.unwrap_or(0);
        let start = usize::try_from(first).ok();
        let Some(start) = start.filter(|start| *start <= size) else {
            return Err(format!(
                "slice `{self}` starts after the end of the {word}, the {word} size is {size}"
            ));
        };
        let edges = self.end.map(|end| self.edges(first, end));
        let end = match edges {
            None => size,
            Some(None) => start,
            Some(Some((_, last))) => {
                usize::try_from(last).map_or(size, |last| last.saturating_add(1).min(size))
            }
        };
        // The start can be right after the last element, but the end cannot be further.
        Ok(start..end.max(start))
    }

    /// How to write the slice if a bound is negative.
    fn positive_form(&self, owner: Owner) -> Option<String> {
        let name = owner.example();
        let place = |bound: i64| match bound {
            0.. => bound.to_string(),
            _ => format!("{name}.size - {}", bound.unsigned_abs()),
        };
        let negative = self.start.is_some_and(|start| start < 0);
        let start = self.start.map_or(String::new(), place);
        match self.end {
            Some(-1) if !self.exclusive => {
                let start = if start.is_empty() { "0" } else { &start };
                Some(format!("{name}[{start}..]"))
            }
            Some(end) if end < 0 || negative => {
                let dots = if self.exclusive { "..." } else { ".." };
                Some(format!("{name}[{start}{dots}{}]", place(end)))
            }
            None if negative => Some(format!("{name}[{start}..]")),
            _ => None,
        }
    }

    /// A method without a block. The name and the number of arguments are already checked.
    pub fn method(&self, name: &str, args: &[Value]) -> Outcome {
        if let [wanted] = args {
            return self.include(wanted);
        }
        let Some(start) = self.start else {
            return Err(format!("`{name}`: range `{self}` has no start"));
        };
        let Some(end) = self.end else {
            return Err(format!("`{name}`: range `{self}` has no end"));
        };
        let edges = self.edges(start, end);
        let count = count(edges);
        let int = |value: i128| {
            let value = i64::try_from(value).map(Value::Int);
            value.map_err(|_| format!("`{name}`: the result for `{self}` does not fit in `Int`"))
        };
        match name {
            "size" => int(count),
            // The biggest product here is about 2^126.
            "sum" => int(edges.map_or(0, |(first, last)| {
                count * (i128::from(first) + i128::from(last)) / 2
            })),
            "to_a" => {
                let size = usize::try_from(count).ok();
                let Some(mut items) = size.and_then(ops::list) else {
                    return Err(format!(
                        "`to_a`: not enough memory for the numbers of `{self}`"
                    ));
                };
                if let Some((first, last)) = edges {
                    items.extend((first..=last).map(Value::Int));
                }
                Ok(Value::array(items))
            }
            _ => unreachable!("the name is in `methods`"),
        }
    }

    /// An error if there is nothing to begin with.
    pub fn check_start(&self, name: &str) -> Result<(), String> {
        match self.start {
            Some(_) => Ok(()),
            None => Err(format!("`{name}`: range `{self}` has no start")),
        }
    }

    /// An error if the iteration never ends.
    pub fn check_end(&self, name: &str) -> Result<(), String> {
        match self.end {
            Some(_) => Ok(()),
            None => Err(format!("`{name}`: range `{self}` has no end")),
        }
    }

    /// `sort`, `max` or `min`: the numbers already stand in order.
    pub fn best(&self, name: &str) -> Outcome {
        self.check_start(name)?;
        let Some(end) = self.end else {
            return Err(format!("`{name}`: range `{self}` has no end"));
        };
        let edges = self.edges(self.first(), end);
        Ok(match (name, edges) {
            ("sort", _) => return self.method("to_a", &[]),
            (_, None) => Value::Nil,
            ("max", Some((_, last))) => Value::Int(last),
            (_, Some((first, _))) => Value::Int(first),
        })
    }

    /// Whether the number is between the bounds.
    pub fn include(&self, wanted: &Value) -> Outcome {
        let compare = |bound: i64| match wanted {
            Value::Int(n) => bound.cmp(n),
            Value::Float(n) => int_with_float(bound, *n),
            _ => unreachable!("only a number gets here"),
        };
        match wanted {
            Value::Int(_) | Value::Float(_) => {}
            Value::Nil => return Ok(Value::Bool(false)),
            _ => {
                let ty = wanted.type_name();
                return Err(format!(
                    "`include?` looks for a number in `Range`, found `{ty}`"
                ));
            }
        }
        let after_start = self.start.is_none_or(|start| compare(start).is_le());
        let before_end = match self.end.map(compare) {
            None | Some(Ordering::Greater) => true,
            Some(Ordering::Equal) => !self.exclusive,
            Some(Ordering::Less) => false,
        };
        Ok(Value::Bool(after_start && before_end))
    }
}

fn count(edges: Option<(i64, i64)>) -> i128 {
    edges.map_or(0, |(first, last)| i128::from(last) - i128::from(first) + 1)
}
