//! The output of the program and the records of `dbg` and `Log`.

use std::io::{self, Write};
use std::rc::Rc;

use crate::debugger::Debugger;
use crate::falls::{Clock, Record};
use crate::futures::Mail;
use crate::json;
use crate::random::Watch;
use crate::renew::{Held, Renewer};
use crate::run::{Reports, Stop};
use crate::rust::Running;
use crate::settings::{HIDDEN, Settings};
use crate::stopping::Living;
use crate::supervisors::Team;
use crate::test::{Example, Sequences};
use crate::timers::Timers;
use crate::value::{Object, Value};
use dzyga_ir::Program;
use dzyga_syntax::{Error, Sources, Span, without_marks};

pub struct Output<'a> {
    pub out: &'a mut dyn Write,
    pub errors: &'a mut dyn Write,
    /// The files of the program: `dbg` uses them to name the place and the expression.
    pub sources: &'a Sources,
    pub settings: &'a Settings,
    /// The same and what was typed at a `debugger`, or the files of the new version.
    pub newer: Option<Rc<Sources>>,
    /// How a macro reads a file: the text or why there is none. A program has no `File` yet.
    pub files: Option<ReadFile<'a>>,
    /// The test that `example.run` belongs to.
    pub example: Option<Example<'a>>,
    /// Only tests have it.
    pub sequences: Option<&'a mut Sequences>,
    /// Who talks when the program stops at a `debugger`.
    pub debugger: Option<&'a mut dyn Debugger>,
    /// Who gives new versions of the program while it runs.
    pub renewer: Option<&'a mut dyn Renewer>,
    /// A new version that cannot be taken yet.
    pub held: Option<Held>,
    /// When actors fall.
    pub clock: Clock<'a>,
    /// Only the console has it: the actors that fell in this input and will start again after it.
    pub fallen: Option<Vec<Rc<Object>>>,
    /// Messages that a part of a test or an input of the console has left after a failure.
    pub mail: Mail,
    /// The same for errors that `on_error` has not got yet.
    pub reports: Reports,
    /// Whom `supervisor Root` looks after.
    pub team: Team,
    pub living: Living,
    pub rust: Running,
    pub timers: Timers,
    /// Only a random test of a contract has it.
    pub watch: Option<Watch>,
    /// This is `dzyga run`: the end of the code is not the end while there are timers.
    pub is_whole: bool,
}

pub type ReadFile<'a> = &'a dyn Fn(&str) -> Result<String, String>;

/// `{"level":"info","text":"paid","values":{"sum":100}}`. `values` are the name, the value and how
/// `dbg` shows it.
fn json_record<'v>(
    settings: &Settings,
    level: &str,
    text: &str,
    values: impl Iterator<Item = (&'v str, &'v Value, &'v str)>,
) -> String {
    let mut line = format!("{{\"level\":\"{level}\",\"text\":");
    json::write_text(text, &mut line);
    let mut separator = ",\"values\":{";
    for (name, value, shown) in values {
        line.push_str(separator);
        separator = ",";
        json::write_text(name, &mut line);
        line.push(':');
        let shown = settings.hide(shown);
        match value {
            Value::Str(text) => json::write_text(&settings.hide(text), &mut line),
            Value::Nil => line.push_str("null"),
            Value::Bool(_) | Value::Int(_) if !shown.contains(HIDDEN) => line.push_str(&shown),
            Value::Float(number) if number.is_finite() && !shown.contains(HIDDEN) => {
                line.push_str(&shown);
            }
            _ => json::write_text(&shown, &mut line),
        }
    }
    line.push_str(if separator == "," { "}}\n" } else { "}\n" });
    line
}

impl Output<'_> {
    pub fn sources(&self) -> &Sources {
        self.newer.as_deref().unwrap_or(self.sources)
    }

    /// Prints the record of the `dbg` at `span`. `expr` is the expression inside it.
    pub fn dbg(&mut self, span: Span, expr: Span, value: &str) -> io::Result<()> {
        // Both streams can go to the same place, the order there is the same as in the program.
        self.out.flush()?;
        let sources = self.sources();
        let (file, code) = (&sources.file(span.start).name, sources.text(expr));
        let (line, col) = sources.line_col(span.start);
        let (code, more) = match code.split_once('\n') {
            Some((first, _)) => (first.trim_end(), " ..."),
            None => (code, ""),
        };
        let code = without_marks(code);
        let text = format!("{file}:{line}:{col}: {code}{more} = {value}\n");
        self.record(&text);
        Ok(())
    }

    /// Prints a record of `Log`. It is always one line.
    pub fn log<'v>(
        &mut self,
        level: &str,
        text: &str,
        values: impl Iterator<Item = (&'v str, &'v Value, &'v str)>,
    ) -> io::Result<()> {
        self.out.flush()?;
        let settings = self.settings;
        let text = settings.hide(text);
        if settings.has_json_log() {
            let line = json_record(settings, level, &text, values);
            self.record(&line);
            return Ok(());
        }
        let mut line = format!("[{level}] {text}");
        for (name, _, shown) in values {
            line.push_str(&format!(" {name}={}", settings.hide(shown)));
        }
        self.record(&(line.replace('\n', "\\n") + "\n"));
        Ok(())
    }

    /// Shows the error that has stopped the program. In JSON it is always a record of the log.
    pub fn show_stop(&mut self, program: &Program, stop: Stop) -> io::Result<Stop> {
        let (Stop::Panic(error) | Stop::Raised(error)) = stop else {
            return Ok(stop);
        };
        self.out.flush()?;
        if self.settings.has_json_log() {
            let at = Record::place(self.sources(), error.span);
            let values = [("error", error.message), ("at", at)];
            let values = values.map(|(name, text)| (name, Value::Str(text.into())));
            let values = values.map(|(name, value)| (name, value.shown(program), value));
            let values = values.iter();
            let values = values.map(|(name, shown, value)| (*name, value, &**shown));
            self.log("error", "program stopped", values)?;
        } else {
            let text = self.without_secrets(error).render(self.sources());
            self.record(&(text + "\n"));
        }
        Ok(Stop::Shown)
    }

    pub fn without_secrets(&self, error: Error) -> Error {
        Error {
            message: self.settings.hide(&error.message).into_owned(),
            ..error
        }
    }

    fn record(&mut self, text: &str) {
        // Without this record the program works the same way.
        let _ = self.errors.write_all(text.as_bytes());
        let _ = self.errors.flush();
    }
}
