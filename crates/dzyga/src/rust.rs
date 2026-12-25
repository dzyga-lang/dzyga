//! Builds the Rust crates whose functions the program calls. A crate is a library, so next to it
//! lies a small program that calls it: `target/dzyga/<number>`. `cargo` builds both and decides
//! itself what has changed.

mod wrapper;

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufRead, BufReader, ErrorKind, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};
use std::rc::Rc;
use std::thread;

use dzyga_interp::{RustCrate, RustCrates};
use dzyga_ir::{Program, RustFunction, rust_functions};
use dzyga_syntax::{Error, Span};

use crate::lsp::json::Json;
use crate::project::{Project, SPINFILE};

const NO_CRATE: &str = "a `rust def` needs a crate in Rust, name its folder in `Spinfile`: \
                        `rust \"rust\"`";
const NO_CARGO: &str = "functions in Rust need `cargo`, and it is not installed. Get Rust at \
                        https://rustup.rs";

/// The crate from `rust "rust"` in some `Spinfile`.
#[derive(Clone, Debug, PartialEq)]
pub struct CrateFolder {
    /// The number of the spin, `None` for the application.
    pub spin: Option<usize>,
    /// The folder of the `Spinfile`. Both paths are real.
    pub root: PathBuf,
    pub folder: PathBuf,
    /// `"rust"` in the `Spinfile`.
    pub place: Span,
}

/// Why a crate is not ready.
enum Failure {
    /// A line for the error stream.
    Line(String),
    /// Something is wrong in places of the program.
    Program(Vec<Error>),
    /// `cargo` has already told everything.
    Told,
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Line(format!("could not build the Rust crate: {error}"))
    }
}

/// Finds the folder of a crate from a `Spinfile` in the folder `root`. The error is the text about
/// `path`.
pub fn find_crate(root: &Path, path: &str) -> Result<PathBuf, String> {
    let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let folder = fs::canonicalize(root.join(path)).ok();
    let Some(folder) = folder.filter(|folder| folder.is_dir()) else {
        return Err(format!("there is no folder `{path}`"));
    };
    if !folder.starts_with(&root) {
        return Err(format!(
            "folder `{path}` is outside the folder of this `{SPINFILE}`, the crate has to be inside"
        ));
    }
    if !folder.join("Cargo.toml").is_file() {
        return Err(format!(
            "folder `{path}` is not a Rust crate: it has no `Cargo.toml`"
        ));
    }
    Ok(folder)
}

/// The functions of each crate, every one once.
fn by_crate(program: &Program) -> BTreeMap<Option<usize>, Vec<Rc<RustFunction>>> {
    let mut crates: BTreeMap<_, Vec<Rc<RustFunction>>> = BTreeMap::new();
    for function in rust_functions(program) {
        crates.entry(function.spin).or_default().push(function);
    }
    for functions in crates.values_mut() {
        functions.sort_by(|a, b| a.signature.cmp(&b.signature));
        functions.dedup_by(|a, b| a.signature == b.signature);
    }
    crates
}

fn first_place(functions: &[Rc<RustFunction>]) -> Span {
    let places = functions.iter().map(|function| function.place);
    let first = places.min_by_key(|place| place.start);
    first.expect("a crate is needed for some function")
}

/// What a running program cannot get without a new start.
pub fn signatures(program: &Program) -> Vec<(Option<usize>, Rc<str>)> {
    let crates = by_crate(program).into_iter();
    let functions = crates.flat_map(|(spin, functions)| {
        let functions = functions.into_iter();
        functions.map(move |function| (spin, function.signature.clone()))
    });
    functions.collect()
}

/// Builds the crates of the program and tells about problems itself. Does nothing if the program
/// has no `rust def`. `is_quiet`: somebody has just built the same and has shown the warnings.
pub fn build(project: &Project, program: &Program, is_quiet: bool) -> Result<Vec<RustCrate>, ()> {
    let mut ready = Vec::new();
    for (spin, functions) in by_crate(program) {
        let known = project.crates.iter().find(|one| one.spin == spin);
        let built = match known {
            Some(known) => build_one(known, &functions, is_quiet),
            None => Err(Failure::Program(vec![Error {
                span: first_place(&functions),
                message: NO_CRATE.into(),
            }])),
        };
        match built {
            Ok(program) => ready.push(RustCrate {
                spin,
                program,
                functions: functions
                    .iter()
                    .map(|one| one.signature.to_string())
                    .collect(),
            }),
            Err(failure) => {
                match failure {
                    Failure::Line(line) => eprintln!("dzyga: {line}"),
                    Failure::Program(errors) => project.show(errors),
                    Failure::Told => {}
                }
                return Err(());
            }
        }
    }
    Ok(ready)
}

/// The same for a program that runs in this process.
pub fn start(project: &Project, program: &Program, is_quiet: bool) -> Result<RustCrates, ()> {
    build(project, program, is_quiet).map(|crates| RustCrates::new(crates, false))
}

fn build_one(
    known: &CrateFolder,
    functions: &[Rc<RustFunction>],
    is_quiet: bool,
) -> Result<PathBuf, Failure> {
    if !cfg!(unix) {
        let line = "not supported yet: functions in Rust on this system";
        return Err(Failure::Line(line.into()));
    }
    let folder = &known.folder;
    let manifest = fs::read_to_string(folder.join("Cargo.toml"))?;
    let Some(package) = package_name(&manifest) else {
        let message = "`Cargo.toml` there has no `name` in `[package]`, a crate needs it";
        return Err(Failure::Program(vec![Error {
            span: known.place,
            message: message.into(),
        }]));
    };
    let code = wrapper::code(functions, folder);
    let mut hasher = DefaultHasher::new();
    (&package, &code.text).hash(&mut hasher);
    let name = format!("dzyga-{:016x}", hasher.finish());
    let manifest = wrapper::manifest(&name, &package, folder)?;

    let target = folder.join("target");
    let place = target.join("dzyga").join(&name);
    fs::create_dir_all(place.join("src"))?;
    // Another `dzyga` can build the same crate now. `cargo` waits too, but only while it builds.
    let lock = File::create(target.join("dzyga/lock"))?;
    lock.lock()?;
    save(&place.join("Cargo.toml"), &manifest)?;
    save(&place.join("src/main.rs"), &code.text)?;
    take_lock(known, &place)?;

    let is_terminal = io::stderr().is_terminal();
    let format = if is_terminal {
        "json-diagnostic-rendered-ansi"
    } else {
        "json"
    };
    let mut command = Command::new("cargo");
    command
        .args(["build", "--release", "--message-format", format])
        .arg("--manifest-path")
        .arg(place.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target)
        // Its `.cargo/config.toml` and `rust-toolchain.toml` work as usual.
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| match error.kind() {
        ErrorKind::NotFound => Failure::Line(NO_CARGO.into()),
        _ => error.into(),
    })?;
    let progress = child.stderr.take().expect("it is piped");
    let own = name.clone();
    let progress = thread::spawn(move || Progress::read(progress, &own, is_terminal));
    let output = BufReader::new(child.stdout.take().expect("it is piped"));
    let mut heard = Heard::default();
    for line in output.lines() {
        heard.hear(&line?, &name, &code, functions, is_quiet);
    }
    let status = child.wait()?;
    let progress = progress.join().unwrap_or_default();
    if !heard.errors.is_empty() {
        return Err(Failure::Program(heard.errors));
    }
    match heard.program {
        Some(program) if status.success() => {
            let lock = place.join("Cargo.lock");
            // The next number of functions starts with the same versions.
            if let Ok(lock) = fs::read_to_string(lock) {
                let _ = save(&target.join("dzyga/Cargo.lock"), &lock);
            }
            Ok(keep(&program, place.join("program"))?)
        }
        _ => {
            progress.show();
            Err(Failure::Told)
        }
    }
}

/// `name` from `[package]`.
fn package_name(manifest: &str) -> Option<String> {
    let mut lines = manifest.lines().map(str::trim);
    lines.find(|line| {
        let line = line.split('#').next().unwrap_or_default().trim();
        line.strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
            .is_some_and(|name| name.trim() == "package")
    })?;
    let mut own = lines.take_while(|line| !line.starts_with('['));
    let name = own.find_map(|line| line.strip_prefix("name")?.trim_start().strip_prefix('='))?;
    let name = name.trim_start();
    let quote = name.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let name = name[1..].split(quote).next()?;
    let is_part = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
    (!name.is_empty() && name.chars().all(is_part)).then(|| name.to_string())
}

/// Writes the file only if it has changed, otherwise `cargo` would build again. Another `dzyga` can
/// read it at this moment, so it changes at once.
fn save(path: &Path, text: &str) -> io::Result<()> {
    if fs::read(path).is_ok_and(|known| known == text.as_bytes()) {
        return Ok(());
    }
    let mut name = path.file_name().unwrap_or(OsStr::new("file")).to_owned();
    name.push(format!(".{}", process::id()));
    let new = path.with_file_name(name);
    fs::write(&new, text)?;
    fs::rename(&new, path)
}

/// Our own copy of the program, it changes only together with the bytes. `cargo` writes its file
/// again every time: a program that is already running could start it at this moment, and macOS
/// checks a new file for 50 ms at the first start.
fn keep(program: &Path, own: PathBuf) -> io::Result<PathBuf> {
    if fs::read(&own).ok() != Some(fs::read(program)?) {
        let new = own.with_file_name(format!("program.{}", process::id()));
        fs::copy(program, &new)?;
        fs::rename(&new, &own)?;
    }
    Ok(own)
}

/// The wrapper has to use the same versions as the crate itself. Without `Cargo.lock` there they
/// are the ones from the last build.
fn take_lock(known: &CrateFolder, place: &Path) -> io::Result<()> {
    let (own, taken) = (place.join("Cargo.lock"), place.join("taken.lock"));
    let folders = known.folder.ancestors();
    let mut folders = folders.take_while(|folder| folder.starts_with(&known.root));
    let lock = folders.find_map(|folder| fs::read_to_string(folder.join("Cargo.lock")).ok());
    let Some(lock) = lock else {
        let last = fs::read_to_string(place.with_file_name("Cargo.lock"));
        return match last {
            Ok(last) if !own.exists() => save(&own, &last),
            _ => Ok(()),
        };
    };
    let is_taken = own.exists() && fs::read_to_string(&taken).is_ok_and(|taken| taken == lock);
    if is_taken {
        return Ok(());
    }
    save(&own, &lock)?;
    save(&taken, &lock)
}

/// What `cargo` has said about the crates.
#[derive(Default)]
struct Heard {
    program: Option<PathBuf>,
    /// Functions that the crate does not have, or that are not like the program says.
    errors: Vec<Error>,
}

impl Heard {
    /// One line of the output: a message in JSON or something that a `build.rs` has printed.
    fn hear(
        &mut self,
        line: &str,
        own: &str,
        code: &wrapper::Code,
        functions: &[Rc<RustFunction>],
        is_quiet: bool,
    ) {
        let Some(line) = Json::parse(line) else {
            return;
        };
        let is_own = line.get("target").get("name").text() == Some(own);
        match line.get("reason").text() {
            Some("compiler-artifact") if is_own => {
                let program = line.get("executable").text();
                self.program = program.map(PathBuf::from);
            }
            Some("compiler-message") => {
                let message = line.get("message");
                let is_error = message.get("level").text() == Some("error");
                if is_own && is_error {
                    let spans = message.get("spans").list().iter();
                    let mut lines = spans.filter_map(|span| span.get("line_start").index());
                    if let Some(number) = lines.find_map(|line| code.function(line)) {
                        self.note(&functions[number]);
                        return;
                    }
                }
                // `aborting due to 1 previous error` comes without a place.
                let is_about_known = is_own && !self.errors.is_empty();
                if let Some(text) = message.get("rendered").text()
                    && !is_about_known
                    && (is_error || !is_quiet)
                {
                    eprint!("{text}");
                }
            }
            _ => {}
        }
    }

    fn note(&mut self, function: &RustFunction) {
        let message = format!(
            "the Rust crate needs `{}` in `lib.rs`: there is no such function, it is not `pub`, or it has \
             other types",
            function.declaration()
        );
        let span = function.place;
        if !self.errors.iter().any(|error| error.span == span) {
            self.errors.push(Error { span, message });
        }
    }
}

/// What `cargo` writes for a person.
#[derive(Default)]
struct Progress {
    /// Lines that are not shown yet.
    left: Vec<String>,
}

impl Progress {
    fn read(from: impl Read, own: &str, is_terminal: bool) -> Self {
        let mut left = Vec::new();
        for line in BufReader::new(from).split(b'\n') {
            let Ok(line) = line else { break };
            let line = String::from_utf8_lossy(&line).into_owned();
            let is_usual = line.trim_start().starts_with("Finished ") || line.contains(own);
            if is_usual {
                continue;
            }
            if is_terminal {
                let _ = writeln!(io::stderr(), "{line}");
            } else {
                left.push(line);
            }
        }
        Self { left }
    }

    fn show(self) {
        for line in self.left {
            eprintln!("{line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_of_the_crate() {
        for (manifest, name) in [
            ("[package]\nname = \"calc\"\n", Some("calc")),
            (
                "# a\n [ package ] # b\nversion = \"1\"\nname='my-calc' # c\n",
                Some("my-calc"),
            ),
            (
                "[lib]\nname = \"x\"\n[package]\nname=\"calc_2\"",
                Some("calc_2"),
            ),
            ("[package]\n[lib]\nname = \"x\"\n", None),
            ("[workspace]\nmembers = []\n", None),
            ("[package]\nname = \"a\\\"\\nb\"\n", None),
            ("[package]\nname = \"\"\n", None),
            ("[package]\nname.workspace = true\n", None),
            ("", None),
        ] {
            assert_eq!(package_name(manifest).as_deref(), name, "{manifest}");
        }
    }
}
