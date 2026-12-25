//! Columns that the author has aligned with extra spaces:
//!
//! ```text
//! in 0       then "empty"
//! in 1 | 2   then "few"
//! ```
//!
//! If neighbor lines have something in one column and at least one of them has extra spaces before
//! it, the column stays, and its place is counted again. For `then` the neighbors are all branches of
//! one `case`, also when there are long ones between them. For comments after code they are all lines
//! up to an empty one.

use std::collections::BTreeMap;

/// A token in a line that is being written.
pub struct Cell {
    pub text: String,
    /// How many spaces are before it.
    pub gap: usize,
    /// Where it was in its line.
    pub column: usize,
    /// How many spaces were before it. For the first token of a line it is the indent.
    pub had: usize,
}

pub struct Row {
    pub cells: Vec<Cell>,
    /// Whether the line right above is not empty.
    pub is_next: bool,
    /// How deep the line is.
    pub level: usize,
    /// The number of the cell with `then` and the `case` of this branch.
    pub then: Option<(usize, usize)>,
    /// Whether the last cell is a comment after code.
    pub has_comment: bool,
    /// Whether the spaces are not ours.
    pub is_fixed: bool,
}

/// What can stand in one column.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Kind {
    /// In branches of this `case`.
    Then(usize),
    /// In lines without empty ones between them. Some of them can have no comment.
    Comment,
    /// In neighbor lines of this level. Lines of other levels come to one column by accident, and
    /// another indent would part them.
    Code(usize),
}

impl Row {
    fn kind(&self, cell: usize) -> Kind {
        match self.then {
            Some((then, case)) if then == cell => Kind::Then(case),
            _ if self.has_comment && cell + 1 == self.cells.len() => Kind::Comment,
            _ => Kind::Code(self.level),
        }
    }

    /// Where the token will be with the spaces that it has now.
    fn place(&self, number: usize) -> usize {
        let before = self.cells[..number].iter();
        let width = |cell: &Cell| cell.gap + cell.text.chars().count();
        before.map(width).sum::<usize>() + self.cells[number].gap
    }
}

/// Adds spaces to the gaps, which are the smallest ones before.
pub fn align(rows: &mut [Row]) {
    // The rows that have something of one kind in one column, and the number of its cell.
    let mut columns: BTreeMap<(usize, Kind), Vec<(usize, usize)>> = BTreeMap::new();
    for (number, row) in rows.iter().enumerate().filter(|(_, row)| !row.is_fixed) {
        for (at, cell) in row.cells.iter().enumerate().skip(1) {
            if cell.had > 0 {
                let key = (cell.column, row.kind(at));
                columns.entry(key).or_default().push((number, at));
            }
        }
    }
    // A column depends only on the ones to the left of it.
    for ((_, kind), found) in columns {
        let is_together = |a: &(usize, usize), b: &(usize, usize)| match kind {
            Kind::Then(_) => true,
            Kind::Comment => rows[a.0 + 1..=b.0].iter().all(|row| row.is_next),
            Kind::Code(_) => a.0 + 1 == b.0 && rows[b.0].is_next,
        };
        let groups: Vec<_> = found.chunk_by(is_together).collect();
        for group in groups {
            straighten(rows, group);
        }
    }
}

/// `group` is numbers of rows and of cells in them.
fn straighten(rows: &mut [Row], group: &[(usize, usize)]) {
    let extra = group.iter().map(|(row, cell)| {
        let cell = &rows[*row].cells[*cell];
        // One space is not for a column.
        if cell.had > 1 {
            cell.had.saturating_sub(cell.gap)
        } else {
            0
        }
    });
    let (least, most) = (extra.clone().min(), extra.max());
    if group.len() < 2 || most == Some(0) {
        return;
    }
    let places = group.iter().map(|(row, cell)| rows[*row].place(*cell));
    let places: Vec<usize> = places.collect();
    // The author could leave more space than the longest line needs.
    let right = places.iter().max().copied().unwrap_or(0) + least.unwrap_or(0);
    for ((row, cell), place) in group.iter().zip(places) {
        rows[*row].cells[*cell].gap += right - place;
    }
}
