//! `sort`, `sort_in_place`, `max` and `min` of an array. An own `<=>` is program code, so a service
//! call asks to compare two elements at a time. Numbers and strings are sorted in Rust.

use std::cmp::Ordering;
use std::rc::Rc;

use dzyga_ir::{BinaryOp, Literal, Program};

use crate::ops;
use crate::run::{Called, Frame, Step};
use crate::steps::{self, Steps};
use crate::value::{Array, Value, Walk};

pub const METHODS: &[&str] = &["sort", "sort_in_place", "max", "min"];

/// What is left to do with the elements.
pub struct Sorting {
    task: Task,
    /// While it is here, nothing can be added to the array.
    walk: Option<Walk>,
    /// The array for `sort_in_place`.
    place: Option<Rc<Array>>,
    /// Whether we are waiting for the result of an own `<=>`.
    waits: bool,
}

enum Task {
    Merge(Merge),
    Best(Best),
}

/// The largest element, or the smallest one.
struct Best {
    best: Value,
    /// In reverse order.
    rest: Vec<Value>,
    op: BinaryOp,
}

/// A merge sort from pairs up. It always ends, whatever the answers are.
struct Merge {
    /// It consists of sorted parts, `width` elements in each one.
    items: Vec<Value>,
    /// The same elements after this pass.
    done: Vec<Value>,
    width: usize,
    /// The next elements of the two parts that are being merged.
    left: usize,
    right: usize,
}

/// Calls one of `METHODS`.
pub fn start(program: &Program, array: &Rc<Array>, name: &str) -> Result<Called, String> {
    let items = array.items.borrow();
    let is_sort = matches!(name, "sort" | "sort_in_place");
    let is_own = |first| steps::own_operator(program, first, "<=>").is_some();
    if !items.first().is_some_and(is_own) {
        check(&items)?;
        if !is_sort {
            return plain_best(&items, name).copy().map(Called::Value);
        }
        let sorted = items.iter().map(Value::copy);
        let mut sorted = sorted.collect::<Result<Vec<_>, _>>()?;
        drop(items);
        sorted.sort_by(order);
        let place = (name == "sort_in_place").then_some(array);
        return Ok(Called::Value(finish(sorted, place)));
    }
    let copies = items.iter().map(Value::copy);
    let mut copies = copies.collect::<Result<Vec<_>, _>>()?;
    drop(items);
    let task = if is_sort {
        Task::Merge(Merge {
            done: Vec::with_capacity(copies.len()),
            items: copies,
            width: 1,
            left: 0,
            right: 1,
        })
    } else {
        copies.reverse();
        Task::Best(Best {
            best: copies.pop().expect("an empty array is handled above"),
            rest: copies,
            op: if name == "max" {
                BinaryOp::Greater
            } else {
                BinaryOp::Less
            },
        })
    };
    let mut sorting = Sorting {
        task,
        walk: Some(Walk::array(array)),
        place: (name == "sort_in_place").then(|| array.clone()),
        waits: false,
    };
    Ok(match sorting.next(program, &Value::Nil)? {
        Step::Done(value) => Called::Value(value),
        Step::Call(first) => {
            let steps = Steps::Sort {
                first: Some(first),
                sorting,
            };
            Called::Frame(Box::new(Frame::steps(steps)))
        }
        Step::Last(_) | Step::Fail(_) => unreachable!("a comparison is always a call"),
    })
}

fn finish(items: Vec<Value>, place: Option<&Rc<Array>>) -> Value {
    match place {
        Some(array) => {
            *array.items.borrow_mut() = items;
            Value::Array(array.clone())
        }
        None => Value::array(items),
    }
}

/// Sorting in Rust can crash if the order is inconsistent, so values without an order are found in
/// advance. After it there are only numbers, only strings or one value.
fn check(items: &[Value]) -> Result<(), String> {
    if let Some((first, rest)) = items.split_first() {
        for item in rest {
            ops::binary(BinaryOp::Less, first, item)?;
        }
    }
    Ok(())
}

fn plain_best(items: &[Value], name: &str) -> Value {
    let wanted = if name == "max" {
        Ordering::Greater
    } else {
        Ordering::Less
    };
    let better = |best, item| {
        if order(item, best) == wanted {
            item
        } else {
            best
        }
    };
    items.iter().reduce(better).cloned().unwrap_or(Value::Nil)
}

/// The order of numbers or strings.
fn order(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Int(a), Value::Int(b)) => a.cmp(b),
        (Value::Float(a), Value::Float(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
        (Value::Int(a), Value::Float(b)) => ops::int_with_float(*a, *b),
        (Value::Float(a), Value::Int(b)) => ops::int_with_float(*b, *a).reverse(),
        (Value::Str(a), Value::Str(b)) => a.cmp(b),
        _ => unreachable!("`check` does not let anything else through"),
    }
}

impl Sorting {
    /// `value` is the result of the previous call.
    pub fn next(&mut self, program: &Program, value: &Value) -> Result<Step, String> {
        if std::mem::take(&mut self.waits) {
            self.answer(value);
        }
        while let Some((op, left, right)) = self.question() {
            match steps::binary(program, op, left, right, Literal::Other)? {
                Called::Value(value) => self.answer(&value),
                Called::Frame(frame) => {
                    self.waits = true;
                    return Ok(Step::Call(frame));
                }
            }
        }
        // The array is not walked any more.
        self.walk = None;
        Ok(Step::Done(match &mut self.task {
            Task::Merge(merge) => finish(std::mem::take(&mut merge.items), self.place.as_ref()),
            Task::Best(best) => best.best.clone(),
        }))
    }

    /// What to compare now. `None` when everything is ready.
    fn question(&mut self) -> Option<(BinaryOp, &Value, &Value)> {
        match &mut self.task {
            Task::Best(best) => {
                let item = best.rest.last()?;
                Some((best.op, item, &best.best))
            }
            Task::Merge(merge) => {
                let (left, right) = merge.pair()?;
                // The left one goes first if they are equal.
                Some((BinaryOp::Less, &merge.items[right], &merge.items[left]))
            }
        }
    }

    fn answer(&mut self, value: &Value) {
        let yes = matches!(value, Value::Bool(true));
        match &mut self.task {
            Task::Best(best) => {
                let item = best.rest.pop().expect("it was just being compared");
                if yes {
                    best.best = item;
                }
            }
            Task::Merge(merge) => merge.take(yes),
        }
    }
}

impl Merge {
    /// The start of the right part and the end of both.
    fn parts(&self) -> (usize, usize) {
        let start = self.done.len() / (2 * self.width) * (2 * self.width);
        let end = |parts: usize| (start + parts * self.width).min(self.items.len());
        (end(1), end(2))
    }

    /// The numbers of the two elements to compare. Moves everything that needs no comparison.
    fn pair(&mut self) -> Option<(usize, usize)> {
        loop {
            let size = self.items.len();
            if self.done.len() == size {
                self.items = std::mem::take(&mut self.done);
                self.width = self.width.saturating_mul(2);
                if self.width >= size {
                    return None;
                }
                self.done.reserve(size);
                (self.left, self.right) = (0, self.width);
            }
            let (middle, end) = self.parts();
            if self.left < middle && self.right < end {
                return Some((self.left, self.right));
            }
            let rest = (self.left..middle).chain(self.right..end);
            for id in rest {
                self.done.push(self.items[id].clone());
            }
            (self.left, self.right) = (end, end + self.width);
        }
    }

    fn take(&mut self, is_right: bool) {
        let next = if is_right {
            &mut self.right
        } else {
            &mut self.left
        };
        self.done.push(self.items[*next].clone());
        *next += 1;
    }
}
