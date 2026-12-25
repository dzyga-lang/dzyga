//! The `dzyga test` report.

use std::io::{self, Write};

use dzyga_ir::{ClassId, Program};
use dzyga_syntax::Sources;

use super::Outcome;

pub struct Report<'a> {
    program: &'a Program,
    sources: &'a Sources,
    /// Whether to print the path of a file before its tests.
    with_files: bool,
    /// Start of the file whose path was printed last.
    file: Option<usize>,
    /// Groups whose names are already printed, from the outside in.
    open: Vec<ClassId>,
    /// Numbers of failed tests and their failures.
    failed: Vec<(usize, Vec<String>)>,
}

impl<'a> Report<'a> {
    pub fn new(program: &'a Program, sources: &'a Sources, with_files: bool) -> Self {
        Self {
            program,
            sources,
            with_files,
            file: None,
            open: Vec::new(),
            failed: Vec::new(),
        }
    }

    pub fn has_failed(&self) -> bool {
        !self.failed.is_empty()
    }

    /// The line of a test, above it a new file and new groups, below it its output.
    pub fn test(&mut self, id: usize, outcome: Outcome, out: &mut dyn Write) -> io::Result<()> {
        let test = &self.program.tests[id];
        // Examples are in the file itself, and other tests can be in its text after macros.
        let (place, _) = self.sources.place(test.place());
        let file = self.sources.file(place.start);
        if self.with_files && self.file.replace(file.start) != Some(file.start) {
            writeln!(out, "{}", file.name)?;
        }
        let outside = usize::from(self.with_files);
        // Groups from different files are different classes, even with the same name.
        let same = self.open.iter().zip(&test.groups);
        let same = same.take_while(|(open, group)| open == group).count();
        for (depth, group) in test.groups.iter().enumerate().skip(same) {
            let name = &self.program.classes[*group].name;
            writeln!(out, "{}{name}", "  ".repeat(outside + depth))?;
        }
        self.open.clone_from(&test.groups);

        let indent = "  ".repeat(outside + test.groups.len());
        let passed = outcome.failures.is_empty();
        let mark = if passed { '✓' } else { '✗' };
        writeln!(out, "{indent}{mark} {}", test.name)?;
        let output = String::from_utf8_lossy(&outcome.output);
        let output = output.strip_suffix('\n').unwrap_or(&output);
        if !outcome.output.is_empty() {
            for line in output.split('\n') {
                writeln!(out, "{indent}  | {line}")?;
            }
        }
        if outcome.cut {
            writeln!(out, "{indent}  | ... the rest is not shown")?;
        }
        if !passed {
            self.failed.push((id, outcome.failures));
        }
        Ok(())
    }

    /// The section about failed tests and the number of tests, `count` is how many there were.
    pub fn end(&self, count: usize, out: &mut dyn Write) -> io::Result<()> {
        if self.has_failed() {
            writeln!(out, "\nFailed:")?;
        }
        for (i, (id, failures)) in self.failed.iter().enumerate() {
            let test = &self.program.tests[*id];
            let name = self.program.full_name(test);
            let file = &self.sources.file(test.span.start).name;
            let (line, _) = self.sources.line_col(test.span.start);
            writeln!(out, "\n{}. {name} ({file}:{line})", i + 1)?;
            for place in test.included.iter().rev() {
                let file = &self.sources.file(place.start).name;
                let (line, _) = self.sources.line_col(place.start);
                writeln!(out, "included at {file}:{line}")?;
            }
            for failure in failures {
                writeln!(out, "{failure}")?;
            }
        }
        if self.has_failed() {
            writeln!(out, "\nTests: {count}, failed: {}", self.failed.len())?;
        } else {
            writeln!(out, "\nTests: {count}, all passed")?;
        }
        out.flush()
    }
}
