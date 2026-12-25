//! `shared Sessions : Table(String, User)`: a `Hash` among the constants. It is not a value, so only
//! the code here reads and changes it, and only copies of data go in and out.

use dzyga_syntax::ast::{Arg, BlockArg, ClassKind, Expr, ExprKind, SharedTable, Type};
use dzyga_syntax::{Op, Span};

use super::scopes::{Named, ScopeId, TAKEN_CONSTANTS};
use super::{Builder, Context, Item, path, split_bang};
use crate::types;
use crate::{ConstId, Constant, InstrKind, Ty, VarId};

/// What a shared table can do besides `[ ]`.
pub const METHODS: [&str; 6] = ["size", "empty?", "key?", "keys", "values", "delete"];

pub const NOT_A_TYPE: &str = "`Table` is only written in the declaration of a shared table: `shared \
                              Sessions : Table(String, User)`. The type of a usual one is `Hash`";

pub fn not_a_value(name: &str) -> String {
    format!(
        "`{name}` is a shared table, not a value. Read it by a key, `{name}[key]`, or take copies: \
         `{name}.keys`, `{name}.values`"
    )
}

pub fn no_assignment(name: &str) -> String {
    format!(
        "`{name}` is a shared table, nothing can be assigned to it. Write by a key: \
         `{name}[key] = value`"
    )
}

impl Context {
    pub fn collect_table<'a>(
        &mut self,
        scope: ScopeId,
        table: &'a SharedTable,
        items: &mut Vec<Item<'a>>,
    ) {
        if TAKEN_CONSTANTS.contains(&table.name.as_str()) {
            let message = format!(
                "`{}` is a built-in type, choose another name for the shared table",
                table.name
            );
            self.error(table.name_span, message);
        }
        self.check_type_name(&table.name, table.name_span, "the shared table");
        let id = self.constants.len();
        self.constants.push(Constant {
            name: self.scopes[scope].full_name(&table.name),
            // It has no place where it gets a value: it is there from the start.
            span: None,
            func: None,
            ty: Ty::Never,
            is_shared: true,
        });
        self.declare(scope, &table.name, Named::Table(id), table.name_span);
        items.push(Item::Table(scope, id, table));
    }

    /// The types can be used only when all classes are known.
    pub fn find_table_types(&mut self, items: &[Item]) {
        // What a table has is checked at run time by these types, so in a dynamic file they must be
        // right too.
        let dynamic = std::mem::take(&mut self.dynamic);
        for item in items {
            let Item::Table(scope, id, table) = item else {
                continue;
            };
            let key = self.table_part(*scope, &table.key);
            let value = self.table_part(*scope, &table.value);
            if let Some(message) = self.table_key_problem(key) {
                self.type_error(table.key.span, message);
            }
            self.constants[*id].ty = self.types.hash(key, value);
        }
        self.dynamic = dynamic;
    }

    fn table_part(&mut self, scope: ScopeId, ty: &Type) -> Ty {
        self.check_type(scope, ty);
        let part = self.written(scope, ty);
        if types::has_lambda(&self.types, part) {
            let message = "not supported yet: a lambda in a shared table";
            self.type_error(ty.span, message.into());
        }
        part
    }
}

impl Builder<'_> {
    /// The table if this is its name.
    pub fn shared_table(&self, expr: &Expr) -> Option<ConstId> {
        match self.named(expr) {
            Some(Named::Table(id)) => Some(id),
            _ => None,
        }
    }

    /// The table itself. It must not get anywhere from the code that asks for it.
    pub fn table_place(&mut self, id: ConstId, span: Span) -> VarId {
        let read = InstrKind::Place(Box::new(InstrKind::Const(id)));
        let table = self.emit(read, span);
        self.f.places.insert(table, span);
        table
    }

    /// The places for a key and a value. The types are always written, so a dynamic file has them
    /// too.
    pub fn table_places(&self, id: ConstId) -> (Ty, Ty) {
        self.pair_place(self.cx.constants[id].ty)
    }

    /// `Sessions[key]`
    pub fn read_table(&mut self, id: ConstId, table: &Expr, args: &[Expr], span: Span) -> VarId {
        let target = self.table_place(id, table.span);
        let place = self.table_places(id).0;
        let place = self.compared_place(place);
        let read = InstrKind::Index {
            target,
            args: args.iter().map(|arg| self.value_as(arg, place)).collect(),
            written: self.indexes(args),
        };
        // Nobody changes what lies in the table, so there is no need for one more copy of a struct.
        let value = self.emit(InstrKind::Place(Box::new(read)), span);
        self.emit(InstrKind::Message(value), span)
    }

    /// `Sessions.name(...)`
    pub fn table_call(
        &mut self,
        id: ConstId,
        table: &Expr,
        (written, args, block): (&str, &[Arg], Option<&BlockArg>),
        hint: Ty,
        span: Span,
    ) -> VarId {
        let (name, _) = split_bang(written);
        if !METHODS.contains(&name) {
            let has = METHODS.map(|name| format!("`{name}`")).join(", ");
            let table = &self.cx.constants[id].name;
            let message = format!(
                "shared table `{table}` has no method `{name}`, it only has {has} and `[]`"
            );
            self.cx.error(span, message);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        let object = self.table_place(id, table.span);
        let value = self.object_call(None, object, (written, args, block), hint, span);
        match name {
            "keys" | "values" => self.emit(InstrKind::Message(value), span),
            // What is removed is not in the table any more.
            _ => value,
        }
    }

    /// `Sessions[key] += x`
    pub fn no_compound(&mut self, table: &Expr, op: Op, place: Span, value: &Expr) -> VarId {
        let (table, op) = (path(table), op.text());
        let message = format!(
            "a shared table has no `{op}`: it is a read and a write, and between them another \
             actor can write its own value. Write them apart: `old = {table}[key]`, then \
             `{table}[key] = ...`"
        );
        self.cx.error(place, message);
        self.value(value)
    }

    /// An error if `changed` is a part of what has just been read from a shared table: that is a
    /// copy, and nobody will see the change. `object` is its value.
    pub fn check_table_copy(&mut self, changed: &Expr, object: VarId, span: Span) {
        let Some((id, table, is_whole)) = self.table_under(changed) else {
            return;
        };
        let known = self.cx.without_nil(self.f.vars[object].ty);
        let ty = if is_whole {
            self.cx.without_nil(self.table_places(id).1)
        } else {
            known
        };
        // An actor is a reference, a call of its method is a message. A dynamic file does not say
        // what lies deeper.
        let class = ty.class().and_then(|id| self.cx.classes.get(id));
        if class.is_some_and(|class| class.kind == ClassKind::Actor) {
            return;
        }
        let message = format!(
            "`{table}[...]` gives a copy, so this change would be lost. Put the copy into a \
             variable, change it there and write it back: `{table}[key] = ...`"
        );
        self.cx.error(span, message);
    }

    /// The table this code reads by a key, and whether the code is only that.
    fn table_under(&self, mut expr: &Expr) -> Option<(ConstId, String, bool)> {
        let mut is_whole = true;
        loop {
            expr = match &expr.kind {
                ExprKind::Index { target, .. } => {
                    if let Some(id) = self.shared_table(target) {
                        return Some((id, path(target), is_whole));
                    }
                    is_whole = false;
                    target
                }
                ExprKind::Call {
                    receiver: Some(receiver),
                    args,
                    block: None,
                    ..
                } if args.is_empty() => {
                    is_whole = false;
                    receiver
                }
                ExprKind::Chain(inner) | ExprKind::Try { value: inner, .. } => inner,
                _ => return None,
            };
        }
    }
}
