//! Files that macros read.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The folder where macros can read files. Every file is read once.
#[derive(Debug, Default)]
pub struct Files {
    /// The root of the project or the folder of the only file. `None` if there are only files
    /// that were read before.
    folder: Option<PathBuf>,
    /// By the path as the macro wrote it: the text or why there is none.
    read: Mutex<BTreeMap<String, Text>>,
    /// Stops the macro that is running, see `stop_with`.
    pub(crate) stop: Arc<AtomicBool>,
}

pub type Text = Result<String, String>;

impl Files {
    pub fn new(folder: &Path) -> Self {
        Self {
            folder: Some(folder.to_path_buf()),
            read: Mutex::default(),
            stop: Arc::default(),
        }
    }

    /// Files that somebody has already read, there will be no others.
    pub fn ready(read: BTreeMap<String, Text>) -> Self {
        Self {
            folder: None,
            read: Mutex::new(read),
            stop: Arc::default(),
        }
    }

    /// When somebody sets this flag, the macro that is running stops with an error, and the flag
    /// is cleared.
    pub fn stop_with(&mut self, flag: Arc<AtomicBool>) {
        self.stop = flag;
    }

    /// What was read.
    pub fn texts(&self) -> BTreeMap<String, Text> {
        self.known().clone()
    }

    /// The files that macros have read and where they are. One that was not found is here too.
    pub fn places(&self) -> Vec<(PathBuf, String)> {
        let read = self.known();
        let found = read.keys().filter_map(|path| {
            let place = place(self.folder.as_deref()?, path)?;
            Some((place, path.clone()))
        });
        found.collect()
    }

    /// Whether the file still has the text that macros got.
    pub fn is_same(&self, path: &str) -> bool {
        self.known().get(path) == Some(&self.read_new(path))
    }

    pub fn read(&self, path: &str) -> Text {
        if let Some(text) = self.known().get(path) {
            return text.clone();
        }
        let text = self.read_new(path);
        let mut read = self.known();
        read.insert(path.to_string(), text.clone());
        text
    }

    fn known(&self) -> MutexGuard<'_, BTreeMap<String, Text>> {
        self.read.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn read_new(&self, path: &str) -> Text {
        let outside = || {
            format!("a macro can only read files of the project, `{path}` is outside of its folder")
        };
        let Some(folder) = &self.folder else {
            return Err(format!("could not read `{path}`"));
        };
        let place = place(folder, path).ok_or_else(outside)?;
        let failed = |error: std::io::Error| {
            let reason = match error.kind() {
                ErrorKind::NotFound => "no such file".to_string(),
                ErrorKind::PermissionDenied => "access denied".to_string(),
                ErrorKind::IsADirectory => "it is a directory".to_string(),
                ErrorKind::InvalidData => "it is not UTF-8 text".to_string(),
                _ => error.to_string(),
            };
            format!("could not read `{path}`: {reason}")
        };
        // A link can lead anywhere.
        let real = fs::canonicalize(&place).map_err(failed)?;
        let root = fs::canonicalize(folder).map_err(failed)?;
        if !real.starts_with(root) {
            return Err(outside());
        }
        // Reading a pipe might never end.
        if !real.is_file() && !real.is_dir() {
            return Err(format!("could not read `{path}`: it is not a regular file"));
        }
        fs::read_to_string(real).map_err(failed)
    }
}

/// Where the file is. `None` if it is above the folder.
fn place(folder: &Path, path: &str) -> Option<PathBuf> {
    let mut place = PathBuf::new();
    for part in folder.join(path).components() {
        match part {
            Component::ParentDir => {
                place.pop();
            }
            Component::CurDir => {}
            part => place.push(part),
        }
    }
    place.starts_with(folder).then_some(place)
}
