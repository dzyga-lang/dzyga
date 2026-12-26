//! The file given to the command and the project it belongs to.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Component, Path, PathBuf};

use dzyga_macro::{Expander, Files};
use dzyga_syntax::{Error, SourceFile, Sources, Span, Tree};

use crate::rust::CrateFolder;
use members::{Together, all_projects};
use spins::{Found, find_spins};

pub mod members;
pub mod patches;
pub mod spins;
#[cfg(test)]
pub mod tests;

/// The file in the project root.
pub const SPINFILE: &str = "Spinfile";
/// Exact versions of the spins from git, near it.
pub const LOCK: &str = "Spinfile.lock";

/// The texts the command works with.
pub struct Project {
    /// `Spinfile`, if there is one, comes first, then the ones of its spins, then the code files in
    /// order. The code of a spin is before the code of everybody who needs it.
    pub sources: Sources,
    /// Number of the first code file. Zero if there is no project: `Spinfile` comes before code.
    /// The code of spins is code too, `SourceFile::spin` tells about it.
    pub code: usize,
    /// Files for macros.
    pub files: Files,
    /// Where its `.env` files are. `None` if there is no such place, like for `/dev/stdin`.
    pub folder: Option<PathBuf>,
    /// The folders of the spins by their numbers.
    pub spins: Vec<PathBuf>,
    /// The crates in Rust that `Spinfile`s name.
    pub crates: Vec<CrateFolder>,
    /// Names after `except:` that only another project of the repository can have.
    pub unknown: Vec<(String, Span)>,
}

/// The number of the file whose tests and commands are needed, and more often the texts of files
/// themselves without what macros have added after them.
fn is_written(file: &&SourceFile) -> bool {
    file.expansion.is_none()
}

/// Why the project of an editor cannot be checked.
#[derive(Debug)]
pub enum Wrong {
    /// The file or the folder could not be read.
    File(PathBuf, String),
    Spinfile(Vec<Error>),
}

/// The file given to the command. It has already been read.
struct Given<'a> {
    /// The name as it was written.
    name: String,
    /// The real path.
    real: &'a Path,
    text: String,
}

impl Project {
    /// Reads the file and its whole project. The second value is the number of the file among the
    /// code files. Reports a problem itself.
    pub fn read(path: &Path) -> Result<(Self, usize), ()> {
        let name = path.display().to_string();
        let text = read_text(path, &name)?;
        // A pipe like `/dev/stdin` may have no real path, and then it has no project either.
        let real = fs::canonicalize(path).ok();
        if let Some(real) = &real
            && let Some(root) = real.parent().and_then(find_root)
        {
            let current = current_folder(path);
            let given = Given { name, real, text };
            return Self::read_files(&root, current.as_deref(), Some(given));
        }
        let folder = real.as_deref().and_then(Path::parent);
        let project = Self {
            sources: Sources::one(name, text),
            code: 0,
            files: folder.map(Files::new).unwrap_or_default(),
            folder: folder.map(PathBuf::from),
            spins: Vec::new(),
            crates: Vec::new(),
            unknown: Vec::new(),
        };
        Ok((project, 0))
    }

    /// Reads the whole project with this root. Files are named by the path from the current
    /// directory. Reports a problem itself.
    pub fn read_all(root: &Path) -> Result<Self, ()> {
        let current = fs::canonicalize(".").ok();
        let (project, _) = Self::read_files(root, current.as_deref(), None)?;
        Ok(project)
    }

    fn read_files(
        root: &Path,
        current: Option<&Path>,
        mut given: Option<Given>,
    ) -> Result<(Self, usize), ()> {
        let shown = |path: &Path| shown_path(path, current);
        let found = find_good_spins(root, &shown, &mut |path| fs::read_to_string(path))?;
        let mut sources = found.sources.clone();
        let main = given.as_ref().map(|given| given.real);
        let mut all_read = true;
        let mut files: Vec<(Option<usize>, PathBuf)> = Vec::new();
        for (spin, folder) in all_folders(&found.folders, root) {
            let (own, problems) = find_files(folder, main.filter(|_| spin.is_none()));
            files.extend(own.into_iter().map(|path| (spin, path)));
            for (path, error) in &problems {
                cannot_read(&shown(path), error);
                all_read = false;
            }
        }
        let code = sources.files().len();
        let mut main = 0;
        for (spin, path) in &files {
            // Not read a second time: the file could have been changed.
            if let Some(given) = given.take_if(|given| given.real == path) {
                main = sources.files().len() - code;
                sources.add_of(*spin, given.name, given.text);
                continue;
            }
            let name = shown(path);
            match read_text(path, &name) {
                Ok(text) => sources.add_of(*spin, name, text),
                Err(()) => all_read = false,
            }
        }
        let place = found.place(root, code);
        let read = &mut |path: &Path| fs::read_to_string(path);
        for (path, error) in patches::prepare(&mut sources, &place, &shown, read) {
            cannot_read(&shown(&path), &error);
            all_read = false;
        }
        if !all_read {
            return Err(());
        }
        let project = Self {
            sources,
            code,
            files: Files::new(root).with_spins(found.folders.clone()),
            folder: Some(root.to_path_buf()),
            spins: found.folders,
            crates: found.crates,
            unknown: found.unknown,
        };
        Ok((project, main))
    }

    /// The same for an editor: files from `open` are taken from there and not from the disk, and
    /// new ones are added. Files that the program does not have can be there too. Without a root the first of them is the whole program. Files are named by
    /// their full paths. Nothing is printed: the second value is what is wrong with files that could
    /// not be read and with `Spinfile`.
    pub fn read_open(root: Option<&Path>, open: &BTreeMap<PathBuf, String>) -> (Self, Vec<Wrong>) {
        let mut sources = Sources::default();
        let mut wrong = Vec::new();
        let Some(root) = root else {
            let (path, text) = open.first_key_value().expect("there is an open file");
            sources.add(path.display().to_string(), text.as_str());
            let project = Self {
                sources,
                code: 0,
                files: path.parent().map(Files::new).unwrap_or_default(),
                folder: path.parent().map(PathBuf::from),
                spins: Vec::new(),
                crates: Vec::new(),
                unknown: Vec::new(),
            };
            return (project, wrong);
        };
        let read = |path: &Path| {
            let is_link = fs::symlink_metadata(path).is_ok_and(|data| data.is_symlink());
            let real = is_link.then(|| fs::canonicalize(path).ok()).flatten();
            match open.get(real.as_deref().unwrap_or(path)) {
                Some(text) => Ok(text.clone()),
                None => fs::read_to_string(path),
            }
        };
        let full = |path: &Path| path.display().to_string();
        let found = find_spins(root, &full, &mut |path| read(path));
        sources = found.sources.clone();
        let unread = |(path, error): (PathBuf, io::Error)| Wrong::File(path, reason(&error));
        wrong.extend(
            found
                .unread
                .iter()
                .map(|(path, error)| Wrong::File(path.clone(), reason(error))),
        );
        let code = sources.files().len();
        for (spin, folder) in all_folders(&found.folders, root) {
            let (mut files, problems) = find_files(folder, None);
            wrong.extend(problems.into_iter().map(unread));
            let known = files.iter().cloned();
            let known: HashSet<PathBuf> = known
                .map(|path| fs::canonicalize(&path).unwrap_or(path))
                .collect();
            let new = open.keys().filter(|path| {
                let is_code = path.file_name().is_some_and(|name| name != SPINFILE);
                let own = path.parent().and_then(find_root);
                is_code && !known.contains(*path) && own.as_deref() == Some(folder)
            });
            files.extend(new.cloned());
            files.sort();
            for path in files {
                let text = read(&path).unwrap_or_else(|error| {
                    wrong.push(unread((path.clone(), error)));
                    String::new()
                });
                sources.add_of(spin, full(&path), text);
            }
        }
        let place = found.place(root, code);
        let problems = patches::prepare(&mut sources, &place, &full, &mut |path| read(path));
        wrong.extend(problems.into_iter().map(unread));
        if !found.errors.is_empty() {
            wrong.push(Wrong::Spinfile(found.errors));
        }
        let project = Self {
            sources,
            code,
            files: Files::new(root).with_spins(found.folders.clone()),
            folder: Some(root.to_path_buf()),
            spins: found.folders,
            crates: found.crates,
            unknown: found.unknown,
        };
        (project, wrong)
    }

    /// Code files in order.
    pub fn code(&self) -> impl Iterator<Item = &SourceFile> {
        self.sources.files()[self.code..].iter().filter(is_written)
    }

    /// `Spinfile` and the code files as they are on the disk, without expanded macros.
    pub fn written(&self) -> Vec<&SourceFile> {
        self.sources.files().iter().filter(is_written).collect()
    }

    /// Whether the program is in a project, even if the project has only one file.
    pub fn is_real(&self) -> bool {
        self.code > 0
    }

    /// Parses all code files and expands macros in them. Shows errors from all of them at once.
    /// Call it once: expanded files are added to `sources`. `dbg` in macros writes to `log`.
    pub fn parse(&mut self, log: &mut dyn Write) -> Result<Vec<Tree>, Vec<Error>> {
        Ok(self.open(log)?.0)
    }

    /// The same, and the macros.
    pub fn open(&mut self, log: &mut dyn Write) -> Result<(Vec<Tree>, Expander), Vec<Error>> {
        let env = &mut dzyga_macro::Env {
            log,
            files: &self.files,
        };
        dzyga_macro::open_files(&mut self.sources, self.code, env)
    }

    /// The same for a command that only reads: files with errors do not hide the others.
    pub fn open_good(&mut self, log: &mut dyn Write) -> (Vec<Tree>, Expander, Vec<Error>) {
        let env = &mut dzyga_macro::Env {
            log,
            files: &self.files,
        };
        dzyga_macro::open_good(&mut self.sources, self.code, env)
    }

    /// Shows errors found before the start of the program.
    pub fn show(&self, errors: Vec<Error>) {
        show(&self.sources, self.sources.explain_all(errors));
    }

    /// Shows why the program stopped.
    pub fn show_stop(&self, error: Error) {
        show(&self.sources, vec![error]);
    }
}

/// Reads the project with this root and all members of its repository, and gives them to `work`
/// together with their folders. Goes on after a failure. Reports what is wrong with all of them
/// together.
pub fn read_each(
    root: &Path,
    mut work: impl FnMut(&Path, Result<Project, ()>) -> Result<(), ()>,
) -> Result<(), ()> {
    let projects = all_projects(root);
    if let [root] = &projects[..] {
        return work(root, Project::read_all(root));
    }
    show_once();
    let current = current();
    let shown = |path: &Path| shown_path(path, current.as_deref());
    let mut together = Together::default();
    let mut result = Ok(());
    let mut first = None;
    let mut is_whole = true;
    for folder in &projects {
        let mut project = Project::read_all(folder);
        if let Ok(read) = &project {
            let errors = together.add(&read.sources, &read.spins, &read.unknown, &shown);
            together.add_patches(&read.sources, read.code);
            first.get_or_insert_with(|| read.sources.clone());
            if !errors.is_empty() {
                show(&read.sources, errors);
                project = Err(());
            }
        }
        is_whole &= project.is_ok();
        result = work(folder, project).and(result);
    }
    let errors = together.end();
    if let Some(sources) = first.filter(|_| is_whole && !errors.is_empty()) {
        show(&sources, errors);
        return Err(());
    }
    result
}

/// The same as `find_spins`, but reports problems itself.
pub fn find_good_spins(
    root: &Path,
    shown: &dyn Fn(&Path) -> String,
    read: &mut dyn FnMut(&Path) -> io::Result<String>,
) -> Result<Found, ()> {
    let found = find_spins(root, shown, read);
    for (path, error) in &found.unread {
        cannot_read(&shown(path), error);
    }
    show(&found.sources, found.errors.clone());
    if !found.unread.is_empty() || !found.errors.is_empty() {
        return Err(());
    }
    Ok(found)
}

pub fn show(sources: &Sources, errors: Vec<Error>) {
    for error in errors {
        tell(&error.render(sources));
    }
}

thread_local! {
    /// What `tell` has shown, if it must not repeat anything.
    static SHOWN: RefCell<Option<HashSet<String>>> = const { RefCell::new(None) };
}

/// From now on this command shows the same problem once, though several projects have it.
pub fn show_once() {
    SHOWN.set(Some(HashSet::new()));
}

/// Shows a problem.
fn tell(text: &str) {
    let is_new = SHOWN.with_borrow_mut(|shown| {
        let shown = shown.as_mut();
        shown.is_none_or(|shown| shown.insert(text.to_string()))
    });
    if is_new {
        eprintln!("{text}");
    }
}

/// Folders with code in the order of the files: spins with their numbers, then the project.
fn all_folders<'a>(
    spins: &'a [PathBuf],
    root: &'a Path,
) -> impl Iterator<Item = (Option<usize>, &'a Path)> {
    let spins = spins.iter().enumerate();
    let spins = spins.map(|(number, folder)| (Some(number), &**folder));
    spins.chain([(None, root)])
}

pub fn read_text(path: &Path, name: &str) -> Result<String, ()> {
    fs::read_to_string(path).map_err(|error| cannot_read(name, &error))
}

/// Whether the file can be read again and again. Does not read it: reading a pipe might never end.
/// Reports a problem itself.
pub fn check_can_reread(path: &Path) -> Result<(), ()> {
    let check = || {
        let data = fs::metadata(path)?;
        if data.is_dir() {
            return Err(ErrorKind::IsADirectory.into());
        }
        // A file given as input looks like a regular one, but the second time it is already empty.
        let real = fs::canonicalize(path).unwrap_or_default();
        let is_input = [path, &real]
            .iter()
            .any(|path| path.starts_with("/dev/stdin") || path.starts_with("/dev/fd"));
        if !data.is_file() || is_input {
            return Err(io::Error::other(
                "it is not a regular file, it cannot be watched",
            ));
        }
        fs::File::open(path).map(|_| ())
    };
    check().map_err(|error| cannot_read(&path.display().to_string(), &error))
}

pub fn cannot_read(name: &str, error: &io::Error) {
    tell(&format!(
        "dzyga: could not read `{name}`: {}",
        reason(error)
    ));
}

fn reason(error: &io::Error) -> String {
    match error.kind() {
        ErrorKind::NotFound => "no such file".to_string(),
        ErrorKind::PermissionDenied => "access denied".to_string(),
        ErrorKind::IsADirectory => "it is a directory".to_string(),
        ErrorKind::InvalidData => "it is not UTF-8 text".to_string(),
        _ => error.to_string(),
    }
}

/// The directory from which project files are named. `None` if the file was given by a full path.
pub fn current_folder(given: &Path) -> Option<PathBuf> {
    if given.is_absolute() {
        return None;
    }
    fs::canonicalize(".").ok()
}

/// The real path of the current directory.
pub fn current() -> Option<PathBuf> {
    fs::canonicalize(".").ok()
}

/// Root of the project that contains the current directory.
pub fn current_root() -> Option<PathBuf> {
    find_root(&fs::canonicalize(".").ok()?)
}

/// The nearest directory with a `Spinfile`: this one or above. The path to it must be real.
pub fn find_root(folder: &Path) -> Option<PathBuf> {
    let mut folders = folder.ancestors();
    folders.find(|folder| is_root(folder)).map(PathBuf::from)
}

/// A directory named `Spinfile` does not count, just like a `Gemfile` directory in Bundler.
fn is_root(folder: &Path) -> bool {
    folder.join(SPINFILE).is_file()
}

/// Project files in order and what could not be read. The root and `main` are real paths. `main`
/// is always included.
pub fn find_files(root: &Path, main: Option<&Path>) -> (Vec<PathBuf>, Vec<(PathBuf, io::Error)>) {
    let mut found = Walked::default();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        if let Err(error) = found.look(&folder, &mut folders) {
            found.problems.push((folder, error));
        }
    }

    let mut files = found.files;
    if let Some(main) = main
        && !files.iter().any(|file| file == main)
    {
        files.push(main.to_path_buf());
    }
    // Each file is taken once: under its own name, or by the first link if that name is not here.
    // Without links nothing is compared: `--watch` walks the project several times a second.
    if !found.links.is_empty() {
        let mut known: HashSet<PathBuf> = files.iter().cloned().collect();
        found.links.sort();
        for link in found.links {
            // Reading the file will report a link to nowhere.
            let real = fs::canonicalize(&link).unwrap_or_else(|_| link.clone());
            if known.insert(real) {
                files.push(link);
            }
        }
    }
    // Paths are compared part by part, and parts byte by byte.
    files.sort();
    found.problems.sort_by(|(a, _), (b, _)| a.cmp(b));
    (files, found.problems)
}

#[derive(Default)]
struct Walked {
    files: Vec<PathBuf>,
    /// Links to files.
    links: Vec<PathBuf>,
    problems: Vec<(PathBuf, io::Error)>,
}

impl Walked {
    /// Looks through one directory. Nested ones that are also in the project go to `folders`.
    fn look(&mut self, folder: &Path, folders: &mut Vec<PathBuf>) -> io::Result<()> {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            if entry.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let path = entry.path();
            // `cargo` puts there what it builds, it can be thousands of files.
            if entry.file_name() == "target" && folder.join("Cargo.toml").is_file() {
                continue;
            }
            let kind = entry.file_type()?;
            let is_code = path.extension() == Some(OsStr::new("dzg"));
            if kind.is_dir() {
                if !is_root(&path) {
                    folders.push(path);
                }
            } else if kind.is_file() && is_code {
                self.files.push(path);
            } else if kind.is_symlink() && is_code {
                // Pipes and other things that are not files are not read: that might never end.
                if fs::metadata(&path).is_ok_and(|target| !target.is_file()) {
                    continue;
                }
                self.links.push(path);
            }
        }
        Ok(())
    }
}

/// What to call a project file: the path from the current directory, or the full path without
/// one. Both paths are real.
pub fn shown_path(path: &Path, current: Option<&Path>) -> String {
    let Some(current) = current else {
        return path.display().to_string();
    };
    let same = path.components().zip(current.components());
    let same = same.take_while(|(a, b)| a == b).count();
    // On Windows the file may be on another disk.
    if same == 0 {
        return path.display().to_string();
    }
    let up = current
        .components()
        .skip(same)
        .map(|_| Component::ParentDir);
    let shown: PathBuf = up.chain(path.components().skip(same)).collect();
    if shown.as_os_str().is_empty() {
        return ".".to_string();
    }
    shown.display().to_string()
}
