//! `Log.info("paid", sum: 100)`. `Log` is not a class: the name only has these methods, and an own
//! declaration with this name hides them.

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Arg, BlockArg, Expr, ExprKind};

use super::scopes::Missing;
use super::{Builder, split_bang};
use crate::{Bang, InstrKind, Level, LogValue, VarId};

const USE: &str = "write it like this: `Log.info(\"text\", name: value)`";

pub const NOT_A_VALUE: &str =
    "`Log` is not a value, call its methods: `Log.debug`, `Log.info`, `Log.warn` or `Log.error`";

impl Builder<'_> {
    /// Whether this is the built-in `Log`.
    pub fn is_log(&self, receiver: &Expr) -> bool {
        matches!(&receiver.kind, ExprKind::Const(name) if name == "Log")
            && matches!(
                self.cx.find_path(self.scope, &["Log"]),
                Err(Missing::Error(_))
            )
    }

    pub fn log(
        &mut self,
        written: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let (name, bang) = split_bang(written);
        let Some(level) = Level::from_name(name) else {
            let message = format!(
                "`Log` has no method `{name}`, there are `debug`, `info`, `warn` and `error`"
            );
            self.cx.error(span, message);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        };
        let full = format!("Log.{name}");
        let mut is_wrong = false;
        if bang && let Err(message) = Bang::Useless.check(&full) {
            self.cx.error(span, message);
            is_wrong = true;
        }
        if args.iter().any(Arg::is_splat) {
            self.no_splats(&full, args);
            self.check_rest(name, &[], block);
            return self.emit(InstrKind::Nil, span);
        }
        let mut texts = Vec::new();
        let mut values = Vec::new();
        for arg in args {
            let value = self.value(&arg.value);
            match &arg.name {
                Some(label) => values.push(LogValue {
                    name: (&*label.name).into(),
                    value,
                    shown: value,
                }),
                None => texts.push(value),
            }
        }
        self.method_block(name, block);
        if let Some(block) = block {
            self.no_block(&full, block);
            is_wrong = true;
        }
        let [text] = texts[..] else {
            if !is_wrong {
                let message = if texts.is_empty() {
                    format!("`{full}` needs a text, {USE}")
                } else {
                    format!("`{full}` takes one text, other values need names, {USE}")
                };
                self.cx.error(span, message);
            }
            return self.emit(InstrKind::Nil, span);
        };
        for one in &mut values {
            one.shown = self.emit(InstrKind::Shown(one.value), span);
        }
        let kind = InstrKind::Log {
            level,
            text,
            values,
        };
        self.emit(kind, span)
    }
}
