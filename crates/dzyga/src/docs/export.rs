//! `dzyga doc --json` and `dzyga doc --html`: everything open that the project declares. What gets
//! there and what is said about it is decided here, once for both.

use std::fs;
use std::io::{self, BufWriter, Write};
use std::path::{Component, Path, PathBuf};

use dzyga_syntax::ast::{ClassKind, Contract, ContractKind};
use dzyga_syntax::docs::{Comment, DeclaredKind};

use super::show::word_of;
use super::{Docs, Entry, html, json};
use crate::project::{Project, shown_path};
use crate::{docs, wrong_output};

/// What the command got after `doc`.
pub enum Request {
    /// One name for the terminal.
    Name(String),
    Json,
    /// Where to put the site if it is not the usual folder.
    Html(Option<PathBuf>),
}

/// Reads arguments after `doc`. `Err` is what is wrong with them.
pub fn request(args: &[std::ffi::OsString]) -> Result<Request, String> {
    let (mut json, mut html, mut output) = (false, false, None);
    let mut names = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match &*arg.to_string_lossy() {
            "--json" => json = true,
            "--html" => html = true,
            "-o" => {
                let path = args.next().filter(|path| !path.is_empty());
                output = Some(PathBuf::from(path.ok_or("no path after `-o`")?));
            }
            option if option.starts_with('-') => return Err(format!("unknown option `{option}`")),
            name => names.push(name.to_string()),
        }
    }
    if json && html {
        return Err("choose one of `--html` and `--json`".into());
    }
    if output.is_some() && !html {
        return Err("`-o` works only with `--html`".into());
    }
    if json || html {
        if let Some(extra) = names.first() {
            let option = if json { "--json" } else { "--html" };
            return Err(format!(
                "`dzyga doc {option}` shows the whole project, `{extra}` is extra"
            ));
        }
        return Ok(if json {
            Request::Json
        } else {
            Request::Html(output)
        });
    }
    match &names[..] {
        [] => Err("no name given, for example `dzyga doc Account.deposit`".into()),
        [name] => Ok(Request::Name(name.clone())),
        [_, extra, ..] => Err(format!("`dzyga doc` takes one name, `{extra}` is extra")),
    }
}

/// Runs the command in the project with this root. The root is a real path.
pub fn run(root: &Path, request: &Request) -> Result<u8, ()> {
    let output = match request {
        Request::Name(name) => return docs::doc(root, name),
        Request::Json => None,
        Request::Html(output) => Some(output),
    };
    let mut project = Project::read_all(root)?;
    let (trees, macros, errors) = project.open_good(&mut io::stderr());
    let is_whole = errors.is_empty();
    project.show(errors);
    let docs = Docs::new(&project.sources, &trees, &macros, None);
    let items = docs.items(root);
    let text = match output {
        None => json::text(&items),
        // Without some of the pages it would look like a whole one.
        Some(_) if !is_whole => return Err(()),
        Some(output) => {
            let name = root.file_name().unwrap_or_default().to_string_lossy();
            let files = html::site(&docs, &items, &name);
            let folder = output.clone().unwrap_or_else(|| {
                let current = fs::canonicalize(".").ok();
                PathBuf::from(shown_path(&root.join("doc"), current.as_deref()))
            });
            save(&folder, &files).map_err(|problem| eprintln!("dzyga: {problem}"))?;
            format!("{}\n", folder.join("index.html").display())
        }
    };
    let out = &mut BufWriter::new(io::stdout().lock());
    let printed = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    printed.map_err(wrong_output)?;
    if is_whole { Ok(0) } else { Err(()) }
}

/// A file of the site.
pub struct Page {
    pub name: String,
    pub text: String,
}

/// Replaces the old site in the folder. Files that the command has not made stay as they are.
fn save(folder: &Path, pages: &[Page]) -> Result<(), String> {
    let shown = folder.display();
    let advice = "Write another path: `-o PATH`";
    if folder.exists() && !folder.is_dir() {
        return Err(format!(
            "cannot put the site at `{shown}`: it is not a folder. {advice}"
        ));
    }
    for page in pages {
        let path = folder.join(&page.name);
        // A link to nowhere is somebody's file too.
        if fs::symlink_metadata(&path).is_ok() && !is_own(&path) {
            return Err(format!(
                "cannot put the site at `{shown}`: `{}` there was not made by `dzyga doc`. {advice}",
                page.name
            ));
        }
    }
    let failed = |path: &Path, error: io::Error| {
        let path = path.display();
        format!("could not write `{path}`: {error}")
    };
    fs::create_dir_all(folder).map_err(|error| failed(folder, error))?;
    // Old pages go first: on some systems `Http.html` and `HTTP.html` are the same file.
    for path in old_pages(folder, pages).map_err(|error| failed(folder, error))? {
        fs::remove_file(&path).map_err(|error| failed(&path, error))?;
    }
    for page in pages {
        let path = folder.join(&page.name);
        fs::write(&path, &page.text).map_err(|error| failed(&path, error))?;
    }
    Ok(())
}

/// Pages of an earlier site that the new one does not have.
fn old_pages(folder: &Path, pages: &[Page]) -> io::Result<Vec<PathBuf>> {
    let mut old = Vec::new();
    for file in fs::read_dir(folder)? {
        let file = file?;
        let name = file.file_name();
        let is_page = Path::new(&name)
            .extension()
            .is_some_and(|end| end == "html");
        let is_new = pages.iter().any(|page| name == *page.name);
        if is_page && !is_new && file.file_type()?.is_file() && is_own(&file.path()) {
            old.push(file.path());
        }
    }
    Ok(old)
}

/// Whether `dzyga doc` has made this file: all its files start with a mark.
fn is_own(path: &Path) -> bool {
    let is_file = fs::metadata(path).is_ok_and(|data| data.is_file());
    is_file
        && fs::read(path).is_ok_and(|text| {
            html::MARKS
                .iter()
                .any(|mark| text.starts_with(mark.as_bytes()))
        })
}

/// One open declaration.
pub struct Item<'d, 'a> {
    pub(super) entry: &'d Entry<'a>,
    pub kind: &'static str,
    pub name: String,
    /// The type or the module around.
    pub outer: Option<&'d str>,
    /// The first line of `dzyga doc`.
    pub signature: String,
    pub comment: Option<Comment>,
    pub raises: Vec<String>,
    pub requires: Vec<String>,
    pub ensures: Vec<String>,
    pub invariants: Vec<String>,
    pub includes: Vec<String>,
    pub is_abstract: bool,
    /// What to write after `use` to see it.
    pub needs: Option<&'a str>,
    /// The path from the root of the project.
    pub file: String,
    pub line: usize,
}

impl<'a> Docs<'a> {
    /// Everything open in the order of the files, without spins.
    fn items(&self, root: &Path) -> Vec<Item<'_, 'a>> {
        let open = self.entries.iter().filter(|entry| !entry.is_closed());
        let open = open.filter(|entry| self.sources.spin(entry.place).is_none());
        // `extend` of a type that nobody sees.
        let open = open.filter(|entry| {
            let mut around = self.named(&entry.declared.outer);
            !around.any(|one| one.is_type() && one.is_closed())
        });
        open.map(|entry| self.item(entry, root)).collect()
    }

    fn item<'d>(&'d self, entry: &'d Entry<'a>, root: &Path) -> Item<'d, 'a> {
        let kind = entry.declared.kind;
        let def = match kind {
            DeclaredKind::Function(def) => Some(def),
            DeclaredKind::Method(method) => Some(&method.def),
            _ => None,
        };
        let class = match kind {
            DeclaredKind::Class(class) => Some(class),
            _ => None,
        };
        let contracts = def.map_or(&[][..], |def| &def.contracts);
        let conditions = |contracts: &[Contract], kind| {
            let right = contracts.iter().filter(|one| one.kind == kind);
            right.map(|one| self.code(one.condition.span)).collect()
        };
        let includes = class.map_or(&[][..], |class| &class.includes);
        let includes = includes.iter().map(|include| {
            let args = include.args.iter().map(|ty| self.code(ty.span));
            let args = args.collect::<Vec<_>>().join(", ");
            let name = include.mixin.path.join("::");
            if args.is_empty() {
                name
            } else {
                format!("{name}({args})")
            }
        });
        let outer = &entry.declared.outer;
        let (line, _) = self.sources.line_col(entry.place);
        Item {
            entry,
            kind: word(kind),
            name: entry.full_name(),
            outer: (!outer.is_empty()).then_some(outer),
            signature: if entry.is_type() {
                self.title(entry)
            } else {
                self.signature(entry, &entry.full_name())
            },
            comment: self.comment(entry),
            raises: self.raises(entry),
            requires: conditions(contracts, ContractKind::Requires),
            ensures: conditions(contracts, ContractKind::Ensures),
            invariants: conditions(
                class.map_or(&[][..], |class| &class.invariants),
                ContractKind::Invariant,
            ),
            includes: includes.collect(),
            is_abstract: matches!(kind, DeclaredKind::Method(method) if method.is_abstract),
            needs: self.needs(kind),
            file: from_root(&self.sources.file(entry.place).name, root),
            line,
        }
    }

    /// `TimeUnits` for a method from `extend Int as TimeUnits`.
    fn needs(&self, kind: DeclaredKind) -> Option<&'a str> {
        let DeclaredKind::Method(method) = kind else {
            return None;
        };
        let mut all = self.extensions.iter().copied();
        let extend = all.find(|one| {
            one.class
                .methods
                .iter()
                .any(|own| std::ptr::eq(own, method))
        });
        extend?.name.as_ref().map(|name| &*name.name)
    }
}

fn word(kind: DeclaredKind) -> &'static str {
    match kind {
        DeclaredKind::Function(_) => "function",
        DeclaredKind::Method(_) => "method",
        // `single actor` is in the signature.
        DeclaredKind::Class(class) if class.kind == ClassKind::Actor => "actor",
        DeclaredKind::Class(class) => word_of(class),
        DeclaredKind::Enum(_) => "enum",
        DeclaredKind::Module(_) => "module",
        DeclaredKind::Decorator(_) => "decorator",
        DeclaredKind::Field(_) => "field",
        DeclaredKind::Variant(_) => "variant",
        DeclaredKind::Macro(_) => "macro",
        DeclaredKind::Const(_) => "constant",
        DeclaredKind::TypeName(_) => "type",
    }
}

/// The path from the root for a file that is named from the current folder.
fn from_root(name: &str, root: &Path) -> String {
    let mut path = fs::canonicalize(".").unwrap_or_default();
    for part in Path::new(name).components() {
        match part {
            Component::ParentDir => {
                path.pop();
            }
            part => path.push(part),
        }
    }
    let Ok(path) = path.strip_prefix(root) else {
        return name.to_string();
    };
    let parts = path.iter().map(|part| part.to_string_lossy());
    parts.collect::<Vec<_>>().join("/")
}
