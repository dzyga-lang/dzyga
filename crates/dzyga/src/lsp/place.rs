//! Places in a text: bytes here, lines and columns in the editor.

use std::ops::Range;
use std::path::{Path, PathBuf};

use super::json::{Json, object};

/// The start of every line. The editor ends a line with `\n`, `\r\n` and `\r`.
fn lines(text: &str) -> impl Iterator<Item = usize> {
    let bytes = text.as_bytes();
    let ends = (0..bytes.len()).filter(|at| {
        bytes[*at] == b'\n' || bytes[*at] == b'\r' && bytes.get(at + 1) != Some(&b'\n')
    });
    std::iter::once(0).chain(ends.map(|at| at + 1))
}

/// The byte at this place. A column after the end of a line is the end of the line.
pub fn offset(text: &str, position: &Json) -> Option<usize> {
    let line = position.get("line").index()?;
    let column = position.get("character").index()?;
    let start = lines(text).nth(line)?;
    let mut units = 0;
    for (at, c) in text[start..].char_indices() {
        if units >= column || matches!(c, '\n' | '\r') {
            return Some(start + at);
        }
        units += c.len_utf16();
    }
    Some(text.len())
}

fn position(text: &str, at: usize) -> Json {
    let (line, start) = lines(text)
        .take_while(|start| *start <= at)
        .enumerate()
        .last()
        .expect("the first line is always there");
    let column: usize = text[start..at].chars().map(char::len_utf16).sum();
    object([("line", line.into()), ("character", column.into())])
}

pub fn range(text: &str, start: usize, end: usize) -> Json {
    object([
        ("start", position(text, start)),
        ("end", position(text, end)),
    ])
}

/// Where a word of the old text is in the new one. `None` if it is touched by the change: we take
/// everything between the common start and the common end for one change.
pub fn moved(old: &str, new: &str, word: Range<usize>) -> Option<Range<usize>> {
    if old == new {
        return Some(word);
    }
    let same = |a: &mut dyn Iterator<Item = char>, b: &mut dyn Iterator<Item = char>| {
        let same = a.zip(b).take_while(|(a, b)| a == b);
        same.map(|(c, _)| c.len_utf8()).sum::<usize>()
    };
    let start = same(&mut old.chars(), &mut new.chars());
    let (old_rest, new_rest) = (&old[start..], &new[start..]);
    let end = same(&mut old_rest.chars().rev(), &mut new_rest.chars().rev());
    if word.start >= old.len() - end {
        let shift = |at: usize| at + new.len() - old.len();
        Some(shift(word.start)..shift(word.end))
    } else {
        (word.end <= start).then_some(word)
    }
}

/// The path from `file:///home/a%20b.dzg`. `None` if this is not a file.
pub fn path_of(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path = &rest[rest.find('/')?..];
    let mut bytes = Vec::new();
    let mut left = path.as_bytes();
    while let [first, rest @ ..] = left {
        left = rest;
        if *first == b'%'
            && let Some(code) = rest.get(..2)
            && let Ok(code) = str::from_utf8(code)
            && let Ok(byte) = u8::from_str_radix(code, 16)
        {
            bytes.push(byte);
            left = &rest[2..];
        } else {
            bytes.push(*first);
        }
    }
    let path = String::from_utf8(bytes).ok()?;
    // `/C:/a.dzg` on Windows.
    let path = if cfg!(windows) { &path[1..] } else { &path };
    Some(PathBuf::from(path))
}

pub fn uri_of(path: &Path) -> String {
    let path = path.display().to_string();
    let path = if cfg!(windows) {
        format!("/{}", path.replace('\\', "/"))
    } else {
        path
    };
    let mut uri = String::from("file://");
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            uri += &format!("%{byte:02X}");
        }
    }
    uri
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(line: usize, column: usize) -> Json {
        object([("line", line.into()), ("character", column.into())])
    }

    #[test]
    fn columns_in_utf16() {
        let text = "є😀x\r\nab\ry";
        for (place, byte) in [
            (at(0, 0), 0),
            (at(0, 1), 2),
            (at(0, 3), 6),
            (at(0, 4), 7),
            (at(1, 0), 9),
            (at(1, 2), 11),
            (at(2, 0), 12),
            (at(2, 1), 13),
        ] {
            assert_eq!(offset(text, &place), Some(byte), "{place}");
            assert_eq!(position(text, byte), place);
        }
        assert_eq!(offset(text, &at(0, 99)), Some(7));
        assert_eq!(offset(text, &at(9, 0)), None);
        assert_eq!(offset(text, &Json::Null), None);
    }

    #[test]
    fn moved_words() {
        let (old, new) = ("ab\ncd\nef", "ab\nxyz\nef");
        assert_eq!(moved(old, new, 0..2), Some(0..2));
        assert_eq!(moved(old, new, 3..5), None);
        assert_eq!(moved(old, new, 6..8), Some(7..9));
        assert_eq!(moved(new, old, 7..9), Some(6..8));
        // A new line right before the word.
        assert_eq!(moved("a\ndef", "a\nx\ndef", 2..5), Some(4..7));
        assert_eq!(moved("foox", "foo", 0..4), None);
        assert_eq!(moved("", "x", 0..0), Some(1..1));
    }

    #[test]
    fn paths() {
        let path = path_of("file:///a%20b/%D1%94%25.dzg").unwrap();
        assert_eq!(path, Path::new("/a b/є%.dzg"));
        assert_eq!(path_of(&uri_of(&path)), Some(path));
        assert_eq!(path_of("untitled:Untitled-1"), None);
        assert_eq!(path_of("file://"), None);
        assert_eq!(path_of("file:///%F"), Some("/%F".into()));
    }
}
