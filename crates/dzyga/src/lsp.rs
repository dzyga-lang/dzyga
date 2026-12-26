//! The `dzyga lsp` command: a language server. The editor sends the text of open files, and gets
//! errors, places of declarations and descriptions.

pub mod json;
pub mod locals;
mod place;
mod program;
mod wire;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::Duration;

use dzyga_fmt::Formatted;
use dzyga_syntax::Span;

use crate::fmt::Around;
use crate::project::find_root;
use json::{Json, object};
use program::{Answer, Problem, Program};
use wire::Message;

/// While a person types faster than this, nothing is checked.
const PAUSE: Duration = Duration::from_millis(150);

// Codes of errors in JSON-RPC and in the protocol.
const PARSE_ERROR: i32 = -32700;
const INVALID_REQUEST: i32 = -32600;
const METHOD_NOT_FOUND: i32 = -32601;
const NOT_INITIALIZED: i32 = -32002;

/// Talks to the editor until it says `exit` and returns the exit code.
pub fn serve() -> Result<u8, ()> {
    let (sender, messages) = channel();
    // It ends together with the process: a read from the input cannot be stopped.
    thread::spawn(move || {
        let input = &mut io::stdin().lock();
        loop {
            let message = wire::read(input);
            let is_last = !matches!(message, Ok(Some(_)));
            if sender.send(message).is_err() || is_last {
                return;
            }
        }
    });
    let mut server = Server::new(io::stdout());
    loop {
        let message = if server.is_stale() {
            match messages.recv_timeout(PAUSE) {
                Err(RecvTimeoutError::Timeout) => {
                    server.check().map_err(lost)?;
                    continue;
                }
                message => message.ok(),
            }
        } else {
            messages.recv().ok()
        };
        let message = match message {
            Some(Ok(message)) => message,
            Some(Err(error)) => {
                eprintln!("dzyga: could not read a message of the editor: {error}");
                None
            }
            None => None,
        };
        let Some(message) = message else {
            return Ok(server.exit_code());
        };
        if server.take(message).map_err(lost)? {
            return Ok(server.exit_code());
        }
    }
}

fn lost(error: io::Error) {
    eprintln!("dzyga: could not answer the editor: {error}");
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    New,
    Works,
    Stopped,
}

/// A file that is open in the editor.
struct Document {
    text: String,
    /// The path the way the editor writes it. A tab without a file has its address here.
    given: PathBuf,
    /// The real path.
    path: PathBuf,
    is_file: bool,
}

/// What is checked together.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    /// A project by its root.
    Project(PathBuf),
    /// One file by its real path.
    File(PathBuf),
}

struct Server<W> {
    out: W,
    stage: Stage,
    /// The editor can tell about changes on the disk if it is asked to.
    can_watch: bool,
    /// By the address.
    documents: BTreeMap<String, Document>,
    programs: BTreeMap<Key, Program>,
    /// Programs to check.
    stale: BTreeSet<Key>,
    /// What every program has found, by the addresses of files. A file of a spin can have problems
    /// from several programs.
    shown: BTreeMap<Key, BTreeMap<String, Vec<Json>>>,
}

impl<W: Write> Server<W> {
    fn new(out: W) -> Self {
        Self {
            out,
            stage: Stage::New,
            can_watch: false,
            documents: BTreeMap::new(),
            programs: BTreeMap::new(),
            stale: BTreeSet::new(),
            shown: BTreeMap::new(),
        }
    }

    fn is_stale(&self) -> bool {
        !self.stale.is_empty()
    }

    /// `exit` before `shutdown` means that something went wrong.
    fn exit_code(&self) -> u8 {
        if self.stage == Stage::Stopped { 0 } else { 1 }
    }

    fn send(&mut self, pairs: Vec<(&str, Json)>) -> io::Result<()> {
        let mut message = vec![("jsonrpc".to_string(), Json::from("2.0"))];
        message.extend(pairs.into_iter().map(|(key, value)| (key.into(), value)));
        wire::write(&mut self.out, &Json::Object(message))
    }

    fn fail(&mut self, id: Json, code: i32, text: &str) -> io::Result<()> {
        let code = Json::Number(code.into());
        let error = object([("code", code), ("message", text.into())]);
        self.send(vec![("id", id), ("error", error)])
    }

    /// Handles one message. `true` if it was `exit`.
    fn take(&mut self, message: Message) -> io::Result<bool> {
        let Message::Json(message) = message else {
            self.fail(Json::Null, PARSE_ERROR, "the message is not JSON")?;
            return Ok(false);
        };
        let params = message.get("params");
        let is_request = matches!(message, Json::Object(_)) && *message.get("id") != Json::Null;
        let Some(method) = message.get("method").text() else {
            // An answer to our own request has no method.
            let is_answer =
                is_request && (*message.get("error") != Json::Null || message.has("result"));
            if !is_answer {
                self.fail(
                    message.get("id").clone(),
                    INVALID_REQUEST,
                    "the message has no `method`",
                )?;
            }
            return Ok(false);
        };
        if !is_request {
            if method == "exit" {
                return Ok(true);
            }
            if self.stage == Stage::Works {
                self.notice(method, params)?;
            }
            return Ok(false);
        }
        let id = message.get("id").clone();
        match (self.stage, method) {
            (Stage::New, "initialize") => {
                self.stage = Stage::Works;
                let watched = params.get("capabilities").get("workspace");
                let watched = watched.get("didChangeWatchedFiles");
                self.can_watch = *watched.get("dynamicRegistration") == Json::Bool(true);
                self.send(vec![("id", id), ("result", abilities())])?;
            }
            (Stage::New, _) => {
                self.fail(id, NOT_INITIALIZED, "`initialize` must come first")?;
            }
            (Stage::Stopped, _) => {
                self.fail(id, INVALID_REQUEST, "the server has been shut down")?;
            }
            (Stage::Works, "initialize") => {
                self.fail(id, INVALID_REQUEST, "`initialize` has already come")?;
            }
            (Stage::Works, "shutdown") => {
                self.stage = Stage::Stopped;
                self.stale.clear();
                self.send(vec![("id", id), ("result", Json::Null)])?;
            }
            (Stage::Works, "textDocument/definition") => {
                self.check()?;
                let result = self.look(params).map_or(Json::Null, |answer| {
                    let places = answer.places.into_iter();
                    let places =
                        places.map(|(uri, range)| object([("uri", uri.into()), ("range", range)]));
                    Json::List(places.collect())
                });
                self.send(vec![("id", id), ("result", result)])?;
            }
            (Stage::Works, "textDocument/hover") => {
                self.check()?;
                let hover = self.look(params).and_then(|answer| {
                    let text =
                        object([("kind", "markdown".into()), ("value", answer.text?.into())]);
                    Some(object([("contents", text), ("range", answer.word)]))
                });
                self.send(vec![("id", id), ("result", hover.unwrap_or(Json::Null))])?;
            }
            (Stage::Works, "textDocument/formatting") => {
                let edits = self.format(params).unwrap_or_default();
                self.send(vec![("id", id), ("result", Json::List(edits))])?;
            }
            _ => {
                let text = format!("the server does not know `{method}`");
                self.fail(id, METHOD_NOT_FOUND, &text)?;
            }
        }
        Ok(false)
    }

    /// A message without an answer.
    fn notice(&mut self, method: &str, params: &Json) -> io::Result<()> {
        let document = params.get("textDocument");
        let uri = document.get("uri").text();
        match (method, uri) {
            ("initialized", _) if self.can_watch => {
                let watchers = ["**/*.dzg", "**/Spinfile", "**/Spinfile.lock"];
                let watchers = watchers.map(|glob| object([("globPattern", glob.into())]));
                let options = object([("watchers", Json::List(watchers.into()))]);
                let method = "workspace/didChangeWatchedFiles";
                let one = object([
                    ("id", "files".into()),
                    ("method", method.into()),
                    ("registerOptions", options),
                ]);
                self.send(vec![
                    ("id", "files".into()),
                    ("method", "client/registerCapability".into()),
                    ("params", object([("registrations", Json::List(vec![one]))])),
                ])?;
            }
            ("textDocument/didOpen", Some(uri)) => {
                if let Some(text) = document.get("text").text() {
                    let document = Document::new(uri, text);
                    self.documents.insert(uri.to_string(), document);
                    self.changed(uri);
                }
            }
            ("textDocument/didChange", Some(uri)) => {
                let text = params.get("contentChanges").list().last();
                let text = text.and_then(|change| change.get("text").text());
                if let Some(text) = text
                    && let Some(document) = self.documents.get_mut(uri)
                {
                    document.text = text.to_string();
                    self.changed(uri);
                }
            }
            ("textDocument/didClose", Some(uri)) => {
                self.changed(uri);
                self.documents.remove(uri);
            }
            // A file for a macro could be saved too, so everything is checked.
            ("textDocument/didSave" | "workspace/didChangeWatchedFiles", _) => {
                self.stale.extend(self.programs.keys().cloned());
                self.stale
                    .extend(self.documents.values().map(Document::key));
            }
            _ => {}
        }
        Ok(())
    }

    fn changed(&mut self, uri: &str) {
        let Some(document) = self.documents.get(uri) else {
            return;
        };
        let key = document.key();
        if let Key::Project(root) = &key {
            let users = self.programs.iter();
            // A `Spinfile` above can be about the members of its repository.
            let is_below =
                |user: &Key| matches!(user, Key::Project(user) if user.starts_with(root));
            let users = users.filter(|(user, program)| program.needs(root) || is_below(user));
            self.stale.extend(users.map(|(user, _)| user.clone()));
        }
        self.stale.insert(key);
    }

    /// Checks everything that has changed and shows what is wrong there.
    fn check(&mut self) -> io::Result<()> {
        while let Some(key) = self.stale.pop_first() {
            // Files of spins can be open too, `Project` knows its own ones.
            let is_project = matches!(key, Key::Project(_));
            let open = self.documents.values();
            let open = open.filter(|one| is_project && one.is_file || one.key() == key);
            let open: BTreeMap<PathBuf, String> = open
                .map(|one| (one.path.clone(), one.text.clone()))
                .collect();
            let root = match &key {
                Key::Project(root) => find_root(root).filter(|found| found == root),
                Key::File(_) => None,
            };
            let problems = if root.is_none() && (is_project || open.is_empty()) {
                // The file is closed, or the project is not a project any more: then its files are
                // checked one by one, and `open` has files of other projects too.
                self.programs.remove(&key);
                Vec::new()
            } else {
                let program = self.programs.entry(key.clone()).or_default();
                program.check(root.as_deref(), &open);
                program.problems.clone()
            };
            self.show(key, problems)?;
        }
        Ok(())
    }

    /// Sends the problems of one program. Files that had them and do not have now get an empty
    /// list, if no other program has found something there.
    fn show(&mut self, key: Key, problems: Vec<Problem>) -> io::Result<()> {
        let old = self.shown.remove(&key).unwrap_or_default();
        let mut uris: BTreeSet<String> = old.into_keys().collect();
        // The editor may have shown something for them before.
        let own = self.documents.iter().filter(|(_, one)| one.key() == key);
        uris.extend(own.map(|(uri, _)| uri.clone()));
        let mut files: BTreeMap<String, Vec<Json>> = BTreeMap::new();
        for problem in problems {
            let severity = if problem.is_warning { 2 } else { 1 };
            let shown = object([
                ("range", problem.range),
                ("severity", Json::Number(severity.into())),
                ("source", "dzyga".into()),
                ("message", problem.message.into()),
            ]);
            let uri = self.uri(&problem.path);
            files.entry(uri).or_default().push(shown);
        }
        uris.extend(files.keys().cloned());
        if !files.is_empty() {
            self.shown.insert(key.clone(), files);
        }
        for uri in uris {
            let own = self.shown.get(&key).and_then(|files| files.get(&uri));
            let mut problems = own.cloned().unwrap_or_default();
            let others = self.shown.iter().filter(|(other, _)| **other != key);
            for problem in others.filter_map(|(_, files)| files.get(&uri)).flatten() {
                if !problems.contains(problem) {
                    problems.push(problem.clone());
                }
            }
            let params = object([("uri", uri.into()), ("diagnostics", problems.into())]);
            self.send(vec![
                ("method", "textDocument/publishDiagnostics".into()),
                ("params", params),
            ])?;
        }
        Ok(())
    }

    /// The address of a file by its real path, the way the editor writes it.
    fn uri(&self, path: &Path) -> String {
        let is_same = |one: &&String| self.documents[*one].path == path;
        if let Some(uri) = self.documents.keys().find(is_same) {
            return uri.clone();
        }
        // The folder of the editor can be a link: a neighbor of an open file is named like it.
        let named = self.documents.values().find_map(|one| {
            let mut real = one.path.ancestors();
            let mut given = one.given.ancestors();
            while let (Some(real), Some(given)) = (real.next(), given.next()) {
                if let Ok(rest) = path.strip_prefix(real) {
                    return Some(given.join(rest));
                }
                if real.file_name() != given.file_name() {
                    return None;
                }
            }
            None
        });
        place::uri_of(named.as_deref().unwrap_or(path))
    }

    fn look(&self, params: &Json) -> Option<Answer> {
        let document = self
            .documents
            .get(params.get("textDocument").get("uri").text()?)?;
        let at = place::offset(&document.text, params.get("position"))?;
        let program = self.programs.get(&document.key())?;
        let current = |path: &Path| {
            let mut open = self.documents.values();
            let open = open.find(|one| one.path == path);
            open.map(|one| one.text.as_str())
        };
        let answer = program.look(&document.path, at, &current)?;
        let places = answer.places.into_iter();
        let places = places.map(|(path, range)| (self.uri(&path), range));
        Some(Answer {
            places: places.collect(),
            word: answer.word,
            text: answer.text,
        })
    }

    /// Changes that put the document in the style of its project. The size of the indent that the
    /// editor asks for means nothing: `dzyga fmt` does not know it. `None` if nothing can be done,
    /// the errors are shown already.
    fn format(&self, params: &Json) -> Option<Vec<Json>> {
        let uri = params.get("textDocument").get("uri").text()?;
        let document = self.documents.get(uri)?;
        let around = match document.key() {
            Key::File(_) => Around::default(),
            Key::Project(root) => {
                let mut read = |path: &Path| {
                    let mut open = self.documents.values();
                    match open.find(|one| one.path == path) {
                        Some(one) => Ok(one.text.clone()),
                        None => fs::read_to_string(path),
                    }
                };
                let shown = |path: &Path| path.display().to_string();
                Around::new(&root, &shown, &mut read).ok()?
            }
        };
        let text = &document.text;
        match around.format(&document.path, text) {
            Ok(Formatted::Text(new)) if new != *text => {
                let range = place::range(text, 0, text.len());
                Some(vec![object([("range", range), ("newText", new.into())])])
            }
            _ => None,
        }
    }
}

impl Json {
    fn has(&self, key: &str) -> bool {
        matches!(self, Self::Object(pairs) if pairs.iter().any(|(name, _)| name == key))
    }
}

impl Document {
    fn new(uri: &str, text: &str) -> Self {
        let file = place::path_of(uri);
        let is_file = file.is_some();
        let given = file.unwrap_or_else(|| PathBuf::from(uri));
        Self {
            text: text.to_string(),
            path: if is_file { real(&given) } else { given.clone() },
            given,
            is_file,
        }
    }

    fn key(&self) -> Key {
        let folder = self.path.parent().filter(|_| self.is_file);
        match folder.and_then(find_root) {
            Some(root) => Key::Project(root),
            None => Key::File(self.path.clone()),
        }
    }
}

/// The real path of a file that may not be on the disk yet.
fn real(path: &Path) -> PathBuf {
    for folder in path.ancestors() {
        if let Ok(real) = fs::canonicalize(folder) {
            return match path.strip_prefix(folder) {
                Ok(rest) if !rest.as_os_str().is_empty() => real.join(rest),
                _ => real,
            };
        }
    }
    path.to_path_buf()
}

/// What the server can do.
fn abilities() -> Json {
    let sync = object([
        ("openClose", true.into()),
        // The whole text after every change.
        ("change", 1.into()),
        ("save", true.into()),
    ]);
    let abilities = object([
        ("positionEncoding", "utf-16".into()),
        ("textDocumentSync", sync),
        ("definitionProvider", true.into()),
        ("hoverProvider", true.into()),
        ("documentFormattingProvider", true.into()),
    ]);
    let info = object([
        ("name", "dzyga".into()),
        ("version", env!("CARGO_PKG_VERSION").into()),
    ]);
    object([("capabilities", abilities), ("serverInfo", info)])
}

/// The place in the text of its file.
fn inside(span: Span, start: usize) -> std::ops::Range<usize> {
    span.start - start..span.end - start
}
