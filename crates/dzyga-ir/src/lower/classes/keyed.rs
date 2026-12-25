//! An actor with a `key`: `Wallet.at(5)` instead of `spawn`.

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Arg, BlockArg, Class};

use super::{ClassInfo, OwnField};
use crate::lower::{Builder, Context};
use crate::{ClassId, InstrKind, Keyed, Ty, VarId};

/// What is written in the class. Whether it is right, `check_key` says.
pub fn keyed(class: &Class) -> Option<Keyed> {
    let key = class.key.as_ref()?;
    let place = class.fields.iter().position(|field| field.name == key.name);
    Some(Keyed {
        key: place?,
        idle: class.idle_stop.map(|idle| idle.seconds),
    })
}

impl ClassInfo {
    /// The error when somebody starts it in another way.
    pub fn only_by_key(&self) -> String {
        let name = &self.name;
        format!("`{name}` has a `key`, so the language starts it itself: `{name}.at(...)`")
    }
}

impl Context {
    pub fn check_key(&mut self, class: &Class, info: &ClassInfo) {
        let Some(keyed) = info.keyed else {
            if let Some(idle) = class.idle_stop {
                let message = "`idle_stop` is only for an actor with a `key`: `at` starts it again";
                self.error(idle.span, message);
            }
            return;
        };
        let key = &info.fields[keyed.key];
        if let (Some(single), Some(word)) = (class.single, &class.key) {
            let message = format!(
                "`{} actor` cannot have a `key`: there is only one such actor. Write `actor {}`",
                single.word(),
                class.name
            );
            self.error(word.span, message);
        }
        if !matches!(key.ty, Ty::Int | Ty::Text | Ty::Unknown) {
            let message = format!("a `key` is `Int` or `String`, not `{}`", key.written.0);
            self.error(key.written.1, message);
        }
        for (id, field) in class.fields.iter().enumerate() {
            if id == keyed.key || field.default.is_some() {
                continue;
            }
            let message = format!(
                "field `{}` of `{}` needs a default value: `{}.at(...)` gives only the `key`",
                field.name, class.name, class.name
            );
            self.error(field.span, message);
        }
    }
}

impl Builder<'_> {
    /// A method cannot write into the `key`.
    pub fn check_key_write(&mut self, field: &OwnField, span: Span) {
        let class = &self.cx.classes[field.class];
        if class.keyed.is_some_and(|keyed| keyed.key == field.id) {
            let message = format!(
                "`{}` is the `key` of {}, it cannot be changed",
                field.name,
                class.title()
            );
            self.cx.error(span, message);
        }
    }

    /// `Wallet.at(5)`
    pub fn at(
        &mut self,
        id: ClassId,
        class: &ClassInfo,
        written: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let new = format!("{}.at", class.name);
        let keyed = class.keyed.expect("only such an actor has `at`");
        let field = &class.fields[keyed.key];
        let [arg] = args else {
            let message = format!(
                "`{new}` takes one argument, the `key`: `{new}({})`",
                field.name
            );
            self.cx.error(span, message);
            self.check_rest("at", args, block);
            return self.emit(InstrKind::Nil, span);
        };
        if arg.name.is_some() || arg.is_splat() {
            let message = format!("`{new}` takes the `key` itself: `{new}({})`", field.name);
            self.cx.error(arg.value.span, message);
            self.check_rest("at", args, block);
            return self.emit(InstrKind::Nil, span);
        }
        let value = self.value_as(&arg.value, field.ty);
        let what = format!("key `{}`: ", field.name);
        self.expect_in(&what, field.ty, value, arg.value.span);
        if let Some(block) = block {
            self.method_block(&new, Some(block));
            self.no_block(&new, block);
        }
        let mut values = vec![None; class.fields.len()];
        values[keyed.key] = Some(value);
        self.f.under_root = true;
        self.make(id, class, written, (values, false), span)
    }
}
