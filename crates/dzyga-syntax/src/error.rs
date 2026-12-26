use crate::parser::timers::plain_names;
use crate::sources::without_marks;
use crate::{Sources, Span, hide_tokens};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub span: Span,
    pub message: String,
}

impl Error {
    /// The message for a person: the place, the line from the file and a mark under the error.
    pub fn render(&self, sources: &Sources) -> String {
        let (span, _) = sources.place(self.span);
        let file = sources.file(span.start);
        let (line, col) = sources.line_col(span.start);
        let text = file.text.lines().nth(line - 1).unwrap_or("");
        let left = text.chars().count().saturating_sub(col - 1).max(1);
        let width = sources.text(span).chars().count();
        // Repeat tabs so that the mark does not shift.
        let pad: String = text
            .chars()
            .take(col - 1)
            .map(|c| if c == '\t' { '\t' } else { ' ' })
            .collect();
        let mark = "^".repeat(width.clamp(1, left));
        let name = &file.name;
        // Other files can have such texts too, but there they are not addresses for `git`.
        let text = if name.rsplit(['/', '\\']).next() == Some("Spinfile") {
            hide_tokens(text)
        } else {
            text.to_string()
        };
        let message = without_marks(&self.message);
        let message = plain_names(&message);
        format!("{name}:{line}:{col}: {message}\n{text}\n{pad}{mark}")
    }
}
