//! Computing `hash`. An own `hash` is program code, so first we collect everything that makes up
//! the number, and then a service call calls the own ones one by one.

use std::hash::{DefaultHasher, Hash, Hasher};

use dzyga_ir::{ClassId, Program};
use dzyga_runtime::error_kind::ErrorKind;

use crate::fault::Fault;
use crate::run::{Called, Frame, Step};
use crate::steps::Steps;
use crate::value::{DEEP_STRUCTS, Lock, MAX_NESTING, Object, Value, check_nesting};

/// What goes into the `hash` of a value, in order.
enum Part {
    Ready(u64),
    /// An object or a struct whose own `hash` must be called.
    Own(Value),
}

/// Calls the own `hash` methods and makes one out of them.
pub struct Mixer {
    state: DefaultHasher,
    rest: std::vec::IntoIter<Part>,
    /// The class whose `hash` is running now.
    waits: Option<ClassId>,
    /// This is the `hash` of the object itself: the number it returned is the result.
    alone: bool,
}

/// The `hash` of a value, the result is always `Int`. An error if it cannot be a key: we find that
/// out before program code starts running.
pub fn hash(program: &Program, value: &Value) -> Result<Called, Fault> {
    let mut parts = Parts {
        program,
        found: Vec::new(),
    };
    parts.add(value, 0)?;
    Ok(mix(parts.found))
}

/// The built-in `hash` of an object or a struct, even if it has its own.
pub fn plain(program: &Program, value: &Value) -> Result<Called, Fault> {
    let mut parts = Parts {
        program,
        found: Vec::new(),
    };
    match value.inner() {
        Value::Struct(object) => {
            parts.ready(6, object.class);
            parts.fields(object, 0)?;
        }
        value => {
            let object = value.object().expect("only an object has `super`");
            parts.found.push(Part::Ready(object.number()));
        }
    }
    Ok(mix(parts.found))
}

/// Makes one number out of all the parts.
fn mix(parts: Vec<Part>) -> Called {
    let has_own = parts.iter().any(|part| matches!(part, Part::Own(_)));
    let mut mixer = Mixer {
        state: DefaultHasher::new(),
        alone: has_own && parts.len() == 1,
        rest: parts.into_iter(),
        waits: None,
    };
    if has_own {
        let steps = Steps::Hash(mixer);
        return Called::Frame(Box::new(Frame::steps(steps)));
    }
    for part in mixer.rest.by_ref() {
        if let Part::Ready(part) = part {
            mixer.state.write_u64(part);
        }
    }
    Called::Value(mixer.finish())
}

impl Mixer {
    /// `value` is the result of the previous call.
    pub fn next(&mut self, program: &Program, value: &Value) -> Result<Step, Fault> {
        if let Some(class) = self.waits.take() {
            let Value::Int(own) = value else {
                let (class, ty) = (program.classes[class].title(), value.type_name());
                return Err(Fault::new(
                    ErrorKind::Type,
                    format!("`hash` of {class} returned `{ty}`, expected `Int`"),
                ));
            };
            if self.alone {
                return Ok(Step::Done(value.clone()));
            }
            self.state.write_i64(*own);
        }
        for part in self.rest.by_ref() {
            match part {
                Part::Ready(part) => self.state.write_u64(part),
                Part::Own(object) => {
                    let class = object.as_object().class;
                    let method = program.classes[class].method("hash");
                    let func = method.expect("there is an own `hash` here").func;
                    self.waits = Some(class);
                    let called = Frame::new(program, func, vec![object], 0);
                    return Ok(Step::Call(Box::new(called)));
                }
            }
        }
        Ok(Step::Done(self.finish()))
    }

    fn finish(&self) -> Value {
        number(&self.state)
    }
}

fn number(state: &DefaultHasher) -> Value {
    Value::Int(state.finish().cast_signed())
}

struct Parts<'a> {
    program: &'a Program,
    found: Vec<Part>,
}

impl Parts<'_> {
    /// Values that are equal by `==` must give the same result here. `depth` is how many
    /// tuples, structs and variants are already around.
    fn add(&mut self, value: &Value, depth: usize) -> Result<(), Fault> {
        match value.inner() {
            Value::Nil => self.ready(0, ()),
            Value::Bool(value) => self.ready(1, value),
            // `1 == 1.0`, so we compute them the same way.
            Value::Int(value) => self.float(*value as f64),
            Value::Float(value) => self.float(*value),
            Value::Str(text) => self.ready(3, text),
            Value::Symbol(name) => self.ready(4, name),
            Value::Variant(variant) => {
                // `Payment.pending == :pending`, so a variant is its name and data.
                let about = &self.program.enums[variant.of].variants[variant.variant];
                self.ready(4, &about.name);
                if !variant.data.is_empty() {
                    check_nesting(depth, "variants")?;
                    self.all(&variant.data, depth)?;
                }
            }
            Value::Tuple(tuple) => {
                check_nesting(depth, "tuples")?;
                self.ready(5, tuple.parts.len());
                self.all(&tuple.parts, depth)?;
            }
            Value::Object(object) => {
                if self.has_own(object) {
                    self.found.push(Part::Own(value.clone()));
                } else {
                    self.found.push(Part::Ready(object.number()));
                }
            }
            Value::Struct(object) => {
                if self.has_own(object) {
                    let lock = Some(Lock::Operator("hash".into()));
                    self.found.push(Part::Own(value.copy()?.at(lock)));
                    return Ok(());
                }
                if depth >= MAX_NESTING {
                    return Err(Fault::new(ErrorKind::Recursion, DEEP_STRUCTS));
                }
                self.ready(6, object.class);
                self.fields(object, depth)?;
            }
            Value::Error(error) => {
                check_nesting(depth, "errors")?;
                self.ready(7, error.object.class);
                self.fields(&error.object, depth)?;
            }
            Value::Range(range) => self.ready(8, range),
            Value::Array(_)
            | Value::Hash(_)
            | Value::Set(_)
            | Value::Lambda(_)
            | Value::Future(_)
            | Value::Post(_)
            | Value::Type(_)
            | Value::Code(_) => {
                let ty = value.type_name();
                return Err(Fault::new(
                    ErrorKind::Type,
                    format!(
                        "`{ty}` has no `hash`, it cannot be a key of `Hash` or a value of `Set`"
                    ),
                ));
            }
            Value::Place(_) | Value::Cell(_) => unreachable!("values never contain this"),
        }
        Ok(())
    }

    fn fields(&mut self, object: &Object, depth: usize) -> Result<(), Fault> {
        for field in 0..self.program.classes[object.class].fields.len() {
            self.add(&object.get(field, self.program)?, depth + 1)?;
        }
        Ok(())
    }

    fn all(&mut self, values: &[Value], depth: usize) -> Result<(), Fault> {
        values
            .iter()
            .try_for_each(|value| self.add(value, depth + 1))
    }

    /// `kind` is a separate number for each kind of values.
    fn ready(&mut self, kind: u8, value: impl Hash) {
        let mut state = DefaultHasher::new();
        (kind, value).hash(&mut state);
        self.found.push(Part::Ready(state.finish()));
    }

    fn float(&mut self, value: f64) {
        // `0.0 == -0.0`, but their bits are different.
        let value = if value == 0.0 { 0.0 } else { value };
        self.ready(2, value.to_bits());
    }

    fn has_own(&self, object: &Object) -> bool {
        self.program.classes[object.class].method("hash").is_some()
    }
}
