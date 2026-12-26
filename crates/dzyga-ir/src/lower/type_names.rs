//! `type Rows = Hash(String, Array(Row))`: a second name of a type. The full type is put in its
//! place before anything is lowered, so the rest of the compiler never meets a second name in a
//! correct program.

mod walk;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dzyga_syntax::ast::{Class, Expr, ExprKind, Type, TypeKind, TypeName, TypePath};
use dzyga_syntax::names::{ANYWHERE, LANGUAGE};
use dzyga_syntax::{Error, Span};

use super::classes::BUILTIN_TYPES;
use super::library::TextId;
use super::scopes::{Missing, Named, ScopeId, path_names};
use super::{Builder, Context, Item};
use crate::Program;
use crate::types::text;

pub type TypeNameId = usize;

/// How many types can be in a full type: `type B = (A, A)` written many times is too big to walk
/// through.
const MAX_PARTS: usize = 1000;
/// How deep they can be in each other.
const MAX_DEEP: usize = 100;

/// A declared second name.
pub struct TypeNameInfo {
    /// `Shop::Rows`
    pub name: Rc<str>,
    /// The body it is declared in.
    pub scope: ScopeId,
    /// With the full type, if nothing is wrong with it.
    pub text: TypeName,
    /// The error stands at the declaration, nobody else tells about it.
    pub is_wrong: bool,
}

/// The files where full types already stand in place of second names.
#[derive(Default)]
pub struct Unfolded {
    pub files: Vec<Vec<Expr>>,
    /// Where the names with a wrong full type are.
    pub wrong: HashSet<usize>,
    /// Errors that only this pass sees.
    pub errors: Vec<Error>,
}

/// `None` if there are no second names. `new` gives an empty context.
pub fn unfold(new: impl Fn() -> Context, files: &[&[Expr]]) -> Option<Unfolded> {
    if !files.iter().any(|body| has_names(body)) {
        return None;
    }
    let mut library: Vec<TextId> = Vec::new();
    loop {
        let mut cx = new();
        let mut next_id = Program::FIRST_OWN;
        let items = cx.collect_names(files, &library, None, &mut next_id);
        cx.link_parents(&items);
        let mut full = Full::new(&cx);
        full.find_all();
        let wanted = cx.wanted.take();
        if wanted.is_empty() {
            return Some(full.walk(files));
        }
        library.extend(wanted);
    }
}

/// The same for an input of the console: `cx` already has the names of this input.
pub fn unfold_input(cx: &mut Context, items: &[Item], body: &[Expr]) -> Unfolded {
    cx.link_parents(items);
    let mut full = Full::new(cx);
    full.find_all();
    full.walk(&[body])
}

/// Whether a second name is declared somewhere in this code.
pub fn has_names(body: &[Expr]) -> bool {
    body.iter().any(|expr| match &expr.kind {
        ExprKind::TypeName(_) => true,
        ExprKind::Module(module) => has_names(&module.body),
        ExprKind::Class(class) => has_names(&class.items),
        _ => false,
    })
}

#[derive(Clone)]
enum State {
    New,
    /// Its full type is being found.
    Busy,
    /// `None` if it is wrong.
    Ready(Option<Rc<Type>>),
}

/// Why a second name stays as it is.
enum Left {
    /// It is not a second name, or there is an error that the usual check tells.
    AsIs,
    TooBig,
}

/// Finds full types.
struct Full<'a> {
    cx: &'a Context,
    states: Vec<State>,
    /// The numbers of the names by their places.
    places: HashMap<usize, TypeNameId>,
    /// How many names are being found now, one from inside another.
    deep: usize,
    errors: Vec<Error>,
}

impl<'a> Full<'a> {
    fn new(cx: &'a Context) -> Self {
        let state = |one: &Rc<TypeNameInfo>| {
            // Names from earlier inputs of the console are ready.
            if cx.is_old(one.text.name_span) {
                State::Ready((!one.is_wrong).then(|| Rc::new(one.text.ty.clone())))
            } else {
                State::New
            }
        };
        let names = cx.type_names.iter().enumerate();
        Self {
            cx,
            states: cx.type_names.iter().map(state).collect(),
            places: names
                .map(|(id, one)| (one.text.name_span.start, id))
                .collect(),
            deep: 0,
            errors: Vec::new(),
        }
    }

    fn find_all(&mut self) {
        for id in 0..self.states.len() {
            self.full_type(id);
        }
    }

    /// The full type of this name, all paths in it go from the top.
    fn full_type(&mut self, id: TypeNameId) -> Option<Rc<Type>> {
        let one = self.cx.type_names[id].clone();
        match &self.states[id] {
            State::Ready(ty) => return ty.clone(),
            State::Busy => {
                self.states[id] = State::Ready(None);
                self.errors.push(circle(&one.text));
                return None;
            }
            State::New => {}
        }
        if self.deep > MAX_DEEP {
            self.too_big(&one.text.name, one.text.name_span);
            self.states[id] = State::Ready(None);
            return None;
        }
        self.states[id] = State::Busy;
        self.deep += 1;
        let params: Vec<String> = one.text.params.iter().map(|p| p.name.clone()).collect();
        let ty = self.absolute(&one.text.ty, one.scope, &params);
        self.deep -= 1;
        let ty = match ty {
            Some(ty) if !fits(&ty) => {
                self.too_big(&one.text.name, one.text.name_span);
                None
            }
            ty => ty.map(Rc::new),
        };
        // A name that turned out to be in a circle stays wrong.
        if matches!(self.states[id], State::Busy) {
            self.states[id] = State::Ready(ty.clone());
            return ty;
        }
        None
    }

    fn too_big(&mut self, name: &str, span: Span) {
        let message = format!(
            "the full type of `{name}` is too big: it can have {MAX_PARTS} types, not more than \
             {MAX_DEEP} in each other"
        );
        self.errors.push(Error { span, message });
    }

    /// A part of the full type: it means the same in any place. `None` if something is wrong with
    /// it, the usual check of the declaration tells what.
    fn absolute(&mut self, ty: &Type, scope: ScopeId, params: &[String]) -> Option<Type> {
        let kind = match &ty.kind {
            TypeKind::Nil => TypeKind::Nil,
            TypeKind::Optional(inner) => {
                TypeKind::Optional(Box::new(self.absolute(inner, scope, params)?))
            }
            TypeKind::Tuple(parts) => TypeKind::Tuple(self.absolute_all(parts, scope, params)?),
            TypeKind::Function {
                params: taken,
                result,
                raises,
            } => {
                let taken = self.absolute_all(taken, scope, params)?;
                let raises = self.absolute_all(raises, scope, params)?;
                let result = Box::new(self.absolute(result, scope, params)?);
                TypeKind::Function {
                    params: taken,
                    result,
                    raises,
                }
            }
            TypeKind::Named { path, args } => {
                let args = self.absolute_all(args, scope, params)?;
                if let [name] = &path[..]
                    && args.is_empty()
                    && params.contains(name)
                {
                    return Some(ty.clone());
                }
                if let [name] = &path[..]
                    && BUILTIN_TYPES.contains(&name.as_str())
                {
                    let need = match name.as_str() {
                        "Array" | "Set" | "Future" => 1,
                        "Hash" => 2,
                        // It is only for a parameter.
                        "Type" => return None,
                        _ => 0,
                    };
                    let path = path.clone();
                    let kind = TypeKind::Named { path, args };
                    let is_right =
                        matches!(&kind, TypeKind::Named { args, .. } if args.len() == need);
                    return is_right.then(|| Type { kind, ..ty.clone() });
                }
                let path = self.path(path, scope);
                let named = self.named(&path, scope)?;
                if let Named::TypeName(id) = named {
                    let written = Type {
                        kind: TypeKind::Named { path, args },
                        ..ty.clone()
                    };
                    return self.put(id, &written).ok();
                }
                let base = self.cx.base_of(named)?;
                let need = self.cx.types.params_of(base).map_or(0, |all| all.len());
                if need != args.len() {
                    return None;
                }
                let path = self.cx.path_from_top(named)?;
                TypeKind::Named { path, args }
            }
        };
        Some(Type {
            kind,
            span: ty.span,
            named: None,
        })
    }

    fn absolute_all(
        &mut self,
        types: &[Type],
        scope: ScopeId,
        params: &[String],
    ) -> Option<Vec<Type>> {
        let types = types.iter().map(|ty| self.absolute(ty, scope, params));
        types.collect()
    }

    fn named(&self, path: &[String], scope: ScopeId) -> Option<Named> {
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        self.cx.find_path(scope, &path).ok()
    }

    /// The path where a second name of a class is not the first of several names: `Member::Address`
    /// becomes `::Shop::User::Address`.
    fn path(&mut self, path: &[String], scope: ScopeId) -> Vec<String> {
        let mut path = path.to_vec();
        // Every step takes one name away from the end.
        let mut left = 1;
        while left < path.len() {
            let start = path.len() - left;
            let short = match self.named(&path[..start], scope) {
                Some(Named::TypeName(id)) => self.short(id),
                _ => None,
            };
            if let Some(short) = short {
                path.splice(..start, short);
            }
            left += 1;
        }
        path
    }

    /// The full type if it is only a name of a type.
    fn short(&mut self, id: TypeNameId) -> Option<Vec<String>> {
        match &self.full_type(id)?.kind {
            TypeKind::Named { path, args } if args.is_empty() => Some(path.clone()),
            _ => None,
        }
    }

    /// The full type in place of `written`, that is `Rows` or `Pairs(Int)`.
    fn put(&mut self, id: TypeNameId, written: &Type) -> Result<Type, Left> {
        let full = self.full_type(id).ok_or(Left::AsIs)?;
        let args: &[Type] = match &written.kind {
            TypeKind::Named { args, .. } => args,
            _ => &[],
        };
        let params = &self.cx.type_names[id].text.params;
        if params.len() != args.len() {
            return Err(Left::AsIs);
        }
        let given = |name: &str| {
            let at = params.iter().position(|param| param.name == name)?;
            Some(&args[at])
        };
        let mut left = MAX_PARTS;
        let mut ty = replace(&full, &given, written.span, &mut left, 0).ok_or(Left::TooBig)?;
        let is_plain = match &ty.kind {
            TypeKind::Nil => true,
            TypeKind::Named { args, .. } => args.is_empty(),
            _ => false,
        };
        ty.named = (!is_plain).then(|| {
            let args = args.to_vec();
            let path = vec![self.cx.type_names[id].name.to_string()];
            let kind = TypeKind::Named { path, args };
            let shown = Type {
                kind,
                ..written.clone()
            };
            text(&shown).into()
        });
        Ok(ty)
    }
}

/// `type Tree = Array(Tree)`
fn circle(one: &TypeName) -> Error {
    let name = &one.name;
    let is_name = matches!(&one.ty.kind, TypeKind::Named { args, .. } if args.is_empty());
    let advice = if is_name {
        "write the full type".into()
    } else if one.params.is_empty() {
        format!(
            "only a type of its own can do that: `struct {name}({})`",
            text(&one.ty)
        )
    } else {
        "only a type of its own can do that: a `class` with a field".into()
    };
    let message = format!("`{name}` is a second name of a type and it is inside itself, {advice}");
    Error {
        span: one.name_span,
        message,
    }
}

/// The full type with types instead of its parameters. `None` if it is too big, `left` is how many
/// parts it can still have.
fn replace<'t>(
    ty: &Type,
    given: &dyn Fn(&str) -> Option<&'t Type>,
    span: Span,
    left: &mut usize,
    deep: usize,
) -> Option<Type> {
    if deep > MAX_DEEP {
        return None;
    }
    *left = left.checked_sub(1)?;
    if let TypeKind::Named { path, args } = &ty.kind
        && let ([name], []) = (&path[..], &args[..])
        && let Some(own) = given(name)
    {
        *left = left.checked_sub(parts(own))?;
        return (deep + depth(own) <= MAX_DEEP).then(|| own.clone());
    }
    let mut one = |ty: &Type| replace(ty, given, span, left, deep + 1);
    let kind = match &ty.kind {
        TypeKind::Nil => TypeKind::Nil,
        TypeKind::Optional(inner) => TypeKind::Optional(Box::new(one(inner)?)),
        TypeKind::Tuple(parts) => {
            TypeKind::Tuple(parts.iter().map(one).collect::<Option<Vec<_>>>()?)
        }
        TypeKind::Function {
            params,
            result,
            raises,
        } => TypeKind::Function {
            params: params.iter().map(&mut one).collect::<Option<Vec<_>>>()?,
            result: Box::new(one(result)?),
            raises: raises.iter().map(&mut one).collect::<Option<Vec<_>>>()?,
        },
        TypeKind::Named { path, args } => TypeKind::Named {
            path: path.clone(),
            args: args.iter().map(one).collect::<Option<Vec<_>>>()?,
        },
    };
    Some(Type {
        kind,
        span,
        named: ty.named.clone(),
    })
}

fn inside(ty: &Type) -> Vec<&Type> {
    match &ty.kind {
        TypeKind::Nil => Vec::new(),
        TypeKind::Optional(inner) => vec![inner],
        TypeKind::Tuple(parts) => parts.iter().collect(),
        TypeKind::Function {
            params,
            result,
            raises,
        } => params.iter().chain([&**result]).chain(raises).collect(),
        TypeKind::Named { args, .. } => args.iter().collect(),
    }
}

/// How many types are in this one.
fn parts(ty: &Type) -> usize {
    1 + inside(ty).into_iter().map(parts).sum::<usize>()
}

fn depth(ty: &Type) -> usize {
    1 + inside(ty).into_iter().map(depth).max().unwrap_or_default()
}

fn fits(ty: &Type) -> bool {
    parts(ty) <= MAX_PARTS && depth(ty) <= MAX_DEEP
}

impl Builder<'_> {
    /// Whether it is a second name whose full type is wrong.
    pub fn is_wrong_name(&self, expr: &Expr) -> bool {
        let cx = &self.cx;
        !cx.type_names.is_empty()
            && path_names(expr)
                .is_some_and(|path| matches!(cx.find_path(self.scope, &path), Err(Missing::Told)))
    }
}

impl Context {
    pub fn collect_type_name<'a>(
        &mut self,
        scope: ScopeId,
        one: &'a TypeName,
        place: Span,
        items: &mut Vec<Item<'a>>,
    ) {
        self.check_type_name(&one.name, one.name_span, "the type");
        let id = self.type_names.len();
        let named = Named::TypeName(id);
        self.type_names.push(Rc::new(TypeNameInfo {
            name: self.scopes[scope].full_name(&one.name).into(),
            scope,
            text: one.clone(),
            is_wrong: self.wrong_names.contains(&one.name_span.start),
        }));
        self.note_closed(named, place);
        items.push(Item::TypeName(id, one));
        self.declare(scope, &one.name, named, one.name_span);
    }

    /// Tells what is wrong with the full type.
    pub fn check_full_type(&mut self, id: TypeNameId, one: &TypeName) {
        let info = self.type_names[id].clone();
        self.check_params(info.scope, &info.name, &one.params);
        let names = one.params.iter().map(|param| param.name.as_str().into());
        let params = self.types.new_params(names);
        let visible = std::mem::replace(&mut self.visible, params.to_vec());
        self.naming = Some(one.name.as_str().into());
        self.check_type(info.scope, &one.ty);
        self.naming = None;
        self.visible = visible;
    }

    /// The error about `T` in `type Rows = Array(T)`: a second name does not see `T` of the class
    /// around.
    pub fn no_param(&self, name: &str, count: usize) -> Option<String> {
        let own = self.naming.as_ref()?;
        (name.len() == 1 && count == 0).then(|| {
            format!("there is no type `{name}`. If it can be any type, write `type {own}({name})`")
        })
    }

    /// Classes know their parents after this: names are looked up there too.
    fn link_parents(&mut self, items: &[Item]) {
        let old = self.old_classes.clone();
        let new = items.iter().filter_map(Item::class_text);
        let classes: Vec<&Class> = old.iter().map(Rc::as_ref).chain(new).collect();
        let parents = self.find_parents(&classes, old.len());
        for (id, parent) in parents.into_iter().enumerate().skip(old.len()) {
            self.class_mut(id).parent = parent.ok().flatten();
        }
    }

    /// The path to this type that means the same in all places.
    fn path_from_top(&self, named: Named) -> Option<Vec<String>> {
        let (name, scope) = match named {
            Named::Class(id) => (&self.classes[id].name, self.classes[id].scope),
            Named::Enum(id) => (&self.enums[id].about.name, self.enums[id].scope),
            _ => return None,
        };
        let is_library = Some(self.top(scope)) == self.scopes[super::Scope::FILE].outer;
        let root = if is_library { LANGUAGE } else { ANYWHERE };
        let names = name.split("::").map(String::from);
        Some([root.to_string()].into_iter().chain(names).collect())
    }

    /// The class that a second name means, for the parent of another class.
    pub fn class_behind(&self, mut named: Named) -> Named {
        for _ in 0..=self.type_names.len() {
            let Named::TypeName(id) = named else { break };
            let one = &self.type_names[id];
            let TypeKind::Named { path, .. } = &one.text.ty.kind else {
                break;
            };
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            match self.find_path(one.scope, &path) {
                Ok(next) => named = next,
                Err(_) => break,
            }
        }
        named
    }

    /// Why this second name cannot stand where a name of a type is needed: it did not become the
    /// full type, so there are types in parentheses somewhere.
    pub fn not_a_name(&self, id: TypeNameId) -> String {
        let one = &self.type_names[id];
        let need = one.text.params.len();
        if need > 0 {
            return self.wrong_number(&one.name, need, 0).unwrap_or_default();
        }
        let ty = text(&one.text.ty);
        format!(
            "`{}` is a second name of `{ty}`, but only a name of a type can stand here",
            one.name
        )
    }
}
