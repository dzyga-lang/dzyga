//! Отчёт `dzyga test`.

use std::io::{self, Write};

use dzyga_ir::{ClassId, Program};
use dzyga_syntax::Sources;

use super::Outcome;

pub struct Report<'a> {
    program: &'a Program,
    sources: &'a Sources,
    /// Печатать ли путь файла перед его тестами.
    with_files: bool,
    /// Начало файла, путь которого напечатан последним.
    file: Option<usize>,
    /// Группы, названия которых уже напечатаны, снаружи внутрь.
    open: Vec<ClassId>,
    /// Номера упавших тестов и их поломки.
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

    /// Строка теста, над ней новый файл и новые группы, под ней его вывод.
    pub fn test(&mut self, id: usize, outcome: Outcome, out: &mut dyn Write) -> io::Result<()> {
        let test = &self.program.tests[id];
        let file = self.sources.file(test.span.start);
        if self.with_files && self.file.replace(file.start) != Some(file.start) {
            writeln!(out, "{}", file.name)?;
        }
        let outside = usize::from(self.with_files);
        // Группы из разных файлов это разные классы, даже с одним названием.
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
            writeln!(out, "{indent}  | ... дальше не показано")?;
        }
        if !passed {
            self.failed.push((id, outcome.failures));
        }
        Ok(())
    }

    /// Раздел об упавших и число тестов, `count` это сколько их было.
    pub fn end(&self, count: usize, out: &mut dyn Write) -> io::Result<()> {
        if self.has_failed() {
            writeln!(out, "\nУпали:")?;
        }
        for (i, (id, failures)) in self.failed.iter().enumerate() {
            let test = &self.program.tests[*id];
            let name = self.program.full_name(test);
            let file = &self.sources.file(test.span.start).name;
            let (line, _) = self.sources.line_col(test.span.start);
            writeln!(out, "\n{}. {name} ({file}:{line})", i + 1)?;
            for failure in failures {
                writeln!(out, "{failure}")?;
            }
        }
        if self.has_failed() {
            writeln!(out, "\nТестов: {count}, упало: {}", self.failed.len())?;
        } else {
            writeln!(out, "\nТестов: {count}, все прошли")?;
        }
        out.flush()
    }
}
