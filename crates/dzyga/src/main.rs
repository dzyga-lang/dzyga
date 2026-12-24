mod test;

use std::ffi::OsString;
use std::io::{self, BufWriter, ErrorKind};
use std::path::Path;
use std::process::ExitCode;
use std::{fs, thread};

use dzyga_interp::{Env, Stop};
use dzyga_ir::{Lowered, Program};
use dzyga_syntax::Error;
use dzyga_syntax::ast::Expr;

const HELP: &str = "\
Dzyga, язык программирования

Использование: dzyga run ФАЙЛ.dzg [АРГУМЕНТЫ]
               dzyga test ФАЙЛ.dzg
               dzyga [ОПЦИЯ]

  run ФАЙЛ.dzg   запустить программу, аргументы после файла она получит в ARGS
  test ФАЙЛ.dzg  выполнить тесты из файла

  -V, --version  показать версию
  -h, --help     показать эту справку";

/// Дерево обходим рекурсией, а длинное выражение внутри скобок бывает очень глубоким.
const STACK_SIZE: usize = 512 * 1024 * 1024;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let words: Vec<_> = args.iter().map(|arg| arg.to_string_lossy()).collect();
    let words: Vec<&str> = words.iter().map(|word| word.as_ref()).collect();

    match words[..] {
        ["-V" | "--version"] => println!("dzyga {}", env!("CARGO_PKG_VERSION")),
        [] | ["-h" | "--help"] => println!("{HELP}"),
        ["run" | "test"] => return wrong_usage("не указан файл"),
        ["run", ..] => return run_with_args(Path::new(&args[1]), &args[2..]),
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
        [test::PROCESS, file] => return in_thread(|| test::process::serve(file.into())),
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

/// Файл с программой.
struct Source {
    /// Имя, как его написали в команде.
    file: String,
    text: String,
}

impl Source {
    fn read(path: &Path) -> Result<Self, ()> {
        let file = path.display().to_string();
        match fs::read_to_string(path) {
            Ok(text) => Ok(Self { file, text }),
            Err(error) => {
                let reason = match error.kind() {
                    ErrorKind::NotFound => "такого файла нет".to_string(),
                    ErrorKind::PermissionDenied => "нет доступа".to_string(),
                    ErrorKind::IsADirectory => "это папка".to_string(),
                    ErrorKind::InvalidData => "это не текст в UTF-8".to_string(),
                    _ => error.to_string(),
                };
                eprintln!("dzyga: не получилось прочитать `{file}`: {reason}");
                Err(())
            }
        }
    }

    fn show(&self, errors: Vec<Error>) {
        for error in errors {
            eprintln!("{}", error.render(&self.file, &self.text));
        }
    }
}

/// Разбирает и проверяет файл. Ошибки и предупреждения печатает, если `loud`.
fn compile(source: &Source, lower: fn(&[Expr]) -> Lowered, loud: bool) -> Result<Program, ()> {
    let show = |errors| {
        if loud {
            source.show(errors);
        }
    };
    let tree = dzyga_syntax::parse(&source.text).map_err(show)?;
    let lowered = lower(&tree);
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
    let source = Source::read(path)?;
    let program = compile(&source, dzyga_ir::lower, true)?;
    let mut out = BufWriter::new(io::stdout().lock());
    let env = Env {
        file: &source.file,
        source: &source.text,
        args,
        input: &mut io::stdin().lock(),
        out: &mut out,
        errors: &mut io::stderr(),
    };
    match dzyga_interp::run(&program, env) {
        Ok(()) => return Ok(0),
        Err(Stop::Exit { code, .. }) => return Ok(code),
        Err(Stop::Panic(error) | Stop::Raised(error)) => source.show(vec![error]),
        Err(Stop::Output(error)) => wrong_output(error),
    }
    Err(())
}
