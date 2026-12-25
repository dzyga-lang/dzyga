//! Talks with the person while the program is stopped at a `debugger`.

use std::io::{self, Write};
use std::rc::Rc;

use dzyga_interp::{Debugger, NOT_TEXT, Talk, Typed};
use dzyga_ir::{Added, Console, PointId, Stopped};
use dzyga_macro::{Around, Env, Expander, Files};
use dzyga_syntax::{Error, Sources, Span, Tree, check_last};

use crate::as_warnings;
use crate::console::{Pending, explain, show};
use crate::editor::{Edited, Editor, Keyboard};
use crate::helper::Helper;

/// Lets the program go on.
const CONTINUE: &str = "continue";

/// What the program was made from: inputs are added to it.
pub struct Talker<'a> {
    pub ir: &'a mut Console,
    /// Also after the end of the program: an error can point at an input.
    pub sources: Rc<Sources>,
    pub trees: &'a mut Vec<Tree>,
    pub macros: &'a Expander,
    pub files: &'a Files,
    /// Number of the next input. It goes on in the next stop.
    pub number: &'a mut usize,
    pub is_terminal: bool,
    pub keyboard: &'a mut Keyboard,
    /// An input can call a function that stops too, the last one is the closest.
    pub stopped: Vec<Stopped>,
}

impl Debugger for Talker<'_> {
    fn stop(&mut self, point: PointId, span: Span, talk: Talk) -> io::Result<()> {
        // Both streams can go to the same place, the order there is as in the program.
        talk.out.flush()?;
        let (span, _) = self.sources.place(span);
        let (line, _) = self.sources.line_col(span.start);
        let file = self.sources.file(span.start);
        let text = file.text.lines().nth(line - 1).unwrap_or_default();
        // The program works the same without this write, and so with the others here.
        let _ = writeln!(talk.errors, "{}:{line}: {}", file.name, text.trim());
        self.stopped.push(self.ir.stop(point));
        Ok(())
    }

    fn next(&mut self, talk: Talk) -> io::Result<Option<Typed>> {
        let typed = self.next_input(talk)?;
        if typed.is_none() {
            self.stopped.pop();
        }
        Ok(typed)
    }

    fn answer(&mut self, answer: Result<&str, Error>, vars: &[bool], talk: Talk) -> io::Result<()> {
        talk.out.flush()?;
        self.stopped().keep(vars);
        match answer {
            Ok(value) => {
                let _ = writeln!(talk.errors, "=> {value}");
            }
            Err(error) => show(talk.errors, &self.sources, vec![error]),
        }
        Ok(())
    }
}

impl Talker<'_> {
    /// The next input from the editor.
    fn next_edited(&mut self, talk: Talk, editor: &Editor) -> io::Result<Option<Typed>> {
        let Talk { input, out, errors } = talk;
        loop {
            out.flush()?;
            // Ctrl+D ends only one stop.
            input.reopen();
            let stopped = self.stopped.last_mut().expect("the program is stopped");
            let mut helper = Helper {
                vars: stopped.names(),
                ir: self.ir,
                macros: self.macros,
                stopped: Some(stopped),
                start: self.sources.next_start(),
                command: Some(CONTINUE),
                docs: None,
            };
            let prompt = format!("debug {}> ", self.number);
            let typed = editor.code(&prompt, &mut |question| helper.answer(question));
            input.forget_stop();
            editor.report(errors);
            let text = match typed {
                Ok(Edited::Text(text)) if text.trim() == CONTINUE => return Ok(None),
                Ok(Edited::Text(text)) => text,
                Ok(Edited::Cancelled) => continue,
                Ok(Edited::End) => return Ok(None),
                Ok(Edited::NotText) => {
                    *self.number += 1;
                    let _ = writeln!(errors, "dzyga: {NOT_TEXT}");
                    continue;
                }
                Err(reason) => {
                    let _ = writeln!(errors, "dzyga: could not read the input: {reason}");
                    return Ok(None);
                }
            };
            let mut pending = Pending {
                text: text + "\n",
                errors: Vec::new(),
            };
            let typed = self.read(&mut pending, errors);
            if typed.is_some() {
                out.flush()?;
                return Ok(typed);
            }
            self.refuse(pending, errors);
        }
    }

    /// An input that has not got its end.
    fn refuse(&mut self, pending: Pending, errors: &mut dyn Write) {
        if !pending.text.is_empty() {
            self.name_input(pending.text);
            explain(errors, &self.sources, pending.errors);
        }
    }

    fn next_input(&mut self, talk: Talk) -> io::Result<Option<Typed>> {
        if let Some(editor) = self.keyboard.editor(talk.input, talk.errors) {
            return self.next_edited(talk, &editor);
        }
        let Talk { input, out, errors } = talk;
        let mut pending = Pending::default();
        loop {
            let is_new = pending.text.is_empty();
            if self.is_terminal {
                // Ctrl+D ends only one stop.
                input.reopen();
                let sign = if is_new { '>' } else { '*' };
                let _ = write!(errors, "debug {}{sign} ", self.number);
                let _ = errors.flush();
            }
            match input.code() {
                Err(reason) => {
                    let _ = writeln!(errors, "dzyga: could not read the input: {reason}");
                    return Ok(None);
                }
                Ok(None) => {
                    if self.is_terminal {
                        // The cursor is still after the prompt.
                        let _ = writeln!(errors);
                        input.reopen();
                    }
                    if is_new {
                        return Ok(None);
                    }
                    self.refuse(std::mem::take(&mut pending), errors);
                }
                Ok(Some(Err(problem))) => {
                    pending = Pending::default();
                    *self.number += 1;
                    let _ = writeln!(errors, "dzyga: {problem}");
                }
                Ok(Some(Ok(line))) => {
                    if is_new && line.trim() == CONTINUE {
                        return Ok(None);
                    }
                    pending.text += &line;
                    pending.text.push('\n');
                    let typed = self.read(&mut pending, errors);
                    if typed.is_some() {
                        out.flush()?;
                        return Ok(typed);
                    }
                }
            }
        }
    }

    fn stopped(&mut self) -> &mut Stopped {
        self.stopped.last_mut().expect("the program is stopped")
    }

    fn name_input(&mut self, text: String) {
        let name = format!("(debug {})", self.number);
        Rc::make_mut(&mut self.sources).add(name, text);
        *self.number += 1;
    }

    /// Translates what has been read if it is finished.
    fn read(&mut self, pending: &mut Pending, errors: &mut dyn Write) -> Option<Typed> {
        let start = self.sources.next_start();
        let stopped = self.stopped.last().expect("the program is stopped");
        let names = stopped.names();
        let around = Around {
            vars: &names,
            stop: Some(stopped.text()),
        };
        let read = self.macros.parse_input(&pending.text, start, around);
        let tree = match read {
            Err(broken) if broken.unfinished => {
                pending.errors = broken.errors;
                return None;
            }
            Ok(tree) if tree.body.is_empty() => {
                pending.text.clear();
                return None;
            }
            read => read.map_err(|broken| broken.errors),
        };
        self.name_input(std::mem::take(&mut pending.text));
        let added = tree
            .and_then(|tree| self.expand(tree, &names, errors))
            .and_then(|tree| self.translate(tree, errors));
        match added {
            Ok(typed) => Some(typed),
            Err(found) => {
                explain(errors, &self.sources, found);
                None
            }
        }
    }

    fn expand(
        &mut self,
        tree: Tree,
        names: &[String],
        log: &mut dyn Write,
    ) -> Result<Tree, Vec<Error>> {
        if self.macros.macros().is_empty() {
            return Ok(tree);
        }
        let stopped = self.stopped.last().expect("the program is stopped");
        let around = Around {
            vars: names,
            stop: Some(stopped.text()),
        };
        let env = &mut Env {
            log,
            files: self.files,
        };
        let sources = Rc::make_mut(&mut self.sources);
        let last = sources.files().len() - 1;
        self.macros.expand(sources, last, around, env)
    }

    fn translate(&mut self, tree: Tree, errors: &mut dyn Write) -> Result<Typed, Vec<Error>> {
        self.trees.push(tree);
        let checked = check_last(self.trees);
        let tree = self.trees.pop().expect("it has just been added");
        checked?;
        let stopped = self.stopped.last_mut().expect("the program is stopped");
        let Added { func, warnings } = self.ir.add_stopped(&tree, stopped);
        explain(errors, &self.sources, as_warnings(warnings));
        Ok(Typed {
            func: func?,
            span: tree.body[0].span,
            program: self.ir.program().clone(),
            sources: self.sources.clone(),
        })
    }
}
