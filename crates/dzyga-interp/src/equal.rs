//! Сравнение через `==`. Свой `==` это код программы, поэтому сначала собираем пары, для
//! которых его надо вызвать, а вызывает их по одной служебный вызов.

use std::rc::Rc;

use dzyga_ir::{BinaryOp, Program};

use crate::ops::mismatch;
use crate::run::{Called, Frame, Step};
use crate::steps::Steps;
use crate::value::{Array, DEEP_STRUCTS, Lock, MAX_NESTING, Object, Value, check_nesting};

/// Сравнение двух значений слева направо.
struct Comparison {
    /// Для этих пар надо вызвать свой `==`, в обратном порядке.
    calls: Vec<(Value, Value)>,
    /// Что получится, если все вызовы вернут `true`.
    end: Result<bool, String>,
}

/// Ищет первое значение, равное `wanted`.
pub struct Search {
    now: Comparison,
    /// Остальные значения в обратном порядке. Есть только у `include?`.
    rest: Vec<Value>,
    wanted: Value,
    op: BinaryOp,
    /// Ждём ли результат своего `==`.
    waits: bool,
}

/// `left == right` или `left != right`.
pub fn equal(
    program: &Program,
    op: BinaryOp,
    left: &Value,
    right: &Value,
) -> Result<Called, String> {
    let now = compare(program, op, left, right);
    if now.calls.is_empty() {
        return now.end.map(|same| found(op, same));
    }
    Ok(Search::frame(now, Vec::new(), right, op))
}

/// `array.include?(wanted)`
pub fn include(program: &Program, array: &Array, wanted: &Value) -> Result<Called, String> {
    let op = BinaryOp::Eq;
    let items = array.items.borrow();
    for (i, item) in items.iter().enumerate() {
        let now = compare(program, op, item, wanted);
        if !now.calls.is_empty() {
            // Свой `==` может изменить массив, поэтому остальное запоминаем.
            let rest = items[i + 1..].iter().rev().map(Value::copy);
            let rest = rest.collect::<Result<_, String>>()?;
            return Ok(Search::frame(now, rest, wanted, op));
        }
        if now.end? {
            return Ok(found(op, true));
        }
    }
    Ok(found(op, false))
}

/// Тот же ли это объект.
pub fn same(left: &Value, right: &Value) -> bool {
    match (left.inner(), right.inner()) {
        (Value::Object(a), Value::Object(b)) => Rc::ptr_eq(a, b),
        _ => false,
    }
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

    /// `value` это результат прошлого вызова.
    pub fn next(&mut self, program: &Program, value: &Value) -> Result<Step, String> {
        if std::mem::take(&mut self.waits) {
            let (left, _) = self.now.calls.pop().expect("эту пару сейчас сравнивали");
            match value {
                Value::Bool(true) => {}
                Value::Bool(false) => {
                    self.now = Comparison {
                        calls: Vec::new(),
                        end: Ok(false),
                    }
                }
                _ => {
                    let object = left.object().expect("свой `==` есть только у объекта");
                    let class = program.classes[object.class].title();
                    let ty = value.type_name();
                    return Err(format!("`==` {class} вернул `{ty}`, а нужен `Bool`"));
                }
            }
        }
        loop {
            if let Some((left, right)) = self.now.calls.last() {
                self.waits = true;
                let object = left.object().expect("свой `==` есть только у объекта");
                let method = program.classes[object.class].method("==");
                let func = method.expect("свой `==` здесь есть").func;
                let args = vec![left.clone(), right.clone()];
                return Ok(Step::Call(Box::new(Frame::new(program, func, args, 0))));
            }
            if std::mem::replace(&mut self.now.end, Ok(false))? {
                return Ok(Step::Done(result(self.op, true)));
            }
            let Some(item) = self.rest.pop() else {
                return Ok(Step::Done(result(self.op, false)));
            };
            self.now = compare(program, self.op, &item, &self.wanted);
        }
    }
}

fn compare(program: &Program, op: BinaryOp, left: &Value, right: &Value) -> Comparison {
    let mut pairs = Pairs {
        program,
        op,
        calls: Vec::new(),
    };
    let end = pairs.equal(left, right, 0);
    pairs.calls.reverse();
    Comparison {
        calls: pairs.calls,
        end,
    }
}

struct Pairs<'a> {
    program: &'a Program,
    op: BinaryOp,
    calls: Vec<(Value, Value)>,
}

impl Pairs<'_> {
    /// Равны ли значения, если свой `==` везде вернёт `true`. `depth` это сколько массивов,
    /// структур и вариантов уже вокруг.
    fn equal(&mut self, left: &Value, right: &Value, depth: usize) -> Result<bool, String> {
        Ok(match (left.inner(), right.inner()) {
            (Value::Nil, Value::Nil) => true,
            (Value::Nil, _) | (_, Value::Nil) => false,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a == b,
            (Value::Int(a), Value::Float(b)) | (Value::Float(b), Value::Int(a)) => *a as f64 == *b,
            (Value::Str(a), Value::Str(b)) | (Value::Symbol(a), Value::Symbol(b)) => a == b,
            (Value::Array(a), Value::Array(b)) => {
                check_nesting(depth, "массивов")?;
                let (a, b) = (a.items.borrow(), b.items.borrow());
                if a.len() != b.len() {
                    return Ok(false);
                }
                for (a, b) in a.iter().zip(b.iter()) {
                    if !self.equal(a, b, depth + 1)? {
                        return Ok(false);
                    }
                }
                true
            }
            (Value::Lambda(a), Value::Lambda(b)) => Rc::ptr_eq(a, b),
            (Value::Object(a), Value::Object(b)) if self.program.related(a.class, b.class) => {
                match self.program.classes[a.class].method("==") {
                    // Свой `==` ждёт объект класса, где он объявлен впервые.
                    Some(method) if self.program.inherits(b.class, method.owner) => {
                        self.calls.push((left.clone(), right.clone()));
                        true
                    }
                    Some(_) => false,
                    None => Rc::ptr_eq(a, b),
                }
            }
            (Value::Struct(a), Value::Struct(b)) if a.class == b.class => {
                if self.has_own(a) {
                    let lock = Some(Lock::Operator("==".into()));
                    self.calls.push((left.copy()?.at(lock), right.copy()?));
                    return Ok(true);
                }
                if depth >= MAX_NESTING {
                    return Err(DEEP_STRUCTS.into());
                }
                for id in 0..self.program.classes[a.class].fields.len() {
                    let (a, b) = (a.get(id, self.program)?, b.get(id, self.program)?);
                    if !self.equal(&a, &b, depth + 1)? {
                        return Ok(false);
                    }
                }
                true
            }
            (Value::Variant(a), Value::Variant(b)) if a.of == b.of => {
                if a.variant != b.variant {
                    return Ok(false);
                }
                check_nesting(depth, "вариантов")?;
                for (a, b) in a.data.iter().zip(&b.data) {
                    if !self.equal(a, b, depth + 1)? {
                        return Ok(false);
                    }
                }
                true
            }
            (Value::Variant(variant), Value::Symbol(name))
            | (Value::Symbol(name), Value::Variant(variant)) => {
                self.program.enums[variant.of].compared(name)? == variant.variant
            }
            _ => return Err(mismatch(self.op, left, right)),
        })
    }

    fn has_own(&self, object: &Object) -> bool {
        self.program.classes[object.class].method("==").is_some()
    }
}
