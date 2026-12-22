//! Имена после точки у объектов и текст значений. Для них может понадобиться несколько
//! вызовов кода программы: их по очереди запускает служебный вызов в стеке интерпретатора.

use std::rc::Rc;

use dzyga_ir::{Access, ClassId, FuncId, Method, MethodParam, Program, Written};

use crate::ops;
use crate::run::{Called, Frame, MethodCall, Passed, Step, accept, needs_block, no_block};
use crate::value::{Object, Piece, Value};

/// Служебный вызов: что уже готово и что осталось.
pub enum Steps {
    /// Вычисляет значения параметров по умолчанию и вызывает метод.
    Method {
        func: FuncId,
        /// `self` и готовые аргументы.
        ready: Vec<Value>,
        /// Остальные параметры в обратном порядке.
        rest: Vec<Param>,
        passed: Option<Passed>,
        /// Ждём ли значение по умолчанию.
        waits: bool,
    },
    /// Вызывает свои `to_s` и склеивает текст.
    Text {
        text: String,
        rest: std::vec::IntoIter<Piece>,
        /// Имя класса, `to_s` которого сейчас выполняется.
        waits: Option<Rc<str>>,
    },
}

/// Откуда взять значение параметра.
pub enum Param {
    Given(Value),
    /// Функция значения по умолчанию.
    Default(FuncId),
}

impl Steps {
    /// `result` это результат прошлого шага.
    pub fn next(&mut self, program: &Program, result: Value) -> Result<Step, String> {
        match self {
            Self::Method {
                func,
                ready,
                rest,
                passed,
                waits,
            } => {
                if std::mem::take(waits) {
                    ready.push(result);
                }
                while let Some(param) = rest.pop() {
                    match param {
                        Param::Given(value) => ready.push(value),
                        Param::Default(default) => {
                            *waits = true;
                            let called = Frame::new(program, default, ready.clone(), 0);
                            return Ok(Step::Call(Box::new(called)));
                        }
                    }
                }
                let called = Frame::new(program, *func, std::mem::take(ready), 0);
                Ok(Step::Last(Box::new(called.with_block(passed.take()))))
            }
            Self::Text { text, rest, waits } => {
                if let Some(class) = waits.take() {
                    let Value::Str(part) = result else {
                        let ty = result.type_name();
                        return Err(format!(
                            "`to_s` класса `{class}` вернул `{ty}`, а нужен `String`"
                        ));
                    };
                    text.push_str(&part);
                }
                for piece in rest.by_ref() {
                    match piece {
                        Piece::Text(part) => text.push_str(&part),
                        Piece::Object(object) => {
                            let class = &program.classes[object.class];
                            let to_s = class.method("to_s").expect("свой `to_s` здесь есть");
                            *waits = Some(class.name.clone());
                            let args = vec![Value::Object(object)];
                            let called = Frame::new(program, to_s.func, args, 0);
                            return Ok(Step::Call(Box::new(called)));
                        }
                    }
                }
                Ok(Step::Done(Value::Str(std::mem::take(text).into())))
            }
        }
    }
}

/// Значение как строка для вывода.
pub fn text(program: &Program, value: &Value) -> Result<Called, String> {
    if let Value::Str(_) = value {
        return Ok(Called::Value(value.clone()));
    }
    let mut pieces = value.text(program)?;
    if let [Piece::Text(text)] = pieces.as_mut_slice() {
        return Ok(Called::Value(Value::Str(std::mem::take(text).into())));
    }
    let steps = Steps::Text {
        text: String::new(),
        rest: pieces.into_iter(),
        waits: None,
    };
    Ok(Called::Frame(Box::new(Frame::steps(steps))))
}

/// `object.name(...)`: метод, геттер или само поле.
pub fn call_method(
    program: &Program,
    object: &Rc<Object>,
    call: MethodCall,
) -> Result<Called, String> {
    let class = &program.classes[object.class];
    let name = call.name;
    let inside = call.class == Some(object.class);
    if let Some(method) = class.method(name) {
        if method.private && !inside {
            return Err(private_method(name, &class.name));
        }
        if name == "to_s" {
            return call.into_text(program);
        }
        let title = format!("`{name}` класса `{}`", class.name);
        let rest = arrange(method, &title, call.args, call.written)?;
        if method.block && call.block.is_none() {
            return Err(needs_block(&format!("{}.{name}", class.name)));
        }
        if !method.block && call.block.is_some() {
            return Err(no_block(&format!("{}.{name}", class.name)));
        }
        let steps = Steps::Method {
            func: method.func,
            ready: vec![Value::Object(object.clone())],
            rest,
            passed: accept(program, method.func, call.block)?,
            waits: false,
        };
        return Ok(Called::Frame(Box::new(Frame::steps(steps))));
    }
    if let Some(id) = class.field(name) {
        if class.fields[id].access == Access::Private && !inside {
            return Err(private_field(name, &class.name));
        }
        if !call.args.is_empty() || call.block.is_some() {
            let class = &class.name;
            return Err(format!(
                "`{name}` это поле класса `{class}`, аргументов и блока у него нет"
            ));
        }
        return object.get(id, program).map(Called::Value);
    }
    if name == "to_s" {
        return call.into_text(program);
    }
    Err(format!("у `{}` нет метода `{name}`", class.name))
}

/// Раскладывает аргументы по параметрам метода, результат в обратном порядке.
fn arrange(
    method: &Method,
    title: &str,
    args: Vec<Value>,
    written: &Written,
) -> Result<Vec<Param>, String> {
    let params = &method.params;
    let mut values: Vec<Option<Value>> = vec![None; params.len()];
    let unnamed = args.len() - written.labels.len();
    for (i, value) in args.into_iter().enumerate() {
        let index = if i < unnamed {
            if i >= params.len() {
                let (need, given) = (params.len(), unnamed);
                return Err(format!(
                    "лишний аргумент: у {title} параметров {need}, а передали {given}"
                ));
            }
            i
        } else {
            let label = &written.labels[i - unnamed];
            let found = params.iter().position(|param| param.name == *label);
            found.ok_or_else(|| format!("у {title} нет параметра `{label}`"))?
        };
        if values[index].is_some() {
            let name = &params[index].name;
            return Err(format!("в вызове {title} аргумент `{name}` уже есть"));
        }
        let int = written.ints.contains(&i);
        values[index] = Some(for_param(&params[index], value, int));
    }
    let ready = params.iter().zip(values).map(|(param, value)| {
        let default = param.default.map(Param::Default);
        value.map(Param::Given).or(default).ok_or_else(|| {
            let name = &param.name;
            format!("в вызове {title} не хватает аргумента `{name}`")
        })
    });
    let mut ready = ready.collect::<Result<Vec<Param>, String>>()?;
    ready.reverse();
    Ok(ready)
}

/// Целое число из кода для параметра `Float` становится дробным.
fn for_param(param: &MethodParam, value: Value, int: bool) -> Value {
    if param.float && int {
        ops::exact_float(&value)
    } else {
        value
    }
}

/// `object.name = value`: сеттер или само поле.
pub fn set_name(
    program: &Program,
    target: &Value,
    name: &str,
    value: &Value,
    int: bool,
    from: Option<ClassId>,
) -> Result<Called, String> {
    let Value::Object(object) = target else {
        let ty = target.type_name();
        return Err(format!("у `{ty}` нет поля `{name}`"));
    };
    let class = &program.classes[object.class];
    let inside = from == Some(object.class);
    if let Some(setter) = class.setter(name) {
        if setter.private && !inside {
            return Err(private_method(&setter.name, &class.name));
        }
        let value = for_param(&setter.params[0], value.clone(), int);
        let args = vec![target.clone(), value];
        let called = Frame::new(program, setter.func, args, 0);
        return Ok(Called::Frame(Box::new(called)));
    }
    let Some(id) = class.field(name) else {
        let class = &class.name;
        return Err(format!("у `{class}` нет поля или сеттера `{name}`"));
    };
    let field = &class.fields[id];
    match field.access {
        Access::Private if !inside => return Err(private_field(name, &class.name)),
        Access::Read if !inside => {
            let class = &class.name;
            return Err(format!(
                "поле `{name}` класса `{class}` снаружи менять нельзя: оно не `writable`"
            ));
        }
        _ => {}
    }
    let value = if field.float && int {
        ops::exact_float(value)
    } else {
        value.clone()
    };
    object.set(id, value.clone());
    Ok(Called::Value(value))
}

fn private_method(name: &str, class: &str) -> String {
    format!("`{name}` это `private` метод класса `{class}`, снаружи его вызвать нельзя")
}

fn private_field(name: &str, class: &str) -> String {
    format!("`{name}` это `private` поле класса `{class}`, снаружи оно не видно")
}
