//! Spins that a project takes from other folders.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use dzyga_syntax::{
    Error, Needed, RustFolder, Sources, Span, Spin, Spinfile, module_of, parse_spinfile_at,
};

use super::{SPINFILE, is_root};
use crate::rust::{CrateFolder, find_crate};

/// What all `Spinfile`s of a program say.
#[derive(Default)]
pub struct Found {
    /// Only the texts of `Spinfile`s, the one of the project is the first. A text that could not be
    /// read is empty.
    pub sources: Sources,
    /// Folders of the spins by their numbers. The paths are real.
    pub folders: Vec<PathBuf>,
    /// The crates in Rust of the project and of the spins.
    pub crates: Vec<CrateFolder>,
    /// What is wrong in `Spinfile`s, in their order.
    pub errors: Vec<Error>,
    pub unread: Vec<(PathBuf, io::Error)>,
}

/// Reads `Spinfile` of the project with this root and of all its spins. `shown` gives names to
/// files.
pub fn find_spins(
    root: &Path,
    shown: &dyn Fn(&Path) -> String,
    read: &mut dyn FnMut(&Path) -> io::Result<String>,
) -> Found {
    let mut search = Search {
        found: Found::default(),
        shown,
        read,
        known: Vec::new(),
        around: vec![Known {
            folder: root.to_path_buf(),
            name: String::new(),
            number: None,
        }],
    };
    let (spinfile, uses, _) = search.look(root);
    search.rust(None, root, &spinfile);
    let Search { mut found, .. } = search;
    found.sources.environments = spinfile.environments;
    found.sources.uses = uses;
    found.errors.sort_by_key(|error| error.span.start);
    found
}

#[derive(Clone)]
struct Known {
    folder: PathBuf,
    name: String,
    /// `None` until everything that the spin needs is found.
    number: Option<usize>,
}

struct Search<'a> {
    found: Found,
    shown: &'a dyn Fn(&Path) -> String,
    read: &'a mut dyn FnMut(&Path) -> io::Result<String>,
    /// Every spin that some `Spinfile` has named.
    known: Vec<Known>,
    /// The project and the spins that lead to this place.
    around: Vec<Known>,
}

impl Search<'_> {
    /// Reads `Spinfile` in this folder. The answer is also the numbers of the spins it needs and its
    /// own number among the files.
    fn look(&mut self, folder: &Path) -> (Spinfile, Vec<usize>, usize) {
        let path = folder.join(SPINFILE);
        let text = (self.read)(&path).unwrap_or_else(|error| {
            self.found.unread.push((path.clone(), error));
            String::new()
        });
        let file = self.found.sources.files().len();
        let parsed = parse_spinfile_at(&text, self.found.sources.next_start());
        self.found.sources.add((self.shown)(&path), text);
        let spinfile = parsed.unwrap_or_else(|errors| {
            self.found.errors.extend(errors);
            Spinfile::default()
        });
        let mut uses = Vec::new();
        for needed in &spinfile.spins {
            match self.spin(folder, needed) {
                Ok(number) => uses.push(number),
                Err((span, message)) => self.found.errors.push(Error { span, message }),
            }
        }
        (spinfile, uses, file)
    }

    /// Finds the crate of this `Spinfile`.
    fn rust(&mut self, spin: Option<usize>, root: &Path, spinfile: &Spinfile) {
        let Some(RustFolder { path, span }) = &spinfile.rust else {
            return;
        };
        match find_crate(root, path) {
            Ok(folder) => self.found.crates.push(CrateFolder {
                spin,
                root: fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf()),
                folder,
                place: *span,
            }),
            Err(message) => self.found.errors.push(Error {
                span: *span,
                message,
            }),
        }
    }

    /// The number of the spin from the `Spinfile` in the folder `user`.
    fn spin(&mut self, user: &Path, needed: &Needed) -> Result<usize, (Span, String)> {
        let Needed {
            name,
            name_span,
            path,
            path_span,
        } = needed;
        let folder = fs::canonicalize(user.join(path)).ok();
        let Some(folder) = folder.filter(|folder| folder.is_dir()) else {
            return Err((*path_span, format!("there is no folder `{path}`")));
        };
        if let Some(first) = self.around.iter().position(|one| one.folder == folder) {
            let way = self.around[first + 1..].iter().map(|one| &*one.name);
            let way = [&**name].into_iter().chain(way).chain([&**name]);
            let way: Vec<String> = way.map(|name| format!("`{name}`")).collect();
            let message = format!("spins need each other in a circle: {}", way.join(" → "));
            return Err((*path_span, message));
        }
        if let Some(known) = self.known.iter().find(|known| known.folder == folder) {
            if known.name != *name {
                let message = format!(
                    "folder `{path}` is already spin `{}`, use the same name here",
                    known.name
                );
                return Err((*name_span, message));
            }
            return Ok(known.number.expect("it is not around, so it is ready"));
        }
        if let Some(known) = self.known.iter().find(|known| known.name == *name) {
            let (one, other) = ((self.shown)(&known.folder), (self.shown)(&folder));
            let message = format!(
                "a program can have only one spin `{name}`, and here are two: `{one}` and `{other}`"
            );
            return Err((*name_span, message));
        }
        if !is_root(&folder) {
            let message = format!("folder `{path}` is not a spin: it has no `Spinfile`");
            return Err((*path_span, message));
        }
        let known = Known {
            folder: folder.clone(),
            name: name.clone(),
            number: None,
        };
        let place = self.known.len();
        self.known.push(known.clone());
        self.around.push(known);
        let (spinfile, uses, file) = self.look(&folder);
        self.around.pop();
        let number = self.found.folders.len();
        self.rust(Some(number), &folder, &spinfile);
        self.found.folders.push(folder);
        self.found.sources.spins.push(Spin {
            name: name.clone(),
            module: module_of(name),
            place: *name_span,
            environments: spinfile.environments,
            uses,
        });
        self.found.sources.set_spin(file, number);
        self.known[place].number = Some(number);
        Ok(number)
    }
}
