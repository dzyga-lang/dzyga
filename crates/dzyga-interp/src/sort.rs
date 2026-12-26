//! `sort`, `sort_in_place`, `max`, `min`, `max!` and `min!` of an array. An own `<=>` is program code, so a service
//! call asks to compare two elements at a time. Numbers and strings are sorted in Rust.

use std::cmp::Ordering;
use std::rc::Rc;

use dzyga_ir::{BinaryOp, Literal, Program};

use crate::fault::Fault;
use crate::ops;
use crate::run::{Called, Frame, Step};
use crate::steps::{self, Steps};
use crate::value::{Array, Value, Walk};

pub const METHODS: &[&str] = &["sort", "sort_in_place", "max", "min", "max!", "min!"];

/// What is left to do with the elements.
pub struct Sorting {
    task: Task,
    /// While it is here, nothing can be added to the array.
    walk: Option<Walk>,
    /// The array for `sort_in_place`.
    place: Option<Rc<Array>>,
    /// Whether we are waiting for the result of an own `<=>`.
    waits: bool,
    /// Whether the elements are pairs of a key and a value: only keys are compared, and only values
    /// stay in the result.
    by_keys: bool,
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
pub fn start(program: &Program, array: &Rc<Array>, name: &str) -> Result<Called, Fault> {
    let items = array.items.borrow();
    let is_sort = matches!(name, "sort" | "sort_in_place");
    let is_max = matches!(name, "max" | "max!");
    if items.is_empty() && name.ends_with('!') {
        return Err(Fault::no_elements(name));
    }
    let is_own = |first| steps::own_operator(program, first, "<=>").is_some();
    if !items.first().is_some_and(is_own) {
        check(&items)?;
        if !is_sort {
            return plain_best(&items, is_max).copy().map(Called::Value);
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
        Task::Merge(Merge::new(copies))
    } else {
        copies.reverse();
        Task::Best(Best {
            best: copies.pop().expect("an empty array is handled above"),
            rest: copies,
            op: if is_max {
                BinaryOp::Greater
            } else {
                BinaryOp::Less
            },
        })
    };
    let sorting = Sorting {
        task,
        walk: Some(Walk::array(array)),
        place: (name == "sort_in_place").then(|| array.clone()),
        waits: false,
        by_keys: false,
    };
    run(program, sorting)
}

fn run(program: &Program, mut sorting: Sorting) -> Result<Called, Fault> {
    Ok(match sorting.next(program, &Value::Nil)? {
        Step::Done(value) => Called::Value(value),
        Step::Call(first) => {
            let steps = Steps::Sort {
                first: Some(first),
                sorting,
            };
            Called::Frame(Box::new(Frame::steps(steps)))
        }
        Step::Last(_) | Step::Fail(_) | Step::Block(_) => {
            unreachable!("a comparison is always a call")
        }
    })
}

/// The elements of `array` in the order of the keys that stand at the same places in `keys`.
pub fn by_keys(program: &Program, array: &Array, keys: &Array) -> Result<Called, Fault> {
    let (items, keys) = (array.items.borrow(), keys.items.borrow());
    let is_own = |first| steps::own_operator(program, first, "<=>").is_some();
    if !keys.first().is_some_and(is_own) {
        check(&keys)?;
        let mut places: Vec<usize> = (0..items.len()).collect();
        places.sort_by(|a, b| order(&keys[*a], &keys[*b]));
        let sorted = places.into_iter().map(|place| items[place].clone());
        return Ok(Called::Value(Value::array(sorted.collect())));
    }
    let pairs = keys.iter().zip(&*items);
    let pairs = pairs.map(|(key, item)| Value::tuple(vec![key.clone(), item.clone()]));
    run(
        program,
        Sorting {
            task: Task::Merge(Merge::new(pairs.collect())),
            walk: None,
            place: None,
            waits: false,
            by_keys: true,
        },
    )
}

/// What is compared in a pair of a key and a value.
fn key(item: &Value, by_keys: bool) -> &Value {
    match item {
        Value::Tuple(pair) if by_keys => &pair.parts[0],
        _ => item,
    }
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
fn check(items: &[Value]) -> Result<(), Fault> {
    if let Some((first, rest)) = items.split_first() {
        for item in rest {
            ops::binary(BinaryOp::Less, first, item)?;
        }
    }
    Ok(())
}

fn plain_best(items: &[Value], is_max: bool) -> Value {
    let wanted = if is_max {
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
    pub fn next(&mut self, program: &Program, value: &Value) -> Result<Step, Fault> {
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
            Task::Merge(merge) => {
                let mut items = std::mem::take(&mut merge.items);
                if self.by_keys {
                    for item in &mut items {
                        if let Value::Tuple(pair) = item {
                            *item = pair.parts[1].clone();
                        }
                    }
                }
                finish(items, self.place.as_ref())
            }
            Task::Best(best) => best.best.clone(),
        }))
    }

    /// What to compare now. `None` when everything is ready.
    fn question(&mut self) -> Option<(BinaryOp, &Value, &Value)> {
        let by_keys = self.by_keys;
        match &mut self.task {
            Task::Best(best) => {
                let item = best.rest.last()?;
                Some((best.op, item, &best.best))
            }
            Task::Merge(merge) => {
                let (left, right) = merge.pair()?;
                // The left one goes first if they are equal.
                let of = |place: usize| key(&merge.items[place], by_keys);
                Some((BinaryOp::Less, of(right), of(left)))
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
    fn new(items: Vec<Value>) -> Self {
        Self {
            done: Vec::with_capacity(items.len()),
            items,
            width: 1,
            left: 0,
            right: 1,
        }
    }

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
