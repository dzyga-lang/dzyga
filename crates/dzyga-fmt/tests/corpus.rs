//! All examples and programs in every style.

use std::fs;
use std::path::{Path, PathBuf};

use dzyga_fmt::{Formatted, format, format_spinfile};
use dzyga_syntax::{Style, TokenKind, lex, macro_names};

/// Every value of every setting.
fn sizes() -> impl Iterator<Item = Style> {
    (1..=8).map(|size| Style {
        indent: size,
        max_blank_lines: size,
        ..Style::default()
    })
}

/// The other settings in all combinations.
fn switches() -> impl Iterator<Item = Style> {
    (0..8).map(|number| Style {
        indent: 4,
        hash_spaces: number & 1 != 0,
        align_columns: number & 2 != 0,
        indent_branches: number & 4 != 0,
        ..Style::default()
    })
}

fn files() -> Vec<(PathBuf, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let folders = ["examples", "programs", "bench"];
    let mut folders: Vec<PathBuf> = folders.map(|name| root.join(name)).to_vec();
    let mut files = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|end| end == "dzg") || is_spinfile(&path) {
                let text = fs::read_to_string(&path).unwrap();
                files.push((path, text));
            }
        }
    }
    assert!(files.len() > 80, "{}", files.len());
    files
}

fn is_spinfile(path: &Path) -> bool {
    path.ends_with("Spinfile")
}

/// `format` compares the trees and the comments itself.
#[track_caller]
fn formatted(path: &Path, source: &str, style: &Style) -> String {
    let result = if is_spinfile(path) {
        format_spinfile(source, style)
    } else {
        format(source, style, &macro_names(source))
    };
    match result {
        Ok(Formatted::Text(text)) => text,
        other => panic!("{}: {other:?}", path.display()),
    }
}

/// The lines that differ.
fn differences(path: &Path, old: &str, new: &str) -> String {
    let mut found = String::new();
    for (number, (a, b)) in old.lines().zip(new.lines()).enumerate() {
        if a != b {
            found += &format!("{}:{}\n-{a}\n+{b}\n", path.display(), number + 1);
        }
    }
    if old != new && found.is_empty() {
        found = format!("{}: the ends differ\n", path.display());
    }
    found
}

fn comments(source: &str) -> Vec<String> {
    let tokens = lex(source).tokens.into_iter();
    let texts = tokens.filter_map(|token| match token.kind {
        TokenKind::Comment(text) => Some(text),
        _ => None,
    });
    texts.collect()
}

#[test]
fn usual_style_changes_nothing() {
    let mut changed = String::new();
    for (path, source) in files() {
        changed += &differences(
            &path,
            &source,
            &formatted(&path, &source, &Style::default()),
        );
    }
    assert!(changed.is_empty(), "{changed}");
}

/// The second time nothing changes, comments stay, and the usual style after this one gives the same
/// text as from the start.
fn check(styles: impl Iterator<Item = Style>) {
    let files = files();
    let mut changed = String::new();
    for style in styles {
        for (path, source) in &files {
            let once = formatted(path, source, &style);
            changed += &differences(path, &once, &formatted(path, &once, &style));
            assert_eq!(comments(source), comments(&once), "{}", path.display());
            if style.align_columns {
                let back = formatted(path, &once, &Style::default());
                changed += &differences(path, source, &back);
            }
        }
        assert!(changed.is_empty(), "{style:?}\n{changed}");
    }
}

#[test]
fn sizes_keep_the_meaning() {
    check(sizes());
}

#[test]
fn switches_keep_the_meaning() {
    check(switches());
}

#[test]
fn lost_indents_come_back() {
    let mut changed = String::new();
    for (path, source) in files() {
        // Without its indent the body of `struct Email(String)` is not a body.
        if path.ends_with("struct_of_one.dzg") {
            continue;
        }
        let mut flat = String::new();
        let mut done = 0;
        for token in lex(&source).tokens {
            // Only outside strings.
            let start = token.span.start;
            let before = &source[done..start];
            let is_first = flat.is_empty() || flat.ends_with('\n');
            flat.push_str(if is_first { "" } else { before });
            flat.push_str(&source[start..token.span.end]);
            done = token.span.end;
        }
        changed += &differences(&path, &source, &formatted(&path, &flat, &Style::default()));
    }
    assert!(changed.is_empty(), "{changed}");
}

#[test]
fn lost_spaces_before_types_come_back() {
    let mut changed = String::new();
    for (path, source) in files() {
        for glued in [": ", ":"] {
            let tokens = lex(&source).tokens.into_iter();
            let long = tokens.filter(|token| matches!(token.kind, TokenKind::Str { .. }));
            let long: Vec<_> = long.map(|token| token.span).collect();
            let mut at = 0;
            let lines = source.split_inclusive('\n').map(|line| {
                let start = at;
                at += line.len();
                // The text of a long string stays as it is.
                if long.iter().any(|one| one.start < start && start < one.end) {
                    return line.to_string();
                }
                // To the left of `->(` there can be a field, its space is required.
                let words = ["def ", "->(", "stub ", "shared "];
                let first = words.iter().filter_map(|word| line.find(word)).min();
                match first {
                    Some(at) if !line.contains(" ? ") => {
                        let (left, right) = line.split_at(at);
                        format!("{left}{}", right.replace(" : ", glued))
                    }
                    _ => line.to_string(),
                }
            });
            let text: String = lines.collect();
            if is_spinfile(&path) {
                continue;
            }
            changed += &differences(&path, &source, &formatted(&path, &text, &Style::default()));
        }
    }
    assert!(changed.is_empty(), "{changed}");
}
