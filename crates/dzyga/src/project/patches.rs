//! What patches need from outside of the code: versions of spins, `Spinfile.lock` and the files in
//! the root of the repository.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use dzyga_spins::{Cache, Lock};
use dzyga_syntax::{Patches, Sources, Version, has_patch, parse_spinspec_at};

use super::members::Read;
use super::spins::Found;
use super::{LOCK, find_files};

/// Where the project is and what it has.
pub struct Place<'a> {
    pub root: &'a Path,
    /// The root of the repository if the project is its member.
    pub top: Option<&'a Path>,
    pub is_shared: bool,
    /// The folders of the spins by their numbers.
    pub folders: &'a [PathBuf],
    /// The number of the first file with code.
    pub code: usize,
}

impl Found {
    pub fn place<'a>(&'a self, root: &'a Path, code: usize) -> Place<'a> {
        Place {
            root,
            top: self.top.as_deref(),
            is_shared: self.is_shared,
            folders: &self.folders,
            code,
        }
    }
}

/// The files with patches that a member of this repository gets from its root.
pub fn common_files(top: &Path, read: Read) -> Vec<(PathBuf, String)> {
    let files = find_files(top, None).0.into_iter();
    // A command in the root itself tells about files that cannot be read.
    let files = files.filter_map(|path| {
        let text = read(&path).ok()?;
        Some((path, text))
    });
    files.filter(|(_, text)| has_patch(text)).collect()
}

/// Adds everything to the files of the project. Nothing is read if there are no patches. The answer
/// is what could not be read.
pub fn prepare(
    sources: &mut Sources,
    place: &Place,
    shown: &dyn Fn(&Path) -> String,
    read: Read,
) -> Vec<(PathBuf, io::Error)> {
    sources.patches.is_shared = place.is_shared;
    if let Some(top) = place.top {
        for (path, text) in common_files(top, read) {
            sources.add(shown(&path), text);
            sources.set_common();
        }
    }
    let mut own = sources.files()[place.code..].iter();
    if !own.any(|file| file.spin.is_none() && has_patch(&file.text)) {
        return Vec::new();
    }
    let mut problems = Vec::new();
    let path = place.top.unwrap_or(place.root).join(LOCK);
    let lock = match read(&path) {
        Ok(text) => Lock::parse(&text).map_err(io::Error::other),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Lock::default()),
        Err(error) => Err(error),
    };
    let lock = lock.unwrap_or_else(|error| {
        problems.push((path, error));
        Lock::default()
    });
    let cache = Cache::find().ok();
    for (spin, folder) in sources.spins.iter_mut().zip(place.folders) {
        // The same name in the lock can be left from another time.
        let is_git = cache
            .as_ref()
            .and_then(|cache| cache.owner(folder))
            .is_some();
        let locked = lock.get(&spin.name).filter(|_| is_git);
        let version = locked.map(|locked| locked.version.clone());
        spin.version = version.or_else(|| described(folder, &spin.name, read));
    }
    sources.patches = Patches {
        locked: lock.patches,
        is_shared: place.is_shared,
        top: place.top.map(shown),
    };
    problems
}

/// The version from the description of the spin.
fn described(folder: &Path, name: &str, read: Read) -> Option<Version> {
    let text = read(&folder.join(format!("{name}.spinspec"))).ok()?;
    Some(parse_spinspec_at(&text, 0).ok()?.version)
}

/// The files of spins and the ones with patches, for commands that only look at them.
pub fn read_code(
    found: &Found,
    top: &Path,
    shown: &dyn Fn(&Path) -> String,
) -> Result<(Sources, usize), ()> {
    let mut sources = found.sources.clone();
    let first = sources.files().len();
    for (spin, folder) in found.folders.iter().enumerate() {
        let (files, problems) = find_files(folder, None);
        if let Some((path, error)) = problems.first() {
            super::cannot_read(&shown(path), error);
            return Err(());
        }
        for path in files {
            let name = shown(&path);
            let text = super::read_text(&path, &name)?;
            sources.add_of(Some(spin), name, text);
        }
    }
    for (path, text) in common_files(top, &mut |path| fs::read_to_string(path)) {
        sources.add(shown(&path), text);
    }
    Ok((sources, first))
}
