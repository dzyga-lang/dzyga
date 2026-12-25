//! `requires` and `ensures`. The condition itself is ordinary code.

use std::collections::HashSet;

use dzyga_ir::{ContractKind, FuncId, InstrKind, Program, contracts};
use dzyga_syntax::Span;

use super::Code;

/// Functions that can blame their caller. They get the place of the call in `%site`, after the
/// other parameters.
pub fn blaming(program: &Program, functions: &[FuncId]) -> HashSet<FuncId> {
    let blames = |id: &FuncId| {
        let blocks = program.functions[*id].blocks.iter();
        let mut instrs = blocks.flat_map(|block| &block.instrs);
        instrs.any(|instr| matches!(instr.kind, InstrKind::Broken(ContractKind::Requires)))
    };
    functions.iter().copied().filter(blames).collect()
}

impl Code<'_, '_> {
    /// Ends the program: the condition of the contract at `span` is false.
    pub fn broken(&mut self, kind: ContractKind, span: Span) {
        self.flush();
        let module = &mut self.module;
        let reason = contracts::broken(module.program, self.id, span, module.sources);
        let reason = module.text(&reason);
        let site = match kind {
            ContractKind::Requires => "ptr %site".into(),
            _ => module.site(span),
        };
        self.line(&format!("call void @dzyga_panic_ready({site}, {reason})"));
    }
}
