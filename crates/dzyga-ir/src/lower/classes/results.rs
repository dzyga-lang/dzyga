//! The result of a method that stands for another one: a method of an heir can have a more precise
//! type than the method of its ancestor. The rule is the same as for `return` in that method.

use std::cell::OnceCell;

use dzyga_syntax::ast::{Def, Expr, ExprKind, Type, TypeParam};
use dzyga_syntax::{Error, Span};

use super::inherit::show_type;
use super::mixins::Include;
use super::{ClassInfo, FieldInfo, MethodInfo};
use crate::generics::{Params, Table, as_ancestor};
use crate::lower::scopes::ScopeId;
use crate::lower::{Builder, Context};
use crate::types::{self, type_name};
use crate::{ClassId, Classes, Ty, VarId};

/// Ancestors and mixins of all types. Classes are described one by one, and the result of a method
/// can be a type whose turn has not come yet.
#[derive(Default)]
pub struct Family {
    parents: Vec<Option<ClassId>>,
    includes: Vec<Vec<Include>>,
    /// Types before this number are from earlier inputs of the console, they are ready.
    first_new: ClassId,
    table: OnceCell<Classes>,
}

impl Family {
    pub fn new(
        parents: Vec<Option<ClassId>>,
        includes: Vec<Vec<Include>>,
        first_new: ClassId,
    ) -> Self {
        Self {
            parents,
            includes,
            first_new,
            table: OnceCell::new(),
        }
    }
}

/// A written type, the body it is written in and `T` from `forall` of its method.
#[derive(Clone, Copy)]
pub struct Written<'a> {
    pub scope: ScopeId,
    pub ty: &'a Type,
    pub forall: &'a [TypeParam],
}

impl<'a> Written<'a> {
    pub fn new(scope: ScopeId, ty: &'a Type) -> Self {
        let forall = &[];
        Self { scope, ty, forall }
    }

    /// `None` if the result type is not written.
    pub fn result(scope: ScopeId, def: &'a Def) -> Option<Self> {
        Some(Self {
            scope,
            ty: def.result.as_ref()?,
            forall: &def.forall,
        })
    }
}

/// `super` in the copy of a mixin that gives a less precise type than the method around it.
pub struct WideSuper {
    /// The name and the body of the method with `super`.
    around: Span,
    message: String,
}

impl Context {
    /// The types of the program, but only with their ancestors and mixins.
    fn family(&self) -> &Classes {
        let family = &self.family;
        family.table.get_or_init(|| {
            let count = family.parents.len();
            let known = self.classes.iter().take(count);
            let mut all: Vec<crate::Class> =
                known.map(|class| class.describe(&self.types)).collect();
            for id in family.first_new..count {
                let mut mixins = Vec::new();
                let mut queue = vec![id];
                while let Some(next) = queue.pop() {
                    for include in &family.includes[next] {
                        if !mixins.contains(&include.mixin) {
                            mixins.push(include.mixin);
                            queue.push(include.mixin);
                        }
                    }
                }
                let mut parent = family.parents[id];
                for mixin in mixins {
                    all.push(crate::Class {
                        parent,
                        mixin: Some(mixin),
                        ..all[mixin].clone()
                    });
                    parent = Some(all.len() - 1);
                }
                all[id].parent = parent;
            }
            Table::new(all, self.types.clone())
        })
    }

    fn family_name(&self, ty: Ty) -> String {
        type_name(self.family(), &self.program_enums(), &self.types, ty)
    }

    fn fits_family(&self, want: Ty, got: Ty) -> bool {
        types::accepts(self.family(), &self.types, want, got)
    }

    /// The type as the class `host` sees it: `T` of its ancestor is what it gives instead.
    fn seen_by(&self, host: ClassId, written: Written, forall: &Params) -> Ty {
        let from = self.scopes[written.scope].class;
        let params = from.map_or(Params::default(), |from| self.classes[from].params.clone());
        let visible = [&params[..], forall].concat();
        let ty = self.written_exactly(written.scope, written.ty, &visible);
        let kin = from.and_then(|from| self.ancestor(host, from));
        match kin.and_then(|kin| self.types.args(Ty::Class(kin))) {
            Some(args) => self.types.replace(ty, &params, &args),
            None => ty,
        }
    }

    /// Both types as `host` sees them. `T` from `forall` is the same one in both.
    fn seen_pair(&self, host: ClassId, want: Written, got: Written) -> (Ty, Ty) {
        let new = |forall: &[TypeParam]| {
            let names = forall.iter().map(|param| param.name.as_str().into());
            self.types.new_params(names)
        };
        let (above, own) = (new(want.forall), new(got.forall));
        // Parameters of the methods have the same types, so usually the names are the same too.
        let pairs = want.forall.iter().enumerate().filter_map(|(i, param)| {
            let mut names = got.forall.iter();
            let same = names.position(|own| own.name == param.name);
            Some((above[i], Ty::Param(*own.get(same.unwrap_or(i))?)))
        });
        let (from, to): (Vec<_>, Vec<_>) = pairs.unzip();
        let want = self.seen_by(host, want, &above);
        let want = self.types.replace(want, &from, &to);
        (want, self.seen_by(host, got, &own))
    }

    /// Whether a value of the type `got` can be returned where `want` is written. `Err` is the end
    /// of the error: the reason, if the types themselves do not show it.
    pub fn check_narrower(&self, host: ClassId, want: Written, got: Written) -> Result<(), String> {
        if self.same_types(got.scope, got.ty, want.scope, want.ty) {
            return Ok(());
        }
        let (want, got) = self.seen_pair(host, want, got);
        // Some type does not exist, so nothing is known about it.
        if self.has_unknown(want) || self.has_unknown(got) {
            return Err(String::new());
        }
        let is_broken = |ty: Ty| {
            let class = self.types.without_nil(ty).class();
            class.is_some_and(|class| self.classes[self.types.base(class)].broken)
        };
        // The parent of this class is wrong, there is an error about it.
        if is_broken(want) || is_broken(got) || self.fits_family(want, got) {
            return Ok(());
        }
        Err(self.why_not(want, got).unwrap_or_default())
    }

    fn has_unknown(&self, ty: Ty) -> bool {
        let mut queue = vec![ty];
        while let Some(ty) = queue.pop() {
            if !ty.is_known() {
                return true;
            }
            queue.extend(self.types.inside(ty));
            queue.extend(self.types.args(ty).iter().flat_map(|args| args.iter()));
            if let Ty::Function(id) | Ty::Future(id) = ty {
                let known = self.types.function_type(id);
                queue.extend(known.params.iter().copied().chain([known.result]));
            }
        }
        false
    }

    fn why_not(&self, want: Ty, got: Ty) -> Option<String> {
        let want = self.types.without_nil(want);
        let base = |ty: Ty| self.types.base_type(ty);
        let got = match (want, got) {
            (Ty::Float, Ty::Int) => return Some(". `Int` does not become `Float` here".into()),
            (Ty::Tuple(want), Ty::Tuple(got)) => {
                let (want, got) = (self.types.parts(want), self.types.parts(got));
                let mut pairs = want.iter().zip(&*got);
                let (want, got) = pairs.find(|(want, got)| !self.fits_family(**want, **got))?;
                return self.why_not(*want, *got);
            }
            (Ty::Array(_), Ty::Array(_))
            | (Ty::Set(_), Ty::Set(_))
            | (Ty::Hash(_), Ty::Hash(_)) => got,
            (Ty::Class(above), Ty::Class(own)) => {
                Ty::Class(as_ancestor(self.family(), own, above)?)
            }
            (Ty::Struct(_), Ty::Struct(_)) | (Ty::Enum(_), Ty::Enum(_))
                if base(want) == base(got) =>
            {
                got
            }
            _ => return None,
        };
        let (want, got) = (self.family_name(want), self.family_name(got));
        Some(format!(
            ". `{got}` does not fit `{want}`: types in parentheses must be the same"
        ))
    }

    /// The error about a field of `owner` that `host` repeats with a more precise type. `None` if
    /// the type is just another one.
    pub fn narrowed_field(
        &self,
        host: ClassId,
        name: &str,
        want: Written,
        got: Written,
        owner: ClassId,
    ) -> Option<String> {
        self.check_narrower(host, want, got).ok()?;
        let (ty, _) = self.seen_pair(host, want, got);
        let (ty, owner) = (self.family_name(ty), &self.classes[owner].name);
        Some(format!(
            "field `{name}` is already declared in `{owner}` as `{ty}`, its type cannot change: \
             methods of `{owner}` can write any `{ty}` into it. To give every class its own type, \
             put `abstract def {name} : {ty}` in a mixin"
        ))
    }

    /// Errors in the code of a copy that come from its `super` are told at the `include`: the text
    /// of the mixin is right, it does not fit this type.
    pub fn blame_supers(&mut self, copy: ClassId, errors: usize, type_errors: usize) {
        let link = self.classes[copy].link.as_ref().expect("it is a copy");
        let span = link.place;
        for WideSuper { around, message } in std::mem::take(&mut self.wide_supers) {
            let mut found = false;
            for (all, first) in [
                (&mut self.errors, errors),
                (&mut self.type_errors, type_errors),
            ] {
                let new = all.split_off(first.min(all.len()));
                let is_inside = |error: &Error| {
                    around.start <= error.span.start && error.span.end <= around.end
                };
                let (own, others): (Vec<Error>, Vec<Error>) = new.into_iter().partition(is_inside);
                found |= !own.is_empty();
                all.extend(others);
            }
            if found {
                // The `include` can be in a dynamic file, but the code of the mixin is not.
                self.type_errors.push(Error { span, message });
            }
        }
    }
}

/// "`Animal` or more precise"
pub fn or_narrower(ty: &Type) -> String {
    format!("`{}` or more precise", show_type(ty))
}

impl Builder<'_> {
    /// Remembers `super` in a mixin if what it gives here does not fit the method around it. `above`
    /// is what `super` calls.
    pub(super) fn note_super(&mut self, def: &Def, info: &ClassInfo, got: Ty, above: &str) {
        if info.link.is_none() || def.result.is_none() {
            return;
        }
        let want = self.cx.result_type(self.scope, def);
        if self.cx.accepts(want, got) {
            return;
        }
        let name = &def.name;
        let (want, got) = (self.cx.type_name(want), self.cx.type_name(got));
        let message = format!(
            "{} cannot be included here: `{name}` in it returns `{want}`, but `super` there is \
             {above} with type `{got}`",
            info.title()
        );
        let end = def.body.last().map_or(def.name_span, |last| last.span).end;
        let start = def.name_span.start;
        let around = Span { start, end };
        self.cx.wide_supers.push(WideSuper { around, message });
    }

    pub(super) fn super_method(&self, method: &MethodInfo) -> String {
        let from = self.cx.classes[method.from].title();
        format!("`{}` of {from}", method.name)
    }

    pub(super) fn super_field(&self, field: &FieldInfo) -> String {
        let owner = self.cx.classes[field.owner].title();
        format!("field `{}` of {owner}", field.name)
    }

    /// The same for `self[0]` and `self << 1`.
    pub fn operator_as_text_sees(&mut self, name: &str, receiver: &Expr, value: VarId) -> VarId {
        match receiver.kind {
            ExprKind::SelfRef => self.as_text_sees(name, value),
            _ => value,
        }
    }

    /// The own method or field `name` in the code of a mixin has the type that the text of the mixin
    /// sees, even if the host has a more precise one: the text has been checked with it.
    pub fn as_text_sees(&mut self, name: &str, value: VarId) -> VarId {
        let link = self.class.and_then(|id| self.cx.classes[id].link.clone());
        let Some(link) = link else {
            return value;
        };
        let mixin = &self.cx.classes[link.mixin];
        let ty = match (mixin.method(name), mixin.field(name)) {
            _ if mixin.library.is_some() => return value,
            (Some(method), _) => {
                let signature = &method.signature;
                if signature.is_dynamic || !signature.forall.is_empty() {
                    return value;
                }
                signature.gives
            }
            (None, Some(field)) if !mixin.is_let(field) => mixin.fields[field].ty,
            _ => return value,
        };
        let got = self.f.vars[value].ty;
        if got != ty && got.is_known() && got != Ty::Dynamic && self.cx.accepts(ty, got) {
            self.f.vars[value].ty = ty;
        }
        value
    }
}
