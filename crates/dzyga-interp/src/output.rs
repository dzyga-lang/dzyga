//! Вывод программы и записи `dbg`.

use std::io::{self, Write};

use dzyga_syntax::{Span, line_col};

pub struct Output<'a> {
    pub out: &'a mut dyn Write,
    pub errors: &'a mut dyn Write,
    /// Имя и текст файла: по ним `dbg` называет место и выражение.
    pub file: &'a str,
    pub source: &'a str,
}

impl Output<'_> {
    /// Печатает запись `dbg`, который стоит на месте `span`. `expr` это выражение внутри него.
    pub fn dbg(&mut self, span: Span, expr: Span, value: &str) -> io::Result<()> {
        // Оба потока могут идти в одно место, порядок там как в программе.
        self.out.flush()?;
        let (file, code) = (self.file, &self.source[expr.start..expr.end]);
        let (line, col) = line_col(self.source, span.start);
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
