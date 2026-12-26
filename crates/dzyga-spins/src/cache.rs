//! The folder where downloaded spins are.

use std::env;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process;
use std::time::{Duration, SystemTime};

use crate::lock::Locked;

/// How the names of folders that are not ready yet start.
const DRAFT: &str = ".new-";
/// Nobody downloads a spin for so long.
const STALE: Duration = Duration::from_hours(24);

pub struct Cache {
    /// Folders of the spins are right here. The path is real if there is such a folder.
    root: PathBuf,
}

impl Cache {
    /// `DZYGA_CACHE` or the usual place of the system. The error says why it is not known.
    pub fn find() -> Result<Self, String> {
        let from = |name: &str| env::var_os(name).filter(|value| !value.is_empty());
        let folder = if let Some(folder) = from("DZYGA_CACHE") {
            PathBuf::from(folder)
        } else if let Some(folder) = from("XDG_CACHE_HOME") {
            Path::new(&folder).join("dzyga")
        } else if let Some(home) = env::home_dir().filter(|home| !home.as_os_str().is_empty()) {
            home.join(".cache").join("dzyga")
        } else {
            return Err(
                "there is no home folder for downloaded spins, set `DZYGA_CACHE`".to_string(),
            );
        };
        let root = folder.join("spins");
        let root = fs::canonicalize(&root)
            .or_else(|_| std::path::absolute(&root))
            .unwrap_or(root);
        Ok(Self { root })
    }

    /// Where this version of the spin has to be. Its files never change.
    fn place(&self, spin: &Locked) -> PathBuf {
        let Locked {
            version,
            address,
            commit,
            ..
        } = spin;
        self.root
            .join(format!("{}-{version}-{commit}", label(address)))
    }

    /// The folder of the spin if it is downloaded. The path is real.
    pub fn get(&self, spin: &Locked) -> Option<PathBuf> {
        let place = self.place(spin);
        let is_there = fs::symlink_metadata(&place).is_ok_and(|data| data.is_dir());
        is_there.then(|| fs::canonicalize(place).ok()).flatten()
    }

    /// The folder of the downloaded spin that this real path is in.
    pub fn owner(&self, path: &Path) -> Option<PathBuf> {
        let inside = path.strip_prefix(&self.root).ok()?;
        Some(self.root.join(inside.components().next()?))
    }

    /// An empty folder for a download, on the same disk as the ready ones.
    pub fn draft(&mut self) -> io::Result<Draft> {
        fs::create_dir_all(&self.root)?;
        self.root = fs::canonicalize(&self.root)?;
        self.remove_stale();
        let mut number = 0;
        loop {
            let name = format!("{DRAFT}{}-{number}", process::id());
            let folder = self.root.join(name);
            match fs::create_dir(&folder) {
                Ok(()) => return Ok(Draft(folder)),
                // It is left from a process with the same number.
                Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
                Err(error) => return Err(error),
            }
        }
    }

    /// What was left by commands that did not finish.
    fn remove_stale(&self) {
        for entry in fs::read_dir(&self.root).into_iter().flatten().flatten() {
            let is_draft = entry.file_name().to_string_lossy().starts_with(DRAFT);
            let saved = entry.metadata().and_then(|data| data.modified());
            let age = saved.map(|saved| SystemTime::now().duration_since(saved));
            if is_draft && matches!(age, Ok(Ok(age)) if age > STALE) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }

    /// Puts the ready folder in its place at once. Another command could have been faster, then its
    /// folder stays: the files are the same.
    pub fn keep(&self, ready: &Path, spin: &Locked) -> io::Result<PathBuf> {
        let moved = fs::rename(ready, self.place(spin));
        match self.get(spin) {
            Some(folder) => Ok(folder),
            None => Err(moved.err().unwrap_or(ErrorKind::NotFound.into())),
        }
    }
}

/// A folder that disappears together with the value.
pub struct Draft(pub PathBuf);

impl Drop for Draft {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The name of the repository, for people.
fn label(address: &str) -> String {
    let address = address.trim_end_matches('/');
    let address = address.strip_suffix(".git").unwrap_or(address);
    let last = address.rsplit(['/', ':']).next().unwrap_or_default();
    let is_plain = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    let label: String = last.chars().filter(is_plain).take(40).collect();
    if label.is_empty() {
        "spin".to_string()
    } else {
        label
    }
}

#[cfg(test)]
mod tests {
    use super::label;

    #[test]
    fn labels() {
        for (address, expected) in [
            ("https://example.com/dzyga-http.git", "dzyga-http"),
            ("git@example.com:http/", "http"),
            ("file:///srv/..", "spin"),
            ("https://example.com/~a%2f..%2fb", "a2f2fb"),
        ] {
            assert_eq!(label(address), expected);
        }
    }
}
