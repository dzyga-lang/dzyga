use std::process::ExitCode;

const HELP: &str = "\
Dzyga, язык программирования

Использование: dzyga [ОПЦИЯ]

  -V, --version  показать версию
  -h, --help     показать эту справку";

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let args: Vec<_> = args.iter().map(|arg| arg.to_string_lossy()).collect();

    match args.iter().map(|arg| arg.as_ref()).collect::<Vec<_>>()[..] {
        ["-V" | "--version"] => println!("dzyga {}", env!("CARGO_PKG_VERSION")),
        [] | ["-h" | "--help"] => println!("{HELP}"),
        _ => {
            eprintln!("dzyga: не понимаю `{}`\n\n{HELP}", args.join(" "));
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}
