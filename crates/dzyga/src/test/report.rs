//! The `dzyga test` report.

use std::io::{self, Write};

use dzyga_ir::{ClassId, Program};
use dzyga_syntax::{Sources, Span};

use super::{Job, Outcome};

pub struct Report<'a> {
    program: &'a Program,
    sources: &'a Sources,
    /// Whether to print the path of a file before its tests.
    with_files: bool,
    /// Start of the file whose path was printed last.
    file: Option<usize>,
    /// Groups whose names are already printed, from the outside in.
    open: Vec<ClassId>,
    totals: &'a mut Totals,
}

/// What stands at the end, about the tests of all programs.
#[derive(Default)]
pub struct Totals {
    /// Titles of failed tests and their failures.
    failed: Vec<(String, Vec<String>)>,
    /// How many tests there were.
    count: usize,
    /// Whether there are functions that could not be checked.
    has_skipped: bool,
}

impl<'a> Report<'a> {
    pub fn new(
        program: &'a Program,
        sources: &'a Sources,
        with_files: bool,
        totals: &'a mut Totals,
    ) -> Self {
        Self {
            program,
            sources,
            with_files,
            file: None,
            open: Vec::new(),
            totals,
        }
    }

    /// The line of a test, above it a new file and new groups, below it its output.
    pub fn add(&mut self, job: &Job, outcome: Outcome, out: &mut dyn Write) -> io::Result<()> {
        if let Job::Check(_, check) = job
            && !check.is_ensured
            && outcome.skipped.is_some()
        {
            return Ok(());
        }
        let (groups, name) = match job {
            Job::Test(_, test) => (&test.groups[..], &test.name),
            Job::Check(_, check) => (&[][..], &check.name),
        };
        // Examples are in the file itself, and other tests can be in its text after macros.
        let file = self.sources.file(job.place(self.sources).start);
        if self.with_files && self.file.replace(file.start) != Some(file.start) {
            writeln!(out, "{}", file.name)?;
        }
        let outside = usize::from(self.with_files);
        // Groups from different files are different classes, even with the same name.
        let same = self.open.iter().zip(groups);
        let same = same.take_while(|(open, group)| open == group).count();
        for (depth, group) in groups.iter().enumerate().skip(same) {
            let name = &self.program.classes[*group].name;
            writeln!(out, "{}{name}", "  ".repeat(outside + depth))?;
        }
        self.open = groups.to_vec();

        let indent = "  ".repeat(outside + groups.len());
        if let Some(reason) = outcome.skipped {
            self.totals.has_skipped = true;
            return writeln!(out, "{indent}- {name}: not checked, {reason}");
        }
        self.totals.count += 1;
        let passed = outcome.failures.is_empty();
        let mark = if passed { '✓' } else { '✗' };
        writeln!(out, "{indent}{mark} {name}")?;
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
            let title = self.title(job);
            self.totals.failed.push((title, outcome.failures));
        }
        Ok(())
    }

    /// The name with the place, and below it the places that brought the test here.
    fn title(&self, job: &Job) -> String {
        let place = |place: Span| {
            let file = &self.sources.file(place.start).name;
            let (line, _) = self.sources.line_col(place.start);
            format!("{file}:{line}")
        };
        match job {
            Job::Test(_, test) => {
                let name = self.program.full_name(test);
                let mut title = format!("{name} ({})", place(test.span));
                for included in test.included.iter().rev() {
                    title.push_str(&format!("\nincluded at {}", place(*included)));
                }
                title
            }
            Job::Check(_, check) => {
                format!("{} ({})", check.name, place(job.place(self.sources)))
            }
        }
    }
}

impl Totals {
    pub fn has_failed(&self) -> bool {
        !self.failed.is_empty()
    }

    /// The section about failed tests and the number of tests.
    pub fn end(&self, out: &mut dyn Write) -> io::Result<()> {
        if self.has_failed() {
            writeln!(out, "\nFailed:")?;
        }
        for (i, (title, failures)) in self.failed.iter().enumerate() {
            writeln!(out, "\n{}. {title}", i + 1)?;
            for failure in failures {
                writeln!(out, "{failure}")?;
            }
        }
        let count = self.count;
        if self.has_failed() {
            writeln!(out, "\nTests: {count}, failed: {}", self.failed.len())?;
        } else if count == 0 {
            let line = if self.has_skipped { "\n" } else { "" };
            writeln!(out, "{line}No tests")?;
        } else {
            writeln!(out, "\nTests: {count}, all passed")?;
        }
        out.flush()
    }
}
