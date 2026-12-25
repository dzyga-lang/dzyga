//! `debugger`: remembers everything that is visible in its place, and code typed there later is
//! lowered as if it stood in the same place.
//!
//! All variables of a function that has a `debugger` lie in cells: such an input gets the cells
//! themselves, like a lambda, so it sees and changes the same variables as the program.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Def, Expr, Stop};

use super::console::ConsoleVar;
use super::flow::Key;
use super::raises::Note;
use super::{Builder, LocalKind, Owner, Place, ScopeId, is_plain};
use crate::{ClassId, FieldId, InstrKind, ParamId, Program, Ty};

/// What is around a `debugger`.
pub struct Point {
    pub text: Arc<Stop>,
    /// The number of the file.
    pub file_number: usize,
    scope: ScopeId,
    class: Option<ClassId>,
    object: bool,
    is_dynamic: bool,
    /// See `Function::file`.
    file: usize,
    def: Option<Rc<Def>>,
    in_param: bool,
    in_lambda: bool,
    default_of: Option<FieldId>,
    factory: Option<ClassId>,
    /// Names of types that are visible, see `Context::visible`.
    types: Vec<ParamId>,
    /// In the order the `debugger` gives their cells.
    vars: Vec<PointVar>,
    /// Names that are not values: `&block` and `call` in `around`.
    others: Vec<(String, LocalKind)>,
}

struct PointVar {
    name: String,
    key: Key,
    hint: Ty,
    /// Whether it holds `T` here, although its type is `T?`.
    sure: bool,
    loose: bool,
    note: Option<Note>,
}

impl Point {
    pub fn is_in_lambda(&self) -> bool {
        self.in_lambda
    }

    /// Whether this variable was here before the stop.
    pub fn has_var(&self, name: &str) -> bool {
        self.vars.iter().any(|var| var.name == name)
    }

    pub fn owner(&self) -> Owner {
        Owner {
            scope: self.scope,
            class: self.class,
            object: self.object,
        }
    }
}

/// A `debugger` where the program has stopped.
pub struct Stopped {
    pub(super) point: Rc<Point>,
    /// The variables of the program and after them the new ones.
    pub(super) vars: Vec<ConsoleVar>,
}

impl Stopped {
    pub(super) fn new(point: Rc<Point>, program: &Program) -> Self {
        let vars = point.vars.iter().map(|var| {
            let (func, id) = var.key;
            let ty = program.functions[func].vars[id].ty;
            let ty = if var.sure {
                program.types.without_nil(ty)
            } else {
                ty
            };
            ConsoleVar {
                name: var.name.clone(),
                // The code below is already checked with this type.
                hint: if ty.is_known() { ty } else { var.hint },
                ty,
                loose: var.loose,
            }
        });
        let vars = vars.collect();
        Self { point, vars }
    }

    /// What the parser has to know about the place.
    pub fn text(&self) -> &Stop {
        &self.point.text
    }

    /// Names an input is parsed with.
    pub fn names(&self) -> Vec<String> {
        // New names come after everything the program has.
        let (own, new) = self.vars.split_at(self.point.vars.len());
        let own = own.iter().map(|var| &var.name);
        let new = new.iter().map(|var| &var.name);
        own.chain(self.point.others.iter().map(|(name, _)| name))
            .chain(new)
            .cloned()
            .collect()
    }

    /// After an input has run, forgets the new variables it did not get to. `vars` says for each
    /// variable in order whether it has a value.
    pub fn keep(&mut self, vars: &[bool]) {
        let mut kept = vars.iter();
        self.vars.retain(|_| kept.next() == Some(&true));
    }
}

impl<'a> Builder<'a> {
    pub fn debugger(&mut self, stop: &Arc<Stop>, span: Span) {
        if self.cx.in_macro {
            let message = "`debugger` does not work in the code of a macro, it can only be in \
                           `quote`";
            return self.cx.error(span, message);
        }
        let is_input = self.changes.in_console && self.stop.is_none() && self.outer.is_empty();
        if is_input && matches!(self.place, Place::File) {
            let message = "`debugger` stops a function, and here there is nothing to stop: the \
                           console already waits for your code";
            return self.cx.error(span, message);
        }
        if !self.in_tests {
            self.cx.debuggers.push(span);
        }
        let mut cells = Vec::new();
        let mut vars = Vec::new();
        let mut others = Vec::new();
        for name in self.visible_names() {
            let Some((level, kind)) = self.local(&name) else {
                continue;
            };
            let LocalKind::Var { id, hint, .. } = kind else {
                let kind = kind.clone();
                others.push((name, kind));
                continue;
            };
            let (id, hint) = (*id, *hint);
            let key = (self.code(level).id, id);
            cells.push(self.cell(level, id, span));
            vars.push(PointVar {
                name,
                key,
                hint,
                sure: self.is_sure(key),
                loose: self.changes.loose.contains(&key),
                note: self.cx.notes.get(&key).cloned(),
            });
        }
        let point = self.cx.points.len();
        self.cx.points.push(Rc::new(Point {
            text: stop.clone(),
            file_number: self.cx.file(span),
            scope: self.scope,
            class: self.class,
            object: self.object,
            is_dynamic: self.is_dynamic,
            file: self.file,
            def: self.def.map(|def| Rc::new(def.clone())),
            in_param: self.in_param,
            in_lambda: matches!(self.place, Place::Lambda),
            default_of: self.default_of,
            factory: self.factory,
            types: self.cx.visible.clone(),
            vars,
            others,
        }));
        self.emit(InstrKind::Debugger { point, cells }, span);
    }

    /// Names of all variables that code at a `debugger` sees, the closest first.
    pub fn visible_names(&self) -> Vec<String> {
        let codes = std::iter::once(&self.f).chain(self.outer.iter().rev());
        let names = codes.flat_map(|code| code.locals.iter().rev().map(|local| &local.name));
        let mut seen = HashSet::new();
        let names = names.filter(|name| *name != "_" && is_plain(name));
        names
            .filter(|name| seen.insert(name.as_str()))
            .cloned()
            .collect()
    }

    /// The input sees what the `debugger` saw. The cells are already here.
    pub(super) fn stand_at(&mut self, point: &'a Point) {
        self.is_dynamic = point.is_dynamic;
        self.file = point.file;
        self.def = point.def.as_deref();
        self.in_param = point.in_param;
        self.stop = Some(point);
        self.default_of = point.default_of;
        self.factory = point.factory;
        self.cx.visible.clone_from(&point.types);
        for (name, kind) in &point.others {
            self.add_local(name, kind.clone());
        }
        for (id, var) in point.vars.iter().enumerate() {
            if let Some(note) = &var.note {
                self.cx.notes.insert((self.f.id, id), note.clone());
            }
        }
    }

    /// The code below the `debugger` relies on what is known there about its variables.
    pub(super) fn check_stopped(&mut self, point: &Point, vars: &[ConsoleVar], body: &[Expr]) {
        let span = body
            .first()
            .map_or(Span { start: 0, end: 0 }, |one| one.span);
        for (id, var) in point.vars.iter().enumerate() {
            let is_loose = self.changes.loose.contains(&(self.f.id, id));
            if is_loose && !var.loose && matches!(self.f.vars[id].ty, Ty::Optional(_)) {
                let message = format!(
                    "a lambda cannot change `{}` here: the code below does not expect it",
                    var.name
                );
                self.type_error(span, message);
            }
            let (old, new) = (vars[id].ty, self.f.vars[id].ty);
            if old != new && old.is_known() {
                let (old, new) = (self.cx.type_name(old), self.cx.type_name(new));
                let message = format!(
                    "`{}` is `{old}` in the program, here it cannot become `{new}`",
                    var.name
                );
                self.type_error(span, message);
            }
        }
    }
}
