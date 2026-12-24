//! What the `dzyga run` command would read and what has changed in it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::mem;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use crate::project::{SPINFILE, current_folder, find_files, find_root, shown_path};

#[cfg(test)]
mod tests;

/// State of a file or the reason why it cannot be looked at.
type Mark = Result<State, ErrorKind>;

/// Shows that the file was saved or replaced by another one. The text itself is not read.
#[derive(Debug, PartialEq)]
struct State {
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

/// All files that `dzyga run` would read at this moment.
#[derive(Debug, PartialEq)]
pub struct Snapshot {
    /// The file given to the command.
    given: Mark,
    /// Its real path. `None` if the file has never existed yet.
    real: Option<PathBuf>,
    root: Option<PathBuf>,
    /// `Spinfile`, project files and directories that cannot be read. The paths are real.
    files: BTreeMap<PathBuf, Mark>,
}

/// What the command watches.
pub struct Watched {
    /// The file as it was written.
    path: PathBuf,
    /// The last known real path: it cannot be found out for a deleted file.
    real: Option<PathBuf>,
    current: Option<PathBuf>,
}

impl Watched {
    pub fn new(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            real: None,
            current: current_folder(path),
        }
    }

    pub fn look(&mut self) -> Snapshot {
        if let Ok(real) = fs::canonicalize(&self.path) {
            self.real = Some(real);
        }
        let real = self.real.clone();
        let root = real.as_deref().and_then(Path::parent).and_then(find_root);
        let mut files: BTreeMap<PathBuf, Mark> = BTreeMap::new();
        if let Some(root) = &root {
            let (code, problems) = find_files(root, real.as_deref());
            // The paths are already in order: collecting at once is faster than inserting one by
            // one.
            let marks = code.into_iter().map(|path| {
                let mark = mark(&path);
                (path, mark)
            });
            files = marks.collect();
            let spinfile = root.join(SPINFILE);
            let spinfile_mark = mark(&spinfile);
            files.insert(spinfile, spinfile_mark);
            for (path, error) in problems {
                files.insert(path, Err(error.kind()));
            }
        }
        Snapshot {
            given: mark(&self.path),
            real,
            root,
            files,
        }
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
        for path in old.files.keys().chain(new.files.keys()) {
            let (before, after) = (old.files.get(path), new.files.get(path));
            // With another root files enter and leave the project though nobody touched them.
            let only_moved = !same_root && (before.is_none() || after.is_none());
            // `given` already tells about this file.
            let is_given = [&old.real, &new.real]
                .into_iter()
                .any(|real| real.as_ref() == Some(path));
            if before == after || only_moved || is_given {
                continue;
            }
            let kind = if path.ends_with(SPINFILE) {
                Kind::Spinfile
            } else {
                Kind::Code
            };
            self.files.insert((kind, path.clone()));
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
