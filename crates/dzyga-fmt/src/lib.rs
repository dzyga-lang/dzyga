//! Formats the text of programs. The author chooses where lines end, the formatter chooses indents,
//! spaces and empty lines. It works with tokens, because the tree has no comments, and looks into
//! the tree where tokens are not enough.

mod align;
mod nesting;
mod render;
mod same;
mod spaces;
mod strings;

use std::collections::HashSet;

use dzyga_syntax::{Error, Macros, Part, Sources, Style, parse_spinfile};

use render::Care;

/// What became of the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Formatted {
    /// The text in the style. It can be the same as it was.
    Text(String),
    /// Any new text would mean something else, so the old one has to stay. It is a mistake in the
    /// formatter.
    Unsafe,
}

/// Formats a file with code. `macros` are the names of all macros of the project. Errors are only
/// about parsing, their places are counted from the start of this text.
pub fn format(
    source: &str,
    style: &Style,
    macros: &HashSet<String>,
) -> Result<Formatted, Vec<Error>> {
    let read = |source: &str| {
        let mut part = Part::new(source, 0);
        if !macros.is_empty() {
            part.macros = Macros::Any(macros);
        }
        let read = part.read().map_err(|broken| broken.errors)?;
        Ok(format!("{:?}", read.tree.body))
    };
    formatted(source, style, read)
}

/// The same for the text of `Spinfile`.
pub fn format_spinfile(source: &str, style: &Style) -> Result<Formatted, Vec<Error>> {
    let read = |source: &str| Ok(format!("{:?}", parse_spinfile(source)?));
    formatted(source, style, read)
}

/// `read` gives the whole meaning of a text as another text.
fn formatted(
    source: &str,
    style: &Style,
    read: impl Fn(&str) -> Result<String, Vec<Error>>,
) -> Result<Formatted, Vec<Error>> {
    let tree = read(source)?;
    let is_windows = source
        .find('\n')
        .is_some_and(|at| source[..at].ends_with('\r'));
    let plain = source.replace("\r\n", "\n");
    // The places in the tree have to be from the same text as the tokens.
    let locals = if plain == source {
        same::locals(&tree)
    } else {
        same::locals(&read(&plain)?)
    };
    let (tree, tokens) = (same::without_places(&tree), same::words(source));
    let is_dynamic = is_dynamic(source);
    for care in [Care::Usual, Care::KeepSpaces] {
        let mut text = render::render(&plain, style, &locals, care);
        // `# dynamic` marks a file only in its first line, so it must not get there by itself.
        if !is_dynamic && self::is_dynamic(&text) {
            // `#!` works only in the first line of a file.
            let at = if text.starts_with("#!") {
                text.find('\n').map_or(text.len(), |end| end + 1)
            } else {
                0
            };
            text.insert(at, '\n');
        }
        if is_windows {
            text = text.replace('\n', "\r\n");
        }
        if text == source {
            return Ok(Formatted::Text(text));
        }
        let is_same = self::is_dynamic(&text) == is_dynamic
            && same::words(&text) == tokens
            && read(&text).is_ok_and(|new| same::without_places(&new) == tree);
        if is_same {
            return Ok(Formatted::Text(text));
        }
    }
    Ok(Formatted::Unsafe)
}

fn is_dynamic(source: &str) -> bool {
    Sources::one("", source).files()[0].dynamic.is_some()
}
