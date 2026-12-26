//! Expands macros: runs their code and puts what it gives into the text of the program.
//!
//! The rest of the compiler gets an ordinary program. Places in the new text lead back to the call
//! of a macro, `Sources` does that.

mod build;
mod declared;
mod expand;
mod files;
mod patches;
mod shown;
mod spins;

use std::collections::HashSet;
use std::io::Write;

use dzyga_syntax::ast::ExprKind;
use dzyga_syntax::{
    Error, Part, Sources, Tree, check_from, has_patch, has_use, macro_names, read_unsure,
};

pub use expand::{Around, Expander};
pub use files::{Asked, Files, Text};
pub use patches::{Current, Draft, foreign as foreign_patches, list as list_patches, split_name};
pub use shown::expanded_text;
pub use spins::banned_dynamic;

/// What macros need from outside.
pub struct Env<'a> {
    /// `dbg` writes here.
    pub log: &'a mut dyn Write,
    pub files: &'a Files,
}

/// Parses all files of a program starting with the number `first` and expands macros in them. A
/// file that has changed gets a new text after all files. Shows errors from all files at once.
pub fn parse_files(
    sources: &mut Sources,
    first: usize,
    env: &mut Env,
) -> Result<Vec<Tree>, Vec<Error>> {
    Ok(open_files(sources, first, env)?.0)
}

/// The same, and the macros of these files for the code that comes later.
pub fn open_files(
    sources: &mut Sources,
    first: usize,
    env: &mut Env,
) -> Result<(Vec<Tree>, Expander), Vec<Error>> {
    let (trees, expander, errors) = open(sources, first, env, false);
    if errors.is_empty() {
        Ok((trees, expander))
    } else {
        Err(errors)
    }
}

/// The same for a command that only reads: a file with an error does not hide the others. If macros
/// cannot be expanded in a file, its tree has only what is written there. Errors are shown apart.
pub fn open_good(
    sources: &mut Sources,
    first: usize,
    env: &mut Env,
) -> (Vec<Tree>, Expander, Vec<Error>) {
    open(sources, first, env, true)
}

/// Files of one spin or of the project itself, they stand together.
struct Group {
    spin: Option<usize>,
    /// Names of its macros and of the macros in the groups before it.
    names: HashSet<String>,
    /// Numbers of the files that were parsed.
    files: Vec<usize>,
    trees: Vec<Tree>,
}

/// Parses the files. Macros are only recognized.
fn read(sources: &Sources, first: usize, errors: &mut Vec<Error>) -> Vec<Group> {
    let files = &sources.files()[first..];
    let mut number = first;
    let mut names = HashSet::new();
    let mut groups = Vec::new();
    for files in files.chunk_by(|a, b| a.spin == b.spin) {
        names.extend(files.iter().flat_map(|file| macro_names(&file.text)));
        let mut group = Group {
            spin: files[0].spin,
            names: names.clone(),
            files: Vec::new(),
            trees: Vec::new(),
        };
        for file in files {
            let part = || Part::new(&file.text, file.start);
            match read_unsure(&names, has_use(&file.text), part) {
                Ok(read) => {
                    group.files.push(number);
                    group.trees.push(read.tree);
                }
                Err(broken) => errors.extend(broken.errors),
            }
            number += 1;
        }
        groups.push(group);
    }
    groups
}

/// Files of spins that have dynamic code, by the numbers of the spins. Nothing is run. A file that
/// cannot be parsed counts too if it says that it is dynamic.
pub fn dynamic_files(sources: &Sources, first: usize) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut read_files = HashSet::new();
    for group in read(sources, first, &mut Vec::new()) {
        read_files.extend(group.files.iter().copied());
        let Some(spin) = group.spin else { continue };
        let files = spins::dynamic_files(sources, &group.files, &group.trees);
        found.extend(files.map(|file| (spin, file)));
    }
    for (number, file) in sources.files().iter().enumerate().skip(first) {
        if let (Some(spin), Some(_)) = (file.spin, file.dynamic)
            && !read_files.contains(&number)
        {
            found.push((spin, number));
        }
    }
    found.sort_unstable();
    found
}

/// The methods of spins that patches in the project fix, as they are written now. Nothing is run.
pub fn current_patches(sources: &Sources, first: usize) -> Current {
    let mut errors = Vec::new();
    let (raw, trees) = apart(read(sources, first, &mut errors));
    let mut current = patches::current(sources, &raw, &trees);
    let is_patch = |error: &Error| {
        let file = sources.file(error.span.start);
        file.spin.is_none() && has_patch(&file.text)
    };
    current.is_broken = errors.iter().any(is_patch);
    current
}

/// The code of a method for `dzyga patch`.
pub fn draft_patch(
    sources: &Sources,
    first: usize,
    spin: usize,
    name: &str,
) -> Result<Draft, String> {
    let mut errors = Vec::new();
    let (raw, _) = apart(read(sources, first, &mut errors));
    let draft = patches::draft(sources, &raw, spin, name);
    let is_of_spin = |error: &Error| sources.file(error.span.start).spin == Some(spin);
    if draft.is_err() && errors.iter().any(is_of_spin) {
        let spin = &sources.spins[spin].name;
        return Err(format!(
            "spin `{spin}` has an error, `dzyga check` shows it"
        ));
    }
    draft
}

/// The trees of spins and the ones of the project.
fn apart(groups: Vec<Group>) -> (Vec<(usize, Vec<Tree>)>, Vec<Tree>) {
    let (mut raw, mut own) = (Vec::new(), Vec::new());
    for group in groups {
        match group.spin {
            Some(spin) => raw.push((spin, group.trees)),
            None => own.extend(group.trees),
        }
    }
    (raw, own)
}

/// If it does not `go_on`, the trees mean nothing after an error.
fn open(
    sources: &mut Sources,
    first: usize,
    env: &mut Env,
    go_on: bool,
) -> (Vec<Tree>, Expander, Vec<Error>) {
    let mut errors = Vec::new();
    let mut expander = Expander::default();
    let mut all: Vec<Tree> = Vec::new();
    let groups = read(sources, first, &mut errors);
    let is_read = errors.is_empty();
    let own = groups.iter().filter(|group| group.spin.is_none());
    let mut own = own.flat_map(|group| &group.trees);
    let has_patches = own.any(|tree| patches::patches(&tree.body).next().is_some());
    // Spins as they are written, only for patches.
    let mut raw = Vec::new();
    let mut dropped = HashSet::new();
    let with_files: Vec<usize> = groups.iter().filter_map(|group| group.spin).collect();
    for mut group in groups {
        if !go_on && !errors.is_empty() {
            break;
        }
        let start = all.len();
        if let Some(spin) = group.spin.filter(|_| has_patches) {
            raw.push((spin, group.trees.clone()));
        }
        // Tests of a spin and everything for them are only in its own project. Here they are read
        // for the last time.
        let mut with_tests = None;
        let own = if group.spin.is_some() {
            with_tests.insert(expander.clone())
        } else {
            &mut expander
        };
        let before = own.tests_before();
        let declared = own.declare(sources, &group.trees, &[]);
        let is_declared = declared.is_ok();
        errors.extend(declared.err().into_iter().flatten());
        if is_declared {
            own.redo_tests(before, sources, &group.files, &group.trees);
            errors.extend(own.wrong_uses(sources, &group.trees));
        }
        let mut trees = match group.spin {
            Some(_) => group.trees.clone(),
            None => std::mem::take(&mut group.trees),
        };
        if group.spin.is_none() && has_patches && is_read {
            let found = patches::check(sources, &raw, &all, &group.files, &trees);
            for (file, spin) in found.fixes {
                sources.set_fixes(file, spin);
            }
            expander.set_targets(found.targets);
            errors.extend(found.errors);
            dropped = found.dropped;
        }
        let own = if group.spin.is_some() {
            with_tests.as_mut().expect("it was just made")
        } else {
            &mut expander
        };
        let is_expanded = !group.names.is_empty() || group.spin.is_none() && has_patches;
        if is_declared && is_expanded && (go_on || errors.is_empty()) {
            // The numbers of the new texts.
            let mut made = Vec::new();
            for (tree, file) in trees.iter_mut().zip(&group.files) {
                let count = sources.files().len();
                match own.expand(sources, *file, Around::default(), env) {
                    Ok(expanded) => *tree = expanded,
                    Err(found) => errors.extend(found),
                }
                made.push((sources.files().len() > count).then_some(count));
            }
            own.add_made(&trees);
            for (tree, file) in trees.iter_mut().zip(made) {
                match file.map(|file| own.finish(sources, file, Around::default(), false)) {
                    Some(Ok(finished)) => *tree = finished,
                    Some(Err(found)) => errors.extend(found),
                    None => {}
                }
            }
        }
        if group.spin.is_none() {
            for (number, tree) in trees.iter_mut().enumerate() {
                let mut patch = 0;
                tree.body.retain(|expr| {
                    let is_patch = matches!(expr.kind, ExprKind::Patch(_));
                    patch += usize::from(is_patch);
                    !is_patch || is_read && !dropped.contains(&(number, patch - 1))
                });
            }
        }
        all.append(&mut trees);
        if !go_on && errors.is_empty() {
            errors.extend(check_from(&all, start).err().into_iter().flatten());
        }
        if let Some(spin) = group.spin {
            let files = spins::dynamic_files(sources, &group.files, &all[start..]);
            let files: Vec<_> = files.map(|file| (spin, file)).collect();
            errors.extend(banned_dynamic(sources, &files));
            let spin = &sources.spins[spin];
            let checked = spins::check(sources, spin, &group.trees, &all[start..], is_read);
            errors.extend(checked);
            all[start..].iter_mut().for_each(spins::drop_tests);
            let mut trees = group.trees;
            trees.iter_mut().for_each(spins::drop_tests);
            if is_declared {
                let declared = expander.declare(sources, &trees, &[]);
                errors.extend(declared.err().into_iter().flatten());
                expander.add_made(&all[start..]);
            }
        }
    }
    sources.macros = expander.of_modules();
    let is_empty = |spin: &usize| !with_files.contains(spin);
    if go_on || errors.is_empty() {
        for spin in (0..sources.spins.len()).filter(is_empty) {
            errors.extend(spins::check(sources, &sources.spins[spin], &[], &[], true));
        }
    }
    (all, expander, errors)
}
