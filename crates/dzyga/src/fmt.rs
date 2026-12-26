//! The `dzyga fmt` command: writes files again in the style of their project.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use dzyga_fmt::{Formatted, format, format_spinfile};
use dzyga_syntax::{Error, Sources, Style, macro_names, parse_spinfile};

use crate::project::members::{all_projects, find_folders, find_top};
use crate::project::spins::find_spins;
use crate::project::{
    SPINFILE, cannot_read, current, current_folder, current_root, find_files, find_root, read_text,
    show, show_once, shown_path,
};
use crate::wrong_output;

/// What was asked after `dzyga fmt`.
pub struct Request {
    is_check: bool,
    /// Files and folders. There is at least one.
    paths: Vec<PathBuf>,
}

pub fn request(args: &[OsString]) -> Result<Request, String> {
    let mut is_check = false;
    let mut paths = Vec::new();
    for arg in args {
        match &*arg.to_string_lossy() {
            "--check" => is_check = true,
            option if option.starts_with('-') => return Err(format!("unknown option `{option}`")),
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    if paths.is_empty() {
        let root = current_root();
        let root = root.ok_or("no file given, and there is no `Spinfile` here or above")?;
        // The files are named from here.
        paths.push(shown_path(&root, current().as_deref()).into());
    }
    Ok(Request { is_check, paths })
}

/// What is needed from a project to format its files.
#[derive(Default)]
pub struct Around {
    style: Style,
    /// The names of all its macros: calls of them are parsed in their own way.
    macros: HashSet<String>,
}

impl Around {
    /// `read` gives the text of a file. The errors are in one `Spinfile`, `shown` gives a name to it.
    pub fn new(
        root: &Path,
        shown: &dyn Fn(&Path) -> String,
        read: &mut dyn FnMut(&Path) -> io::Result<String>,
    ) -> Result<Self, Box<(Sources, Vec<Error>)>> {
        let mut style = None;
        // A member without its own style has the one of the repository.
        let top = find_top(root, None, read);
        for folder in [root].into_iter().chain(top.as_deref()) {
            let path = folder.join(SPINFILE);
            let text = read(&path).unwrap_or_default();
            let fail = |text, errors| Box::new((Sources::one(shown(&path), text), errors));
            let spinfile = match parse_spinfile(&text) {
                Ok(spinfile) => spinfile,
                Err(errors) => return Err(fail(text, errors)),
            };
            style = style.or(spinfile.format);
            if let Some(members) = &spinfile.members {
                let (_, errors) = find_folders(folder, members, read);
                if !errors.is_empty() {
                    return Err(fail(text, errors));
                }
            }
        }
        let style = style.unwrap_or_default();
        // Macros of spins can be called too. A spin that is not there does not matter for the style.
        let mut folders = find_spins(root, shown, read).folders;
        folders.push(root.to_path_buf());
        let files = folders.iter().flat_map(|folder| find_files(folder, None).0);
        // A file that cannot be read is reported when its turn comes, if it was asked for.
        let texts = files.filter_map(|path| read(&path).ok());
        let macros = texts.flat_map(|text| macro_names(&text)).collect();
        Ok(Self { style, macros })
    }

    /// The new text of the file. Places in the errors are counted from the start of its text.
    pub fn format(&self, path: &Path, text: &str) -> Result<Formatted, Vec<Error>> {
        if path.file_name().is_some_and(|name| name == SPINFILE) {
            return format_spinfile(text, &self.style);
        }
        // The file could be new or lie in a hidden folder.
        let macros = &self.macros | &macro_names(text);
        format(text, &self.style, &macros)
    }
}

/// Formats the files and returns the exit code. Reports a problem itself.
pub fn run(request: &Request) -> Result<u8, ()> {
    // Projects of one repository can have the same problem.
    show_once();
    let (files, mut is_good) = find(&request.paths);
    let mut projects = HashMap::new();
    let mut has_changes = false;
    for (name, real) in files {
        let root = real.parent().and_then(find_root);
        let around = projects
            .entry(root)
            .or_insert_with_key(|root| around(root.as_deref()));
        let Some(around) = around else {
            is_good = false;
            continue;
        };
        match change(around, &name, &real, request.is_check) {
            Ok(false) => {}
            Ok(true) => {
                has_changes = true;
                writeln!(io::stdout(), "{name}").map_err(wrong_output)?;
            }
            Err(()) => is_good = false,
        }
    }
    Ok(u8::from(!is_good || request.is_check && has_changes))
}

/// The files with their names for a person and real paths, every file once. The second value is
/// whether everything has been found.
fn find(paths: &[PathBuf]) -> (Vec<(String, PathBuf)>, bool) {
    let mut found = Vec::new();
    let mut known = HashSet::new();
    let mut is_good = true;
    let mut add = |name: String, real: PathBuf| {
        if known.insert(real.clone()) {
            found.push((name, real));
        }
    };
    for path in paths {
        let name = path.display().to_string();
        let real = match fs::canonicalize(path) {
            Ok(real) => real,
            Err(error) => {
                cannot_read(&name, &error);
                is_good = false;
                continue;
            }
        };
        if real.is_file() {
            add(name, real);
            continue;
        }
        if !real.is_dir() {
            // Reading a pipe might never end.
            cannot_read(&name, &io::Error::other("it is not a regular file"));
            is_good = false;
            continue;
        }
        let current = current_folder(path);
        let shown = |path: &Path| shown_path(path, current.as_deref());
        // The root of a repository goes together with its members.
        for folder in all_projects(&real) {
            let spinfile = folder.join(SPINFILE);
            if spinfile.is_file() {
                add(
                    shown(&spinfile),
                    fs::canonicalize(&spinfile).unwrap_or(spinfile),
                );
            }
            let (files, problems) = find_files(&folder, None);
            for (path, error) in problems {
                cannot_read(&shown(&path), &error);
                is_good = false;
            }
            for file in files {
                match fs::canonicalize(&file) {
                    Ok(real) => add(shown(&file), real),
                    Err(error) => {
                        cannot_read(&shown(&file), &error);
                        is_good = false;
                    }
                }
            }
        }
    }
    (found, is_good)
}

/// `None` if there is an error in `Spinfile`, it has been reported.
fn around(root: Option<&Path>) -> Option<Around> {
    let Some(root) = root else {
        return Some(Around::default());
    };
    let current = current();
    let shown = |path: &Path| shown_path(path, current.as_deref());
    let path = root.join(SPINFILE);
    read_text(&path, &shown(&path)).ok()?;
    let around = Around::new(root, &shown, &mut |path| fs::read_to_string(path));
    around.map_err(|wrong| show(&wrong.0, wrong.1)).ok()
}

/// Whether the file is changed, and with `is_check` whether it would be.
fn change(around: &Around, name: &str, path: &Path, is_check: bool) -> Result<bool, ()> {
    let text = read_text(path, name)?;
    match around.format(path, &text) {
        Err(errors) => {
            show(&Sources::one(name, text), errors);
            Err(())
        }
        Ok(Formatted::Unsafe) => {
            eprintln!(
                "dzyga: `{name}` is left as it is: its code would mean something else after \
                 formatting. It is a mistake in `dzyga fmt`, not in the file"
            );
            Err(())
        }
        Ok(Formatted::Text(new)) if new == text => Ok(false),
        Ok(Formatted::Text(new)) => {
            if !is_check {
                write(path, &new).map_err(|error| cannot_write(name, &error))?;
            }
            Ok(true)
        }
    }
}

fn cannot_write(name: &str, error: &io::Error) {
    let reason = match error.kind() {
        ErrorKind::PermissionDenied => "access denied".to_string(),
        _ => error.to_string(),
    };
    eprintln!("dzyga: could not write `{name}`: {reason}");
}

/// Replaces the text of the file at once: a failure in the middle leaves the old one. The path is
/// real, otherwise a file would come instead of a link.
fn write(path: &Path, text: &str) -> io::Result<()> {
    // A file that is only for reading could be replaced too, but its owner did not want that.
    let old = OpenOptions::new().write(true).open(path)?;
    let rights = old.metadata()?.permissions();
    drop(old);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let new = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let fill = |mut file: File| {
        file.write_all(text.as_bytes())?;
        file.set_permissions(rights)?;
        file.sync_all()
    };
    let file = OpenOptions::new().write(true).create_new(true).open(&new)?;
    let done = fill(file).and_then(|()| fs::rename(&new, path));
    if done.is_err() {
        // The first problem is more important.
        let _ = fs::remove_file(&new);
    }
    done
}
