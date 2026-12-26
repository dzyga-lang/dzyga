//! Comparison with `==`. An own `==` is program code, so first we collect the pairs that need it,
//! and then a service call calls it for them one by one.

use std::rc::Rc;

use dzyga_ir::{BinaryOp, Program};
use dzyga_runtime::error_kind::ErrorKind;

use crate::fault::Fault;
use crate::keys::{self, Action, check_type};
use crate::ops::mismatch;
use crate::run::{Called, Frame, Step};
use crate::steps::Steps;
use crate::table::Table;
use crate::value::{Array, DEEP_STRUCTS, Lock, MAX_NESTING, Object, Value, Variant, check_nesting};

/// A comparison of two values from left to right.
struct Comparison {
    /// What else to check with program code, in reverse order.
    calls: Vec<Check>,
    /// The result if all of this is equal.
    end: Result<bool, Fault>,
}

enum Check {
    /// The own `==` of the left value.
    Own(Value, Value),
    /// Whether this `Hash` or `Set` has such a key with the same value. The key has its own
    /// `hash` or `==`.
    Entry {
        key: Value,
        value: Value,
        table: Rc<Table>,
        /// How many collections and other things are around `value`.
        depth: usize,
        strict: bool,
    },
    /// How the comparison of nested values ended when everything before it is equal.
    End(Result<bool, Fault>),
}

/// Looks for the first value equal to `wanted`.
pub struct Search {
    now: Comparison,
    /// The other values in reverse order. Only `include?` has them.
    rest: Vec<Value>,
    wanted: Value,
    op: BinaryOp,
    /// Whether we are waiting for the result of an own `==`.
    waits: bool,
}

/// `left == right` or `left != right`.
pub fn equal(
    program: &Program,
    op: BinaryOp,
    left: &Value,
    right: &Value,
) -> Result<Called, Fault> {
    let now = compare(program, op, left, right, 0, true);
    if now.calls.is_empty() {
        return now.end.map(|same| found(op, same));
    }
    Ok(Search::frame(now, Vec::new(), right, op))
}

/// `array.include?(wanted)`
pub fn include(program: &Program, array: &Array, wanted: &Value) -> Result<Called, Fault> {
    let op = BinaryOp::Eq;
    let items = array.items.borrow();
    for (i, item) in items.iter().enumerate() {
        let now = compare(program, op, item, wanted, 0, true);
        if !now.calls.is_empty() {
            // An own `==` can change the array, so we remember the rest.
            let rest = items[i + 1..].iter().rev().map(Value::copy);
            let rest = rest.collect::<Result<_, Fault>>()?;
            return Ok(Search::frame(now, rest, wanted, op));
        }
        if now.end? {
            return Ok(found(op, true));
        }
    }
    Ok(found(op, false))
}

/// Whether two keys with the same `hash` are equal. Keys that cannot be compared are just different
/// here: otherwise `panic` would depend on whether the `hash` matched by accident.
pub fn same_key(program: &Program, left: &Value, right: &Value) -> Result<Called, Fault> {
    let op = BinaryOp::Eq;
    let now = compare(program, op, left, right, 0, false);
    if now.calls.is_empty() {
        return now.end.map(|same| found(op, same));
    }
    Ok(Search::frame(now, Vec::new(), right, op))
}

/// Whether it is the same object.
fn same(left: &Value, right: &Value) -> bool {
    match (left.inner(), right.inner()) {
        (Value::Object(a), Value::Object(b)) => Rc::ptr_eq(a, b),
        _ => false,
    }
}

/// The built-in `==` of an object or a struct, even if it has its own.
pub fn plain(program: &Program, left: &Value, right: &Value) -> Result<Called, Fault> {
    let op = BinaryOp::Eq;
    let (Value::Struct(a), Value::Struct(b)) = (left.inner(), right.inner()) else {
        return Ok(found(op, same(left, right)));
    };
    if a.class != b.class {
        return Ok(found(op, false));
    }
    let now = collect(program, op, true, |pairs| pairs.fields(a, b, 0));
    if now.calls.is_empty() {
        return now.end.map(|same| found(op, same));
    }
    Ok(Search::frame(now, Vec::new(), right, op))
}

fn found(op: BinaryOp, same: bool) -> Called {
    Called::Value(result(op, same))
}

fn result(op: BinaryOp, same: bool) -> Value {
    Value::Bool(same != (op == BinaryOp::NotEq))
}

impl Search {
    fn frame(now: Comparison, rest: Vec<Value>, wanted: &Value, op: BinaryOp) -> Called {
        let search = Self {
            now,
            rest,
            wanted: wanted.clone(),
            op,
            waits: false,
        };
        Called::Frame(Box::new(Frame::steps(Steps::Equal(search))))
    }

    /// `value` is the result of the previous call.
    pub fn next(&mut self, program: &Program, value: &Value) -> Result<Step, Fault> {
        if std::mem::take(&mut self.waits) {
            let check = self.now.calls.pop().expect("this was just being checked");
            self.checked(program, check, value)?;
        }
        loop {
            if let Some(check) = self.now.calls.last() {
                self.waits = true;
                match check {
                    Check::End(_) => {
                        self.waits = false;
                        let Some(Check::End(end)) = self.now.calls.pop() else {
                            unreachable!("it is the last one");
                        };
                        if !end? {
                            self.now.calls.clear();
                            self.now.end = Ok(false);
                        }
                        continue;
                    }
                    Check::Own(left, right) => {
                        let object = left.object().expect("only an object has its own `==`");
                        let method = program.classes[object.class].method("==");
                        let func = method.expect("there is an own `==` here").func;
                        let args = vec![left.clone(), right.clone()];
                        return Ok(Step::Call(Box::new(Frame::new(program, func, args, 0))));
                    }
                    Check::Entry { key, table, .. } => {
                        match keys::start(program, table, key.clone(), Action::Find)? {
                            Called::Frame(frame) => return Ok(Step::Call(frame)),
                            Called::Value(found) => {
                                self.waits = false;
                                let check = self.now.calls.pop().expect("it is the last one");
                                self.checked(program, check, &found)?;
                            }
                        }
                        continue;
                    }
                }
            }
            if std::mem::replace(&mut self.now.end, Ok(false))? {
                return Ok(Step::Done(result(self.op, true)));
            }
            let Some(item) = self.rest.pop() else {
                return Ok(Step::Done(result(self.op, false)));
            };
            self.now = compare(program, self.op, &item, &self.wanted, 0, true);
        }
    }

    /// Takes the result of this check into account.
    fn checked(&mut self, program: &Program, check: Check, result: &Value) -> Result<(), Fault> {
        let same = match (check, result) {
            (Check::Own(..), Value::Bool(same)) => *same,
            (Check::Own(left, _), _) => {
                let object = left.object().expect("only an object has its own `==`");
                let class = program.classes[object.class].title();
                let ty = result.type_name();
                return Err(Fault::new(
                    ErrorKind::Type,
                    format!("`==` of {class} returned `{ty}`, expected `Bool`"),
                ));
            }
            (
                Check::Entry {
                    value,
                    depth,
                    strict,
                    ..
                },
                Value::Tuple(found),
            ) => {
                // The key is there, what is left is the values and then everything after them.
                let other = &found.parts[0];
                let inner = compare(program, self.op, &value, other, depth, strict);
                self.now.calls.push(Check::End(inner.end));
                self.now.calls.extend(inner.calls);
                return Ok(());
            }
            (Check::Entry { .. }, _) => false,
            (Check::End(_), _) => unreachable!("it does not call anything"),
        };
        if !same {
            self.now = Comparison {
                calls: Vec::new(),
                end: Ok(false),
            };
        }
        Ok(())
    }
}

/// `strict` is whether different types are an error.
fn compare(
    program: &Program,
    op: BinaryOp,
    left: &Value,
    right: &Value,
    depth: usize,
    strict: bool,
) -> Comparison {
    collect(program, op, strict, |pairs| pairs.equal(left, right, depth))
}

fn collect(
    program: &Program,
    op: BinaryOp,
    strict: bool,
    look: impl FnOnce(&mut Pairs) -> Result<bool, Fault>,
) -> Comparison {
    let mut pairs = Pairs {
        program,
        op,
        strict,
        calls: Vec::new(),
    };
    let end = look(&mut pairs);
    pairs.calls.reverse();
    Comparison {
        calls: pairs.calls,
        end,
    }
}

struct Pairs<'a> {
    program: &'a Program,
    op: BinaryOp,
    strict: bool,
    calls: Vec<Check>,
}

/// `equal` calls itself, so each kind of values has a separate method: this way it
/// takes less stack.
impl Pairs<'_> {
    /// Whether the values are equal if every own `==` returns `true`. `depth` is how many
    /// collections, structs, variants and tuples are already around.
    fn equal(&mut self, left: &Value, right: &Value, depth: usize) -> Result<bool, Fault> {
        match (left.inner(), right.inner()) {
            (Value::Nil, Value::Nil) => Ok(true),
            (Value::Nil, _) | (_, Value::Nil) => Ok(false),
            (Value::Bool(a), Value::Bool(b)) => Ok(a == b),
            (Value::Int(a), Value::Int(b)) => Ok(a == b),
            (Value::Float(a), Value::Float(b)) => Ok(a == b),
            (Value::Int(a), Value::Float(b)) | (Value::Float(b), Value::Int(a)) => {
                Ok(*a as f64 == *b)
            }
            (Value::Str(a), Value::Str(b)) | (Value::Symbol(a), Value::Symbol(b)) => Ok(a == b),
            (Value::Array(a), Value::Array(b)) => {
                check_nesting(depth, "arrays")?;
                self.all(&a.items.borrow(), &b.items.borrow(), depth)
            }
            (Value::Hash(a), Value::Hash(b)) => {
                check_nesting(depth, "`Hash`")?;
                self.tables(a, b, depth)
            }
            (Value::Set(a), Value::Set(b)) => {
                check_nesting(depth, "`Set`")?;
                self.tables(a, b, depth)
            }
            (Value::Tuple(a), Value::Tuple(b)) => {
                let (a, b) = (&a.parts, &b.parts);
                if a.len() != b.len() {
                    return self.different_tuples(a.len(), b.len());
                }
                check_nesting(depth, "tuples")?;
                self.all(a, b, depth)
            }
            (Value::Range(a), Value::Range(b)) => Ok(a == b),
            (Value::Lambda(a), Value::Lambda(b)) => Ok(Rc::ptr_eq(a, b)),
            (Value::Future(a), Value::Future(b)) => Ok(Rc::ptr_eq(a, b)),
            (Value::Object(a), Value::Object(b)) if self.program.related(a.class, b.class) => {
                Ok(self.objects(left, right))
            }
            (Value::Struct(a), Value::Struct(b)) if a.class == b.class => {
                if self.has_own(a) {
                    return self.own_structs(left, right);
                }
                if depth >= MAX_NESTING {
                    return Err(Fault::new(ErrorKind::Recursion, DEEP_STRUCTS));
                }
                self.fields(a, b, depth)
            }
            // Different types can have the same mixin.
            (Value::Object(a) | Value::Struct(a), Value::Object(b) | Value::Struct(b))
                if self.program.related(a.class, b.class) =>
            {
                match self.program.classes[a.class].method("==") {
                    Some(method) if self.program.inherits(b.class, method.owner) => {
                        self.own_structs(left, right)
                    }
                    _ => Ok(false),
                }
            }
            (Value::Error(a), Value::Error(b)) => {
                let (a, b) = (&a.object, &b.object);
                if a.class != b.class {
                    return Ok(false);
                }
                check_nesting(depth, "errors")?;
                self.fields(a, b, depth)
            }
            (Value::Variant(a), Value::Variant(b)) if a.of == b.of => {
                if a.variant != b.variant {
                    return Ok(false);
                }
                check_nesting(depth, "variants")?;
                self.all(&a.data, &b.data, depth)
            }
            (Value::Variant(variant), Value::Symbol(name))
            | (Value::Symbol(name), Value::Variant(variant)) => self.symbol(variant, name),
            _ if self.strict => Err(Fault::new(ErrorKind::Type, mismatch(self.op, left, right))),
            _ => Ok(false),
        }
    }

    /// Whether these values are equal in pairs. A different number of values means "not equal".
    fn all(&mut self, left: &[Value], right: &[Value], depth: usize) -> Result<bool, Fault> {
        if left.len() != right.len() {
            return Ok(false);
        }
        for (a, b) in left.iter().zip(right) {
            if !self.equal(a, b, depth + 1)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn different_tuples(&self, left: usize, right: usize) -> Result<bool, Fault> {
        if !self.strict {
            return Ok(false);
        }
        let op = self.op.text();
        Err(Fault::new(
            ErrorKind::Type,
            format!(
                "`{op}` does not work: the tuple on the left has parts: {left}, on the right: {right}"
            ),
        ))
    }

    fn objects(&mut self, left: &Value, right: &Value) -> bool {
        let (a, b) = (left.as_object(), right.as_object());
        match self.program.classes[a.class].method("==") {
            // An own `==` expects an object of the class where it was first declared.
            Some(method) if self.program.inherits(b.class, method.owner) => {
                self.calls.push(Check::Own(left.clone(), right.clone()));
                true
            }
            Some(_) => false,
            None => same(left, right),
        }
    }

    fn own_structs(&mut self, left: &Value, right: &Value) -> Result<bool, Fault> {
        let lock = Some(Lock::Operator("==".into()));
        let check = Check::Own(left.copy()?.at(lock), right.copy()?);
        self.calls.push(check);
        Ok(true)
    }

    fn fields(&mut self, a: &Object, b: &Object, depth: usize) -> Result<bool, Fault> {
        for id in 0..self.program.classes[a.class].fields.len() {
            let (a, b) = (a.get(id, self.program)?, b.get(id, self.program)?);
            if !self.equal(&a, &b, depth + 1)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn symbol(&self, variant: &Variant, name: &str) -> Result<bool, Fault> {
        match self.program.enums[variant.of].compared(name) {
            Ok(id) => Ok(id == variant.variant),
            Err(reason) if self.strict => Err(Fault::new(ErrorKind::Type, reason)),
            Err(_) => Ok(false),
        }
    }

    /// Whether `b` has all the keys from `a` with the same values.
    fn tables(&mut self, a: &Table, b: &Rc<Table>, depth: usize) -> Result<bool, Fault> {
        if a.size() != b.size() {
            return Ok(false);
        }
        let mut same = true;
        a.each(|key, value| {
            // Once a difference is found, we do not look at the rest.
            if same {
                same = match self.other_value(key, value, b, depth + 1)? {
                    Other::Value(other) => self.equal(value, &other, depth + 1)?,
                    Other::Missing => false,
                    Other::Later => true,
                };
            }
            Ok::<(), Fault>(())
        })?;
        Ok(same)
    }

    /// The value under the same key in the other collection. `depth` is how much is around `value`.
    fn other_value(
        &mut self,
        key: &Value,
        value: &Value,
        table: &Rc<Table>,
        depth: usize,
    ) -> Result<Other, Fault> {
        if let Err(reason) = check_type(self.program, table, key) {
            return if self.strict {
                Err(reason)
            } else {
                Ok(Other::Missing)
            };
        }
        if let Some(found) = keys::find_now(self.program, table, key)? {
            return Ok(found.map_or(Other::Missing, Other::Value));
        }
        self.calls.push(Check::Entry {
            key: key.clone(),
            value: value.clone(),
            table: table.clone(),
            depth,
            strict: self.strict,
        });
        Ok(Other::Later)
    }

    fn has_own(&self, object: &Object) -> bool {
        self.program.classes[object.class].method("==").is_some()
    }
}

enum Other {
    Value(Value),
    Missing,
    /// Program code is needed, the check is already postponed.
    Later,
}
