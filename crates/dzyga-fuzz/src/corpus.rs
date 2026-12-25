//! Texts to spoil: the examples and the programs from the tests of the compiler.

use std::fs;
use std::panic::catch_unwind;
use std::path::{Path, PathBuf};

use dzyga_syntax::parse;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// Programs from `examples`.
pub fn examples() -> Vec<String> {
    let mut files = Vec::new();
    find(&Path::new(ROOT).join("examples"), "dzg", &mut files);
    files.iter().map(|path| read(path)).collect()
}

/// The examples and the programs from the tests of the compiler: every text in quotes that can be
/// parsed.
pub fn all() -> Vec<String> {
    let mut texts = examples();
    let mut files = Vec::new();
    for name in ["syntax", "macro", "ir", "interp", "native", "runtime"] {
        let folder = format!("crates/dzyga-{name}/tests");
        find(&Path::new(ROOT).join(folder), "rs", &mut files);
    }
    find(
        &Path::new(ROOT).join("crates/dzyga/tests"),
        "rs",
        &mut files,
    );
    for path in files {
        let found = strings(&read(&path)).into_iter();
        texts.extend(found.filter(|text| is_program(text)));
    }
    texts
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

/// All files with this extension in the folder, always in the same order.
fn find(folder: &Path, extension: &str, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            find(&path, extension, found);
        } else if path.extension().is_some_and(|found| found == extension) {
            found.push(path);
        }
    }
}

fn is_program(text: &str) -> bool {
    let long = (4..4000).contains(&text.len()) && text.contains([' ', '\n']);
    long && catch_unwind(|| parse(text).is_ok()).unwrap_or(true)
}

/// The texts of Rust string literals. Raw strings are skipped, there are few of them.
fn strings(code: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut chars = code.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '/' if chars.peek() == Some(&'/') => {
                chars.by_ref().find(|c| *c == '\n');
            }
            // A character like '"' must not open a string.
            '\'' if chars.peek() == Some(&'"') => {
                chars.next();
            }
            '"' => found.push(string(&mut chars)),
            _ => {}
        }
    }
    found
}

/// The rest of a literal after its first quote.
fn string(chars: &mut std::iter::Peekable<std::str::Chars>) -> String {
    let mut text = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('n') => text.push('\n'),
                Some('t') => text.push('\t'),
                Some('r') => text.push('\r'),
                Some('0') => text.push('\0'),
                // The line goes on after the indent.
                Some('\n') => while chars.next_if(|c| c.is_whitespace()).is_some() {},
                Some(c) => text.push(c),
                None => break,
            },
            c => text.push(c),
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_of_rust_code() {
        let code = "f(\"a\\n\\\"b\\\"\"); // \"no\"\nlet c = '\"'; g(\"x \\\n    y\")";
        assert_eq!(strings(code), ["a\n\"b\"", "x y"]);
    }

    #[test]
    fn there_is_something_to_spoil() {
        assert!(examples().len() > 20);
        assert!(all().len() > 1000);
    }
}
