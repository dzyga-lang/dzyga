//! The `dzyga test` command: gives tests to processes and prints the report.

mod examples;
pub mod messages;
pub mod process;
mod report;

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use dzyga_interp::{Settings, System};
use dzyga_ir::{Lowered, Program, Test, lower_file_tests, lower_project_tests};
use dzyga_syntax::{Error, Span, Tree};

use crate::project::Project;
use crate::settings;
use crate::{Show, wrong_output};
use messages::Message;
use report::Report;

/// Hidden command: the process that runs tests.
pub const PROCESS: &str = "__test";

/// How many seconds a test has together with everything around it.
const SECONDS: f64 = 10.0;
/// How many seconds `before_worker` has.
const WORKER_SECONDS: f64 = 60.0;
/// How often the process waiting for a test checks whether it is time to stop.
const LOOK: Duration = Duration::from_millis(100);

/// Which tests to run.
#[derive(Default)]
pub struct Choice {
    /// With at least one of these tags, or any if there are none.
    pub tags: Vec<String>,
    /// Without all these tags.
    pub skip: Vec<String>,
}

impl Choice {
    fn takes(&self, test: &Test) -> bool {
        let has = |tag: &String| test.tags.contains(tag);
        (self.tags.is_empty() || self.tags.iter().any(has)) && !self.skip.iter().any(has)
    }

    /// Reports a tag that no test of the program has.
    fn check(&self, program: &Program) -> Result<(), ()> {
        let known: BTreeSet<&String> = program.tests.iter().flat_map(|test| &test.tags).collect();
        let mut asked = self.tags.iter().chain(&self.skip);
        let Some(unknown) = asked.find(|tag| !known.contains(tag)) else {
            return Ok(());
        };
        let known: Vec<String> = known.iter().map(|tag| format!("`{tag}`")).collect();
        let known = if known.is_empty() {
            "there are no tags at all".into()
        } else {
            format!("there are {}", known.join(", "))
        };
        eprintln!("dzyga: no test has the tag `{unknown}`, {known}");
        Err(())
    }
}

/// How the test ended.
#[derive(Default)]
struct Outcome {
    output: Vec<u8>,
    /// More was printed than we show.
    cut: bool,
    /// Failures as ready text. Empty if the test passed.
    failures: Vec<String>,
}

/// Why no more tests can run.
enum Broken {
    /// The process did not start.
    Process(io::Error),
    /// Ready text about `before_worker`.
    Worker(String),
}

impl From<io::Error> for Broken {
    fn from(error: io::Error) -> Self {
        Self::Process(error)
    }
}

type Answer = (usize, Result<Outcome, Broken>);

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
pub fn test(path: &Path, choice: &Choice) -> Result<u8, ()> {
    let (project, main) = Project::read(path)?;
    run_tests(project, Some(main), choice)
}

/// The same for the tests of the whole project with this root.
pub fn test_all(root: &Path, choice: &Choice) -> Result<u8, ()> {
    run_tests(Project::read_all(root)?, None, choice)
}

/// `only` is the number of the file if only its tests are needed.
fn run_tests(mut project: Project, only: Option<usize>, choice: &Choice) -> Result<u8, ()> {
    let program = examples::compile(&mut project, Show::All)?;
    choice.check(&program)?;
    let project = &project;
    let only = only.and_then(|file| project.code().nth(file));
    let only = only.map(|file| file.start);
    let is_chosen = |test: &usize| {
        let test = &program.tests[*test];
        let (place, _) = project.sources.place(test.place());
        let file = project.sources.file(place.start);
        only.is_none_or(|start| file.start == start) && choice.takes(test)
    };
    let tests: Vec<usize> = (0..program.tests.len()).filter(is_chosen).collect();
    let mut out = BufWriter::new(io::stdout().lock());
    if tests.is_empty() {
        let printed = writeln!(out, "No tests").and_then(|()| out.flush());
        return printed.map(|()| 0).map_err(wrong_output);
    }

    let system = settings::system(project, settings::TEST);
    let system = system.map_err(|problem| project.tell(problem))?;
    let started = Settings::gather(&program, system.clone());
    started.map_err(|errors| project.show(errors))?;

    let is_serial = |place: &usize| program.tests[tests[*place]].serial;
    let (serial, together): (Vec<usize>, _) = (0..tests.len()).partition(is_serial);
    let cores = thread::available_parallelism().map_or(1, usize::from);
    let count = cores.min(together.len()).max(1);
    let run = Run {
        project,
        system: &system,
        tests: tests
            .iter()
            .map(|test| (*test, program.tests[*test].clone()))
            .collect(),
        before_worker: program.before_worker.first().map(|(_, word)| *word),
        together,
        serial,
        // Every thread already has its first test.
        next: AtomicUsize::new(count),
        stopped: AtomicBool::new(false),
        starting: Mutex::new(()),
    };
    let (send, outcomes) = mpsc::channel();
    thread::scope(|scope| {
        // The first thread goes on with `serial` tests when all the others have dropped `busy`.
        let (busy, others) = mpsc::channel::<()>();
        let mut others = Some(others);
        for number in 0..count {
            let (run, done) = (&run, send.clone());
            let (busy, others) = (busy.clone(), others.take());
            let work = move || {
                let mut worker = Worker {
                    number: number + 1,
                    process: None,
                };
                let goes_on = run.together(&mut worker, number, &done);
                drop(busy);
                if let Some(others) = others.filter(|_| goes_on) {
                    // Nobody sends anything, the error comes when everybody is ready.
                    let _ = others.recv();
                    run.one_by_one(&mut worker, &done);
                }
            };
            let started = thread::Builder::new().spawn_scoped(scope, work);
            if let Err(error) = started {
                // The reader is still here.
                let _ = send.send((0, Err(error.into())));
            }
        }
        drop(busy);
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
    outcomes: &Receiver<Answer>,
    out: &mut dyn Write,
) -> Result<u8, ()> {
    let mut ready = BTreeMap::new();
    let mut next = 0;
    while next < tests.len() {
        let (place, outcome) = outcomes.recv().expect("every test has an answer");
        let outcome = outcome.map_err(|broken| match broken {
            Broken::Process(error) => {
                eprintln!("dzyga: could not start the test process: {error}");
            }
            Broken::Worker(text) => eprintln!("{text}"),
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
    system: &'a System,
    /// The tests to run and their numbers in the program, in the order of the report.
    tests: Vec<(usize, Test)>,
    /// The place of this word if the program has it.
    before_worker: Option<Span>,
    /// Places in `tests`, `serial` ones wait until all the others have ended.
    together: Vec<usize>,
    serial: Vec<usize>,
    /// The place in `together` that the next free process will take.
    next: AtomicUsize,
    /// Nobody needs the report any more.
    stopped: AtomicBool,
    /// Processes are started one at a time. Otherwise one could inherit the input of another, and
    /// that one would not know that the command is gone.
    starting: Mutex<()>,
}

/// A thread with its process.
struct Worker {
    /// From one, `before_worker` gets it.
    number: usize,
    process: Option<Process>,
}

impl Run<'_> {
    /// Takes tests one by one while there are any, the first one is `first`. `false` if there is
    /// nobody to work for.
    fn together(&self, worker: &mut Worker, first: usize, done: &mpsc::Sender<Answer>) -> bool {
        let mut next = first;
        while let Some(place) = self.together.get(next) {
            if !self.answer(worker, *place, done) {
                return false;
            }
            next = self.next.fetch_add(1, Ordering::Relaxed);
        }
        true
    }

    fn one_by_one(&self, worker: &mut Worker, done: &mpsc::Sender<Answer>) {
        for place in &self.serial {
            if !self.answer(worker, *place, done) {
                return;
            }
        }
    }

    /// Runs the test in this place and sends its outcome. `false` if nobody needs the next ones.
    fn answer(&self, worker: &mut Worker, place: usize, done: &mpsc::Sender<Answer>) -> bool {
        let (number, test) = &self.tests[place];
        let outcome = self.outcome(worker, *number, test).transpose();
        let Some(outcome) = outcome else {
            return false;
        };
        let failed = outcome.is_err();
        done.send((place, outcome)).is_ok() && !failed
    }

    /// Runs the test in the process, or starts a new one if there is none. `None` if the command
    /// ends earlier.
    fn outcome(
        &self,
        worker: &mut Worker,
        number: usize,
        test: &Test,
    ) -> Result<Option<Outcome>, Broken> {
        if worker.process.is_none() {
            let started = worker.process.insert(self.start()?);
            // Starting the process does not count as test time. If it did not start fully, the
            // next wait will tell that too.
            if let Wait::Stopped = started.wait(&self.stopped, None) {
                return Ok(None);
            }
            if let Some(word) = self.before_worker {
                started.give(worker.number);
                let what = "`before_worker`";
                let Some(outcome) = self.run(&mut worker.process, WORKER_SECONDS, what, word)
                else {
                    return Ok(None);
                };
                if !outcome.failures.is_empty() {
                    return Err(Broken::Worker(outcome.failures.join("\n")));
                }
            }
        }
        let running = worker.process.as_mut().expect("it is already there");
        running.give(number);
        let seconds = test.timeout.unwrap_or(SECONDS);
        Ok(self.run(&mut worker.process, seconds, "test", test.name_span))
    }

    /// Waits until the process ends what it was given. Stops it if it takes longer than `seconds`.
    /// `None` if the command ends earlier.
    fn run(
        &self,
        process: &mut Option<Process>,
        seconds: f64,
        what: &str,
        span: Span,
    ) -> Option<Outcome> {
        let running = process.as_ref().expect("it has just got its work");
        // A very big number means that there is no limit.
        let time = Duration::try_from_secs_f64(seconds).ok();
        let end = time.and_then(|time| Instant::now().checked_add(time));
        let mut outcome = Outcome::default();
        let reason = loop {
            match running.wait(&self.stopped, end) {
                Wait::Message(message) => {
                    if outcome.add(message) {
                        return Some(outcome);
                    }
                }
                Wait::Stopped => return None,
                Wait::Late => {
                    let word = if seconds == 1.0 { "second" } else { "seconds" };
                    break format!("{what} did not finish in {seconds} {word}");
                }
                Wait::Gone => break "the test process stopped".to_string(),
            }
        };
        // What the process managed to say may still be on its way.
        for message in process.take().expect("it was just there").stop() {
            outcome.add(message);
        }
        let error = Error {
            span,
            message: reason,
        };
        let failure = error.render(&self.project.sources);
        outcome.failures.push(failure);
        Some(outcome)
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
        let _ = messages::write_project(&mut input, self.project)
            .and_then(|()| messages::write_system(&mut input, self.system));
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
