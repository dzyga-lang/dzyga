//! Поля `lazy`. Чтение пустого поля ставит в стек вызов его выражения, а когда значение записано,
//! выполняется ещё раз. Так же работают `let` в группе тестов и константы файлов проекта, которые
//! не запускали.

use std::rc::Rc;

use dzyga_ir::{ConstId, FieldId, Program};
use dzyga_syntax::{Error, Sources, Span};

use crate::run::Frame;
use crate::value::{Object, Raised, Value};

/// То, что считает вызов. Чтение, которому это понадобилось, потом повторится.
pub enum Pending {
    Field(Lazy),
    /// Значение записывает сама функция константы.
    Constant(ConstId),
}

impl Pending {
    pub fn store(self, value: Value) {
        match self {
            Self::Field(lazy) => lazy.store(value),
            Self::Constant(_) => {}
        }
    }

    /// `panic` вместо ошибки, которая вышла из вызова: снаружи её уже не поймать.
    pub fn escaped(&self, program: &Program, error: &Raised) -> Error {
        Error {
            span: error.place.expect("место записал `raise`"),
            message: match self {
                Self::Field(lazy) => lazy.escaped(program, error),
                // Программа заканчивается так же, как с непойманной ошибкой.
                Self::Constant(_) => error.title(program),
            },
        }
    }
}

/// Поле, которое сейчас считает вызов выражения. Уничтожили вместе с вызовом, а значения нет:
/// поле снова пустое.
pub struct Lazy {
    object: Rc<Object>,
    field: FieldId,
}

impl Lazy {
    fn store(self, value: Value) {
        self.object.set(self.field, value);
    }

    /// Текст `panic` об ошибке, которая вышла из выражения.
    fn escaped(&self, program: &Program, error: &Raised) -> String {
        let class = &program.classes[self.object.class];
        if class.group {
            return format!(
                "panic: из `let {}` вышла ошибка `{}`. `rescue` вокруг чтения её не ловит, поймай \
                 её в самом выражении",
                class.fields[self.field].name,
                error.title(program)
            );
        }
        format!(
            "panic: из `lazy` поля `{}` {} вышла ошибка `{}`. Поймай её в самом выражении или \
             сделай поле методом",
            class.fields[self.field].name,
            class.title(),
            error.title(program)
        )
    }
}

impl Drop for Lazy {
    fn drop(&mut self) {
        self.object.stop(self.field);
    }
}

/// Поле без значения: вызов, который его посчитает, или текст `panic`.
#[cold]
pub fn start(program: &Program, object: &Rc<Object>, field: FieldId) -> Result<Frame, String> {
    let class = &program.classes[object.class];
    let Some(func) = class.fields[field].lazy else {
        return Err(object.no_value(field, program));
    };
    if !object.start(field) {
        let name = &class.fields[field].name;
        if class.group {
            return Err(format!(
                "`let {name}` ещё считается, а его выражение снова читает `{name}`"
            ));
        }
        let class = class.title();
        return Err(format!(
            "поле `{name}` {class} ещё считается, а его выражение снова читает это же поле"
        ));
    }
    let lazy = Lazy {
        object: object.clone(),
        field,
    };
    let args = vec![Value::Object(object.clone())];
    Ok(Frame::new(program, func, args, 0).with_pending(Pending::Field(lazy)))
}

/// Константа без значения: вызов, который его посчитает, или текст `panic`. `span` это чтение,
/// `computing` это константы, которые уже считаются, по порядку вызовов.
#[cold]
pub fn start_constant(
    program: &Program,
    sources: &Sources,
    id: ConstId,
    span: Span,
    computing: impl Iterator<Item = ConstId>,
) -> Result<Frame, String> {
    let constant = &program.constants[id];
    let name = &constant.name;
    let Some(func) = constant.func else {
        let mut message = format!("константа `{name}` ещё не получила значение");
        if let Some(place) = constant.span {
            let file = sources.file(place.start);
            if file.start != sources.file(span.start).start {
                let (line, _) = sources.line_col(place.start);
                let file = &file.name;
                message += &format!(": оно появится, когда выполнение дойдёт до {file}:{line}");
            }
        }
        return Err(message);
    };
    let circle: Vec<ConstId> = computing.skip_while(|known| *known != id).collect();
    if circle.is_empty() {
        let called = Frame::new(program, func, Vec::new(), 0);
        return Ok(called.with_pending(Pending::Constant(id)));
    }
    let names = circle.into_iter().chain([id]);
    let names = names.map(|id| format!("`{}`", program.constants[id].name));
    let names = names.collect::<Vec<_>>().join(" → ");
    Err(format!(
        "значение константы `{name}` зависит от неё самой: {names}"
    ))
}
