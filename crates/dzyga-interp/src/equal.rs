//! Сравнение через `==`. Свой `==` это код программы, поэтому сначала собираем пары, для
//! которых его надо вызвать, а вызывает их по одной служебный вызов.

use std::rc::Rc;

use dzyga_ir::{BinaryOp, Program};

use crate::keys::{self, Action, check_type};
use crate::ops::mismatch;
use crate::run::{Called, Frame, Step};
use crate::steps::Steps;
use crate::table::Table;
use crate::value::{Array, DEEP_STRUCTS, Lock, MAX_NESTING, Object, Value, Variant, check_nesting};

/// Сравнение двух значений слева направо.
struct Comparison {
    /// Что ещё проверить кодом программы, в обратном порядке.
    calls: Vec<Check>,
    /// Что получится, если всё это равно.
    end: Result<bool, String>,
}

enum Check {
    /// Свой `==` левого значения.
    Own(Value, Value),
    /// Есть ли в этом `Hash` или `Set` такой ключ и то же ли при нём значение. У ключа свой
    /// `hash` или `==`.
    Entry {
        key: Value,
        value: Value,
        table: Rc<Table>,
        /// Сколько коллекций и другого вокруг `value`.
        depth: usize,
        strict: bool,
    },
    /// Чем кончилось сравнение вложенных значений, когда всё перед этим равно.
    End(Result<bool, String>),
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
    let now = compare(program, op, left, right, 0, true);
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
        let now = compare(program, op, item, wanted, 0, true);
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

/// Равны ли два ключа с одним `hash`. Те, что сравнить нельзя, здесь просто разные: иначе
/// `panic` зависел бы от того, совпал ли `hash` случайно.
pub fn same_key(program: &Program, left: &Value, right: &Value) -> Result<Called, String> {
    let op = BinaryOp::Eq;
    let now = compare(program, op, left, right, 0, false);
    if now.calls.is_empty() {
        return now.end.map(|same| found(op, same));
    }
    Ok(Search::frame(now, Vec::new(), right, op))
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
            let check = self.now.calls.pop().expect("это сейчас проверяли");
            self.checked(program, check, value)?;
        }
        loop {
            if let Some(check) = self.now.calls.last() {
                self.waits = true;
                match check {
                    Check::End(_) => {
                        self.waits = false;
                        let Some(Check::End(end)) = self.now.calls.pop() else {
                            unreachable!("она последняя");
                        };
                        if !end? {
                            self.now.calls.clear();
                            self.now.end = Ok(false);
                        }
                        continue;
                    }
                    Check::Own(left, right) => {
                        let object = left.object().expect("свой `==` есть только у объекта");
                        let method = program.classes[object.class].method("==");
                        let func = method.expect("свой `==` здесь есть").func;
                        let args = vec![left.clone(), right.clone()];
                        return Ok(Step::Call(Box::new(Frame::new(program, func, args, 0))));
                    }
                    Check::Entry { key, table, .. } => {
                        match keys::start(program, table, key.clone(), Action::Find)? {
                            Called::Frame(frame) => return Ok(Step::Call(frame)),
                            Called::Value(found) => {
                                self.waits = false;
                                let check = self.now.calls.pop().expect("она последняя");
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

    /// Учитывает результат этой проверки.
    fn checked(&mut self, program: &Program, check: Check, result: &Value) -> Result<(), String> {
        let same = match (check, result) {
            (Check::Own(..), Value::Bool(same)) => *same,
            (Check::Own(left, _), _) => {
                let object = left.object().expect("свой `==` есть только у объекта");
                let class = program.classes[object.class].title();
                let ty = result.type_name();
                return Err(format!("`==` {class} вернул `{ty}`, а нужен `Bool`"));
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
                // Ключ есть, осталось сравнить значения, а потом всё, что было дальше.
                let other = &found.parts[0];
                let inner = compare(program, self.op, &value, other, depth, strict);
                self.now.calls.push(Check::End(inner.end));
                self.now.calls.extend(inner.calls);
                return Ok(());
            }
            (Check::Entry { .. }, _) => false,
            (Check::End(_), _) => unreachable!("она ничего не вызывает"),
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

/// `strict` это ошибка ли, когда типы разные.
fn compare(
    program: &Program,
    op: BinaryOp,
    left: &Value,
    right: &Value,
    depth: usize,
    strict: bool,
) -> Comparison {
    let mut pairs = Pairs {
        program,
        op,
        strict,
        calls: Vec::new(),
    };
    let end = pairs.equal(left, right, depth);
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

/// `equal` вызывает сама себя, поэтому каждый вид значений разбирает отдельный метод: так она
/// занимает меньше стека.
impl Pairs<'_> {
    /// Равны ли значения, если свой `==` везде вернёт `true`. `depth` это сколько коллекций,
    /// структур, вариантов и кортежей уже вокруг.
    fn equal(&mut self, left: &Value, right: &Value, depth: usize) -> Result<bool, String> {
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
                check_nesting(depth, "массивов")?;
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
                check_nesting(depth, "кортежей")?;
                self.all(a, b, depth)
            }
            (Value::Range(a), Value::Range(b)) => Ok(a == b),
            (Value::Lambda(a), Value::Lambda(b)) => Ok(Rc::ptr_eq(a, b)),
            (Value::Object(a), Value::Object(b)) if self.program.related(a.class, b.class) => {
                Ok(self.objects(left, right))
            }
            (Value::Struct(a), Value::Struct(b)) if a.class == b.class => {
                if self.has_own(a) {
                    return self.own_structs(left, right);
                }
                if depth >= MAX_NESTING {
                    return Err(DEEP_STRUCTS.into());
                }
                self.fields(a, b, depth)
            }
            (Value::Error(a), Value::Error(b)) => {
                let (a, b) = (&a.object, &b.object);
                if a.class != b.class {
                    return Ok(false);
                }
                check_nesting(depth, "ошибок")?;
                self.fields(a, b, depth)
            }
            (Value::Variant(a), Value::Variant(b)) if a.of == b.of => {
                if a.variant != b.variant {
                    return Ok(false);
                }
                check_nesting(depth, "вариантов")?;
                self.all(&a.data, &b.data, depth)
            }
            (Value::Variant(variant), Value::Symbol(name))
            | (Value::Symbol(name), Value::Variant(variant)) => self.symbol(variant, name),
            _ if self.strict => Err(mismatch(self.op, left, right)),
            _ => Ok(false),
        }
    }

    /// Равны ли эти значения попарно. Разное число значений это «не равны».
    fn all(&mut self, left: &[Value], right: &[Value], depth: usize) -> Result<bool, String> {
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

    fn different_tuples(&self, left: usize, right: usize) -> Result<bool, String> {
        if !self.strict {
            return Ok(false);
        }
        let op = self.op.text();
        Err(format!(
            "`{op}` не подходит: слева кортеж, в котором частей {left}, а справа {right}"
        ))
    }

    fn objects(&mut self, left: &Value, right: &Value) -> bool {
        let (a, b) = (left.as_object(), right.as_object());
        match self.program.classes[a.class].method("==") {
            // Свой `==` ждёт объект класса, где он объявлен впервые.
            Some(method) if self.program.inherits(b.class, method.owner) => {
                self.calls.push(Check::Own(left.clone(), right.clone()));
                true
            }
            Some(_) => false,
            None => same(left, right),
        }
    }

    fn own_structs(&mut self, left: &Value, right: &Value) -> Result<bool, String> {
        let lock = Some(Lock::Operator("==".into()));
        let check = Check::Own(left.copy()?.at(lock), right.copy()?);
        self.calls.push(check);
        Ok(true)
    }

    fn fields(&mut self, a: &Object, b: &Object, depth: usize) -> Result<bool, String> {
        for id in 0..self.program.classes[a.class].fields.len() {
            let (a, b) = (a.get(id, self.program)?, b.get(id, self.program)?);
            if !self.equal(&a, &b, depth + 1)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn symbol(&self, variant: &Variant, name: &str) -> Result<bool, String> {
        match self.program.enums[variant.of].compared(name) {
            Ok(id) => Ok(id == variant.variant),
            Err(reason) if self.strict => Err(reason),
            Err(_) => Ok(false),
        }
    }

    /// Есть ли в `b` все ключи из `a` и те же ли при них значения.
    fn tables(&mut self, a: &Table, b: &Rc<Table>, depth: usize) -> Result<bool, String> {
        if a.size() != b.size() {
            return Ok(false);
        }
        let mut same = true;
        a.each(|key, value| {
            // Когда нашли разницу, остальное не смотрим.
            if same {
                same = match self.other_value(key, value, b, depth + 1)? {
                    Other::Value(other) => self.equal(value, &other, depth + 1)?,
                    Other::Missing => false,
                    Other::Later => true,
                };
            }
            Ok::<(), String>(())
        })?;
        Ok(same)
    }

    /// Значение при таком же ключе в другой коллекции. `depth` это сколько всего вокруг `value`.
    fn other_value(
        &mut self,
        key: &Value,
        value: &Value,
        table: &Rc<Table>,
        depth: usize,
    ) -> Result<Other, String> {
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
    /// Нужен код программы, проверку уже отложили.
    Later,
}
