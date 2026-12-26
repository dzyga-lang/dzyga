//! `dzyga run --watch`. The tests wait for lines in the output, not for time, and make the next
//! change only after a line from the previous one.

mod common;

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, SystemTime};

use common::*;

const DONE: &str = "dzyga: exit code 0, waiting for changes. Stop: Ctrl+C";
const BROKEN: &str = "dzyga: error, waiting for changes. Stop: Ctrl+C";
const OLD_WORKS: &str = "dzyga: error, the old version is still running";
const HELLO: &str = "def hello : String\n  \"hello\"\nend";

/// Lines of one stream. Another thread reads them: the reading might never end.
struct Lines(Receiver<String>);

impl Lines {
    fn new(from: impl Read + Send + 'static) -> Self {
        let (send, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(from).lines() {
                if send.send(line.unwrap()).is_err() {
                    return;
                }
            }
        });
        Self(lines)
    }

    /// `None` if the stream has ended.
    #[track_caller]
    fn next(&self) -> Option<String> {
        match self.0.recv_timeout(LIMIT) {
            Ok(line) => Some(line),
            Err(RecvTimeoutError::Disconnected) => None,
            Err(RecvTimeoutError::Timeout) => panic!("no line for too long"),
        }
    }

    /// The next lines are exactly these.
    #[track_caller]
    fn expect(&self, lines: &[&str]) {
        for line in lines {
            assert_eq!(self.next().as_deref(), Some(*line));
        }
    }

    /// The lines before this one, the line itself is not in the answer.
    #[track_caller]
    fn until(&self, last: &str) -> Vec<String> {
        let mut lines = Vec::new();
        loop {
            match self.next() {
                Some(line) if line == last => return lines,
                Some(line) => lines.push(line),
                None => panic!("no line {last:?}, got {lines:#?}"),
            }
        }
    }
}

fn save_files(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let files = files.iter().map(|(name, text)| (*name, text.as_bytes()));
    let files: Vec<_> = files.collect();
    save_project(&format!("watch_{name}"), &files)
}

fn command(folder: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
    command.env_remove("DZYGA_ENV");
    command
        .args(["run", "--watch"])
        .args(args)
        .current_dir(folder)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // A group of its own, to stop everyone at once.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command
}

/// A running command. Both the command and the program stop together with this value.
struct Watch {
    folder: PathBuf,
    input: Option<ChildStdin>,
    out: Lines,
    errors: Lines,
    command: Running,
}

impl Watch {
    /// Starts `dzyga run --watch` in a new directory with these files.
    fn start(name: &str, files: &[(&str, &str)], args: &[&str]) -> Self {
        Self::start_in(save_files(name, files), args, Stdio::piped())
    }

    fn start_in(folder: PathBuf, args: &[&str], input: Stdio) -> Self {
        let mut command = command(&folder, args);
        command.stdin(input);
        Self::of(folder, command)
    }

    fn of(folder: PathBuf, mut command: Command) -> Self {
        let mut command = Running(command.spawn().unwrap());
        Self {
            folder,
            input: command.0.stdin.take(),
            out: Lines::new(command.0.stdout.take().unwrap()),
            errors: Lines::new(command.0.stderr.take().unwrap()),
            command,
        }
    }

    /// A program from a single file `a.dzg`, there is no project.
    fn one(name: &str, text: &str) -> Self {
        Self::start(name, &[("a.dzg", text)], &["a.dzg"])
    }

    /// Saves the file in an instant: otherwise on a busy machine the command could see it
    /// empty.
    fn save(&self, name: &str, text: &str) {
        // Not `.dzg`, so the command does not watch it.
        let new = self.folder.join("new text");
        fs::write(&new, text).unwrap();
        fs::rename(new, self.folder.join(name)).unwrap();
    }

    /// A new time with the same text. Different every time.
    fn touch(&self, name: &str) {
        let file = File::options().write(true).open(self.folder.join(name));
        let file = file.unwrap();
        let before = file.metadata().unwrap().modified().unwrap();
        let time = before.max(SystemTime::now()) + Duration::from_secs(60);
        file.set_modified(time).unwrap();
    }

    /// The `lib` directory with these files appears in an instant.
    fn add_lib(&self, files: &[&str]) {
        let new = self.folder.join(".new");
        fs::create_dir(&new).unwrap();
        for file in files {
            fs::write(new.join(file), "").unwrap();
        }
        fs::rename(new, self.folder.join("lib")).unwrap();
    }

    fn remove(&self, name: &str) {
        fs::remove_file(self.folder.join(name)).unwrap();
    }

    /// A change of these files started the program, and it reached the end.
    #[track_caller]
    fn expect_run(&self, names: &str, out: &str) {
        self.errors.expect(&[&changed(names), DONE]);
        self.out.expect(&[out]);
    }

    /// The process with the program.
    #[cfg(unix)]
    #[track_caller]
    fn program(&self) -> u32 {
        match children(self.command.0.id())[..] {
            [id] => id,
            ref ids => panic!("expected one process, got {}", ids.len()),
        }
    }

    fn stop(&mut self) {
        #[cfg(unix)]
        kill_group("KILL", self.command.0.id());
        let _ = self.command.0.kill();
        let _ = self.command.0.wait();
    }

    /// Stops the command. There are no extra lines in either stream.
    #[track_caller]
    fn end(mut self) {
        // It has not ended by itself.
        assert_eq!(self.command.0.try_wait().unwrap(), None);
        self.stop();
        assert_eq!(self.out.next(), None);
        assert_eq!(self.errors.next(), None);
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // After `end` the process is gone, and its number could have gone to another one.
        if let Ok(None) = self.command.0.try_wait() {
            self.stop();
        }
    }
}

/// A signal to the command and the program at once. They may already be gone.
#[cfg(unix)]
fn kill_group(signal: &str, command: u32) {
    let (signal, group) = (format!("-{signal}"), format!("-{command}"));
    let _ = Command::new("kill").args([&signal, "--", &group]).status();
}

fn changed(names: &str) -> String {
    format!("dzyga: changed {names}, restarting")
}

fn reloaded(names: &str) -> String {
    format!("dzyga: changed {names}, reloaded")
}

// Running with `--watch`

#[test]
fn change() {
    let watch = Watch::one("change", "puts \"a\"");
    watch.out.expect(&["a"]);
    watch.errors.expect(&[DONE]);
    watch.save("a.dzg", "puts \"b\"");
    watch.expect_run("a.dzg", "b");
    watch.end();
}

#[test]
fn arguments() {
    let files = [("a.dzg", "puts ARGS")];
    let watch = Watch::start("arguments", &files, &["a.dzg", "x", "--watch"]);
    let args = "[\"x\", \"--watch\"]";
    watch.out.expect(&[args]);
    watch.errors.expect(&[DONE]);
    watch.touch("a.dzg");
    watch.expect_run("a.dzg", args);
    watch.end();
}

#[test]
fn option_twice() {
    let files = [("a.dzg", "puts ARGS")];
    let watch = Watch::start("option_twice", &files, &["--watch", "a.dzg"]);
    watch.out.expect(&["[]"]);
    watch.errors.expect(&[DONE]);
    watch.end();
}

// Messages of the command

#[test]
fn all_messages() {
    let watch = Watch::one("all_messages", "puts \"a\"");
    watch.errors.expect(&[DONE]);
    watch.touch("a.dzg");
    watch.errors.expect(&[&changed("a.dzg"), DONE]);
    watch.out.expect(&["a", "a"]);
    watch.end();
}

// Output at once and restart

#[test]
fn output_is_seen_at_once() {
    let watch = Watch::one("output_at_once", "puts \"a\"\nloop { }");
    watch.out.expect(&["a"]);
    watch.end();
}

#[test]
fn endless_loop() {
    let text = "begin\n  puts \"a\"\n  loop { }\nfinally\n  puts \"closed\"\nend";
    let watch = Watch::one("endless_loop", text);
    watch.out.expect(&["a"]);
    watch.save("a.dzg", "puts \"b\"");
    watch.expect_run("a.dzg", "b");
    watch.end();
}

#[test]
fn program_that_waits_for_input() {
    let watch = Watch::one("waits_for_input", "puts \"a\"\nputs gets");
    watch.out.expect(&["a"]);
    watch.save("a.dzg", "puts \"b\"");
    watch.expect_run("a.dzg", "b");
    watch.end();
}

#[cfg(unix)]
#[test]
fn old_process_is_gone_before_the_new_one() {
    let watch = Watch::one("old_process", "puts 0\nloop { }");
    watch.out.expect(&["0"]);
    let mut old = watch.program();
    for n in ["1", "2", "3"] {
        watch.save("a.dzg", &format!("puts {n}\nloop {{ }}"));
        watch.out.expect(&[n]);
        // Those that have already ended are not here, even if the system still remembers them.
        assert!(!processes().iter().any(|(id, _)| *id == old));
        let new = watch.program();
        assert_ne!(new, old);
        old = new;
        watch.errors.expect(&[&changed("a.dzg")]);
    }
    watch.end();
}

/// Everything the program printed is kept.
#[test]
fn long_output_is_kept() {
    let text = "for n in 1..20_000\n  puts n\nend\nputs \"all\"\nloop { }";
    let watch = Watch::one("long_output", text);
    assert_eq!(watch.out.until("all").len(), 20_000);
    watch.save("a.dzg", "puts \"b\"");
    watch.expect_run("a.dzg", "b");
    watch.end();
}

// An error in a change and the message about waiting

#[test]
fn error_while_the_program_works() {
    let text = "puts \"Name?\"\nputs \"old: #{gets}\"";
    let mut watch = Watch::one("error_while_works", text);
    watch.out.expect(&["Name?"]);
    watch.save("a.dzg", "puts \"new\"\nputs nmae");
    let error = watch.errors.until(OLD_WORKS);
    assert!(error[0].starts_with("a.dzg:2:6: "), "{error:?}");
    let input = watch.input.as_mut().unwrap();
    input.write_all("Anya\n".as_bytes()).unwrap();
    watch.out.expect(&["old: Anya"]);
    watch.errors.expect(&[DONE]);
    watch.end();
}

#[test]
fn error_at_the_start() {
    let watch = Watch::one("error_at_the_start", "puts nmae");
    let error = watch.errors.until(BROKEN);
    assert!(error[0].starts_with("a.dzg:1:6: "), "{error:?}");
    watch.save("a.dzg", "puts \"b\"");
    watch.expect_run("a.dzg", "b");
    watch.end();
}

#[test]
fn error_after_the_program_ended() {
    let watch = Watch::one("error_after_the_end", "puts \"a\"");
    watch.out.expect(&["a"]);
    watch.errors.expect(&[DONE]);
    watch.save("a.dzg", "puts nmae");
    let error = watch.errors.until(BROKEN);
    assert!(error[0].starts_with("a.dzg:1:6: "), "{error:?}");
    // The old text is back: this is a change too.
    watch.save("a.dzg", "puts \"a\"");
    watch.expect_run("a.dzg", "a");
    watch.end();
}

#[test]
fn error_in_spinfile() {
    let files = [("Spinfile", "dzyga \"0.1\""), ("main.dzg", "puts \"a\"")];
    let watch = Watch::start("error_in_spinfile", &files, &["main.dzg"]);
    watch.out.expect(&["a"]);
    watch.errors.expect(&[DONE]);
    watch.save("Spinfile", "dzyga \"9.9\"");
    let error = watch.errors.until(BROKEN);
    assert!(error[0].starts_with("Spinfile:1:7: "), "{error:?}");
    watch.save("Spinfile", "dzyga \"0.1\"");
    watch.expect_run("Spinfile", "a");
    watch.end();
}

#[test]
fn removed_file_comes_back() {
    let watch = Watch::one("removed_file", "puts \"a\"");
    watch.out.expect(&["a"]);
    watch.errors.expect(&[DONE]);
    watch.remove("a.dzg");
    let error = watch.errors.until(BROKEN);
    assert_eq!(error.len(), 1);
    assert!(error[0].ends_with("`a.dzg`: no such file"), "{error:?}");
    watch.save("a.dzg", "puts \"b\"");
    watch.expect_run("a.dzg", "b");
    watch.end();
}

#[test]
fn warning_is_printed_once() {
    let text = "n = 1\nfor n in 1..2\nend\nputs \"a\"";
    let watch = Watch::one("warning", text);
    let count = |lines: &[String]| {
        let lines = lines.iter();
        lines.filter(|line| line.contains("warning")).count()
    };
    assert_eq!(count(&watch.errors.until(DONE)), 1);
    watch.touch("a.dzg");
    watch.errors.expect(&[&changed("a.dzg")]);
    assert_eq!(count(&watch.errors.until(DONE)), 1);
    // Warnings of the new version are shown together with the error.
    watch.save("a.dzg", &format!("{text}\nputs nmae"));
    let lines = watch.errors.until(BROKEN);
    assert_eq!(count(&lines), 1, "{lines:#?}");
    assert!(lines.iter().any(|line| line.starts_with("a.dzg:5:6: ")));
    watch.out.expect(&["a", "a"]);
    watch.end();
}

/// The file was closed while the program was running and then opened.
#[cfg(unix)]
#[test]
fn file_without_access() {
    use std::os::unix::fs::PermissionsExt;

    let watch = Watch::one("without_access", "puts \"a\"\nloop { }");
    watch.out.expect(&["a"]);
    let set = |mode| {
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(watch.folder.join("a.dzg"), mode).unwrap();
    };
    set(0o000);
    // For root there are no closed files.
    if fs::read(watch.folder.join("a.dzg")).is_ok() {
        return;
    }
    let error = watch.errors.until(OLD_WORKS);
    assert!(error[0].ends_with("`a.dzg`: access denied"), "{error:?}");
    set(0o644);
    watch.errors.expect(&[&changed("a.dzg")]);
    watch.out.expect(&["a"]);
    watch.end();
}

// The program has ended

#[test]
fn exit_code() {
    let watch = Watch::one("exit_code", "exit 3");
    let code = "dzyga: exit code 3, waiting for changes. Stop: Ctrl+C";
    watch.errors.expect(&[code]);
    watch.save("a.dzg", "puts \"b\"");
    watch.expect_run("a.dzg", "b");
    watch.end();
}

#[test]
fn panic_in_the_program() {
    let watch = Watch::one("panic", "puts 1 / 0");
    let code = "dzyga: exit code 1, waiting for changes. Stop: Ctrl+C";
    let error = watch.errors.until(code);
    assert_eq!(error[0], "a.dzg:1:6: ZeroDivisionError: division by zero");
    watch.save("a.dzg", "puts 10 / 2");
    watch.expect_run("a.dzg", "5");
    watch.end();
}

#[cfg(unix)]
#[test]
fn killed_program() {
    let watch = Watch::one("killed", "puts \"a\"\nloop { }");
    watch.out.expect(&["a"]);
    kill("KILL", watch.program());
    let stopped = "dzyga: program was stopped, waiting for changes. Stop: Ctrl+C";
    watch.errors.expect(&[stopped]);
    watch.save("a.dzg", "puts \"b\"");
    watch.expect_run("a.dzg", "b");
    watch.end();
}

// Input after a restart

#[test]
fn input_from_a_file() {
    let files = [("a.dzg", "puts gets"), ("in.txt", "0\n1\n2\n")];
    // The second time the first two characters were read before the command.
    for (name, read, expected) in [("input_file", 0, "0"), ("input_rest", 2, "1")] {
        let folder = save_files(name, &files);
        let mut input = File::open(folder.join("in.txt")).unwrap();
        input.read_exact(&mut vec![0; read]).unwrap();
        let watch = Watch::start_in(folder, &["a.dzg"], input.into());
        watch.out.expect(&[expected]);
        watch.errors.expect(&[DONE]);
        for _ in 0..2 {
            watch.touch("a.dzg");
            watch.expect_run("a.dzg", expected);
        }
        watch.end();
    }
}

/// A stopped program has managed to read something too.
#[test]
fn input_from_a_file_after_a_stop() {
    let files = [("a.dzg", "puts gets\nloop { }"), ("in.txt", "1\n2\n")];
    let folder = save_files("input_stop", &files);
    let input = File::open(folder.join("in.txt")).unwrap();
    let watch = Watch::start_in(folder, &["a.dzg"], input.into());
    watch.out.expect(&["1"]);
    watch.touch("a.dzg");
    watch.out.expect(&["1"]);
    watch.errors.expect(&[&changed("a.dzg")]);
    watch.end();
}

#[test]
fn input_from_a_pipe() {
    let mut watch = Watch::one("input_pipe", "puts gets");
    let mut input = watch.input.take().unwrap();
    input.write_all(b"1\n").unwrap();
    watch.out.expect(&["1"]);
    watch.errors.expect(&[DONE]);
    watch.touch("a.dzg");
    watch.errors.expect(&[&changed("a.dzg")]);
    input.write_all(b"2\n").unwrap();
    watch.out.expect(&["2"]);
    watch.errors.expect(&[DONE]);
    watch.end();
}

// End of the command

/// The signal that ended the command. If it has not ended, the test fails.
#[cfg(unix)]
#[track_caller]
fn signal(watch: &mut Watch) -> Option<i32> {
    // The output closes together with the command and the program.
    while watch.out.next().is_some() {}
    let status = watch.command.0.wait().unwrap();
    std::os::unix::process::ExitStatusExt::signal(&status)
}

/// Ctrl+C in a terminal is `INT` to the whole group.
#[cfg(unix)]
#[test]
fn ctrl_c() {
    for (name, text) in [
        (
            "ctrl_c_loop",
            "puts \"a\"\nbegin\n  loop { }\nfinally\n  puts \"closed\"\nend",
        ),
        ("ctrl_c_gets", "puts \"a\"\ngets"),
        (
            "ctrl_c_actor",
            "actor A\n  def on_stop\n    puts \"stop\"\n  end\nend\nA.spawn\nputs \"a\"\nloop { }",
        ),
    ] {
        let mut watch = Watch::one(name, text);
        watch.out.expect(&["a"]);
        let program = watch.program();
        kill_group("INT", watch.command.0.id());
        // The program printed nothing except `a`.
        assert_eq!(watch.out.next(), None);
        assert_eq!(signal(&mut watch), Some(2));
        check_gone(&[program]);
    }
}

#[cfg(unix)]
#[test]
fn ctrl_c_while_waiting() {
    let mut watch = Watch::one("ctrl_c_waiting", "puts \"a\"");
    watch.errors.expect(&[DONE]);
    kill_group("INT", watch.command.0.id());
    assert_eq!(signal(&mut watch), Some(2));
    assert_eq!(watch.errors.next(), None);
}

/// Only the command was stopped: an endless program does not stay without it and does not run
/// `finally`.
#[cfg(unix)]
#[test]
fn program_ends_with_the_command() {
    let text = "puts \"a\"\nbegin\n  loop { }\nfinally\n  puts \"closed\"\nend";
    for (name, number) in [("KILL", 9), ("INT", 2), ("TERM", 15)] {
        let mut watch = Watch::one(&format!("ends_{name}"), text);
        watch.out.expect(&["a"]);
        let program = watch.program();
        kill(name, watch.command.0.id());
        assert_eq!(watch.out.next(), None);
        assert_eq!(signal(&mut watch), Some(number));
        check_gone(&[program]);
    }
}

/// The error stream is closed. The command ends when it has something to say.
#[test]
fn closed_errors() {
    for (name, text) in [
        ("closed_errors_end", "puts \"a\""),
        ("closed_errors_typo", "puts \"a\"\nloop { }"),
    ] {
        let folder = save_files(name, &[("a.dzg", text)]);
        let child = command(&folder, &["a.dzg"]).stdin(Stdio::null()).spawn();
        let mut child = Running(child.unwrap());
        drop(child.0.stderr.take());
        let out = Lines::new(child.0.stdout.take().unwrap());
        out.expect(&["a"]);
        // The first program has already ended, the second one has to be stopped.
        if text.contains("loop") {
            let new = folder.join("new text");
            fs::write(&new, "puts nmae").unwrap();
            fs::rename(new, folder.join("a.dzg")).unwrap();
        }
        // The output is closed, so the program is gone too.
        assert_eq!(out.next(), None);
        assert_eq!(child.0.wait().unwrap().code(), Some(1));
    }
}

// A file that cannot be watched

/// The command ended at once with code 1, and the error stream has one line: the name and the
/// reason.
#[track_caller]
fn check_refused(folder: &Path, file: &str, reason: &str) {
    let mut watch = Watch::start_in(folder.to_path_buf(), &[file], Stdio::piped());
    let line = format!("dzyga: could not read `{file}`: {reason}");
    watch.errors.expect(&[&line]);
    assert_eq!(watch.errors.next(), None);
    assert_eq!(watch.out.next(), None);
    assert_eq!(watch.command.0.wait().unwrap().code(), Some(1));
}

#[test]
fn missing_file_and_folder() {
    let folder = save_files("missing", &[("lib/a.dzg", "")]);
    check_refused(&folder, "missing.dzg", "no such file");
    check_refused(&folder, "lib", "it is a directory");
}

#[cfg(unix)]
#[test]
fn file_without_access_at_the_start() {
    use std::os::unix::fs::PermissionsExt;

    let folder = save_files("closed_at_the_start", &[("a.dzg", "puts 1")]);
    let path = folder.join("a.dzg");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    // For root there are no closed files.
    if fs::read(&path).is_err() {
        check_refused(&folder, "a.dzg", "access denied");
    }
}

#[cfg(unix)]
const NOT_A_FILE: &str = "it is not a regular file, it cannot be watched";

#[cfg(unix)]
fn make_pipe(path: &Path) {
    let made = Command::new("mkfifo").arg(path).status();
    assert!(made.unwrap().success());
}

#[cfg(unix)]
#[test]
fn pipe_instead_of_a_file() {
    let folder = save_files("pipe", &[("b.dzg", "puts 1")]);
    make_pipe(&folder.join("a.dzg"));
    check_refused(&folder, "a.dzg", NOT_A_FILE);
    check_refused(&folder, "/dev/stdin", NOT_A_FILE);
    // Input from a regular file would be empty the second time.
    let input = File::open(folder.join("b.dzg")).unwrap();
    let mut watch = Watch::start_in(folder, &["/dev/stdin"], input.into());
    let line = format!("dzyga: could not read `/dev/stdin`: {NOT_A_FILE}");
    watch.errors.expect(&[&line]);
    assert_eq!(watch.out.next(), None);
    assert_eq!(watch.command.0.wait().unwrap().code(), Some(1));
}

/// The file was replaced by a pipe during the run: the command does not read it and keeps waiting.
#[cfg(unix)]
#[test]
fn file_becomes_a_pipe() {
    let watch = Watch::one("becomes_a_pipe", "puts \"a\"\nloop { }");
    watch.out.expect(&["a"]);
    let pipe = watch.folder.join("pipe");
    make_pipe(&pipe);
    fs::rename(pipe, watch.folder.join("a.dzg")).unwrap();
    let error = watch.errors.until(OLD_WORKS);
    let line = format!("dzyga: could not read `a.dzg`: {NOT_A_FILE}");
    assert_eq!(error, [line]);
    watch.save("a.dzg", "puts \"b\"");
    watch.expect_run("a.dzg", "b");
    watch.end();
}

// What is watched

#[test]
fn another_file_of_the_project() {
    let files = [
        ("Spinfile", ""),
        ("main.dzg", "puts hello"),
        ("lib/text.dzg", HELLO),
    ];
    let watch = Watch::start("another_file", &files, &["main.dzg"]);
    watch.out.expect(&["hello"]);
    watch.errors.expect(&[DONE]);
    watch.save("lib/text.dzg", &HELLO.replace("\"hello\"", "\"bye\""));
    watch.expect_run("lib/text.dzg", "bye");
    watch.end();
}

#[test]
fn saved_with_a_rename() {
    let watch = Watch::one("rename", "puts 0");
    watch.out.expect(&["0"]);
    watch.errors.expect(&[DONE]);
    for text in ["1", "2"] {
        let new = watch.folder.join("a.dzg~");
        fs::write(&new, format!("puts {text}")).unwrap();
        fs::rename(new, watch.folder.join("a.dzg")).unwrap();
        watch.expect_run("a.dzg", text);
    }
    watch.end();
}

/// A project with a single `main.dzg` that prints `a` and has already ended.
fn start_project(name: &str) -> Watch {
    let files = [
        ("Spinfile", ""),
        ("main.dzg", "puts \"a\""),
        ("notes.txt", ""),
        (".old/a.dzg", ""),
        ("tools/Spinfile", ""),
        ("tools/c.dzg", ""),
    ];
    let watch = Watch::start(name, &files, &["main.dzg"]);
    watch.out.expect(&["a"]);
    watch.errors.expect(&[DONE]);
    watch
}

#[test]
fn new_and_removed_file() {
    let watch = start_project("new_and_removed");
    watch.add_lib(&["new.dzg"]);
    watch.expect_run("lib/new.dzg", "a");
    watch.remove("lib/new.dzg");
    watch.expect_run("lib/new.dzg", "a");
    watch.end();
}

#[test]
fn comment_in_spinfile() {
    let watch = start_project("comment_in_spinfile");
    watch.save("Spinfile", "# shop");
    watch.expect_run("Spinfile", "a");
    watch.end();
}

#[test]
fn spinfile_appears() {
    let files = [("a.dzg", "puts hello"), ("b.dzg", HELLO)];
    let watch = Watch::start("spinfile_appears", &files, &["a.dzg"]);
    let error = watch.errors.until(BROKEN);
    assert!(
        error[0].starts_with("a.dzg:1:6: unknown name `hello`"),
        "{error:?}"
    );
    watch.save("Spinfile", "");
    watch.expect_run("Spinfile", "hello");
    watch.end();
}

/// If the first change had started something, there would be an extra line or name.
#[test]
fn file_without_a_project() {
    let files = [("a.dzg", "puts 1"), ("b.dzg", "")];
    let watch = Watch::start("no_project", &files, &["a.dzg"]);
    watch.out.expect(&["1"]);
    watch.errors.expect(&[DONE]);
    watch.save("b.dzg", "# 1");
    watch.save("a.dzg", "puts 23");
    watch.expect_run("a.dzg", "23");
    watch.end();
}

#[test]
fn files_that_are_left_out() {
    let watch = start_project("left_out");
    for name in ["notes.txt", ".old/a.dzg", "tools/c.dzg"] {
        watch.save(name, "# 1");
    }
    watch.save("main.dzg", "puts \"bc\"");
    watch.expect_run("main.dzg", "bc");
    watch.end();
}

// Several changes in a row and the message about changes

#[test]
fn two_files() {
    let watch = start_project("two_files");
    watch.add_lib(&["a.dzg", "b.dzg"]);
    watch.expect_run("lib/a.dzg, lib/b.dzg", "a");
    watch.end();
}

/// The second change comes at different moments of the check of the first one.
#[test]
fn change_during_a_restart() {
    let watch = Watch::one("change_during_a_restart", "puts \"start\"");
    watch.out.expect(&["start"]);
    for round in 0..6 {
        watch.save("a.dzg", &format!("puts \"first {round}\""));
        std::thread::sleep(Duration::from_millis(round * 40));
        watch.save("a.dzg", &format!("puts \"last {round}\""));
        watch.out.until(&format!("last {round}"));
    }
}

#[test]
fn many_files() {
    let watch = start_project("many_files");
    watch.add_lib(&["a.dzg", "b.dzg", "c.dzg", "d.dzg", "e.dzg"]);
    watch.expect_run("lib/a.dzg, lib/b.dzg, lib/c.dzg and 2 more", "a");
    watch.end();
}

#[test]
fn type_error_in_a_change() {
    let watch = Watch::one("type_error", "puts 1");
    watch.out.expect(&["1"]);
    watch.errors.expect(&[DONE]);
    watch.save("a.dzg", "puts 2\nx : Int = 1.5");
    let lines = watch.errors.until(BROKEN);
    assert!(
        lines.iter().any(|line| line.contains("a.dzg:2:11: ")),
        "{lines:?}"
    );
    watch.save("a.dzg", "puts 3\nx : Int = 2");
    watch.expect_run("a.dzg", "3");
    watch.end();
}

// Files for macros

const COUNTRIES: &str = "macro countries(path)\n  list = File.read!(path.value).lines\n  quote\n    $list\n  \
                         end\nend\nputs countries(\"countries.txt\").size\n";

#[test]
fn file_for_a_macro() {
    for files in [&["Spinfile"][..], &[]] {
        let mut all = vec![("a.dzg", COUNTRIES), ("countries.txt", "ua\n")];
        all.extend(files.iter().map(|name| (*name, "")));
        let watch = Watch::start(&format!("macro_file_{}", files.len()), &all, &["a.dzg"]);
        watch.out.expect(&["1"]);
        watch.errors.expect(&[DONE]);
        watch.save("countries.txt", "ua\npl\n");
        watch.expect_run("countries.txt", "2");
        watch.save("countries.txt", "ua\npl\nde");
        watch.expect_run("countries.txt", "3");
        // Now nobody reads it.
        watch.save("a.dzg", "puts \"none\"");
        watch.expect_run("a.dzg", "none");
        watch.save("countries.txt", "ua");
        watch.save("a.dzg", "puts \"last\"");
        watch.expect_run("a.dzg", "last");
        watch.end();
    }
}

#[test]
fn file_for_a_macro_appeared() {
    let watch = Watch::start("macro_file_appeared", &[("a.dzg", COUNTRIES)], &["a.dzg"]);
    let error = watch.errors.until(BROKEN);
    assert!(error[0].contains("countries.txt"), "{error:?}");
    watch.save("countries.txt", "ua\npl\n");
    watch.expect_run("countries.txt", "2");
    watch.end();
}

// The program takes the change while it works

/// Reads lines and prints each one after `greeting` from another file.
const GREETER: &str = "n = 0
puts \"ready\"
loop do
  line = gets
  break if !line
  n += 1
  puts \"#{n} #{greeting(line)}\"
end
";

fn greeting(word: &str) -> String {
    format!("def greeting(name : String) : String\n  \"{word} #{{name}}\"\nend\n")
}

impl Watch {
    fn say(&mut self, line: &str) {
        let input = self.input.as_mut().unwrap();
        input.write_all(format!("{line}\n").as_bytes()).unwrap();
    }

    /// The program that waits for lines, and `lib/a.dzg` with its function.
    fn greeter(name: &str, spinfile: &str, lib: &str) -> Self {
        let files = [
            ("Spinfile", spinfile),
            ("main.dzg", GREETER),
            ("lib/a.dzg", lib),
        ];
        let mut watch = Self::start(name, &files, &["main.dzg"]);
        watch.out.expect(&["ready"]);
        watch.say("a");
        watch.out.expect(&["1 old a"]);
        watch
    }
}

#[cfg(unix)]
#[test]
fn swap_in_a_running_program() {
    let mut watch = Watch::greeter("swap", "", &greeting("old"));
    let program = watch.program();
    for (n, word) in [(2, "new"), (3, "newest")] {
        watch.save("lib/a.dzg", &greeting(word));
        watch.errors.expect(&[&reloaded("lib/a.dzg")]);
        watch.say("b");
        watch.out.expect(&[&format!("{n} {word} b")]);
    }
    assert_eq!(watch.program(), program);
    drop(watch.input.take());
    watch.errors.expect(&[DONE]);
    // The next change starts the program that has ended.
    watch.save("lib/a.dzg", &greeting("last"));
    watch.errors.expect(&[&changed("lib/a.dzg"), DONE]);
    watch.out.expect(&["ready"]);
    watch.end();
}

/// A changed patch is a changed method.
#[cfg(unix)]
#[test]
fn swap_of_a_patch() {
    let http = "module Http\n  def name(line : String) : String\n    line\n  end\nend\n";
    let patch = |word: &str| {
        format!(
            "patch Http\n  def name(line : String) : String\n    \"{word} #{{original}}\"\n  end\nend\n"
        )
    };
    let lib = "def greeting(name : String) : String\n  Http.name(name)\nend\n";
    let files = [
        ("app/Spinfile", "spin \"http\", path: \"../http\"\n"),
        ("http/Spinfile", ""),
        ("http/http.dzg", http),
        ("app/main.dzg", GREETER),
        ("app/lib/a.dzg", lib),
        ("app/lib/patch.dzg", &patch("old")),
    ];
    let folder = save_files("patch", &files).join("app");
    let install = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .arg("install")
        .current_dir(&folder)
        .status();
    assert!(install.unwrap().success());
    let mut watch = Watch::start_in(folder, &["main.dzg"], Stdio::piped());
    watch.out.expect(&["ready"]);
    watch.say("a");
    watch.out.expect(&["1 old a"]);
    let program = watch.program();
    watch.save("lib/patch.dzg", &patch("new"));
    watch.errors.expect(&[&reloaded("lib/patch.dzg")]);
    watch.say("b");
    watch.out.expect(&["2 new b"]);
    assert_eq!(watch.program(), program);
    drop(watch.input.take());
    watch.errors.expect(&[DONE]);
    watch.end();
}

/// A patch of a repository is outside of the folder of the program.
#[test]
fn patch_of_a_repository() {
    let http = "module Http\n  def name : Int\n    1\n  end\nend\n";
    let patch = |n: i32| format!("patch Http\n  def name : Int\n    {n}\n  end\nend\n");
    let lock = "format 2\n\npatch Http.name\n  | def name : Int\n  |   1\n  | end\n";
    let files = [
        ("http/Spinfile", ""),
        ("http/http.dzg", http),
        ("all/Spinfile", "members \"app\"\n"),
        ("all/Spinfile.lock", lock),
        ("all/patch.dzg", &patch(2)),
        ("all/app/Spinfile", "spin \"http\", path: \"../../http\"\n"),
        ("all/app/main.dzg", "puts Http.name\n"),
    ];
    let folder = save_files("common_patch", &files).join("all/app");
    let watch = Watch::start_in(folder, &["main.dzg"], Stdio::piped());
    watch.out.expect(&["2"]);
    watch.errors.expect(&[DONE]);
    watch.save("../patch.dzg", &patch(3));
    watch.errors.expect(&[&changed("../patch.dzg"), DONE]);
    watch.out.expect(&["3"]);
    watch.end();
}

#[cfg(unix)]
#[test]
fn swap_in_an_endless_loop() {
    let step = |word: &str, end: &str| format!("def step\n  puts \"{word}\"\n{end}end\n");
    let old = step("old", "");
    let files = [
        ("Spinfile", ""),
        ("main.dzg", "loop { step }"),
        ("a.dzg", old.as_str()),
    ];
    let watch = Watch::start("swap_loop", &files, &["main.dzg"]);
    watch.out.expect(&["old"]);
    watch.save("a.dzg", &step("new", "  exit 3\n"));
    assert!(watch.out.until("new").iter().all(|line| line == "old"));
    let code = "dzyga: exit code 3, waiting for changes. Stop: Ctrl+C";
    watch.errors.expect(&[&reloaded("a.dzg"), code]);
    watch.end();
}

/// The error is in the new text, and the line is from there too.
#[cfg(unix)]
#[test]
fn error_after_a_swap() {
    let mut watch = Watch::greeter("error_after_a_swap", "", &greeting("old"));
    let new = "# One more line.\ndef greeting(name : String) : String\n  panic(name)\nend\n";
    watch.save("lib/a.dzg", new);
    watch.errors.expect(&[&reloaded("lib/a.dzg")]);
    watch.say("oops");
    let code = "dzyga: exit code 1, waiting for changes. Stop: Ctrl+C";
    let lines = watch.errors.until(code);
    assert_eq!(lines[0], "lib/a.dzg:3:3: PanicError: oops");
    assert_eq!(lines[1].trim(), "panic(name)");
    watch.end();
}

#[cfg(unix)]
#[test]
fn warning_after_a_swap() {
    let mut watch = Watch::greeter("warning_after_a_swap", "", &greeting("old"));
    let body = "  n = 1\n  for n in 1..2\n  end\n  \"new #{name}\"\n";
    let new = format!("def greeting(name : String) : String\n{body}end\n");
    watch.save("lib/a.dzg", &new);
    watch.errors.expect(&[&reloaded("lib/a.dzg")]);
    watch.say("b");
    watch.out.expect(&["2 new b"]);
    watch.save("lib/a.dzg", &greeting("last"));
    let lines = watch.errors.until(&reloaded("lib/a.dzg"));
    let warnings = lines.iter().filter(|line| line.contains("warning"));
    assert_eq!(warnings.count(), 1, "{lines:#?}");
    watch.end();
}

#[cfg(unix)]
#[test]
fn error_between_two_swaps() {
    let mut watch = Watch::greeter("error_between", "", &greeting("old"));
    watch.save("lib/a.dzg", &greeting("new"));
    watch.errors.expect(&[&reloaded("lib/a.dzg")]);
    watch.save(
        "lib/a.dzg",
        "def greeting(name : String) : String\n  nmae\nend\n",
    );
    let error = watch.errors.until(OLD_WORKS);
    assert!(error[0].starts_with("lib/a.dzg:2:3: "), "{error:?}");
    // The version before the error is there, even if the program had not taken it yet.
    watch.say("b");
    watch.out.expect(&["2 new b"]);
    watch.save("lib/a.dzg", &greeting("last"));
    watch.errors.expect(&[&reloaded("lib/a.dzg")]);
    watch.say("c");
    watch.out.expect(&["3 last c"]);
    watch.end();
}

/// The same text, another signature, `Spinfile`, `.env`, a macro and `debugger`.
#[test]
fn changes_that_start_the_program_again() {
    let start = |watch: &mut Watch, name: &str, word: &str| {
        watch.errors.expect(&[&changed(name)]);
        watch.out.expect(&["ready"]);
        watch.say("a");
        watch.out.expect(&[&format!("1 {word} a")]);
    };
    let config = "config App\n  word : String = env(\"WATCH_WORD\", default: \"x\")\nend\n";
    let lib = config.to_string() + &greeting("old");
    let mut watch = Watch::greeter("starts_again", "", &lib);
    watch.touch("lib/a.dzg");
    start(&mut watch, "lib/a.dzg", "old");
    let new = lib.replace("name : String)", "name : String, tail : String = \"\")");
    watch.save("lib/a.dzg", &new);
    start(&mut watch, "lib/a.dzg", "old");
    // A new parent of an error.
    let errors = |parent: &str| format!("error Failed\nend\nerror Lost{parent}\nend\n");
    watch.save("lib/errors.dzg", &errors(""));
    watch.errors.expect(&[&reloaded("lib/errors.dzg")]);
    watch.save("lib/errors.dzg", &errors(" < Failed"));
    start(&mut watch, "lib/errors.dzg", "old");
    watch.save("Spinfile", "# Text.");
    start(&mut watch, "Spinfile", "old");
    watch.save(".env", "WATCH_WORD=y\n");
    start(&mut watch, ".env", "old");
    let one = |n: i32| format!("macro one\n  quote\n    {n}\n  end\nend\n");
    watch.save("lib/m.dzg", &one(1));
    start(&mut watch, "lib/m.dzg", "old");
    watch.save("lib/m.dzg", &one(2));
    start(&mut watch, "lib/m.dzg", "old");
    watch.end();
}

/// A new body goes into the running program, but a program without `on_error` is another one.
#[cfg(unix)]
#[test]
fn on_error_changes() {
    let main = "actor Job\n  def run(n : Int) : Int\n    1 / n\n  end\nend\njob = Job.spawn\nputs \
                \"ready\"\nloop do\n  line = gets\n  break if !line\n  \
                puts line\n  job.run(0) rescue 0\nend\n";
    let handler = |word: &str| format!("on_error do |e|\n  puts \"{word} #{{e.message}}\"\nend\n");
    let files = [
        ("Spinfile", ""),
        ("main.dzg", main),
        ("lib/errors.dzg", &handler("old")),
    ];
    let mut watch = Watch::start("on_error", &files, &["main.dzg"]);
    watch.out.expect(&["ready"]);
    watch.say("a");
    watch.out.expect(&["a", "old division by zero"]);
    let program = watch.program();
    let log = "[error] actor down name=\"Job\" error=\"division by zero\" at=\"main.dzg:3:5\"";
    watch.save("lib/errors.dzg", &handler("new"));
    watch.errors.expect(&[log, &reloaded("lib/errors.dzg")]);
    watch.say("b");
    watch.out.expect(&["b", "new division by zero"]);
    assert_eq!(watch.program(), program);
    watch.save("lib/errors.dzg", "# Nothing.\n");
    watch.errors.expect(&[log, &changed("lib/errors.dzg")]);
    watch.out.expect(&["ready"]);
    watch.say("c");
    watch.out.expect(&["c"]);
    watch.errors.expect(&[log]);
    watch.end();
}

/// The same for `on_error` of one actor in `supervisor Root`.
#[cfg(unix)]
#[test]
fn on_error_of_an_actor_changes() {
    let main = "actor Job\n  def run(n : Int) : Int\n    1 / n\n  end\nend\njob = Job.spawn\nputs \
                \"ready\"\nloop do\n  line = gets\n  break if !line\n  puts line\n  job.run(0) rescue \
                0\nend\n";
    let root = |word: &str| {
        format!(
            "supervisor Root\n  on_error Job do |e|\n    puts \"{word} #{{e.message}}\"\n  end\nend\n"
        )
    };
    let files = [
        ("Spinfile", ""),
        ("main.dzg", main),
        ("lib/root.dzg", &root("old")),
    ];
    let mut watch = Watch::start("actor_on_error", &files, &["main.dzg"]);
    watch.out.expect(&["ready"]);
    watch.say("a");
    watch.out.expect(&["a", "old division by zero"]);
    let program = watch.program();
    let log = "[error] actor down name=\"Job\" error=\"division by zero\" at=\"main.dzg:3:5\"";
    watch.save("lib/root.dzg", &root("new"));
    watch.errors.expect(&[log, &reloaded("lib/root.dzg")]);
    watch.say("b");
    watch.out.expect(&["b", "new division by zero"]);
    assert_eq!(watch.program(), program);
    watch.save("lib/root.dzg", "supervisor Root\nend\n");
    watch.errors.expect(&[log, &changed("lib/root.dzg")]);
    watch.out.expect(&["ready"]);
    watch.say("c");
    watch.out.expect(&["c"]);
    watch.errors.expect(&[log]);
    watch.end();
}

/// The file for a macro changes while the program waits.
#[test]
fn file_for_a_macro_while_the_program_works() {
    let program = format!("{COUNTRIES}gets\n");
    let files = [("a.dzg", program.as_str()), ("countries.txt", "ua\n")];
    let watch = Watch::start("macro_file_works", &files, &["a.dzg"]);
    watch.out.expect(&["1"]);
    watch.save("countries.txt", "ua\npl\n");
    watch.errors.expect(&[&changed("countries.txt")]);
    watch.out.expect(&["2"]);
    watch.end();
}

/// A stop at `debugger` knows only the program that it was made from.
#[test]
fn debugger_starts_the_program_again() {
    let mut watch = Watch::greeter("debugger_again", "", &greeting("old"));
    let stop = "def other\n  debugger\nend\n";
    for text in [
        greeting("old") + stop,
        greeting("new") + stop,
        greeting("new"),
    ] {
        watch.save("lib/a.dzg", &text);
        watch.errors.until(&changed("lib/a.dzg"));
        watch.out.expect(&["ready"]);
    }
    watch.stop();
}

const BUSY: &str = "actor Shop
  size : Int = 1
  def spin
    puts \"busy\"
    loop { }
  end
end
";

/// The actor has a new field, but it never ends its message.
#[cfg(unix)]
#[test]
fn swap_that_did_not_work() {
    let files = [
        ("Spinfile", ""),
        ("main.dzg", "Shop.spawn.within(1000.seconds).spin"),
        ("lib/a.dzg", BUSY),
    ];
    let watch = Watch::start("did_not_work", &files, &["main.dzg"]);
    watch.out.expect(&["busy"]);
    let program = watch.program();
    let new = BUSY.replace("size : Int = 1", "size : Int = 1\n  limit : Int = 5");
    watch.save("lib/a.dzg", &new);
    watch
        .errors
        .expect(&[&reloaded("lib/a.dzg"), &changed("lib/a.dzg")]);
    watch.out.expect(&["busy"]);
    assert_ne!(watch.program(), program);
    watch.end();
}

/// The program has got the version, but has ended without a look at it.
#[cfg(unix)]
#[test]
fn program_ended_before_the_swap() {
    let mut watch = Watch::greeter("ended_before", "", &greeting("old"));
    watch.save("lib/a.dzg", &greeting("new"));
    watch.errors.expect(&[&reloaded("lib/a.dzg")]);
    kill("KILL", watch.program());
    watch.errors.expect(&[&changed("lib/a.dzg")]);
    watch.out.expect(&["ready"]);
    watch.say("b");
    watch.out.expect(&["1 new b"]);
    watch.end();
}

/// The path of a socket cannot be long. Then the command takes a shorter one, and the program still
/// gets the change.
#[cfg(unix)]
#[test]
fn long_path_of_the_temporary_folder() {
    let old = greeting("old");
    let files = [
        ("Spinfile", ""),
        ("main.dzg", GREETER),
        ("lib/a.dzg", old.as_str()),
    ];
    let folder = save_files("long_path", &files);
    let temp = folder.join("t".repeat(120));
    fs::create_dir(&temp).unwrap();
    let mut command = command(&folder, &["main.dzg"]);
    command.env("TMPDIR", &temp).stdin(Stdio::piped());
    let mut watch = Watch::of(folder, command);
    watch.out.expect(&["ready"]);
    // While it waits for the program, only the short folder can be there.
    assert_eq!(fs::read_dir(&temp).unwrap().count(), 0);
    watch.save("lib/a.dzg", &greeting("new"));
    watch.errors.expect(&[&reloaded("lib/a.dzg")]);
    watch.say("b");
    watch.out.expect(&["1 new b"]);
    let name = format!("dzyga-{}-", watch.command.0.id());
    let left = fs::read_dir("/tmp").unwrap().map(|entry| entry.unwrap());
    let mut left = left.map(|entry| entry.file_name().into_string().unwrap_or_default());
    assert!(!left.any(|one| one.starts_with(&name)));
    watch.end();
}

/// Nothing stays in the temporary folder.
#[cfg(unix)]
#[test]
fn no_files_are_left() {
    let folder = save_files("no_files", &[("a.dzg", "puts 1\ngets\n")]);
    let temp = folder.join("temp");
    fs::create_dir(&temp).unwrap();
    let mut command = command(&folder, &["a.dzg"]);
    command.env("TMPDIR", &temp).stdin(Stdio::piped());
    let mut child = Running(command.spawn().unwrap());
    let input = child.0.stdin.take();
    let out = Lines::new(child.0.stdout.take().unwrap());
    let errors = Lines::new(child.0.stderr.take().unwrap());
    out.expect(&["1"]);
    drop(input);
    errors.expect(&[DONE]);
    assert_eq!(fs::read_dir(&temp).unwrap().count(), 0);
    kill_group("KILL", child.0.id());
}

#[cfg(unix)]
#[test]
fn name_from_the_top_after_a_swap() {
    let lib = |call: &str| {
        format!(
            "module Http\n  def word : String\n    \"new\"\n  end\nend\n\
             module Shop\n  module Http\n    def word : String\n      \"old\"\n    end\n  end\n  \
             def name : String\n    {call}\n  end\nend\n\
             def greeting(name : String) : String\n  \"#{{Shop.name}} #{{name}}\"\nend\n"
        )
    };
    let mut watch = Watch::greeter("swap_top", "", &lib("Http.word"));
    let program = watch.program();
    watch.save("lib/a.dzg", &lib("::Http.word"));
    watch.errors.expect(&[&reloaded("lib/a.dzg")]);
    watch.say("b");
    watch.out.expect(&["2 new b"]);
    assert_eq!(watch.program(), program);
    watch.stop();
}

// Spins

/// The main loop is in `main.dzg`, the changes are in the spin.
const SPIN: [(&str, &str); 4] = [
    ("app/Spinfile", "spin \"http\", path: \"../http\"\n"),
    ("app/main.dzg", "puts Http.word\n"),
    ("http/Spinfile", ""),
    (
        "http/word.dzg",
        "module Http\n  def word : String\n    \"old\"\n  end\nend\n",
    ),
];

#[test]
fn change_in_a_spin() {
    let watch = Watch::start("spin", &SPIN, &["app/main.dzg"]);
    watch.out.expect(&["old"]);
    watch.errors.expect(&[DONE]);
    watch.save("http/word.dzg", &SPIN[3].1.replace("old", "new"));
    watch.expect_run("http/word.dzg", "new");
    watch.save("http/Spinfile", "dzyga \"9.9\"");
    let error = watch.errors.until(BROKEN);
    assert!(error[0].starts_with("http/Spinfile:1:7: "), "{error:?}");
    watch.save("http/Spinfile", "# fixed");
    watch.expect_run("http/Spinfile", "new");
    // The folder of the spin is not there yet.
    watch.save("app/Spinfile", "spin \"web\", path: \"../web\"\n");
    let error = watch.errors.until(BROKEN);
    assert!(error[0].starts_with("app/Spinfile:1:19: "), "{error:?}");
    watch.save("app/main.dzg", "puts Web::SIZE\n");
    watch.errors.until(BROKEN);
    // The folder appears at once with its files.
    let new = watch.folder.join("not ready");
    fs::create_dir(&new).unwrap();
    fs::write(new.join("Spinfile"), "").unwrap();
    fs::write(new.join("web.dzg"), "module Web\n  SIZE = 5\nend\n").unwrap();
    fs::rename(new, watch.folder.join("web")).unwrap();
    watch.errors.until(DONE);
    watch.out.expect(&["5"]);
    watch.end();
}

#[cfg(unix)]
#[test]
fn swap_in_a_spin() {
    let main = GREETER.replace("greeting(line)", "Http.word");
    let files = [SPIN[0], ("app/main.dzg", &*main), SPIN[2], SPIN[3]];
    let mut watch = Watch::start("spin_swap", &files, &["app/main.dzg"]);
    watch.out.expect(&["ready"]);
    let program = watch.program();
    watch.save("http/word.dzg", &SPIN[3].1.replace("old", "new"));
    watch.errors.expect(&[&reloaded("http/word.dzg")]);
    watch.say("a");
    watch.out.expect(&["1 new"]);
    watch.save(
        "http/word.dzg",
        "module Http\n  def word : Int\n    \"a\"\n  end\nend\n",
    );
    let error = watch.errors.until(OLD_WORKS);
    assert!(error[0].starts_with("http/word.dzg:3:5: "), "{error:?}");
    watch.say("b");
    watch.out.expect(&["2 new"]);
    assert_eq!(watch.program(), program);
    watch.save("http/word.dzg", SPIN[3].1);
    watch.errors.expect(&[&reloaded("http/word.dzg")]);
    watch.say("c");
    watch.out.expect(&["3 old"]);
    // Any `Spinfile` starts the program again.
    watch.save("http/Spinfile", "# other");
    watch.errors.expect(&[&changed("http/Spinfile")]);
    watch.out.expect(&["ready"]);
}

/// The project from `programs/`: the copy can be changed.
#[test]
fn shop_from_programs() {
    let shop = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../programs/shop");
    let names = [
        "Spinfile",
        "main.dzg",
        "lib/cart.dzg",
        "spins/invoice/Spinfile",
        "spins/invoice/invoice.dzg",
        "spins/money/Spinfile",
        "spins/money/money.dzg",
    ];
    let texts = names.map(|name| fs::read_to_string(shop.join(name)).unwrap());
    let files: Vec<_> = names
        .into_iter()
        .zip(texts.iter().map(|text| &**text))
        .collect();
    let out = fs::read_to_string(shop.join("main.out")).unwrap();
    let watch = Watch::start("shop", &files, &["main.dzg"]);
    watch.out.expect(&out.lines().collect::<Vec<_>>());
    watch.errors.expect(&[DONE]);
    let free = texts[6].replace("(amount.cents * rate + 50) / 100", "0");
    assert_ne!(free, texts[6]);
    watch.save("spins/money/money.dzg", &free);
    watch
        .errors
        .expect(&[&changed("spins/money/money.dzg"), DONE]);
    // The tax of 7.39 is not in the sum.
    let mut lines: Vec<_> = out.lines().collect();
    let end = lines.len() - 2;
    lines.splice(end.., ["41", "87"]);
    watch.out.expect(&lines);
    watch.end();
}

/// A crate in Rust: a change, an error, and a swap that has nothing to do with it.
#[cfg(unix)]
#[test]
fn functions_in_rust() {
    let lib = |number: i32| format!("pub fn number() -> i64 {{ {number} }}\n");
    let code = |word: &str| {
        format!(
            "rust def number : Int\ndef greeting(name : String) : String\n  \"{word} #{{name}} \
             #{{number}}\"\nend\n"
        )
    };
    let (first, old) = (lib(1), code("old"));
    let files = [
        ("Spinfile", "rust \"rust\"\n"),
        ("main.dzg", GREETER),
        ("lib/a.dzg", old.as_str()),
        (
            "rust/Cargo.toml",
            "[package]\nname = \"numbers\"\nedition = \"2021\"\n",
        ),
        ("rust/src/lib.rs", first.as_str()),
    ];
    let mut watch = Watch::start("rust", &files, &["main.dzg"]);
    watch.out.expect(&["ready"]);
    watch.say("a");
    watch.out.expect(&["1 old a 1"]);
    watch.save("lib/a.dzg", &format!("# One more line.\n{}", code("new")));
    watch.errors.expect(&[&reloaded("lib/a.dzg")]);
    watch.say("a");
    watch.out.expect(&["2 new a 1"]);
    watch.save("rust/src/lib.rs", "pub fn number() -> i64 { x }\n");
    let errors = watch.errors.until(OLD_WORKS);
    assert!(
        errors
            .iter()
            .any(|line| line.contains("cannot find value `x`")),
        "{errors:?}"
    );
    watch.say("b");
    watch.out.expect(&["3 new b 1"]);
    watch.save("rust/src/lib.rs", &lib(2));
    watch.errors.expect(&[&changed("rust/src/lib.rs")]);
    watch.out.expect(&["ready"]);
    watch.say("c");
    watch.out.expect(&["1 new c 2"]);
    // Another function has to be built too.
    let more = format!("{}rust def number2 : Int\n", code("last"));
    watch.save("lib/a.dzg", &more);
    let errors = watch.errors.until(OLD_WORKS);
    assert!(
        errors[0].contains("`pub fn number2() -> i64`"),
        "{errors:?}"
    );
}

// Macros of modules

#[test]
fn macro_of_a_spin_and_use() {
    let spec = |times: u8| {
        format!(
            "module Spec\n  macro more(x)\n    quote\n      $x * {times}\n    end\n  end\nend\n"
        )
    };
    let main = "use Spec\nputs more(4)\n";
    let first = spec(2);
    let files = [
        ("app/Spinfile", "spin \"spec\", path: \"../spec\"\n"),
        ("app/main.dzg", main),
        ("spec/Spinfile", ""),
        ("spec/spec.dzg", &*first),
    ];
    let folder = save_files("module_macro", &files).join("app");
    let watch = Watch::start_in(folder, &["main.dzg"], Stdio::piped());
    watch.out.expect(&["8"]);
    watch.errors.expect(&[DONE]);
    watch.save("../spec/spec.dzg", &spec(3));
    watch.expect_run("../spec/spec.dzg", "12");
    watch.save("main.dzg", "puts more(4)\n");
    let errors = watch.errors.until(BROKEN);
    assert!(
        errors.iter().any(|line| line.contains("`use Spec`")),
        "{errors:#?}"
    );
    watch.save("main.dzg", main);
    watch.expect_run("main.dzg", "12");
    watch.end();
}

#[cfg(unix)]
#[test]
fn decorator_of_a_spin_and_use() {
    let web = |word: &str| {
        format!(
            "module Web\n  decorator logged\n    around do |call|\n      puts \"{word}\"\n      \
             call.run\n    end\n  end\nend\n"
        )
    };
    let main = GREETER.replace("greeting(line)", "word");
    let first = web("old");
    let lib = "use Web\n@logged\ndef word : String\n  \"a\"\nend\n";
    let files = [
        ("app/Spinfile", "spin \"web\", path: \"../web\"\n"),
        ("app/main.dzg", &*main),
        ("app/lib.dzg", lib),
        ("web/Spinfile", ""),
        ("web/web.dzg", &*first),
    ];
    let folder = save_files("module_decorator", &files).join("app");
    let mut watch = Watch::start_in(folder, &["main.dzg"], Stdio::piped());
    watch.out.expect(&["ready"]);
    let program = watch.program();
    watch.save("../web/web.dzg", &web("new"));
    watch.errors.expect(&[&reloaded("../web/web.dzg")]);
    watch.say("a");
    watch.out.expect(&["new", "1 a"]);
    assert_eq!(watch.program(), program);
    // The same decorator by its full name.
    let full = lib.replace("use Web\n", "").replace("@", "@Web.");
    watch.save("lib.dzg", &full);
    watch.errors.expect(&[&changed("lib.dzg")]);
    watch.out.expect(&["ready"]);
    watch.save("lib.dzg", lib);
    watch.errors.expect(&[&changed("lib.dzg")]);
    watch.out.expect(&["ready"]);
}

const MARKED: &str = "\
class Site
  @path(\"/a\")
  def a : String
    \"old\"
  end
  @path(\"/b\")
  def b : String
    \"b\"
  end
end
";

const PATH: &str = "\
class Page
  path : String
  code : () -> String
end
decorator path(path : String)
  mark do |method|
    Page.new(path: path, code: method)
  end
end
";

/// The list of marks is taken once.
const MARKS: &str = "\
pages = marks(Site.new, Page)
puts \"ready\"
loop do
  line = gets
  break if !line
  puts pages.map { |page| \"#{page.path} #{page.code.call}\" }.join(\", \")
end
";

#[cfg(unix)]
#[test]
fn marks_of_a_class() {
    let files = [
        ("Spinfile", ""),
        ("main.dzg", MARKS),
        ("site.dzg", MARKED),
        ("path.dzg", PATH),
    ];
    let mut watch = Watch::start("marks", &files, &["main.dzg"]);
    watch.out.expect(&["ready"]);
    let program = watch.program();
    // The old list runs the new body.
    let new = MARKED.replace("old", "new");
    let with_class =
        new.clone() + "class Other\n  @path(\"/other\")\n  def a : String\n    \"\"\n  end\nend\n";
    for text in [&new, &with_class] {
        watch.save("site.dzg", text);
        watch.errors.expect(&[&reloaded("site.dzg")]);
        watch.say("a");
        watch.out.expect(&["/a new, /b b"]);
    }
    assert_eq!(watch.program(), program);

    let first = "  @path(\"/a\")\n  def a : String\n    \"new\"\n  end\n";
    let swapped = new
        .replace(first, "")
        .replace("\"b\"\n  end\n", &format!("\"b\"\n  end\n{first}"));
    let about = "  @path(\"/c\")\n  def c : String\n    \"c\"\n  end\nend\n";
    let added = format!("{}{about}", new.strip_suffix("end\n").unwrap());
    for (text, expected) in [
        (new.replace("/a", "/hi"), "/hi new, /b b"),
        (new.replace("  @path(\"/a\")\n", ""), "/b b"),
        (swapped, "/b b, /a new"),
        (added, "/a new, /b b, /c c"),
    ] {
        watch.save("site.dzg", &text);
        watch.errors.expect(&[&changed("site.dzg")]);
        watch.out.expect(&["ready"]);
        watch.say("a");
        watch.out.expect(&[expected]);
    }
    watch.save(
        "path.dzg",
        &PATH.replace("path: path,", "path: \"#{path}/\","),
    );
    watch.errors.expect(&[&changed("path.dzg")]);
    watch.out.expect(&["ready"]);
    watch.say("a");
    watch.out.expect(&["/a/ new, /b/ b, /c/ c"]);
}

// Members of a repository

const MEMBER: [(&str, &str); 3] = [
    ("Spinfile", "members \"apps/*\"\n"),
    ("apps/web/Spinfile", ""),
    ("apps/web/main.dzg", "puts \"web\"\n"),
];

#[test]
fn change_in_the_root_of_a_repository() {
    let watch = Watch::start("root", &MEMBER, &["apps/web/main.dzg"]);
    watch.out.expect(&["web"]);
    watch.errors.expect(&[DONE]);
    watch.save("Spinfile", "members \"apps/*\"\ndzyga \"9.9\"\n");
    let error = watch.errors.until(BROKEN);
    assert!(error[0].starts_with("Spinfile:2:7: "), "{error:?}");
    watch.save("Spinfile", "members \"apps/*\"\n# fixed\n");
    watch.expect_run("Spinfile", "web");
    watch.save("Spinfile.lock", "format 1\n");
    watch.expect_run("Spinfile.lock", "web");
    // The project is not a member any more, and its own `Spinfile.lock` has always been here.
    watch.save("Spinfile", "members \"apps/w\"\n");
    watch.expect_run("Spinfile", "web");
    watch.end();
}

#[test]
fn folder_of_a_member_appears() {
    let watch = Watch::start("new_member", &MEMBER, &["apps/web/main.dzg"]);
    watch.out.expect(&["web"]);
    watch.errors.expect(&[DONE]);
    watch.save("Spinfile", "members \"apps/*\", \"libs/*\"\n");
    let error = watch.errors.until(BROKEN);
    assert!(error[0].starts_with("Spinfile:1:19: "), "{error:?}");
    let new = watch.folder.join("not ready");
    fs::create_dir_all(new.join("http")).unwrap();
    fs::write(new.join("http/Spinfile"), "").unwrap();
    fs::rename(new, watch.folder.join("libs")).unwrap();
    watch.expect_run("Spinfile", "web");
    watch.end();
}
