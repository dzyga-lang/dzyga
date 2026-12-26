//! The `dzyga run --watch` command: watches the files and gives every change to the program, or runs
//! it again if that is not possible.
//! The program itself runs in another process, otherwise an endless loop could not be stopped.

mod link;
mod snapshot;
pub mod version;

use std::env;
use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command};
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use dzyga_macro::Files;

use crate::project::{Project, check_can_reread};
use crate::run_to;
use crate::rust;
pub use link::Desk;
use link::{Answer, Link};
use snapshot::{Changes, Snapshot, Watched};
use version::Checked;

/// Hidden command: the process that runs the program. It is followed by the process number of
/// `dzyga run --watch` itself, the path of the link, the file and the arguments.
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
        last: None,
        is_broken: false,
        is_stale: false,
    };
    let mut watched = Watched::new(path);
    // A snapshot always comes before the check: the next one will show a change made during it.
    let (first, mut pause) = look(&mut watched);
    let mut changes = Changes::new(first);
    let read = runner.update(None)?;
    changes.follow(watched.follow(&read));
    loop {
        thread::sleep(pause);
        runner.follow()?;
        let (next, next_pause) = look(&mut watched);
        pause = next_pause;
        if let Some(changed) = changes.next(next) {
            runner.is_stale |= changed.needs_start();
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

/// What the command does with the changes.
#[derive(Clone, Copy)]
enum Way {
    Reloaded,
    Restarting,
}

fn changed_text(names: &[String], way: Way) -> String {
    let shown = names.len().min(3);
    let mut text = format!("changed {}", names[..shown].join(", "));
    if names.len() > shown {
        text += &format!(" and {} more", names.len() - shown);
    }
    text + match way {
        Way::Reloaded => ", reloaded",
        Way::Restarting => ", restarting",
    }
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
    /// The last version without errors.
    last: Option<Rc<Checked>>,
    /// Whether the files have errors now.
    is_broken: bool,
    /// Something has changed that only a new process will see.
    is_stale: bool,
}

/// What is known about the program.
#[derive(PartialEq)]
enum State {
    /// It is running, or it has ended and the command has said so.
    Fine,
    /// It has not taken the last version and never will.
    Behind,
}

impl Runner<'_> {
    /// If the program has ended, says so.
    fn look(&mut self) -> Result<State, ()> {
        let Some(program) = &mut self.program else {
            return Ok(State::Fine);
        };
        program.hear();
        let reason = match program.child.try_wait() {
            Ok(None) if program.has_refused => return Ok(State::Behind),
            Ok(None) => return Ok(State::Fine),
            Ok(Some(status)) => match status.code() {
                Some(code) => format!("exit code {code}"),
                None => "program was stopped".to_string(),
            },
            Err(error) => format!("could not find out if the program is running: {error}"),
        };
        program.hear_last();
        if program.is_behind() && !self.is_broken {
            return Ok(State::Behind);
        }
        self.program = None;
        say(&format!("{reason}, {WAITING}"))?;
        Ok(State::Fine)
    }

    /// The same between changes: starts the program that has not taken the last version.
    fn follow(&mut self) -> Result<(), ()> {
        if self.look()? == State::Behind && !self.is_broken {
            self.start(Some(&[]))?;
        }
        Ok(())
    }

    /// Checks the new version and, if it is fine, gives it to the program or starts it instead of
    /// the old one. `names` are the changed files, there are none on the first start. The answer is
    /// the files that macros have read.
    fn update(&mut self, names: Option<&[String]>) -> Result<Files, ()> {
        let project = check_can_reread(self.path).and_then(|()| Project::read(self.path));
        let (new, files) = match project {
            Err(()) => (None, Files::default()),
            Ok((mut project, main)) => {
                let checked = Checked::new(&mut project, main);
                // The new process builds the same crates once more, and there is nothing to do.
                let checked = checked.and_then(|checked| {
                    rust::build(&project, &checked.version.program, false)?;
                    Ok(checked)
                });
                (checked.ok(), project.files)
            }
        };
        // The old one could have ended during the check.
        let state = self.look()?;
        self.is_broken = new.is_none();
        let Some(new) = new else {
            match self.program {
                Some(_) => say("error, the old version is still running")?,
                None => say(&format!("error, {WAITING}"))?,
            }
            return Ok(files);
        };
        let new = Rc::new(new);
        self.last = Some(new.clone());
        let can_take = state == State::Fine && !self.is_stale;
        if let (Some(program), Some(names), true) = (&mut self.program, names, can_take)
            && program.give(&new, names)
        {
            say(&changed_text(names, Way::Reloaded))?;
            new.show_warnings();
            return Ok(files);
        }
        self.start(names)?;
        Ok(files)
    }

    /// Starts the last version. The files that the old program has not seen are named too.
    fn start(&mut self, names: Option<&[String]>) -> Result<(), ()> {
        // The new one starts when the old one is already gone.
        let old = self.program.take();
        let mut late = old.map_or(Vec::new(), Running::into_late);
        if let Some(names) = names {
            add_names(&mut late, names);
            say(&changed_text(&late, Way::Restarting))?;
        }
        self.is_stale = false;
        if let Some(input) = &mut self.input {
            input.rewind();
        }
        let link = Link::new().ok();
        let path = link.as_ref().map_or(link::NONE.into(), Link::path);
        let started = Command::new(&self.dzyga)
            .arg(PROCESS)
            .arg(process::id().to_string())
            .arg(path)
            .arg(self.path)
            .args(&self.args)
            .spawn();
        match started {
            Ok(child) => {
                let version = self.last.clone().expect("it starts only without errors");
                self.program = Some(Running::new(child, link, version));
            }
            Err(error) => say(&format!("could not start the program: {error}, {WAITING}"))?,
        }
        Ok(())
    }
}

/// Every name once.
fn add_names(names: &mut Vec<String>, new: &[String]) {
    for name in new {
        if !names.contains(name) {
            names.push(name.clone());
        }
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
struct Running {
    child: Child,
    link: Option<Link>,
    /// What it runs, or will run when it takes everything it was given.
    version: Rc<Checked>,
    /// The number of the last version that was given.
    given: u64,
    /// The number of the last one that it has taken.
    taken: u64,
    has_refused: bool,
    /// The files whose changes it has not taken yet.
    late: Vec<String>,
}

impl Running {
    fn new(child: Child, link: Option<Link>, version: Rc<Checked>) -> Self {
        Self {
            child,
            link,
            version,
            given: 0,
            taken: 0,
            has_refused: false,
            late: Vec::new(),
        }
    }

    /// `false` if the program has to start again.
    fn give(&mut self, new: &Rc<Checked>, names: &[String]) -> bool {
        let Some(link) = &mut self.link else {
            return false;
        };
        let Some(reload) = self.version.reload(new) else {
            return false;
        };
        let number = self.given + 1;
        let child = &mut self.child;
        let mut others = Vec::new();
        let has_got = link.send(
            number,
            &new.bundle,
            &mut || matches!(child.try_wait(), Ok(None)),
            &mut |answer| others.push(answer),
        );
        // After that it could have taken the one before.
        others.into_iter().for_each(|answer| self.note(answer));
        self.given = number;
        add_names(&mut self.late, names);
        if has_got && !self.has_refused {
            self.version = Rc::new(new.running(reload.version));
        }
        has_got && !self.has_refused
    }

    fn note(&mut self, answer: Answer) {
        match answer {
            Answer::Got(_) => {}
            Answer::Done(number) => {
                self.taken = number;
                if !self.is_behind() {
                    self.late.clear();
                }
            }
            // A newer one that it has not looked at yet can be fine.
            Answer::Refused(number) => self.has_refused |= number == self.given,
        }
    }

    fn hear(&mut self) {
        let answers = self.link.as_mut().map(Link::answers);
        for answer in answers.into_iter().flatten() {
            self.note(answer);
        }
    }

    /// The process has ended.
    fn hear_last(&mut self) {
        let answers = self.link.take().map(Link::last_answers);
        for answer in answers.into_iter().flatten() {
            self.note(answer);
        }
    }

    fn is_behind(&self) -> bool {
        self.taken < self.given
    }

    fn into_late(mut self) -> Vec<String> {
        std::mem::take(&mut self.late)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // It could have ended by itself.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Runs the program for the command whose process has this number. New versions come through
/// `link`.
pub fn process(command: u32, link: &Path, path: &Path, args: Vec<String>) -> Result<u8, ()> {
    end_with(command).map_err(|error| eprintln!("dzyga: could not start: {error}"))?;
    let desk = version::desk(link);
    // This output passes on every line at once: the program may be stopped.
    // The program can be killed at any moment, and nobody would give the terminal back after the
    // editor.
    run_to(&mut io::stdout().lock(), path, args, false, desk)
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
            assert_eq!(changed_text(&names, Way::Restarting), expected);
            let expected = expected.replace("restarting", "reloaded");
            assert_eq!(changed_text(&names, Way::Reloaded), expected);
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
