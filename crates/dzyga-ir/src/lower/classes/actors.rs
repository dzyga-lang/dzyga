//! What only actors have: `spawn` and the methods the language calls itself.

use dzyga_syntax::ast::{ClassKind, Def};
use dzyga_syntax::{Span, plain_name};

use super::{ClassInfo, constructors::given};
use crate::lower::futures::taken;
use crate::lower::{Builder, Context};
use crate::names::is_hook;
use crate::structs::closed_hook;
use crate::{ClassId, InstrKind, VarId};

impl ClassInfo {
    pub fn is_actor(&self) -> bool {
        self.kind == ClassKind::Actor
    }
}

impl Context {
    /// The language calls these methods of an actor, so their first lines are always the same.
    pub fn check_hook(&mut self, def: &Def) {
        if let Some(message) = taken(&def.name) {
            return self.error(def.name_span, message);
        }
        if !is_hook(plain_name(&def.name)) {
            return;
        }
        let name = &def.name;
        if let Some(param) = def.params.first() {
            let message = format!("`{name}` has no parameters: the language calls it itself");
            self.error(param.span, message);
        }
        if let Some(result) = &def.result {
            let message = format!("`{name}` has no result: the language calls it itself");
            self.error(result.span, message);
        }
        if let Some(raised) = def.raises.first() {
            let message = format!(
                "`{name}` cannot have `raises`: an error that nobody catches in it makes the actor \
                 fall"
            );
            self.error(raised.span, message);
        }
    }
}

impl Builder<'_> {
    fn own_actor(&self) -> Option<&ClassInfo> {
        let class = &self.cx.classes[self.class?];
        Some(&**class).filter(|class| class.is_actor())
    }

    pub fn is_hook(&self, def: &Def) -> bool {
        self.object && is_hook(&def.name) && self.own_actor().is_some()
    }

    /// Why this own method cannot be called by its name.
    pub fn closed_hook(&self, name: &str) -> Option<String> {
        let actor = self.own_actor().filter(|_| is_hook(name))?;
        Some(closed_hook(&actor.name, name))
    }

    /// `values` are what `spawn` gives for the fields.
    pub fn spawn(
        &mut self,
        id: ClassId,
        class: &ClassInfo,
        values: Vec<Option<VarId>>,
        wrong_args: bool,
        span: Span,
    ) -> VarId {
        let values = self.sent_all(values, span);
        if !wrong_args {
            let new = format!("{}.{}", class.name, class.maker());
            self.check_missing(class, &new, 0, &values, span);
        }
        let spawn = InstrKind::Spawn {
            class: id,
            values: given(values),
            under_root: std::mem::take(&mut self.f.under_root),
        };
        self.emit(spawn, span)
    }
}
