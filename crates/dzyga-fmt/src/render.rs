//! Writes the text again from the tokens.

use std::collections::HashSet;

use dzyga_syntax::{Keyword, Style, Token, TokenKind, lex};

use crate::align::{Cell, Row, align};
use crate::nesting::{self, Nesting, Role};
use crate::spaces::{self, Place};
use crate::strings;

/// Spaces before a comment after code.
const COMMENT_GAP: usize = 2;

/// How bold the formatter is.
#[derive(Clone, Copy, PartialEq)]
pub enum Care {
    Usual,
    /// Spaces are neither added nor removed where there was one or none.
    KeepSpaces,
}

pub fn render(source: &str, style: &Style, locals: &HashSet<usize>, care: Care) -> String {
    let writer = Writer {
        source,
        style,
        locals,
        care,
    };
    writer.file()
}

struct Writer<'a> {
    source: &'a str,
    style: &'a Style,
    /// Where variables are read.
    locals: &'a HashSet<usize>,
    care: Care,
}

impl Writer<'_> {
    fn file(&self) -> String {
        let tokens = lex(self.source).tokens;
        let nesting = nesting::read(&tokens, self.locals, self.style.indent_branches, |token| {
            self.column(token)
        });
        let mut rows: Vec<Row> = Vec::new();
        let mut has_long_string = false;
        for line in &nesting.lines {
            let is_then = |at: &usize| tokens[*at].kind == TokenKind::Keyword(Keyword::Then);
            let then = line.tokens.clone().find(is_then).zip(line.branch_of);
            let last = &tokens[line.tokens.end - 1];
            let mut row = Row {
                cells: self.cells(&tokens, &nesting, line.tokens.clone()),
                is_next: line.blanks == 0 && !has_long_string,
                level: line.level,
                then: then.map(|(at, case)| (at - line.tokens.start, case)),
                has_comment: matches!(last.kind, TokenKind::Comment(_)),
                is_fixed: is_named_by_text(&tokens[line.tokens.clone()]),
            };
            has_long_string = false;
            if nesting.is_clear {
                row.cells[0].gap = line.level * self.style.indent;
            }
            if row.is_fixed {
                for (cell, token) in row
                    .cells
                    .iter_mut()
                    .zip(&tokens[line.tokens.clone()])
                    .skip(1)
                {
                    cell.gap = cell.had;
                    cell.text = self.source[token.span.start..token.span.end].to_string();
                }
            }
            let shift = row.cells[0].gap as isize - row.cells[0].had as isize;
            for cell in row.cells.iter_mut().filter(|cell| cell.text.contains('\n')) {
                cell.text = strings::moved(&cell.text, shift);
                has_long_string = true;
            }
            rows.push(row);
        }
        if self.style.align_columns {
            align(&mut rows);
        }
        let mut text = String::with_capacity(self.source.len());
        for (row, line) in rows.iter().zip(&nesting.lines) {
            if !text.is_empty() {
                text.push_str(&"\n".repeat(line.blanks.min(self.style.max_blank_lines)));
            }
            for cell in &row.cells {
                text.push_str(&" ".repeat(cell.gap));
                text.push_str(&cell.text);
            }
            text.push('\n');
        }
        text
    }

    /// How many characters are before the token in its line.
    fn column(&self, token: &Token) -> usize {
        let before = &self.source[..token.span.start];
        let start = before.rfind('\n').map_or(0, |at| at + 1);
        before[start..].chars().count()
    }

    fn cells(
        &self,
        tokens: &[Token],
        nesting: &Nesting,
        range: std::ops::Range<usize>,
    ) -> Vec<Cell> {
        let mut cells: Vec<Cell> = Vec::with_capacity(range.len());
        let first = range.start;
        let mut end = tokens[first].span.start - self.column(&tokens[first]);
        for at in range {
            let token = &tokens[at];
            let had = self.source[end..token.span.start].chars().count();
            let gap = if at == first {
                had
            } else {
                self.gap(tokens, nesting, at)
            };
            cells.push(Cell {
                text: self.text(token, nesting.quoted[at]),
                gap,
                column: self.column(token),
                had,
            });
            end = token.span.end;
        }
        cells
    }

    /// Spaces between the token and the one before it.
    fn gap(&self, tokens: &[Token], nesting: &Nesting, at: usize) -> usize {
        let (left, right) = (&tokens[at - 1], &tokens[at]);
        if matches!(right.kind, TokenKind::Comment(_)) {
            return COMMENT_GAP;
        }
        let is_near_type = [at - 1, at].map(|at| nesting.roles[at] == Role::BeforeType);
        if self.care == Care::Usual && is_near_type.contains(&true) {
            return 1;
        }
        if self.care == Care::KeepSpaces || nesting.quoted[at] {
            return usize::from(right.space_before);
        }
        let place = |token, at: usize| Place {
            token,
            role: nesting.roles[at],
            text: self.raw(token),
        };
        spaces::between(
            place(left, at - 1),
            place(right, at),
            self.style.hash_spaces,
        )
    }

    fn raw(&self, token: &Token) -> &str {
        &self.source[token.span.start..token.span.end]
    }

    /// The text of the token. Only the code in `#{}` can change.
    fn text(&self, token: &Token, is_quoted: bool) -> String {
        let text = self.raw(token);
        let TokenKind::Str { parts, .. } = &token.kind else {
            return text.to_string();
        };
        if self.care == Care::KeepSpaces || is_quoted {
            return text.to_string();
        }
        strings::with_code(text, token.span.start, parts, |code| self.code(code))
    }

    /// The code in `#{}`. `None` if it takes several lines: then it stays as it is.
    fn code(&self, tokens: &[Token]) -> Option<String> {
        let (first, last) = (tokens.first()?, tokens.last()?);
        if self.source[first.span.start..last.span.end].contains('\n') {
            return None;
        }
        let column = |token: &Token| self.column(token);
        let nesting = nesting::read(tokens, self.locals, self.style.indent_branches, column);
        let mut text = self.text(first, false);
        for at in 1..tokens.len() {
            text.push_str(&" ".repeat(self.gap(tokens, &nesting, at)));
            text.push_str(&self.text(&tokens[at], false));
        }
        Some(text)
    }
}

/// `should have_balance(50)`: the text of the line is the name of the test, also its spaces.
fn is_named_by_text(line: &[Token]) -> bool {
    let is_name = |at: usize| matches!(line.get(at).map(|t| &t.kind), Some(TokenKind::Name(_)));
    is_name(1) && matches!(&line[0].kind, TokenKind::Name(word) if word == "should")
}
