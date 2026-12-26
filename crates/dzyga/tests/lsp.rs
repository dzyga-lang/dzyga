//! The `dzyga lsp` command: a conversation through stdin and stdout, like an editor has it.

mod common;
#[allow(dead_code)]
#[path = "../src/lsp/json.rs"]
mod json;

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use common::*;
use json::{Json, object};

struct Editor {
    server: Running,
    messages: Receiver<Json>,
    /// Problems of every file, as they are shown now: `error 1:2-3 text`.
    problems: BTreeMap<String, Vec<String>>,
    texts: BTreeMap<String, String>,
    last: usize,
}

fn uri(path: &Path) -> String {
    format!("file://{}", path.display().to_string().replace(' ', "%20"))
}

impl Editor {
    /// Without `initialize`.
    fn start() -> Self {
        Self::start_with(Path::new("no cache"))
    }

    /// The same with this folder for downloaded spins.
    fn start_with(cache: &Path) -> Self {
        let mut server = Command::new(env!("CARGO_BIN_EXE_dzyga"))
            .env_remove("DZYGA_ENV")
            .env("DZYGA_CACHE", cache)
            .arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut out = BufReader::new(server.stdout.take().unwrap());
        let (sender, messages) = channel();
        thread::spawn(move || {
            loop {
                let mut header = String::new();
                if out.read_line(&mut header).unwrap() == 0 {
                    return;
                }
                let length = header.strip_prefix("Content-Length: ").unwrap();
                let mut text = vec![0; length.trim().parse::<usize>().unwrap() + 2];
                out.read_exact(&mut text).unwrap();
                let text = String::from_utf8(text).unwrap();
                let message = Json::parse(text.strip_prefix("\r\n").unwrap()).unwrap();
                if sender.send(message).is_err() {
                    return;
                }
            }
        });
        Self {
            server: Running(server),
            messages,
            problems: BTreeMap::new(),
            texts: BTreeMap::new(),
            last: 0,
        }
    }

    fn new() -> Self {
        Self::start().ready()
    }

    fn ready(mut self) -> Self {
        let editor = &mut self;
        editor.request("initialize", object([]));
        editor.notify("initialized", object([]));
        self
    }

    fn raw(&mut self, text: &str) {
        let input = self.server.0.stdin.as_mut().unwrap();
        write!(input, "Content-Length: {}\r\n\r\n{text}", text.len()).unwrap();
        input.flush().unwrap();
    }

    fn notify(&mut self, method: &str, params: Json) {
        let message = object([("method", method.into()), ("params", params)]);
        self.raw(&message.to_string());
    }

    fn next(&mut self) -> Json {
        self.messages
            .recv_timeout(LIMIT)
            .expect("the server is silent")
    }

    /// The whole answer. Problems that come before it are remembered.
    fn request(&mut self, method: &str, params: Json) -> Json {
        self.last += 1;
        let id = Json::from(self.last);
        let message = object([
            ("id", id.clone()),
            ("method", method.into()),
            ("params", params),
        ]);
        self.raw(&message.to_string());
        loop {
            let message = self.next();
            if *message.get("id") == id {
                return message;
            }
            self.note(&message);
        }
    }

    fn note(&mut self, message: &Json) {
        assert_eq!(
            message.get("method").text(),
            Some("textDocument/publishDiagnostics")
        );
        let params = message.get("params");
        let show = |one: &Json| {
            let place = |end: &str| {
                let place = one.get("range").get(end);
                let number = |key: &str| place.get(key).index().unwrap();
                (number("line"), number("character"))
            };
            let ((line, start), (_, end)) = (place("start"), place("end"));
            let kind = match one.get("severity").index() {
                Some(1) => "error",
                Some(2) => "warning",
                other => panic!("{other:?}"),
            };
            assert_eq!(one.get("source").text(), Some("dzyga"));
            let message = one.get("message").text().unwrap();
            format!("{kind} {line}:{start}-{end} {message}")
        };
        let all = params.get("diagnostics").list().iter().map(show).collect();
        let uri = params.get("uri").text().unwrap();
        self.problems.insert(uri.into(), all);
    }

    fn open_uri(&mut self, uri: &str, text: &str) {
        self.texts.insert(uri.into(), text.into());
        let document = object([
            ("uri", uri.into()),
            ("languageId", "dzyga".into()),
            ("version", 1.into()),
            ("text", text.into()),
        ]);
        self.notify("textDocument/didOpen", object([("textDocument", document)]));
    }

    fn open(&mut self, path: &Path, text: &str) {
        self.open_uri(&uri(path), text);
    }

    fn change(&mut self, path: &Path, text: &str) {
        let uri = uri(path);
        self.texts.insert(uri.clone(), text.into());
        let change = object([("text", text.into())]);
        self.notify(
            "textDocument/didChange",
            object([
                ("textDocument", object([("uri", uri.into())])),
                ("contentChanges", Json::List(vec![change])),
            ]),
        );
    }

    fn close(&mut self, path: &Path) {
        let document = object([("uri", uri(path).into())]);
        self.notify(
            "textDocument/didClose",
            object([("textDocument", document)]),
        );
    }

    /// Waits until everything is checked and gives the problems of the file.
    #[track_caller]
    fn problems(&mut self, path: &Path) -> Vec<String> {
        self.request("textDocument/hover", object([]));
        self.problems.get(&uri(path)).cloned().unwrap_or_default()
    }

    /// `method` for the place of `§` in `part`, a piece of the text of this file.
    #[track_caller]
    fn ask(&mut self, method: &str, uri: &str, part: &str) -> Json {
        let before = part.find('§').expect("`§` is the cursor");
        let part = part.replace('§', "");
        let text = &self.texts[uri];
        let at = text.find(&part).expect("the file has this code") + before;
        let line = text[..at].matches('\n').count();
        let start = text[..at].rfind('\n').map_or(0, |at| at + 1);
        let column = text[start..at].encode_utf16().count();
        let answer = self.request(
            method,
            object([
                ("textDocument", object([("uri", uri.into())])),
                (
                    "position",
                    object([("line", line.into()), ("character", column.into())]),
                ),
            ]),
        );
        assert_eq!(*answer.get("error"), Json::Null, "{answer}");
        answer.get("result").clone()
    }

    /// `main.dzg:1:2-5`, the lines are from one.
    #[track_caller]
    fn definition(&mut self, path: &Path, part: &str) -> Vec<String> {
        let result = self.ask("textDocument/definition", &uri(path), part);
        let places = result.list().iter().map(|place| {
            let uri = place.get("uri").text().unwrap();
            let name = uri.rsplit('/').next().unwrap();
            let (start, end) = (
                place.get("range").get("start"),
                place.get("range").get("end"),
            );
            let line = start.get("line").index().unwrap() + 1;
            let from = start.get("character").index().unwrap();
            let to = end.get("character").index().unwrap();
            format!("{name}:{line}:{from}-{to}")
        });
        places.collect()
    }

    #[track_caller]
    fn hover(&mut self, path: &Path, part: &str) -> String {
        let result = self.ask("textDocument/hover", &uri(path), part);
        let text = result.get("contents").get("value").text();
        text.unwrap_or_default().to_string()
    }

    /// The only line of the code in the hover.
    #[track_caller]
    fn code(&mut self, path: &Path, part: &str) -> String {
        let text = self.hover(path, part);
        if text.is_empty() {
            return text;
        }
        let code = text.strip_prefix("```dzyga\n").unwrap();
        code.split_once("\n```").unwrap().0.to_string()
    }

    /// The new text of the document. `None` if the server changes nothing.
    fn formatted(&mut self, path: &Path) -> Option<String> {
        let document = object([("uri", uri(path).into())]);
        let options = object([("tabSize", 2.into()), ("insertSpaces", true.into())]);
        let params = object([("textDocument", document), ("options", options)]);
        let answer = self.request("textDocument/formatting", params);
        let Json::List(edits) = answer.get("result") else {
            panic!("{answer}");
        };
        let [edit] = &edits[..] else {
            assert!(edits.is_empty(), "{answer}");
            return None;
        };
        // One edit for the whole text.
        let text = &self.texts[&uri(path)];
        let last = text.rsplit('\n').next().unwrap();
        let place = |line: usize, character: usize| {
            object([("line", line.into()), ("character", character.into())])
        };
        let (range, line) = (edit.get("range"), text.matches('\n').count());
        assert_eq!(*range.get("start"), place(0, 0));
        assert_eq!(*range.get("end"), place(line, last.encode_utf16().count()));
        edit.get("newText").text().map(String::from)
    }

    fn finish(mut self) -> Option<i32> {
        drop(self.server.0.stdin.take());
        self.server.0.wait().unwrap().code()
    }
}

/// A single file that is only in the editor.
fn one(name: &str, text: &str) -> (Editor, PathBuf) {
    let path = save_project(name, &[]).join("a.dzg");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut editor = Editor::new();
    editor.open(&path, text);
    (editor, path)
}

const SPINFILE: (&str, &[u8]) = ("Spinfile", b"dzyga \"0.1\"\n");

fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let mut all = vec![SPINFILE];
    all.extend(files.iter().map(|(name, text)| (*name, text.as_bytes())));
    save_project(name, &all)
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

// The command

#[test]
fn start_and_end() {
    let mut editor = Editor::start();
    let answer = editor.request("initialize", object([]));
    let abilities = answer.get("result").get("capabilities");
    assert_eq!(*abilities.get("definitionProvider"), Json::Bool(true));
    assert_eq!(*abilities.get("hoverProvider"), Json::Bool(true));
    let formatting = abilities.get("documentFormattingProvider");
    assert_eq!(*formatting, Json::Bool(true));
    let sync = abilities.get("textDocumentSync");
    assert_eq!(sync.get("change").index(), Some(1));
    editor.notify("initialized", object([]));
    assert_eq!(
        *editor.request("shutdown", Json::Null).get("result"),
        Json::Null
    );
    let late = editor.request("textDocument/hover", object([]));
    assert_eq!(*late.get("error").get("code"), Json::Number(-32600.0));
    editor.notify("exit", Json::Null);
    assert_eq!(editor.server.0.wait().unwrap().code(), Some(0));
}

#[test]
fn end_without_shutdown() {
    assert_eq!(Editor::new().finish(), Some(1));
    let mut editor = Editor::new();
    editor.notify("exit", Json::Null);
    assert_eq!(editor.server.0.wait().unwrap().code(), Some(1));
    // Not a message at all.
    let mut editor = Editor::new();
    let input = editor.server.0.stdin.as_mut().unwrap();
    input.write_all(b"hello\r\n\r\n").unwrap();
    assert_eq!(editor.server.0.wait().unwrap().code(), Some(1));
}

#[test]
fn usage() {
    let run = |args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
        let out = command.args(args).stdin(Stdio::null()).output().unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (out.status.code(), text(out.stdout), text(out.stderr))
    };
    for (word, problem) in [("a.dzg", "takes no arguments"), ("--all", "unknown option")] {
        let (code, stdout, stderr) = run(&["lsp", word]);
        assert_eq!((code, &*stdout), (Some(2), ""));
        assert!(
            stderr.contains(problem) && stderr.contains("Usage:"),
            "{stderr}"
        );
    }
    assert!(run(&["--help"]).1.contains("dzyga lsp\n"));
}

#[test]
fn messages_that_are_not_understood() {
    let mut editor = Editor::start();
    let code = |answer: Json| answer.get("error").get("code").to_string();
    assert_eq!(
        code(editor.request("textDocument/hover", object([]))),
        "-32002"
    );
    editor.request("initialize", object([]));
    assert_eq!(
        code(editor.request("textDocument/rename", object([]))),
        "-32601"
    );
    editor.raw("{oops");
    let answer = editor.next();
    assert_eq!(*answer.get("id"), Json::Null);
    assert_eq!(code(answer), "-32700");
    editor.raw("[1]");
    assert_eq!(code(editor.next()), "-32600");
    // There is no such number, and an answer with `inf` would not be JSON.
    editor.raw(r#"{"id":1e999,"method":"shutdown"}"#);
    let answer = editor.next();
    assert_eq!(*answer.get("id"), Json::Null);
    assert_eq!(code(answer), "-32700");
    editor.notify("$/something", Json::Null);
    editor.notify("textDocument/didOpen", Json::from("wrong"));
    editor.notify("textDocument/didChange", object([]));
    let path = Path::new("/no such folder/a.dzg");
    editor.open(path, "x = 1\nputs x\n");
    assert_eq!(editor.code(path, "puts §x"), "x : Int");
}

#[test]
fn asks_to_watch_files() {
    let mut editor = Editor::start();
    let can = object([("dynamicRegistration", true.into())]);
    let can = object([("didChangeWatchedFiles", can)]);
    let can = object([("workspace", can)]);
    editor.request("initialize", object([("capabilities", can)]));
    editor.notify("initialized", object([]));
    let asked = editor.next();
    assert_eq!(
        asked.get("method").text(),
        Some("client/registerCapability")
    );
    let answer = object([("id", asked.get("id").clone()), ("result", Json::Null)]);
    editor.raw(&answer.to_string());
    assert_eq!(
        *editor.request("shutdown", Json::Null).get("error"),
        Json::Null
    );
}

// Errors

#[test]
fn text_from_the_editor() {
    let folder = save_project("lsp_unsaved", &[("a.dzg", b"x = 1\n")]);
    let path = folder.join("a.dzg");
    let mut editor = Editor::new();
    editor.open(&path, "x : Int = 1.5\n");
    let problems = editor.problems(&path);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].starts_with("error 0:10-13 "), "{problems:?}");
    editor.change(&path, "x : Int = 1\n");
    assert_eq!(editor.problems[&uri(&path)].len(), 1);
    assert_eq!(editor.problems(&path), [""; 0]);
}

/// Nobody asks for anything, the errors come by themselves.
#[test]
fn errors_come_after_a_pause() {
    let (mut editor, _) = one("lsp_pause", "puts (1");
    let message = editor.next();
    editor.note(&message);
    assert_eq!(editor.problems.values().map(Vec::len).sum::<usize>(), 1);
}

#[test]
fn a_warning() {
    let (mut editor, path) = one("lsp_warning", "n = 5\nfor n in 1..2\n  puts n\nend\n");
    let problems = editor.problems(&path);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with("warning 1:0-13 `n` already exists"),
        "{problems:?}"
    );
}

#[test]
fn full_name_of_a_builtin_function() {
    let (mut editor, path) = one("lsp_kernel", "x = Kernel.dbg(5)\nputs x\n");
    assert_eq!(editor.problems(&path), [""; 0]);
    assert_eq!(editor.code(&path, "§x ="), "x : Int");
    let text = "Kernel.put \"a\"\n";
    let (mut editor, path) = one("lsp_kernel_typo", text);
    let problems = editor.problems(&path);
    assert_eq!(problems.len(), 1, "{problems:?}");
    let advice = "maybe you meant `Kernel.puts`";
    assert!(problems[0].contains(advice), "{problems:?}");
}

/// The first line of each error and warning of `dzyga check`.
fn check(path: &Path) -> Vec<String> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
    let out = command.arg("check").arg(path).output().unwrap();
    let text = String::from_utf8(out.stderr).unwrap();
    let start = format!("{}:", path.display());
    let lines = text.lines().filter_map(|line| line.strip_prefix(&start));
    lines.map(String::from).collect()
}

/// The same as `dzyga check` shows.
#[test]
fn the_same_errors_as_check() {
    let texts = [
        "puts (1",
        "puts \"a\nx = ;\n",
        "x = 1\nputs y\nputs x + \"a\"\n",
        "class A\n  a : Int\nend\nputs A.new(a: \"x\").b\n",
        "def f(x : Int) : String\n  x\nend\nputs f\n",
        "n = 5\nfor n in 1..2\n  puts n\nend\nputs 1 + \"a\"\n",
    ];
    for (i, text) in texts.iter().enumerate() {
        let (mut editor, path) = one(&format!("lsp_same_{i}"), text);
        fs::write(&path, text).unwrap();
        let shown = editor.problems(&path).into_iter().map(|line| {
            let (kind, rest) = line.split_once(' ').unwrap();
            let (place, message) = rest.split_once(' ').unwrap();
            let (line, columns) = place.split_once(':').unwrap();
            let column = columns.split_once('-').unwrap().0;
            let number = |text: &str| text.parse::<usize>().unwrap() + 1;
            let kind = if kind == "warning" { "warning: " } else { "" };
            format!("{}:{}: {kind}{message}", number(line), number(column))
        });
        let shown: Vec<String> = shown.collect();
        assert!(!shown.is_empty(), "{text}");
        // The message can have several lines, `check` puts only the first one here.
        let first: Vec<&str> = shown
            .iter()
            .map(|one| one.lines().next().unwrap())
            .collect();
        assert_eq!(first, check(&path), "{text}");
    }
}

#[test]
fn internal_name_of_a_spin() {
    let http = b"module Http\n  internal def secret : Int\n    1\n  end\nend\n";
    let files: &[(&str, &[u8])] = &[
        ("app/Spinfile", b"spin \"http\", path: \"../http\"\n"),
        ("app/main.dzg", b"puts Http.secret\n"),
        ("http/Spinfile", b""),
        ("http/http.dzg", http),
    ];
    let path = save_project("lsp_internal", files).join("app/main.dzg");
    let mut editor = Editor::new();
    editor.open(&path, &read(&path));
    let problems = editor.problems(&path);
    assert_eq!(problems.len(), 1, "{problems:?}");
    let start = "error 0:5-16 `Http.secret` is `internal`";
    assert!(problems[0].starts_with(start), "{problems:?}");
}

#[test]
fn columns_after_other_letters() {
    let (mut editor, path) = one("lsp_columns", "puts \"є😀\" + 1\r\nputs 2 + \"a\"\r\n");
    let problems = editor.problems(&path);
    assert!(problems[0].starts_with("error 0:"), "{problems:?}");
    let (mut editor, path) = one("lsp_columns_2", "puts \"є😀\", nope\n");
    let problems = editor.problems(&path);
    assert!(problems[0].starts_with("error 0:12-16 "), "{problems:?}");
}

#[test]
fn an_error_in_the_code_of_a_macro() {
    let text = "macro wrong\n  quote\n    x : Int = \"a\"\n  end\nend\n\nputs 1\nwrong\n";
    let (mut editor, path) = one("lsp_macro", text);
    let problems = editor.problems(&path);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].starts_with("error 7:0-5 "), "{problems:?}");
    assert!(problems[0].contains("macro `wrong`"), "{problems:?}");
}

#[test]
fn a_tab_without_a_file() {
    let mut editor = Editor::new();
    editor.open_uri("untitled:Untitled-1", "x = 1\nputs x + \"a\"\n");
    editor.request("textDocument/hover", object([]));
    assert_eq!(editor.problems["untitled:Untitled-1"].len(), 1);
    let hover = editor.ask("textDocument/hover", "untitled:Untitled-1", "puts §x");
    assert!(hover.to_string().contains("x : Int"));
}

// A project

#[test]
fn an_error_in_another_file() {
    let files = [
        ("lib/a.dzg", "def twice(x : Int) : Int\n  x * 2\nend\n"),
        ("main.dzg", "puts twice(2)\n"),
    ];
    // The address has a space.
    let folder = project("lsp two files", &files);
    let (lib, main) = (folder.join("lib/a.dzg"), folder.join("main.dzg"));
    let mut editor = Editor::new();
    editor.open(&lib, files[0].1);
    assert_eq!(editor.problems(&main), [""; 0]);
    editor.change(&lib, "def twice(x : String) : String\n  x * 2\nend\n");
    let problems = editor.problems(&main);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].starts_with("error 0:11-12 "), "{problems:?}");
    // The text on the disk is right.
    editor.close(&lib);
    assert_eq!(editor.problems(&main), [""; 0]);
}

#[test]
fn a_new_file() {
    let folder = project("lsp_new_file", &[("main.dzg", "puts twice(2)\n")]);
    let main = folder.join("main.dzg");
    let mut editor = Editor::new();
    editor.open(&main, &read(&main));
    assert_eq!(editor.problems(&main).len(), 1);
    let new = folder.join("lib/new.dzg");
    editor.open(&new, "def twice(x : Int) : Int\n  x * 2\nend\n");
    assert_eq!(editor.problems(&main), [""; 0]);
    editor.close(&new);
    assert_eq!(editor.problems(&main).len(), 1);
}

#[test]
fn a_change_on_the_disk() {
    let files = [
        ("a.dzg", "def one : Int\n  1\nend\n"),
        ("main.dzg", "puts one\n"),
    ];
    let folder = project("lsp_disk", &files);
    let (a, main) = (folder.join("a.dzg"), folder.join("main.dzg"));
    let mut editor = Editor::new();
    editor.open(&main, files[1].1);
    assert_eq!(editor.problems(&main), [""; 0]);
    fs::write(&a, "def two : Int\n  2\nend\n").unwrap();
    editor.notify("workspace/didChangeWatchedFiles", object([]));
    assert_eq!(editor.problems(&main).len(), 1);
    fs::write(&a, "def one : Int\n  1\n").unwrap();
    editor.notify("workspace/didChangeWatchedFiles", object([]));
    assert_eq!(editor.problems(&main), [""; 0]);
    assert_eq!(editor.problems(&a).len(), 1);
}

#[test]
fn two_separate_files() {
    let folder = save_project("lsp_separate", &[]);
    let mut editor = Editor::new();
    let text = "def run : Int\n  1\nend\nputs run\n";
    for name in ["a.dzg", "b.dzg"] {
        editor.open(&folder.join(name), text);
    }
    for name in ["a.dzg", "b.dzg"] {
        assert_eq!(editor.problems(&folder.join(name)), [""; 0]);
    }
}

#[test]
fn a_closed_file() {
    let (mut editor, path) = one("lsp_closed", "puts nope\n");
    assert_eq!(editor.problems(&path).len(), 1);
    editor.close(&path);
    assert_eq!(editor.problems(&path), [""; 0]);
}

/// One of two projects stops being a project. Files of the other one are still not separate.
#[test]
fn spinfile_of_another_project_goes_away() {
    let files: [(&str, &[u8]); 5] = [
        ("other/Spinfile", SPINFILE.1),
        ("other/main.dzg", b"puts 1\n"),
        ("kept/Spinfile", SPINFILE.1),
        ("kept/lib.dzg", b"def one : Int\n  1\nend\n"),
        ("kept/main.dzg", b"puts one\n"),
    ];
    let folder = save_project("lsp_two_projects", &files);
    let (other, kept) = (folder.join("other/main.dzg"), folder.join("kept/main.dzg"));
    let mut editor = Editor::new();
    editor.open(&other, "puts 1\n");
    editor.open(&kept, "puts one\n");
    assert_eq!(editor.problems(&kept), [""; 0]);
    fs::remove_file(folder.join("other/Spinfile")).unwrap();
    editor.notify("workspace/didChangeWatchedFiles", object([]));
    assert_eq!(editor.problems(&kept), [""; 0]);
    assert_eq!(editor.problems(&other), [""; 0]);
    editor.change(&other, "puts nope\n");
    assert_eq!(editor.problems(&other).len(), 1);
}

/// A folder becomes a project and stops being one.
#[test]
fn spinfile_appears_and_goes_away() {
    let folder = save_project("lsp_becomes", &[("a.dzg", b"def one : Int\n  1\nend\n")]);
    let main = folder.join("main.dzg");
    let mut editor = Editor::new();
    editor.open(&main, "puts one\n");
    assert_eq!(editor.problems(&main).len(), 1);
    fs::write(folder.join("Spinfile"), SPINFILE.1).unwrap();
    editor.notify("workspace/didChangeWatchedFiles", object([]));
    assert_eq!(editor.problems(&main), [""; 0]);
    fs::remove_file(folder.join("Spinfile")).unwrap();
    editor.notify("workspace/didChangeWatchedFiles", object([]));
    assert_eq!(editor.problems(&main).len(), 1);
}

#[test]
fn an_error_in_spinfile() {
    let folder = project("lsp_spinfile", &[("main.dzg", "puts 1\n")]);
    let spinfile = folder.join("Spinfile");
    let mut editor = Editor::new();
    editor.open(&spinfile, "dzyga \"0.1\"\n");
    assert_eq!(editor.problems(&spinfile), [""; 0]);
    editor.change(&spinfile, "dzyga \"9\"\n");
    let problems = editor.problems(&spinfile);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].starts_with("error 0:6-9 "), "{problems:?}");
}

#[test]
fn a_file_that_cannot_be_read() {
    let files = [
        SPINFILE,
        ("bad.dzg", b"\xff\xfe"),
        ("main.dzg", b"puts 1\n"),
    ];
    let folder = save_project("lsp_unreadable", &files);
    let mut editor = Editor::new();
    editor.open(&folder.join("main.dzg"), "puts 1\n");
    let problems = editor.problems(&folder.join("bad.dzg"));
    let want = "error 0:0-0 could not read the file: it is not UTF-8 text";
    assert_eq!(problems, [want]);
}

/// Files are named the way the editor names them, and a link is the same file.
#[cfg(unix)]
#[test]
fn a_folder_that_is_a_link() {
    let files = [
        ("lib/a.dzg", "def one : Int\n  1\nend\n"),
        ("main.dzg", "puts one\n"),
    ];
    let folder = project("lsp_link_real", &files);
    let link = folder.parent().unwrap().join("lsp_link");
    let _ = fs::remove_file(&link);
    std::os::unix::fs::symlink(&folder, &link).unwrap();
    let main = link.join("main.dzg");
    let mut editor = Editor::new();
    editor.open(&main, files[1].1);
    let answer = editor.ask("textDocument/definition", &uri(&main), "puts §one");
    let place = answer.list()[0].get("uri").text().unwrap().to_string();
    assert_eq!(place, uri(&link.join("lib/a.dzg")));
    assert_eq!(editor.problems(&main), [""; 0]);
}

// Go to definition

/// The text and pairs: the cursor and the place in `a.dzg`.
#[track_caller]
fn check_places(name: &str, text: &str, pairs: &[(&str, &str)]) {
    let (mut editor, path) = one(name, text);
    for (part, place) in pairs {
        let want: Vec<String> = place
            .split_whitespace()
            .map(|at| format!("a.dzg:{at}"))
            .collect();
        assert_eq!(editor.definition(&path, part), want, "{part}");
    }
}

#[test]
fn variables() {
    let text = "\
total = 0
[1, 2].each { |n| total += n }
[3].each { |n| puts n }
[(1, 2)].each { |(a, b)| puts a + b }
for i in 1..2
  puts i
end
def add(x : Int, *rest : Int, &block : Int -> Int) : Int
  y = x + 1
  begin
    puts rest
  rescue e : KeyError
    puts e
  end
  y + block.call(1)
end
first, *others = [1, 2]
puts first, others
twice = ->(z : Int) { z * 2 }
puts twice.call(total)
case total
in 5 then puts 1
in m then puts m
end
total = 7
";
    let pairs = [
        ("§total = 0", "1:0-5"),
        ("tot§al += n", "1:0-5"),
        ("total§ += n", "1:0-5"),
        ("total += §n", "2:15-16"),
        ("each { |§n| puts", "3:12-13"),
        ("puts §n }", "3:12-13"),
        ("|(§a, b)", "4:18-19"),
        ("a + §b", "4:21-22"),
        ("puts §i", "5:4-5"),
        ("= §x + 1", "8:8-9"),
        ("puts §rest", "8:18-22"),
        ("puts §e\n", "12:9-10"),
        ("§y + block", "9:2-3"),
        ("y + §block", "8:31-36"),
        ("puts §first", "17:0-5"),
        ("first, §others\n", "17:8-14"),
        ("{ §z * 2", "19:11-12"),
        ("puts §twice", "19:0-5"),
        ("call(§total)", "1:0-5"),
        ("puts §m\n", "23:3-4"),
        ("§total = 7", "1:0-5"),
    ];
    check_places("lsp_variables", text, &pairs);
}

#[test]
fn names_after_a_dot() {
    let text = "\
class User
  name : String
  writable email : String
  def friends : Array(User)
    [self]
  end
  def first_name : String
    name + self.name + friends[0].email
  end
  def self.guest : User
    new(name: \"guest\", email: \"\")
  end
end
class Shop
  name : String
  def self.new(title : String) : Shop
    super(name: title)
  end
end
enum Status
  open
  paid(sum : Int)
end
users = [User.new(name: \"Anya\", email: \"a\")]
users.each { |n| puts n.name }
puts \"sum: #{users[0].first_name}\"
shop = Shop.new(\"Tea\")
puts shop.name
puts User.guest.friends[0]
  .first_name
users[0].email = \"b\"
status = Status.paid(5)
puts status, (users[0]).name
puts [1, 2].map { |n| n }
";
    let pairs = [
        ("puts n.§name", "2:2-6"),
        ("User§.new(name: \"Anya\"", "1:6-10"),
        ("User.§new(name: \"Anya\"", "1:6-10"),
        ("Shop.§new(\"Tea", "16:11-14"),
        ("puts shop.§name", "15:2-6"),
        ("puts §shop", "27:0-4"),
        ("    §name +", "2:2-6"),
        ("self.§name", "2:2-6"),
        ("§friends[0].email", "4:6-13"),
        ("friends[0].§email", "3:11-16"),
        ("    §new(name", "1:6-10"),
        ("#{users[0].§first_name", "7:6-16"),
        ("puts User.§guest", "10:11-16"),
        ("  .§first_name", "7:6-16"),
        ("users[0].§email = ", "3:11-16"),
        ("Status.§paid", "22:2-6"),
        ("(users[0]).§name", "2:2-6"),
        ("Array(§User)", "1:6-10"),
        // On the declaration itself.
        ("def first§_name", "7:6-16"),
        ("  §name : String\n  writable", "2:2-6"),
        // Known to the language, and not a name at all.
        ("[1, 2].§map", ""),
        ("Array§(User)", ""),
        ("[§1, 2]", ""),
        ("§class User", ""),
        ("new(na§me: \"guest", ""),
    ];
    check_places("lsp_dots", text, &pairs);
}

#[test]
fn members_of_a_parent_and_a_mixin() {
    let files = [
        (
            "lib/animal.dzg",
            "\
mixin Loud
  def shout : String
    \"!\"
  end
end
class Animal
  MAX = 5
  name : String
  private secret : Int = 1
  def legs : Int
    4
  end
  def self.kinds : Int
    1
  end
end
",
        ),
        (
            "main.dzg",
            "\
class Dog < Animal
  include Loud
  def most : Int
    legs + MAX
  end
end
dog = Dog.new(name: \"Rex\")
puts dog.legs, dog.shout, dog.name, Dog.kinds
",
        ),
    ];
    let folder = project("lsp_parent", &files);
    let main = folder.join("main.dzg");
    let mut editor = Editor::new();
    editor.open(&main, files[1].1);
    assert_eq!(editor.problems(&main), [""; 0]);
    for (part, place) in [
        ("dog.§legs", "animal.dzg:10:6-10"),
        ("dog.§shout", "animal.dzg:2:6-11"),
        ("dog.§name", "animal.dzg:8:2-6"),
        ("Dog.§kinds", "animal.dzg:13:11-16"),
        ("    §legs +", "animal.dzg:10:6-10"),
        ("legs + §MAX", "animal.dzg:7:2-5"),
        ("Dog < §Animal", "animal.dzg:6:6-12"),
        ("include §Loud", "animal.dzg:1:6-10"),
        ("§Dog.new", "main.dzg:1:6-9"),
    ] {
        assert_eq!(editor.definition(&main, part), [place], "{part}");
    }
}

#[test]
fn members_of_a_parent_error() {
    let text = "\
module Http
  error Failed
    url : String
  end
  error Timeout < Failed
    seconds : Int
  end
end
error Lost < Http::Timeout
end
e = Lost.new(url: \"/a\", seconds: 5)
puts e.url, e.seconds
begin
  raise e
rescue e : Http::Timeout
  puts \"at #{e.url}\"
end
";
    check_places(
        "lsp_error_parent",
        text,
        &[
            ("Timeout < §Failed", "2:8-14"),
            ("Lost < Http::§Timeout", "5:8-15"),
            ("puts e.§url", "3:4-7"),
            ("e.§seconds", "6:4-11"),
            ("at #{e.§url", "3:4-7"),
        ],
    );
    let (mut editor, path) = one("lsp_error_parent_wrong", "error Lost < Faild\nend\n");
    assert_eq!(
        editor.problems(&path),
        ["error 0:13-18 there is no error `Faild`"]
    );
}

#[test]
fn names_in_modules() {
    let text = "\
class Item
end
module Shop
  MAX = 5
  class Item
    def limit : Int
      MAX + help
    end
  end
  def help : Int
    1
  end
  def make : Item
    Item.new
  end
end
module Shop
  def more : Int
    help
  end
end
def help : Int
  2
end
puts Item.new, Shop::Item.new, Shop::MAX, Shop.help, help
class Box(T)
  value : T
  def get : T
    value
  end
end
puts Box(Int).new(value: 1).get
extend Int
  def double : Int
    self * 2
  end
end
puts 2.double, (1 + 2).double
";
    let pairs = [
        ("make : §Item", "5:8-12"),
        ("    §Item.new", "5:8-12"),
        ("puts §Item.new", "1:6-10"),
        ("puts Item.new, Shop::§Item", "5:8-12"),
        ("Item.new, §Shop::Item", "3:7-11 17:7-11"),
        ("Shop::§MAX", "4:2-5"),
        ("§MAX + help", "4:2-5"),
        ("MAX + §help", "10:6-10"),
        ("    §help\n", "10:6-10"),
        ("Shop.§help", "10:6-10"),
        ("Shop.help, §help", "22:4-8"),
        ("Box(Int).§new", "26:6-9"),
        ("(value: 1).§get", "28:6-9"),
        ("puts 2.§double", "34:6-12"),
        ("(1 + 2).§double", "34:6-12"),
    ];
    check_places("lsp_modules", text, &pairs);
}

#[test]
fn macros_and_decorators() {
    let text = "\
decorator logged
  around do |call|
    puts \"before\"
    call.call
  end
end
macro twice(&body)
  quote
    $body
    $body
  end
end
@logged
def hello : Int
  5
end
twice { puts 1 }
x = hello
puts x, hello
";
    let pairs = [
        ("@§logged", "1:10-16"),
        ("§twice { puts", "7:6-11"),
        ("= §hello", "14:4-9"),
        ("puts §x", "18:0-1"),
        ("x, §hello", "14:4-9"),
    ];
    check_places("lsp_macros", text, &pairs);
}

const SPEC: &str = "\
module Spec
  macro describe(name, &body)
    quote
      $body
    end
  end
  macro it(name, &body)
    quote
      test \"#{$name}\" do
        $body
      end
    end
  end
end
";

fn with_spec(name: &str, main: &str) -> PathBuf {
    let files: &[(&str, &[u8])] = &[
        ("app/Spinfile", b"spin \"spec\", path: \"../spec\"\n"),
        ("app/main.dzg", main.as_bytes()),
        ("spec/Spinfile", b""),
        ("spec/spec.dzg", SPEC.as_bytes()),
    ];
    save_project(name, files)
}

#[test]
fn macros_of_modules() {
    let main = "use Spec\nSpec.describe Int do\n  it \"works\" do\n    assert 1 == 1\n  end\nend\n\
                it \"too\" do\nend\n";
    let path = with_spec("lsp_module_macros", main).join("app/main.dzg");
    let mut editor = Editor::new();
    editor.open(&path, main);
    assert_eq!(editor.problems(&path), [""; 0]);
    for (part, place) in [
        ("§it \"too\"", "spec.dzg:7:8-10"),
        ("§it \"works\"", "spec.dzg:7:8-10"),
        ("Spec.§describe", "spec.dzg:2:8-16"),
        ("§Spec.describe", "spec.dzg:1:7-11"),
        ("use §Spec", "spec.dzg:1:7-11"),
    ] {
        assert_eq!(editor.definition(&path, part), [place], "{part}");
    }
    assert_eq!(editor.code(&path, "§it \"too\""), "Spec.it(name, &body)");
}

#[test]
fn decorators_of_modules() {
    let web = "module Web\n  # Answers.\n  decorator get(path : String)\n    around do |call|\n      \
               call.run\n    end\n  end\nend\n";
    let main = "use Web\n@get(\"/\")\n@Web.get(\"/a\")\n@::Web.get(\"/b\")\ndef a\nend\ndef get : Int\n  \
                1\nend\n";
    let files: &[(&str, &[u8])] = &[
        ("app/Spinfile", b"spin \"web\", path: \"../web\"\n"),
        ("app/main.dzg", main.as_bytes()),
        ("web/Spinfile", b""),
        ("web/web.dzg", web.as_bytes()),
    ];
    let path = save_project("lsp_module_decorators", files).join("app/main.dzg");
    let mut editor = Editor::new();
    editor.open(&path, main);
    assert_eq!(editor.problems(&path), [""; 0]);
    for (part, place) in [
        ("@§get", "web.dzg:3:12-15"),
        ("@Web.§get", "web.dzg:3:12-15"),
        ("@::Web.§get", "web.dzg:3:12-15"),
        ("@§Web.get", "web.dzg:1:7-10"),
    ] {
        assert_eq!(editor.definition(&path, part), [place], "{part}");
    }
    for part in ["@§get", "@Web.§get"] {
        assert_eq!(editor.code(&path, part), "Web.get(path : String)");
    }
    editor.change(&path, &main.replace("@Web.get", "@Web.gte"));
    let problems = editor.problems(&path);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("`@Web.get`"), "{problems:?}");
}

#[test]
fn marks_in_the_editor() {
    let text = "\
class Route
  path : String
  handler : Int -> Int
end
decorator get(path : String)
  mark do |method|
    Route.new(path: path, handler: method)
  end
end
class Site
  @get(\"/\")
  def a(x : Int) : Int
    x
  end
end
routes = marks(Site.new, Route)
puts routes.size
";
    let path = save_project(
        "lsp_marks",
        &[("Spinfile", b""), ("main.dzg", text.as_bytes())],
    );
    let path = path.join("main.dzg");
    let mut editor = Editor::new();
    editor.open(&path, text);
    assert_eq!(editor.problems(&path), [""; 0]);
    assert_eq!(editor.code(&path, "§routes = "), "routes : Array(Route)");
    assert_eq!(editor.definition(&path, "@§get"), ["main.dzg:5:10-13"]);
    assert_eq!(
        editor.definition(&path, "handler: §method"),
        ["main.dzg:6:11-17"]
    );
    editor.change(&path, &text.replace("def a(x : Int)", "def a(x : String)"));
    let problems = editor.problems(&path);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with("error 10:2-11") && problems[0].contains("`String -> Int`"),
        "{problems:?}"
    );
}

#[test]
fn renamed_macro_of_a_spin_is_not_saved() {
    let main = "use Spec\nSpec.it \"works\" do\n  assert 1 == 1\nend\n";
    let folder = with_spec("lsp_module_unsaved", main);
    let (path, spin) = (folder.join("app/main.dzg"), folder.join("spec/spec.dzg"));
    let mut editor = Editor::new();
    editor.open(&path, main);
    editor.open(&spin, SPEC);
    assert_eq!(editor.problems(&path), [""; 0]);
    editor.change(&spin, &SPEC.replace("macro it(", "macro example("));
    let problems = editor.problems(&path);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].starts_with("error 1:"), "{problems:?}");
    editor.change(&spin, SPEC);
    assert_eq!(editor.problems(&path), [""; 0]);
}

// Hover

#[test]
fn types_on_hover() {
    let text = "\
items = [1, 2]
puts items
name : String? = nil
name = \"a\" if items.size > 1
if name
  puts name
end
puts name
puts \"abc\".size, \"abc\".upcase.size
def half(n : Int) : Float
  n.to_f / 2.0
end
puts half(3)
LIMIT = 5
puts LIMIT
[\"a\"].each { |word| puts word }
def run(&block : Int -> Int) : Int
  block.call(1)
end
def size(text : String?) : Int
  return 0 unless text
  text.size
end
";
    let (mut editor, path) = one("lsp_types", text);
    assert_eq!(editor.problems(&path), [""; 0]);
    for (part, want) in [
        ("§items = ", "items : Array(Int)"),
        ("puts §items", "items : Array(Int)"),
        ("§name : String?", "name : String?"),
        ("  puts §name", "name : String"),
        ("end\nputs §name", "name : String?"),
        ("\"abc\".§size", "size : Int"),
        ("\"abc\".§upcase", "upcase : String"),
        ("upcase.§size", "size : Int"),
        ("half(§n : Int", "n : Int"),
        ("  §n.to_f", "n : Int"),
        ("n.§to_f", "to_f : Float"),
        ("puts §half", "half(n : Int) : Float"),
        ("puts §LIMIT", "LIMIT : Int"),
        ("{ |§word| ", "word : String"),
        ("puts §word", "word : String"),
        ("  §block.call", "block : Int -> Int"),
        ("unless §text", "text : String?"),
        ("  §text.size", "text : String"),
        // Not names.
        ("[§1, 2]", ""),
        ("puts §\"abc\"", ""),
        ("n.to_f / §2.0", ""),
        ("§end\nputs half", ""),
        ("n.to_f §/", ""),
        ("[1, §2]", ""),
    ] {
        assert_eq!(editor.code(&path, part), want, "{part}");
    }
}

#[test]
fn input() {
    let text = "\
def ask : String? raises InputError
  gets
end
begin
  line = ask
  puts line
rescue e : InputError
  puts e.message
end
";
    let (mut editor, path) = one("lsp_input", text);
    assert_eq!(editor.problems(&path), [""; 0]);
    for (part, want) in [
        ("puts §line", "line : String?"),
        ("puts §e.message", "e : InputError"),
        ("e.§message", "message : String"),
    ] {
        assert_eq!(editor.code(&path, part), want, "{part}");
    }
    let (mut editor, path) = one(
        "lsp_input_not_named",
        "def ask\n  line = gets\n  puts line\nend\n",
    );
    let problems = editor.problems(&path);
    assert!(problems[0].contains("`raises InputError`"), "{problems:?}");
    assert_eq!(editor.code(&path, "puts §line"), "line : String?");
}

#[test]
fn a_comment_on_hover() {
    let text = "\
error Closed
end
# An account in a bank.
class Account
  # How much is there.
  balance : Int
  # Puts money there.
  #
  # Never less than zero.
  #
  #     account.deposit(5)  # => 10
  def deposit(amount : Int) : Int raises Closed
    raise Closed if amount < 0
    balance + amount
  end
end
account = Account.new(balance: 5)
puts account.deposit(5), account.balance
";
    let (mut editor, path) = one("lsp_comment", text);
    assert_eq!(
        editor.hover(&path, "puts account.§deposit"),
        "```dzyga\nAccount.deposit(amount : Int) : Int\n```\n\nErrors: `Closed`\n\n\
         Puts money there.\n\nNever less than zero.\n\n\
         ```dzyga\naccount.deposit(5)  # => 10\n```"
    );
    assert_eq!(
        editor.hover(&path, "account.§balance"),
        "```dzyga\nAccount.balance : Int\n```\n\nHow much is there."
    );
    let class = "```dzyga\nclass Account\n```\n\nAn account in a bank.";
    assert_eq!(editor.hover(&path, "§Account.new"), class);
    assert_eq!(editor.hover(&path, "class §Account"), class);
}

/// Errors of types and names do not stop anything.
#[test]
fn hover_in_a_program_with_errors() {
    let text = "\
class User
  name : String
end
user = User.new(name: \"a\")
puts user.name + 1
puts nope(1)
puts user.name
";
    let (mut editor, path) = one("lsp_with_errors", text);
    assert!(!editor.problems(&path).is_empty());
    assert_eq!(editor.code(&path, "puts §user.name + 1"), "user : User");
    assert_eq!(
        editor.code(&path, "nope(1)\nputs user.§name"),
        "User.name : String"
    );
    assert_eq!(
        editor.definition(&path, "nope(1)\nputs user.§name"),
        ["a.dzg:2:2-6"]
    );
    assert_eq!(editor.definition(&path, "puts §nope"), [""; 0]);
}

#[test]
fn shared_table() {
    let text = "# Visits by page.\nshared Hits : Table(String, Int)\nHits[\"a\"] = 1\n";
    let (mut editor, path) = one("lsp_shared_table", text);
    assert_eq!(editor.problems(&path), [""; 0]);
    assert_eq!(
        editor.code(&path, "§Hits[\"a\"] = 1"),
        "Hits : Table(String, Int)"
    );
    assert_eq!(
        editor.definition(&path, "§Hits[\"a\"] = 1"),
        ["a.dzg:2:7-11"]
    );
}

#[test]
fn single_actor() {
    let text = "# Counts.\nsingle actor Metrics\n  def add : Int\n    1\n  end\nend\nMetrics.add\n";
    let (mut editor, path) = one("lsp_single_actor", text);
    assert_eq!(editor.problems(&path), [""; 0]);
    assert_eq!(editor.code(&path, "§Metrics.add"), "single actor Metrics");
    assert_eq!(editor.definition(&path, "§Metrics.add"), ["a.dzg:2:13-20"]);
    assert_eq!(editor.definition(&path, "Metrics.§add"), ["a.dzg:3:6-9"]);
}

#[test]
fn supervisor() {
    let text = "single actor Metrics\nend\nactor Mailer\n  def send : Int\n    1\n  end\nend\n\
                supervisor Root\n  child Metrics\n  pool Mailer, size: 2\nend\nMailer.send\n\
                Root.spawn(Mailer)\n";
    let (mut editor, path) = one("lsp_supervisor", text);
    assert_eq!(editor.problems(&path), [""; 0]);
    let metrics = editor.definition(&path, "child §Metrics");
    assert_eq!(metrics, ["a.dzg:1:13-20"]);
    let mailer = ["a.dzg:3:6-12"];
    assert_eq!(editor.definition(&path, "pool §Mailer"), mailer);
    assert_eq!(editor.definition(&path, "spawn(§Mailer"), mailer);
    assert_eq!(editor.definition(&path, "§Mailer.send"), mailer);
    assert_eq!(editor.definition(&path, "Mailer.§send"), ["a.dzg:4:6-10"]);
}

#[test]
fn timers_and_events() {
    let text = "struct Changed\n  rate : Int\nend\nactor A\n  every 5.seconds do\n    go(1)\n  end\n  \
                on Changed do |event|\n    go(event.rate)\n  end\n  def go(sum : Int)\n    after \
                5.seconds do\n      puts sum\n    end\n  end\nend\n\
                Events.publish(Changed.new(rate: 1))\n";
    let (mut editor, path) = one("lsp_timers", text);
    assert_eq!(editor.problems(&path), [""; 0]);
    let changed = ["a.dzg:1:7-14"];
    assert_eq!(editor.definition(&path, "on §Changed"), changed);
    assert_eq!(editor.definition(&path, "publish(§Changed"), changed);
    assert_eq!(editor.definition(&path, "§go(1)"), ["a.dzg:11:6-8"]);
    assert_eq!(editor.definition(&path, "§event.rate"), ["a.dzg:8:17-22"]);
    assert_eq!(editor.definition(&path, "puts §sum"), ["a.dzg:11:9-12"]);
}

// While the text has an error in the syntax

#[test]
fn typing_in_the_middle() {
    let text = "\
def total : Int
  1
end
puts total
";
    let (mut editor, path) = one("lsp_typing", text);
    assert_eq!(editor.definition(&path, "puts §total"), ["a.dzg:1:4-9"]);
    let broken = format!("x = (\n{text}puts total2\n");
    editor.change(&path, &broken);
    assert_eq!(editor.problems(&path).len(), 1);
    // Two changes far from each other are one big change.
    assert_eq!(editor.definition(&path, "puts §total\n"), [""; 0]);
    editor.change(&path, &format!("x = (\n{text}"));
    assert_eq!(editor.definition(&path, "puts §total\n"), ["a.dzg:2:4-9"]);
    assert_eq!(editor.code(&path, "puts §total\n"), "total : Int");
    editor.change(
        &path,
        &format!("x = (\n{text}").replace("puts total", "puts total2"),
    );
    assert_eq!(editor.definition(&path, "puts §total2\n"), [""; 0]);
}

#[test]
fn a_file_that_was_broken_from_the_start() {
    let files = [
        ("lib/a.dzg", "def broken : Int\n  (\nend\n"),
        ("lib/b.dzg", "def good : Int\n  1\nend\n"),
        ("main.dzg", "x = good\nputs x\n"),
    ];
    let folder = project("lsp_broken_start", &files);
    let main = folder.join("main.dzg");
    let mut editor = Editor::new();
    editor.open(&main, files[2].1);
    assert_eq!(editor.problems(&folder.join("lib/a.dzg")).len(), 1);
    assert_eq!(editor.definition(&main, "x = §good"), ["b.dzg:1:4-8"]);
    assert_eq!(editor.code(&main, "puts §x"), "x : Int");
}

// Nothing stops the server

#[test]
fn a_macro_that_never_ends() {
    let text = "macro forever\n  loop { }\n  quote\n    1\n  end\nend\nx = 1\nforever\nputs x\n";
    let (mut editor, path) = one("lsp_forever", text);
    let problems = editor.problems(&path);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].starts_with("error 7:0-7 "), "{problems:?}");
    assert!(
        problems[0].contains("macro `forever` was stopped"),
        "{problems:?}"
    );
    editor.change(&path, "x = 1\nputs x\n");
    assert_eq!(editor.problems(&path), [""; 0]);
    assert_eq!(editor.code(&path, "puts §x"), "x : Int");
}

#[test]
fn a_panic_in_a_macro_has_a_short_path() {
    let text = "macro wrong\n  panic(\"no\")\nend\nwrong\n";
    let (mut editor, path) = one("lsp_macro_panic", text);
    let problems = editor.problems(&path);
    assert!(
        problems[0].contains("is called at a.dzg:4)"),
        "{problems:?}"
    );
}

/// Asks about the names in some places of the text. Any answer is good, but there must be one.
fn ask_everywhere(editor: &mut Editor, path: &Path, text: &str, step: usize) {
    let uri = uri(path);
    let lines: Vec<&str> = text.split('\n').collect();
    for (line, text) in lines.iter().enumerate().step_by(step) {
        // Also after the end of the line.
        for column in [0, 3, 7, text.len() / 2, text.len() + 5] {
            for method in ["textDocument/definition", "textDocument/hover"] {
                let place = object([("line", line.into()), ("character", column.into())]);
                let document = object([("uri", uri.as_str().into())]);
                let params = object([("textDocument", document), ("position", place)]);
                let answer = editor.request(method, params);
                assert_eq!(*answer.get("error"), Json::Null, "{answer}");
            }
        }
    }
}

fn examples() -> Vec<PathBuf> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let folder = folder.canonicalize().unwrap();
    let files = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path());
    let mut files: Vec<PathBuf> = files
        .filter(|path| path.extension().is_some_and(|end| end == "dzg"))
        .collect();
    files.sort();
    assert!(files.len() > 5);
    files
}

/// Every example is cut in some places.
#[test]
fn examples_that_are_cut() {
    let path = save_project("lsp_cut", &[]).join("a.dzg");
    let mut editor = Editor::new();
    editor.open(&path, "");
    for example in examples() {
        let text = read(&example);
        for part in 1..6 {
            let mut end = text.len() * part / 6;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            editor.change(&path, &text[..end]);
            ask_everywhere(&mut editor, &path, &text[..end], 9);
        }
    }
    editor.change(&path, "x = 1\nputs x\n");
    assert_eq!(editor.code(&path, "puts §x"), "x : Int");
}

fn spoiled_programs(name: &str, seeds: std::ops::Range<u64>) {
    use dzyga_fuzz::{Case, Corpus, Kind};
    let corpus = Corpus::examples();
    let path = save_project(name, &[]).join("a.dzg");
    let mut editor = Editor::new();
    editor.open(&path, "");
    for seed in seeds {
        let text = Case::new(Kind::Text, seed, &corpus).source;
        editor.change(&path, &text);
        ask_everywhere(&mut editor, &path, &text, 11);
    }
    editor.change(&path, "x = 1\nputs x\n");
    assert_eq!(editor.code(&path, "puts §x"), "x : Int");
}

// They run at the same time.

#[test]
fn spoiled_programs_1() {
    spoiled_programs("lsp_spoiled_1", 0..50);
}

#[test]
fn spoiled_programs_2() {
    spoiled_programs("lsp_spoiled_2", 50..100);
}

#[test]
fn spoiled_programs_3() {
    spoiled_programs("lsp_spoiled_3", 100..150);
}

/// The editor shows what the command prints.
#[test]
fn the_same_as_check() {
    let folder = save_project("lsp_check", &[]);
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join("a.dzg");
    let mut texts: Vec<String> = examples().iter().map(|path| read(path)).collect();
    let corpus = dzyga_fuzz::Corpus::examples();
    let spoiled =
        (0..40).map(|seed| dzyga_fuzz::Case::new(dzyga_fuzz::Kind::Text, seed, &corpus).source);
    texts.extend(spoiled);
    let mut editor = Editor::new();
    editor.open(&path, "");
    let mut wrong = 0;
    for text in texts {
        fs::write(&path, &text).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
        let command = command.arg("check").arg("a.dzg").current_dir(&folder);
        let out = command.stdin(Stdio::null()).output().unwrap();
        let printed = String::from_utf8(out.stderr).unwrap();
        // `a.dzg:3:1: warning: text`
        let mut want: Vec<(String, String)> = printed
            .lines()
            .filter_map(|line| {
                let (line, rest) = line.strip_prefix("a.dzg:")?.split_once(':')?;
                let (_, text) = rest.split_once(": ")?;
                Some((line.to_string(), text.to_string()))
            })
            .collect();
        editor.change(&path, &text);
        let shown = editor.problems(&path);
        let shown = shown.iter().map(|problem| {
            let (kind, rest) = problem.split_once(' ').unwrap();
            let (place, message) = rest.split_once(' ').unwrap();
            let line: usize = place.split_once(':').unwrap().0.parse().unwrap();
            let first = message.lines().next().unwrap_or("");
            let mark = if kind == "warning" { "warning: " } else { "" };
            ((line + 1).to_string(), format!("{mark}{first}"))
        });
        let mut shown: Vec<(String, String)> = shown.collect();
        want.sort();
        shown.sort();
        assert_eq!(shown, want, "{text}\n{printed}");
        wrong += usize::from(!want.is_empty());
    }
    assert!(wrong > 10);
}

#[test]
fn environments_from_spinfile() {
    let code =
        "config App\n  size : Int = 1\n  on :staging\n    size = 2\n  end\nend\nputs App.size\n";
    let folder = project("lsp_environments", &[("main.dzg", code)]);
    let (main, spinfile) = (folder.join("main.dzg"), folder.join("Spinfile"));
    let mut editor = Editor::new();
    editor.open(&main, code);
    let problems = editor.problems(&main);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("`:staging`"), "{problems:?}");
    let text = "dzyga \"0.1\"\nenvironments :development, :test, :staging, :production\n";
    editor.open(&spinfile, text);
    assert_eq!(editor.problems(&main), [""; 0]);
}

#[test]
fn names_from_the_top() {
    let text = "\
module Http
  def get : Int
    1
  end
end
module Shop
  module Http
    def get : Int
      2
    end
  end
  def show
    puts Http.get, ::Http.get
  end
end
";
    let pairs = [
        ("::§Http.get", "1:7-11"),
        ("::Http.§get", "2:6-9"),
        ("puts §Http.get", "7:9-13"),
        ("puts Http.§get", "8:8-11"),
    ];
    check_places("lsp_top", text, &pairs);
}

// Formatting

#[test]
fn formats_an_unsaved_file() {
    let root = project("lsp_format", &[("a.dzg", "y = 2\n")]);
    let path = root.join("a.dzg");
    let mut editor = Editor::new();
    editor.open(&path, "x=1\nputs \"γ\"+x.to_s  # γ");
    let expected = "x = 1\nputs \"γ\" + x.to_s  # γ\n";
    assert_eq!(editor.formatted(&path).as_deref(), Some(expected));
    assert_eq!(read(&path), "y = 2\n");
}

#[test]
fn formats_in_the_style_of_the_project() {
    let root = project(
        "lsp_format_style",
        &[
            ("a.dzg", ""),
            ("m.dzg", "macro twice(x)\n  quote\n    1\n  end\nend\n"),
        ],
    );
    let path = root.join("a.dzg");
    fs::write(root.join("Spinfile"), "format do\n  indent 4\nend\n").unwrap();
    let mut editor = Editor::new();
    editor.open(&path, "def f\n  twice  :a\nend\n");
    let new = editor.formatted(&path);
    assert_eq!(new.as_deref(), Some("def f\n    twice :a\nend\n"));
    // The style can be in the editor too.
    let spinfile = root.join("Spinfile");
    editor.open(&spinfile, "format do\nindent   3\nend\n");
    let new = editor.formatted(&path);
    assert_eq!(new.as_deref(), Some("def f\n   twice :a\nend\n"));
    let new = editor.formatted(&spinfile);
    assert_eq!(new.as_deref(), Some("format do\n   indent 3\nend\n"));
}

#[test]
fn nothing_to_format() {
    let root = project("lsp_format_nothing", &[]);
    let path = root.join("a.dzg");
    let mut editor = Editor::new();
    editor.open(&path, "x = 1\n");
    assert_eq!(editor.formatted(&path), None);
    editor.open(&path, "x=1\ndef f\n");
    assert_eq!(editor.formatted(&path), None);
    editor.open(&path, "x=1\n");
    assert!(editor.formatted(&path).is_some());
    editor.open(&root.join("Spinfile"), "format do\nindent 100\nend\n");
    assert_eq!(editor.formatted(&path), None);
    // The server has never heard of this one.
    let document = object([("uri", uri(&root.join("b.dzg")).into())]);
    let params = object([("textDocument", document)]);
    let answer = editor.request("textDocument/formatting", params);
    assert_eq!(*answer.get("result"), Json::List(Vec::new()));
}

// Spins

const HTTP: &str =
    "module Http\n  # Gets a page.\n  def get(url : String) : String\n    url\n  end\nend\n";

fn with_spin(name: &str, main: &str) -> (PathBuf, PathBuf) {
    let uses = "spin \"http\", path: \"../http\"\n";
    let files = [
        ("app/Spinfile", uses),
        ("app/main.dzg", main),
        ("http/Spinfile", ""),
        ("http/http.dzg", HTTP),
    ];
    let files = files.map(|(name, text)| (name, text.as_bytes()));
    let folder = fs::canonicalize(save_project(name, &files)).unwrap();
    (folder.join("app/main.dzg"), folder.join("http/http.dzg"))
}

#[test]
fn names_of_a_spin() {
    let text = "puts Http.get(\"a\")\n";
    let (main, http) = with_spin("lsp_spin_names", text);
    let mut editor = Editor::new();
    editor.open(&main, text);
    assert_eq!(editor.definition(&main, "Http.§get"), ["http.dzg:3:6-9"]);
    assert_eq!(editor.definition(&main, "§Http.get"), ["http.dzg:1:7-11"]);
    let hover = editor.hover(&main, "Http.§get");
    assert!(hover.contains("Gets a page."), "{hover}");
    assert_eq!(editor.problems(&main), [""; 0]);
    // A file of the spin on its own is a project too.
    editor.open(&http, HTTP);
    assert_eq!(editor.definition(&http, "    §url"), ["http.dzg:3:10-13"]);
}

#[test]
fn an_edit_of_a_spin() {
    let text = "puts Http.get(\"a\")\n";
    let (main, http) = with_spin("lsp_spin_edit", text);
    let mut editor = Editor::new();
    editor.open(&main, text);
    editor.open(&http, HTTP);
    assert_eq!(editor.problems(&main), [""; 0]);
    // Not saved: the project of the spin has no error, the program with it does.
    editor.change(&http, &HTTP.replace("def get", "def load"));
    let problems = editor.problems(&main);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("`get`"), "{problems:?}");
    assert_eq!(editor.problems(&http), [""; 0]);
    // Both programs have this error, it is shown once.
    editor.change(&http, &HTTP.replace("    url\n", "    5\n"));
    let problems = editor.problems(&http);
    assert_eq!(problems.len(), 1, "{problems:?}");
    editor.close(&main);
    assert_eq!(editor.problems(&http).len(), 1);
    editor.change(&http, HTTP);
    assert_eq!(editor.problems(&http), [""; 0]);
}

#[test]
fn a_spin_without_a_folder() {
    let text = "puts 1\n";
    let (main, _) = with_spin("lsp_spin_folder", text);
    let spinfile = main.with_file_name("Spinfile");
    let mut editor = Editor::new();
    editor.open(&main, text);
    editor.open(&spinfile, "spin \"web\", path: \"../web\"\n");
    let problems = editor.problems(&spinfile);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].starts_with("error 0:18-"), "{problems:?}");
    editor.change(&spinfile, &read(&spinfile));
    assert_eq!(editor.problems(&spinfile), [""; 0]);
}

/// A downloaded spin has no `Spinfile.lock` of its own, and this is not a mistake.
#[test]
fn a_file_from_the_cache() {
    let (app, git) = ("app/Spinfile", "git: \"https://example.com");
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let place = |file: &str| format!("cache/spins/http-1.0.0-{commit}/{file}");
    let text = "puts Http.get(\"a\")\n";
    let lock = format!(
        "format 1\nspin http\n  version 1.0.0\n  git https://example.com/http\n  commit {commit}\n"
    );
    let (spinfile, code) = (place("Spinfile"), place("http.dzg"));
    let uses = format!("spin \"http\", {git}/http\"\n");
    let needs = format!("spin \"money\", {git}/money\"\n");
    let files = [
        (app, &*uses),
        ("app/Spinfile.lock", &*lock),
        ("app/main.dzg", text),
        (&*spinfile, ""),
        (&*code, HTTP),
    ];
    let files = files.map(|(name, text)| (name, text.as_bytes()));
    let folder = fs::canonicalize(save_project("lsp_cache", &files)).unwrap();
    let mut editor = Editor::start_with(&folder.join("cache")).ready();
    let main = folder.join("app/main.dzg");
    editor.open(&main, text);
    assert_eq!(editor.problems(&main), [""; 0]);
    assert_eq!(editor.definition(&main, "Http.§get"), ["http.dzg:3:6-9"]);

    let (spinfile, http) = (folder.join(spinfile), folder.join(code));
    fs::write(&spinfile, needs).unwrap();
    let mut editor = Editor::start_with(&folder.join("cache")).ready();
    editor.open(&http, HTTP);
    assert_eq!(editor.problems(&spinfile), [""; 0]);
    assert_eq!(editor.definition(&http, "    §url"), ["http.dzg:3:10-13"]);
    // The project that needs it shows the problem.
    editor.open(&main, text);
    let problems = editor.problems(&spinfile);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("run `dzyga install`"), "{problems:?}");
}

/// The project from `programs/` with two spins.
#[test]
fn shop_from_programs() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../programs/shop");
    let folder = fs::canonicalize(folder).unwrap();
    let cart = folder.join("lib/cart.dzg");
    let mut editor = Editor::new();
    editor.open(&cart, &read(&cart));
    assert_eq!(editor.problems(&cart), [""; 0]);
    let place = editor.definition(&cart, "Invoice.§delivery(goods)");
    assert!(place[0].starts_with("cart.dzg:"), "{place:?}");
    let place = editor.definition(&cart, "::Invoice.§goods(lines)");
    assert!(place[0].starts_with("invoice.dzg:"), "{place:?}");
}

// Members of a repository

const MEMBER: &str = "config App\n  size : Int = 1\n  on :staging\n    size = 2\n  end\nend\n";

#[test]
fn environments_from_the_root_of_a_repository() {
    let root = "members \"apps/*\"\nenvironments :development, :test, :staging, :production\n";
    let files = [
        ("Spinfile", root),
        ("apps/web/Spinfile", ""),
        ("apps/web/main.dzg", MEMBER),
    ];
    let folder = project("lsp_members", &files);
    let (main, spinfile) = (folder.join("apps/web/main.dzg"), folder.join("Spinfile"));
    let mut editor = Editor::new();
    editor.open(&main, MEMBER);
    assert_eq!(editor.problems(&main), [""; 0]);
    editor.open(&spinfile, root);
    editor.change(&spinfile, &root.replace(" :staging,", ""));
    let problems = editor.problems(&main);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("`:staging`"), "{problems:?}");
    // Not a member any more, and then a member again.
    editor.change(&spinfile, &root.replace("apps/*", "apps"));
    assert_eq!(editor.problems(&main).len(), 1);
    editor.change(&spinfile, root);
    assert_eq!(editor.problems(&main), [""; 0]);
}

#[test]
fn wrong_members() {
    let root = "members \"apps/*\", \"libs/*\"\n";
    let files = [
        ("Spinfile", root),
        ("apps/web/Spinfile", ""),
        ("apps/web/main.dzg", "puts 1\n"),
    ];
    let folder = project("lsp_wrong_members", &files);
    let (main, spinfile) = (folder.join("apps/web/main.dzg"), folder.join("Spinfile"));
    let mut editor = Editor::new();
    editor.open(&main, "puts 1\n");
    editor.open(&spinfile, root);
    let problems = editor.problems(&spinfile);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("0:18"), "{problems:?}");
    assert!(problems[0].contains("`libs/*`"), "{problems:?}");
}

#[test]
fn style_from_the_root_of_a_repository() {
    let files = [
        (
            "Spinfile",
            "members \"apps/*\"\nformat do\n  indent 4\nend\n",
        ),
        ("apps/web/Spinfile", ""),
        ("apps/web/main.dzg", ""),
    ];
    let folder = project("lsp_members_style", &files);
    let main = folder.join("apps/web/main.dzg");
    let mut editor = Editor::new();
    editor.open(&main, "if true\n  puts 1\nend\n");
    let new = editor.formatted(&main);
    assert_eq!(new.as_deref(), Some("if true\n    puts 1\nend\n"));
}

#[test]
fn a_patch_of_a_spin() {
    let text = "puts Http.get(\"a\")\n";
    let (main, http) = with_spin("lsp_patch", text);
    let patch = main.with_file_name("patch.dzg");
    let lock =
        "format 2\n\npatch Http.get\n  | def get(url : String) : String\n  |   url\n  | end\n";
    fs::write(main.with_file_name("Spinfile.lock"), lock).unwrap();
    let good = "patch Http\n  def get(url : String) : String\n    name = original\n    \"#{name}#{url}\"\n  end\nend\n";
    let bad = good.replace("url : String", "url : Int");
    let mut editor = Editor::new();
    editor.open(&main, text);
    editor.open(&patch, &bad);
    let problems = editor.problems(&patch);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with("error 1:6-9 a patch cannot change"),
        "{problems:?}"
    );
    editor.change(&patch, good);
    assert_eq!(editor.problems(&patch), [""; 0]);
    assert_eq!(editor.definition(&patch, "§url}"), ["patch.dzg:2:10-13"]);
    assert_eq!(editor.definition(&patch, "#{§name}"), ["patch.dzg:3:4-8"]);
    // The description of the method is in the spin.
    let hover = editor.hover(&main, "Http.§get");
    assert!(hover.contains("Gets a page."), "{hover}");
    // Not saved: the method is not the same any more.
    editor.open(&http, &HTTP.replace("    url\n", "    url.upcase\n"));
    let problems = editor.problems(&patch);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].contains("`Http.get` has changed"),
        "{problems:?}"
    );
}

#[test]
fn more_precise_result() {
    let text = "\
class Animal
  def copy : Animal
    Animal.new
  end
end
class Dog < Animal
  def copy : Dog
    Dog.new
  end
end
dog = Dog.new
pet : Animal = dog
puts dog.copy
puts pet.copy
";
    let (mut editor, path) = one("lsp_more_precise", text);
    assert_eq!(editor.problems(&path), [""; 0]);
    for (part, hover, place) in [
        ("puts dog.§copy", "Dog.copy : Dog", "a.dzg:7:6-10"),
        ("puts pet.§copy", "Animal.copy : Animal", "a.dzg:2:6-10"),
    ] {
        assert_eq!(editor.code(&path, part), hover, "{part}");
        assert_eq!(editor.definition(&path, part), [place], "{part}");
    }
}

#[test]
fn struct_of_one_value() {
    let text = "\
struct OrderId(Int)
struct Last(OrderId)
def show(id : OrderId) : Int
  id.value
end
last = Last.new(OrderId.new(5))
puts show(last.value)
case last
in Last(OrderId(n)) then puts n
end
";
    let pairs = [
        ("(id : §OrderId", "1:7-14"),
        ("Last(§OrderId)\ndef", "1:7-14"),
        ("new(§OrderId.new", "1:7-14"),
        ("in Last(§OrderId", "1:7-14"),
        ("id.§value", "1:15-18"),
        ("last.§value", "2:12-19"),
        ("puts §n", "9:16-17"),
    ];
    check_places("lsp_one_value", text, &pairs);
    let (mut editor, path) = one("lsp_one_value_hover", text);
    assert_eq!(editor.code(&path, "(id : §OrderId"), "struct OrderId(Int)");
    assert_eq!(editor.code(&path, "last.§value"), "Last.value : OrderId");
}

#[test]
fn second_names_of_types() {
    let text = "\
type Rows = Hash(String, Int)
module Shop
  class User
    name : String
    def self.guest : User
      User.new(name: \"guest\")
    end
  end
  type Users = Array(User)
end
type Member = Shop::User
def total(rows : Rows) : Int
  rows.size
end
def all(users : Shop::Users) : Member
  Member.guest
end
rows : Rows = {}
puts total(rows), all([Member.new(name: \"a\")]).name
";
    let pairs = [
        ("total(rows : §Rows", "1:5-9"),
        ("Shop::§Users", "9:7-12"),
        ("Array(§User)", "3:8-12"),
        (") : §Member", "11:5-11"),
        ("Member = Shop::§User", "3:8-12"),
        ("[§Member.new", "11:5-11"),
        ("Member.§guest", "5:13-18"),
        (").§name", "4:4-8"),
        ("rows : §Rows = {}", "1:5-9"),
    ];
    check_places("lsp_type_names", text, &pairs);
    let (mut editor, path) = one("lsp_type_names_hover", text);
    let shown = editor.code(&path, "total(rows : §Rows");
    assert_eq!(shown, "type Rows = Hash(String, Int)");
}
