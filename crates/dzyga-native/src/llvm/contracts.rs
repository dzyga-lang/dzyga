//! `requires`, `ensures` and `invariant`. The condition itself is ordinary code.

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
        if function.is_bridge {
            return true;
        }
        let mut blocks = function.blocks.iter().enumerate();
        blocks.any(|(id, block)| {
            let blames = function.inlined.get(id).and_then(|from| from.blames);
            let mut instrs = block.instrs.iter();
            let is_broken = |kind: &InstrKind| {
                use ContractKind::{Invariant, Requires};
                matches!(kind, InstrKind::Broken(Requires | Invariant))
            };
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
        if kind == ContractKind::Invariant {
            return self.broken_invariant(func, span, blames);
        }
        let module = &mut self.module;
        let reason = contracts::broken(module.program, func, span, module.sources);
        let (error, site) = match kind {
            ContractKind::Requires if let Some(call) = blames => {
                (ErrorKind::Requires, module.site(call))
            }
            ContractKind::Requires => (ErrorKind::Requires, "ptr %site".into()),
            ContractKind::Ensures | ContractKind::Invariant => {
                (ErrorKind::Ensures, module.site(span))
            }
        };
        let reason = module.text(&error.title(&reason));
        self.line(&format!("call void @dzyga_panic_ready({site}, {reason})"));
    }

    /// `%site` is the one who is to blame, or it says after which method this is. If the check of a
    /// struct of one value is right in the code of the caller, the place is `blames`.
    fn broken_invariant(&mut self, func: FuncId, span: Span, blames: Option<Span>) {
        let module = &mut self.module;
        let site = blames.map_or("ptr %site".into(), |call| module.site(call));
        let name = contracts::shown_name(module.program, func);
        let class = name.strip_suffix(".invariant").unwrap_or(&name);
        let class = module.text(class);
        let text = contracts::written(span, module.sources);
        let (own, text) = (module.site(span), module.text(&text));
        self.line(&format!(
            "call void @dzyga_panic_invariant({site}, {own}, {class}, {text})"
        ));
    }
}
