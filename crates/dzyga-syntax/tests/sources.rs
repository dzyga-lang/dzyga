//! Несколько файлов на одной линейке и файл, который начинается не с нуля.

use std::fs;
use std::path::Path;

use dzyga_syntax::{Error, Sources, Span, lex, lex_at, parse, parse_at};

const FIRST: &str = "x = 1\nputs \"ёж\", x";
const LAST: &str = "путь = 2\n";

fn three_files() -> Sources {
    let mut sources = Sources::one("a.dzg", FIRST);
    sources.add("empty.dzg", "");
    sources.add("lib/b.dzg", LAST);
    sources
}

#[test]
fn place_knows_its_file() {
    let sources = three_files();
    for (file, text) in [(0, FIRST), (1, ""), (2, LAST)] {
        let file = &sources.files()[file];
        assert_eq!(file.text, text);
        let (mut line, mut col) = (1, 1);
        // И место сразу после последнего символа.
        let ends = text.char_indices().map(|(at, c)| (at, Some(c)));
        for (at, c) in ends.chain([(text.len(), None)]) {
            let at = file.start + at;
            assert_eq!(sources.file(at).name, file.name, "{at}");
            assert_eq!(sources.line_col(at), (line, col), "{at}");
            col += 1;
            if c == Some('\n') {
                (line, col) = (line + 1, 1);
            }
        }
    }
}

#[test]
fn files_do_not_touch() {
    let sources = three_files();
    let starts: Vec<_> = sources.files().iter().map(|file| file.start).collect();
    assert_eq!(starts, [0, FIRST.len() + 1, FIRST.len() + 2]);
}

#[test]
fn text_of_a_place() {
    let sources = three_files();
    let start = sources.files()[2].start;
    let word = |start, end| sources.text(Span { start, end });
    assert_eq!(word(0, 1), "x");
    assert_eq!(word(start, start + "путь".len()), "путь");
    let end = start + LAST.len();
    assert_eq!(word(end, end), "");
}

#[test]
fn errors_of_every_file() {
    let sources = three_files();
    let show = |start, end| {
        let message = "текст".to_string();
        let span = Span { start, end };
        Error { span, message }.render(&sources)
    };
    let end = FIRST.len();
    assert_eq!(
        show(end - 1, end),
        "a.dzg:2:12: текст\nputs \"ёж\", x\n           ^"
    );
    assert_eq!(
        show(end, end),
        "a.dzg:2:13: текст\nputs \"ёж\", x\n            ^"
    );
    assert_eq!(show(end + 1, end + 1), "empty.dzg:1:1: текст\n\n^");
    let start = end + 2;
    assert_eq!(
        show(start, start + "путь".len()),
        "lib/b.dzg:1:1: текст\nпуть = 2\n^^^^"
    );
    let end = start + LAST.len();
    assert_eq!(show(end, end), "lib/b.dzg:2:1: текст\n\n^");
}

// Начало файла

const BASE: usize = 1000;

/// Тот же `Debug`, но все места дальше на `BASE`: это числа после `start:` и `end:`.
fn moved(debug: &str) -> String {
    let mut text = String::new();
    let mut rest = debug;
    while let Some(at) = rest.find(": ") {
        let (before, after) = rest.split_at(at + 2);
        text += before;
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        let (number, after) = after.split_at(digits);
        if digits > 0
            && [" start: ", " end: "]
                .iter()
                .any(|name| before.ends_with(name))
        {
            text += &(number.parse::<usize>().unwrap() + BASE).to_string();
        } else {
            text += number;
        }
        rest = after;
    }
    text + rest
}

#[track_caller]
fn check_moved(source: &str) {
    let (here, there) = (lex(source), lex_at(source, BASE));
    let tokens = moved(&format!("{:?}", here.tokens));
    assert!(format!("{:?}", there.tokens) == tokens, "{source}");
    let errors = moved(&format!("{:?}", here.errors));
    assert_eq!(format!("{:?}", there.errors), errors, "{source}");
    let tree = moved(&format!("{:?}", parse(source)));
    assert!(format!("{:?}", parse_at(source, BASE)) == tree, "{source}");
}

#[test]
fn examples_from_another_start() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut count = 0;
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "dzg") {
            check_moved(&fs::read_to_string(&path).unwrap());
            count += 1;
        }
    }
    assert!(count > 15, "{count}");
}

/// В тексте этих ошибок есть код программы.
#[test]
fn errors_from_another_start() {
    for (source, part) in [
        ("путь = 1", "`путь`"),
        ("x = 12ab", "`12ab`"),
        ("x = \"a", "не закрыта"),
        ("x = \"#{1", "не закрыта"),
        ("if x\n  1", "`end` для `if`"),
        ("x = 1 2", "`2`"),
        ("assert(1 == 1)", "`assert 1 == 1`"),
        ("case a\nin Payment.card(id) then 1\nend", "`:card(id)`"),
        ("case a\nin Payment.card", "`:card`"),
        ("case a\nin LIMIT then 1\nend", "n == LIMIT"),
        ("f :card(5, \"ё\")", "`Payment.card(5, \"ё\")`"),
        ("return 1, 2", "return (1, 2)"),
        ("a, b = 1, 2", "a, b = (1, 2)"),
        ("x = \"#{1 2}\"", "`2`"),
        ("x = \"#{1 +}\"", "конец кода"),
    ] {
        let message = parse_at(source, BASE).unwrap_err()[0].message.clone();
        assert!(message.contains(part), "{source}: {message}");
        check_moved(source);
    }
}
