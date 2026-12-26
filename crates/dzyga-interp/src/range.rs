//! A range of integers: `1..3`, `1...3`, `1..` without an end and `..3` without a start.

use std::fmt;
use std::rc::Rc;

use dzyga_runtime::error_kind::ErrorKind;
use dzyga_runtime::range::{self, Owner};

use crate::fault::Fault;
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
        self.plain().fmt(f)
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

    /// The same range as compiled programs have it.
    pub fn plain(&self) -> range::Range {
        range::Range {
            start: self.start,
            end: self.end,
            exclusive: self.exclusive,
        }
    }

    /// The first and the last number when counting from `start` to `end`. `None` if there are none.
    fn edges(&self, start: i64, end: i64) -> Option<(i64, i64)> {
        self.plain().edges(start, end)
    }

    /// The start. A range without one never gets here: it cannot be iterated.
    fn first(&self) -> i64 {
        self.start.expect("iteration always begins from a start")
    }

    /// An error if a loop cannot go over the range.
    pub fn check_walk(&self) -> Result<(), Fault> {
        let passes = self.plain().passes();
        passes.map(drop).map_err(Fault::of(ErrorKind::Call))
    }

    /// How many times the loop will run. A number that does not fit in `Int` cannot be reached.
    pub fn passes(&self) -> i64 {
        let passes = self.plain().passes();
        passes.expect("iteration always begins from a start")
    }

    /// The number at this position in the iteration. Without an end they can run out.
    pub fn item(&self, index: i64) -> Outcome {
        let item = self.first().checked_add(index).map(Value::Int);
        item.ok_or_else(|| Fault::new(ErrorKind::Overflow, range::no_next()))
    }

    /// The numbers of the elements that get into a slice of an array of this size.
    pub fn slice(&self, size: usize) -> Result<std::ops::Range<usize>, Fault> {
        let part = self.plain().slice(size, Owner::Array);
        part.map_err(Fault::of(ErrorKind::Index))
    }

    /// A method without a block. The name and the number of arguments are already checked.
    pub fn method(&self, name: &str, args: &[Value]) -> Outcome {
        if let [wanted] = args {
            return self.include(wanted);
        }
        match name {
            "size" | "sum" => {
                self.edges_for(name)?;
                let number = self.plain().number(name);
                number
                    .map(Value::Int)
                    .map_err(Fault::of(ErrorKind::Overflow))
            }
            "to_a" => {
                let edges = self.edges_for(name)?;
                let size = usize::try_from(range::count(edges)).ok();
                let Some(mut items) = size.and_then(ops::list) else {
                    return Err(Fault::last(self.plain().no_room()));
                };
                if let Some((first, last)) = edges {
                    items.extend((first..=last).map(Value::Int));
                }
                Ok(Value::array(items))
            }
            _ => unreachable!("the name is in `methods`"),
        }
    }

    /// The first and the last number for a method that needs both bounds.
    fn edges_for(&self, name: &str) -> Result<Option<(i64, i64)>, Fault> {
        let edges = self.plain().both_edges(name);
        edges.map_err(Fault::of(ErrorKind::Call))
    }

    /// An error if there is nothing to begin with.
    pub fn check_start(&self, name: &str) -> Result<(), Fault> {
        match self.start {
            Some(_) => Ok(()),
            None => Err(Fault::new(
                ErrorKind::Call,
                format!("`{name}`: range `{self}` has no start"),
            )),
        }
    }

    /// An error if the iteration never ends.
    pub fn check_end(&self, name: &str) -> Result<(), Fault> {
        match self.end {
            Some(_) => Ok(()),
            None => Err(Fault::new(
                ErrorKind::Call,
                format!("`{name}`: range `{self}` has no end"),
            )),
        }
    }

    /// `sort`, `max`, `min`, `max!` or `min!`: the numbers already stand in order.
    pub fn best(&self, name: &str) -> Outcome {
        self.check_start(name)?;
        let Some(end) = self.end else {
            return Err(Fault::new(
                ErrorKind::Call,
                format!("`{name}`: range `{self}` has no end"),
            ));
        };
        let edges = self.edges(self.first(), end);
        Ok(match (name, edges) {
            ("sort", _) => return self.method("to_a", &[]),
            ("max!" | "min!", None) => return Err(Fault::no_elements(name)),
            (_, None) => Value::Nil,
            ("max" | "max!", Some((_, last))) => Value::Int(last),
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
                return Err(Fault::new(
                    ErrorKind::Type,
                    format!("`include?` looks for a number in `Range`, found `{ty}`"),
                ));
            }
        }
        Ok(Value::Bool(self.plain().has(compare)))
    }
}
