//! The `dzyga console` command: reads code line by line, runs it and prints the answer.

use std::collections::HashMap;
use std::io::{self, BufWriter, IsTerminal, Read, Write};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use dzyga_interp::{Input, NOT_TEXT, Session, Settings, Stop, Streams};
use dzyga_ir::Added;
use dzyga_macro::{Around, Env, Expander, Files};
use dzyga_syntax::docs::Comment;
use dzyga_syntax::{Error, Sources, Span, Tree, check_last};
use signal_hook::{consts::SIGINT, flag};

use crate::debugger::Talker;
use crate::docs::{Docs, Inputs};
use crate::editor::{self, Edited, Editor, Keyboard};
use crate::helper::Helper;
use crate::project::{self, Project};
use crate::rust;
use crate::settings::{self, Problem};
use crate::{as_warnings, wrong_output};

#[cfg(test)]
mod tests;

/// The exit code when Ctrl+C closes the console, the same as in a shell.
const CLOSED: i32 = 130;

/// Opens the console, returns the exit code. Reports a problem itself.
pub fn console() -> Result<u8, ()> {
    let project = match project::current_root() {
        Some(root) => Project::read_all(&root)?,
        None => Project {
            sources: Sources::default(),
            code: 0,
            files: project::current().map_or_else(Files::default, |here| Files::new(&here)),
            folder: project::current(),
            spins: Vec::new(),
            crates: Vec::new(),
            unknown: Vec::new(),
        },
    };
    let stdin = io::stdin();
    let is_terminal = stdin.is_terminal();
    let out = &mut BufWriter::new(io::stdout().lock());
    let keyboard = Keyboard::new(editor::is_possible(), false);
    let input = &mut stdin.lock();
    talk_with(
        keyboard,
        project,
        input,
        is_terminal,
        out,
        &mut io::stderr(),
    )
}

/// The same without the editor, but reads from and writes to where it is told.
#[cfg(test)]
fn talk(
    project: Project,
    input: &mut dyn Read,
    is_terminal: bool,
    out: &mut dyn Write,
    errors: &mut dyn Write,
) -> Result<u8, ()> {
    let keyboard = Keyboard::default();
    talk_with(keyboard, project, input, is_terminal, out, errors)
}

fn talk_with(
    mut keyboard: Keyboard,
    mut project: Project,
    input: &mut dyn Read,
    is_terminal: bool,
    out: &mut dyn Write,
    errors: &mut dyn Write,
) -> Result<u8, ()> {
    let opened = project.open(errors);
    let (mut trees, macros) = opened.map_err(|found| explain(errors, &project.sources, found))?;
    let opened = dzyga_ir::Console::open(&trees, &project.sources);
    explain(errors, &project.sources, as_warnings(opened.warnings));
    let mut ir = opened
        .console
        .map_err(|found| explain(errors, &project.sources, found))?;
    let mut input = Input::new(input);
    let mut debug_number = 1;
    let program = ir.program().clone();
    let settings = settings::gather(&project, &program, settings::DEVELOPMENT);
    let settings = settings.map_err(|problem| match problem {
        Problem::Lines(lines) => lines.iter().for_each(|line| {
            let _ = writeln!(errors, "{line}");
        }),
        Problem::Settings(found) => explain(errors, &project.sources, found),
    })?;
    let settings = settings.with_rust(rust::start(&project, &program, false)?);
    let mut talker = ir.can_stop().then(|| Talker {
        ir: &mut ir,
        sources: Rc::new(project.sources.clone()),
        trees: &mut trees,
        macros: &macros,
        files: &project.files,
        number: &mut debug_number,
        is_terminal,
        keyboard: &mut keyboard,
        stopped: Vec::new(),
    });
    let streams = Streams {
        sources: &project.sources,
        settings: &settings,
        out,
        errors,
        debugger: talker.as_mut().map(|talker| talker as _),
    };
    let started = Session::start(&program, &mut input, streams);
    if let Some(talker) = talker {
        project.sources = Rc::unwrap_or_clone(talker.sources);
    }
    drop(program);
    let session = match started {
        Ok(session) => session,
        Err(stop) => {
            let code = flush(out).and_then(|()| match stop {
                Stop::Exit { code, .. } => Ok(code),
                Stop::Panic(error) | Stop::Raised(error) => {
                    show(errors, &project.sources, vec![error]);
                    Err(())
                }
                Stop::Shown => Err(()),
                Stop::Output(error) => {
                    wrong_output(error);
                    Err(())
                }
            });
            return code;
        }
    };
    let console = Console {
        first_input: project.sources.next_start(),
        comment: String::new(),
        comments: HashMap::new(),
        sources: project.sources,
        files: project.files,
        trees,
        macros,
        ir,
        session,
        settings,
        number: 1,
        debug_number,
        input,
        is_terminal,
        keyboard,
        out,
        errors,
    };
    console.start()
}

/// Unfinished input.
#[derive(Default)]
pub struct Pending {
    /// Lines, each ends with a line break.
    pub text: String,
    /// What to show if there is no continuation.
    pub errors: Vec<Error>,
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
    settings: Settings,
    /// Where the first input starts.
    first_input: usize,
    /// Lines of a comment right before the input that is being read.
    comment: String,
    /// Comments before inputs, by the start of the input.
    comments: HashMap<usize, Comment>,
    /// Number of the input that is being read now.
    number: usize,
    /// The same for inputs at a `debugger`.
    debug_number: usize,
    input: Input<'a>,
    is_terminal: bool,
    keyboard: Keyboard,
    out: &'a mut dyn Write,
    errors: &'a mut dyn Write,
}

impl Console<'_> {
    fn start(mut self) -> Result<u8, ()> {
        let Some(editor) = self.keyboard.editor(&mut self.input, self.errors) else {
            let code = self.talk()?;
            return self.stop(code);
        };
        // Until now Ctrl+C has closed the console.
        self.input.stop_with(stop_on_ctrl_c());
        let code = self.edit(&editor)?;
        self.stop(code)
    }

    /// Stops the actors, the console ends with this code.
    fn stop(mut self, code: u8) -> Result<u8, ()> {
        let program = self.ir.program().clone();
        let streams = Streams {
            sources: &self.sources,
            settings: &self.settings,
            out: self.out,
            errors: self.errors,
            debugger: None,
        };
        let result = self.session.stop(&program, &mut self.input, streams);
        flush(self.out)?;
        match result {
            Ok(()) => Ok(code),
            Err(Stop::Exit { code, .. }) => Ok(code),
            Err(Stop::Panic(error) | Stop::Raised(error)) => {
                show(self.errors, &self.sources, vec![error]);
                Err(())
            }
            Err(Stop::Shown) => Err(()),
            Err(Stop::Output(error)) => {
                wrong_output(error);
                Err(())
            }
        }
    }

    /// Reads inputs from the editor. Prompts and what is typed go to the terminal, even if the
    /// output goes to a file.
    fn edit(&mut self, editor: &Editor) -> Result<u8, ()> {
        loop {
            // `gets` could have seen the end of input here.
            self.input.reopen();
            // First the person sees everything that is already printed.
            flush(self.out)?;
            let typed = self.typed(editor);
            self.input.forget_stop();
            editor.report(self.errors);
            let typed = typed.map_err(|reason| {
                let _ = writeln!(self.errors, "dzyga: could not read the input: {reason}");
            })?;
            match typed {
                Edited::End => return Ok(0),
                Edited::Cancelled => {}
                Edited::NotText => {
                    self.number += 1;
                    let _ = writeln!(self.errors, "dzyga: {NOT_TEXT}");
                }
                Edited::Text(text) => {
                    let mut pending = Pending {
                        text: text + "\n",
                        errors: Vec::new(),
                    };
                    if let Some(code) = self.read(&mut pending)? {
                        return Ok(code);
                    }
                    if !pending.text.is_empty() {
                        self.refuse(pending.text, pending.errors)?;
                    }
                }
            }
        }
    }

    fn typed(&mut self, editor: &Editor) -> Result<Edited, String> {
        let vars = self.ir.vars();
        let inputs = Inputs {
            start: self.first_input,
            comments: &self.comments,
        };
        let docs = || {
            let docs = Docs::new(&self.sources, &self.trees, &self.macros, Some(inputs));
            (!docs.has_own_doc()).then(|| docs.names())
        };
        let mut helper = Helper {
            ir: &mut self.ir,
            macros: &self.macros,
            vars,
            stopped: None,
            start: self.sources.next_start(),
            command: None,
            docs: Some(&docs),
        };
        let prompt = format!("dzyga {}> ", self.number);
        editor.code(&prompt, &mut |question| helper.answer(question))
    }

    fn talk(&mut self) -> Result<u8, ()> {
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
        if let Some((at, name)) = doc_command(&pending.text)
            && !vars.iter().any(|var| var == "doc")
            && !self.docs().has_own_doc()
        {
            let name = name.to_string();
            self.comment.clear();
            self.name_input(std::mem::take(&mut pending.text));
            self.show_doc(&name, start + at)?;
            return Ok(None);
        }
        let around = Around {
            vars: &vars,
            stop: None,
        };
        let tree = match self.macros.parse_input(&pending.text, start, around) {
            Err(broken) if broken.unfinished => {
                pending.errors = broken.errors;
                return Ok(None);
            }
            Err(broken) => {
                let text = std::mem::take(&mut pending.text);
                self.comment.clear();
                self.refuse(text, broken.errors)?;
                return Ok(None);
            }
            Ok(tree) => tree,
        };
        let text = std::mem::take(&mut pending.text);
        if tree.body.is_empty() {
            if text.trim().is_empty() {
                self.comment.clear();
            } else {
                self.comment += &text;
            }
            return Ok(None);
        }
        let mut comment = std::mem::take(&mut self.comment);
        if !comment.is_empty() {
            let end = comment.len();
            comment += &text;
            let comment = Comment::above(&Sources::one("", comment), end);
            self.comments
                .extend(comment.map(|comment| (start, comment)));
        }
        self.name_input(text);
        let old = self.macros.clone();
        let mut env = Env {
            log: self.errors,
            files: &self.files,
        };
        let result = match self
            .macros
            .add_input(&mut self.sources, tree, around, &mut env)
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

    fn docs(&self) -> Docs<'_> {
        let inputs = Inputs {
            start: self.first_input,
            comments: &self.comments,
        };
        Docs::new(&self.sources, &self.trees, &self.macros, Some(inputs))
    }

    /// Shows the description of a name. `start` is where the name is.
    fn show_doc(&mut self, name: &str, start: usize) -> Result<(), ()> {
        match self.docs().describe(name) {
            Ok(text) => write!(self.out, "{text}").map_err(wrong_output),
            Err(message) => {
                let end = start + name.len();
                let span = Span { start, end };
                self.show(vec![Error { span, message }])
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
        self.ir.know_macros(&self.sources.macros);
        let Added { func, warnings } = self.ir.add(tree);
        self.show(as_warnings(warnings))?;
        let func = match func {
            Ok(func) => func,
            Err(errors) => return Ok(Err(errors)),
        };
        let program = self.ir.program().clone();
        let mut talker = self.ir.can_stop().then(|| Talker {
            ir: &mut self.ir,
            sources: Rc::new(self.sources.clone()),
            trees: &mut self.trees,
            macros: &self.macros,
            files: &self.files,
            number: &mut self.debug_number,
            is_terminal: self.is_terminal,
            keyboard: &mut self.keyboard,
            stopped: Vec::new(),
        });
        let streams = Streams {
            sources: &self.sources,
            settings: &self.settings,
            out: self.out,
            errors: self.errors,
            debugger: talker.as_mut().map(|talker| talker as _),
        };
        let result = self.session.run(&program, func, &mut self.input, streams);
        if let Some(talker) = talker {
            self.sources = Rc::unwrap_or_clone(talker.sources);
        }
        drop(program);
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
            Err(Stop::Shown) => {}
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

/// The flag that Ctrl+C sets while an input is running. If nobody has looked at it, the next Ctrl+C
/// closes the console.
fn stop_on_ctrl_c() -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    // The first one must see the flag as it was before this Ctrl+C.
    let closes = flag::register_conditional_shutdown(SIGINT, CLOSED, stop.clone());
    // If the system has refused, Ctrl+C closes the console as before.
    if closes.is_ok() {
        let _ = flag::register(SIGINT, stop.clone());
    }
    stop
}

/// The name in `doc Account.deposit` and where it is. Nothing else can be in the input.
pub fn doc_command(text: &str) -> Option<(usize, &str)> {
    let rest = text.trim_start().strip_prefix("doc")?;
    let name = rest.trim();
    let is_name = rest.starts_with([' ', '\t'])
        && name.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && !name.contains(|c: char| c.is_whitespace() || "()'\"#,".contains(c));
    is_name.then(|| (text.len() - rest.trim_start().len(), name))
}

fn flush(out: &mut dyn Write) -> Result<(), ()> {
    out.flush().map_err(wrong_output)
}

/// The same for errors found before the run.
pub fn explain(to: &mut dyn Write, sources: &Sources, errors: Vec<Error>) {
    show(to, sources, sources.explain_all(errors));
}

pub fn show(to: &mut dyn Write, sources: &Sources, errors: Vec<Error>) {
    for error in errors {
        // The console works the same without this write.
        let _ = writeln!(to, "{}", error.render(sources));
    }
}
