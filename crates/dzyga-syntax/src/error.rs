use crate::Span;

/// Строка и столбец этого места, с единицы. Столбец считаем в символах.
pub fn line_col(source: &str, at: usize) -> (usize, usize) {
    let before = &source[..at];
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let line = before.matches('\n').count() + 1;
    (line, before[line_start..].chars().count() + 1)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub span: Span,
    pub message: String,
}

impl Error {
    /// Строка и столбец начала ошибки, с единицы. Столбец считаем в символах.
    pub fn line_col(&self, source: &str) -> (usize, usize) {
        line_col(source, self.span.start)
    }

    /// Сообщение для человека: место, строка из файла и отметка под ошибкой.
    pub fn render(&self, file: &str, source: &str) -> String {
        let (line, col) = self.line_col(source);
        let text = source.lines().nth(line - 1).unwrap_or("");
        let left = text.chars().count().saturating_sub(col - 1).max(1);
        let width = source[self.span.start..self.span.end].chars().count();
        // Табуляцию повторяем, чтобы отметка не съехала.
        let pad: String = text
            .chars()
            .take(col - 1)
            .map(|c| if c == '\t' { '\t' } else { ' ' })
            .collect();
        let mark = "^".repeat(width.clamp(1, left));
        format!("{file}:{line}:{col}: {}\n{text}\n{pad}{mark}", self.message)
    }
}
