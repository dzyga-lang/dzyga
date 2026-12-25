//! The `dzyga console` command: reads code line by line, runs it and prints the answer.

use std::io::{self, BufWriter, IsTerminal, Read, Write};

use dzyga_interp::{Input, Session, Stop, Streams};
use dzyga_ir::Added;
use dzyga_macro::{Env, Expander, Files};
use dzyga_syntax::{Error, Sources, Tree, check_last};

use crate::project::{self, Project};
use crate::{as_warnings, wrong_output};

#[cfg(test)]
mod tests;

/// Opens the console, returns the exit code. Reports a problem itself.
pub fn console() -> Result<u8, ()> {
    let project = match project::current_root() {
        Some(root) => Project::read_all(&root)?,
        None => Project {
            sources: Sources::default(),
            code: 0,
            files: project::current().map_or_else(Files::default, |here| Files::new(&here)),
        },
    };
    let stdin = io::stdin();
    let is_terminal = stdin.is_terminal();
    let out = &mut BufWriter::new(io::stdout().lock());
    talk(
        project,
        &mut stdin.lock(),
        is_terminal,
        out,
        &mut io::stderr(),
    )
}

/// The same, but reads from and writes to where it is told.
fn talk(
    mut project: Project,
    input: &mut dyn Read,
    is_terminal: bool,
    out: &mut dyn Write,
    errors: &mut dyn Write,
) -> Result<u8, ()> {
    let opened = project.open(errors);
    let (trees, macros) = opened.map_err(|found| explain(errors, &project.sources, found))?;
    let opened = dzyga_ir::Console::open(&trees, &project.sources);
    explain(errors, &project.sources, as_warnings(opened.warnings));
    let ir = opened
        .console
        .map_err(|found| explain(errors, &project.sources, found))?;
    let mut input = Input::new(input);
    let streams = Streams {
        sources: &project.sources,
        out,
        errors,
    };
    let started = Session::start(ir.program(), &mut input, streams);
    let session = match started {
        Ok(session) => session,
        Err(stop) => {
            let code = flush(out).and_then(|()| match stop {
                Stop::Exit { code, .. } => Ok(code),
                Stop::Panic(error) | Stop::Raised(error) => {
                    show(errors, &project.sources, vec![error]);
                    Err(())
                }
                Stop::Output(error) => {
                    wrong_output(error);
                    Err(())
                }
            });
            return code;
        }
    };
    let console = Console {
        sources: project.sources,
        files: project.files,
        trees,
        macros,
        ir,
        session,
        number: 1,
        input,
        is_terminal,
        out,
        errors,
    };
    console.talk()
}

/// Unfinished input.
#[derive(Default)]
struct Pending {
    /// Lines, each ends with a line break.
    text: String,
    /// What to show if there is no continuation.
    errors: Vec<Error>,
}

struct Console<'a> {
    /// Files of the project and inputs that have already been run or refused.
    sources: Sources,
    trees: Vec<Tree>,
    /// Files for macros.
    files: Files,
    macros: Expander,
    ir: dzyga_ir::Console,
    session: Session,
    /// Number of the input that is being read now.
    number: usize,
    input: Input<'a>,
    is_terminal: bool,
    out: &'a mut dyn Write,
    errors: &'a mut dyn Write,
}

impl Console<'_> {
    fn talk(mut self) -> Result<u8, ()> {
        let mut pending = Pending::default();
        loop {
            let is_new = pending.text.is_empty();
            if self.is_terminal {
                // `gets` could have seen the end of input here.
                self.input.reopen();
                let sign = if is_new { '>' } else { '*' };
                let prompt = write!(self.out, "dzyga {}{sign} ", self.number);
                prompt.map_err(wrong_output)?;
            }
            // First the person sees everything that is already printed.
            flush(self.out)?;
            let line = self.input.code().map_err(|reason| {
                let _ = writeln!(self.errors, "dzyga: could not read the input: {reason}");
            })?;
            match line {
                None => {
                    if self.is_terminal {
                        // The cursor is still after the prompt.
                        writeln!(self.out).map_err(wrong_output)?;
                    }
                    if is_new {
                        flush(self.out)?;
                        return Ok(0);
                    }
                    let Pending { text, errors } = std::mem::take(&mut pending);
                    self.refuse(text, errors)?;
                }
                Some(Err(problem)) => {
                    pending = Pending::default();
                    self.number += 1;
                    flush(self.out)?;
                    let _ = writeln!(self.errors, "dzyga: {problem}");
                }
                Some(Ok(line)) => {
                    pending.text += &line;
                    pending.text.push('\n');
                    if let Some(code) = self.read(&mut pending)? {
                        return Ok(code);
                    }
                }
            }
        }
    }

    /// Parses what has been read and runs it if it is finished. `Some` if the console ended with
    /// this code.
    fn read(&mut self, pending: &mut Pending) -> Result<Option<u8>, ()> {
        let (start, vars) = (self.sources.next_start(), self.ir.vars());
        let tree = match self.macros.parse_input(&pending.text, start, &vars) {
            Err(broken) if broken.unfinished => {
                pending.errors = broken.errors;
                return Ok(None);
            }
            Err(broken) => {
                let text = std::mem::take(&mut pending.text);
                self.refuse(text, broken.errors)?;
                return Ok(None);
            }
            Ok(tree) => tree,
        };
        let text = std::mem::take(&mut pending.text);
        // Empty lines and comments.
        if tree.body.is_empty() {
            return Ok(None);
        }
        self.name_input(text);
        let old = self.macros.clone();
        let mut env = Env {
            log: self.errors,
            files: &self.files,
        };
        let result = match self
            .macros
            .add_input(&mut self.sources, tree, &vars, &mut env)
        {
            // There are only macros in it.
            Ok(tree) if tree.body.is_empty() => return Ok(None),
            Ok(tree) => {
                self.trees.push(tree);
                match check_last(&self.trees) {
                    Ok(()) => self.run()?,
                    Err(errors) => Err(errors),
                }
            }
            Err(errors) => {
                self.macros = old;
                self.show(errors)?;
                return Ok(None);
            }
        };
        match result {
            Ok(code) => Ok(code),
            Err(errors) => {
                self.trees.pop();
                self.macros = old;
                self.show(errors)?;
                Ok(None)
            }
        }
    }

    /// An input with an error found before running.
    fn refuse(&mut self, text: String, errors: Vec<Error>) -> Result<(), ()> {
        self.name_input(text);
        self.show(errors)
    }

    /// Gives the text of the input a name: from now on errors can point at it.
    fn name_input(&mut self, text: String) {
        self.sources.add(format!("(console {})", self.number), text);
        self.number += 1;
    }

    /// Runs the input, its tree is the last one in `trees`. The inner `Err` is about errors found
    /// before the run.
    fn run(&mut self) -> Result<Result<Option<u8>, Vec<Error>>, ()> {
        let tree = self.trees.last().expect("the tree has just been added");
        let Added { func, warnings } = self.ir.add(tree);
        self.show(as_warnings(warnings))?;
        let func = match func {
            Ok(func) => func,
            Err(errors) => return Ok(Err(errors)),
        };
        let streams = Streams {
            sources: &self.sources,
            out: self.out,
            errors: self.errors,
        };
        let program = self.ir.program();
        let result = self.session.run(program, func, &mut self.input, streams);
        let vars = self.session.keep();
        let session = &self.session;
        self.ir.keep(&vars, |id| session.has_constant(id));
        match result {
            Ok(None) => {}
            Ok(Some(value)) => writeln!(self.out, "=> {value}").map_err(wrong_output)?,
            Err(Stop::Panic(error) | Stop::Raised(error)) => {
                flush(self.out)?;
                show(self.errors, &self.sources, vec![error]);
            }
            Err(Stop::Exit { code, .. }) => {
                flush(self.out)?;
                return Ok(Ok(Some(code)));
            }
            Err(Stop::Output(error)) => {
                wrong_output(error);
                return Err(());
            }
        }
        Ok(Ok(None))
    }

    /// Shows errors found before the run.
    fn show(&mut self, errors: Vec<Error>) -> Result<(), ()> {
        // Both streams may go to the same place, the order there is as in the program.
        flush(self.out)?;
        explain(self.errors, &self.sources, errors);
        Ok(())
    }
}

fn flush(out: &mut dyn Write) -> Result<(), ()> {
    out.flush().map_err(wrong_output)
}

/// The same for errors found before the run.
fn explain(to: &mut dyn Write, sources: &Sources, errors: Vec<Error>) {
    let errors = errors.into_iter().map(|error| sources.explain(error));
    show(to, sources, errors.collect());
}

fn show(to: &mut dyn Write, sources: &Sources, errors: Vec<Error>) {
    for error in errors {
        // The console works the same without this write.
        let _ = writeln!(to, "{}", error.render(sources));
    }
}
