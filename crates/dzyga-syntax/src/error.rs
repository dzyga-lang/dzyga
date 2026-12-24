use crate::{Sources, Span};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub span: Span,
    pub message: String,
}

impl Error {
    /// The message for a person: the place, the line from the file and a mark under the error.
    pub fn render(&self, sources: &Sources) -> String {
        let file = sources.file(self.span.start);
        let (line, col) = sources.line_col(self.span.start);
        let text = file.text.lines().nth(line - 1).unwrap_or("");
        let left = text.chars().count().saturating_sub(col - 1).max(1);
        let width = sources.text(self.span).chars().count();
        // Repeat tabs so that the mark does not shift.
        let pad: String = text
            .chars()
            .take(col - 1)
            .map(|c| if c == '\t' { '\t' } else { ' ' })
            .collect();
        let mark = "^".repeat(width.clamp(1, left));
        let name = &file.name;
        format!("{name}:{line}:{col}: {}\n{text}\n{pad}{mark}", self.message)
    }
}
