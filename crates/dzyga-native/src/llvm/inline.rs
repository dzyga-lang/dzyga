//! What is left of calls whose code stands right in this function, see `dzyga_ir::Inline`.

use dzyga_ir::{Inline, Ty, VarId};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_runtime::no_elements;
use dzyga_syntax::Span;

use super::Code;

impl Code<'_, '_> {
    pub fn inline(&mut self, target: VarId, inline: &Inline, span: Span) {
        match inline {
            // The depth of this code counts the call already.
            Inline::Enter => self.check_depth(self.depth(), span),
            Inline::Take(from) if self.arrays.has_header(target) => {
                self.take_array(target, *from);
            }
            Inline::Take(from) => self.move_value(*from, target),
            Inline::Check { name, items, count } => self.check_items(name, *items, *count, span),
            Inline::Apart { args, reason } => {
                let headers = args.map(|arg| self.header(arg));
                self.check_apart(&headers, reason, span);
            }
            Inline::Sort(array) => {
                let items = self.elements(*array);
                let ty = match self.item_ty(*array) {
                    Ty::Float => "float",
                    Ty::Text => "text",
                    _ => "int",
                };
                self.line(&format!("call void @dzyga_sort_{ty}({items})"));
            }
            Inline::Empty(name) => {
                self.no_elements("true", name, span);
            }
            Inline::Last(range) => {
                let range = self.range_args(*range);
                let last = self.value(&format!("call i64 @dzyga_range_last({range})"));
                self.store(target, Ty::Int, &last);
            }
        }
    }

    /// The `EmptyError` of the method `name`.
    pub fn no_elements(&mut self, condition: &str, name: &str, span: Span) {
        let reason = ErrorKind::Empty.title(&no_elements(name));
        let reason = self.module.text(&reason);
        self.panic_if(condition, "dzyga_panic_ready", &reason, span);
    }

    fn check_items(&mut self, name: &str, items: VarId, count: Option<VarId>, span: Span) {
        self.flush();
        let site = self.site_of(span);
        let name = self.module.text(name);
        if let Some(count) = count {
            let count = self.load(count);
            self.line(&format!(
                "call void @dzyga_check_count({site}, {name}, i64 {count})"
            ));
        }
        if self.ty(items) == Ty::Range {
            let range = self.range_args(items);
            self.line(&format!(
                "call void @dzyga_check_items({site}, {name}, {range})"
            ));
        }
    }
}
