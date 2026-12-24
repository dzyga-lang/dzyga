//! Имена после точки и операторы у объектов и структур и текст значений. Для них может понадобиться несколько
//! вызовов кода программы: их по очереди запускает служебный вызов в стеке интерпретатора.

use std::rc::Rc;

use dzyga_ir::{
    Access, Bang, BinaryOp, Class, ClassId, Field, FieldId, FuncId, Literal, Method, MethodParam,
    Program, Written, missing_argument, rest_by_name,
};

use crate::assert::Failed;
use crate::equal::{Search, equal};
use crate::hash::Mixer;
use crate::keys::{self, Action, Keys};
use crate::lazy;
use crate::ops;
use crate::run::{Called, Frame, MethodCall, Passed, Step, accept, needs_block, no_block, read};
use crate::value::{Lock, Object, Piece, Value};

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
        /// Класс, `to_s` которого сейчас выполняется.
        waits: Option<ClassId>,
    },
    /// Вызывает свои `==`.
    Equal(Search),
    /// Вызывает свои `hash`.
    Hash(Mixer),
    /// Ищет ключ в `Hash` или `Set`.
    Keys(Keys),
    /// Вызывает свой `<=>` и превращает его результат в результат `<` и других сравнений.
    Order {
        /// `None`, когда уже вызвали.
        call: Option<Box<Frame>>,
        class: ClassId,
        op: BinaryOp,
    },
    /// Записывает поля копии для `with`.
    With {
        copy: Rc<Object>,
        /// В обратном порядке.
        rest: Vec<(FieldId, Value)>,
    },
    /// Собирает текст непройденного `assert`.
    Assert(Failed),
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
                        let (class, ty) = (program.classes[class].title(), result.type_name());
                        return Err(format!("`to_s` {class} вернул `{ty}`, а нужен `String`"));
                    };
                    text.push_str(&part);
                }
                for piece in rest.by_ref() {
                    match piece {
                        Piece::Text(part) => text.push_str(&part),
                        Piece::Object(object) => {
                            let class = object.as_object().class;
                            let to_s = program.classes[class].method("to_s");
                            let to_s = to_s.expect("свой `to_s` здесь есть");
                            *waits = Some(class);
                            let args = vec![object];
                            let called = Frame::new(program, to_s.func, args, 0);
                            return Ok(Step::Call(Box::new(called)));
                        }
                    }
                }
                Ok(Step::Done(Value::Str(std::mem::take(text).into())))
            }
            Self::Equal(search) => search.next(program, &result),
            Self::Hash(mixer) => mixer.next(program, &result),
            Self::Keys(keys) => keys.next(program, result),
            Self::Order { call, class, op } => {
                if let Some(call) = call.take() {
                    return Ok(Step::Call(call));
                }
                let Value::Int(order) = result else {
                    let (class, ty) = (program.classes[*class].title(), result.type_name());
                    return Err(format!("`<=>` {class} вернул `{ty}`, а нужен `Int`"));
                };
                Ok(Step::Done(if *op == BinaryOp::Compare {
                    result
                } else {
                    Value::Bool(ops::compare(*op, Some(order.cmp(&0))))
                }))
            }
            Self::With { copy, rest } => {
                let class = &program.classes[copy.class];
                while let Some((field, value)) = rest.pop() {
                    let Some(setter) = class.setter(&class.fields[field].name) else {
                        copy.set(field, value);
                        continue;
                    };
                    let args = vec![Value::Struct(copy.clone()).at(None), value];
                    let called = Frame::new(program, setter.func, args, 0);
                    return Ok(Step::Call(Box::new(called)));
                }
                Ok(Step::Done(Value::Struct(copy.clone())))
            }
            Self::Assert(failed) => failed.next(program, result),
        }
    }
}

/// Значение как строка для вывода.
pub fn text(program: &Program, value: &Value) -> Result<Called, String> {
    if let Value::Str(_) = value {
        return Ok(Called::Value(value.clone()));
    }
    into_text(value.text(program)?)
}

/// Значение, как оно выглядит внутри массива.
pub fn shown(program: &Program, value: &Value) -> Result<Called, String> {
    into_text(value.code_text(program)?)
}

/// Обычный вид объекта, даже если у него есть свой `to_s`.
pub fn plain(program: &Program, value: &Value) -> Result<Called, String> {
    into_text(value.plain_text(program)?)
}

fn into_text(mut pieces: Vec<Piece>) -> Result<Called, String> {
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
    if let Some(method) = class.method(name) {
        check_method(program, method, call.class)?;
        call.check_bang(method.bang)?;
        if name == "to_s" {
            return call.into_text(program);
        }
        if name == "hash" {
            return call.into_hash(program);
        }
        let title = format!("`{name}` {}", class.title());
        let rest = arrange(program, &method.params, &title, call.args, call.written)?;
        if method.block && call.block.is_none() {
            return Err(needs_block(&format!("{}.{name}", class.name)));
        }
        if !method.block && call.block.is_some() {
            return Err(no_block(&format!("{}.{name}", class.name)));
        }
        let steps = Steps::Method {
            func: method.func,
            ready: vec![as_self(call.receiver)],
            rest,
            passed: accept(program, method.func, call.block)?,
            waits: false,
        };
        return Ok(Called::Frame(Box::new(Frame::steps(steps))));
    }
    if let Some(id) = class.field(name) {
        check_read(program, &class.fields[id], call.class)?;
        call.check_bang(class.fields[id].bang)?;
        if !call.args.is_empty() || call.block.is_some() {
            let class = class.title();
            return Err(format!(
                "`{name}` это поле {class}, аргументов и блока у него нет"
            ));
        }
        return match object.value(id) {
            Some(value) => value.copy().map(Called::Value),
            None => compute(program, object, id),
        };
    }
    if name == "to_s" {
        call.check_bang(Bang::Useless)?;
        return call.into_text(program);
    }
    if name == "hash" {
        call.check_bang(Bang::Useless)?;
        return call.into_hash(program);
    }
    if name == "with" && class.is_struct() {
        call.check_bang(Bang::Useless)?;
        return with(program, call, class);
    }
    let hint = class
        .class_methods
        .iter()
        .find(|method| {
            &*method.name == name && (!method.private || call.class == Some(method.owner))
        })
        .map_or(String::new(), |_| {
            format!(", это метод самого класса: `{}.{name}`", class.name)
        });
    Err(format!("у `{}` нет метода `{name}`{hint}", class.name))
}

/// Вызов, который посчитает `lazy`. Потом чтение повторится.
fn compute(program: &Program, object: &Rc<Object>, field: FieldId) -> Result<Called, String> {
    let called = lazy::start(program, object, field)?;
    Ok(Called::Frame(Box::new(called)))
}

/// `self` для метода: структура остаётся там, где лежит.
fn as_self(receiver: &Value) -> Value {
    receiver.clone().at(receiver.lock())
}

/// `point.with(x: 5)`: копия, где у названных полей новые значения.
fn with(program: &Program, call: MethodCall, class: &Class) -> Result<Called, String> {
    if call.block.is_some() {
        return Err(no_block("with"));
    }
    if call.args.len() > call.written.labels.len() {
        return Err("в `with` нужно имя поля: `имя: значение`".into());
    }
    let mut values: Vec<Option<Value>> = vec![None; class.fields.len()];
    for (i, (name, value)) in call.written.labels.iter().zip(call.args).enumerate() {
        let Some(id) = class.field(name) else {
            return Err(format!("у {} нет поля `{name}`", class.title()));
        };
        let field = &class.fields[id];
        check_read(program, field, call.class)?;
        if values[id].is_some() {
            return Err(format!("в вызове `with` поле `{name}` уже есть"));
        }
        let literal = call.written.literal(i);
        values[id] = Some(ops::typed(program, field.wanted, value, literal)?);
    }
    let Value::Struct(copy) = call.receiver.copy()? else {
        unreachable!("`with` есть только у структуры");
    };
    let rest = values.into_iter().enumerate().rev();
    let rest = rest.filter_map(|(id, value)| Some((id, value?)));
    let rest = rest.collect();
    let steps = Steps::With { copy, rest };
    Ok(Called::Frame(Box::new(Frame::steps(steps))))
}

/// `object.name` перед точкой, `[ ]` или `<<`: само поле без копии. Если имя это метод или
/// геттер, вызываем его, и структура из него это уже копия.
pub fn member(
    program: &Program,
    target: &Value,
    name: &str,
    path: &Rc<str>,
    from: Option<ClassId>,
) -> Result<Called, String> {
    if let Some(object) = target.object() {
        let class = &program.classes[object.class];
        let field = class.field(name).filter(|_| class.method(name).is_none());
        if let Some(id) = field {
            let field = &class.fields[id];
            check_read(program, field, from)?;
            let lock = target.lock().or_else(|| {
                if class.setter(name).is_some() {
                    Some(Lock::Setter(path.clone()))
                } else if field.access == Access::Read && !in_family(program, field, from) {
                    let class = object.class;
                    Some(Lock::Closed { class, field: id })
                } else {
                    None
                }
            });
            return match object.value(id) {
                Some(value) => Ok(Called::Value(value.at(lock))),
                None => compute(program, object, id),
            };
        }
    }
    let call = MethodCall {
        receiver: target,
        name,
        bang: false,
        args: Vec::new(),
        written: &Written::default(),
        block: None,
        class: from,
    };
    call.call(program)
}

// Операторы

/// Свой оператор левого значения.
fn own_operator<'a>(program: &'a Program, target: &Value, name: &str) -> Option<&'a Method> {
    program.classes[target.object()?.class].method(name)
}

/// `left op right`. `literal` это что в коде стоит справа.
pub fn binary(
    program: &Program,
    op: BinaryOp,
    left: &Value,
    right: &Value,
    literal: Literal,
) -> Result<Called, String> {
    if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) {
        return equal(program, op, left, right);
    }
    let order = op == BinaryOp::Compare || ops::is_order(op);
    let name = if order { "<=>" } else { op.text() };
    if let (BinaryOp::Push, Value::Set(table)) = (op, left.inner()) {
        let action = Action::Put {
            value: Value::Nil,
            rest: Vec::new(),
            result: left.inner().clone(),
        };
        return keys::start(program, table, right.clone(), action);
    }
    let Some(method) = own_operator(program, left, name) else {
        return ops::binary(op, left, right).map(Called::Value);
    };
    let receiver = if op == BinaryOp::Push {
        as_self(left)
    } else {
        left.inner().clone().at(Some(Lock::Operator(name.into())))
    };
    let right = for_param(program, &method.params[0], right.clone(), literal)?;
    let called = Box::new(Frame::new(program, method.func, vec![receiver, right], 0));
    if !order {
        return Ok(Called::Frame(called));
    }
    let steps = Steps::Order {
        call: Some(called),
        class: left.as_object().class,
        op,
    };
    Ok(Called::Frame(Box::new(Frame::steps(steps))))
}

/// `target[args]`. Когда результат это не свой `[]`, структура копируется или остаётся на
/// месте, если нужно `place`.
pub fn index(
    program: &Program,
    target: &Value,
    args: Vec<Value>,
    written: &Written,
    place: bool,
) -> Result<Called, String> {
    if let Some(method) = own_operator(program, target, "[]") {
        check_indexes(program, target, method, method.params.len(), args.len())?;
        return call_index(program, target, method, args, written);
    }
    let lock = target.lock();
    if let Value::Hash(table) = target.inner() {
        let action = Action::Get { place, lock };
        return keys::start(program, table, ops::only_key(args)?, action);
    }
    // Срез это новый массив: где лежал старый, для него уже не важно.
    if let (Value::Array(array), [Value::Range(part)]) = (target.inner(), &args[..]) {
        return ops::slice(array, part).map(Called::Value);
    }
    read(ops::index(target, &args)?, place, lock).map(Called::Value)
}

/// `target[args] = value`, значение последнее в `args`.
pub fn set_index(
    program: &Program,
    target: &Value,
    mut args: Vec<Value>,
    written: &Written,
) -> Result<Called, String> {
    if let Some(method) = own_operator(program, target, "[]=") {
        let (need, given) = (method.params.len() - 1, args.len() - 1);
        check_indexes(program, target, method, need, given)?;
        return call_index(program, target, method, args, written);
    }
    let value = args.pop().expect("значение есть всегда");
    if let Value::Hash(table) = target.inner() {
        let action = Action::Put {
            value,
            rest: Vec::new(),
            result: Value::Nil,
        };
        return keys::start(program, table, ops::only_key(args)?, action);
    }
    ops::set_index(target, &args, &value)?;
    Ok(Called::Value(Value::Nil))
}

fn check_indexes(
    program: &Program,
    target: &Value,
    method: &Method,
    need: usize,
    given: usize,
) -> Result<(), String> {
    if need == given {
        return Ok(());
    }
    let class = program.classes[target.as_object().class].title();
    let name = &method.name;
    Err(format!(
        "у `{name}` {class} индексов {need}, а здесь {given}"
    ))
}

fn call_index(
    program: &Program,
    target: &Value,
    method: &Method,
    args: Vec<Value>,
    written: &Written,
) -> Result<Called, String> {
    let params = method.params.iter().zip(args).enumerate();
    let args = params.map(|(i, (param, value))| {
        let literal = written.literal(i);
        for_param(program, param, value, literal)
    });
    let args = std::iter::once(Ok(as_self(target))).chain(args);
    let args = args.collect::<Result<_, String>>()?;
    let called = Frame::new(program, method.func, args, 0);
    Ok(Called::Frame(Box::new(called)))
}

/// Раскладывает аргументы по параметрам функции или метода, результат в обратном порядке.
pub fn arrange(
    program: &Program,
    params: &[MethodParam],
    title: &str,
    args: Vec<Value>,
    written: &Written,
) -> Result<Vec<Param>, String> {
    let rest = params.iter().position(|param| param.rest);
    // Столько параметров заполняют по порядку, остальные аргументы достаются `*parts`.
    let places = rest.unwrap_or(params.len());
    let mut items = Vec::new();
    let mut values: Vec<Option<Value>> = vec![None; params.len()];
    let unnamed = args.len() - written.labels.len();
    for (i, value) in args.into_iter().enumerate() {
        let index = if i < unnamed {
            if let Some(rest) = rest.filter(|_| i >= places) {
                let literal = written.literal(i);
                items.push(for_param(program, &params[rest], value, literal)?);
                continue;
            }
            if i >= places {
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
        if params[index].rest {
            let reason = rest_by_name(&params[index].name);
            return Err(format!("в вызове {title} {reason}"));
        }
        if values[index].is_some() {
            let name = &params[index].name;
            return Err(format!("в вызове {title} аргумент `{name}` уже есть"));
        }
        let literal = written.literal(i);
        values[index] = Some(for_param(program, &params[index], value, literal)?);
    }
    if let Some(rest) = rest {
        values[rest] = Some(Value::array(items));
    }
    let ready = params.iter().zip(values).enumerate();
    let ready = ready.map(|(i, (param, value))| {
        let default = param.default.map(Param::Default);
        let ready = value.map(Param::Given).or(default);
        ready.ok_or_else(|| missing_argument(title, &param.name, i > places))
    });
    let mut ready = ready.collect::<Result<Vec<Param>, String>>()?;
    ready.reverse();
    Ok(ready)
}

fn for_param(
    program: &Program,
    param: &MethodParam,
    value: Value,
    literal: Literal,
) -> ops::Outcome {
    ops::typed(program, param.wanted, value, literal)
}

/// `object.name = value`: сеттер или само поле.
pub fn set_name(
    program: &Program,
    target: &Value,
    name: &str,
    value: &Value,
    literal: Literal,
    from: Option<ClassId>,
) -> Result<Called, String> {
    let Some(object) = target.object() else {
        let ty = target.type_name();
        return Err(match target.inner() {
            Value::Variant(_) => {
                format!("у `{ty}` нет поля `{name}`: это `enum`, менять его нельзя")
            }
            _ => format!("у `{ty}` нет поля `{name}`"),
        });
    };
    let class = &program.classes[object.class];
    if let Some(setter) = class.setter(name) {
        check_method(program, setter, from)?;
        let value = for_param(program, &setter.params[0], value.clone(), literal)?;
        let args = vec![as_self(target), value];
        let called = Frame::new(program, setter.func, args, 0);
        return Ok(Called::Frame(Box::new(called)));
    }
    let Some(id) = class.field(name) else {
        let class = &class.name;
        return Err(format!("у `{class}` нет поля или сеттера `{name}`"));
    };
    if let Value::Error(_) = target.inner() {
        return Err(Lock::Error.message(program, object.class, id));
    }
    let field = &class.fields[id];
    check_read(program, field, from)?;
    if field.access == Access::Read && !in_family(program, field, from) {
        let (class, why) = (&class.name, field.closed());
        return Err(format!(
            "поле `{name}` класса `{class}` снаружи менять нельзя: оно {why}"
        ));
    }
    if let Some(lock) = target.lock() {
        return Err(lock.message(program, object.class, id));
    }
    let value = ops::typed(program, field.wanted, value.clone(), literal)?;
    object.set(id, value.clone());
    Ok(Called::Value(value))
}

// Доступ. Решает класс, где имя объявлено, а не класс объекта. `from` это класс, в тексте
// которого написан код.

/// `private` метод вызывают только из текста его класса.
fn check_method(program: &Program, method: &Method, from: Option<ClassId>) -> Result<(), String> {
    if !method.private || from == Some(method.owner) {
        return Ok(());
    }
    let (name, class) = (&method.name, program.classes[method.owner].title());
    Err(format!(
        "`{name}` это `private` метод {class}, снаружи его вызвать нельзя"
    ))
}

/// `private` поле видно только в тексте его класса.
fn check_read(program: &Program, field: &Field, from: Option<ClassId>) -> Result<(), String> {
    if field.access != Access::Private || from == Some(field.owner) {
        return Ok(());
    }
    let (name, class) = (&field.name, program.classes[field.owner].title());
    Err(format!(
        "`{name}` это `private` поле {class}, снаружи оно не видно"
    ))
}

/// Написан ли код в классе этого поля или в его наследнике.
fn in_family(program: &Program, field: &Field, from: Option<ClassId>) -> bool {
    from.is_some_and(|from| program.inherits(from, field.owner))
}
