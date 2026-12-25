//! The `dzyga run --watch` command: watches the files and runs the program again after a change.
//! The program itself runs in another process, otherwise an endless loop could not be stopped.

mod snapshot;

use std::env;
use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command};
use std::thread;
use std::time::{Duration, Instant};

use dzyga_macro::Files;

use crate::project::{Project, check_can_reread};
use crate::{Show, check_program, run_to};
use snapshot::{Changes, Snapshot, Watched};

/// Hidden command: the process that runs the program. It is followed by the process number of
/// `dzyga run --watch` itself, the file and the arguments.
pub const PROCESS: &str = "__run";

/// Files must stay unchanged this long before the check starts.
const PAUSE: Duration = Duration::from_millis(100);

const WAITING: &str = "waiting for changes. Stop: Ctrl+C";

/// Watches the file and its project until the command is stopped. `Err` if the file cannot be
/// watched or there is nobody left to talk to.
pub fn watch(path: &Path, args: Vec<String>) -> Result<u8, ()> {
    // This is almost always a typo in the name, there is nothing to wait for.
    check_can_reread(path)?;
    let dzyga = env::current_exe().map_err(|error| eprintln!("dzyga: could not start: {error}"))?;
    let mut runner = Runner {
        dzyga,
        path,
        args,
        input: InputFile::new(),
        program: None,
    };
    let mut watched = Watched::new(path);
    // A snapshot always comes before the check: the next one will show a change made during it.
    let (first, mut pause) = look(&mut watched);
    let mut changes = Changes::new(first);
    let read = runner.update(None)?;
    changes.follow(watched.follow(&read));
    loop {
        thread::sleep(pause);
        runner.look()?;
        let (next, next_pause) = look(&mut watched);
        pause = next_pause;
        if let Some(changed) = changes.next(next) {
            let read = runner.update(Some(&watched.names(&changed)))?;
            changes.follow(watched.follow(&read));
        }
    }
}

/// A snapshot and the pause before the next one.
fn look(watched: &mut Watched) -> (Snapshot, Duration) {
    let start = Instant::now();
    let snapshot = watched.look();
    (snapshot, pause_after(start.elapsed()))
}

/// A big project is looked at less often to keep the processor free.
fn pause_after(look: Duration) -> Duration {
    PAUSE.max(look * 10)
}

/// A message of the command. `Err` if there is nowhere to write it.
fn say(text: &str) -> Result<(), ()> {
    // In a single write: the program may be writing next to us.
    let line = format!("dzyga: {text}\n");
    io::stderr().write_all(line.as_bytes()).map_err(|_| ())
}

fn changed_text(names: &[String]) -> String {
    let shown = names.len().min(3);
    let mut text = format!("changed {}", names[..shown].join(", "));
    if names.len() > shown {
        text += &format!(" and {} more", names.len() - shown);
    }
    text + ", restarting"
}

/// Starts and stops the program.
struct Runner<'a> {
    dzyga: PathBuf,
    path: &'a Path,
    args: Vec<String>,
    /// `None` if the input is a terminal or a pipe.
    input: Option<InputFile>,
    /// The program if it is still running.
    program: Option<Running>,
}

impl Runner<'_> {
    /// If the program has ended, says so.
    fn look(&mut self) -> Result<(), ()> {
        let Some(program) = &mut self.program else {
            return Ok(());
        };
        let reason = match program.0.try_wait() {
            Ok(None) => return Ok(()),
            Ok(Some(status)) => match status.code() {
                Some(code) => format!("exit code {code}"),
                None => "program was stopped".to_string(),
            },
            Err(error) => format!("could not find out if the program is running: {error}"),
        };
        self.program = None;
        say(&format!("{reason}, {WAITING}"))
    }

    /// Checks the new version and, if it is fine, starts it instead of the old one. `names` are
    /// the changed files, there are none on the first start. The answer is the files that macros
    /// have read.
    fn update(&mut self, names: Option<&[String]>) -> Result<Files, ()> {
        let project = check_can_reread(self.path).and_then(|()| Project::read(self.path));
        let (is_good, files) = match project {
            Err(()) => (false, Files::default()),
            Ok((mut project, main)) => {
                // The program itself will report warnings.
                let checked = check_program(&mut project, main, Show::IfBroken);
                (checked.is_ok(), project.files)
            }
        };
        self.start(is_good, names)?;
        Ok(files)
    }

    fn start(&mut self, is_good: bool, names: Option<&[String]>) -> Result<(), ()> {
        // The old one could have ended during the check.
        self.look()?;
        if !is_good {
            return match self.program {
                Some(_) => say("error, the old version is still running"),
                None => say(&format!("error, {WAITING}")),
            };
        }
        // The new one starts when the old one is already gone.
        self.program = None;
        if let Some(names) = names {
            say(&changed_text(names))?;
        }
        if let Some(input) = &mut self.input {
            input.rewind();
        }
        let started = Command::new(&self.dzyga)
            .arg(PROCESS)
            .arg(process::id().to_string())
            .arg(self.path)
            .args(&self.args)
            .spawn();
        match started {
            Ok(child) => self.program = Some(Running(child)),
            Err(error) => say(&format!("could not start the program: {error}, {WAITING}"))?,
        }
        Ok(())
    }
}

/// The file given to the command as input. The position in it is shared with the program: it gets
/// the same open file.
struct InputFile {
    file: File,
    start: u64,
}

impl InputFile {
    fn new() -> Option<Self> {
        #[cfg(unix)]
        let input = std::os::fd::AsFd::as_fd(&io::stdin()).try_clone_to_owned();
        #[cfg(windows)]
        let input = std::os::windows::io::AsHandle::as_handle(&io::stdin()).try_clone_to_owned();
        let mut file = File::from(input.ok()?);
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        let start = file.stream_position().ok()?;
        Some(Self { file, start })
    }

    /// Goes back to the position from which the first run was reading.
    fn rewind(&mut self) {
        // This always works for a regular file.
        let _ = self.file.seek(SeekFrom::Start(self.start));
    }
}

/// The process with the program. It stops together with this value.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        // It could have ended by itself.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs the program for the command whose process has this number.
pub fn process(command: u32, path: &Path, args: Vec<String>) -> Result<u8, ()> {
    end_with(command).map_err(|error| eprintln!("dzyga: could not start: {error}"))?;
    // This output passes on every line at once: the program may be stopped.
    // The program can be killed at any moment, and nobody would give the terminal back after the
    // editor.
    run_to(&mut io::stdout().lock(), path, args, false)
}

/// Ends this process when the command is gone: the program may be endless.
#[cfg(unix)]
fn end_with(command: u32) -> io::Result<()> {
    let watch = move || {
        // The system gives a process without a parent to another one.
        while std::os::unix::process::parent_id() == command {
            thread::sleep(PAUSE);
        }
        process::exit(1);
    };
    thread::Builder::new().spawn(watch).map(|_| ())
}

/// The std library has no parent number for Windows.
#[cfg(not(unix))]
fn end_with(_command: u32) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_about_changes() {
        for (names, expected) in [
            (&["a.dzg"][..], "changed a.dzg, restarting"),
            (
                &["Spinfile", "lib/a.dzg", "../b.dzg"],
                "changed Spinfile, lib/a.dzg, ../b.dzg, restarting",
            ),
            (
                &["a", "b", "c", "d"],
                "changed a, b, c and 1 more, restarting",
            ),
            (
                &["a", "b", "c", "d", "e"],
                "changed a, b, c and 2 more, restarting",
            ),
        ] {
            let names: Vec<String> = names.iter().map(ToString::to_string).collect();
            assert_eq!(changed_text(&names), expected);
        }
    }

    #[test]
    fn pause_grows_with_the_project() {
        for (look, pause) in [(0, 100), (5, 100), (10, 100), (31, 310)] {
            let look = Duration::from_millis(look);
            assert_eq!(pause_after(look), Duration::from_millis(pause));
        }
    }
}
