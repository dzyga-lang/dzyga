//! Вычисление `hash`. Свой `hash` это код программы, поэтому сначала собираем всё, из чего
//! получится число, а потом служебный вызов по одному вызывает свои.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use dzyga_ir::{ClassId, Program};

use crate::run::{Called, Frame, Step};
use crate::steps::Steps;
use crate::value::{DEEP_STRUCTS, Lock, MAX_NESTING, Object, Value, check_nesting};

/// То, что по порядку входит в `hash` значения.
enum Part {
    Ready(u64),
    /// Объект или структура, у которой надо вызвать свой `hash`.
    Own(Value),
}

/// Вызывает свои `hash` и собирает из них один.
pub struct Mixer {
    state: DefaultHasher,
    rest: std::vec::IntoIter<Part>,
    /// Класс, `hash` которого сейчас выполняется.
    waits: Option<ClassId>,
    /// Это `hash` самого объекта: число, которое он вернул, и есть результат.
    alone: bool,
}

/// `hash` значения, результат всегда `Int`. Ошибка, если ключом оно быть не может: её находим
/// раньше, чем начинает работать код программы.
pub fn hash(program: &Program, value: &Value) -> Result<Called, String> {
    let mut parts = Parts {
        program,
        found: Vec::new(),
    };
    parts.add(value, 0)?;
    let parts = parts.found;
    let has_own = parts.iter().any(|part| matches!(part, Part::Own(_)));
    let mut mixer = Mixer {
        state: DefaultHasher::new(),
        alone: has_own && parts.len() == 1,
        rest: parts.into_iter(),
        waits: None,
    };
    if has_own {
        let steps = Steps::Hash(mixer);
        return Ok(Called::Frame(Box::new(Frame::steps(steps))));
    }
    for part in mixer.rest.by_ref() {
        if let Part::Ready(part) = part {
            mixer.state.write_u64(part);
        }
    }
    Ok(Called::Value(mixer.finish()))
}

/// Встроенный `hash` объекта, даже если у него есть свой.
pub fn plain(value: &Value) -> Value {
    let object = value.object().expect("`super` бывает только у объекта");
    let mut state = DefaultHasher::new();
    state.write_u64(address(object));
    number(&state)
}

impl Mixer {
    /// `value` это результат прошлого вызова.
    pub fn next(&mut self, program: &Program, value: &Value) -> Result<Step, String> {
        if let Some(class) = self.waits.take() {
            let Value::Int(own) = value else {
                let (class, ty) = (program.classes[class].title(), value.type_name());
                return Err(format!("`hash` {class} вернул `{ty}`, а нужен `Int`"));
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
                    let func = method.expect("свой `hash` здесь есть").func;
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

/// Пока объект где-то лежит, его адрес не займут.
fn address(object: &Rc<Object>) -> u64 {
    Rc::as_ptr(object).addr() as u64
}

struct Parts<'a> {
    program: &'a Program,
    found: Vec<Part>,
}

impl Parts<'_> {
    /// У равных по `==` значений здесь должно получиться одно и то же. `depth` это сколько
    /// кортежей, структур и вариантов уже вокруг.
    fn add(&mut self, value: &Value, depth: usize) -> Result<(), String> {
        match value.inner() {
            Value::Nil => self.ready(0, ()),
            Value::Bool(value) => self.ready(1, value),
            // `1 == 1.0`, поэтому считаем их одинаково.
            Value::Int(value) => self.float(*value as f64),
            Value::Float(value) => self.float(*value),
            Value::Str(text) => self.ready(3, text),
            Value::Symbol(name) => self.ready(4, name),
            Value::Variant(variant) => {
                // `Payment.pending == :pending`, поэтому вариант это его имя и данные.
                let about = &self.program.enums[variant.of].variants[variant.variant];
                self.ready(4, &about.name);
                if !variant.data.is_empty() {
                    check_nesting(depth, "вариантов")?;
                    self.all(&variant.data, depth)?;
                }
            }
            Value::Tuple(tuple) => {
                check_nesting(depth, "кортежей")?;
                self.ready(5, tuple.parts.len());
                self.all(&tuple.parts, depth)?;
            }
            Value::Object(object) => {
                if self.has_own(object) {
                    self.found.push(Part::Own(value.clone()));
                } else {
                    self.found.push(Part::Ready(address(object)));
                }
            }
            Value::Struct(object) => {
                if self.has_own(object) {
                    let lock = Some(Lock::Operator("hash".into()));
                    self.found.push(Part::Own(value.copy()?.at(lock)));
                    return Ok(());
                }
                if depth >= MAX_NESTING {
                    return Err(DEEP_STRUCTS.into());
                }
                self.ready(6, object.class);
                self.fields(object, depth)?;
            }
            Value::Error(error) => {
                check_nesting(depth, "ошибок")?;
                self.ready(7, error.object.class);
                self.fields(&error.object, depth)?;
            }
            Value::Range(range) => self.ready(8, range),
            Value::Array(_) | Value::Hash(_) | Value::Set(_) | Value::Lambda(_) => {
                let ty = value.type_name();
                return Err(format!(
                    "у `{ty}` нет `hash`, ключом `Hash` и значением `Set` он быть не может"
                ));
            }
            Value::Place(_) | Value::Cell(_) => unreachable!("такое в значениях не лежит"),
        }
        Ok(())
    }

    fn fields(&mut self, object: &Object, depth: usize) -> Result<(), String> {
        for field in 0..self.program.classes[object.class].fields.len() {
            self.add(&object.get(field, self.program)?, depth + 1)?;
        }
        Ok(())
    }

    fn all(&mut self, values: &[Value], depth: usize) -> Result<(), String> {
        values
            .iter()
            .try_for_each(|value| self.add(value, depth + 1))
    }

    /// `kind` это свой номер у каждого вида значений.
    fn ready(&mut self, kind: u8, value: impl Hash) {
        let mut state = DefaultHasher::new();
        (kind, value).hash(&mut state);
        self.found.push(Part::Ready(state.finish()));
    }

    fn float(&mut self, value: f64) {
        // `0.0 == -0.0`, а биты у них разные.
        let value = if value == 0.0 { 0.0 } else { value };
        self.ready(2, value.to_bits());
    }

    fn has_own(&self, object: &Object) -> bool {
        self.program.classes[object.class].method("hash").is_some()
    }
}
