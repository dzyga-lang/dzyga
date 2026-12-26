//! Spins that a project takes from other folders and from git. Those from git are already in the
//! cache: only `dzyga install` and `dzyga add` download them.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use dzyga_spins::{Cache, Lock};
use dzyga_syntax::{
    Error, Needed, Origin, RustFolder, Sources, Span, Spin, Spinfile, module_of, parse_spinfile,
    parse_spinfile_at,
};

use super::members::{find_folders, find_top, inside, no_spin};
use super::{LOCK, SPINFILE, is_root};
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
    /// The root of the repository if the project is its member.
    pub top: Option<PathBuf>,
    /// What is wrong with `members`: new folders can put it right.
    pub gaps: Vec<String>,
    /// Names after `except:` that this program does not have, if another one of the repository can
    /// have them.
    pub unknown: Vec<(String, Span)>,
    /// There are several projects in the repository.
    pub is_shared: bool,
}

/// Reads `Spinfile` of the project with this root and of all its spins. `shown` gives names to
/// files.
pub fn find_spins(
    root: &Path,
    shown: &dyn Fn(&Path) -> String,
    read: &mut dyn FnMut(&Path) -> io::Result<String>,
) -> Found {
    let top = find_top(root, None, read);
    let mut search = Search {
        found: Found::default(),
        shown,
        read,
        root: top.as_deref().unwrap_or(root),
        environments: Vec::new(),
        forced: Vec::new(),
        cache: Cache::find(),
        lock: None,
        known: Vec::new(),
        around: vec![Known {
            folder: root.to_path_buf(),
            name: String::new(),
            number: None,
        }],
    };
    // Its `Spinfile` is the first of the files.
    let (own, _) = search.open(root);
    let common = top.as_ref().map(|top| {
        search.not_here(&own, top);
        search.open(top).0
    });
    // What is said for the whole repository.
    let common = common.as_ref().unwrap_or(&own);
    search.members(common);
    search.environments.clone_from(&common.environments);
    let forced = common.spins.iter().filter(|spin| spin.is_forced);
    search.forced = forced.cloned().collect();
    let uses = search.uses(root, &own);
    search.rust(None, root, &own);
    let Search { mut found, .. } = search;
    if let Some(except) = &common.no_dynamic {
        // Without all spins it is not known which names are wrong.
        let is_whole = found.errors.is_empty() && found.unread.is_empty();
        let spins = &found.sources.spins;
        let unknown = except
            .iter()
            .filter(|(name, _)| is_whole && !spins.iter().any(|spin| spin.name == *name));
        let unknown = unknown.cloned();
        if common.members.is_some() {
            found.unknown = unknown.collect();
        } else {
            let errors = unknown.map(|(name, span)| no_spin(&name, span));
            found.errors.extend(errors);
        }
        let is_banned =
            |number: &usize| except.iter().all(|(name, _)| *name != spins[*number].name);
        found.sources.no_dynamic = (0..spins.len()).filter(is_banned).collect();
    }
    found.sources.environments.clone_from(&common.environments);
    found.sources.uses = uses;
    found.top.clone_from(&top);
    found.is_shared = common.members.is_some();
    found.errors.sort_by_key(|error| error.span.start);
    // A forced spin is looked for in place of several others.
    found.errors.dedup();
    found
}

#[derive(Clone)]
struct Known {
    folder: PathBuf,
    name: String,
    /// `None` until everything that the spin needs is found.
    number: Option<usize>,
}

/// What is known about `Spinfile.lock`.
enum Locks {
    Good(Lock),
    /// There is no such file.
    Missing,
    /// It is already in `Found::unread`.
    Broken,
}

/// The place of an error and its text. `None` if it is already known.
type Wrong = Option<(Span, String)>;

struct Search<'a> {
    found: Found,
    shown: &'a dyn Fn(&Path) -> String,
    read: &'a mut dyn FnMut(&Path) -> io::Result<String>,
    /// The one of the repository if the project is a member.
    root: &'a Path,
    /// The ones that the members have too.
    environments: Vec<String>,
    /// Commands of the project with `force: true`: they stand instead of the same ones of spins.
    forced: Vec<Needed>,
    /// Or why there is no cache.
    cache: Result<Cache, String>,
    /// `None` until a spin from git is needed.
    lock: Option<Locks>,
    /// Every spin that some `Spinfile` has named.
    known: Vec<Known>,
    /// The project and the spins that lead to this place.
    around: Vec<Known>,
}

impl Search<'_> {
    /// Reads `Spinfile` in this folder. The answer is also its number among the files.
    fn open(&mut self, folder: &Path) -> (Spinfile, usize) {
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
        (spinfile, file)
    }

    /// The numbers of the spins that the `Spinfile` in this folder needs.
    fn uses(&mut self, folder: &Path, spinfile: &Spinfile) -> Vec<usize> {
        let mut uses = Vec::new();
        for needed in &spinfile.spins {
            let forced = self.forced.iter().find(|spin| spin.name == needed.name);
            let found = match forced.cloned() {
                Some(forced) => self.spin(self.root, &forced),
                None => self.spin(folder, needed),
            };
            match found {
                Ok(number) => uses.push(number),
                Err(Some((span, message))) => self.found.errors.push(Error { span, message }),
                Err(None) => {}
            }
        }
        uses
    }

    /// A member cannot have commands about the whole repository.
    fn not_here(&mut self, spinfile: &Spinfile, top: &Path) {
        let place = (self.shown)(&top.join(SPINFILE));
        for (command, span) in &spinfile.for_root {
            let message = format!(
                "`{command}` is for the whole repository, only its root can have it: `{place}`"
            );
            self.found.errors.push(Error {
                span: *span,
                message,
            });
        }
    }

    /// Checks the members of the repository.
    fn members(&mut self, common: &Spinfile) {
        let Some(members) = &common.members else {
            return;
        };
        if let Some(top) = find_top(self.root, None, self.read) {
            let message = format!(
                "`{}` is a member of another repository, it cannot have own `members`: `{}`",
                inside(&top, self.root),
                (self.shown)(&top.join(SPINFILE))
            );
            let span = members.span;
            self.found.errors.push(Error { span, message });
        }
        let (_, errors) = find_folders(self.root, members, self.read);
        let gaps = errors.iter().map(|error| error.message.clone());
        self.found.gaps = gaps.collect();
        self.found.errors.extend(errors);
    }

    /// The folder that the command asks for.
    fn folder(&mut self, user: &Path, needed: &Needed) -> Result<PathBuf, Wrong> {
        let Needed {
            name,
            from,
            from_span,
            ..
        } = needed;
        let address = match from {
            Origin::Path(path) => {
                let folder = fs::canonicalize(user.join(path)).ok();
                let Some(folder) = folder.filter(|folder| folder.is_dir()) else {
                    return Err(Some((*from_span, format!("there is no folder `{path}`"))));
                };
                // Other people have written this path.
                let owner = self.cache.as_ref().ok().and_then(|cache| cache.owner(user));
                if owner.is_some_and(|owner| !folder.starts_with(owner)) {
                    let message = format!(
                        "folder `{path}` is outside of the spin, and a spin from git can only take \
                         folders from itself"
                    );
                    return Err(Some((*from_span, message)));
                }
                return Ok(folder);
            }
            Origin::Git(address) => address,
        };
        let lock = match self.lock.take() {
            Some(lock) => lock,
            None => self.read_lock(),
        };
        let lock = self.lock.insert(lock);
        let fail =
            |span, message: String| Err(Some((span, format!("{message}: run `dzyga install`"))));
        let spin = match lock {
            Locks::Broken => return Err(None),
            Locks::Missing => {
                let message = format!("spin `{name}` is not installed, there is no `{LOCK}`");
                return fail(needed.name_span, message);
            }
            Locks::Good(lock) => lock.get(name),
        };
        let Some(spin) = spin else {
            let message = format!("spin `{name}` is not in `{LOCK}`");
            return fail(needed.name_span, message);
        };
        if !spin.suits(needed) {
            if !dzyga_syntax::is_same_address(address, &spin.address) {
                let message = format!("`{LOCK}` has `{name}` from {}", spin.address);
                return fail(*from_span, message);
            }
            let (span, wanted) = match &needed.version {
                Some((wanted, span)) => (*span, format!(", and here is `{wanted}`")),
                None => (needed.name_span, String::new()),
            };
            let message = format!("`{LOCK}` has `{name}` {}{wanted}", spin.version);
            return fail(span, message);
        }
        let cache = match &self.cache {
            Ok(cache) => cache,
            Err(problem) => return Err(Some((needed.name_span, problem.clone()))),
        };
        match cache.get(spin) {
            Some(folder) => Ok(folder),
            None => {
                let message = format!("spin `{name}` {} is not downloaded", spin.version);
                fail(needed.name_span, message)
            }
        }
    }

    fn read_lock(&mut self) -> Locks {
        let path = self.root.join(LOCK);
        let error = match (self.read)(&path) {
            Ok(text) => match Lock::parse(&text) {
                Ok(lock) => return Locks::Good(lock),
                Err(problem) => io::Error::other(problem),
            },
            Err(error) if error.kind() == ErrorKind::NotFound => return Locks::Missing,
            Err(error) => error,
        };
        self.found.unread.push((path, error));
        Locks::Broken
    }

    /// Finds the crate of this `Spinfile`.
    fn rust(&mut self, spin: Option<usize>, root: &Path, spinfile: &Spinfile) {
        let Some(RustFolder { path, span }) = &spinfile.rust else {
            return;
        };
        let owner = self.cache.as_ref().ok().and_then(|cache| cache.owner(root));
        if owner.is_some() {
            self.found.errors.push(Error {
                span: *span,
                message: dzyga_spins::NO_RUST.to_string(),
            });
            return;
        }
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
    fn spin(&mut self, user: &Path, needed: &Needed) -> Result<usize, Wrong> {
        let Needed {
            name,
            name_span,
            from,
            from_span,
            ..
        } = needed;
        let folder = self.folder(user, needed)?;
        let path = match from {
            Origin::Path(path) => path,
            Origin::Git(address) => address,
        };
        if let Some(first) = self.around.iter().position(|one| one.folder == folder) {
            let way = self.around[first + 1..].iter().map(|one| &*one.name);
            let way = [&**name].into_iter().chain(way).chain([&**name]);
            let way: Vec<String> = way.map(|name| format!("`{name}`")).collect();
            let message = format!("spins need each other in a circle: {}", way.join(" → "));
            return Err(Some((*from_span, message)));
        }
        if let Some(known) = self.known.iter().find(|known| known.folder == folder) {
            if known.name != *name {
                let message = format!(
                    "folder `{path}` is already spin `{}`, use the same name here",
                    known.name
                );
                return Err(Some((*name_span, message)));
            }
            return Ok(known.number.expect("it is not around, so it is ready"));
        }
        if let Some(known) = self.known.iter().find(|known| known.name == *name) {
            let (one, other) = ((self.shown)(&known.folder), (self.shown)(&folder));
            let message = format!(
                "a program can have only one spin `{name}`, and here are two: `{one}` and \
                 `{other}`. `force: true` in the `Spinfile` of the project chooses one of them"
            );
            return Err(Some((*name_span, message)));
        }
        if !is_root(&folder) {
            let message = format!("folder `{path}` is not a spin: it has no `Spinfile`");
            return Err(Some((*from_span, message)));
        }
        let known = Known {
            folder: folder.clone(),
            name: name.clone(),
            number: None,
        };
        let place = self.known.len();
        self.known.push(known.clone());
        self.around.push(known);
        let (mut spinfile, file) = self.open(&folder);
        // A downloaded spin does not know what is above it.
        let owner = self
            .cache
            .as_ref()
            .ok()
            .and_then(|cache| cache.owner(&folder));
        if let Some(top) = find_top(&folder, owner.as_deref(), self.read) {
            self.not_here(&spinfile, &top);
            spinfile.environments = if top == self.root {
                self.environments.clone()
            } else {
                let text = (self.read)(&top.join(SPINFILE)).unwrap_or_default();
                parse_spinfile(&text).unwrap_or_default().environments
            };
        }
        let uses = self.uses(&folder, &spinfile);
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
            version: None,
        });
        self.found.sources.set_spin(file, number);
        self.known[place].number = Some(number);
        Ok(number)
    }
}
