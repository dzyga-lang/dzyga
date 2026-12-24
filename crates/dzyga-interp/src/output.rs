//! Вывод программы и записи `dbg`.

use std::io::{self, Write};

use dzyga_syntax::{Sources, Span};

pub struct Output<'a> {
    pub out: &'a mut dyn Write,
    pub errors: &'a mut dyn Write,
    /// Файлы программы: по ним `dbg` называет место и выражение.
    pub sources: &'a Sources,
}

impl Output<'_> {
    /// Печатает запись `dbg`, который стоит на месте `span`. `expr` это выражение внутри него.
    pub fn dbg(&mut self, span: Span, expr: Span, value: &str) -> io::Result<()> {
        // Оба потока могут идти в одно место, порядок там как в программе.
        self.out.flush()?;
        let (file, code) = (&self.sources.file(span.start).name, self.sources.text(expr));
        let (line, col) = self.sources.line_col(span.start);
        let (code, more) = match code.split_once('\n') {
            Some((first, _)) => (first.trim_end(), " ..."),
            None => (code, ""),
        };
        let text = format!("{file}:{line}:{col}: {code}{more} = {value}\n");
        // Без этой записи программа работает так же.
        let _ = self.errors.write_all(text.as_bytes());
        let _ = self.errors.flush();
        Ok(())
    }
}
