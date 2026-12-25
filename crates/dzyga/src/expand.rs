//! The `dzyga expand` command: shows the code after macros.

use std::io::{self, Write};
use std::path::Path;

use dzyga_macro::{Env, expanded_text};

use crate::project::Project;
use crate::wrong_output;

/// Prints the file with expanded macros. Reports a problem itself.
pub fn expand(path: &Path) -> Result<u8, ()> {
    let (mut project, main) = Project::read(path)?;
    let (_, macros) = project
        .open(&mut io::stderr())
        .map_err(|errors| project.show(errors))?;
    let env = &mut Env {
        // `dbg` has already written everything.
        log: &mut io::sink(),
        files: &project.files,
    };
    let text = expanded_text(&macros, &project.sources, project.code + main, env);
    let text = text.map_err(|errors| project.show(errors))?;
    let out = &mut io::stdout().lock();
    let printed = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    printed.map(|()| 0).map_err(wrong_output)
}
