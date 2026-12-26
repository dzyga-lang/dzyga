//! `requires` and `ensures`. The condition itself is ordinary code.

use std::collections::HashSet;

use dzyga_ir::{ContractKind, FuncId, InstrKind, Program, contracts};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_syntax::Span;

use super::Code;

/// Functions that can blame their caller. They get the place of the call in `%site`, after the
/// other parameters.
pub fn blaming(program: &Program, functions: &[FuncId]) -> HashSet<FuncId> {
    let blames = |id: &FuncId| {
        let function = &program.functions[*id];
        let mut blocks = function.blocks.iter().enumerate();
        blocks.any(|(id, block)| {
            let blames = function.inlined.get(id).and_then(|from| from.blames);
            let mut instrs = block.instrs.iter();
            let is_broken =
                |kind: &InstrKind| matches!(kind, InstrKind::Broken(ContractKind::Requires));
            blames.is_none() && instrs.any(|instr| is_broken(&instr.kind))
        })
    };
    functions.iter().copied().filter(blames).collect()
}

impl Code<'_, '_> {
    /// Ends the program: the condition of the contract at `span` is false.
    pub fn broken(&mut self, kind: ContractKind, span: Span) {
        self.flush();
        let from = self.function.inlined.get(self.place.0);
        let func = from.map_or(self.id, |from| from.func);
        let blames = from.and_then(|from| from.blames);
        let module = &mut self.module;
        let reason = contracts::broken(module.program, func, span, module.sources);
        let (error, site) = match kind {
            ContractKind::Requires if let Some(call) = blames => {
                (ErrorKind::Requires, module.site(call))
            }
            ContractKind::Requires => (ErrorKind::Requires, "ptr %site".into()),
            ContractKind::Ensures => (ErrorKind::Ensures, module.site(span)),
            ContractKind::Invariant => (ErrorKind::Invariant, module.site(span)),
        };
        let reason = module.text(&error.title(&reason));
        self.line(&format!("call void @dzyga_panic_ready({site}, {reason})"));
    }
}
