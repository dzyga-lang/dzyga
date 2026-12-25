//! The `dzyga config` command: which values the settings get and where these are from.

use std::io::{self, BufWriter, Write};
use std::path::Path;

use dzyga_interp::{Row, Settings, Source, rows};
use dzyga_ir::lower_files;

use crate::project::Project;
use crate::settings::{self, DEVELOPMENT};
use crate::{Show, compile, test, wrong_output};

/// Shows the settings of the program from this file. `asked` is the environment after `--env`.
pub fn config(path: &Path, asked: Option<&str>) -> Result<u8, ()> {
    let (project, main) = Project::read(path)?;
    show(project, Some(main), asked)
}

/// The same for the whole project with this root.
pub fn config_all(root: &Path, asked: Option<&str>) -> Result<u8, ()> {
    show(Project::read_all(root)?, None, asked)
}

fn show(mut project: Project, main: Option<usize>, asked: Option<&str>) -> Result<u8, ()> {
    let (_, program) = match main {
        Some(main) => compile(
            &mut project,
            |project, trees| lower_files(trees, main, &project.sources),
            Show::IfBroken,
        ),
        None => compile(&mut project, test::lower, Show::IfBroken),
    }?;
    let system = settings::system_for(&project, DEVELOPMENT, asked);
    let system = system.map_err(|problem| project.tell(problem))?;
    let mut out = BufWriter::new(io::stdout().lock());
    let environment = &system.environment;
    let printed = print(environment, &rows(&program, &system), &mut out);
    printed.map_err(wrong_output)?;
    Settings::gather(&program, system).map_err(|errors| project.show(errors))?;
    Ok(0)
}

fn print(environment: &str, rows: &[Row], out: &mut dyn Write) -> io::Result<()> {
    writeln!(out, "environment: {environment}")?;
    if rows.is_empty() {
        writeln!(out, "There is no `config` in the program")?;
    }
    for Row {
        name,
        variable,
        value,
    } in rows
    {
        let variable = variable.as_deref().unwrap_or_default();
        let Some((value, source)) = value else {
            writeln!(out, "{name} has no value ({variable})")?;
            continue;
        };
        write!(out, "{name} = {value} ")?;
        match source {
            Source::System => writeln!(out, "({variable} from the system)")?,
            Source::File(file) => writeln!(out, "({variable} from {file})")?,
            Source::On => writeln!(out, "(on :{environment})")?,
            Source::Default if variable.is_empty() => writeln!(out, "(default)")?,
            Source::Default => writeln!(out, "(default, {variable} is not set)")?,
        }
    }
    out.flush()
}
