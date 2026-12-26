//! `on_error do |e, place, actor|`: the only one in the program, and one more for each actor in
//! `supervisor Root`. Their functions have no names for the program, so nobody else can call them.

use std::rc::Rc;

use dzyga_syntax::ast::Def;
use dzyga_syntax::{Error, Span};

use super::scopes::Scope;
use super::{Context, Item, Owner, Signature, Unsupported, lower_def};
use crate::{FuncId, Function, Program};

const WORD: &str = "on_error";

/// `on_error` of the program.
#[derive(Clone, Copy)]
pub struct OnError {
    pub func: FuncId,
    word: Span,
}

impl Context {
    pub fn collect_on_error<'a>(
        &mut self,
        def: &'a Def,
        items: &mut Vec<Item<'a>>,
        next_id: &mut FuncId,
    ) {
        let word = def.name_span;
        let func = self.collect_error_code(def, items, next_id);
        match self.on_error.map(|known| known.word) {
            // A new one in the console replaces it.
            Some(known) if !self.is_old(known) => {
                let message = format!("there can only be one `{WORD}` in a program");
                self.repeated(word, message, known);
            }
            _ => self.on_error = Some(OnError { func, word }),
        }
    }

    pub fn collect_error_code<'a>(
        &mut self,
        def: &'a Def,
        items: &mut Vec<Item<'a>>,
        next_id: &mut FuncId,
    ) -> FuncId {
        let signature = self.signature(def, def.name_span, next_id);
        let func = signature.id;
        self.error_codes.insert(func, Rc::new(signature));
        items.push(Item::OnError(func, def));
        func
    }

    pub fn fill_error_code(&mut self, func: FuncId, def: &Def) {
        let signature: Option<Rc<Signature>> = self.error_codes.remove(&func);
        let mut signature = signature.expect("it has been collected");
        self.fill_signature(Scope::FILE, def, &mut signature);
    }

    /// Any error can come there, so all of them are in the program.
    pub fn want_errors(&self) {
        if self.on_error.is_some() || self.has_handlers() {
            self.want_code_errors();
        }
    }
}

pub fn lower_error_code(cx: &mut Context, def: &Def, functions: &mut Vec<Function>) {
    // A program from `dzyga build` has no errors as values yet.
    cx.unsupported.push(Unsupported {
        func: Program::MAIN,
        error: Error {
            span: def.name_span,
            message: format!("not supported yet: `{WORD}`"),
        },
    });
    lower_def(cx, def, Owner::FILE, functions);
}
