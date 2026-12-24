mod build;
mod console;
mod project;
mod test;
mod watch;

use std::ffi::OsString;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::process::ExitCode;
use std::thread;

use dzyga_interp::{Env, Stop};
use dzyga_ir::{Lowered, Program, lower_files};
use dzyga_syntax::{Error, Tree};
use project::Project;

const HELP: &str = "\
Dzyga, язык программирования

Использование: dzyga run [--watch] ФАЙЛ.dzg [АРГУМЕНТЫ]
               dzyga build [-o PATH] FILE.dzg
               dzyga test [ФАЙЛ.dzg]
               dzyga console
               dzyga [ОПЦИЯ]

  run ФАЙЛ.dzg     запустить программу, аргументы после файла она получит в ARGS
      --watch      запускать программу заново после каждой правки, пишется до имени файла
  build FILE.dzg   compile the program into an executable file, `clang` 15 or newer is needed.
                   For now only numbers, functions, conditions and loops
      -o PATH      where to put it, by default the name of the program in the current folder
  test [ФАЙЛ.dzg]  выполнить тесты из файла, а без него тесты всего проекта
  console          вводить код по строкам и сразу видеть ответ. Имена проекта видны, выйти:
                   exit, Ctrl+D или Ctrl+C

  -V, --version    показать версию
  -h, --help       показать эту справку

Корень проекта это папка со Spinfile. Файлы .dzg в ней и во вложенных папках видят друг друга.";

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let words: Vec<_> = args.iter().map(|arg| arg.to_string_lossy()).collect();
    let words: Vec<&str> = words.iter().map(|word| word.as_ref()).collect();

    match words[..] {
        ["-V" | "--version"] => println!("dzyga {}", env!("CARGO_PKG_VERSION")),
        [] | ["-h" | "--help"] => println!("{HELP}"),
        ["run", ref rest @ ..] => {
            // Опции только до имени файла.
            let count = rest.iter().take_while(|word| word.starts_with('-')).count();
            let options = &rest[..count];
            if let Some(option) = options.iter().find(|option| **option != "--watch") {
                return wrong_usage(&format!("не понимаю `{option}`"));
            }
            let Some((file, args)) = args[1 + count..].split_first() else {
                return wrong_usage("не указан файл");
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
        ["test"] => {
            return match project::current_root() {
                Some(root) => in_thread(|| test::test_all(&root)),
                None => wrong_usage("не указан файл, а `Spinfile` нет ни в этой папке, ни выше"),
            };
        }
        ["test", option] if option.starts_with('-') => {
            return wrong_usage(&format!("не понимаю `{option}`"));
        }
        ["test", _] => return in_thread(|| test::test(Path::new(&args[1]))),
        ["test", ref rest @ ..] => {
            // Сначала об опции: `dzyga test --native a.dzg`.
            let option = rest.iter().find(|word| word.starts_with('-'));
            let problem = match option {
                Some(option) => format!("не понимаю `{option}`"),
                None => format!("`dzyga test` берёт один файл, а `{}` лишний", rest[1]),
            };
            return wrong_usage(&problem);
        }
        ["console"] => return in_thread(console::console),
        ["console", extra, ..] => {
            let problem = if extra.starts_with('-') {
                format!("не понимаю `{extra}`")
            } else {
                format!("`dzyga console` запускают без аргументов, а `{extra}` лишний")
            };
            return wrong_usage(&problem);
        }
        [watch::PROCESS, command, _, ..] => {
            let Ok(command) = command.parse() else {
                return wrong_usage(&format!("не понимаю `{command}`"));
            };
            let run = |path: &Path, args| watch::process(command, path, args);
            return with_args(run, Path::new(&args[2]), &args[3..]);
        }
        [test::PROCESS] => return in_thread(test::process::serve),
        _ => return wrong_usage(&format!("не понимаю `{}`", words.join(" "))),
    }
    ExitCode::SUCCESS
}

fn wrong_usage(problem: &str) -> ExitCode {
    eprintln!("dzyga: {problem}\n\n{HELP}");
    ExitCode::from(2)
}

/// Всё после имени файла получает программа, даже `--help` и `--`.
fn with_args(
    command: impl FnOnce(&Path, Vec<String>) -> Result<u8, ()> + Send,
    path: &Path,
    args: &[OsString],
) -> ExitCode {
    let mut texts = Vec::new();
    for (i, arg) in args.iter().enumerate() {
        let Some(text) = arg.to_str() else {
            let number = i + 1;
            eprintln!("dzyga: аргумент программы номер {number} не в UTF-8: {arg:?}");
            return ExitCode::from(2);
        };
        texts.push(text.to_string());
    }
    in_thread(|| command(path, texts))
}

/// Выполняет команду с большим стеком. `Err`, если о проблеме уже сказали.
fn in_thread(command: impl FnOnce() -> Result<u8, ()> + Send) -> ExitCode {
    let result = thread::scope(|scope| {
        thread::Builder::new()
            // Дерево обходим рекурсией, а длинное выражение внутри скобок бывает очень глубоким.
            .stack_size(dzyga_runtime::STACK_SIZE)
            .spawn_scoped(scope, command)
            .map(|thread| thread.join().unwrap_or(Err(())))
    });
    match result {
        Ok(Ok(code)) => ExitCode::from(code),
        Ok(Err(())) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("dzyga: не получилось начать работу: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Что печатать при проверке.
#[derive(Clone, Copy, PartialEq)]
enum Show {
    /// Ошибки и предупреждения.
    All,
    /// То же, но если ошибок нет, то ничего.
    IfBroken,
    Nothing,
}

/// Разбирает и проверяет все файлы.
fn compile(
    project: &Project,
    lower: impl Fn(&[Tree]) -> Lowered,
    show: Show,
) -> Result<Program, ()> {
    let print = |errors| {
        if show != Show::Nothing {
            project.show(errors);
        }
    };
    let trees = project.parse().map_err(print)?;
    let lowered = lower(&trees);
    if show != Show::IfBroken || lowered.program.is_err() {
        print(as_warnings(lowered.warnings));
    }
    lowered.program.map_err(print)
}

/// Предупреждения в том виде, в каком их показывают.
fn as_warnings(warnings: Vec<Error>) -> Vec<Error> {
    let warnings = warnings.into_iter().map(|mut warning| {
        warning.message = format!("предупреждение: {}", warning.message);
        warning
    });
    warnings.collect()
}

/// Читает и проверяет программу. О проблеме сообщает сам.
fn prepare(path: &Path, show: Show) -> Result<(Project, Program), ()> {
    let (project, main) = Project::read(path)?;
    let lower = |trees: &[Tree]| lower_files(trees, main, &project.sources);
    let program = compile(&project, lower, show)?;
    Ok((project, program))
}

fn wrong_output(error: io::Error) {
    eprintln!("{}", dzyga_runtime::wrong_output(&error));
}

/// Запускает программу и даёт её код выхода. О проблеме сообщает сам.
fn run(path: &Path, args: Vec<String>) -> Result<u8, ()> {
    run_to(&mut BufWriter::new(io::stdout().lock()), path, args)
}

/// То же, но вывод программы идёт в `out`.
fn run_to(out: &mut dyn Write, path: &Path, args: Vec<String>) -> Result<u8, ()> {
    let (project, program) = prepare(path, Show::All)?;
    let env = Env {
        sources: &project.sources,
        args,
        input: &mut io::stdin().lock(),
        out,
        errors: &mut io::stderr(),
    };
    match dzyga_interp::run(&program, env) {
        Ok(()) => return Ok(0),
        Err(Stop::Exit { code, .. }) => return Ok(code),
        Err(Stop::Panic(error) | Stop::Raised(error)) => project.show(vec![error]),
        Err(Stop::Output(error)) => wrong_output(error),
    }
    Err(())
}
