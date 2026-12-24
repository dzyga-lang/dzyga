//! Поля `lazy`. Чтение пустого поля ставит в стек вызов его выражения, а когда значение записано,
//! выполняется ещё раз.

use std::rc::Rc;

use dzyga_ir::{FieldId, Program};

use crate::run::Frame;
use crate::value::{Object, Raised, Value};

/// Поле, которое сейчас считает вызов выражения. Уничтожили вместе с вызовом, а значения нет:
/// поле снова пустое.
pub struct Lazy {
    object: Rc<Object>,
    field: FieldId,
}

impl Lazy {
    pub fn store(self, value: Value) {
        self.object.set(self.field, value);
    }

    /// Текст `panic` об ошибке, которая вышла из выражения.
    pub fn escaped(&self, program: &Program, error: &Raised) -> String {
        let class = &program.classes[self.object.class];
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
        let (name, class) = (&class.fields[field].name, class.title());
        return Err(format!(
            "поле `{name}` {class} ещё считается, а его выражение снова читает это же поле"
        ));
    }
    let lazy = Lazy {
        object: object.clone(),
        field,
    };
    let args = vec![Value::Object(object.clone())];
    Ok(Frame::new(program, func, args, 0).with_lazy(lazy))
}
