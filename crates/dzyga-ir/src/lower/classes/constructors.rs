//! An own `new`: `def self.new` of a class. `super(...)` in it creates the object.
//!
//! `Admin.new` runs the `new` of `User` too, and it must create an `Admin`. So an own `new` has a
//! hidden first parameter, the seed: `nil`, or the class of the object together with the values of
//! the fields that subclasses add, see `InstrKind::Seed`.

use std::rc::Rc;

use dzyga_syntax::ast::{Arg, BlockArg, ClassKind, Def, Expr, ExprKind, Method};
use dzyga_syntax::{Error, Op, Span};

use super::{ClassInfo, MethodInfo};
use crate::lower::{Builder, Context, Owner, Place, split_bang};
use crate::names::{changes, leaving};
use crate::{Bang, ClassId, FieldId, InstrKind, Ty, VarId};

/// Where the hidden parameter lies.
const SEED: VarId = 0;

/// The arguments of `new` that are not for the own `new` of an ancestor but for the fields below it.
pub struct AddedFields {
    /// With its types: `Box(Int)`.
    id: ClassId,
    class: Rc<ClassInfo>,
    /// The name of the call for errors.
    new: String,
    /// The fields from this number on are added.
    first: FieldId,
    values: Vec<Option<VarId>>,
    /// Set in an own `new`.
    from: Option<VarId>,
    is_wrong: bool,
}

impl AddedFields {
    /// Whether this argument is for a field.
    pub fn takes(&self, arg: &Arg) -> bool {
        let field = arg.name.as_ref();
        let field = field.and_then(|label| self.class.field(&label.name));
        field.is_some_and(|field| field >= self.first)
    }
}

impl ClassInfo {
    /// The own `new` of this class or of the closest ancestor that has one.
    pub(super) fn own_new(&self) -> Option<&MethodInfo> {
        let is_class = self.kind == ClassKind::Class;
        self.class_method("new").filter(|_| is_class)
    }
}

impl Owner {
    /// Whether this is an own `new`: it has a hidden parameter.
    pub fn is_new(&self, cx: &Context, def: &Def) -> bool {
        let class = self.class.map(|id| &cx.classes[id]);
        !self.object
            && def.name == "new"
            && class.is_some_and(|class| {
                class.kind == ClassKind::Class && class.scope == self.scope && class.link.is_none()
            })
    }

    /// How many variables stand before the parameters: `self` or the hidden parameter of `new`.
    pub fn hidden_params(&self, cx: &Context, def: &Def) -> usize {
        usize::from(self.object || self.is_new(cx, def))
    }
}

impl Context {
    /// The first line and the shape of the body.
    pub fn check_own_new(&mut self, id: ClassId, method: &Method) {
        let def = &method.def;
        let block = def.params.iter().find(|param| param.block);
        let rest = def.params.iter().find(|param| param.rest);
        let unsupported = [
            (method.private, "`private def self.new`"),
            (
                self.internal_at(method.span).map(|_| method.span),
                "`internal def self.new`",
            ),
            (
                def.decorators.first().map(|_| method.span),
                "a decorator of `def self.new`",
            ),
            (block.map(|param| param.span), "`&block` in `def self.new`"),
            (rest.map(|param| param.span), "`*rest` in `def self.new`"),
            (
                def.forall.first().map(|_| method.span),
                "`forall` in `def self.new`",
            ),
        ];
        let first = unsupported
            .into_iter()
            .find_map(|(span, what)| Some((span?, what)));
        if let Some((span, what)) = first {
            return self.error(span, format!("not supported yet: {what}"));
        }
        let want = Ty::Class(id);
        let got = self.result_type(self.classes[id].scope, def);
        // A wrong name of a type has its own error.
        if def.result.is_none() || got.is_known() && !self.same(want, got) {
            let want = self.type_name(want);
            let message = format!(
                "`def self.new` gives a new object, so its result type must be `{want}`: \
                 `def self.new(...) : {want}`"
            );
            return self.error(method.span, message);
        }
        if let Err(error) = check_body(method) {
            self.error(error.span, error.message);
        }
    }

    /// Whoever calls `new` of a subclass names both parameters of the own `new` above it and fields
    /// of the subclass.
    pub fn check_added_fields(&mut self, info: &ClassInfo, parent: &ClassInfo) {
        let Some(new) = parent.own_new() else {
            return;
        };
        let names: Vec<_> = new
            .signature
            .params
            .iter()
            .map(|p| p.name.clone())
            .collect();
        let user = self.classes[new.from].name.clone();
        for field in &info.fields[parent.fields.len()..] {
            if names.iter().any(|name| **name == *field.name) {
                let name = &field.name;
                let message = format!(
                    "`{name}` is already a parameter of `{user}.new`, and `{}.new` takes both. \
                     Choose another name for the field",
                    info.name
                );
                self.error(field.written.1, message);
            }
        }
    }
}

/// `super(...)` or `try super(...)`
fn is_super(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Super { .. } => true,
        ExprKind::Try { value, .. } => matches!(value.kind, ExprKind::Super { .. }),
        _ => false,
    }
}

/// After this check it is known that `new` gives the object from its `super` and nothing else.
fn check_body(method: &Method) -> Result<(), Error> {
    let def = &method.def;
    let error = |span, message: String| Err(Error { span, message });
    let conditions = def.contracts.iter().map(|one| one.condition.clone());
    let in_contracts = leaving(&conditions.collect::<Vec<_>>()).supers;
    let found = leaving(&def.body);
    let wrong_place = "`super` must stand right in the body of `new`: `super(...)` or \
                       `name = super(...)`. It cannot be inside `if`, `case`, a loop, a block, a \
                       lambda, `begin` or another expression";
    if let Some(span) = in_contracts.first() {
        return error(*span, wrong_place.into());
    }
    match found.supers[..] {
        [] => {
            let message = "`def self.new` must create the object with `super(...)`";
            return error(method.span, message.into());
        }
        [_] => {}
        [_, second, ..] => {
            let message = "`new` creates one object, there can be only one `super` in it";
            return error(second, message.into());
        }
    }
    if let Some(span) = found.returns.first() {
        let message = "`return` is not allowed in `new`: its result is always the object from \
                       `super`";
        return error(*span, message.into());
    }
    let mut made = None;
    for line in &def.body {
        match &line.kind {
            _ if is_super(line) => made = Some(None),
            ExprKind::Assign {
                target,
                op: Op::Assign,
                value,
                ..
            } if is_super(value) => match &target.kind {
                ExprKind::Name(name) => made = Some(Some((name, target.span))),
                _ => {
                    let message = "the object from `super` needs a new variable";
                    return error(target.span, message.into());
                }
            },
            _ => {}
        }
    }
    let Some(made) = made else {
        return error(found.supers[0], wrong_place.into());
    };
    let last = def.body.last().expect("`super` is in the body");
    let Some((name, place)) = made else {
        if is_super(last) {
            return Ok(());
        }
        let message = "the last line of `new` must be the object. Write `object = super(...)` \
                       above and `object` here";
        return error(last.span, message.into());
    };
    let mut changes = changes(&def.body).into_iter();
    if let Some(change) = changes.find(|one| one.name == *name && one.at != place.start) {
        let span = Span {
            start: change.at,
            end: change.at + name.len(),
        };
        let message = format!("`{name}` is the object that `new` gives, it cannot be replaced");
        return error(span, message);
    }
    let is_object = match &last.kind {
        ExprKind::Local(last) => last == name,
        ExprKind::Assign { value, .. } => is_super(value),
        _ => false,
    };
    if !is_object {
        let message = format!("the last line of `new` must be the object: `{name}`");
        return error(last.span, message);
    }
    Ok(())
}

impl Builder<'_> {
    /// Whether this is the code of an own `new`.
    pub fn in_own_new(&self) -> bool {
        let owner = Owner {
            scope: self.scope,
            class: self.class,
            object: self.object,
        };
        self.def.is_some_and(|def| owner.is_new(self.cx, def))
    }

    /// The hidden parameter for a call of the method from the function around it.
    pub fn seed_here(&self) -> Option<VarId> {
        self.in_own_new().then_some(SEED)
    }

    /// `User.new(...)` when `User` or its ancestor has an own `new`.
    pub fn call_own_new(
        &mut self,
        id: ClassId,
        class: &Rc<ClassInfo>,
        written: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let name = format!("{}.{written}", class.name);
        let is_own = class
            .own_new()
            .is_some_and(|new| new.from == self.cx.types.base(id));
        let (value, bang) = self.run_new((id, class), &name, None, !is_own, args, block, span);
        let value = self.banged(written, bang, value, span);
        self.set_made(value, id);
        // `invariant` is checked here, once: the object is ready only now.
        self.emit(InstrKind::Ready(value), span)
    }

    /// `super(...)` in an own `new`.
    pub fn super_new(
        &mut self,
        class: ClassId,
        args: Option<&[Arg]>,
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let info = self.cx.classes[class].clone();
        let parent = self.cx.above(class).map(|id| self.cx.classes[id].clone());
        let has_new = parent.is_some_and(|parent| parent.own_new().is_some());
        let Some(args) = args else {
            let message = if has_new {
                "`super` in `new` does not pass the parameters by itself, write them: `super(...)`"
            } else {
                "`super` in `new` creates the object and needs the names of its fields: \
                 `super(name: value)`"
            };
            self.cx.error(span, message);
            self.check_rest("super", &[], block);
            return self.emit(InstrKind::Nil, span);
        };
        // A wrong place, `check_body` has told about it.
        if !matches!(self.place, Place::Def(_)) || !self.outer.is_empty() || self.in_param {
            self.check_rest("super", args, block);
            return self.emit(InstrKind::Nil, span);
        }
        if has_new {
            let (value, _) =
                self.run_new((class, &info), "super", Some(SEED), true, args, block, span);
            self.set_made(value, class);
            return value;
        }
        let (values, is_wrong) = self.new_args(&info, "super", args);
        if let Some(block) = block {
            self.method_block("super", Some(block));
            self.no_block("super", block);
        }
        if !is_wrong {
            self.check_missing(&info, "super", 0, &values, span);
        }
        let build = InstrKind::Build {
            class,
            seed: SEED,
            values: given(values),
        };
        self.emit(build, span)
    }

    /// Runs the closest own `new`. `is_added` says whether the object is not of its class.
    #[allow(clippy::too_many_arguments)]
    fn run_new(
        &mut self,
        (id, class): (ClassId, &Rc<ClassInfo>),
        name: &str,
        from: Option<VarId>,
        is_added: bool,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> (VarId, Bang) {
        // In `super` it is the `new` above this class.
        let above = match from {
            Some(_) => {
                let above = self.cx.above(id).expect("there is a parent");
                self.cx.classes[above].clone()
            }
            None => class.clone(),
        };
        let new = above.own_new().expect("this is already checked");
        let signature = self.seen(&new.name, &new.signature);
        let first = self.cx.classes[new.from].fields.len();
        let object = if is_added {
            self.f.added = Some(Box::new(AddedFields {
                id,
                class: class.clone(),
                new: split_bang(name).0.into(),
                first,
                values: vec![None; class.fields.len()],
                from,
                is_wrong: false,
            }));
            None
        } else {
            Some(self.emit(InstrKind::Nil, span))
        };
        self.f.call_place = Ty::Unknown;
        self.f.of_class = Some(id);
        let value = self.call_function(name, &signature, object, args, block, span);
        (value, signature.bang)
    }

    /// The result has the type of the class that was asked for.
    fn set_made(&mut self, value: VarId, class: ClassId) {
        if !self.is_dynamic {
            self.f.vars[value].ty = Ty::Class(class);
        }
    }

    /// Computes the argument for an added field.
    pub fn added_arg(&mut self, added: &mut AddedFields, arg: &Arg) {
        let class = added.class.clone();
        added.is_wrong |= !self.new_arg(&class, &added.new, arg, &mut added.values);
    }

    /// The hidden argument with the added fields.
    pub fn seed(&mut self, added: AddedFields, span: Span) -> VarId {
        if !added.is_wrong {
            self.check_missing(&added.class, &added.new, added.first, &added.values, span);
        }
        let seed = InstrKind::Seed {
            class: added.id,
            from: added.from,
            values: given(added.values),
        };
        self.emit(seed, span)
    }

    /// Whether all the fields from the number `first` on will have values.
    pub fn check_missing(
        &mut self,
        class: &ClassInfo,
        new: &str,
        first: FieldId,
        values: &[Option<VarId>],
        span: Span,
    ) {
        for (field, value) in class.fields.iter().zip(values).skip(first) {
            if value.is_none() && field.default.is_none() {
                let message = format!("missing field `{}` in the call to `{new}`", field.name);
                self.cx.error(span, message);
            }
        }
    }
}

pub fn given(values: Vec<Option<VarId>>) -> Vec<(FieldId, VarId)> {
    let values = values.into_iter().enumerate();
    values
        .filter_map(|(id, value)| Some((id, value?)))
        .collect()
}
