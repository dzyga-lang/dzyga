//! `error` и то, что в программах с ней видно до запуска.

use dzyga_ir::lower;
use dzyga_syntax::parse;

/// Код, на который указывает каждая ошибка, его место и её текст.
fn errors(source: &str) -> Vec<(usize, &str, String)> {
    let errors = lower(&parse(source).unwrap()).program.err();
    let errors = errors.unwrap_or_else(|| panic!("ошибок нет:\n{source}"));
    errors
        .into_iter()
        .map(|e| (e.span.start, &source[e.span.start..e.span.end], e.message))
        .collect()
}

#[track_caller]
fn check_error(source: &str, place: &str, message: &str) {
    let errors = errors(source);
    let found: Vec<_> = errors.iter().map(|(_, p, m)| (*p, m.as_str())).collect();
    assert_eq!(found, [(place, message)], "{source}");
}

const NOT_FOUND: &str = "error NotFound\n  id : Int\nend\n";

// Объявление

#[test]
fn name_is_taken() {
    for (first, message) in [
        ("error NotFound\nend\n", "ошибка `NotFound` уже есть"),
        ("class NotFound\nend\n", "класс `NotFound` уже есть"),
        ("module NotFound\nend\n", "модуль `NotFound` уже есть"),
        (
            "NotFound = 5\n",
            "`NotFound` это уже константа, назови ошибку иначе",
        ),
    ] {
        let source = format!("{first}error NotFound\nend");
        check_error(&source, "NotFound", message);
        assert_eq!(errors(&source)[0].0, first.len() + "error ".len());
    }
}

#[test]
fn name_of_a_builtin_type() {
    check_error(
        "error String\nend",
        "String",
        "`String` это встроенный тип, назови ошибку иначе",
    );
}

#[test]
fn error_is_not_a_value() {
    check_error(
        &format!("{NOT_FOUND}x = NotFound"),
        "NotFound",
        "`NotFound` это ошибка, а не значение. Новую создают так: `NotFound.new(...)`",
    );
}

#[test]
fn error_is_not_a_parent() {
    check_error(
        &format!("{NOT_FOUND}class A < NotFound\nend"),
        "NotFound",
        "`NotFound` это ошибка, наследовать можно только класс",
    );
}

// `Error`

#[test]
fn error_type_is_taken() {
    for (kind, what) in [
        ("class", "класс"),
        ("struct", "структуру"),
        ("enum", "`enum`"),
        ("module", "модуль"),
        ("error", "ошибку"),
    ] {
        let body = if kind == "enum" { "  ok\n" } else { "" };
        let message = format!("`Error` это встроенный тип, назови {what} иначе");
        let declared = format!("{kind} Error\n{body}end");
        check_error(&declared, "Error", &message);
        check_error(&format!("module Shop\n{declared}\nend"), "Error", &message);
    }
}

#[test]
fn error_constant_is_taken() {
    let message = "`Error` это встроенный тип, назови константу иначе";
    check_error("Error = 5", "Error", message);
    check_error("module Shop\n  Error = 5\nend", "Error", message);
}

#[test]
fn error_type_has_no_values() {
    let message = "`Error` это любая ошибка, создать её нельзя. Объяви свою, например \
                   `error NotFound`, и создай `NotFound.new(...)`";
    check_error("Error.new(message: \"нет\")", "Error", message);
    check_error("x = Error", "Error", message);
}

// Создание

#[test]
fn wrong_new() {
    for (call, place, message) in [
        (
            "NotFound.new",
            "NotFound.new",
            "в вызове `NotFound.new` не хватает поля `id`",
        ),
        (
            "NotFound.new(idd: 1)",
            "1",
            "у ошибки `NotFound` нет поля `idd`",
        ),
        (
            "NotFound.new(1)",
            "1",
            "в `NotFound.new` нужно имя поля: `имя: значение`",
        ),
    ] {
        check_error(&format!("{NOT_FOUND}{call}"), place, message);
    }
    let twice = format!("{NOT_FOUND}NotFound.new(id: 1, id: 2)");
    assert_eq!(
        parse(&twice).unwrap_err()[0].message,
        "аргумент `id` уже есть"
    );
}

#[test]
fn defaults_see_only_fields_above() {
    check_error(
        "error A\n  first : Int = second\n  second : Int = 1\nend",
        "second",
        "у поля `second` здесь ещё нет значения: видны только поля, объявленные выше",
    );
}

// `message`

#[test]
fn message_without_default() {
    check_error(
        "error A\n  message : String\nend\nA.new",
        "A.new",
        "в вызове `A.new` не хватает поля `message`",
    );
}

#[test]
fn message_of_another_type() {
    let message = "`message` это текст ошибки, напиши `message : String`";
    for (field, place) in [
        ("message : Int = 5", "Int"),
        ("message : String? = nil", "String?"),
    ] {
        let source = format!("error A\n  {field}\nend\nputs A.new.message");
        check_error(&source, place, message);
    }
}

// То, чего ещё нет

#[test]
fn errors_in_patterns() {
    let message = "пока не умею проверять ошибку в ветке `in`";
    for (pattern, place) in [
        ("e : NotFound", "NotFound"),
        ("e : Error", "Error"),
        ("NotFound(id: 7)", "NotFound"),
        ("NotFound(idd: 7)", "NotFound"),
    ] {
        let source = format!("{NOT_FOUND}x = 1\ncase x\nin {pattern} then 1\nend");
        check_error(&source, place, message);
    }
}

/// Об именах из частей `begin` лишних ошибок нет.
#[test]
fn raise_and_begin_are_not_ready() {
    for (code, place, message) in [
        (
            "raise NotFound.new(id: 7)",
            "raise NotFound.new(id: 7)",
            "пока не умею `raise`",
        ),
        ("begin\n  1\nend", "begin\n  1\nend", "пока не умею `begin`"),
        (
            "x = begin\n  a = 1\n  a\nrescue e : NotFound\n  f = ->() { e.id }\n  f.call\nrescue Error\n  2\nend\nputs x",
            "rescue e : NotFound",
            "пока не умею `rescue`",
        ),
        (
            "begin\n  1\nfinally\n  b = 1\n  puts b\nend",
            "begin\n  1\nfinally\n  b = 1\n  puts b\nend",
            "пока не умею `finally`",
        ),
        (
            "def f(n : Int) : Int\n  in 0 then 1\n  in m then m\nrescue e : NotFound\n  e.id + n\nend",
            "rescue e : NotFound",
            "пока не умею `rescue`",
        ),
        (
            "[1].each do |id|\n  puts id\nrescue NotFound\n  puts id\nend",
            "rescue NotFound",
            "пока не умею `rescue`",
        ),
    ] {
        check_error(&format!("{NOT_FOUND}{code}"), place, message);
    }
}
