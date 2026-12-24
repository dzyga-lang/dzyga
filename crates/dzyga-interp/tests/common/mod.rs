// Каждый файл тестов берёт отсюда только часть.
#![allow(dead_code)]

use std::io::{self, Read, Write};

use dzyga_interp::{Env, Stop, run};
use dzyga_ir::lower;
use dzyga_syntax::{Sources, parse};

/// Вывод программы и почему она остановилась раньше конца. Аргументов нет, ввод пустой.
pub fn launch(source: &str) -> (String, Option<Stop>) {
    launch_with(source, &[], b"")
}

/// То же со своими аргументами и вводом.
pub fn launch_with(source: &str, args: &[&str], mut input: &[u8]) -> (String, Option<Stop>) {
    let mut out = Vec::new();
    let stop = launch_in(source, args, &mut input, &mut out, &mut io::sink());
    (String::from_utf8(out).unwrap(), stop)
}

/// То же, но читает и пишет туда, куда скажет тест.
pub fn launch_in(
    source: &str,
    args: &[&str],
    input: &mut dyn Read,
    out: &mut dyn Write,
    errors: &mut dyn Write,
) -> Option<Stop> {
    let program = lower(&parse(source).unwrap()).program.unwrap();
    let env = Env {
        sources: &Sources::one("a.dzg", source),
        args: args.iter().map(|arg| arg.to_string()).collect(),
        input,
        out,
        errors,
    };
    run(&program, env).err()
}

/// Вывод программы и, если она остановилась, код под отметкой и текст `panic` или
/// ошибки, которую никто не поймал.
pub fn execute(source: &str) -> (String, Option<(&str, String)>) {
    execute_with(source, &[], b"")
}

pub fn execute_with<'a>(
    source: &'a str,
    args: &[&str],
    input: &[u8],
) -> (String, Option<(&'a str, String)>) {
    let (out, stop) = launch_with(source, args, input);
    let panic = stop.map(|stop| match stop {
        Stop::Panic(e) | Stop::Raised(e) => (&source[e.span.start..e.span.end], e.message),
        Stop::Exit { code, .. } => panic!("программа вызвала `exit {code}`, а вывела {out:?}"),
        Stop::Output(error) => unreachable!("{error}"),
    });
    (out, panic)
}

/// Вывод программы, которая дошла до конца.
#[track_caller]
pub fn check(source: &str, expected: &str) {
    assert_eq!(execute(source), (expected.to_string(), None));
}

#[track_caller]
pub fn check_panic(source: &str, place: &str, message: &str) {
    let panic = execute(source).1;
    assert_eq!(panic, Some((place, format!("panic: {message}"))));
}

/// Программа выводит `expected` и завершается через `exit` с этим кодом.
#[track_caller]
pub fn check_exit(source: &str, expected: &str, code: u8) {
    match launch(source) {
        (out, Some(Stop::Exit { code: actual, .. })) => {
            assert_eq!((out.as_str(), actual), (expected, code), "{source}");
        }
        (out, stop) => panic!("`exit` не сработал: {out:?}, {stop:?}\n{source}"),
    }
}
