//! What a broken contract says. Here, so that the interpreter and compiled programs say the same.

use dzyga_syntax::{Sources, Span, shown_method, without_marks};

use crate::{FuncId, Program};

/// The name of a function for messages: `Account.open` for `def self.open`.
pub fn shown_name(program: &Program, func: FuncId) -> String {
    shown_method(&program.functions[func].name.replace(".self.", "."))
}

/// The contract as it is written, only the first line of a long one.
pub fn written(span: Span, sources: &Sources) -> String {
    let text = sources.text(span);
    let (text, more) = match text.split_once('\n') {
        Some((first, _)) => (first.trim_end(), " ..."),
        None => (text, ""),
    };
    format!("`{}{more}`", without_marks(text))
}

/// `span` is the broken `invariant` that this function checks.
pub fn broken_invariant(program: &Program, func: FuncId, span: Span, sources: &Sources) -> String {
    let (name, text) = (shown_name(program, func), written(span, sources));
    let class = name.strip_suffix(".invariant").unwrap_or(&name);
    format!("contract of `{class}` is broken: {text}")
}

/// `span` is the broken `requires` or `ensures` of this function.
pub fn broken(program: &Program, func: FuncId, span: Span, sources: &Sources) -> String {
    let (name, text) = (shown_name(program, func), written(span, sources));
    format!("contract of `{name}` is broken: {text}")
}
