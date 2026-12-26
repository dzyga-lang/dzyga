//! Ranges of integers: `1..3`, `1...3`, `1..` without an end and `..3` without a start.

use std::cmp::Ordering;
use std::fmt;

use crate::error_kind::ErrorKind;

/// Ranges are equal when they are written the same way, not when they have the same numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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
    /// The first and the last number when counting from `start` to `end`. `None` if there are none.
    pub fn edges(&self, start: i64, end: i64) -> Option<(i64, i64)> {
        let last = if self.exclusive {
            end.checked_sub(1)?
        } else {
            end
        };
        (start <= last).then_some((start, last))
    }

    /// How many times a loop over the range will run. A number that does not fit in `Int` cannot
    /// be reached.
    pub fn passes(&self) -> Result<i64, String> {
        let Some(start) = self.start else {
            return Err(format!(
                "range `{self}` has no start, it cannot be iterated"
            ));
        };
        let count = self.end.map(|end| count(self.edges(start, end)));
        Ok(count.map_or(i64::MAX, |count| i64::try_from(count).unwrap_or(i64::MAX)))
    }

    /// How many elements `*` before the range gives.
    pub fn spread(&self) -> Result<i64, String> {
        let missing = match (self.start, self.end) {
            (None, _) => "start",
            (_, None) => "end",
            _ => return self.passes(),
        };
        Err(format!(
            "range `{self}` has no {missing}, it cannot be spread with `*`"
        ))
    }

    /// The first and the last number for the method `name`, which needs both bounds.
    pub fn both_edges(&self, name: &str) -> Result<Option<(i64, i64)>, String> {
        let Some(start) = self.start else {
            return Err(format!("`{name}`: range `{self}` has no start"));
        };
        let Some(end) = self.end else {
            return Err(format!("`{name}`: range `{self}` has no end"));
        };
        Ok(self.edges(start, end))
    }

    /// Whether the method `name` of the library can go over the range. Some of them need the end.
    /// Without a name of an error nothing can catch it.
    pub fn check(&self, name: &str) -> Result<(), (Option<ErrorKind>, String)> {
        let wrong = |reason| (Some(ErrorKind::Call), reason);
        if self.start.is_none() {
            return Err(wrong(format!("`{name}`: range `{self}` has no start")));
        }
        if !matches!(name, "to_a" | "sort" | "max" | "min" | "max!" | "min!") {
            return Ok(());
        }
        let count = count(self.both_edges(name).map_err(wrong)?);
        if matches!(name, "to_a" | "sort") && count > MAX_ITEMS as i128 {
            return Err((None, self.no_room()));
        }
        Ok(())
    }

    /// There are too many numbers for an array.
    pub fn no_room(&self) -> String {
        format!("`to_a`: not enough memory for the numbers of `{self}`")
    }

    /// The methods `size` and `sum`.
    pub fn number(&self, name: &str) -> Result<i64, String> {
        let edges = self.both_edges(name)?;
        let count = count(edges);
        let value = match (name, edges) {
            // The biggest product here is about 2^126.
            ("sum", Some((first, last))) => count * (i128::from(first) + i128::from(last)) / 2,
            _ => count,
        };
        i64::try_from(value)
            .map_err(|_| format!("`{name}`: the result for `{self}` does not fit in `Int`"))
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

    /// Whether the number is between the bounds. `compare` compares a bound with it.
    pub fn has(&self, compare: impl Fn(i64) -> Ordering) -> bool {
        let after_start = self.start.is_none_or(|start| compare(start).is_le());
        let before_end = match self.end.map(&compare) {
            None | Some(Ordering::Greater) => true,
            Some(Ordering::Equal) => !self.exclusive,
            Some(Ordering::Less) => false,
        };
        after_start && before_end
    }
}

/// The longest array that is created at once. The system can agree to give more memory than it
/// has, so we do not wait for its refusal. In `dzyga run` one element takes 24 bytes, so this is
/// 2.4 GB.
pub const MAX_ITEMS: usize = 100_000_000;

/// The argument of `first` and `each_slice`.
pub fn check_count(name: &str, count: i64) -> Result<(), String> {
    let (least, what) = match name {
        "first" => (0, "the number of elements cannot be negative"),
        "each_slice" => (1, "the size of a part must be at least 1"),
        _ => return Ok(()),
    };
    if count < least {
        return Err(format!("`{name}({count})`: {what}"));
    }
    Ok(())
}

/// How many arguments a call with `*` can have. Without a limit `f(*(1..n))` with a huge `n` would
/// take all the memory.
const MAX_ARGS: i64 = 10_000_000;

/// Whether a call can have so many arguments.
pub fn check_spread(count: i64) -> Result<(), String> {
    if count <= MAX_ARGS {
        return Ok(());
    }
    Err(format!(
        "too many arguments: {count}, a call with `*` can have at most {MAX_ARGS}"
    ))
}

/// How many numbers there are from the first one to the last one.
pub fn count(edges: Option<(i64, i64)>) -> i128 {
    edges.map_or(0, |(first, last)| i128::from(last) - i128::from(first) + 1)
}

/// The next number after the last one that fits in `Int`.
pub fn no_next() -> String {
    format!("`Int` overflow: {} + 1", i64::MAX)
}

/// The exact order: `a as f64` can round.
pub fn int_with_float(a: i64, b: f64) -> Ordering {
    let rough = (a as f64).partial_cmp(&b).unwrap_or(Ordering::Equal);
    rough.then_with(|| i128::from(a).cmp(&(b as i128)))
}
