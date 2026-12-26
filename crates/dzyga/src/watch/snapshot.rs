//! What the `dzyga run` command would read and what has changed in it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::mem;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use dzyga_macro::Files;

use crate::project::patches::common_files;
use crate::project::spins::{Found, find_spins};
use crate::project::{LOCK, SPINFILE, current_folder, find_files, find_root, shown_path};
use crate::settings;

#[cfg(test)]
mod tests;

/// State of a file or the reason why it cannot be looked at.
pub type Mark = Result<State, ErrorKind>;

/// Shows that the file was saved or replaced by another one. The text itself is not read.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    /// Some systems have no time.
    saved: Option<SystemTime>,
    size: u64,
    /// The disk and the number of the file on it.
    #[cfg(unix)]
    id: (u64, u64),
    /// Permissions and kind: file, directory, pipe.
    #[cfg(unix)]
    mode: u32,
}

fn mark(path: &Path) -> Mark {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;

    let data = fs::metadata(path).map_err(|error| error.kind())?;
    Ok(State {
        saved: data.modified().ok(),
        size: data.len(),
        #[cfg(unix)]
        id: (data.dev(), data.ino()),
        #[cfg(unix)]
        mode: data.mode(),
    })
}

/// Whether `cargo` builds the crate again after a change in this file.
fn is_rust(path: &Path) -> bool {
    path.extension().is_some_and(|word| word == "rs")
        || path.ends_with("Cargo.toml")
        || path.ends_with("Cargo.lock")
}

/// Adds the files of a crate in Rust. If a folder cannot be read, `cargo` will tell about it.
fn add_crate(folder: &Path, files: &mut BTreeMap<PathBuf, Mark>) {
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let (path, name) = (entry.path(), entry.file_name());
            let kind = entry.file_type();
            if kind.is_ok_and(|kind| kind.is_dir()) {
                if name != "target" && !name.as_encoded_bytes().starts_with(b".") {
                    folders.push(path);
                }
            } else if is_rust(&path) {
                let mark = mark(&path);
                files.insert(path, mark);
            }
        }
    }
}

/// All files that `dzyga run` would read at this moment.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// The file given to the command.
    given: Mark,
    /// Its real path. `None` if the file has never existed yet.
    real: Option<PathBuf>,
    root: Option<PathBuf>,
    /// Folders of the spins.
    spins: Vec<PathBuf>,
    /// The root of the repository if the project is its member.
    top: Option<PathBuf>,
    /// What is wrong with the members of the repository.
    gaps: Vec<String>,
    /// `Spinfile`, `Spinfile.lock` and `.env` files even if there are none, project files and directories that cannot be read. The paths are real.
    files: BTreeMap<PathBuf, Mark>,
    /// Files that macros have read.
    read: Marks,
}

pub type Marks = BTreeMap<PathBuf, Mark>;

/// What the command watches.
pub struct Watched {
    /// The file as it was written.
    path: PathBuf,
    /// The last known real path: it cannot be found out for a deleted file.
    real: Option<PathBuf>,
    current: Option<PathBuf>,
    /// It chooses the `.env` file.
    environment: String,
    /// Files that macros read during the last check.
    read: Vec<PathBuf>,
}

impl Watched {
    pub fn new(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            real: None,
            current: current_folder(path),
            environment: settings::asked(),
            read: Vec::new(),
        }
    }

    pub fn look(&mut self) -> Snapshot {
        if let Ok(real) = fs::canonicalize(&self.path) {
            self.real = Some(real);
        }
        let real = self.real.clone();
        let root = real.as_deref().and_then(Path::parent).and_then(find_root);
        let mut files: BTreeMap<PathBuf, Mark> = BTreeMap::new();
        // Errors in `Spinfile`s wait for an edit there or for a new folder.
        let found = root.as_ref().map_or_else(Found::default, |root| {
            let name = |path: &Path| path.display().to_string();
            find_spins(root, &name, &mut |path| fs::read_to_string(path))
        });
        let spins = found.folders;
        for one in &found.crates {
            add_crate(&one.folder, &mut files);
        }
        for root in root.iter().chain(&spins) {
            let main = real.as_deref().filter(|real| real.starts_with(root));
            let (code, problems) = find_files(root, main);
            // The paths are already in order: collecting at once is faster than inserting one by
            // one.
            let marks = code.into_iter().map(|path| {
                let mark = mark(&path);
                (path, mark)
            });
            files.append(&mut marks.collect());
            let spinfile = root.join(SPINFILE);
            let spinfile_mark = mark(&spinfile);
            files.insert(spinfile, spinfile_mark);
            for (path, error) in problems {
                files.insert(path, Err(error.kind()));
            }
        }
        let folder = root.as_deref().or(real.as_deref().and_then(Path::parent));
        let places = folder.map(|folder| settings::files_of(folder, &self.environment));
        let top = found.top;
        let common = top.as_ref().or(root.as_ref());
        let lock = common.map(|root| root.join(LOCK));
        if let Some(top) = &top {
            for (path, _) in common_files(top, &mut |path| fs::read_to_string(path)) {
                let mark = mark(&path);
                files.insert(path, mark);
            }
            let spinfile = top.join(SPINFILE);
            let spinfile_mark = mark(&spinfile);
            files.insert(spinfile, spinfile_mark);
        }
        for path in places.into_iter().flatten().chain(lock) {
            // The program does not read a directory with this name.
            let mark = mark(&path).and_then(|state| {
                let is_file = path.is_file();
                is_file.then_some(state).ok_or(ErrorKind::NotFound)
            });
            files.insert(path, mark);
        }
        Snapshot {
            given: mark(&self.path),
            real,
            root,
            spins,
            top,
            gaps: found.gaps,
            files,
            read: self
                .read
                .iter()
                .map(|path| (path.clone(), mark(path)))
                .collect(),
        }
    }

    /// From now on watches the files that macros have read. The answer is how they looked then.
    pub fn follow(&mut self, files: &Files) -> Marks {
        let places = files.places();
        self.read = places.iter().map(|(place, _)| place.clone()).collect();
        let marks = places.into_iter().map(|(place, asked)| {
            // The mark comes first: a later change will be seen in the next snapshot.
            let mark = mark(&place);
            let is_same = files.is_same(&asked);
            let changed = Err(ErrorKind::Interrupted);
            (place, if is_same { mark } else { changed })
        });
        marks.collect()
    }

    /// Names of the changed files in order, `Spinfile` first.
    pub fn names(&self, changed: &Changed) -> Vec<String> {
        let given = self.real.as_ref().unwrap_or(&self.path);
        let mut places: BTreeSet<_> = changed.files.iter().collect();
        let place = (Kind::Code, given.clone());
        if changed.given {
            places.insert(&place);
        }
        let names = places.into_iter().map(|(_, path)| {
            if path == given {
                self.path.display().to_string()
            } else {
                shown_path(path, self.current.as_deref())
            }
        });
        names.collect()
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Spinfile,
    Code,
    /// It was read by a macro, or it is a part of a crate in Rust.
    Data,
}

/// What has changed.
#[derive(Debug, Default, PartialEq)]
pub struct Changed {
    /// The file given to the command.
    given: bool,
    /// The other files.
    files: BTreeSet<(Kind, PathBuf)>,
}

impl Changed {
    /// Whether only a new process will see it: a program that is running can get only code.
    pub fn needs_start(&self) -> bool {
        self.files.iter().any(|(kind, path)| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            *kind != Kind::Code || name.starts_with(".env")
        })
    }

    fn is_empty(&self) -> bool {
        !self.given && self.files.is_empty()
    }

    /// Adds the difference between snapshots. If they differ, it always adds something.
    fn add(&mut self, old: &Snapshot, new: &Snapshot) {
        // Snapshots are almost always the same, and searching by paths takes longer.
        if old == new {
            return;
        }
        self.given |= old.given != new.given || old.real != new.real;
        let same_root = old.root == new.root;
        if !same_root && old.real == new.real {
            // Both directories are above the same file. A `Spinfile` appeared or disappeared in
            // the one that is nearer to it.
            let roots = [&old.root, &new.root].into_iter().flatten();
            let nearest = roots.max_by_key(|root| root.components().count());
            let spinfile = nearest.map(|root| (Kind::Spinfile, root.join(SPINFILE)));
            self.files.extend(spinfile);
        }
        // Files of a spin come and go together with it, the edit is somewhere else.
        let is_gone = |spin: &&PathBuf| !old.spins.contains(spin) || !new.spins.contains(spin);
        let moved: Vec<&PathBuf> = old.spins.iter().chain(&new.spins).filter(is_gone).collect();
        let in_moved = |path: &Path| moved.iter().any(|spin| path.starts_with(spin));
        for path in old.files.keys().chain(new.files.keys()) {
            let (before, after) = (old.files.get(path), new.files.get(path));
            // With another root files enter and leave the project though nobody touched them.
            let only_moved =
                (!same_root || in_moved(path)) && (before.is_none() || after.is_none());
            // `given` already tells about this file.
            let is_given = [&old.real, &new.real]
                .into_iter()
                .any(|real| real.as_ref() == Some(path));
            // Another file with versions is read now, and this one is the same.
            let is_other_lock =
                old.top != new.top && path.ends_with(LOCK) && (before.is_none() || after.is_none());
            if before == after || only_moved || is_given || is_other_lock {
                continue;
            }
            let kind = if path.ends_with(SPINFILE) || path.ends_with(LOCK) {
                Kind::Spinfile
            } else if is_rust(path) {
                Kind::Data
            } else {
                Kind::Code
            };
            self.files.insert((kind, path.clone()));
        }
        // Nobody has touched other files: the folder itself is new or there is no such folder now.
        if self.is_empty() {
            let spinfiles = moved
                .iter()
                .map(|spin| (Kind::Spinfile, spin.join(SPINFILE)));
            self.files.extend(spinfiles);
        }
        // The same about folders of the members.
        if self.is_empty() && old.gaps != new.gaps {
            let root = new.top.as_ref().or(new.root.as_ref());
            let spinfile = root.map(|root| (Kind::Spinfile, root.join(SPINFILE)));
            self.files.extend(spinfile);
        }
        for (path, after) in &new.read {
            let is_code = new.files.contains_key(path) || new.real.as_ref() == Some(path);
            let before = old.read.get(path);
            if !is_code && before.is_some_and(|before| before != after) {
                self.files.insert((Kind::Data, path.clone()));
            }
        }
    }
}

/// Decides when to check a new version.
pub struct Changes {
    /// The snapshot after which the previous one was checked.
    checked: Rc<Snapshot>,
    last: Rc<Snapshot>,
    /// Everything that changed after the check, even if it was changed back later.
    changed: Changed,
}

impl Changes {
    pub fn new(first: Snapshot) -> Self {
        let first = Rc::new(first);
        Self {
            checked: Rc::clone(&first),
            last: first,
            changed: Changed::default(),
        }
    }

    /// After a check macros could have read other files. These are their marks at that moment.
    pub fn follow(&mut self, mut marks: Marks) {
        for (path, mark) in &mut marks {
            // A change during the check must not be lost.
            if let Some(known) = self.last.read.get(path) {
                *mark = known.clone();
            }
        }
        for snapshot in [&mut self.checked, &mut self.last] {
            Rc::make_mut(snapshot).read = marks.clone();
        }
    }

    /// Takes the next snapshot. There is an answer if the files no longer change after edits.
    pub fn next(&mut self, new: Snapshot) -> Option<Changed> {
        let is_quiet = *self.last == new;
        self.changed.add(&self.last, &new);
        self.last = Rc::new(new);
        if !is_quiet || self.changed.is_empty() {
            return None;
        }
        // `Spinfile` could have disappeared for a while between snapshots, and then changes of
        // other files are not visible in neighbouring snapshots.
        self.changed.add(&self.checked, &self.last);
        self.checked = Rc::clone(&self.last);
        Some(mem::take(&mut self.changed))
    }
}
