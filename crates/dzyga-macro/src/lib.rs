//! Expands macros: runs their code and puts what it gives into the text of the program.
//!
//! The rest of the compiler gets an ordinary program. Places in the new text lead back to the call
//! of a macro, `Sources` does that.

mod build;
mod declared;
mod expand;

use std::collections::HashSet;
use std::io::Write;

use dzyga_syntax::{Error, Macros, Part, Sources, Tree, check_together, macro_names, parse_one};

pub use expand::Expander;

/// Parses all files of a program starting with the number `first` and expands macros in them. A
/// file that has changed gets a new text after all files. Shows errors from all files at once.
/// `dbg` in macros writes to `log`.
pub fn parse_files(
    sources: &mut Sources,
    first: usize,
    log: &mut dyn Write,
) -> Result<Vec<Tree>, Vec<Error>> {
    Ok(open_files(sources, first, log)?.0)
}

/// The same, and the macros of these files for the code that comes later.
pub fn open_files(
    sources: &mut Sources,
    first: usize,
    log: &mut dyn Write,
) -> Result<(Vec<Tree>, Expander), Vec<Error>> {
    let last = sources.files().len();
    let texts = sources.files()[first..].iter();
    let names: HashSet<String> = texts.flat_map(|file| macro_names(&file.text)).collect();
    let mut errors = Vec::new();
    let mut trees = Vec::new();
    for file in &sources.files()[first..] {
        let tree = if names.is_empty() {
            parse_one(&file.text, file.start)
        } else {
            let mut part = Part::new(&file.text, file.start);
            part.macros = Macros::Any(&names);
            part.read()
                .map(|read| read.tree)
                .map_err(|broken| broken.errors)
        };
        match tree {
            Ok(tree) => trees.push(tree),
            Err(found) => errors.extend(found),
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    let mut expander = Expander::default();
    expander.declare(&trees, &[])?;
    if !names.is_empty() {
        trees.clear();
        for file in first..last {
            match expander.expand(sources, file, &[], log) {
                Ok(tree) => trees.push(tree),
                Err(found) => errors.extend(found),
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
    }
    check_together(&trees)?;
    Ok((trees, expander))
}
