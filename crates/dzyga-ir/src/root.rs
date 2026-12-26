//! `supervisor Root`: what it does when its actors fall. A program that declares none has the
//! default one.

pub use dzyga_syntax::ast::Restart;

use crate::{ClassId, ConstId, FuncId};

#[derive(Clone, Debug, PartialEq)]
pub struct Root {
    pub restart: Restart,
    /// How many times an actor starts again within `seconds`.
    pub limit: usize,
    pub seconds: u64,
    /// `child` and `pool` in the order they are written.
    pub lines: Vec<Line>,
    /// `on_error Billing do |e|`: its own code for the errors of an actor.
    pub handlers: Vec<(ClassId, FuncId)>,
}

impl Default for Root {
    fn default() -> Self {
        Self {
            restart: Restart::One,
            limit: 3,
            seconds: 5,
            lines: Vec::new(),
            handlers: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub class: ClassId,
    /// Set for `pool`, and `child` is a `single actor`.
    pub pool: Option<Pool>,
}

/// `pool Mailer, size: 4`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pool {
    /// Where its actors are, among the constants. No code reads this constant itself, see
    /// `InstrKind::Pool`.
    pub place: ConstId,
    pub size: usize,
}

impl Root {
    /// The number of the line with this actor.
    pub fn line_of(&self, class: ClassId) -> Option<usize> {
        self.lines.iter().position(|line| line.class == class)
    }

    pub fn handler(&self, class: ClassId) -> Option<FuncId> {
        let mut handlers = self.handlers.iter();
        handlers.find(|own| own.0 == class).map(|own| own.1)
    }

    pub fn pool(&self, class: ClassId) -> Option<Pool> {
        self.lines[self.line_of(class)?].pool
    }
}
