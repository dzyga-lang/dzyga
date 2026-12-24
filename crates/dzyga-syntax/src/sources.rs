use crate::Span;

/// The texts of all files of the program. They stand on one ruler one after another, and `Span`
/// is a place on it, not in a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sources {
    files: Vec<SourceFile>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFile {
    /// The name that we show to a person.
    pub name: String,
    pub text: String,
    /// Where the file starts on the ruler.
    pub start: usize,
    /// The `# dynamic` line, if the file has it: types in such a file are not checked.
    pub dynamic: Option<Span>,
}

/// The line that makes a file dynamic.
const DYNAMIC: &str = "# dynamic";

/// Where `# dynamic` is: only in the first line, or in the second if the first one starts with
/// `#!`.
fn dynamic_line(text: &str) -> Option<Span> {
    let first = text.split('\n').next().unwrap_or_default();
    let start = if first.starts_with("#!") {
        first.len() + 1
    } else {
        0
    };
    let line = text.get(start..)?.split('\n').next()?;
    (line.trim_end() == DYNAMIC).then_some(Span {
        start,
        end: start + DYNAMIC.len(),
    })
}

impl Sources {
    /// One file, it starts at zero.
    pub fn one(name: impl Into<String>, text: impl Into<String>) -> Self {
        let mut sources = Self::default();
        sources.add(name, text);
        sources
    }

    /// Puts a file after the others.
    pub fn add(&mut self, name: impl Into<String>, text: impl Into<String>) {
        let start = self.next_start();
        let text = text.into();
        let dynamic = dynamic_line(&text).map(|line| Span {
            start: start + line.start,
            end: start + line.end,
        });
        self.files.push(SourceFile {
            name: name.into(),
            text,
            start,
            dynamic,
        });
    }

    /// Where the next file will start.
    pub fn next_start(&self) -> usize {
        // An extra byte separates the end of one file from the start of the next.
        let last = self.files.last();
        last.map_or(0, |last| last.start + last.text.len() + 1)
    }

    pub fn files(&self) -> &[SourceFile] {
        &self.files
    }

    /// The file that contains this place.
    pub fn file(&self, at: usize) -> &SourceFile {
        let after = self.files.partition_point(|file| file.start <= at);
        &self.files[after - 1]
    }

    /// The line and column of this place in its file, from one. The column is counted in
    /// characters.
    pub fn line_col(&self, at: usize) -> (usize, usize) {
        let file = self.file(at);
        let before = &file.text[..at - file.start];
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let line = before.matches('\n').count() + 1;
        (line, before[line_start..].chars().count() + 1)
    }

    /// The code that stands at this place.
    pub fn text(&self, span: Span) -> &str {
        let file = self.file(span.start);
        &file.text[span.start - file.start..span.end - file.start]
    }
}
