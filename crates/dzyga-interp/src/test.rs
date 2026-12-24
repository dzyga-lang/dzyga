//! Запуск одного теста.

use std::io::{self, Write};

use dzyga_ir::{FuncId, Program};
use dzyga_syntax::Error;

use crate::input::Input;
use crate::output::Output;
use crate::run::{Stop, execute, no_constants};

/// Куда пишет тест. Ввод и `ARGS` у него всегда пустые.
pub struct TestEnv<'a> {
    /// Имя и текст файла: по ним `dbg` называет место и выражение.
    pub file: &'a str,
    pub source: &'a str,
    pub out: &'a mut dyn Write,
    /// Поток ошибок для `dbg`.
    pub errors: &'a mut dyn Write,
}

/// Выполняет тест с этим номером из программы, которую дал `lower_tests`. Отдаёт всё, что
/// сломалось, по порядку: пусто, если тест прошёл. Каждый вызов начинает с нуля.
pub fn run_test(program: &Program, test: usize, env: TestEnv) -> io::Result<Vec<Error>> {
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
    let mut failures = Vec::new();
    // Поломка заканчивает только свою часть теста. Константы у всех частей одни.
    let mut passes = |func: FuncId| -> io::Result<bool> {
        let result = execute(program, func, &mut constants, &mut input, &mut output);
        let failure = result.err().map(failure).transpose()?;
        let passed = failure.is_none();
        failures.extend(failure);
        Ok(passed)
    };

    if passes(Program::MAIN)? {
        let mut ready = true;
        for before in &test.before {
            ready = ready && passes(*before)?;
        }
        if ready {
            passes(test.func)?;
        }
        for after in &test.after {
            passes(*after)?;
        }
    }
    output.out.flush()?;
    Ok(failures)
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
