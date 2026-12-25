//! The `dzyga test` command: gives tests to processes and prints the report.

mod messages;
pub mod process;
mod report;

use std::collections::BTreeMap;
use std::env;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use dzyga_ir::{Lowered, lower_file_tests, lower_project_tests};
use dzyga_syntax::{Error, Span, Tree};

use crate::project::Project;
use crate::{Show, compile, wrong_output};
use messages::Message;
use report::Report;

/// Hidden command: the process that runs tests.
pub const PROCESS: &str = "__test";

/// How many seconds a test has together with `before` and `after`.
const SECONDS: u64 = 10;
/// How often the process waiting for a test checks whether it is time to stop.
const LOOK: Duration = Duration::from_millis(100);

/// How the test ended.
#[derive(Default)]
struct Outcome {
    output: Vec<u8>,
    /// More was printed than we show.
    cut: bool,
    /// Failures as ready text. Empty if the test passed.
    failures: Vec<String>,
}

impl Outcome {
    /// `true` if the test has ended.
    fn add(&mut self, message: Message) -> bool {
        match message {
            Message::Output(bytes) => self.output.extend(bytes),
            Message::Cut => self.cut = true,
            Message::Failed(text) => self.failures.push(text),
            Message::Done => return true,
            Message::Ready => {}
        }
        false
    }
}

/// A project has no main file here, and a file on its own computes constants in line order.
pub fn lower(project: &Project, trees: &[Tree]) -> Lowered {
    if project.is_real() {
        lower_project_tests(trees, &project.sources)
    } else {
        lower_file_tests(&trees[0], &project.sources)
    }
}

/// Checks the file together with its project, runs the tests of this file and returns the exit
/// code. Reports a problem itself.
pub fn test(path: &Path) -> Result<u8, ()> {
    let (project, main) = Project::read(path)?;
    run_tests(project, Some(main))
}

/// The same for the tests of the whole project with this root.
pub fn test_all(root: &Path) -> Result<u8, ()> {
    run_tests(Project::read_all(root)?, None)
}

/// `only` is the number of the file if only its tests are needed.
fn run_tests(mut project: Project, only: Option<usize>) -> Result<u8, ()> {
    let (_, program) = compile(&mut project, lower, Show::All)?;
    let project = &project;
    let only = only.and_then(|file| project.code().nth(file));
    let only = only.map(|file| file.start);
    let is_chosen = |test: &usize| {
        let (place, _) = project.sources.place(program.tests[*test].span);
        let file = project.sources.file(place.start);
        only.is_none_or(|start| file.start == start)
    };
    let tests: Vec<usize> = (0..program.tests.len()).filter(is_chosen).collect();
    let mut out = BufWriter::new(io::stdout().lock());
    if tests.is_empty() {
        let printed = writeln!(out, "No tests").and_then(|()| out.flush());
        return printed.map(|()| 0).map_err(wrong_output);
    }

    let run = Run {
        project,
        tests: tests
            .iter()
            .map(|test| (*test, program.tests[*test].name_span))
            .collect(),
        next: AtomicUsize::new(0),
        stopped: AtomicBool::new(false),
        starting: Mutex::new(()),
    };
    let cores = thread::available_parallelism().map_or(1, usize::from);
    let (send, outcomes) = mpsc::channel();
    thread::scope(|scope| {
        for _ in 0..cores.min(tests.len()) {
            let (run, done) = (&run, send.clone());
            let started = thread::Builder::new().spawn_scoped(scope, move || run.work(&done));
            if let Err(error) = started {
                // The reader is still here.
                let _ = send.send((0, Err(error)));
            }
        }
        drop(send);
        let report = Report::new(&program, &project.sources, only.is_none());
        let result = print(report, &tests, &outcomes, &mut out);
        // Processes that are still running are no longer needed.
        run.stopped.store(true, Ordering::Relaxed);
        result
    })
}

/// Prints tests in order: each one waits for all above it. `tests` are their numbers in the
/// program, answers come with a place in this list.
fn print(
    mut report: Report,
    tests: &[usize],
    outcomes: &Receiver<(usize, io::Result<Outcome>)>,
    out: &mut dyn Write,
) -> Result<u8, ()> {
    let mut ready = BTreeMap::new();
    let mut next = 0;
    while next < tests.len() {
        let (place, outcome) = outcomes.recv().expect("every test has an answer");
        let outcome = outcome.map_err(|error| {
            eprintln!("dzyga: could not start the test process: {error}");
        })?;
        ready.insert(place, outcome);
        while let Some(outcome) = ready.remove(&next) {
            report
                .test(tests[next], outcome, out)
                .map_err(wrong_output)?;
            next += 1;
        }
        out.flush().map_err(wrong_output)?;
    }
    report.end(tests.len(), out).map_err(wrong_output)?;
    Ok(u8::from(report.has_failed()))
}

/// One run: shared by the threads, each of which has its own process.
struct Run<'a> {
    project: &'a Project,
    /// Numbers of the tests to run and the spans of their names.
    tests: Vec<(usize, Span)>,
    /// The place in `tests` that the next free process will take.
    next: AtomicUsize,
    /// Nobody needs the report any more.
    stopped: AtomicBool,
    /// Processes are started one at a time. Otherwise one could inherit the input of another, and
    /// that one would not know that the command is gone.
    starting: Mutex<()>,
}

impl Run<'_> {
    /// Takes tests one by one while there are any.
    fn work(&self, done: &mpsc::Sender<(usize, io::Result<Outcome>)>) {
        let mut process = None;
        loop {
            let place = self.next.fetch_add(1, Ordering::Relaxed);
            let Some(&(test, name)) = self.tests.get(place) else {
                return;
            };
            let Some(outcome) = self.outcome(&mut process, test, name).transpose() else {
                return;
            };
            let failed = outcome.is_err();
            if done.send((place, outcome)).is_err() || failed {
                return;
            }
        }
    }

    /// Runs the test in the process, or starts a new one if there is none. `name` is the span of
    /// the test name. `None` if the command ends earlier.
    fn outcome(
        &self,
        process: &mut Option<Process>,
        test: usize,
        name: Span,
    ) -> io::Result<Option<Outcome>> {
        if process.is_none() {
            let started = process.insert(self.start()?);
            // Starting the process does not count as test time. If it did not start fully, the
            // next wait will tell that too.
            if let Wait::Stopped = started.wait(&self.stopped, None) {
                return Ok(None);
            }
        }
        let running = process.as_mut().expect("it is already there");
        running.give(test);
        let end = Instant::now() + Duration::from_secs(SECONDS);
        let mut outcome = Outcome::default();
        let reason = loop {
            match running.wait(&self.stopped, Some(end)) {
                Wait::Message(message) => {
                    if outcome.add(message) {
                        return Ok(Some(outcome));
                    }
                }
                Wait::Stopped => return Ok(None),
                Wait::Late => break format!("test did not finish in {SECONDS} seconds"),
                Wait::Gone => break "the test process stopped".to_string(),
            }
        };
        // What the process managed to say may still be on its way.
        for message in process.take().expect("it was just there").stop() {
            outcome.add(message);
        }
        let error = Error {
            span: name,
            message: reason,
        };
        let failure = error.render(&self.project.sources);
        outcome.failures.push(failure);
        Ok(Some(outcome))
    }

    fn start(&self) -> io::Result<Process> {
        let child = {
            let _one = self.starting.lock().unwrap_or_else(PoisonError::into_inner);
            Command::new(env::current_exe()?)
                .arg(PROCESS)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?
        };
        // From here on the process will be stopped even if something fails later.
        let mut process = Process {
            child,
            input: None,
            messages: mpsc::channel().1,
        };
        let mut output = process.child.stdout.take().expect("the output is piped");
        let (send, messages) = mpsc::channel();
        thread::Builder::new().spawn(move || {
            while let Ok(message) = Message::read(&mut output) {
                if send.send(message).is_err() {
                    return;
                }
            }
        })?;
        process.messages = messages;
        let mut input = process.child.stdin.take().expect("the input is piped");
        // If the process is already gone, its output will tell that.
        let _ = messages::write_project(&mut input, self.project);
        process.input = Some(input);
        Ok(process)
    }
}

/// The process that runs tests. It stops together with this value.
struct Process {
    child: Child,
    /// While the input is open, the process knows that the command is still there.
    input: Option<ChildStdin>,
    messages: Receiver<Message>,
}

enum Wait {
    Message(Message),
    /// Time is up.
    Late,
    /// The process ended by itself.
    Gone,
    /// Time to end the whole command.
    Stopped,
}

impl Process {
    fn give(&mut self, test: usize) {
        let input = self
            .input
            .as_mut()
            .expect("the input is open until the end");
        // If the process is already gone, its output will tell that.
        let _ = messages::write_number(input, test);
    }

    fn wait(&self, stopped: &AtomicBool, end: Option<Instant>) -> Wait {
        loop {
            if stopped.load(Ordering::Relaxed) {
                return Wait::Stopped;
            }
            let left = end.map(|end| end.saturating_duration_since(Instant::now()));
            if left.is_some_and(|left| left.is_zero()) {
                return Wait::Late;
            }
            match self.messages.recv_timeout(left.unwrap_or(LOOK).min(LOOK)) {
                Ok(message) => return Wait::Message(message),
                Err(RecvTimeoutError::Disconnected) => return Wait::Gone,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// Stops the process and returns everything it managed to say.
    fn stop(mut self) -> Vec<Message> {
        self.kill();
        self.messages.iter().collect()
    }

    fn kill(&mut self) {
        // It could have ended by itself.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.kill();
    }
}
