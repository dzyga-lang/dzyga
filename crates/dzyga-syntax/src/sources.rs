use crate::Span;

/// Тексты всех файлов программы. Они стоят на одной линейке друг за другом, и `Span` это место
/// на ней, а не в файле.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sources {
    files: Vec<SourceFile>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFile {
    /// Имя, которое показываем человеку.
    pub name: String,
    pub text: String,
    /// Где файл начинается на линейке.
    pub start: usize,
}

impl Sources {
    /// Один файл, он стоит с нуля.
    pub fn one(name: impl Into<String>, text: impl Into<String>) -> Self {
        let mut sources = Self::default();
        sources.add(name, text);
        sources
    }

    /// Ставит файл после остальных.
    pub fn add(&mut self, name: impl Into<String>, text: impl Into<String>) {
        let start = self.next_start();
        self.files.push(SourceFile {
            name: name.into(),
            text: text.into(),
            start,
        });
    }

    /// Где начнётся следующий файл.
    pub fn next_start(&self) -> usize {
        // Лишний байт отделяет конец одного файла от начала следующего.
        let last = self.files.last();
        last.map_or(0, |last| last.start + last.text.len() + 1)
    }

    pub fn files(&self) -> &[SourceFile] {
        &self.files
    }

    /// Файл, в котором стоит это место.
    pub fn file(&self, at: usize) -> &SourceFile {
        let after = self.files.partition_point(|file| file.start <= at);
        &self.files[after - 1]
    }

    /// Строка и столбец этого места в его файле, с единицы. Столбец считаем в символах.
    pub fn line_col(&self, at: usize) -> (usize, usize) {
        let file = self.file(at);
        let before = &file.text[..at - file.start];
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let line = before.matches('\n').count() + 1;
        (line, before[line_start..].chars().count() + 1)
    }

    /// Код, который стоит на этом месте.
    pub fn text(&self, span: Span) -> &str {
        let file = self.file(span.start);
        &file.text[span.start - file.start..span.end - file.start]
    }
}
