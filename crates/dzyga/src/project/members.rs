//! Projects of one repository: `members "apps/*"` in the `Spinfile` of its root names the others.
//! They have one `Spinfile.lock` and one version of every spin.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use dzyga_syntax::{Error, MemberPath, Members, Sources, Span, find_members, parse_spinfile};

use super::{SPINFILE, is_root};

/// Gives the text of a file.
pub type Read<'a> = &'a mut dyn FnMut(&Path) -> io::Result<String>;

/// The root of the repository that this project is a member of. Both paths are real. Folders above
/// `limit` are not looked at.
pub fn find_top(project: &Path, limit: Option<&Path>, read: Read) -> Option<PathBuf> {
    let above = project.ancestors().skip(1);
    let mut above = above.take_while(|folder| limit.is_none_or(|limit| folder.starts_with(limit)));
    let top = above.find(|folder| names(folder, project, read));
    top.map(PathBuf::from)
}

/// Whether `Spinfile` in the folder says that the project is its member. A command with a mistake
/// can mean any project below.
fn names(folder: &Path, project: &Path, read: Read) -> bool {
    if !is_root(folder) {
        return false;
    }
    // A `Spinfile` that cannot be read is nothing for the projects below: they have their own.
    let Ok(text) = read(&folder.join(SPINFILE)) else {
        return false;
    };
    match find_members(&text) {
        None => false,
        Some(Err(_)) => true,
        Some(Ok(members)) => {
            let inside = project.strip_prefix(folder).unwrap_or(Path::new(""));
            let parts: Option<Vec<&str>> = inside.iter().map(|part| part.to_str()).collect();
            parts.is_some_and(|parts| members.paths.iter().any(|path| path.has(&parts)))
        }
    }
}

/// Folders of the members in the order of their paths, and what is wrong with the command. The
/// root is a real path, so are the others.
pub fn find_folders(root: &Path, members: &Members, read: Read) -> (Vec<PathBuf>, Vec<Error>) {
    let mut found = BTreeSet::new();
    let mut errors = Vec::new();
    let mut links: Vec<(PathBuf, Span)> = Vec::new();
    for path in &members.paths {
        let fail = |message| Error {
            span: path.span,
            message,
        };
        let folders = match look(root, path) {
            Ok(folders) => folders,
            Err(problem) => {
                errors.push(fail(problem));
                continue;
            }
        };
        for folder in folders {
            let real = fs::canonicalize(&folder);
            if real.is_ok_and(|real| real == folder) {
                let between = folder.ancestors().skip(1);
                let mut between = between.take_while(|above| *above != root);
                if let Some(other) = between.find(|above| names(above, &folder, read)) {
                    let (folder, other) = (inside(root, &folder), inside(root, other));
                    errors.push(fail(format!(
                        "`{folder}` is already a member of `{other}`, and a project can have only \
                         one root"
                    )));
                }
                found.insert(folder);
            } else {
                links.push((folder, path.span));
            }
        }
    }
    for (link, span) in links {
        if fs::canonicalize(&link).is_ok_and(|real| found.contains(&real)) {
            continue;
        }
        let message = format!(
            "`{}` cannot be a member: it is a link, or the name is written in another way. Name the \
             real folder, it has to be inside of the root",
            inside(root, &link)
        );
        errors.push(Error { span, message });
    }
    (found.into_iter().collect(), errors)
}

/// Folders with a `Spinfile` for one path of the command. There is at least one, or an error says
/// why not.
fn look(root: &Path, path: &MemberPath) -> Result<Vec<PathBuf>, String> {
    let text = &path.text;
    let mut folders = vec![root.to_path_buf()];
    for part in path.parts() {
        let mut next = Vec::new();
        for folder in folders {
            match part {
                Some(name) => next.push(folder.join(name)),
                None => add_all(&folder, &mut next).map_err(|error| {
                    format!("could not read `{}`: {error}", inside(root, &folder))
                })?,
            }
        }
        folders = next;
    }
    if path.parts().any(|part| part.is_none()) {
        folders.retain(|folder| is_root(folder));
        if folders.is_empty() {
            return Err(format!(
                "there are no folders with a `Spinfile` in `{text}`"
            ));
        }
    } else if !folders[0].is_dir() {
        return Err(format!("there is no folder `{text}`"));
    } else if !is_root(&folders[0]) {
        return Err(format!(
            "folder `{text}` cannot be a member: it has no `Spinfile`"
        ));
    }
    Ok(folders)
}

/// Adds the folders in this one, and links to folders too. Nothing if it is not a folder.
fn add_all(folder: &Path, found: &mut Vec<PathBuf>) -> io::Result<()> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        let is_hidden = entry.file_name().as_encoded_bytes().starts_with(b".");
        if !is_hidden && entry.path().is_dir() {
            found.push(entry.path());
        }
    }
    Ok(())
}

/// The path from the root the way `members` has it, on every system.
pub fn inside(root: &Path, folder: &Path) -> String {
    let path = folder.strip_prefix(root).unwrap_or(folder);
    let parts: Vec<_> = path.iter().map(|part| part.to_string_lossy()).collect();
    parts.join("/")
}

/// The project with this root, and after it the members, if this is the root of a repository. If
/// something is wrong with them, only the project: any command in it shows the errors.
pub fn all_projects(root: &Path) -> Vec<PathBuf> {
    let read: Read = &mut |path: &Path| fs::read_to_string(path);
    let spinfile = read(&root.join(SPINFILE)).ok();
    let spinfile = spinfile.and_then(|text| parse_spinfile(&text).ok());
    let mut projects = vec![root.to_path_buf()];
    // A member cannot have own members, it is an error in it.
    if find_top(root, None, read).is_some() {
        return projects;
    }
    if let Some(members) = spinfile.and_then(|spinfile| spinfile.members) {
        let (folders, errors) = find_folders(root, &members, read);
        if errors.is_empty() {
            projects.extend(folders);
        }
    }
    projects
}

/// What can only be checked for all projects of a repository at once.
#[derive(Default)]
pub struct Together {
    /// The folder of every spin and the place that has named it first.
    spins: BTreeMap<String, (PathBuf, String)>,
    /// Names after `except:` that no project has met. `None` before the first one.
    unknown: Option<Vec<(String, Span)>>,
    /// The same about spins that patches are for.
    patches: Option<Vec<(String, Error)>>,
}

impl Together {
    /// Adds a program. `folders` belong to its spins, `unknown` are the names after `except:` that it
    /// does not have. The errors are in its `Spinfile`s.
    pub fn add(
        &mut self,
        sources: &Sources,
        folders: &[PathBuf],
        unknown: &[(String, Span)],
        shown: &dyn Fn(&Path) -> String,
    ) -> Vec<Error> {
        let has = |name: &String| unknown.iter().any(|(other, _)| other == name);
        match &mut self.unknown {
            None => self.unknown = Some(unknown.to_vec()),
            Some(known) => known.retain(|(name, _)| has(name)),
        }
        let mut errors = Vec::new();
        for (spin, folder) in sources.spins.iter().zip(folders) {
            let (line, _) = sources.line_col(spin.place.start);
            let place = format!("{}:{line}", sources.file(spin.place.start).name);
            let first = self.spins.entry(spin.name.clone());
            let (first, first_place) = first.or_insert_with(|| (folder.clone(), place));
            if first != folder {
                errors.push(Error {
                    span: spin.place,
                    message: format!(
                        "a repository can have only one spin `{}`, and here are two: `{}` from \
                         {first_place} and `{}`",
                        spin.name,
                        shown(first),
                        shown(folder)
                    ),
                });
            }
        }
        errors
    }

    /// Remembers patches that this program does not need.
    pub fn add_patches(&mut self, sources: &Sources, code: usize) {
        let foreign = dzyga_macro::foreign_patches(sources, code);
        match &mut self.patches {
            None => self.patches = Some(foreign),
            Some(known) => {
                known.retain(|(name, _)| foreign.iter().any(|(other, _)| other == name));
            }
        }
    }

    /// The rest, after all programs. The places are in the `Spinfile` of the first one.
    pub fn end(self) -> Vec<Error> {
        let unknown = self.unknown.into_iter().flatten();
        let errors = unknown.map(|(name, span)| no_spin(&name, span));
        let patches = self.patches.into_iter().flatten();
        errors.chain(patches.map(|(_, error)| error)).collect()
    }
}

/// A name after `except:` that means nothing.
pub fn no_spin(name: &str, span: Span) -> Error {
    Error {
        span,
        message: format!("the program has no spin `{name}`"),
    }
}
