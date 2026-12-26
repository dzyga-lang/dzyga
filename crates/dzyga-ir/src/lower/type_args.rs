//! `def load(type : Type(T)) forall T` and `load(User)`: a parameter that takes a type. It is not a
//! value: it can only be passed on.

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Arg, Def, Expr, ExprKind, Param, Type, TypeKind};

use super::{Builder, Context, LocalKind};
use crate::{ClassId, InstrKind, ParamId, Ty, VarId};

const TYPE: &str = "Type";

pub const NO_TYPE_HERE: &str = "`Type(T)` can only be the whole type of a parameter of a `def`: \
                                `type : Type(T)`";

impl Context {
    /// Remembers that this type is read from JSON: what stands for `T` must have it too.
    pub fn note_json(&mut self, ty: Ty) {
        let params = self.params_in(ty);
        self.json_params.extend(params);
    }

    fn params_in(&self, ty: Ty) -> Vec<ParamId> {
        let mut params = Vec::new();
        self.types.walk(ty, &mut |ty| {
            if let Ty::Param(id) = ty {
                params.push(id);
            }
            true
        });
        params
    }

    /// Whether everything that stands for `T` in `JSON.parse(text, T)` can be read from JSON, also
    /// through several functions.
    pub fn check_read_types(&mut self, given: &[(ParamId, Ty, Span)]) {
        let mut given = given.to_vec();
        given.extend(self.overridden());
        let mut size = usize::MAX;
        while size != self.json_params.len() {
            size = self.json_params.len();
            for (param, ty, _) in &given {
                if self.json_params.contains(param) {
                    self.note_json(*ty);
                }
            }
        }
        // `T` of the functions on the way is checked where they are called.
        let on_the_way: Vec<ParamId> = self.json_params.iter().copied().collect();
        self.typed_params.extend(on_the_way);
        let mut told: Vec<Span> = Vec::new();
        for (param, ty, span) in &given {
            if !self.json_params.contains(param) || told.contains(span) {
                continue;
            }
            if let Some(reason) = self.no_parse(*ty).or_else(|| self.no_quiet_new(*ty)) {
                let (name, ty) = (self.types.param_name(*param), self.type_name(*ty));
                told.push(*span);
                self.error(
                    *span,
                    format!("`{name}` is `{ty}` here and is read from JSON: {reason}"),
                );
            }
        }
    }

    /// A call of a method can run its version from a subclass or from the type with the mixin, so
    /// what stands for `T` there comes from `T` of the method that is called.
    fn overridden(&self) -> Vec<(ParamId, Ty, Span)> {
        let mut pairs = Vec::new();
        for id in 0..self.classes.len() {
            let class = &self.classes[id];
            for (name, signature, place) in class.generic_methods() {
                let next = |id: &ClassId| self.classes[*id].parent;
                let line = std::iter::successors(class.parent, next);
                for above in line.chain(self.mixins_of(Some(id))) {
                    let Some(known) = self.classes[above].signature(name) else {
                        continue;
                    };
                    let same = signature.forall.iter().zip(&*known.forall);
                    let same = same.filter(|(own, known)| own != known);
                    pairs.extend(same.map(|(own, known)| (*own, Ty::Param(*known), place)));
                }
            }
        }
        pairs
    }

    /// The function with `JSON.parse` promises only `JsonError`, whatever `T` is.
    fn no_quiet_new(&self, ty: Ty) -> Option<String> {
        let mut read = self.described.read_from_json(&self.types, ty).into_iter();
        let loud = read.find(|id| self.has_dynamic_code(*id))?;
        Some(format!(
            "not supported yet: {} has code in a dynamic file",
            self.described[loud].title()
        ))
    }
}

impl Builder<'_> {
    /// Whether this is a correct parameter `type : Type(T)`, or it has an error of its own.
    pub fn takes_type(&mut self, def: &Def, param: &Param, ty: &Type) -> bool {
        let TypeKind::Named { path, args } = &ty.kind else {
            return false;
        };
        if path.as_slice() != [TYPE] || param.block || param.rest {
            return false;
        }
        let name = match args.as_slice() {
            [arg] => match &arg.kind {
                TypeKind::Named { path, args } if args.is_empty() => match path.as_slice() {
                    [name] => Some(name),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        };
        let is_own = name.filter(|name| def.forall.iter().any(|param| param.name == **name));
        let in_actor = self.object
            && self
                .class
                .is_some_and(|class| self.cx.classes[class].is_actor());
        let problem = if is_own.is_none() {
            "`Type(...)` needs a parameter from `forall` of this `def`: `type : Type(T)` and \
             `forall T` after the signature"
        } else if in_actor {
            "a method of an actor cannot take a type, `Type(T)` is not a message"
        } else if param.default.is_some() {
            "a parameter `Type(T)` cannot have a default value"
        } else if param.borrow.is_some() {
            "a type is not a value, `borrow` is not needed before `Type(T)`"
        } else if self.is_dynamic {
            "not supported yet: `Type(T)` in a function from a dynamic file"
        } else {
            if let Ty::Type(id) = self.cx.param_type(self.scope, param)
                && let Ty::Param(id) = self.cx.types.item(id)
            {
                self.cx.typed_params.insert(id);
            }
            return true;
        };
        self.cx.error(ty.span, problem);
        true
    }

    /// `T` if the variable is a parameter `Type(T)`.
    pub fn type_local(&mut self, name: &str) -> Option<Ty> {
        let (level, LocalKind::Var { id, .. }) = self.local(name)? else {
            return None;
        };
        let id = *id;
        match self.code(level).vars[id].ty {
            Ty::Type(id) => Some(self.cx.types.item(id)),
            _ => None,
        }
    }

    /// The same if this is a name of a variable.
    pub fn type_param(&mut self, expr: &Expr) -> Option<Ty> {
        match &expr.kind {
            ExprKind::Local(name) => self.type_local(name),
            _ => None,
        }
    }

    /// The argument in the place of `Type(T)`.
    pub fn type_argument(&mut self, value: &Expr) -> VarId {
        let ty = match self.type_param(value) {
            Some(ty) => ty,
            None => self.written_argument(value).unwrap_or(Ty::Unknown),
        };
        let target = self.emit(InstrKind::Type(ty), value.span);
        if ty == Ty::Unknown {
            self.f.vars[target].ty = Ty::Unknown;
        }
        target
    }

    fn written_argument(&mut self, value: &Expr) -> Option<Ty> {
        let arg = Arg {
            name: None,
            value: value.clone(),
        };
        let written = match value.kind {
            ExprKind::Nil => None,
            _ => self.cast_type(&[arg], None),
        };
        let Some(written) = written else {
            let message = "a type is needed here, for example `Int` or `Array(String)`";
            self.cx.error(value.span, message);
            return None;
        };
        // A wrong type is an error in a dynamic file too: nobody will check it later.
        let dynamic = std::mem::take(&mut self.cx.dynamic);
        let told = self.told_now();
        self.cx.check_type(self.scope, &written);
        let ty = self.cx.written(self.scope, &written);
        let is_wrong = self.told_now() > told;
        self.cx.dynamic = dynamic;
        if is_wrong || !ty.is_known() {
            return None;
        }
        let mut params = self.cx.params_in(ty).into_iter();
        if let Some(param) = params.find(|param| !self.cx.typed_params.contains(param)) {
            let name = self.cx.types.param_name(param);
            let message = format!(
                "nobody knows here what `{name}` is, add a parameter `type : Type({name})`"
            );
            self.cx.error(value.span, message);
            return None;
        }
        Some(ty)
    }
}
