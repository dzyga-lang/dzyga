//! Сценарии спеки `spinfile` о тексте файла.

use dzyga_syntax::{Sources, parse_spinfile};

/// Все ошибки в том виде, в котором их покажет команда.
fn errors(source: &str) -> Vec<String> {
    let sources = Sources::one("Spinfile", source);
    let errors = parse_spinfile(source).err().unwrap_or_default();
    errors.iter().map(|error| error.render(&sources)).collect()
}

/// Одна ошибка: `строка:столбец`, код под отметкой и части текста.
#[track_caller]
fn check_error(source: &str, place: (usize, usize), code: &str, parts: &[&str]) {
    let errors = parse_spinfile(source).expect_err(source);
    let [error] = &errors[..] else {
        panic!("{source}: {errors:?}");
    };
    let sources = Sources::one("Spinfile", source);
    let found = (sources.line_col(error.span.start), sources.text(error.span));
    assert_eq!(found, (place, code), "{source}");
    for part in parts {
        assert!(error.message.contains(part), "{source}: {}", error.message);
    }
}

const RIGHT: &str = "`dzyga \"0.1\"`";

// «Запись `Spinfile`»

#[test]
fn version_and_comment() {
    for source in [
        "dzyga \"0.1\"",
        "# Магазин\ndzyga \"0.1\"\n",
        "\n\n  dzyga   \"0.1\" # версия\n\n# конец",
        "# Магазин\r\ndzyga \"0.1\"\r\n",
    ] {
        assert_eq!(errors(source), [""; 0], "{source}");
    }
}

#[test]
fn empty() {
    for source in ["", "\n", "  \t\n\n", "# только\n# комментарии", "\r\n#\r\n"] {
        assert_eq!(errors(source), [""; 0], "{source:?}");
    }
}

#[test]
fn version_twice() {
    let source = "dzyga \"0.1\"\ndzyga \"0.1\"";
    check_error(source, (2, 1), "dzyga \"0.1\"", &["уже есть"]);
}

#[test]
fn wrong_version_command() {
    for (args, code) in [
        ("0.1", "0.1"),
        ("\"0.1\", \"0.2\"", "\"0.2\""),
        ("\"0.1\",", ","),
        ("\"0.1\" if x", "if x"),
        ("\"#{x}\"", "\"#{x}\""),
        ("\"0.#{1}\"", "\"0.#{1}\""),
        ("v\"0.1\"", "v\"0.1\""),
        ("(\"0.1\")", "(\"0.1\")"),
        ("= \"0.1\"", "= \"0.1\""),
    ] {
        check_error(
            &format!("# a\ndzyga {args}"),
            (2, 7 + shift(args)),
            code,
            &[RIGHT],
        );
    }
    check_error("dzyga", (1, 1), "dzyga", &[RIGHT]);
    check_error("dzyga\n\"0.1\"", (1, 1), "dzyga", &[RIGHT]);
    check_error("dzyga\"0.1\"", (1, 1), "dzyga\"0.1\"", &[RIGHT]);
}

/// На сколько символов дальше начала аргументов стоит ошибка.
fn shift(args: &str) -> usize {
    match args {
        "\"0.1\", \"0.2\"" => "\"0.1\", ".len(),
        "\"0.1\"," => "\"0.1\"".len(),
        "\"0.1\" if x" => "\"0.1\" ".len(),
        _ => 0,
    }
}

// «Версия языка»

#[test]
fn other_version() {
    for version in ["0.2", "1.0", "0.10", "00.1", "99999999999999999999.0"] {
        let code = format!("{version:?}");
        let parts = [version, "только 0.1"];
        check_error(&format!("dzyga {code}"), (1, 7), &code, &parts);
    }
}

#[test]
fn not_a_version() {
    for version in [
        "0.1.0", "~> 0.1", "", "0", "0.", ".1", " 0.1", "0.1 ", "-0.1", "٠.١", "ноль",
    ] {
        let code = format!("{version:?}");
        check_error(
            &format!("dzyga {code}"),
            (1, 7),
            &code,
            &["два числа", RIGHT],
        );
    }
}

// «Чего в `Spinfile` пока нет»

#[test]
fn not_yet() {
    for (source, word) in [
        ("spin \"http\", \"~> 1.2\"", "spin"),
        ("environments :development, :test", "environments"),
        ("config App", "config"),
        ("config App\n  port : Int\nend", "config"),
    ] {
        let source = format!("dzyga \"0.1\"\n{source}");
        let message = format!("пока не умею `{word}`");
        check_error(&source, (2, 1), word, &[&message]);
    }
}

#[test]
fn other_code() {
    for source in [
        "puts 1",
        "x = 5",
        "def f",
        "\"0.1\"",
        "Dzyga \"0.1\"",
        "members \"a\"",
        "end",
    ] {
        check_error(source, (1, 1), source, &[RIGHT]);
        check_error(
            &format!("dzyga \"0.1\"\n{source}\n"),
            (2, 1),
            source,
            &[RIGHT],
        );
    }
}

// Любой текст это ответ, а не падение

#[test]
fn errors_in_the_text_are_shown_together() {
    assert_eq!(errors("dzyga '0.1'\nпуть").len(), 3);
}

#[test]
fn cut_spinfile() {
    let source = "# Магазин «Ёж»\r\ndzyga \"0.1\" # версия\nspin \"http\", \"~> #{x + \"1\"}\"\n";
    let command = source.find("dzyga").unwrap();
    for end in 0..=source.len() {
        // Половина символа до разбора не доходит, вместо неё здесь знак замены.
        let cut = String::from_utf8_lossy(&source.as_bytes()[..end]);
        let shown = errors(&cut);
        let whole = "dzyga \"0.1\"".len();
        let good =
            end <= command || (command + whole..=source.find("spin").unwrap()).contains(&end);
        assert_eq!(shown.is_empty(), good, "{cut:?}: {shown:?}");
        // И конец без начала.
        errors(&String::from_utf8_lossy(&source.as_bytes()[end..]));
    }
}

#[test]
fn strange_spinfile() {
    for source in [
        "\0",
        "\u{feff}dzyga \"0.1\"",
        "dzyga \"\"\"\n0.1",
        "dzyga \"\\",
        "((((((((",
        "}",
    ] {
        assert!(!errors(source).is_empty(), "{source:?}");
    }
    assert!(!errors(&"\"#{".repeat(10_000)).is_empty());
    assert!(!errors(&"dzyga ".repeat(10_000)).is_empty());
}
