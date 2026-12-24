mod project;
mod test;

use std::ffi::OsString;
use std::io::{self, BufWriter};
use std::path::Path;
use std::process::ExitCode;
use std::thread;

use dzyga_interp::{Env, Stop};
use dzyga_ir::{Lowered, Program, lower_files};
use dzyga_syntax::Tree;
use project::Project;

const HELP: &str = "\
Dzyga, язык программирования

Использование: dzyga run ФАЙЛ.dzg [АРГУМЕНТЫ]
               dzyga test [ФАЙЛ.dzg]
               dzyga [ОПЦИЯ]

  run ФАЙЛ.dzg     запустить программу, аргументы после файла она получит в ARGS
  test [ФАЙЛ.dzg]  выполнить тесты из файла, а без него тесты всего проекта

  -V, --version    показать версию
  -h, --help       показать эту справку

Корень проекта это папка со Spinfile. Файлы .dzg в ней и во вложенных папках видят друг друга.";

/// Дерево обходим рекурсией, а длинное выражение внутри скобок бывает очень глубоким.
const STACK_SIZE: usize = 512 * 1024 * 1024;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let words: Vec<_> = args.iter().map(|arg| arg.to_string_lossy()).collect();
    let words: Vec<&str> = words.iter().map(|word| word.as_ref()).collect();

    match words[..] {
        ["-V" | "--version"] => println!("dzyga {}", env!("CARGO_PKG_VERSION")),
        [] | ["-h" | "--help"] => println!("{HELP}"),
        ["run"] => return wrong_usage("не указан файл"),
        ["run", ..] => return run_with_args(Path::new(&args[1]), &args[2..]),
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
fn run_with_args(path: &Path, args: &[OsString]) -> ExitCode {
    let mut texts = Vec::new();
    for (i, arg) in args.iter().enumerate() {
        let Some(text) = arg.to_str() else {
            let number = i + 1;
            eprintln!("dzyga: аргумент программы номер {number} не в UTF-8: {arg:?}");
            return ExitCode::from(2);
        };
        texts.push(text.to_string());
    }
    in_thread(|| run(path, texts))
}

/// Выполняет команду с большим стеком. `Err`, если о проблеме уже сказали.
fn in_thread(command: impl FnOnce() -> Result<u8, ()> + Send) -> ExitCode {
    let result = thread::scope(|scope| {
        thread::Builder::new()
            .stack_size(STACK_SIZE)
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

/// Разбирает и проверяет все файлы. Ошибки и предупреждения печатает, если `loud`.
fn compile(
    project: &Project,
    lower: impl Fn(&[Tree]) -> Lowered,
    loud: bool,
) -> Result<Program, ()> {
    let show = |errors| {
        if loud {
            project.show(errors);
        }
    };
    let trees = project.parse().map_err(show)?;
    let lowered = lower(&trees);
    let warnings = lowered.warnings.into_iter().map(|mut warning| {
        warning.message = format!("предупреждение: {}", warning.message);
        warning
    });
    show(warnings.collect());
    lowered.program.map_err(show)
}

fn wrong_output(error: io::Error) {
    eprintln!("dzyga: не получилось записать вывод: {error}");
}

/// Запускает программу и даёт её код выхода. О проблеме сообщает сам.
fn run(path: &Path, args: Vec<String>) -> Result<u8, ()> {
    let (project, main) = Project::read(path)?;
    let lower = |trees: &[Tree]| lower_files(trees, main, &project.sources);
    let program = compile(&project, lower, true)?;
    let mut out = BufWriter::new(io::stdout().lock());
    let env = Env {
        sources: &project.sources,
        args,
        input: &mut io::stdin().lock(),
        out: &mut out,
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
