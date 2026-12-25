//! Instructions we cannot compile yet. Each topic has its own file: when the build learns something
//! new, its lines go away from there.

mod arrays;
mod blocks;
mod classes;
mod collections;
mod constants;
mod contracts;
mod enums;
mod errors;
mod library;
mod nil;
mod strings;
mod structs;
mod tests;

use dzyga_ir::{Function, InstrKind, Program, Ty, VarId};

use crate::check::is_unknown;

/// The function where the instruction is.
#[derive(Clone, Copy)]
struct Around<'a> {
    program: &'a Program,
    function: &'a Function,
}

impl Around<'_> {
    fn ty(&self, id: VarId) -> Ty {
        self.function.vars[id].ty
    }

    /// `None` if the type of the value says that somebody has already told about it.
    fn quiet(&self, id: VarId, what: &str) -> Option<String> {
        (!is_unknown(&self.program.types, self.ty(id))).then(|| what.to_string())
    }
}

/// What we cannot compile, or `None`. If the problem is in an operand, the instruction that gave
/// it has already told about it.
pub fn problem(program: &Program, function: &Function, kind: &InstrKind) -> Option<String> {
    if let InstrKind::Place(read) = kind {
        return problem(program, function, read);
    }
    let around = Around { program, function };
    // The first two look at how the method is called, the others at what it is called on.
    let topics = [
        blocks::problem,
        errors::problem,
        nil::problem,
        strings::problem,
        structs::problem,
        arrays::problem,
        collections::problem,
        classes::problem,
        enums::problem,
        constants::problem,
        contracts::problem,
        library::problem,
        tests::problem,
    ];
    topics.iter().find_map(|topic| topic(around, kind))
}
