//! Запуск одного теста.

use std::io::{self, Write};
use std::rc::Rc;

use dzyga_ir::{FuncId, Program};
use dzyga_syntax::Error;

use crate::input::Input;
use crate::output::Output;
use crate::run::{Stop, execute, no_constants};
use crate::value::{Object, Value};

/// Куда пишет тест. Ввод и `ARGS` у него всегда пустые.
pub struct TestEnv<'a> {
    /// Имя и текст файла: по ним `dbg` называет место и выражение.
    pub file: &'a str,
    pub source: &'a str,
    pub out: &'a mut dyn Write,
    /// Поток ошибок для `dbg`.
    pub errors: &'a mut dyn Write,
    /// Получает каждую поломку сразу: после неё `after` может и не закончиться.
    pub failed: &'a mut dyn FnMut(Error) -> io::Result<()>,
}

/// Выполняет тест с этим номером из программы, которую дал `lower_tests`. Он прошёл, если
/// поломок не было. Каждый вызов начинает с нуля. `Err`, если не получилось записать вывод.
pub fn run_test(program: &Program, test: usize, env: TestEnv) -> io::Result<()> {
    let test = &program.tests[test];
    let nothing = &mut io::empty();
    let mut input = Input::new(nothing);
    let mut output = Output {
        out: env.out,
        errors: env.errors,
        file: env.file,
        source: env.source,
    };
    let mut constants = no_constants(program, Vec::new());
    // Объект группы: значения `let` у всех частей теста общие.
    let object = test.groups.last();
    let object = object.map(|group| Value::Object(Rc::new(Object::new(program, *group))));
    let around = Vec::from_iter(object);
    // Поломка заканчивает только свою часть теста. Константы у всех частей одни.
    let mut passes = |func: FuncId, args: &[Value]| -> io::Result<bool> {
        let args = args.to_vec();
        let result = execute(program, func, args, &mut constants, &mut input, &mut output);
        match result {
            Ok(()) => Ok(true),
            Err(stop) => {
                (env.failed)(failure(stop)?)?;
                Ok(false)
            }
        }
    };

    if passes(Program::MAIN, &[])? {
        let mut ready = true;
        for before in &test.before {
            ready = ready && passes(*before, &around)?;
        }
        if ready {
            passes(test.func, &around)?;
        }
        for after in &test.after {
            passes(*after, &around)?;
        }
    }
    output.out.flush()
}

/// Что показать о тесте, который остановился раньше конца.
fn failure(stop: Stop) -> io::Result<Error> {
    match stop {
        Stop::Panic(error) | Stop::Raised(error) => Ok(error),
        Stop::Exit { code, span } => Ok(Error {
            span,
            message: format!("тест вызвал exit {code}"),
        }),
        Stop::Output(error) => Err(error),
    }
}
