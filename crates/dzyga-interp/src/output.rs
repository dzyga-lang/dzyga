//! The output of the program and the records of `dbg` and `Log`.

use std::io::{self, Write};
use std::rc::Rc;

use crate::debugger::Debugger;
use crate::falls::Clock;
use crate::test::{Example, Sequences};
use crate::value::Object;
use dzyga_syntax::{Sources, Span, without_marks};

pub struct Output<'a> {
    pub out: &'a mut dyn Write,
    pub errors: &'a mut dyn Write,
    /// The files of the program: `dbg` uses them to name the place and the expression.
    pub sources: &'a Sources,
    /// The same and what was typed at a `debugger`.
    pub newer: Option<Rc<Sources>>,
    /// How a macro reads a file: the text or why there is none. A program has no `File` yet.
    pub files: Option<ReadFile<'a>>,
    /// The test that `example.run` belongs to.
    pub example: Option<Example<'a>>,
    /// Only tests have it.
    pub sequences: Option<&'a mut Sequences>,
    /// Who talks when the program stops at a `debugger`.
    pub debugger: Option<&'a mut dyn Debugger>,
    /// When actors fall.
    pub clock: Clock<'a>,
    /// Only the console has it: the actors that fell in this input and will start again after it.
    pub fallen: Option<Vec<Rc<Object>>>,
}

pub type ReadFile<'a> = &'a dyn Fn(&str) -> Result<String, String>;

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
        values: impl Iterator<Item = (&'v str, &'v str)>,
    ) -> io::Result<()> {
        self.out.flush()?;
        let mut line = format!("[{level}] {text}");
        for (name, value) in values {
            line.push_str(&format!(" {name}={value}"));
        }
        self.record(&(line.replace('\n', "\\n") + "\n"));
        Ok(())
    }

    fn record(&mut self, text: &str) {
        // Without this record the program works the same way.
        let _ = self.errors.write_all(text.as_bytes());
        let _ = self.errors.flush();
    }
}
