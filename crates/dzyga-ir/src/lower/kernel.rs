//! `Kernel.puts "a"`: the full names of built-in functions. The call is the same as without
//! `Kernel.`, but own functions are not looked at. Nothing in a program can be called `Kernel`.

use dzyga_syntax::ast::{Arg, BlockArg, Def, Expr, ExprKind, StrPiece};
use dzyga_syntax::{Keyword, Op, Span};

use super::scopes::path_names;
use super::{BUILTINS, Builder, split_bang};
use crate::names::similar;
use crate::{InstrKind, VarId};

pub const KERNEL: &str = "Kernel";

pub const NOT_A_VALUE: &str = "`Kernel` is not a value, it only has the full names of built-in \
                               functions: `Kernel.puts \"text\"`";

/// The functions that have a full name. The other built-in names are words of the language.
pub const FUNCTIONS: &[&str] = &["puts", "gets", "exit", "loop", "dbg"];

/// A macro runs before the program, so it has nobody to talk to.
const NOT_IN_MACRO: &[&str] = &["puts", "gets", "exit"];

/// Whether this is `Kernel`.
pub fn is_kernel(expr: &Expr) -> bool {
    matches!(path_names(expr).as_deref(), Some([KERNEL] | ["", KERNEL]))
}

fn is_word(name: &str) -> bool {
    BUILTINS.contains(&name)
        || ["assert", "assert_raises", "compile_error"].contains(&name)
        || Keyword::ALL.iter().any(|word| word.text() == name)
}

/// The place of the call if the function starts with a call of its own name.
fn first_call(def: &Def) -> Option<Span> {
    let mut first = def.body.first()?;
    loop {
        first = match &first.kind {
            ExprKind::Try { value, .. } | ExprKind::Return(Some(value)) => value,
            ExprKind::Assign {
                op: Op::Assign,
                value,
                ..
            } => value,
            _ => break,
        };
    }
    let is_same = match &first.kind {
        ExprKind::Name(name) => split_bang(name).0 == def.name,
        ExprKind::Call {
            receiver: None,
            name,
            args,
            ..
        } => split_bang(name).0 == def.name && args.iter().all(|arg| is_simple(&arg.value)),
        _ => false,
    };
    is_same.then_some(first.span)
}

/// Whether the code goes on after this value: nothing in it chooses a way or leaves.
fn is_simple(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Nil
        | ExprKind::Bool(_)
        | ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Symbol(_)
        | ExprKind::Const(_)
        | ExprKind::Path { .. }
        | ExprKind::Local(_)
        | ExprKind::SelfRef => true,
        ExprKind::Name(name) => name != "exit",
        ExprKind::Str(pieces) => pieces.iter().all(|piece| match piece {
            StrPiece::Value(value) => is_simple(value),
            _ => true,
        }),
        ExprKind::Array(items) | ExprKind::Set(items) | ExprKind::Tuple(items) => {
            items.iter().all(is_simple)
        }
        ExprKind::Splat(value) | ExprKind::Unary { value, .. } => is_simple(value),
        ExprKind::Binary { op, left, right } => {
            !matches!(op, Op::Coalesce | Op::AndAnd | Op::OrOr)
                && is_simple(left)
                && is_simple(right)
        }
        ExprKind::Index { target, args } => is_simple(target) && args.iter().all(is_simple),
        ExprKind::Call {
            receiver,
            name,
            args,
            block: None,
            ..
        } => {
            !["exit", "panic"].contains(&name.as_str())
                && receiver.as_deref().is_none_or(is_simple)
                && args.iter().all(|arg| is_simple(&arg.value))
        }
        _ => false,
    }
}

impl Builder<'_> {
    /// `Kernel.puts "a"`
    pub fn kernel(
        &mut self,
        written: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let (name, _) = split_bang(written);
        let problem = if !FUNCTIONS.contains(&name) {
            Some(if is_word(name) {
                format!(
                    "`{name}` is a word of the language, it has no full name: write it without \
                     `Kernel.`"
                )
            } else if let Some(known) = similar(name, FUNCTIONS.iter()) {
                format!("`Kernel` has no function `{name}`, maybe you meant `Kernel.{known}`")
            } else {
                format!(
                    "`Kernel` has no function `{name}`, there are `puts`, `gets`, `exit`, `loop` \
                     and `dbg`"
                )
            })
        } else if self.cx.in_macro && NOT_IN_MACRO.contains(&name) {
            Some(format!(
                "`Kernel.{name}` is not allowed in a macro: its code runs before the program"
            ))
        } else {
            None
        };
        if let Some(message) = problem {
            self.cx.error(span, message);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        // The arguments of the others may have a call without `Kernel.`.
        let around = std::mem::replace(&mut self.f.by_full_name, name == "gets");
        let value = self.builtin_call(written, args, block, span);
        self.f.by_full_name = around;
        value
    }

    /// An own `puts` that calls `puts` before anything else never ends.
    pub fn check_first_call(&mut self, def: &Def) {
        let name = def.name.as_str();
        if !FUNCTIONS.contains(&name) || self.own_field(name).is_some() {
            return;
        }
        if let Some(span) = first_call(def) {
            let message = format!(
                "this `{name}` calls itself and never ends, the built-in one is `Kernel.{name}`"
            );
            self.cx.error(span, message);
        }
    }
}
