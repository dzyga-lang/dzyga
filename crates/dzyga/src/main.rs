use std::ffi::OsString;
use std::io::{self, BufWriter, ErrorKind};
use std::path::Path;
use std::process::ExitCode;
use std::{fs, thread};

use dzyga_interp::Stop;

const HELP: &str = "\
Dzyga, язык программирования

Использование: dzyga run ФАЙЛ.dzg
               dzyga [ОПЦИЯ]

  run ФАЙЛ.dzg   запустить программу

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
        ["run", _] => return run_in_thread(Path::new(&args[1])),
        ["run"] => return wrong_usage("не указан файл"),
        ["run", _, ..] => return wrong_usage("`run` запускает один файл"),
        _ => return wrong_usage(&format!("не понимаю `{}`", words.join(" "))),
    }
    ExitCode::SUCCESS
}

fn wrong_usage(problem: &str) -> ExitCode {
    eprintln!("dzyga: {problem}\n\n{HELP}");
    ExitCode::from(2)
}

fn run_in_thread(path: &Path) -> ExitCode {
    let result = thread::scope(|scope| {
        thread::Builder::new()
            .stack_size(STACK_SIZE)
            .spawn_scoped(scope, || run(path))
            .map(|thread| thread.join().unwrap_or(Err(())))
    });
    match result {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(())) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("dzyga: не получилось начать работу: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Запускает программу. О проблеме сообщает сам.
fn run(path: &Path) -> Result<(), ()> {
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
    dzyga_interp::run(&program, &mut out).map_err(|stop| match stop {
        Stop::Panic(error) | Stop::Raised(error) => show(vec![error]),
        Stop::Output(error) => eprintln!("dzyga: не получилось записать вывод: {error}"),
    })
}
