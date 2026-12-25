//! In a debug build the compiler stops if it does not know the type of a value in an ordinary file:
//! such a value would go past all checks.

use super::Context;
use crate::{Function, Program, Ty};

impl Context {
    /// `first` is the number of the first of these functions.
    pub fn no_unknown_types(&self, functions: &[Function], first: usize) {
        if !self.errors.is_empty() || !self.type_errors.is_empty() || !self.circles.is_empty() {
            // After an error the type is not known, and it has already been told.
            return;
        }
        for (id, function) in functions.iter().enumerate() {
            let id = first + id;
            let never_runs = self.dead_blocks.contains(&id);
            if function.is_dynamic || never_runs || Program::is_builtin(id) {
                continue;
            }
            for instr in function.blocks.iter().flat_map(|block| &block.instrs) {
                let ty = function.vars[instr.target].ty;
                let is_known = self.types.walk(ty, &mut |ty| ty != Ty::Unknown);
                assert!(
                    is_known || self.is_dynamic(instr.span),
                    "the type of {:?} in `{}` is not known, {:?}",
                    instr.kind,
                    function.name,
                    instr.span
                );
            }
        }
    }
}
