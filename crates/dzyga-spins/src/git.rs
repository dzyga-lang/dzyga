//! Downloads through the `git` command. Repositories are made by other people, so nothing from them
//! is run, and their files are written here and not by `git`: it would call filters and follow links.

use std::collections::HashMap;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use dzyga_syntax::{Version, is_same_address};

use crate::cache::{Cache, Draft};
use crate::lock::{Dynamic, Lock, Locked, is_hash};

/// What `git` can go to the network with. `ext::` would run a command.
const PROTOCOLS: &str = "https:ssh:file";

/// Variables of a `git` command that has called this one, for example in a hook. They tell about
/// another repository.
const FOREIGN: [&str; 9] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_SHALLOW_FILE",
    "GIT_QUARANTINE_PATH",
];

/// Why there is no version.
pub enum Problem {
    /// The version is bad, others can be good.
    Version(String),
    /// Nothing can be done.
    Stop(String),
}

/// Repositories that this command has downloaded.
pub struct Repos<'a> {
    cache: &'a mut Cache,
    /// What was installed before: a version must not become another commit.
    lock: &'a Lock,
    draft: Option<Draft>,
    /// By the address.
    repos: HashMap<String, Repo>,
    count: usize,
}

struct Repo {
    folder: PathBuf,
    /// The newest is the first. `None` until all tags are downloaded.
    versions: Option<Vec<Version>>,
}

impl<'a> Repos<'a> {
    pub fn new(cache: &'a mut Cache, lock: &'a Lock) -> Self {
        Self {
            cache,
            lock,
            draft: None,
            repos: HashMap::new(),
            count: 0,
        }
    }

    /// The folder of the downloaded spin that this one is in.
    pub fn owner(&self, folder: &Path) -> Option<PathBuf> {
        self.cache.owner(folder)
    }

    /// All versions of the spin, the newest is the first.
    pub fn versions(&mut self, name: &str, address: &str) -> Result<Vec<Version>, String> {
        if let Some(versions) = self.repos.get(address).and_then(|r| r.versions.as_ref()) {
            return Ok(versions.clone());
        }
        let folder = self.repo(address)?;
        let failed = |why: String| cannot_download(name, address, &why);
        if let Err(why) = fetch(&folder, address, "v*") {
            // `git` also fails, and does not say why, when there is nothing to take.
            let mut list = network(&folder, "ls-remote");
            list.args(["--quiet", "--tags", "--", address, "refs/tags/v*"]);
            if !output(&mut list).map_err(&failed)?.is_empty() {
                return Err(failed(why));
            }
        }
        let args = ["for-each-ref", "--format=%(refname)", "refs/tags"];
        let tags = output(git(&folder).args(args)).map_err(failed)?;
        let tags = String::from_utf8_lossy(&tags).into_owned();
        let tags = tags
            .lines()
            .filter_map(|tag| tag.strip_prefix("refs/tags/"));
        let mut versions: Vec<Version> = tags.filter_map(Version::of_tag).collect();
        versions.sort_by(|a, b| b.cmp(a));
        let repo = self.repos.get_mut(address).expect("it was just made");
        repo.versions = Some(versions.clone());
        Ok(versions)
    }

    /// Puts this version into the cache, if it is not there yet.
    pub fn load(
        &mut self,
        name: &str,
        address: &str,
        version: &Version,
    ) -> Result<(Locked, PathBuf), Problem> {
        let known = self.lock.get(name);
        let known = known
            .filter(|spin| spin.version == *version && is_same_address(&spin.address, address));
        let has_all = self
            .repos
            .get(address)
            .is_some_and(|repo| repo.versions.is_some());
        if let Some(known) = known
            && !has_all
            && let Some(folder) = self.cache.get(known)
        {
            let address = address.to_string();
            let spin = Locked {
                address,
                ..known.clone()
            };
            return Ok((spin, folder));
        }
        let repo = self.repo(address).map_err(Problem::Stop)?;
        let failed = |why: String| Problem::Stop(cannot_download(name, address, &why));
        if !has_all {
            fetch(&repo, address, &format!("v{version}")).map_err(failed)?;
        }
        let tag = format!("refs/tags/v{version}^{{commit}}");
        let args = ["rev-parse", "--verify", "--quiet", "--end-of-options", &tag];
        let commit = output(git(&repo).args(args))
            .map_err(|_| Problem::Version(format!("tag `v{version}` is not a commit")))?;
        let commit = String::from_utf8_lossy(&commit).trim().to_string();
        if !is_hash(&commit) {
            return Err(failed("git has answered something strange".to_string()));
        }
        let spin = Locked {
            name: name.to_string(),
            version: version.clone(),
            address: address.to_string(),
            commit,
            dynamic: Dynamic::No,
        };
        if let Some(known) = known.filter(|known| known.commit != spin.commit) {
            return Err(Problem::Stop(format!(
                "tag `v{version}` of `{name}` was moved to another commit: `Spinfile.lock` has {}, \
                 and {address} has {}. If this is expected, remove `{name}` from `Spinfile.lock` \
                 and run `dzyga install`",
                known.commit, spin.commit
            )));
        }
        if let Some(folder) = self.cache.get(&spin) {
            return Ok((spin, folder));
        }
        let ready = self.next_folder().map_err(Problem::Stop)?;
        write_files(&repo, &spin.commit, &ready)?;
        let kept = self.cache.keep(&ready, &spin);
        let folder = kept.map_err(|error| Problem::Stop(cannot_write(&error)))?;
        Ok((spin, folder))
    }

    /// The own empty repository for this address.
    fn repo(&mut self, address: &str) -> Result<PathBuf, String> {
        if let Some(repo) = self.repos.get(address) {
            return Ok(repo.folder.clone());
        }
        let folder = self.next_folder()?;
        // The template of the user can have hooks.
        let args = ["init", "--quiet", "--bare", "--template="];
        output(git(&folder).args(args))?;
        let repo = Repo {
            folder: folder.clone(),
            versions: None,
        };
        self.repos.insert(address.to_string(), repo);
        Ok(folder)
    }

    fn next_folder(&mut self) -> Result<PathBuf, String> {
        if self.draft.is_none() {
            let draft = self.cache.draft().map_err(|error| cannot_write(&error))?;
            self.draft = Some(draft);
        }
        let draft = self.draft.as_ref().expect("it was just made");
        self.count += 1;
        let folder = draft.0.join(self.count.to_string());
        fs::create_dir(&folder).map_err(|error| cannot_write(&error))?;
        Ok(folder)
    }
}

fn cannot_download(name: &str, address: &str, why: &str) -> String {
    format!("could not download `{name}` from {address}: {why}")
}

fn cannot_write(error: &io::Error) -> String {
    format!("could not write to the folder of downloaded spins: {error}")
}

/// `git` in this repository. It cannot ask questions and does not run anything besides programs
/// that give access: `ssh` and what the user has chosen to keep passwords.
fn git(repo: &Path) -> Command {
    let mut command = Command::new("git");
    FOREIGN.iter().for_each(|name| {
        command.env_remove(name);
    });
    let mut hooks = OsString::from("core.hooksPath=");
    hooks.push(repo.join("no hooks"));
    command
        .arg("--git-dir")
        .arg(repo)
        .arg("-c")
        .arg(hooks)
        .args(["-c", "core.fsmonitor=false"])
        .args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"])
        .env("GIT_ALLOW_PROTOCOL", PROTOCOLS)
        .env("GIT_PROTOCOL_FROM_USER", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        // An empty name means that there is no window to ask in.
        .env("GIT_ASKPASS", "")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env("GCM_INTERACTIVE", "never")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("LC_ALL", "C")
        .current_dir(repo)
        .stdin(Stdio::null());
    command
}

/// `ssh` of the user that does not ask for passwords and unknown servers.
fn quiet_ssh(repo: &Path) -> OsString {
    let from = |name: &str| env::var_os(name).filter(|value| !value.is_empty());
    let own = from("GIT_SSH_COMMAND").or_else(|| {
        // It is a path and not a command.
        let path = from("GIT_SSH")?.into_string().ok()?;
        Some(format!("'{}'", path.replace('\'', "'\\''")).into())
    });
    let own = own.or_else(|| {
        let found = output(git(repo).args(["config", "--get", "core.sshCommand"])).ok()?;
        let found = String::from_utf8(found).ok()?;
        Some(found.trim_end_matches(['\n', '\r']).into())
    });
    let mut command = own.unwrap_or_else(|| "ssh".into());
    command.push(" -o BatchMode=yes");
    command
}

/// A command that goes to another repository.
fn network(repo: &Path, name: &str) -> Command {
    let mut command = git(repo);
    command.env("GIT_SSH_COMMAND", quiet_ssh(repo)).arg(name);
    command
}

/// Takes tags without the history before them.
fn fetch(repo: &Path, address: &str, tags: &str) -> Result<(), String> {
    let mut command = network(repo, "fetch");
    command
        .args(["--quiet", "--depth=1", "--no-tags"])
        .args(["--no-recurse-submodules", "--no-auto-maintenance"])
        .arg("--")
        .arg(address)
        .arg(format!("+refs/tags/{tags}:refs/tags/{tags}"));
    output(&mut command).map(|_| ()).map_err(|why| {
        if why.contains("couldn't find remote ref") {
            format!("there is no tag `{tags}` any more")
        } else {
            why
        }
    })
}

/// Runs the command to the end. The error is what it has said.
fn output(command: &mut Command) -> Result<Vec<u8>, String> {
    let Output {
        status,
        stdout,
        stderr,
    } = command.output().map_err(|error| cannot_start(&error))?;
    if status.success() {
        return Ok(stdout);
    }
    let said = clean(&String::from_utf8_lossy(&stderr));
    Err(if said.is_empty() {
        format!("git has failed, {status}")
    } else {
        said
    })
}

fn cannot_start(error: &io::Error) -> String {
    if error.kind() == ErrorKind::NotFound {
        "the command `git` is not found, install it".to_string()
    } else {
        format!("could not start git: {error}")
    }
}

/// The last lines in one line. The server can write here too, so nothing in it can control the
/// terminal.
fn clean(said: &str) -> String {
    let lines = said.lines().map(|line| {
        let line = line.chars().filter(|c| !c.is_control()).collect::<String>();
        let line = line.trim();
        let line = line.strip_prefix("fatal: ").unwrap_or(line);
        line.to_string()
    });
    let lines: Vec<String> = lines.filter(|line| !line.is_empty()).collect();
    lines[lines.len().saturating_sub(4)..].join("; ")
}

/// Writes the files of the commit as they are in it: line ends are never changed. Links and
/// submodules are left out.
fn write_files(repo: &Path, commit: &str, to: &Path) -> Result<(), Problem> {
    let args = ["ls-tree", "-r", "-z", "--full-tree", commit];
    let list = output(git(repo).args(args)).map_err(Problem::Stop)?;
    let mut files = Vec::new();
    for entry in list.split(|b| *b == 0).filter(|entry| !entry.is_empty()) {
        let strange = || Problem::Stop("git has answered something strange".to_string());
        let tab = entry.iter().position(|b| *b == b'\t').ok_or_else(strange)?;
        let head = std::str::from_utf8(&entry[..tab]).map_err(|_| strange())?;
        let mut head = head.split(' ');
        let (mode, hash) = (head.next(), head.nth(1));
        let (mode, hash) = mode.zip(hash).ok_or_else(strange)?;
        let path = safe_path(&entry[tab + 1..]).map_err(Problem::Version)?;
        match mode {
            "100644" | "100755" | "100664" => files.push((path, hash.to_string())),
            "120000" if path.extension().is_some_and(|end| end == "dzg") => {
                let path = path.display();
                return Err(Problem::Version(format!(
                    "`{path}` is a link, and a spin from git cannot have links instead of code"
                )));
            }
            _ => {}
        }
    }
    let failed = |error: &io::Error| Problem::Stop(cannot_write(error));
    let mut reader = git(repo)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| Problem::Stop(cannot_start(&error)))?;
    let mut ask = reader.stdin.take().expect("it is a pipe");
    let mut answer = BufReader::new(reader.stdout.take().expect("it is a pipe"));
    let mut write = || {
        for (path, hash) in &files {
            let path = to.join(path);
            let text = read_file(&mut ask, &mut answer, hash)?;
            fs::create_dir_all(path.parent().expect("it is inside of a folder"))?;
            // Never over another file: names can differ only in case.
            let mut file = fs::File::create_new(&path)?;
            file.write_all(&text)?;
            // The same version is used by all projects.
            let mut rights = file.metadata()?.permissions();
            rights.set_readonly(true);
            file.set_permissions(rights)?;
        }
        Ok(())
    };
    let written = write();
    drop(ask);
    drop(answer);
    let _ = reader.wait();
    written.map_err(|error| failed(&error))
}

/// One file from `git cat-file --batch`.
fn read_file(ask: &mut impl Write, answer: &mut impl BufRead, hash: &str) -> io::Result<Vec<u8>> {
    writeln!(ask, "{hash}")?;
    ask.flush()?;
    // `HASH blob SIZE`
    let mut head = String::new();
    answer.read_line(&mut head)?;
    let mut parts = head.split_whitespace();
    let size = match (parts.next(), parts.next(), parts.next()) {
        (Some(own), Some("blob"), Some(size)) if own == hash => size.parse::<u64>().ok(),
        _ => None,
    };
    let size = size.ok_or_else(|| io::Error::other(format!("git has not given file {hash}")))?;
    let mut text = Vec::new();
    answer.take(size).read_to_end(&mut text)?;
    if text.len() as u64 != size {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    answer.read_exact(&mut [0])?;
    Ok(text)
}

/// A path that cannot lead out of the folder of the spin. `git` itself does not write such paths,
/// but a repository can be made without it. A folder `.git` would give commands to the `git` of
/// everybody who looks into the cache.
fn safe_path(path: &[u8]) -> Result<PathBuf, String> {
    let shown = String::from_utf8_lossy(path);
    let shown: String = shown.chars().filter(|c| !c.is_control()).collect();
    let is_good = |part: &str| {
        let lower = part.to_ascii_lowercase();
        let is_git = matches!(lower.trim_end_matches(['.', ' ']), ".git" | "git~1");
        let is_disk = cfg!(windows) && part.contains(':');
        !matches!(part, "" | "." | "..") && !is_git && !is_disk && !part.contains(['\\', '\0'])
    };
    let good = std::str::from_utf8(path).ok();
    let good = good.filter(|path| path.split('/').all(is_good));
    good.map(PathBuf::from)
        .ok_or_else(|| format!("a spin cannot have a file with the path `{shown}`"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_out_of_the_folder() {
        for path in [
            "../evil",
            "a/../../evil",
            "/etc/passwd",
            "a//b",
            "",
            ".",
            "./a",
            "a/..",
            ".git/config",
            "a/.GIT/hooks/x",
            ".git./config",
            "git~1/config",
            "a\\..\\b",
            "a/",
        ] {
            assert!(safe_path(path.as_bytes()).is_err(), "{path}");
        }
        assert!(safe_path(b"a\xff").is_err());
        for path in [
            "http.dzg",
            "lib/a b.dzg",
            ".gitignore",
            "..a/b..",
            "дзиґа.txt",
        ] {
            assert_eq!(safe_path(path.as_bytes()), Ok(PathBuf::from(path)));
        }
    }

    #[test]
    fn nothing_controls_the_terminal() {
        let said = "remote: \u{1b}[31mred\u{7}\r\n\nfatal: no\u{9b}access\n";
        assert_eq!(clean(said), "remote: [31mred; noaccess");
    }
}
