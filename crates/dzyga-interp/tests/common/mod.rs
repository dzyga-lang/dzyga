use dzyga_interp::{Stop, run};
use dzyga_ir::lower;
use dzyga_syntax::parse;

/// Вывод программы и, если она остановилась, код под отметкой и текст `panic` или
/// ошибки, которую никто не поймал.
pub fn execute(source: &str) -> (String, Option<(&str, String)>) {
    let program = lower(&parse(source).unwrap()).program.unwrap();
    let mut out = Vec::new();
    let panic = match run(&program, &mut out) {
        Ok(()) => None,
        Err(Stop::Panic(e) | Stop::Raised(e)) => {
            Some((&source[e.span.start..e.span.end], e.message))
        }
        Err(Stop::Output(error)) => unreachable!("{error}"),
    };
    (String::from_utf8(out).unwrap(), panic)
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
