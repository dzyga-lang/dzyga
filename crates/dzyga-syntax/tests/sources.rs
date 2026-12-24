//! Several files on one ruler and a file that does not start at zero.

use std::fs;
use std::path::Path;

use dzyga_syntax::{Error, Sources, Span, lex, lex_at, parse, parse_at};

const FIRST: &str = "x = 1\nputs \"éé\", x";
const LAST: &str = "τιμή = 2\n";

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
        // And the place right after the last character.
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
    assert_eq!(word(start, start + "τιμή".len()), "τιμή");
    let end = start + LAST.len();
    assert_eq!(word(end, end), "");
}

#[test]
fn errors_of_every_file() {
    let sources = three_files();
    let show = |start, end| {
        let message = "text".to_string();
        let span = Span { start, end };
        Error { span, message }.render(&sources)
    };
    let end = FIRST.len();
    assert_eq!(
        show(end - 1, end),
        "a.dzg:2:12: text\nputs \"éé\", x\n           ^"
    );
    assert_eq!(
        show(end, end),
        "a.dzg:2:13: text\nputs \"éé\", x\n            ^"
    );
    assert_eq!(show(end + 1, end + 1), "empty.dzg:1:1: text\n\n^");
    let start = end + 2;
    assert_eq!(
        show(start, start + "τιμή".len()),
        "lib/b.dzg:1:1: text\nτιμή = 2\n^^^^"
    );
    let end = start + LAST.len();
    assert_eq!(show(end, end), "lib/b.dzg:2:1: text\n\n^");
}

// The start of the file

const BASE: usize = 1000;

/// The same `Debug`, but all places are moved by `BASE`: the numbers after `start:` and `end:`.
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

/// The text of these errors contains code of the program.
#[test]
fn errors_from_another_start() {
    for (source, part) in [
        ("τιμή = 1", "`τιμή`"),
        ("x = 12ab", "`12ab`"),
        ("x = \"a", "is not closed"),
        ("x = \"#{1", "is not closed"),
        ("if x\n  1", "`end` for `if`"),
        ("x = 1 2", "`2`"),
        ("assert(1 == 1)", "`assert 1 == 1`"),
        ("case a\nin Payment.card(id) then 1\nend", "`:card(id)`"),
        ("case a\nin Payment.card", "`:card`"),
        ("case a\nin x..5 then 1\nend", "bound"),
        ("f :card(5, \"é\")", "`Payment.card(5, \"é\")`"),
        ("return 1, 2", "return (1, 2)"),
        ("a, b = 1, 2", "a, b = (1, 2)"),
        ("x = \"#{1 2}\"", "`2`"),
        ("x = \"#{1 +}\"", "end of code"),
    ] {
        let message = parse_at(source, BASE).unwrap_err()[0].message.clone();
        assert!(message.contains(part), "{source}: {message}");
        check_moved(source);
    }
}

#[test]
fn mark_of_a_dynamic_file() {
    let is_dynamic = |text| Sources::one("a.dzg", text).files()[0].dynamic.is_some();
    for text in [
        "# dynamic",
        "# dynamic\nputs 1 + \"a\"",
        "# dynamic  \r\nputs 1",
        "#!/usr/bin/env dzyga\n# dynamic\nputs 1",
    ] {
        assert!(is_dynamic(text), "{text:?}");
    }
    for text in [
        "",
        "puts 1\n# dynamic",
        "puts 1 # dynamic",
        "# dynamic file",
        "#dynamic",
        " # dynamic",
        "\n# dynamic",
        "# comment\n# dynamic",
        "#!/usr/bin/env dzyga\nputs 1\n# dynamic",
    ] {
        assert!(!is_dynamic(text), "{text:?}");
    }
    let mut sources = Sources::one("a.dzg", "puts 1");
    sources.add("b.dzg", "# dynamic\nputs 2");
    let marks = sources.files().iter().map(|file| file.dynamic);
    let marks: Vec<_> = marks
        .map(|mark| mark.map(|span| sources.text(span)))
        .collect();
    assert_eq!(marks, [None, Some("# dynamic")]);
}
