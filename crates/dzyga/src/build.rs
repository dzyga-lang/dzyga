//! `dzyga build`: turns a program into an executable file.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use dzyga_ir::lower_files;
use dzyga_native::Failure;
use dzyga_syntax::{Error, Span};

use crate::as_warnings;
use crate::project::Project;

/// What the command got: the program and where to put the result.
pub struct Request {
    file: PathBuf,
    output: PathBuf,
}

/// Reads arguments after `build`. `Err` is what is wrong with them.
pub fn request(args: &[OsString]) -> Result<Request, String> {
    let mut args = args.iter();
    let mut output = None;
    let file = loop {
        let Some(arg) = args.next() else {
            return Err("no file to build".into());
        };
        if arg == "-o" {
            let Some(path) = args.next() else {
                return Err("no path after `-o`".into());
            };
            output = Some(PathBuf::from(path));
        } else if arg.to_string_lossy().starts_with('-') {
            return Err(format!("unknown option `{}`", arg.display()));
        } else {
            break PathBuf::from(arg);
        }
    };
    if let Some(extra) = args.next() {
        let extra = extra.display();
        return Err(format!("`dzyga build` takes one file, `{extra}` is extra"));
    }
    let output = match output {
        Some(output) => output,
        None if file.extension() == Some(OsStr::new("dzg")) => PathBuf::from(
            file.file_stem()
                .expect("a file with an extension has a name"),
        ),
        // The result would take the place of the program itself.
        None => {
            let file = file.display();
            return Err(format!(
                "`{file}` does not end with `.dzg`, write where to put the result: `-o PATH`"
            ));
        }
    };
    Ok(Request { file, output })
}

/// Builds the program and tells about problems itself.
pub fn build(request: &Request) -> Result<u8, ()> {
    let Request { file, output } = request;
    let (project, main) = Project::read(file)?;
    if let Some(problem) = busy(&project, file, output) {
        eprintln!("dzyga: {problem}");
        return Err(());
    }
    let dynamic = dynamic_files(&project);
    if !dynamic.is_empty() {
        project.show(dynamic);
        return Err(());
    }
    let trees = project.parse().map_err(|errors| project.show(errors))?;
    let lowered = lower_files(&trees, main, &project.sources);
    project.show(as_warnings(lowered.warnings));
    let program = lowered.program.map_err(|errors| project.show(errors))?;
    match dzyga_native::build(&program, &lowered.type_errors, &project.sources, output) {
        Ok(()) => return Ok(0),
        Err(Failure::Program(errors)) => project.show(errors),
        Err(Failure::Build(problem)) => eprintln!("dzyga: {problem}"),
    }
    Err(())
}

/// Why the result cannot be at this path.
fn busy(project: &Project, file: &Path, output: &Path) -> Option<String> {
    let shown = output.display();
    if output.is_dir() {
        return Some(format!(
            "cannot put the program at `{shown}`: it is a folder. Write another path: `-o PATH`"
        ));
    }
    let real = fs::canonicalize(output).ok()?;
    let sources = project.sources.files().iter();
    let mut sources = sources.map(|source| Path::new(&source.name)).chain([file]);
    let own = sources.any(|source| fs::canonicalize(source).is_ok_and(|source| source == real));
    own.then(|| format!("cannot put the program at `{shown}`: it is a file with its code"))
}

/// Files that start with `# dynamic`.
fn dynamic_files(project: &Project) -> Vec<Error> {
    let files = project.code().iter().filter_map(|file| {
        let line = file.text.lines().next()?.trim_end();
        (line == "# dynamic").then(|| Error {
            span: Span {
                start: file.start,
                end: file.start + line.len(),
            },
            message: "not supported yet: dynamic files".into(),
        })
    });
    files.collect()
}
