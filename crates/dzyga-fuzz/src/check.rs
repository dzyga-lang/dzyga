//! The checks themselves.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command, ExitStatus, Stdio};
use std::sync::{Mutex, MutexGuard, Once};
use std::time::{Duration, Instant};
use std::{fs, panic, thread};

use dzyga_interp::{Env, Input, Session, Settings, Stop, Streams, System};
use dzyga_ir::{Console, Lowered, lower_files, lower_project_tests};
use dzyga_macro::{Around, Expander, Files, parse_files};
use dzyga_syntax::{Error, Sources, Span, Tree, check_last, lex};

use crate::{Case, Kind};

/// Something the compiler must not do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The same for the same cause: problems are counted by it.
    pub signature: String,
    pub details: String,
}

impl Problem {
    fn new(signature: impl Into<String>, details: impl Into<String>) -> Self {
        Self {
            signature: signature.into(),
            details: details.into(),
        }
    }
}

type Checked = Result<(), Problem>;

thread_local! {
    /// The place and the text of the last panic of Rust in this thread.
    static PANIC: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
    static QUIET: RefCell<bool> = const { RefCell::new(false) };
}

/// From now on panics inside `catch` are remembered, not printed.
pub fn watch_panics() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let usual = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            if !QUIET.with_borrow(|quiet| *quiet) {
                return usual(info);
            }
            let place = info.location().map_or(String::new(), |place| {
                format!("{}:{}", place.file(), place.line())
            });
            let text = info.payload_as_str().unwrap_or("").to_string();
            PANIC.set(Some((place, text)));
        }));
    });
}

/// Turns a panic of Rust into a problem.
pub fn catch(stage: &str, code: impl FnOnce() -> Checked) -> Checked {
    watch_panics();
    let before = QUIET.replace(true);
    let result = catch_unwind(AssertUnwindSafe(code));
    QUIET.set(before);
    result.unwrap_or_else(|_| {
        let (place, text) = PANIC.take().unwrap_or_default();
        // The line stays, the folder does not: it is not the same on every machine.
        let place = place
            .rsplit_once("crates/")
            .map_or(&*place, |(_, place)| place);
        let first = text.lines().next().unwrap_or("");
        let signature = format!("rust panic at {place}: {}", plain(first));
        Err(Problem::new(signature, format!("{stage}: {place}: {text}")))
    })
}

/// The text without numbers and names, to compare causes.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '`' => {
                quoted = !quoted;
                out.push(c);
            }
            _ if quoted => {}
            '0'..='9' => {
                if !out.ends_with('N') {
                    out.push('N');
                }
            }
            c => out.push(c),
        }
    }
    out.truncate(out.char_indices().nth(120).map_or(out.len(), |(at, _)| at));
    out
}

/// Runs with the same stack as the `dzyga` command.
pub fn in_thread<T: Send>(code: impl FnOnce() -> T + Send) -> T {
    thread::scope(|scope| {
        let thread = thread::Builder::new()
            .stack_size(dzyga_runtime::STACK_SIZE)
            .spawn_scoped(scope, code)
            .expect("a thread starts");
        thread
            .join()
            .unwrap_or_else(|error| panic::resume_unwind(error))
    })
}

/// Every error must point at a place in the program and be ready to show.
fn check_errors(errors: &[Error], sources: &Sources) -> Checked {
    for error in errors {
        let shown = error.render(sources);
        if error.message.is_empty() || shown.is_empty() {
            return Err(Problem::new("error without a text", format!("{error:?}")));
        }
        if error.span.end < error.span.start {
            return Err(Problem::new(
                "error with a broken place",
                format!("{error:?}"),
            ));
        }
    }
    Ok(())
}

fn check_lowered(lowered: &Lowered, sources: &Sources) -> Checked {
    check_errors(&lowered.warnings, sources)?;
    match &lowered.program {
        Err(errors) if errors.is_empty() => {
            return Err(Problem::new("no program and no errors", ""));
        }
        Err(errors) => check_errors(errors, sources)?,
        Ok(program) => {
            check_errors(&lowered.type_errors, sources)?;
            if let Err(errors) =
                dzyga_native::check(program, &lowered.type_errors, &lowered.unsupported)
            {
                check_errors(&errors, sources)?;
            }
        }
    }
    Ok(())
}

/// The lexer, the parser and lowering in all ways the command uses them.
fn text(source: &str) -> Checked {
    let mut sources = Sources::one("a.dzg", source);
    catch("lexer", || {
        let lexed = lex(source);
        check_errors(&lexed.errors, &sources)?;
        let mut end = 0;
        for token in &lexed.tokens {
            let (start, next) = (token.span.start, token.span.end);
            if start < end || next < start || source.get(start..next).is_none() {
                return Err(Problem::new(
                    "token with a broken place",
                    format!("{token:?}"),
                ));
            }
            end = next;
        }
        Ok(())
    })?;
    let mut trees = None;
    catch("parser and macros", || {
        match parse_all(&mut sources) {
            Ok(parsed) => trees = Some(parsed),
            Err(errors) if errors.is_empty() => {
                return Err(Problem::new("no tree and no errors", ""));
            }
            Err(errors) => check_errors(&errors, &sources)?,
        }
        Ok(())
    })?;
    if let Some(trees) = trees {
        catch("lowering", || {
            check_lowered(&lower_files(&trees, 0, &sources), &sources)
        })?;
        catch("lowering of tests", || {
            check_lowered(&lower_project_tests(&trees, &sources), &sources)
        })?;
    }
    catch("two files", || two_files(source))?;
    catch("console", || console(source, None))
}

/// Reads all files and expands macros in them.
fn parse_all(sources: &mut Sources) -> Result<Vec<Tree>, Vec<Error>> {
    let mut texts = sources.files().iter().map(|file| &file.text);
    if texts.any(|text| may_hang(text)) {
        let message = "a macro here may never end, it is not run".into();
        let span = Span { start: 0, end: 0 };
        return Err(vec![Error { span, message }]);
    }
    let env = &mut dzyga_macro::Env {
        log: &mut io::sink(),
        files: &Files::default(),
    };
    parse_files(sources, 0, env)
}

/// Macros run while the program is only being read, and a spoiled loop there may have no end.
fn may_hang(text: &str) -> bool {
    text.contains("macro")
        && ["while", "loop", "..", "for"]
            .iter()
            .any(|word| text.contains(word))
}

/// The same text as a project: its first half is one file and the rest is another.
fn two_files(source: &str) -> Checked {
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let (first, second) = lines.split_at(lines.len() / 2);
    let mut sources = Sources::one("a.dzg", first.concat());
    sources.add("b.dzg", second.concat());
    let trees = match parse_all(&mut sources) {
        Ok(trees) => trees,
        Err(errors) => return check_errors(&errors, &sources),
    };
    for main in 0..trees.len() {
        check_lowered(&lower_files(&trees, main, &sources), &sources)?;
    }
    check_lowered(&lower_project_tests(&trees, &sources), &sources)
}

/// Gives the text to the console line by line, as `dzyga console` does. Runs the inputs if there
/// is where to print.
fn console(source: &str, mut out: Option<&mut dyn Write>) -> Checked {
    if may_hang(source) {
        return Ok(());
    }
    let mut macros = Expander::default();
    let mut sources = Sources::default();
    let mut trees: Vec<Tree> = Vec::new();
    let Ok(mut ir) = Console::open(&[], &sources).console else {
        return Err(Problem::new("the empty console did not open", ""));
    };
    // A `config` cannot be typed in the console.
    let settings = Settings::default();
    let mut nothing = io::empty();
    let mut input = Input::new(&mut nothing);
    let mut errors = io::sink();
    let mut session = match &mut out {
        Some(out) => {
            let streams = Streams {
                sources: &sources,
                settings: &settings,
                out: *out,
                errors: &mut errors,
                debugger: None,
            };
            Session::start(ir.program(), &mut input, streams).ok()
        }
        None => None,
    };
    let mut pending = String::new();
    // An input that never ends is parsed again after each line.
    for line in source.lines().take(300) {
        pending += line;
        pending.push('\n');
        let vars = ir.vars();
        let around = Around {
            vars: &vars,
            stop: None,
        };
        let tree = match macros.parse_input(&pending, sources.next_start(), around) {
            Err(broken) if broken.unfinished => continue,
            Err(broken) => {
                sources.add("(console)", std::mem::take(&mut pending));
                check_errors(&broken.errors, &sources)?;
                continue;
            }
            Ok(tree) => tree,
        };
        sources.add("(console)", std::mem::take(&mut pending));
        if tree.body.is_empty() {
            continue;
        }
        let old = macros.clone();
        let env = &mut dzyga_macro::Env {
            log: &mut io::sink(),
            files: &Files::default(),
        };
        let tree = match macros.add_input(&mut sources, tree, around, env) {
            Ok(tree) if tree.body.is_empty() => continue,
            Ok(tree) => tree,
            Err(errors) => {
                macros = old;
                check_errors(&errors, &sources)?;
                continue;
            }
        };
        trees.push(tree);
        if let Err(errors) = check_last(&trees) {
            trees.pop();
            macros = old;
            check_errors(&errors, &sources)?;
            continue;
        }
        let added = ir.add(&trees[trees.len() - 1]);
        check_errors(&added.warnings, &sources)?;
        let func = match added.func {
            Ok(func) => func,
            Err(errors) => {
                trees.pop();
                macros = old;
                check_errors(&errors, &sources)?;
                continue;
            }
        };
        let (Some(session), Some(out)) = (&mut session, &mut out) else {
            ir.keep(&vec![true; ir.vars().len()], |_| true);
            continue;
        };
        let streams = Streams {
            sources: &sources,
            settings: &settings,
            out: *out,
            errors: &mut errors,
            debugger: None,
        };
        let result = session.run(ir.program(), func, &mut input, streams);
        let vars = session.keep();
        ir.keep(&vars, |id| session.has_constant(id));
        match result {
            Err(Stop::Panic(error) | Stop::Raised(error)) => check_errors(&[error], &sources)?,
            Err(Stop::Exit { .. } | Stop::Shown | Stop::Output(_)) => break,
            Ok(_) => {}
        }
    }
    Ok(())
}

/// Output that does not take memory without limit.
struct Limited(Vec<u8>);

/// How much a program can print. After that it is stopped.
const MAX_OUTPUT: usize = 4 << 20;

impl Write for Limited {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.0.len() + bytes.len() > MAX_OUTPUT {
            return Err(io::Error::other("too much output"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Runs the program in the interpreter: its output and why it stopped. `Err` of the outer result
/// are errors found before the run.
fn interpret(source: &str) -> Result<(String, Option<String>), Problem> {
    let mut sources = Sources::one("a.dzg", source);
    let parsed = parse_all(&mut sources);
    let rejected = |errors: Vec<Error>| {
        check_errors(&errors, &sources)?;
        let shown: Vec<String> = errors.iter().map(|error| error.render(&sources)).collect();
        let first = errors.first().map_or("", |error| &error.message);
        Err(Problem::new(
            format!("{REJECTED}: {}", plain(first)),
            shown.join("\n"),
        ))
    };
    let trees = match parsed {
        Ok(trees) => trees,
        Err(errors) => return rejected(errors),
    };
    let program = match lower_files(&trees, 0, &sources).program {
        Ok(program) => program,
        Err(errors) => return rejected(errors),
    };
    let settings = match Settings::gather(&program, System::default()) {
        Ok(settings) => settings,
        Err(errors) => return rejected(errors),
    };
    let mut out = Limited(Vec::new());
    let env = Env {
        sources: &sources,
        settings: &settings,
        args: vec!["7".into(), "é".into()],
        input: &mut &b"12\nabc\n\n"[..],
        out: &mut out,
        errors: &mut io::sink(),
    };
    let stop = dzyga_interp::run(&program, env).err();
    let why = match stop {
        None => None,
        Some(Stop::Panic(error) | Stop::Raised(error)) => {
            check_errors(std::slice::from_ref(&error), &sources)?;
            Some(error.message)
        }
        Some(Stop::Exit { code, .. }) => Some(format!("exit {code}")),
        Some(Stop::Shown) => Some("an error, `on_error` has run after it".into()),
        Some(Stop::Output(error)) => Some(error.to_string()),
    };
    let out = String::from_utf8(out.0)
        .map_err(|error| Problem::new("output is not UTF-8", error.to_string()))?;
    Ok((out, why))
}

const REJECTED: &str = "a correct program is rejected";

fn mutant(source: &str) -> Checked {
    catch("run", || match interpret(source) {
        Err(problem) if !problem.signature.starts_with(REJECTED) => Err(problem),
        _ => Ok(()),
    })?;
    catch("console", || {
        console(source, Some(&mut Limited(Vec::new())))
    })
}

fn program(source: &str, twin: Option<&str>) -> Checked {
    let mut first = None;
    catch("run", || {
        first = Some(interpret(source)?);
        Ok(())
    })?;
    let Some(twin) = twin else {
        return Ok(());
    };
    catch("run of the twin", || {
        let second = Some(interpret(twin)?);
        if first == second {
            return Ok(());
        }
        let details = format!("the program: {first:?}\nits twin: {second:?}");
        let why = |ran: &Option<(String, Option<String>)>| {
            let why = ran.as_ref().and_then(|(_, why)| why.as_deref());
            plain(why.unwrap_or("the end"))
        };
        let (a, b) = (why(&first), why(&second));
        Err(Problem::new(format!("twins differ: {a} / {b}"), details))
    })
}

/// How a process ended.
#[derive(PartialEq, Eq, Debug)]
struct Ended {
    /// `None` after a signal.
    code: Option<i32>,
    out: String,
    err: String,
}

enum Ran {
    Ended(Ended),
    TooLong,
    TooMuch,
}

/// How long one process can take. The machine can be busy, so there is a lot to spare.
const LIMIT: Duration = Duration::from_secs(20);

/// Everything `run` has started and not yet waited for, by the id of the process.
static CHILDREN: Mutex<BTreeMap<u32, Child>> = Mutex::new(BTreeMap::new());

fn children() -> MutexGuard<'static, BTreeMap<u32, Child>> {
    CHILDREN.lock().unwrap_or_else(|error| error.into_inner())
}

/// Ends this process when its stdin gets anything or closes, and it closes even if the process
/// on the other side is killed. The programs started here are stopped first: nobody else knows
/// about them, and an endless loop would stay forever.
pub fn end_with_stdin(folder: PathBuf) {
    thread::spawn(move || {
        let _ = io::stdin().read(&mut [0]);
        // Nothing new can start while this is locked, and it is locked until the end.
        let mut children = children();
        for child in children.values_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(folder);
        process::exit(2);
    });
}

fn run(command: &mut Command) -> io::Result<Ran> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let (id, out, err) = {
        let mut children = children();
        let mut child = command.spawn()?;
        let (id, out, err) = (child.id(), child.stdout.take(), child.stderr.take());
        children.insert(id, child);
        (id, out, err)
    };
    let read = |from: Option<Box<dyn Read + Send>>| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let limit = MAX_OUTPUT as u64 + 1;
            // The pipe closes after the limit, and the program cannot print any more.
            let _ = from.map(|from| from.take(limit).read_to_end(&mut bytes));
            bytes
        })
    };
    let out = read(out.map(|pipe| Box::new(pipe) as _));
    let err = read(err.map(|pipe| Box::new(pipe) as _));
    let status = wait(id);
    children().remove(&id);
    let status = status?;
    let text = |bytes: thread::Result<Vec<u8>>| {
        String::from_utf8_lossy(&bytes.unwrap_or_default()).into_owned()
    };
    let (out, err) = (text(out.join()), text(err.join()));
    let Some(status) = status else {
        return Ok(Ran::TooLong);
    };
    if out.len().max(err.len()) > MAX_OUTPUT {
        return Ok(Ran::TooMuch);
    }
    let code = status.code();
    Ok(Ran::Ended(Ended { code, out, err }))
}

/// `None` if the process took too long, then it is stopped.
fn wait(id: u32) -> io::Result<Option<ExitStatus>> {
    let start = Instant::now();
    let mut pause = Duration::from_micros(500);
    loop {
        {
            let mut children = children();
            let child = children.get_mut(&id).expect("`run` has added it");
            if let Some(status) = child.try_wait()? {
                return Ok(Some(status));
            }
            if start.elapsed() > LIMIT {
                child.kill()?;
                child.wait()?;
                return Ok(None);
            }
        }
        thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(10));
    }
}

/// Checks programs. Compiled ones need the `dzyga` command and a folder.
pub struct Checker {
    pub dzyga: PathBuf,
    pub folder: PathBuf,
}

impl Checker {
    pub fn check(&self, kind: Kind, case: &Case) -> Checked {
        in_thread(|| match kind {
            Kind::Text => text(&case.source),
            Kind::Mutant => mutant(&case.source),
            Kind::Program => program(&case.source, case.twin.as_deref()),
            Kind::Build => self.build(&case.source, false),
            Kind::Tweak => self.build(&case.source, true),
        })
    }

    /// Runs the program both ways. A spoiled one can have errors, and then it is not built.
    fn build(&self, source: &str, spoiled: bool) -> Checked {
        if spoiled && !can_build(source)? {
            return Ok(());
        }
        fs::create_dir_all(&self.folder).expect("the folder for programs");
        fs::write(self.folder.join("a.dzg"), source).expect("a place for the program");
        let start = |command: &mut Command| {
            let ran = run(command.current_dir(&self.folder));
            ran.unwrap_or_else(|error| panic!("{command:?} does not start: {error}"))
        };
        let dzyga = |args: &[&str]| start(Command::new(&self.dzyga).args(args));

        let built = match dzyga(&["build", "-o", "a.out", "a.dzg"]) {
            Ran::Ended(ended) => ended,
            _ => return Err(Problem::new("`dzyga build` hangs", "")),
        };
        broken("dzyga build", &built)?;
        if built.code != Some(0) {
            let is_reason = |line: &&str| line.contains(": ") && !line.contains(": warning: ");
            let clang = built.err.lines().find(|line| line.contains(" error: "));
            let reason = clang.or_else(|| built.err.lines().find(is_reason));
            let reason = reason.unwrap_or("");
            let reason = reason
                .rsplit_once(": ")
                .map_or(reason, |(_, reason)| reason);
            if clang.is_some() {
                let signature = format!("`clang` does not take our code: {}", plain(reason));
                return Err(Problem::new(signature, built.err));
            }
            let signature = format!("a correct program is not built: {}", plain(reason));
            return Err(Problem::new(signature, built.err));
        }
        let interpreted = dzyga(&["run", "a.dzg"]);
        let compiled = start(&mut Command::new(Path::new(&self.folder).join("a.out")));
        let (interpreted, mut compiled) = match (interpreted, compiled) {
            (Ran::Ended(interpreted), Ran::Ended(compiled)) => (interpreted, compiled),
            // The interpreter is slower, so only it can be late.
            (Ran::Ended(ended), Ran::TooLong) => {
                let details = format!("the interpreter: {ended:?}");
                return Err(Problem::new("the compiled program hangs", details));
            }
            (Ran::TooLong, _) if !spoiled => {
                return Err(Problem::new("`dzyga run` hangs", ""));
            }
            _ => return Ok(()),
        };
        broken("dzyga run", &interpreted)?;
        broken("the compiled program", &compiled)?;
        // Warnings are printed by the build.
        compiled.err = built.err + &compiled.err;
        if interpreted == compiled {
            return Ok(());
        }
        let what = if interpreted.code != compiled.code {
            "exit codes"
        } else if interpreted.out != compiled.out {
            "output"
        } else {
            "errors"
        };
        let reason = |ended: &Ended| {
            let line = ended.err.lines().find(|line| line.contains("Error: "));
            // The file, the line and the column go before the name of the error.
            let reason = line.and_then(|line| line.splitn(4, ':').nth(3));
            plain(reason.unwrap_or("the end").trim_start())
        };
        let (a, b) = (reason(&interpreted), reason(&compiled));
        Err(Problem::new(
            format!("run and build differ in {what}: {a} / {b}"),
            format!("dzyga run: {interpreted:?}\ncompiled: {compiled:?}"),
        ))
    }
}

/// Whether the compiler takes this program.
pub fn can_build(source: &str) -> Result<bool, Problem> {
    let mut can = false;
    catch("check before the build", || {
        let mut sources = Sources::one("a.dzg", source);
        let Ok(trees) = parse_all(&mut sources) else {
            return Ok(());
        };
        let lowered = lower_files(&trees, 0, &sources);
        if let Ok(program) = &lowered.program {
            // `dzyga build` itself refuses dynamic files.
            can = sources.files().iter().all(|file| file.dynamic.is_none())
                && dzyga_native::check(program, &lowered.type_errors, &lowered.unsupported).is_ok();
        }
        Ok(())
    })?;
    Ok(can)
}

/// A process that crashed.
fn broken(name: &str, ended: &Ended) -> Checked {
    let panic = ended
        .err
        .lines()
        .find(|line| line.contains("' panicked at ") || line.contains(") panicked at "));
    if let Some(line) = panic {
        let place = line
            .rsplit_once("panicked at ")
            .map_or("", |(_, place)| place);
        let place = place
            .rsplit_once("crates/")
            .map_or(place, |(_, place)| place);
        let signature = format!("rust panic in {name} at {place}");
        return Err(Problem::new(signature, ended.err.clone()));
    }
    if ended.code.is_none() {
        let first = plain(
            ended
                .err
                .lines()
                .find(|line| !line.is_empty())
                .unwrap_or(""),
        );
        return Err(Problem::new(
            format!("{name} died from a signal: {first}"),
            &*ended.err,
        ));
    }
    Ok(())
}
