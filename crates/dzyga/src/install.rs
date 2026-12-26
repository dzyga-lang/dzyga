//! The `dzyga install` and `dzyga add` commands: the only ones that download spins.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, File, TryLockError};
use std::io::{self, ErrorKind, Write};
use std::path::Path;
use std::process;

use dzyga_macro::Current;
use dzyga_spins::{Asker, Cache, Chosen, Dynamic, Lock, Request, Update, choose};
use dzyga_syntax::{
    Error, LockedPatch, Sources, Spinfile, Wanted, parse_spinfile, parse_spinspec_at,
    wrong_address, wrong_name,
};

use crate::project::members::{Together, find_folders, find_top, inside};
use crate::project::patches::read_code;
use crate::project::spins::Found;
use crate::project::{
    LOCK, SPINFILE, cannot_read, find_good_spins, read_text, show_once, shown_path,
};

pub enum Task {
    Install(Update),
    Add {
        name: String,
        /// `None` for the newest one.
        version: Option<String>,
        address: String,
    },
}

/// Arguments of `dzyga install`.
pub fn install_task(args: &[OsString]) -> Result<Task, String> {
    let words = texts(args)?;
    let update = match &words[..] {
        [] => Update::Nothing,
        [option] if option == "--update" => Update::All,
        [option, names @ ..] if option == "--update" => {
            if let Some(name) = names.iter().find(|name| name.starts_with('-')) {
                return Err(format!("unknown option `{name}`"));
            }
            Update::Names(names.to_vec())
        }
        [option, ..] if option.starts_with('-') => {
            return Err(format!("unknown option `{option}`"));
        }
        [name, ..] => {
            return Err(format!(
                "`dzyga install` installs everything from the `Spinfile`, `{name}` is extra. A new \
                 spin: `dzyga add {name} --git ADDRESS`"
            ));
        }
    };
    Ok(Task::Install(update))
}

/// Arguments of `dzyga add`.
pub fn add_task(args: &[OsString]) -> Result<Task, String> {
    let words = texts(args)?;
    let mut words = words.into_iter();
    let mut plain = Vec::new();
    let mut address = None;
    while let Some(word) = words.next() {
        if word == "--git" {
            let next = words.next().ok_or("no address given after `--git`")?;
            if address.replace(next).is_some() {
                return Err("`--git` is here twice".to_string());
            }
        } else if word.starts_with('-') {
            return Err(format!("unknown option `{word}`"));
        } else {
            plain.push(word);
        }
    }
    let mut plain = plain.into_iter();
    let name = plain.next().ok_or("no name of a spin given")?;
    let version = plain.next();
    if let Some(extra) = plain.next() {
        return Err(format!(
            "`dzyga add` takes one spin and its version, `{extra}` is extra"
        ));
    }
    if let Some(problem) = wrong_name(&name) {
        return Err(problem);
    }
    if let Some(version) = version
        .as_ref()
        .filter(|text| Wanted::parse(text).is_none())
    {
        return Err(format!(
            "`{version}` is not a version of a spin, write it like this: \"~> 1.2\" or \"1.2.0\""
        ));
    }
    let address = address.ok_or_else(|| {
        format!("no address given: `dzyga add {name} --git https://example.com/{name}`")
    })?;
    if let Some(problem) = wrong_address(&address) {
        return Err(problem);
    }
    Ok(Task::Add {
        name,
        version,
        address,
    })
}

pub fn texts(args: &[OsString]) -> Result<Vec<String>, String> {
    let texts = args.iter().map(|arg| {
        let text = arg.to_str().map(String::from);
        text.ok_or_else(|| format!("the argument is not UTF-8: {arg:?}"))
    });
    texts.collect()
}

/// Does everything in the project with this root, and in its whole repository if there is one.
/// Returns the exit code. Reports a problem itself, and then `Spinfile` and `Spinfile.lock` stay as they were.
pub fn run(root: &Path, task: Task) -> Result<u8, ()> {
    let current = crate::project::current();
    let shown = |path: &Path| shown_path(path, current.as_deref());
    let fail = |problem: String| eprintln!("dzyga: {problem}");
    let place = root.join(SPINFILE);
    let top = find_top(root, None, &mut |path| fs::read_to_string(path));
    let top = top.as_deref().unwrap_or(root);
    // Until the end: another command would write its files over these.
    let _alone = wait_for_others(top);
    let old_text = read_text(&place, &shown(&place))?;
    let mut text = old_text.clone();
    let spinfile = parse(&shown(&place), &text)?;
    let lock_place = top.join(LOCK);
    let old = read_lock(&lock_place, &shown)?;
    let has_lock = old.is_some();
    let old = old.unwrap_or_default();

    let update = match &task {
        Task::Install(Update::Nothing) => Update::Nothing,
        // Another spin could bring it here before, in an old version.
        Task::Add { name, .. } => Update::Names(vec![name.clone()]),
        Task::Install(Update::All) => Update::All,
        Task::Install(Update::Names(names)) => Update::Names(names.clone()),
    };
    if let Task::Add {
        name,
        version,
        address,
    } = &task
    {
        if spinfile.spins.iter().any(|spin| spin.name == *name) {
            fail(format!(
                "spin `{name}` is already in `{}`, change its version there and run `dzyga install`",
                shown(&place)
            ));
            return Err(());
        }
        text = add_line(&old_text, &spinfile, name, version.as_deref(), address);
        parse(&shown(&place), &text)?;
    }
    let projects = projects(top, &shown, &mut |path| {
        if *path == place {
            Ok(text.clone())
        } else {
            fs::read_to_string(path)
        }
    })?;
    let mut cache = Cache::find().map_err(fail)?;
    let request = Request {
        projects: &projects,
        lock: &old,
        update,
    };
    let Chosen { mut lock, skipped } = choose(&request, &mut cache).map_err(fail)?;
    if let Update::Names(names) = &request.update
        && let Some(name) = names.iter().find(|name| lock.get(name).is_none())
    {
        let who = if projects.len() == 1 {
            "project"
        } else {
            "repository"
        };
        fail(format!("the {who} has no spin `{name}` from git"));
        return Err(());
    }
    if let Task::Add {
        name,
        version: None,
        address,
    } = &task
    {
        let version = lock
            .get(name)
            .expect("it was asked for")
            .version
            .and_later();
        let old = parse(&shown(&place), &old_text)?;
        text = add_line(&old_text, &old, name, Some(&version), address);
    }

    // Everything that the other commands would find wrong.
    let new_lock = lock.text();
    let read = &mut |path: &Path| {
        if *path == place {
            Ok(text.clone())
        } else if *path == lock_place {
            Ok(new_lock.clone())
        } else {
            fs::read_to_string(path)
        }
    };
    let (dynamic, patches) = check_all(&projects, &mut lock, &shown, read)?;
    lock.patches = known_patches(&old.patches, &patches);
    let new_lock = lock.text();
    for line in skipped {
        eprintln!("dzyga: {line}");
    }
    for (name, file) in dynamic {
        let is_known = old.spins.iter().any(|spin| match &spin.dynamic {
            Dynamic::No => false,
            Dynamic::Yes => spin.name == name,
            Dynamic::Through(names) => names.contains(&name),
        });
        if !is_known {
            let version = lock.get(&name).map(|spin| format!(" {}", spin.version));
            let version = version.unwrap_or_default();
            eprintln!(
                "dzyga: warning: spin `{name}`{version} is dynamic, types in `{file}` are not \
                 checked before the start"
            );
        }
    }
    if fs::read_to_string(&place).ok().as_ref() != Some(&old_text) {
        let name = shown(&place);
        fail(format!(
            "`{name}` has changed while spins were downloaded, run the command again"
        ));
        return Err(());
    }
    let cannot_write = |path: &Path, error: io::Error| {
        fail(format!("could not write `{}`: {error}", shown(path)));
    };
    if text != old_text {
        replace(&place, &text).map_err(|error| cannot_write(&place, error))?;
    }
    if lock.is_empty() {
        if has_lock {
            fs::remove_file(&lock_place).map_err(|error| cannot_write(&lock_place, error))?;
        }
    } else if !has_lock || lock != old {
        replace(&lock_place, &new_lock).map_err(|error| cannot_write(&lock_place, error))?;
    }
    let out = &mut io::stdout().lock();
    let printed = out.write_all(changes(&old, &lock).as_bytes());
    printed.map(|()| 0).map_err(crate::wrong_output)
}

/// `None` if there is no such file. Reports a problem itself.
pub fn read_lock(place: &Path, shown: &dyn Fn(&Path) -> String) -> Result<Option<Lock>, ()> {
    let lock = match fs::read_to_string(place) {
        Ok(text) => Lock::parse(&text).map(Some).map_err(io::Error::other),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    };
    lock.map_err(|error| cannot_read(&shown(place), &error))
}

/// The project with this root and the members of its repository. Reports a problem itself.
fn projects(
    top: &Path,
    shown: &dyn Fn(&Path) -> String,
    read: &mut dyn FnMut(&Path) -> io::Result<String>,
) -> Result<Vec<Asker>, ()> {
    let mut open = |folder: &Path| {
        let place = folder.join(SPINFILE);
        let text = read(&place).map_err(|error| cannot_read(&shown(&place), &error))?;
        let spinfile = parse(&shown(&place), &text)?;
        Ok((text, spinfile))
    };
    let (text, spinfile) = open(top)?;
    let mut folders = vec![top.to_path_buf()];
    if let Some(members) = &spinfile.members {
        let files = &mut |path: &Path| fs::read_to_string(path);
        let (found, errors) = find_folders(top, members, files);
        if !errors.is_empty() {
            show(&shown(&top.join(SPINFILE)), &text, errors);
            return Err(());
        }
        folders.extend(found);
    }
    let mut projects = Vec::new();
    for folder in folders {
        let spins = open(&folder)?.1.spins;
        let name = inside(top, &folder);
        projects.push(Asker {
            name,
            folder,
            spins,
        });
    }
    Ok(projects)
}

/// Checks every project the way the other commands do and writes to the lock which spins are
/// dynamic. The answer is the names and the files of these, and patches as each project sees them.
/// Reports a problem itself.
fn check_all(
    projects: &[Asker],
    lock: &mut Lock,
    shown: &dyn Fn(&Path) -> String,
    read: &mut dyn FnMut(&Path) -> io::Result<String>,
) -> Result<(BTreeMap<String, String>, Vec<Current>), ()> {
    show_once();
    let mut together = Together::default();
    let mut dynamic = BTreeMap::new();
    let mut patches = Vec::new();
    let mut result = Ok(());
    let mut first = None;
    for project in projects {
        let Ok(found) = find_good_spins(&project.folder, shown, read) else {
            result = Err(());
            continue;
        };
        let errors = together.add(&found.sources, &found.folders, &found.unknown, shown);
        if !errors.is_empty() {
            crate::project::show(&found.sources, errors);
            result = Err(());
        }
        first.get_or_insert_with(|| found.sources.clone());
        match mark_dynamic(lock, &found, &projects[0].folder, shown) {
            Ok((own, current)) => {
                dynamic.extend(own);
                patches.push(current);
            }
            Err(()) => result = Err(()),
        }
    }
    result?;
    let errors = together.end();
    if let Some(sources) = first.filter(|_| !errors.is_empty()) {
        crate::project::show(&sources, errors);
        return Err(());
    }
    Ok((dynamic, patches))
}

/// The code of patched methods for the lock. What is already there does not change: only `dzyga patch`
/// takes a new version of a method.
fn known_patches(old: &[LockedPatch], projects: &[Current]) -> Vec<LockedPatch> {
    let is_needed = |patch: &&LockedPatch| {
        projects.iter().any(|project| {
            project.is_broken
                || project.lost.contains(&patch.name)
                || project.methods.iter().any(|one| one.name == patch.name)
        })
    };
    let mut patches: Vec<LockedPatch> = old.iter().filter(is_needed).cloned().collect();
    for patch in projects.iter().flat_map(|project| &project.methods) {
        if !patches.iter().any(|known| known.name == patch.name) {
            patches.push(patch.clone());
        }
    }
    patches.sort_by(|a, b| a.name.cmp(&b.name));
    patches
}

/// Only one command at a time can change the project. The answer has to live until the end. `None`
/// if the system cannot lock a folder.
pub fn wait_for_others(root: &Path) -> Option<File> {
    let folder = File::open(root).ok()?;
    match folder.try_lock() {
        Ok(()) => return Some(folder),
        Err(TryLockError::WouldBlock) => {}
        Err(TryLockError::Error(_)) => return None,
    }
    eprintln!(
        "dzyga: another `dzyga install` or `dzyga add` works in this project, waiting for it"
    );
    folder.lock().ok()?;
    Some(folder)
}

/// Writes to the lock which spins are dynamic. The answer is their names and files, only of those
/// that the lock tells about. Reports what `allow_dynamic false` does not allow and other problems
/// itself. The code of spins is only read. `top` is the root of the repository, patches are there.
fn mark_dynamic(
    lock: &mut Lock,
    found: &Found,
    top: &Path,
    shown: &dyn Fn(&Path) -> String,
) -> Result<(Vec<(String, String)>, Current), ()> {
    let (sources, first) = read_code(found, top, shown)?;
    let files = dzyga_macro::dynamic_files(&sources, first);
    let banned = dzyga_macro::banned_dynamic(&sources, &files);
    if !banned.is_empty() {
        crate::project::show(&sources, banned);
        return Err(());
    }
    let is_dynamic = |spin: usize| files.iter().any(|(own, _)| *own == spin);
    // The ones that a spin needs stand before it, so everything about them is known.
    let mut through: Vec<BTreeSet<String>> = Vec::new();
    for spin in &sources.spins {
        let mut names = BTreeSet::new();
        for used in &spin.uses {
            names.extend(through[*used].iter().cloned());
            if is_dynamic(*used) {
                names.insert(sources.spins[*used].name.clone());
            }
        }
        through.push(names);
    }
    let mut seen = BTreeSet::new();
    for (number, spin) in sources.spins.iter().enumerate() {
        let Some(locked) = lock
            .spins
            .iter_mut()
            .find(|locked| locked.name == spin.name)
        else {
            continue;
        };
        let names = &through[number];
        locked.dynamic = if is_dynamic(number) {
            seen.insert(spin.name.clone());
            Dynamic::Yes
        } else if names.is_empty() {
            Dynamic::No
        } else {
            seen.extend(names.iter().cloned());
            Dynamic::Through(names.iter().cloned().collect())
        };
    }
    let first_file = |name: String| {
        let is_own = |(spin, _): &&(usize, usize)| sources.spins[*spin].name == name;
        let (_, file) = files.iter().find(is_own)?;
        let file = sources.files()[*file].name.clone();
        Some((name, file))
    };
    let seen = seen.into_iter().filter_map(first_file).collect();
    Ok((seen, dzyga_macro::current_patches(&sources, first)))
}

fn parse(name: &str, text: &str) -> Result<Spinfile, ()> {
    parse_spinfile(text).map_err(|errors| show(name, text, errors))
}

fn show(name: &str, text: &str, errors: Vec<Error>) {
    let sources = Sources::one(name, text);
    for error in errors {
        eprintln!("{}", error.render(&sources));
    }
}

/// The text of `Spinfile` with a new command after the other spins.
fn add_line(
    text: &str,
    spinfile: &Spinfile,
    name: &str,
    version: Option<&str>,
    address: &str,
) -> String {
    let after = match spinfile.spins.last() {
        // There can be a comment after the command.
        Some(last) => {
            let end = last.span.end;
            text[end..].find('\n').map_or(text.len(), |i| end + i + 1)
        }
        None => text.len(),
    };
    let (before, after) = text.split_at(after);
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let start = if before.is_empty() || before.ends_with('\n') {
        ""
    } else {
        end
    };
    let version = version.map_or(String::new(), |version| format!(", \"{version}\""));
    format!("{before}{start}spin \"{name}\"{version}, git: \"{address}\"{end}{after}")
}

/// Writes the whole file or nothing.
pub fn replace(path: &Path, text: &str) -> io::Result<()> {
    // A link stays a link.
    let path = &fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let draft = path.with_file_name(format!(".{name}.{}", process::id()));
    let write = || {
        fs::write(&draft, text)?;
        if let Ok(data) = fs::metadata(path) {
            fs::set_permissions(&draft, data.permissions())?;
        }
        fs::rename(&draft, path)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&draft);
    })
}

/// What is different now, for a person.
fn changes(old: &Lock, new: &Lock) -> String {
    let mut lines = Vec::new();
    for spin in &new.spins {
        let (name, version) = (&spin.name, &spin.version);
        match old.get(name) {
            None => lines.push(format!("{name} {version}\n")),
            Some(known) if known.version != *version => {
                lines.push(format!("{name} {} → {version}\n", known.version));
            }
            Some(known) if known.address != spin.address || known.commit != spin.commit => {
                lines.push(format!("{name} {version} from {}\n", spin.address));
            }
            Some(_) => {}
        }
    }
    for spin in old
        .spins
        .iter()
        .filter(|spin| new.get(&spin.name).is_none())
    {
        lines.push(format!("{} removed\n", spin.name));
    }
    if lines.is_empty() {
        lines.push("all spins are installed\n".to_string());
    }
    lines.concat()
}

/// Checks descriptions like `http.spinspec` right in the root of the project. Reports a problem
/// itself.
pub fn check_descriptions(root: &Path) -> Result<(), ()> {
    let current = crate::project::current();
    let mut files: Vec<_> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|end| end == "spinspec"))
        .collect();
    files.sort();
    let mut result = Ok(());
    for path in files {
        let shown = shown_path(&path, current.as_deref());
        let Ok(text) = read_text(&path, &shown) else {
            result = Err(());
            continue;
        };
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let errors = match parse_spinspec_at(&text, 0) {
            Ok(spec) if spec.name == name => continue,
            Ok(spec) => vec![Error {
                span: spec.name_span,
                message: format!("the file is `{name}.spinspec`, so the name must be `{name}` too"),
            }],
            Err(errors) => errors,
        };
        show(&shown, &text, errors);
        result = Err(());
    }
    result
}
