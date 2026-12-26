//! One version of every spin that suits everybody.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use dzyga_syntax::{
    Needed, Origin, Sources, Version, is_same_address, parse_spinfile, parse_spinspec_at,
};

use crate::cache::Cache;
use crate::git::{Problem, Repos};
use crate::lock::{Lock, Locked};

/// What to install.
pub struct Request<'a> {
    /// The project, and after it the members of its repository.
    pub projects: &'a [Asker],
    /// Versions from here come first.
    pub lock: &'a Lock,
    pub update: Update,
}

/// A project that needs spins.
pub struct Asker {
    /// The path from the root of the repository, empty for the root itself.
    pub name: String,
    /// The real path.
    pub folder: PathBuf,
    /// Spins from its `Spinfile`.
    pub spins: Vec<Needed>,
}

/// Which spins take new versions even if the old ones are good.
pub enum Update {
    Nothing,
    All,
    Names(Vec<String>),
}

pub struct Chosen {
    /// All these spins are in the cache.
    pub lock: Lock,
    /// Newer versions that cannot be used, and why.
    pub skipped: Vec<String>,
}

/// Chooses versions and downloads them. Takes the newest version of every spin, and an older one if
/// the others do not agree with the newest. Versions from the lock file change only if there is no
/// other way. The error is for a person.
pub fn choose(request: &Request, cache: &mut Cache) -> Result<Chosen, String> {
    let root = request.projects.first();
    let forced = root.into_iter().flat_map(|root| &root.spins);
    let forced = forced.filter(|spin| spin.is_forced);
    let is_held = |name: &String| match &request.update {
        Update::Nothing => true,
        Update::All => false,
        Update::Names(names) => !names.contains(name),
    };
    let locked = request.lock.spins.iter().map(|spin| spin.name.clone());
    let mut search = Search {
        request,
        held: locked.filter(is_held).collect(),
        forced: forced.map(|spin| spin.name.clone()).collect(),
        repos: Repos::new(cache, request.lock),
        broken: BTreeMap::new(),
    };
    let state = loop {
        let mut state = State::default();
        for (i, project) in request.projects.iter().enumerate() {
            let by = match i {
                0 if request.projects.len() == 1 => By::Project("the project"),
                0 => By::Project("the root"),
                _ => By::Member(project.name.clone()),
            };
            search.ask(&mut state, by, &project.folder, &project.spins);
            state.folders.insert(project.folder.clone());
        }
        match search.solve(state) {
            Ok(state) => break state,
            Err(Failure::Stop(message)) => return Err(message),
            Err(Failure::Clash { message, about }) => {
                let count = search.held.len();
                search.held.retain(|name| !about.contains(name));
                if search.held.len() == count {
                    return Err(message);
                }
            }
        }
    };
    let mut lock = Lock::default();
    for taken in state.taken.into_values() {
        if let Taken::Git(spin) = taken {
            lock.spins.push(spin);
        }
    }
    let mut skipped = Vec::new();
    for ((name, version), why) in &search.broken {
        if lock.get(name).is_some_and(|spin| spin.version < *version) {
            skipped.push(format!("skipped `{name}` {version}: {why}"));
        }
    }
    Ok(Chosen { lock, skipped })
}

/// Building a crate runs its `build.rs` and macros, so nobody builds what was downloaded.
pub const NO_RUST: &str = "not supported yet: a spin from git with functions in Rust, building them \
                           runs the code of other people. Take it from a folder: \
                           `spin \"http\", path: \"../http\"`";

/// Who asks for a spin.
#[derive(Clone, Debug, PartialEq, Eq)]
enum By {
    /// What to call it.
    Project(&'static str),
    /// Another project of the repository.
    Member(String),
    /// A spin from a folder. The second name is the spin from git that has brought it here.
    Folder(String, Option<String>),
    Git(String, Version),
}

impl By {
    /// The spin whose other version could ask for something else.
    fn owner(&self) -> Option<&String> {
        match self {
            Self::Project(_) | Self::Member(_) => None,
            Self::Folder(_, owner) => owner.as_ref(),
            Self::Git(name, _) => Some(name),
        }
    }
}

impl fmt::Display for By {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Project(name) => f.write_str(name),
            Self::Member(name) | Self::Folder(name, _) => write!(f, "`{name}`"),
            Self::Git(name, version) => write!(f, "`{name}` {version}"),
        }
    }
}

#[derive(Clone)]
struct Ask {
    by: By,
    /// Where the `Spinfile` is.
    folder: PathBuf,
    needed: Needed,
}

#[derive(Clone)]
enum Taken {
    Folder,
    Git(Locked),
}

#[derive(Clone, Default)]
struct State {
    asks: Vec<Ask>,
    /// How many of them are already looked at.
    done: usize,
    taken: BTreeMap<String, Taken>,
    /// Folders whose `Spinfile`s have already asked.
    folders: BTreeSet<PathBuf>,
}

impl State {
    fn asks_for(&self, name: &str) -> impl Iterator<Item = &Ask> {
        self.asks.iter().filter(move |ask| ask.needed.name == name)
    }
}

enum Failure {
    /// Other versions will not help.
    Stop(String),
    Clash {
        /// Empty if one of these spins is held: then the search goes on without holding it.
        message: String,
        /// Only another version of one of these spins can help.
        about: BTreeSet<String>,
    },
}

struct Search<'a> {
    request: &'a Request<'a>,
    /// Spins that can only have the version from the lock file.
    held: BTreeSet<String>,
    /// Spins that the project has chosen for everybody.
    forced: BTreeSet<String>,
    repos: Repos<'a>,
    /// Versions that cannot be used.
    broken: BTreeMap<(String, Version), String>,
}

impl Search<'_> {
    fn ask(&self, state: &mut State, by: By, folder: &Path, spins: &[Needed]) {
        for needed in spins {
            if !matches!(by, By::Project(_)) && self.forced.contains(&needed.name) {
                continue;
            }
            state.asks.push(Ask {
                by: by.clone(),
                folder: folder.to_path_buf(),
                needed: needed.clone(),
            });
        }
    }

    /// Takes a version for everything that is asked for.
    fn solve(&mut self, mut state: State) -> Result<State, Failure> {
        while let Some(ask) = state.asks.get(state.done) {
            let Ask { by, folder, needed } = ask.clone();
            let name = &needed.name;
            match (state.taken.get(name), &needed.from) {
                (None, Origin::Git(address)) => return self.take(&state, name, address),
                // The same name for two folders is an error with a place in `Spinfile`. It is found
                // later, like everything else that is wrong with folders.
                (Some(Taken::Folder), Origin::Path(_)) if self.request.projects.len() == 1 => {}
                (None | Some(Taken::Folder), Origin::Path(path)) => {
                    let owner = self.repos.owner(&folder);
                    let found = fs::canonicalize(folder.join(path)).ok();
                    // A spin from git cannot make this command read other folders.
                    let is_own = |found: &PathBuf| owner.is_none_or(|own| found.starts_with(own));
                    if let Some(folder) = found.filter(is_own) {
                        state.taken.insert(name.clone(), Taken::Folder);
                        state.done += 1;
                        if !state.folders.insert(folder.clone()) {
                            continue;
                        }
                        let text = fs::read_to_string(folder.join("Spinfile"));
                        let spins = parse_spinfile(&text.unwrap_or_default());
                        let spins = spins.unwrap_or_default().spins;
                        let by = By::Folder(name.clone(), by.owner().cloned());
                        self.ask(&mut state, by, &folder, &spins);
                        continue;
                    }
                }
                (Some(Taken::Git(spin)), Origin::Git(address)) if suits(spin, address, &needed) => {
                }
                _ => return Err(self.clash(&state, name)),
            }
            state.done += 1;
        }
        Ok(state)
    }

    /// Takes a version of a spin that has none yet, and then everything else.
    fn take(&mut self, state: &State, name: &str, address: &str) -> Result<State, Failure> {
        let asks: Vec<&Ask> = state.asks_for(name).collect();
        let is_same = |ask: &&Ask| matches!(&ask.needed.from, Origin::Git(own) if is_same_address(own, address));
        if !asks.iter().all(is_same) {
            return Err(self.clash(state, name));
        }
        let is_good = |version: &Version| asks.iter().all(|ask| accepts(&ask.needed, version));
        let is_held = self.held.contains(name);
        let is_kept = match &self.request.update {
            Update::Nothing => true,
            Update::All => false,
            Update::Names(names) => !names.iter().any(|own| own == name),
        };
        let locked = self.request.lock.get(name).filter(|spin| {
            is_kept && is_same_address(&spin.address, address) && is_good(&spin.version)
        });
        let locked = locked.map(|spin| spin.version.clone());
        let mut about: BTreeSet<String> = asks
            .iter()
            .filter_map(|ask| ask.by.owner().cloned())
            .collect();
        let mut first = None;
        // The list of versions is downloaded only if the version from the lock file is not enough.
        let mut others = None;
        let mut next = locked.clone();
        loop {
            let version = match next.take() {
                Some(version) => version,
                None if is_held => break,
                None => {
                    if others.is_none() {
                        let all = self.repos.versions(name, address).map_err(Failure::Stop)?;
                        let good = all.into_iter().filter(|version| is_good(version));
                        let good = good.filter(|version| Some(version) != locked.as_ref());
                        others = Some(good.collect::<Vec<_>>().into_iter());
                    }
                    match others.as_mut().and_then(Iterator::next) {
                        Some(version) => version,
                        None => break,
                    }
                }
            };
            let Some((spin, folder, spins)) = self.open(name, address, &version)? else {
                continue;
            };
            let mut state = state.clone();
            state.taken.insert(name.to_string(), Taken::Git(spin));
            state.done += 1;
            let by = By::Git(name.to_string(), version);
            self.ask(&mut state, by, &folder, &spins);
            match self.solve(state) {
                Err(Failure::Clash {
                    message,
                    about: mut others,
                }) => {
                    if !others.remove(name) {
                        let about = others;
                        return Err(Failure::Clash { message, about });
                    }
                    about.append(&mut others);
                    first.get_or_insert(message);
                }
                done => return done,
            }
        }
        match first {
            Some(message) => {
                if is_held {
                    about.insert(name.to_string());
                }
                Err(Failure::Clash { message, about })
            }
            None => Err(self.clash(state, name)),
        }
    }

    /// Downloads the version and reads what it needs. `None` if it cannot be used.
    fn open(
        &mut self,
        name: &str,
        address: &str,
        version: &Version,
    ) -> Result<Option<(Locked, PathBuf, Vec<Needed>)>, Failure> {
        let key = (name.to_string(), version.clone());
        if self.broken.contains_key(&key) {
            return Ok(None);
        }
        let why = match self.repos.load(name, address, version) {
            Ok((spin, folder)) => match read(name, version, &folder) {
                Ok(spins) => return Ok(Some((spin, folder, spins))),
                Err(why) => why,
            },
            Err(Problem::Version(why)) => why,
            Err(Problem::Stop(message)) => return Err(Failure::Stop(message)),
        };
        self.broken.insert(key, why);
        Ok(None)
    }

    /// There is no version of this spin for everybody.
    fn clash(&mut self, state: &State, name: &str) -> Failure {
        let asks: Vec<&Ask> = state.asks_for(name).collect();
        let mut about: BTreeSet<String> = asks
            .iter()
            .filter_map(|ask| ask.by.owner().cloned())
            .collect();
        // Another version of the spin itself can suit too, if one is taken already.
        about.insert(name.to_string());
        if !about.is_disjoint(&self.held) {
            let message = String::new();
            return Failure::Clash { message, about };
        }
        let message = match self.explain(state, name, &asks) {
            Ok(message) => message,
            Err(message) => return Failure::Stop(message),
        };
        Failure::Clash { message, about }
    }

    fn explain(&mut self, state: &State, name: &str, asks: &[&Ask]) -> Result<String, String> {
        let first = asks.iter().find_map(|ask| match &ask.needed.from {
            Origin::Git(address) => Some(address),
            Origin::Path(_) => None,
        });
        let address = first.expect("folders alone have no versions");
        let is_same = |ask: &&Ask| matches!(&ask.needed.from, Origin::Git(own) if is_same_address(own, address));
        if !asks.iter().all(is_same) {
            let mut lines = vec![format!("spin `{name}` is taken from different places:")];
            for ask in asks {
                let from = match &ask.needed.from {
                    Origin::Git(address) => address.clone(),
                    Origin::Path(path) => format!("folder `{path}`"),
                };
                lines.push(format!("  {}: {from}", ask.by));
            }
            let who = self.who();
            lines.push(format!(
                "choose one of them for everybody in the `Spinfile` of {who}: \
                 `spin \"{name}\", git: \"{address}\", force: true`"
            ));
            return Ok(lines.join("\n"));
        }
        let versions = self.repos.versions(name, address)?;
        if versions.is_empty() {
            return Ok(format!(
                "spin `{name}` has no versions: a version is a tag like `v1.2.0`, and there are no \
                 such tags in {address}"
            ));
        }
        let broken = versions.iter().filter_map(|version| {
            let why = self.broken.get(&(name.to_string(), version.clone()))?;
            Some(format!("  {version}: {why}"))
        });
        let broken: Vec<String> = broken.collect();
        let mut lines = Vec::new();
        if let [ask] = asks {
            lines.push(match &ask.needed.version {
                Some((wanted, _)) => format!("{} asks for `{name}` `{wanted}`", ask.by),
                None => format!("{} asks for `{name}`", ask.by),
            });
            lines[0] += if broken.is_empty() {
                ", and there is no such version"
            } else {
                ", and its versions cannot be used:"
            };
        } else {
            lines.push(format!("no version of `{name}` suits everybody:"));
            for ask in asks {
                lines.push(match &ask.needed.version {
                    Some((wanted, _)) => format!("  {} asks for `{wanted}`", ask.by),
                    None => format!("  {} asks for any", ask.by),
                });
            }
            if !broken.is_empty() {
                lines.push("these versions cannot be used:".to_string());
            }
        }
        lines.extend(broken);
        lines.push(format!("versions of `{name}`: {}", list(&versions)));
        if versions.iter().all(Version::is_pre) {
            lines.push(format!(
                "a version with `-` is not taken by itself, ask for it: \
                 `spin \"{name}\", \"{}\", git: \"{address}\"`",
                versions[0]
            ));
            return Ok(lines.join("\n"));
        }
        if asks.len() > 1 {
            for ask in asks {
                lines.extend(self.newer(state, &ask.by, name));
            }
            let newest = versions.iter().find(|version| !version.is_pre());
            let newest = newest.expect("it was checked above");
            let who = self.who();
            lines.push(format!(
                "{who} can choose for everybody in its `Spinfile`: \
                 `spin \"{name}\", \"{newest}\", git: \"{address}\", force: true`"
            ));
        }
        Ok(lines.join("\n"))
    }

    /// Whose `Spinfile` chooses for everybody.
    fn who(&self) -> &'static str {
        if self.request.projects.len() == 1 {
            "the project"
        } else {
            "the root of the repository"
        }
    }

    /// Whether an update of the one who asks could help.
    fn newer(&mut self, state: &State, by: &By, name: &str) -> Option<String> {
        let owner = by.owner()?;
        let Some(Taken::Git(spin)) = state.taken.get(owner) else {
            return None;
        };
        let versions = self.repos.versions(owner, &spin.address).ok()?;
        let newest = versions.into_iter().find(|version| !version.is_pre())?;
        if newest <= spin.version {
            return None;
        }
        let (_, _, spins) = self.open(owner, &spin.address, &newest).ok()??;
        let needed = spins.iter().find(|spin| spin.name == name);
        let what = match needed.map(|needed| &needed.version) {
            Some(Some((wanted, _))) => format!("asks for `{wanted}`"),
            Some(None) => "asks for any".to_string(),
            None => format!("does not ask for `{name}` itself"),
        };
        Some(format!("`{owner}` {newest} is out, it {what}"))
    }
}

fn accepts(needed: &Needed, version: &Version) -> bool {
    match &needed.version {
        Some((wanted, _)) => wanted.accepts(version),
        None => !version.is_pre(),
    }
}

/// Whether this version is what the command asks for.
fn suits(spin: &Locked, address: &str, needed: &Needed) -> bool {
    is_same_address(&spin.address, address) && accepts(needed, &spin.version)
}

impl Locked {
    /// Whether the `spin` command agrees to this version.
    pub fn suits(&self, needed: &Needed) -> bool {
        matches!(&needed.from, Origin::Git(address) if suits(self, address, needed))
    }
}

/// The newest ones.
fn list(versions: &[Version]) -> String {
    const MANY: usize = 10;
    let shown: Vec<String> = versions.iter().take(MANY).map(Version::to_string).collect();
    let more = versions.len().saturating_sub(MANY);
    let end = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    shown.join(", ") + &end
}

/// What the downloaded version needs. The error says why it cannot be used.
fn read(name: &str, version: &Version, folder: &Path) -> Result<Vec<Needed>, String> {
    let read = |file: &str| {
        fs::read_to_string(folder.join(file)).map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => format!("it has no `{file}`"),
            _ => format!("could not read its `{file}`: {error}"),
        })
    };
    let place = |file: &str, text: String, errors: Vec<dzyga_syntax::Error>| {
        let sources = Sources::one(file, text);
        let error = &errors[0];
        let (line, column) = sources.line_col(error.span.start);
        format!("{file}:{line}:{column}: {}", error.message)
    };
    let text = read("Spinfile")?;
    let spinfile = parse_spinfile(&text).map_err(|errors| place("Spinfile", text, errors))?;
    if spinfile.rust.is_some() {
        return Err(NO_RUST.to_string());
    }
    let file = format!("{name}.spinspec");
    let text = read(&file)?;
    let spec = parse_spinspec_at(&text, 0).map_err(|errors| place(&file, text, errors))?;
    if spec.name != name {
        return Err(format!("`{file}` has the name `{}`", spec.name));
    }
    if spec.version != *version {
        return Err(format!(
            "tag `v{version}` has version {} in `{file}`",
            spec.version
        ));
    }
    Ok(spinfile.spins)
}
