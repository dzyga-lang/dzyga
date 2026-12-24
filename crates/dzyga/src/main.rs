use std::ffi::OsString;
use std::io::{self, BufWriter, ErrorKind};
use std::path::Path;
use std::process::ExitCode;
use std::{fs, thread};

use dzyga_interp::{Env, Stop};

const HELP: &str = "\
Dzyga, язык программирования

Использование: dzyga run ФАЙЛ.dzg [АРГУМЕНТЫ]
               dzyga [ОПЦИЯ]

  run ФАЙЛ.dzg   запустить программу, аргументы после файла она получит в ARGS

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
        ["run"] => return wrong_usage("не указан файл"),
        ["run", ..] => return run_with_args(Path::new(&args[1]), &args[2..]),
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
    run_in_thread(path, texts)
}

fn run_in_thread(path: &Path, args: Vec<String>) -> ExitCode {
    let result = thread::scope(|scope| {
        thread::Builder::new()
            .stack_size(STACK_SIZE)
            .spawn_scoped(scope, || run(path, args))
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

/// Запускает программу и даёт её код выхода. О проблеме сообщает сам.
fn run(path: &Path, args: Vec<String>) -> Result<u8, ()> {
    let file = path.display().to_string();
    let source = fs::read_to_string(path).map_err(|error| {
        let reason = match error.kind() {
            ErrorKind::NotFound => "такого файла нет".to_string(),
            ErrorKind::PermissionDenied => "нет доступа".to_string(),
            ErrorKind::IsADirectory => "это папка".to_string(),
            ErrorKind::InvalidData => "это не текст в UTF-8".to_string(),
            _ => error.to_string(),
        };
        eprintln!("dzyga: не получилось прочитать `{file}`: {reason}");
    })?;
    let show = |errors: Vec<dzyga_syntax::Error>| {
        for error in errors {
            eprintln!("{}", error.render(&file, &source));
        }
    };

    let tree = dzyga_syntax::parse(&source).map_err(show)?;
    let lowered = dzyga_ir::lower(&tree);
    for mut warning in lowered.warnings {
        warning.message = format!("предупреждение: {}", warning.message);
        eprintln!("{}", warning.render(&file, &source));
    }
    let program = lowered.program.map_err(show)?;

    let mut out = BufWriter::new(io::stdout().lock());
    let env = Env {
        file: &file,
        source: &source,
        args,
        input: &mut io::stdin().lock(),
        out: &mut out,
        errors: &mut io::stderr(),
    };
    match dzyga_interp::run(&program, env) {
        Ok(()) => return Ok(0),
        Err(Stop::Exit { code, .. }) => return Ok(code),
        Err(Stop::Panic(error) | Stop::Raised(error)) => show(vec![error]),
        Err(Stop::Output(error)) => eprintln!("dzyga: не получилось записать вывод: {error}"),
    }
    Err(())
}
