//! `dzyga build`: turns a program into an executable file.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use dzyga_ir::{Lowered, lower_files};
use dzyga_native::Failure;
use dzyga_syntax::ast::{Class, ContractKind, Def, Expr, ExprKind};
use dzyga_syntax::{Error, Sources, Tree};

use crate::as_warnings;
use crate::project::Project;

/// What the command got: the program and where to put the result.
pub struct Request {
    file: PathBuf,
    output: PathBuf,
    /// `ensures` and `invariant` do not get into the program.
    only_requires: bool,
}

const ONLY_REQUIRES: &str = "--only-requires";

/// Reads arguments after `build`. `Err` is what is wrong with them.
pub fn request(args: &[OsString]) -> Result<Request, String> {
    let mut args = args.iter();
    let mut output = None;
    let mut only_requires = false;
    let file = loop {
        let Some(arg) = args.next() else {
            return Err("no file to build".into());
        };
        if arg == "-o" {
            let Some(path) = args.next() else {
                return Err("no path after `-o`".into());
            };
            output = Some(PathBuf::from(path));
        } else if arg == ONLY_REQUIRES {
            only_requires = true;
        } else if arg.to_string_lossy().starts_with('-') {
            return Err(format!("unknown option `{}`", arg.display()));
        } else {
            break PathBuf::from(arg);
        }
    };
    if let Some(extra) = args.next() {
        if extra == ONLY_REQUIRES {
            return Err(format!("`{ONLY_REQUIRES}` goes before the file name"));
        }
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
    Ok(Request {
        file,
        output,
        only_requires,
    })
}

/// Builds the program and tells about problems itself.
pub fn build(request: &Request) -> Result<u8, ()> {
    let Request {
        file,
        output,
        only_requires,
    } = request;
    let (mut project, main) = Project::read(file)?;
    if let Some(problem) = busy(&project, file, output) {
        eprintln!("dzyga: {problem}");
        return Err(());
    }
    let trees = project.parse(&mut std::io::stderr());
    let mut trees = trees.map_err(|errors| project.show(errors))?;
    let given = project.code().nth(main);
    if let Some(dynamic) = given.and_then(|file| file.dynamic) {
        let first = trees[main].body.first();
        let error = Error {
            span: first.map_or(dynamic, |first| first.span),
            message: "not supported yet: dynamic files".into(),
        };
        project.show(vec![error]);
        return Err(());
    }
    let lowered = lower_files(&trees, main, &project.sources);
    project.show(as_warnings(lowered.warnings));
    let program = lowered.program.map_err(|errors| project.show(errors))?;
    let errors = &lowered.type_errors;
    if !lowered.debuggers.is_empty() {
        let message = "`debugger` works only in `dzyga run` and `dzyga console`, remove it";
        let stops = lowered.debuggers.iter().map(|span| Error {
            span: *span,
            message: message.into(),
        });
        let mut errors: Vec<Error> = errors.iter().cloned().chain(stops).collect();
        errors.sort_by_key(|error| (error.span.start, error.span.end));
        errors.dedup();
        project.show(errors);
        return Err(());
    }
    let (program, unsupported) = if *only_requires {
        let lowered = without_checks(&mut trees, main, &project.sources);
        let program = lowered.program.map_err(|errors| project.show(errors))?;
        (program, lowered.unsupported)
    } else {
        (program, lowered.unsupported)
    };
    match dzyga_native::build(&program, errors, &unsupported, &project.sources, output) {
        Ok(()) => return Ok(0),
        Err(Failure::Program(errors)) => project.show(errors),
        Err(Failure::Build(problem)) => eprintln!("dzyga: {problem}"),
    }
    Err(())
}

/// The same program, but only with `requires`. The whole one is already checked: a mistake in
/// `ensures` is a mistake with the option too.
fn without_checks(trees: &mut [Tree], main: usize, sources: &Sources) -> Lowered {
    for tree in &mut *trees {
        remove_checks(&mut tree.body);
    }
    lower_files(trees, main, sources)
}

/// Removes `ensures` and `invariant` from all declarations that can get into a compiled program.
fn remove_checks(body: &mut [Expr]) {
    let of_def = |def: &mut Def| {
        def.contracts
            .retain(|contract| contract.kind == ContractKind::Requires);
    };
    let of_class = |class: &mut Class| {
        class.invariants.clear();
        for method in &mut class.methods {
            of_def(&mut method.def);
        }
        remove_checks(&mut class.items);
    };
    for expr in body {
        match &mut expr.kind {
            ExprKind::Def(def) => of_def(def),
            ExprKind::Class(class) => of_class(class),
            ExprKind::Extend(extend) => of_class(&mut extend.class),
            ExprKind::Patch(patch) => of_class(&mut patch.class),
            ExprKind::Module(module) => remove_checks(&mut module.body),
            _ => {}
        }
    }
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
