/// Like the one from `std`, but not a Rust panic if nobody reads the error stream any more. It stands
/// before the modules, so they all use it.
macro_rules! eprintln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr().lock(), $($arg)*);
    }};
}

mod build;
mod check;
mod config;
mod console;
mod debugger;
mod docs;
mod editor;
mod expand;
mod fmt;
mod helper;
mod install;
mod lsp;
mod patch;
mod project;
mod rust;
mod settings;
mod signals;
mod test;
mod watch;

use std::ffi::OsString;
use std::io::{self, BufWriter, IsTerminal, Read, Write};
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;
use std::thread;

use debugger::Talker;
use dzyga_interp::{Env, Stop, run_renewed, run_until};
use dzyga_ir::reload::Version;
use dzyga_ir::shorten;
use dzyga_ir::{Lowered, Program, lower_files};
use dzyga_syntax::{Error, Tree};
use editor::Keyboard;
use project::Project;
use watch::Desk;
use watch::version::Renewal;

const HELP: &str = "\
Dzyga, a programming language

Usage: dzyga run [--watch] FILE.dzg [ARGS]
       dzyga build [--only-requires] [-o PATH] FILE.dzg
       dzyga test [--tag NAME] [--skip NAME] [--seed N] [FILE.dzg]
       dzyga check [FILE.dzg]
       dzyga check --docs [FILE.dzg]
       dzyga fmt [--check] [PATH...]
       dzyga config [--env NAME] [FILE.dzg]
       dzyga doc NAME
       dzyga doc --html [-o PATH]
       dzyga doc --json
       dzyga expand FILE.dzg
       dzyga install [--update [NAMES]]
       dzyga add NAME [VERSION] --git ADDRESS
       dzyga patch SPIN NAME
       dzyga console
       dzyga lsp
       dzyga [OPTION]

  run FILE.dzg     run a program, it gets the arguments after the file in ARGS
      --watch      swap the code or run it again after every change, goes before the file name
  build FILE.dzg   compile the program into an executable file, `clang` 15 or newer is needed.
                   For now only numbers, structs, functions, conditions and loops
      -o PATH      where to put it, by default the name of the program in the current folder
      --only-requires
                   the program checks `requires`, but not `ensures` and `invariant`
  test [FILE.dzg]  run the tests from a file, or from the whole project if there is no file, and look
                   for arguments that break `ensures` or `invariant` of its functions
      --tag NAME   only tests with this tag, for several options one of the tags is enough
      --skip NAME  no tests with this tag. Options go before the file name
      --seed N     other random arguments for functions with contracts, the same ones for the same N
  check [FILE.dzg] find errors without running the code, then list all calls with `!`
                   and all patches
      --docs       list declarations without a description and broken links in descriptions
  fmt [PATH...]    write files and folders again in one style, by default the whole project. Line
                   breaks and comments stay. The style is set by `format do ... end` in Spinfile
      --check      change nothing, only name the files that would change. If any, the exit code is 1
  config [FILE.dzg]
                   show the settings of a program and where their values are from
      --env NAME   in this environment, by default it is `development`
  doc NAME         show the description of a name from the project: Account, Account.deposit
      --html       make a site about everything the project declares, it opens without a server
      -o PATH      where to put the site, by default the folder `doc` in the project root
      --json       print the same as JSON, for editors and other programs
  expand FILE.dzg  show the code of a file after macros. It is for reading: variables of a macro have
                   the names from its text, though they never mix with yours
  install          download the spins that the Spinfile names with `git:`, and write their exact
                   versions to Spinfile.lock. The other commands never use the network
      --update     take new versions of these spins, or of all of them
  add NAME         add a spin to the Spinfile and install it: dzyga add http \"~> 1.2\" --git ADDRESS
  patch SPIN NAME  write a patch with the code of this method of a spin to the folder `patches`:
                   dzyga patch http Http::Client#read_body. If the method has a patch already, say
                   that the patch fits its new code
  console          type code line by line and see the answer at once. Project names are visible.
                   Up and Ctrl+R find earlier inputs, they are kept in ~/.dzyga_history. Tab completes
                   names. Ctrl+C stops what is running, to leave: exit or Ctrl+D
  lsp              a language server for editors: errors while you type, go to definition, hover

  -V, --version    show the version
  -h, --help       show this help

The project root is the directory with a Spinfile. The .dzg files in it and in nested directories
see each other, and `spin \"http\", path: \"../http\"` in the Spinfile adds the module Http from another
directory, and `spin \"http\", \"~> 1.2\", git: \"https://example.com/http\"` from a git repository.
`members \"apps/*\"` names other projects of the same repository: they share Spinfile.lock, and test,
check and fmt without a file go through all of them.
The environment is `test` for `dzyga test` and `development` for the others, the variable DZYGA_ENV
changes it. Variables that the system does not have are taken from .env.<environment>
and .env in the project root.";

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let words: Vec<_> = args.iter().map(|arg| arg.to_string_lossy()).collect();
    let words: Vec<&str> = words.iter().map(|word| word.as_ref()).collect();

    let text = match words[..] {
        ["-V" | "--version"] => concat!("dzyga ", env!("CARGO_PKG_VERSION")),
        [] | ["-h" | "--help"] => HELP,
        ["run", ref rest @ ..] => {
            // Options only go before the file name.
            let count = rest.iter().take_while(|word| word.starts_with('-')).count();
            let options = &rest[..count];
            if let Some(option) = options.iter().find(|option| **option != "--watch") {
                return wrong_usage(&format!("unknown option `{option}`"));
            }
            let Some((file, args)) = args[1 + count..].split_first() else {
                return wrong_usage("no file given");
            };
            let command = if options.is_empty() {
                run
            } else {
                watch::watch
            };
            return with_args(command, Path::new(file), args);
        }
        ["build", ..] => {
            return match build::request(&args[1..]) {
                Ok(request) => in_thread(|| build::build(&request)),
                Err(problem) => wrong_usage(&problem),
            };
        }
        ["test", ref rest @ ..] => {
            let (choice, count) = match choice(rest) {
                Ok(found) => found,
                Err(problem) => return wrong_usage(&problem),
            };
            let run = |file: Option<&Path>, root: &Path| match file {
                Some(file) => test::test(file, &choice),
                None => test::test_all(root, &choice),
            };
            return in_project("test", &rest[count..], &args[1 + count..], run);
        }
        ["check", "--docs", ref rest @ ..] => {
            let run = |file: Option<&Path>, root: &Path| match file {
                Some(file) => docs::check::check(file),
                None => docs::check::check_all(root),
            };
            return in_project("check --docs", rest, &args[2..], run);
        }
        ["fmt", ..] => {
            return match fmt::request(&args[1..]) {
                Ok(request) => in_thread(|| fmt::run(&request)),
                Err(problem) => wrong_usage(&problem),
            };
        }
        ["config", ref rest @ ..] => {
            let (asked, count) = match rest {
                ["--env"] => return wrong_usage("no environment given after `--env`"),
                ["--env", name, ..] if name.starts_with('-') => {
                    return wrong_usage("no environment given after `--env`");
                }
                ["--env", name, ..] => (Some(*name), 2),
                _ => (None, 0),
            };
            let run = |file: Option<&Path>, root: &Path| match file {
                Some(file) => config::config(file, asked),
                None => config::config_all(root, asked),
            };
            return in_project("config", &rest[count..], &args[1 + count..], run);
        }
        ["doc", ..] => {
            let request = match docs::export::request(&args[1..]) {
                Ok(request) => request,
                Err(problem) => return wrong_usage(&problem),
            };
            return match project::current_root() {
                Some(root) => in_thread(|| docs::export::run(&root, &request)),
                None => wrong_usage("there is no `Spinfile` here or above"),
            };
        }
        ["install" | "add", ..] => {
            let task = match words[0] {
                "install" => install::install_task(&args[1..]),
                _ => install::add_task(&args[1..]),
            };
            return match (task, project::current_root()) {
                (Err(problem), _) => wrong_usage(&problem),
                (_, None) => wrong_usage("there is no `Spinfile` here or above"),
                (Ok(task), Some(root)) => in_thread(|| install::run(&root, task)),
            };
        }
        ["patch", ..] => {
            return match (patch::task(&args[1..]), project::current_root()) {
                (Err(problem), _) => wrong_usage(&problem),
                (_, None) => wrong_usage("there is no `Spinfile` here or above"),
                (Ok(task), Some(root)) => in_thread(|| patch::run(&root, &task)),
            };
        }
        ["check", ref rest @ ..] => {
            let run = |file: Option<&Path>, root: &Path| match file {
                Some(file) => check::check(file),
                None => check::check_all(root),
            };
            return in_project("check", rest, &args[1..], run);
        }
        ["expand"] => return wrong_usage("no file given"),
        ["expand", ref rest @ ..] => {
            if let Some(option) = rest.iter().find(|word| word.starts_with('-')) {
                return wrong_usage(&format!("unknown option `{option}`"));
            }
            if let [_, extra, ..] = rest {
                return wrong_usage(&format!(
                    "`dzyga expand` takes one file, `{extra}` is extra"
                ));
            }
            return in_thread(|| expand::expand(Path::new(&args[1])));
        }
        ["console"] => return in_thread(console::console),
        ["console", extra, ..] => {
            let problem = if extra.starts_with('-') {
                format!("unknown option `{extra}`")
            } else {
                format!("`dzyga console` takes no arguments, `{extra}` is extra")
            };
            return wrong_usage(&problem);
        }
        ["lsp"] => return in_thread(lsp::serve),
        ["lsp", extra, ..] => {
            let problem = if extra.starts_with('-') {
                format!("unknown option `{extra}`")
            } else {
                format!("`dzyga lsp` takes no arguments, `{extra}` is extra")
            };
            return wrong_usage(&problem);
        }
        [watch::PROCESS, command, _, _, ..] => {
            let Ok(command) = command.parse() else {
                return wrong_usage(&format!("cannot read number `{command}`"));
            };
            let link = Path::new(&args[2]);
            let run = |path: &Path, args| watch::process(command, link, path, args);
            return with_args(run, Path::new(&args[3]), &args[4..]);
        }
        [test::PROCESS] => return in_thread(test::process::serve),
        _ => return wrong_usage(&format!("unknown command `{}`", words.join(" "))),
    };
    print(text)
}

/// The output can be closed: `dzyga --help | head -1`.
fn print(text: &str) -> ExitCode {
    match writeln!(io::stdout().lock(), "{text}") {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            wrong_output(error);
            ExitCode::FAILURE
        }
    }
}

/// Options of `dzyga test` before the file name and how many words they take.
fn choice(words: &[&str]) -> Result<(test::Choice, usize), String> {
    let mut choice = test::Choice::default();
    let mut count = 0;
    while let Some(option @ ("--tag" | "--skip" | "--seed")) = words.get(count).copied() {
        if option == "--seed" {
            let number = words.get(count + 1).and_then(|number| number.parse().ok());
            let number = number.ok_or("`--seed` needs a whole number from 0")?;
            if choice.seed.replace(number).is_some() {
                return Err("`--seed` is given twice".into());
            }
            count += 2;
            continue;
        }
        let name = words.get(count + 1).filter(|name| !name.starts_with('-'));
        let name = name.ok_or_else(|| format!("no tag given after `{option}`"))?;
        let tags = if option == "--tag" {
            &mut choice.tags
        } else {
            &mut choice.skip
        };
        tags.push(name.to_string());
        count += 2;
    }
    Ok((choice, count))
}

/// Runs the command with the only file or, if there is none, with the root of the project. `words`
/// are the same as `args`.
fn in_project(
    command: &str,
    words: &[&str],
    args: &[OsString],
    run: impl FnOnce(Option<&Path>, &Path) -> Result<u8, ()> + Send,
) -> ExitCode {
    // The option comes first: `dzyga test --native a.dzg`.
    if let Some(option) = words.iter().find(|word| word.starts_with('-')) {
        let options: &[&str] = match command {
            "test" => &["--tag", "--skip", "--seed"],
            "check" => &["--docs"],
            "config" => &["--env"],
            _ => &[],
        };
        let problem = if options.contains(option) {
            format!("`{option}` goes before the file name")
        } else {
            format!("unknown option `{option}`")
        };
        return wrong_usage(&problem);
    }
    match args {
        [] => match project::current_root() {
            Some(root) => in_thread(|| run(None, &root)),
            None => wrong_usage("no file given, and there is no `Spinfile` here or above"),
        },
        [file] => in_thread(|| run(Some(Path::new(file)), Path::new(""))),
        _ => wrong_usage(&format!(
            "`dzyga {command}` takes one file, `{}` is extra",
            words[1]
        )),
    }
}

fn wrong_usage(problem: &str) -> ExitCode {
    eprintln!("dzyga: {problem}\n\n{HELP}");
    ExitCode::from(2)
}

/// The program gets everything after the file name, even `--help` and `--`.
fn with_args(
    command: impl FnOnce(&Path, Vec<String>) -> Result<u8, ()> + Send,
    path: &Path,
    args: &[OsString],
) -> ExitCode {
    let mut texts = Vec::new();
    for (i, arg) in args.iter().enumerate() {
        let Some(text) = arg.to_str() else {
            let number = i + 1;
            eprintln!("dzyga: program argument number {number} is not UTF-8: {arg:?}");
            return ExitCode::from(2);
        };
        texts.push(text.to_string());
    }
    in_thread(|| command(path, texts))
}

/// Runs the command with a big stack. `Err` if the problem has already been reported.
fn in_thread(command: impl FnOnce() -> Result<u8, ()> + Send) -> ExitCode {
    let result = thread::scope(|scope| {
        thread::Builder::new()
            // The tree is walked by recursion, and a long expression inside parentheses can be
            // very deep.
            .stack_size(dzyga_runtime::STACK_SIZE)
            .spawn_scoped(scope, command)
            .map(|thread| thread.join().unwrap_or(Err(())))
    });
    match result {
        Ok(Ok(code)) => ExitCode::from(code),
        Ok(Err(())) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("dzyga: could not start: {error}");
            ExitCode::FAILURE
        }
    }
}

/// What to print when checking.
#[derive(Clone, Copy, PartialEq)]
enum Show {
    /// Errors and warnings.
    All,
    /// The same, but nothing if there are no errors.
    IfBroken,
    Nothing,
}

/// Parses and checks all files.
fn compile(
    project: &mut Project,
    lower: impl Fn(&Project, &[Tree]) -> Lowered,
    show: Show,
) -> Result<(Vec<Tree>, Program), ()> {
    let mut log = Vec::new();
    let parsed = match show {
        Show::All => project.parse(&mut io::stderr()),
        Show::IfBroken | Show::Nothing => project.parse(&mut log),
    };
    if parsed.is_err() && show == Show::IfBroken {
        // Nobody else can hear about this problem.
        let _ = io::stderr().write_all(&log);
    }
    let project = &*project;
    let print = |errors| {
        if show != Show::Nothing {
            project.show(errors);
        }
    };
    let trees = parsed.map_err(print)?;
    let program = finish(project, lower(project, &trees), show)?;
    Ok((trees, program))
}

/// Shows errors and warnings.
fn finish(project: &Project, mut lowered: Lowered, show: Show) -> Result<Program, ()> {
    let print = |errors| {
        if show != Show::Nothing {
            project.show(errors);
        }
    };
    let warnings = as_warnings(std::mem::take(&mut lowered.warnings));
    let checked = lowered.checked();
    if show != Show::IfBroken || checked.is_err() {
        print(warnings);
    }
    checked.map_err(print)
}

/// Warnings the way they are shown.
fn as_warnings(warnings: Vec<Error>) -> Vec<Error> {
    let warnings = warnings.into_iter().map(|mut warning| {
        warning.message = format!("warning: {}", warning.message);
        warning
    });
    warnings.collect()
}

fn wrong_output(error: io::Error) {
    eprintln!("{}", dzyga_runtime::wrong_output(&error));
}

/// Runs the program and returns its exit code. Reports a problem itself.
fn run(path: &Path, args: Vec<String>) -> Result<u8, ()> {
    let out = &mut BufWriter::new(io::stdout().lock());
    run_to(out, path, args, true, None)
}

/// The same, but the output of the program goes to `out`. `is_alone`: no other command looks after
/// this process, so a person can type at a `debugger` in the editor, and actors stop after a signal.
/// New versions of the program come to `desk`.
fn run_to(
    out: &mut dyn Write,
    path: &Path,
    args: Vec<String>,
    is_alone: bool,
    desk: Option<Desk>,
) -> Result<u8, ()> {
    let (mut project, main) = Project::read(path)?;
    let opened = project.open(&mut io::stderr());
    let (mut trees, macros) = opened.map_err(|errors| project.show(errors))?;
    let mut lowered = lower_files(&trees, main, &project.sources);
    let mut debug = lowered.debug.take();
    let mut program = finish(&project, lowered, Show::All)?;
    // `debugger` and new versions of the program need the code as it is written.
    if debug.is_none() && desk.is_none() {
        shorten(&mut program);
    }
    let mut number = 1;
    let can_edit = is_alone && debug.is_some() && editor::is_possible();
    let mut keyboard = Keyboard::new(can_edit, true);
    let mut talker = debug.as_mut().map(|ir| Talker {
        ir,
        sources: Rc::new(project.sources.clone()),
        trees: &mut trees,
        macros: &macros,
        files: &project.files,
        number: &mut number,
        is_terminal: io::stdin().is_terminal(),
        keyboard: &mut keyboard,
        stopped: Vec::new(),
    });
    let settings = project.settings(&program, settings::DEVELOPMENT)?;
    // Under `--watch` the command has just built the same crates.
    let settings = settings.with_rust(rust::start(&project, &program, !is_alone)?);
    let has_actors = program.classes.iter().any(|class| class.is_actor());
    let signal = if is_alone && has_actors {
        let signal = signals::catch();
        Some(signal.map_err(|error| eprintln!("dzyga: could not start: {error}"))?)
    } else {
        None
    };
    let input: &mut dyn Read = match &signal {
        Some(signal) => &mut signals::Input::new(signal.clone()),
        None => &mut io::stdin().lock(),
    };
    let env = Env {
        sources: &project.sources,
        settings: &settings,
        args,
        input,
        out,
        errors: &mut io::stderr(),
    };
    // A stop at a `debugger` knows only the program that it was made from.
    let desk = desk.filter(|_| talker.is_none());
    let result = match desk {
        Some(desk) => {
            let program = Rc::new(program);
            let version = Version::new(program.clone(), Rc::new(project.sources.clone()));
            let mut renewal = Renewal::new(desk, version);
            let result = run_renewed(&program, env, None, &mut renewal);
            project.sources = renewal.sources().clone();
            result
        }
        None => {
            let debugger = talker.as_mut().map(|talker| talker as _);
            run_until(&program, env, debugger, None, signal.unwrap_or_default())
        }
    };
    if let Some(talker) = talker {
        project.sources = Rc::unwrap_or_clone(talker.sources);
    }
    match result {
        Ok(()) => return Ok(0),
        Err(Stop::Exit { code, .. }) => return Ok(code),
        Err(Stop::Panic(error) | Stop::Raised(error)) => project.show_stop(error),
        Err(Stop::Shown) => {}
        Err(Stop::Output(error)) => wrong_output(error),
    }
    Err(())
}
