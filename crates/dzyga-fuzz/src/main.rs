//! The command for long runs.
//!
//! Programs are checked in separate processes: a hang, a stack overflow or a crash there is a
//! problem too, and the run goes on after it.

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};
use std::{env, fs, process, thread};

use dzyga_fuzz::known::is_known;
use dzyga_fuzz::reduce::reduce;
use dzyga_fuzz::{Case, Checker, Corpus, Kind, end_with_stdin};

const HELP: &str = "\
Usage: dzyga-fuzz KIND [--seed N] [--count N] [--seconds N] [--jobs N] [--out FOLDER]
       dzyga-fuzz show KIND SEED
       dzyga-fuzz check KIND FILE [TWIN]
       dzyga-fuzz reduce KIND FILE [TWIN]

  KIND       text      spoiled programs in the lexer, the parser and lowering
             mutant    spoiled programs in the interpreter and the console
             program   correct programs in the interpreter
             build     correct programs with numbers in `dzyga run` and after `dzyga build`
             tweak     the same with random changes
  --seed     the first seed, 1 by default
  --count    how many programs to check, 1000 by default
  --seconds  stop after this time instead
  --jobs     how many processes, 4 by default
  --out      where to put what is found, `target/fuzz-found` by default

`build` and `tweak` need the `dzyga` command next to this one, or its path in DZYGA.";

/// Memory for one process. Programs here are small, so this is far more than they need.
const MAX_MEMORY: usize = 2 << 30;
const NO_MEMORY: i32 = 77;

/// Counts memory and ends the process when there is too much.
struct Counting;

static USED: AtomicUsize = AtomicUsize::new(0);

// SAFETY: everything is done by `System`, here we only count.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let used = USED.fetch_add(layout.size(), Ordering::Relaxed);
        if used.saturating_add(layout.size()) > MAX_MEMORY {
            process::exit(NO_MEMORY);
        }
        // SAFETY: the caller follows the rules of `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, place: *mut u8, layout: Layout) {
        USED.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller follows the rules of `dealloc`.
        unsafe { System.dealloc(place, layout) }
    }
}

#[global_allocator]
static MEMORY: Counting = Counting;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["show", kind, seed] => {
            if let (Some(kind), Ok(seed)) = (Kind::parse(kind), seed.parse()) {
                let case = Case::new(kind, seed, &Corpus::all());
                print!("{}", case.source);
                if let Some(twin) = case.twin {
                    print!("\n# The twin\n\n{twin}");
                }
                return ExitCode::SUCCESS;
            }
        }
        ["check", kind, ref files @ ..] if (1..=2).contains(&files.len()) => {
            if let Some(kind) = Kind::parse(kind) {
                return check(kind, files);
            }
        }
        // The same for `Tries`, it can be stopped through stdin.
        ["try", kind, ref files @ ..] if (1..=2).contains(&files.len()) => {
            if let Some(kind) = Kind::parse(kind) {
                end_with_stdin(folder(process::id()));
                return check(kind, files);
            }
        }
        ["reduce", kind, ref files @ ..] if (1..=2).contains(&files.len()) => {
            if let Some(kind) = Kind::parse(kind) {
                return make_smaller(kind, files);
            }
        }
        ["worker", kind, first, step, count] => {
            if let (Some(kind), Ok(first), Ok(step), Ok(count)) = (
                Kind::parse(kind),
                first.parse(),
                step.parse(),
                count.parse(),
            ) {
                end_with_stdin(folder(process::id()));
                worker(kind, first, step, count);
                return ExitCode::SUCCESS;
            }
        }
        [kind, ref options @ ..] => {
            if let Some(options) = Kind::parse(kind).and_then(|kind| Options::parse(kind, options))
            {
                return options.run();
            }
        }
        [] => {}
    }
    eprintln!("{HELP}");
    ExitCode::from(2)
}

fn folder(id: u32) -> PathBuf {
    env::temp_dir().join(format!("dzyga-fuzz-{id}"))
}

fn checker() -> Checker {
    let near = env::current_exe().map(|path| path.with_file_name("dzyga"));
    let dzyga = env::var_os("DZYGA").map(PathBuf::from).or(near.ok());
    Checker {
        dzyga: dzyga.unwrap_or_else(|| "dzyga".into()),
        folder: folder(process::id()),
    }
}

fn read(files: &[&str]) -> Case {
    let read = |path: &str| match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("cannot read {path}: {error}");
            process::exit(2);
        }
    };
    Case {
        source: read(files[0]),
        twin: files.get(1).map(|path| read(path)),
    }
}

/// Checks one program: prints the signature of its problem and then the details.
fn check(kind: Kind, files: &[&str]) -> ExitCode {
    let checker = checker();
    let result = checker.check(kind, &read(files));
    let _ = fs::remove_dir_all(&checker.folder);
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            println!("{}\n{}", one_line(&problem.signature), problem.details);
            ExitCode::FAILURE
        }
    }
}

/// Prints the smallest program with the same problem.
fn make_smaller(kind: Kind, files: &[&str]) -> ExitCode {
    let case = read(files);
    let tries = Tries::new(&env::temp_dir(), kind);
    let Some(signature) = tries.problem(&case) else {
        eprintln!("there is no problem in this program");
        return ExitCode::FAILURE;
    };
    let small = reduce(&case, |case| {
        tries.problem(case).as_ref() == Some(&signature)
    });
    println!("# {signature}\n{}", small.source);
    if let Some(twin) = small.twin {
        println!("# The twin\n{twin}");
    }
    ExitCode::SUCCESS
}

fn one_line(text: &str) -> String {
    text.replace(['\n', '\r', '\0'], " ")
}

/// Checks programs one after another. Prints the seed before each one: if the process dies, this
/// is the seed to blame.
fn worker(kind: Kind, first: u64, step: u64, count: u64) {
    let corpus = Corpus::all();
    let checker = checker();
    let mut out = io::stdout();
    for i in 0..count {
        let seed = first + i * step;
        let _ = writeln!(out, "seed {seed}");
        let case = Case::new(kind, seed, &corpus);
        if let Err(problem) = checker.check(kind, &case) {
            let _ = writeln!(out, "found {}", one_line(&problem.signature));
        }
    }
    let _ = writeln!(out, "done");
    let _ = fs::remove_dir_all(&checker.folder);
}

struct Options {
    kind: Kind,
    seed: u64,
    count: u64,
    seconds: Option<u64>,
    jobs: u64,
    out: PathBuf,
}

/// Everything found so far, by signature: the first seed and how many times.
type Found = BTreeMap<String, (u64, usize)>;

impl Options {
    fn parse(kind: Kind, mut words: &[&str]) -> Option<Self> {
        let mut options = Self {
            kind,
            seed: 1,
            count: 1000,
            seconds: None,
            jobs: 4,
            out: "target/fuzz-found".into(),
        };
        while let [name, value, rest @ ..] = words {
            match *name {
                "--seed" => options.seed = value.parse().ok()?,
                "--count" => options.count = value.parse().ok()?,
                "--seconds" => options.seconds = Some(value.parse().ok()?),
                "--jobs" => options.jobs = value.parse().ok().filter(|jobs| *jobs > 0)?,
                "--out" => options.out = value.into(),
                _ => return None,
            }
            words = rest;
        }
        words.is_empty().then_some(options)
    }

    fn run(&self) -> ExitCode {
        let start = Instant::now();
        let found = Mutex::new(Found::new());
        let checked = AtomicU64::new(0);
        thread::scope(|scope| {
            for job in 0..self.jobs {
                let (found, checked) = (&found, &checked);
                scope.spawn(move || self.job(job, start, found, checked));
            }
        });
        let (checked, seconds) = (checked.into_inner(), start.elapsed().as_secs());
        let name = self.kind.name();
        let from = self.seed;
        println!("{name}: checked {checked} programs from seed {from} in {seconds} s");
        let found = found.into_inner().unwrap_or_default();
        let mut new = 0;
        for (signature, (seed, times)) in &found {
            let known = is_known(signature);
            let mark = if known { "known" } else { "NEW" };
            println!("{mark}: {signature}\n  seed {seed}, times: {times}");
            if !known {
                new += 1;
                self.save(signature, *seed);
            }
        }
        if new == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }

    /// Seeds of one process: `seed + job`, then every `jobs`-th.
    fn job(&self, job: u64, start: Instant, found: &Mutex<Found>, checked: &AtomicU64) {
        let late = || {
            self.seconds
                .is_some_and(|limit| start.elapsed().as_secs() >= limit)
        };
        let count = match self.seconds {
            Some(_) => u64::MAX / self.jobs / 2,
            None => (self.count + self.jobs - 1 - job) / self.jobs,
        };
        let mut next = 0;
        while next < count && !late() {
            let first = self.seed + job + next * self.jobs;
            let mut seed = None;
            let end = self.watch(first, count - next, &late, |line| {
                if let Some(new) = line.strip_prefix("seed ") {
                    seed = new.parse().ok();
                    next += 1;
                    checked.fetch_add(1, Ordering::Relaxed);
                } else if let Some(signature) = line.strip_prefix("found ") {
                    add(found, signature, seed.unwrap_or(first));
                }
            });
            let problem = match end {
                End::Done | End::Late => return,
                End::Hang => "hangs".to_string(),
                End::Died(why) => why,
            };
            let memory = problem == TOO_MUCH_MEMORY;
            if !(self.kind.can_hang() && (memory || problem == "hangs")) {
                add(found, &problem, seed.unwrap_or(first));
            }
        }
    }

    /// Starts a process and gives its lines to `line` until something happens.
    fn watch(
        &self,
        first: u64,
        count: u64,
        late: &dyn Fn() -> bool,
        mut line: impl FnMut(&str),
    ) -> End {
        let mut command = this_command();
        command
            .args(["worker", self.kind.name()])
            .args([first, self.jobs, count].map(|number| number.to_string()));
        let mut child = start(&mut command).expect("the process starts");
        let (send, lines) = mpsc::channel();
        let out = BufReader::new(child.stdout.take().expect("there is a pipe"));
        thread::spawn(move || {
            for line in out.lines().map_while(Result::ok) {
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        let mut done = false;
        let mut last = Instant::now();
        let end = loop {
            if late() {
                break Some(End::Late);
            }
            match lines.recv_timeout(Duration::from_millis(200)) {
                Ok(text) => {
                    done |= text == "done";
                    line(&text);
                    last = Instant::now();
                }
                Err(mpsc::RecvTimeoutError::Timeout) if last.elapsed() < limit(self.kind) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => break Some(End::Hang),
                Err(mpsc::RecvTimeoutError::Disconnected) => break None,
            }
        };
        let id = child.id();
        let end = end.unwrap_or_else(|| {
            let why = why_died(&mut child);
            if done { End::Done } else { End::Died(why) }
        });
        stop(&mut child);
        let _ = fs::remove_dir_all(folder(id));
        end
    }

    /// Makes the program smaller and saves it.
    fn save(&self, signature: &str, seed: u64) {
        let kind = self.kind;
        let _ = fs::create_dir_all(&self.out);
        let tries = Tries::new(&self.out, kind);
        let wrong = |case: &Case| tries.problem(case).as_deref() == Some(signature);
        let mut case = Case::new(kind, seed, &Corpus::all());
        if case.twin.is_some() {
            if wrong(&Case {
                source: case.source.clone(),
                twin: None,
            }) {
                case.twin = None;
            } else if let Some(fewer) = Case::fewer_twists(seed, wrong) {
                case = fewer;
            }
        }
        let small = if wrong(&case) {
            reduce(&case, wrong)
        } else {
            case
        };
        let path = self.out.join(format!("{}-{seed}.dzg", kind.name()));
        let _ = fs::write(&path, &small.source);
        println!("--- {signature}\n--- {}\n{}", path.display(), small.source);
        if let Some(twin) = &small.twin {
            let _ = fs::write(path.with_extension("twin.dzg"), twin);
            println!("--- the twin\n{twin}");
        }
    }
}

enum End {
    Done,
    /// The time of the whole run is over.
    Late,
    Hang,
    Died(String),
}

const TOO_MUCH_MEMORY: &str = "takes too much memory";

/// How long one program can take.
fn limit(kind: Kind) -> Duration {
    Duration::from_secs(match kind {
        Kind::Text => 10,
        // The process that runs the program has its own limit.
        Kind::Build | Kind::Tweak => 90,
        Kind::Mutant => 3,
        Kind::Program => 20,
    })
}

fn add(found: &Mutex<Found>, signature: &str, seed: u64) {
    let mut found = found.lock().unwrap_or_else(|error| error.into_inner());
    if !found.contains_key(signature) {
        eprintln!("seed {seed}: {signature}");
    }
    let entry = found.entry(signature.to_string()).or_insert((seed, 0));
    entry.0 = entry.0.min(seed);
    entry.1 += 1;
}

fn this_command() -> Command {
    Command::new(env::current_exe().expect("the path to this command"))
}

/// Starts a process that lives until its stdin closes, see `end_with_stdin`.
fn start(command: &mut Command) -> io::Result<Child> {
    // One at a time: on macOS a process that starts at the same moment can get a copy of the
    // pipe, and then it does not close.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|error| error.into_inner());
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
}

/// Asks the process to end, so that it stops its own programs first. `kill` alone leaves them.
fn stop(child: &mut Child) {
    drop(child.stdin.take());
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if let Ok(Some(_)) = child.try_wait() {
            return;
        }
        thread::sleep(Duration::from_millis(1));
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn why_died(child: &mut Child) -> String {
    let Ok(status) = child.wait() else {
        return "cannot wait for the process".into();
    };
    if status.code() == Some(NO_MEMORY) {
        return TOO_MUCH_MEMORY.into();
    }
    let mut text = String::new();
    if let Some(pipe) = child.stderr.take() {
        let lines = BufReader::new(pipe).lines().map_while(Result::ok);
        text = lines.filter(|line| !line.is_empty()).take(1).collect();
    }
    let text = text.replace(|c: char| c.is_ascii_digit(), "");
    format!("the process died, {status}: {}", one_line(&text))
}

/// Checks programs in separate processes, through files in this folder.
struct Tries {
    kind: Kind,
    files: [PathBuf; 2],
}

impl Tries {
    fn new(folder: &Path, kind: Kind) -> Self {
        let id = process::id();
        let files = [0, 1].map(|i| folder.join(format!("dzyga-fuzz-{id}-{i}.try")));
        Self { kind, files }
    }

    fn problem(&self, case: &Case) -> Option<String> {
        let (kind, files) = (self.kind, &self.files);
        fs::write(&files[0], &case.source).ok()?;
        let mut paths: Vec<&Path> = vec![&files[0]];
        if let Some(twin) = &case.twin {
            fs::write(&files[1], twin).ok()?;
            paths.push(&files[1]);
        }
        let mut command = this_command();
        command.args(["try", kind.name()]).args(paths);
        let mut child = start(&mut command).ok()?;
        let out = child.stdout.take()?;
        let reader = thread::spawn(move || BufReader::new(out).lines().next());
        let begin = Instant::now();
        let status = loop {
            if let Ok(Some(status)) = child.try_wait() {
                break Some(status);
            }
            if begin.elapsed() > limit(kind) {
                stop(&mut child);
                let _ = fs::remove_dir_all(folder(child.id()));
                break None;
            }
            thread::sleep(Duration::from_millis(1));
        };
        let first = reader.join().ok().flatten().and_then(Result::ok);
        match status.map(|status| status.code()) {
            None => Some("hangs".into()),
            Some(Some(0)) => None,
            Some(Some(1)) => first,
            _ => Some(why_died(&mut child)),
        }
    }
}

impl Drop for Tries {
    fn drop(&mut self) {
        for file in &self.files {
            let _ = fs::remove_file(file);
        }
    }
}
