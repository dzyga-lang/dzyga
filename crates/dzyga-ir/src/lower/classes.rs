//! Classes, structs and `error`: description, name checks, creating an object, and own fields and
//! methods inside a class.

mod actors;
mod constructors;
mod enumerable;
pub mod factories;
mod groups;
mod inherit;
mod json;
mod keyed;
mod mixins;
mod results;
mod singles;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dzyga_syntax::ast::{
    self, Arg, BlockArg, Class, ClassKind, Def, Expr, ExprKind, Label, Mark, Method, Type, TypeKind,
};
use dzyga_syntax::{Error, Op, Span, VALUE, bang_hint, is_hidden};

use super::debugger::Point;
use super::extensions::{ExtensionInfo, TextName};
use super::futures::taken;
use super::generic::{Found, Infer};
use super::scopes::path_names;
use super::{
    Builder, Context, Item, LocalKind, Named, Owner, Place, ReadyArgs, ScopeId, Signature,
    contracts, lower_method, no_field_args, path,
};
use crate::generics::Generic;
use crate::ir::{maker, title};
use crate::methods::library_method;
use crate::names::{SELF, names};
use crate::structs::closed_field;
use crate::types::{self, is_by_name, only_dynamic, told};
use crate::{
    Access, BlockSource, ClassId, ClassMethod, End, Field, FieldId, FuncId, Function, InstrKind,
    Keyed, Library, Literal, Package, Params, Ty, Types, VarId, Written,
};
pub use constructors::AddedFields;
pub use groups::{Hidden, LetNeed, SetupInfo, list_tests, lower_group, lower_setup, lower_test};
pub use inherit::{no_text, show_type};
use keyed::keyed;
pub use mixins::{Before, Link, lower_copies};
pub use results::{Family, WideSuper};

/// Types the language has by itself.
pub use dzyga_syntax::BUILTIN_TYPES;

/// The field every error has.
const MESSAGE: &str = "message";

pub fn is_operator(name: &str) -> bool {
    !name.starts_with(|c: char| c.is_alphabetic() || c == '_')
}

/// At first there is only what is written in the class itself, `inherit` adds the rest.
#[derive(Clone)]
pub struct ClassInfo {
    id: ClassId,
    pub kind: ClassKind,
    pub single: Option<crate::Single>,
    pub keyed: Option<Keyed>,
    /// Set for classes that only tests have.
    pub(super) hidden: Hidden,
    /// The class of the only object of a `config`.
    pub(super) is_config: bool,
    /// `struct OrderId(Int)`
    pub is_wrapper: bool,
    /// The number of the first `before`, `it` and so on, if it is the class of a group or a copy of
    /// `test_setup`.
    code: FuncId,
    /// Whether it is written in a dynamic file.
    is_dynamic: bool,
    /// Whose text it is. For a copy of a mixin it is the package of the mixin.
    package: Package,
    /// Full name: `Shop::Item`.
    pub name: Rc<str>,
    /// The body of this class.
    pub scope: ScopeId,
    /// See `Class::marks`.
    pub marks: Vec<crate::Mark>,
    pub parent: Option<ClassId>,
    /// `T` in `class Stack(T)`.
    pub params: Params,
    /// The parent together with its types: `Stack(Int)`.
    pub kin: Option<ClassId>,
    /// Set for the copy of a mixin that stands in the line of ancestors of a type.
    pub link: Option<Rc<Link>>,
    /// The first `include` of this type.
    include: Option<Span>,
    pub(super) library: Option<Library>,
    /// Set for the hidden class of an `extend`.
    pub extension: Option<Rc<ExtensionInfo>>,
    /// `Song` in `include Enumerable(Song)`, also from an ancestor.
    pub items: Option<Ty>,
    /// An error with the parent of this class or its ancestor: what the object has is unknown.
    pub broken: bool,
    /// Parent fields go first.
    fields: Vec<FieldInfo>,
    methods: Vec<MethodInfo>,
    /// `def self.`, also together with the parent ones.
    class_methods: Vec<MethodInfo>,
    /// Functions with `invariant` lines, the parent ones go first.
    invariants: Vec<FuncId>,
    /// Methods, getters and setters that subclasses have too: they are chosen at run time.
    overridden: HashSet<Rc<str>>,
}

#[derive(Clone)]
struct FieldInfo {
    name: Rc<str>,
    access: Access,
    ty: Ty,
    written: (Rc<str>, Span),
    /// The default value or the `lazy` expression.
    default: Option<FuncId>,
    lazy: bool,
    /// `secret` in a `config`.
    is_secret: bool,
    /// Whether it is `let`: then `ty` is not known, see `LetCode`.
    is_let: bool,
    /// The type that is written for this `let` here or in the closest ancestor, see `join_let`.
    let_type: Option<Rc<LetType>>,
    /// Whether it is first declared in a dynamic file.
    is_dynamic: bool,
    /// The class where the field is first declared.
    owner: ClassId,
    /// Whether the field is written in the text of this class: only such a field is written by its
    /// bare name.
    own: bool,
    turn: Turn,
    /// Whether its value reads `message` of the same error.
    reads_message: bool,
}

/// When a field gets its default value. Only `message` of an error does not take turns.
#[derive(Clone, Copy, PartialEq)]
enum Turn {
    /// After the fields above.
    Usual,
    /// `message` that is not written anywhere: it stands after all other fields, those of heirs
    /// too.
    Unwritten,
    /// An heir has written it. It still stands last.
    Last,
    /// An heir has repeated the `message` of its ancestor: the place is the same, but the value
    /// comes after all others and sees them.
    Late,
}

impl Turn {
    fn stands_last(self) -> bool {
        matches!(self, Self::Unwritten | Self::Last)
    }

    /// Whether the value sees all other fields.
    fn is_late(self) -> bool {
        matches!(self, Self::Last | Self::Late)
    }
}

impl FieldInfo {
    /// The same field in an heir of the error. `turn` is for `message` that is written there.
    fn repeat(&mut self, new: Self, turn: Turn) {
        match (new.turn, self.turn) {
            (Turn::Unwritten, Turn::Unwritten) => *self = new,
            // The text of the ancestor stays.
            (Turn::Unwritten, _) => {}
            _ => {
                self.default = new.default.or(self.default);
                self.reads_message = new.reads_message;
                self.own = true;
                self.turn = turn;
            }
        }
    }
}

/// The type after the name of `let` and where it is written.
struct LetType {
    ty: Type,
    scope: ScopeId,
}

#[derive(Clone)]
struct MethodInfo {
    name: Rc<str>,
    private: bool,
    signature: Rc<Signature>,
    /// `abstract def`: the type itself must have this method.
    is_abstract: bool,
    /// The class where a method with this name is first declared.
    owner: ClassId,
    /// The class in whose text this method is written.
    from: ClassId,
    /// Where its name is.
    place: Span,
}

impl ClassInfo {
    pub fn title(&self) -> String {
        let is_copy = self.link.is_some();
        if self.extension.is_some() {
            return format!("`{}`", self.name);
        }
        if self.is_config {
            return format!("`config {}`", self.name);
        }
        match self.hidden {
            Hidden::No => {}
            Hidden::Group => return format!("group `{}`", self.name),
            Hidden::Test => return format!("test `{}`", self.name),
            Hidden::Setup => return "`test_setup`".into(),
        }
        title(
            if is_copy { ClassKind::Mixin } else { self.kind },
            &self.name,
        )
    }

    pub fn is_config(&self) -> bool {
        self.is_config
    }

    /// The type of the value in `struct OrderId(Int)`.
    pub fn wrapped(&self) -> Option<Ty> {
        let field = self.fields.first().filter(|_| self.is_wrapper);
        field.map(|field| field.ty)
    }

    pub fn first_field(&self) -> Option<&str> {
        self.fields.first().map(|field| &*field.name)
    }

    /// The class whose text has the code: for a copy of a mixin it is the mixin itself.
    pub fn home(&self) -> ClassId {
        self.link.as_ref().map_or(self.id, |link| link.mixin)
    }

    /// In the text of a mixin only its own names are visible, not everything the object has.
    fn knows(&self, name: &str) -> bool {
        let link = self.link.as_ref();
        link.is_none_or(|link| link.names.contains(name))
    }

    /// Whether this is `Enumerable` itself.
    pub fn is_library_enumerable(&self) -> bool {
        self.library == Some(Library::Enumerable)
    }

    /// Whether a call of `name` runs a method that comes with `Enumerable`.
    pub fn has_library(&self, name: &str) -> bool {
        self.items.is_some()
            && self.method(name).is_none()
            && self.field(name).is_none()
            && library_method(name, 0).is_some()
    }

    /// Whether a field or a method with this name is visible in the text of the class.
    pub fn has(&self, name: &str) -> bool {
        self.visible_field(name).is_some() || self.visible_method(name).is_some()
    }

    /// Whether the field with this number is `let`.
    pub fn is_let(&self, field: FieldId) -> bool {
        self.fields[field].is_let
    }

    pub fn field_name(&self, field: FieldId) -> &str {
        &self.fields[field].name
    }

    // For checks of an `extend`

    /// Whether this mixin asks for a method with this name.
    pub fn needs(&self, name: &str) -> bool {
        self.method(name).is_some_and(|method| method.is_abstract)
    }

    /// Where the text of the class or the mixin itself has this name: a field or a method with a
    /// body.
    pub fn writes(&self, name: &str) -> Option<Span> {
        let mut fields = self.fields.iter();
        let field = fields.find(|field| field.own && *field.name == *name);
        let mut methods = self.written_methods();
        let method = methods.find(|method| *method.name == *name && !method.is_abstract);
        method
            .map(|method| method.place)
            .or(field.map(|field| field.written.1))
    }

    fn written_methods(&self) -> impl Iterator<Item = &MethodInfo> {
        let home = self.home();
        self.methods
            .iter()
            .filter(move |method| method.from == home)
    }

    /// Methods with their places that are written here and are visible from outside.
    /// With the package for an `internal` one.
    pub fn open_methods(&self) -> Vec<(Rc<str>, Span, Option<Package>)> {
        let methods = self.written_methods().filter(|method| !method.private);
        methods
            .map(|method| {
                let package = method.signature.internal.clone();
                (method.name.clone(), method.place, package)
            })
            .collect()
    }

    /// All names from the text of this mixin and the mixins it includes.
    pub fn text_names(&self) -> Vec<(Rc<str>, TextName)> {
        let fields = self.fields.iter();
        let fields = fields.map(|field| (field.name.clone(), TextName::Field));
        let methods = self.methods.iter().map(|method| {
            let what = match method {
                method if method.private => TextName::Private,
                method if method.is_abstract => TextName::Abstract,
                _ => TextName::Ready,
            };
            (method.name.clone(), what)
        });
        fields.chain(methods).collect()
    }

    /// Whether code outside the class sees this field or method.
    pub fn is_seen(&self, name: &str) -> bool {
        if let Some(method) = self.method(name) {
            return !method.private;
        }
        let field = self.field(name).map(|field| &self.fields[field]);
        field.is_some_and(|field| field.access != Access::Private) || self.has_library(name)
    }

    /// The error for code outside about a name that is `private`.
    pub fn closed(&self, name: &str) -> Option<String> {
        let what = match self.method(name) {
            Some(method) => method.private.then_some("method"),
            None => {
                let field = &self.fields[self.field(name)?];
                (field.access == Access::Private).then_some("field")
            }
        }?;
        let title = self.title();
        Some(format!(
            "`{name}` is a `private` {what} of {title}, an `extend` does not see it"
        ))
    }

    pub fn set_extension(&mut self, about: ExtensionInfo) {
        self.extension = Some(Rc::new(about));
    }

    /// Signatures of the methods of an object, in the same order as in `describe`.
    pub fn signatures(&self) -> impl Iterator<Item = &Rc<Signature>> {
        self.methods.iter().map(|method| &method.signature)
    }

    /// Methods with `forall`: the name, the signature and the place.
    pub fn generic_methods(&self) -> impl Iterator<Item = (&str, &Signature, Span)> {
        let methods = self.methods.iter();
        let methods = methods.filter(|method| !method.signature.forall.is_empty());
        methods.map(|method| (&*method.name, &*method.signature, method.place))
    }

    pub fn has_field(&self, field: FieldId) -> bool {
        field < self.fields.len()
    }

    /// A field of the object, even if it is `private` in an ancestor.
    pub fn field_types(&self) -> Vec<Ty> {
        self.fields.iter().map(|field| field.ty).collect()
    }

    /// `message` if the text of this error repeats it.
    fn repeated_message(&self) -> Option<&FieldInfo> {
        let mut fields = self.fields.iter();
        fields.find(|field| field.own && field.turn.is_late())
    }

    pub fn field_names(&self) -> Vec<Rc<str>> {
        self.fields.iter().map(|field| field.name.clone()).collect()
    }

    pub fn field(&self, name: &str) -> Option<FieldId> {
        self.fields.iter().position(|field| &*field.name == name)
    }

    fn visible_field(&self, name: &str) -> Option<FieldId> {
        let field = self.field(name).filter(|_| self.knows(name))?;
        self.sees_field(&self.fields[field]).then_some(field)
    }

    fn sees_field(&self, field: &FieldInfo) -> bool {
        field.access != Access::Private || field.owner == self.home()
    }

    /// A method of the object, even if it is `private` in an ancestor.
    fn method(&self, name: &str) -> Option<&MethodInfo> {
        self.methods.iter().find(|method| &*method.name == name)
    }

    fn visible_method(&self, name: &str) -> Option<&MethodInfo> {
        self.method(name)
            .filter(|method| self.knows(name) && self.sees_method(method))
    }

    /// Fields and methods that code of this class can name without a dot.
    pub fn bare_names(&self) -> impl Iterator<Item = &str> {
        let methods = self.methods.iter().map(|method| &*method.name);
        let methods =
            methods.filter(|name| !is_hidden(name) && self.visible_method(name).is_some());
        let fields = self.fields.iter().map(|field| &*field.name);
        methods.chain(fields.filter(|name| self.visible_field(name).is_some()))
    }

    fn sees_method(&self, method: &MethodInfo) -> bool {
        (!method.private || method.owner == self.home()) && !self.is_closed(method)
    }

    /// Whether `internal` hides this method from the text of the class.
    fn is_closed(&self, method: &MethodInfo) -> bool {
        let owner = method.signature.internal.as_ref();
        owner.is_some_and(|owner| *owner != self.package)
    }

    /// Whether a subclass can override this name: a method, a getter or a setter.
    fn is_open(&self, name: &str) -> bool {
        if let Some(method) = self.method(name) {
            return !method.private;
        }
        let field = name.strip_suffix('=').unwrap_or(name);
        let field = self.field(field);
        field.is_some_and(|field| self.fields[field].access != Access::Private)
    }

    /// The signature of a method of the object or, without one, of the type itself.
    pub fn signature_of(&self, name: &str, of_object: bool) -> Option<Rc<Signature>> {
        let method = if of_object {
            self.method(name)
        } else {
            self.class_method(name)
        };
        method.map(|method| Rc::clone(&method.signature))
    }

    /// `def self.` of this class or an ancestor, even if it is `private` in the ancestor.
    fn class_method(&self, name: &str) -> Option<&MethodInfo> {
        let mut methods = self.class_methods.iter();
        methods.find(|method| &*method.name == name)
    }

    /// `def self.` with this name for `stub`, whether it is `private` and the class where it is
    /// written.
    pub fn stubbed_method(&self, name: &str) -> Option<(Rc<Signature>, bool, ClassId)> {
        let method = self.class_method(name)?;
        Some((method.signature.clone(), method.private, method.from))
    }

    /// Whether objects have a field or a method with this name.
    pub fn knows_on_object(&self, name: &str) -> bool {
        self.method(name).is_some() || self.field(name).is_some()
    }

    fn visible_class_method(&self, name: &str) -> Option<&MethodInfo> {
        self.class_method(name)
            .filter(|method| self.knows(name) && self.sees_method(method))
    }

    /// What is known about the result of `def self.` with this name.
    pub fn class_result(&self, name: &str) -> Option<Ty> {
        Some(self.class_method(name)?.signature.result)
    }

    /// The fields `new` requires.
    pub fn fields_without_default(&self) -> Vec<Rc<str>> {
        let fields = self.fields.iter().filter(|field| field.default.is_none());
        fields.map(|field| field.name.clone()).collect()
    }

    /// The error when the name of a class is written as a value.
    /// The first field that `spawn` has to give a value to.
    pub fn field_without_value(&self) -> Option<&str> {
        let field = self.fields.iter().find(|field| field.default.is_none());
        field.map(|field| &*field.name)
    }

    /// The first `def self.`.
    pub fn first_class_method(&self) -> Option<&str> {
        self.class_methods.first().map(|method| &*method.name)
    }

    pub fn not_a_value(&self) -> String {
        let (what, create) = match self.kind {
            ClassKind::Struct => ("a struct", "a new one"),
            ClassKind::Class => ("a class", "an object"),
            ClassKind::Error => ("an error", "a new one"),
            ClassKind::Actor => ("an actor type", "an actor"),
            ClassKind::Mixin => return self.not_an_object(),
        };
        let (name, maker) = (&self.name, self.maker());
        format!("`{name}` is {what}, not a value. Create {create} like this: `{name}.{maker}(...)`")
    }

    /// The method of the class itself that gives a new object.
    pub fn maker(&self) -> &'static str {
        maker(self.kind)
    }

    /// The error about a field in code that has only a reference to the actor.
    fn closed_field(&self, name: &str) -> Option<String> {
        (self.kind == ClassKind::Actor).then(|| closed_field(name, &self.name))
    }

    /// The error when a mixin is used like a class.
    fn not_an_object(&self) -> String {
        let name = &self.name;
        format!(
            "`{name}` is a mixin, it has no objects of its own. Write `include {name}` in a class or \
             a struct and create an object of that type"
        )
    }

    /// What is known about the value `x.name`, where `name` is a field and the code is written in
    /// the text of the class `from`. If there is a getter, we read through it. `is_outside` is set
    /// for an ordinary file.
    pub fn readable(
        &self,
        name: &str,
        from: Option<ClassId>,
        is_outside: bool,
    ) -> Result<Ty, String> {
        let title = self.title();
        let field = self.field(name);
        let field = &self.fields[field.ok_or_else(|| format!("{title} has no field `{name}`"))?];
        let (private, owner, hint, what) = match self.method(name) {
            Some(getter) if is_outside && getter.signature.is_dynamic => (
                getter.private,
                getter.owner,
                Ty::Dynamic,
                "`private` getter",
            ),
            Some(getter) => {
                let hint = getter.signature.result;
                (getter.private, getter.owner, hint, "`private` getter")
            }
            None => {
                if let Some(message) = self.closed_field(name) {
                    return Err(message);
                }
                let private = field.access == Access::Private;
                let ty = if is_outside && field.is_dynamic {
                    Ty::Dynamic
                } else {
                    field.ty
                };
                (private, field.owner, ty, "`private` field")
            }
        };
        if private && from != Some(owner) {
            return Err(format!(
                "`{name}` is a {what} of {title}, it is not visible from outside"
            ));
        }
        Ok(hint)
    }

    /// The signature of the method `x.name(...)` calls.
    pub fn signature(&self, name: &str) -> Option<Rc<Signature>> {
        Some(self.method(name)?.signature.clone())
    }

    /// What is known about the value in `x.name = ...`: from the setter, if there is one, or from
    /// the field. And whether it is declared in a dynamic file.
    fn written_to(&self, name: &str) -> Option<(Ty, bool)> {
        if let Some(setter) = self.setter(name) {
            return Some((setter.params.first()?.ty, setter.is_dynamic));
        }
        let field = &self.fields[self.field(name)?];
        Some((field.ty, field.is_dynamic))
    }

    /// The type of the field for `new` in an ordinary file.
    pub fn new_type(&self, name: &str) -> Ty {
        match self.written_to(name) {
            Some((ty, false)) => ty,
            _ => Ty::Dynamic,
        }
    }

    fn setter(&self, field: &str) -> Option<&Rc<Signature>> {
        Some(&self.method(&setter_name(field))?.signature)
    }

    /// What is needed at run time.
    /// Whether the method that is called by this number is `private`.
    pub fn is_private(&self, method: FuncId) -> bool {
        let mut methods = self.methods.iter();
        methods.any(|one| one.signature.id == method && one.private)
    }

    /// Whether it is the class of a test group.
    pub fn is_hidden(&self) -> bool {
        self.hidden != Hidden::No
    }

    pub fn describe(&self, types: &Types) -> crate::Class {
        let fields = self.fields.iter().map(|field| Field {
            name: field.name.clone(),
            access: field.access,
            owner: field.owner,
            wanted: types.wanted(field.ty),
            ty: field.ty,
            written: field.written.clone(),
            lazy: field.default.filter(|_| field.lazy),
            default: field.default.filter(|_| !field.lazy),
            // `message` is always a `String` for the reader, but nobody checks what is written.
            // The type of `let` from a dynamic file is found out separately, see `seen_let`.
            is_dynamic: field.is_dynamic || field.own && !field.is_let && self.is_dynamic,
            is_let: field.is_let,
            is_secret: field.is_secret,
        });
        let methods = self.methods.iter().map(|method| crate::Method {
            name: method.name.clone(),
            private: method.private,
            internal: method.signature.internal.clone(),
            owner: method.owner,
            func: method.signature.id,
            params: method.signature.describe_params(types),
            block: method.signature.block.is_some(),
            result: method.signature.gives,
            forall: method.signature.forall.clone(),
        });
        let class_methods = self.class_methods.iter().map(|method| ClassMethod {
            name: method.name.clone(),
            private: method.private,
            internal: method.signature.internal.clone(),
            owner: method.owner,
        });
        crate::Class {
            kind: self.kind,
            single: self.single,
            keyed: self.keyed,
            group: self.hidden != Hidden::No,
            is_config: self.is_config,
            is_wrapper: self.is_wrapper,
            is_dynamic: self.is_dynamic,
            name: self.name.clone(),
            parent: self.parent,
            mixin: self.link.as_ref().map(|link| link.mixin),
            include: self.include,
            library: self.library,
            extension: self.extension.as_ref().map(|known| known.about.clone()),
            items: self.items,
            params: self.params.clone(),
            kin: self.kin,
            fields: fields.collect(),
            methods: methods.collect(),
            class_methods: class_methods.collect(),
            invariants: self.invariants.clone(),
            marks: self.marks.clone(),
        }
    }
}

impl Generic for Rc<ClassInfo> {
    fn with(&self, types: &Types, args: &[Ty]) -> Self {
        let ty = |ty: Ty| types.replace(ty, &self.params, args);
        let methods = |methods: &[MethodInfo]| {
            let methods = methods.iter().map(|method| MethodInfo {
                signature: Rc::new(method.signature.with(types, &self.params, args)),
                ..method.clone()
            });
            methods.collect()
        };
        let fields = self.fields.iter().map(|field| FieldInfo {
            ty: ty(field.ty),
            ..field.clone()
        });
        Rc::new(ClassInfo {
            id: self.id,
            kind: self.kind,
            single: self.single,
            keyed: self.keyed,
            hidden: self.hidden,
            is_config: self.is_config,
            is_wrapper: self.is_wrapper,
            code: self.code,
            is_dynamic: self.is_dynamic,
            package: self.package.clone(),
            name: self.name.clone(),
            scope: self.scope,
            marks: self.marks.clone(),
            parent: self.parent,
            params: self.params.clone(),
            kin: self
                .kin
                .map(|kin| ty(Ty::Class(kin)).class().unwrap_or(types.base(kin))),
            link: self.link.clone(),
            include: self.include,
            library: self.library,
            extension: self.extension.clone(),
            items: self.items.map(ty),
            broken: self.broken,
            fields: fields.collect(),
            methods: methods(&self.methods),
            class_methods: methods(&self.class_methods),
            invariants: self.invariants.clone(),
            overridden: self.overridden.clone(),
        })
    }
}

fn setter_name(field: &str) -> String {
    format!("{field}=")
}

/// A field that is visible by its bare name in the text of the class.
pub struct OwnField {
    name: Rc<str>,
    class: ClassId,
    id: FieldId,
    pub hint: Ty,
    /// The ancestor where the field is declared. `None` if it is written in this class.
    pub parent: Option<ClassId>,
}

/// What a bare name means in the text of a class if it is not a field or a method of the object of
/// this code.
pub enum ClassRule {
    /// `new` or `def self.` of this class.
    Call(ClassId),
    /// The name exists, but it is not written like this from here. A function with the same name is
    /// not taken silently.
    Wrong(String),
}

/// What is written in the text of a class itself.
struct OwnParts {
    fields: Vec<FieldInfo>,
    methods: Vec<MethodInfo>,
    class_methods: Vec<MethodInfo>,
    invariants: Vec<FuncId>,
    code: FuncId,
}

/// First the default values of fields and `let`, then `invariant`, the methods and the hooks of `test_setup`: the
/// numbers are given out in this order.
pub fn lower_class(cx: &mut Context, id: ClassId, class: &Class, functions: &mut Vec<Function>) {
    let scope = cx.classes[id].scope;
    let is_copy = cx.classes[id].link.is_some();
    if !is_copy {
        if cx.classes[id].extension.is_none() {
            cx.check_params(scope, &class.name, &class.params);
        }
        cx.visible = cx.text_params(id).to_vec();
        cx.check_kin(id, class);
        for arg in class.includes.iter().flat_map(|include| &include.args) {
            cx.check_type(scope, arg);
        }
    }
    let owner = |object| Owner {
        scope,
        class: Some(id),
        object,
    };
    for field in &class.fields {
        cx.check_type(scope, &field.ty);
        let Some(default) = &field.default else {
            continue;
        };
        let code = std::slice::from_ref(default);
        let mut function = Builder::new(cx, Place::Value, owner(true), functions.len(), code);
        // `lazy` is computed when the object is ready, so everything is visible there, as in a
        // method.
        if !field.lazy {
            function.default_of = function.cx.classes[id].field(&field.name);
        }
        function.params(std::iter::once((SELF, Ty::Unknown, default.span)));
        let class = function.cx.classes[id].clone();
        let written = function.written_to(&class, &field.name);
        let hint = written.unwrap_or_default();
        let value = function.value_as(default, hint);
        let result = function.cx.results.get(&function.f.id).copied();
        let result = result.unwrap_or_else(told);
        function.expect(result, value, default.span);
        function.end(End::Return(value));
        function.check_no_errors(if field.lazy {
            "but no error can leave a `lazy` expression"
        } else {
            "but no error can leave the default value of a field"
        });
        let name = format!("{}.@{}", function.cx.classes[id].name, field.name);
        let mut function = function.finish(name, 1);
        function.result = result;
        functions.push(function);
    }
    if class.kind == ClassKind::Error && !has_message(class) {
        let span = class.name_span;
        let mut function = Builder::new(cx, Place::Value, owner(true), functions.len(), &[]);
        function.params(std::iter::once((SELF, Ty::Unknown, span)));
        let name = function.cx.classes[id].name.clone();
        let value = function.emit(InstrKind::Str(name.clone()), span);
        function.end(End::Return(value));
        let mut function = function.finish(format!("{name}.@{MESSAGE}"), 1);
        function.result = Ty::Text;
        functions.push(function);
    }
    for value in &class.lets {
        groups::lower_let(cx, id, value, functions);
    }
    contracts::lower_invariants(cx, class, owner(true), functions);
    for method in &class.methods {
        if method.is_abstract && is_copy {
            continue;
        }
        let owner = match cx.outsider(method.def.name_span.start) {
            Some(from) => Owner {
                scope: cx.classes[from].scope,
                class: Some(from),
                object: true,
            },
            None => owner(!method.on_class),
        };
        if owner.is_new(cx, &method.def) {
            cx.check_own_new(id, method);
        }
        lower_method(cx, &method.def, owner, method.is_abstract, functions);
    }
    groups::lower_hooks(cx, id, functions);
    cx.visible.clear();
}

fn has_message(class: &Class) -> bool {
    class.fields.iter().any(|field| field.name == MESSAGE)
}

/// Whether the value of this field reads `message`.
fn reads_message(field: &ast::Field) -> bool {
    field.default.as_ref().is_some_and(|value| {
        let names = names(std::slice::from_ref(value), &|name| name == MESSAGE);
        names.iter().any(|name| name == SELF)
    })
}

// Declaration

impl Context {
    /// A `private` line does not affect `def self.`, and in other people's code this is often
    /// forgotten.
    fn warn_open_class_methods(&mut self, class: &Class) {
        let Some(line) = class.privates.first() else {
            return;
        };
        for method in &class.methods {
            let below = method.span.start > line.start;
            if below && method.on_class && method.private.is_none() {
                let name = &method.def.name;
                let message = format!(
                    "a separate `private` line does not make `def self.{name}` private. To make it \
                     private, write `private def self.{name}`, to keep it public, move it \
                     above `private`"
                );
                let span = method.span;
                self.warnings.push(Error { span, message });
            }
        }
    }

    /// `name` is the full name.
    pub fn collect_class(
        &mut self,
        class: &Class,
        name: Rc<str>,
        scope: ScopeId,
        next_id: &mut FuncId,
    ) {
        if class.kind == ClassKind::Struct {
            self.check_struct_fields(class);
        }
        for field in &class.fields {
            // `x.to_s` is always a string, even if only the parent of `x` is known.
            if field.name == "to_s" && !is_named(&field.ty, "String") {
                let message = "`to_s` returns a string, write `: String`";
                self.error(field.ty.span, message);
            }
            let is_message = class.kind == ClassKind::Error && field.name == MESSAGE;
            if is_message && !is_named(&field.ty, "String") {
                let message = "`message` is the text of the error, write `message : String`";
                self.error(field.ty.span, message);
            }
        }
        if class.kind == ClassKind::Actor {
            for field in &class.fields {
                if let Some(message) = taken(&field.name) {
                    self.error(field.span, message);
                }
            }
        }
        self.warn_open_class_methods(class);
        let id = self.classes.len();
        let own = self.own_parts(class, class.kind, id, next_id);
        let params = self.declare_params(Ty::of_class(class.kind, id), &class.params);
        let is_dynamic = self.is_dynamic(class.name_span);
        let package = self.package_at(class.name_span);
        self.classes.own_mut().push(Rc::new(ClassInfo {
            id,
            kind: class.kind,
            single: None,
            keyed: keyed(class),
            hidden: Hidden::No,
            is_config: false,
            is_wrapper: class.is_wrapper,
            code: own.code,
            is_dynamic,
            package,
            name,
            scope,
            marks: Vec::new(),
            parent: None,
            params,
            kin: None,
            link: None,
            include: None,
            library: None,
            extension: None,
            items: None,
            broken: false,
            fields: own.fields,
            methods: own.methods,
            class_methods: own.class_methods,
            invariants: own.invariants,
            overridden: HashSet::new(),
        }));
    }

    /// What is written in the text of the class. For a copy of a mixin `kind` is the kind of its
    /// type, and `id` is the mixin itself.
    fn own_parts(
        &mut self,
        class: &Class,
        kind: ClassKind,
        id: ClassId,
        next_id: &mut FuncId,
    ) -> OwnParts {
        let is_copy = kind != class.kind;
        let is_dynamic = self.is_dynamic(class.name_span);
        let mut take_id = || {
            *next_id += 1;
            *next_id - 1
        };
        let fields = class.fields.iter().map(|field| FieldInfo {
            name: field.name.as_str().into(),
            access: match field.mark {
                None if kind == ClassKind::Struct && !class.is_wrapper => Access::ReadWrite,
                None => Access::Read,
                Some((Mark::Writable, _)) => Access::ReadWrite,
                Some((Mark::Private, _)) => Access::Private,
            },
            ty: Ty::Never,
            written: (types::text(&field.ty).into(), field.ty.span),
            default: field.default.as_ref().map(|_| take_id()),
            lazy: field.lazy,
            is_secret: field.secret.is_some(),
            is_let: false,
            let_type: None,
            is_dynamic,
            owner: id,
            own: true,
            turn: Turn::Usual,
            reads_message: class.kind == ClassKind::Error && reads_message(field),
        });
        let mut fields: Vec<FieldInfo> = fields.collect();
        if class.kind == ClassKind::Error && !has_message(class) {
            fields.push(FieldInfo {
                name: MESSAGE.into(),
                access: Access::Read,
                ty: Ty::Text,
                written: ("String".into(), class.name_span),
                default: Some(take_id()),
                lazy: false,
                is_secret: false,
                is_let: false,
                let_type: None,
                is_dynamic: false,
                owner: id,
                own: true,
                turn: Turn::Unwritten,
                reads_message: false,
            });
        }
        fields.extend(class.lets.iter().map(|value| FieldInfo {
            name: value.name.as_str().into(),
            access: Access::Read,
            ty: Ty::Unknown,
            written: ("".into(), value.name_span),
            default: Some(take_id()),
            lazy: true,
            is_secret: false,
            is_let: true,
            let_type: None,
            is_dynamic: false,
            owner: id,
            own: true,
            turn: Turn::Usual,
            reads_message: false,
        }));
        let has_invariants = !class.invariants.is_empty();
        let mut own = OwnParts {
            invariants: has_invariants.then(take_id).into_iter().collect(),
            fields,
            methods: Vec::new(),
            class_methods: Vec::new(),
            code: 0,
        };
        for method in &class.methods {
            if method.is_abstract && is_copy {
                continue;
            }
            let name = &method.def.name;
            let methods = if method.on_class {
                &mut own.class_methods
            } else {
                &mut own.methods
            };
            if methods.iter().any(|known| *known.name == **name) {
                let what = match name {
                    _ if method.on_class => "class method",
                    name if is_operator(name) => "operator",
                    _ => "method",
                };
                self.error(method.span, format!("{what} `{name}` already exists"));
            }
            methods.push(MethodInfo {
                name: name.as_str().into(),
                private: method.private.is_some(),
                signature: Rc::new(self.signature(&method.def, method.span, next_id)),
                is_abstract: method.is_abstract,
                owner: id,
                from: id,
                place: method.def.name_span,
            });
        }
        own.code = *next_id;
        *next_id += self.hooks.get(&id).map_or(0, |hooks| hooks.len());
        own
    }

    /// Hints about the types of fields and methods. Here is still only what is written in the class
    /// itself.
    pub fn fill_class(&mut self, id: ClassId, class: &Class) {
        let scope = self.classes[id].scope;
        if self.is_dynamic(class.name_span) {
            self.dynamic_classes.insert(id);
        }
        self.visible = self.text_params(id).to_vec();
        let info = self.class_mut(id);
        let mut fields = std::mem::take(&mut info.fields);
        let mut methods = std::mem::take(&mut info.methods);
        let mut class_methods = std::mem::take(&mut info.class_methods);
        for (known, field) in fields.iter_mut().zip(&class.fields) {
            known.ty = self.written(scope, &field.ty);
        }
        let (mut on_object, mut on_class) = (methods.iter_mut(), class_methods.iter_mut());
        let is_copy = self.classes[id].link.is_some();
        for method in &class.methods {
            if method.is_abstract && is_copy {
                continue;
            }
            let known = if method.on_class {
                on_class.next()
            } else {
                on_object.next()
            };
            let known = known.expect("the method is already collected");
            let scope = match self.outsider(method.def.name_span.start) {
                Some(from) => self.classes[from].scope,
                None => scope,
            };
            self.fill_signature(scope, &method.def, &mut known.signature);
        }
        self.visible.clear();
        if self.classes[id].extension.is_some() {
            let signatures = methods.iter_mut().map(|method| &mut method.signature);
            self.sign_extension(id, signatures.collect());
        }
        let info = self.class_mut(id);
        info.fields = fields;
        info.methods = methods;
        info.class_methods = class_methods;
        let info = self.classes[id].clone();
        for field in info.fields.iter().filter(|field| !field.is_let) {
            // The setter gets the default value too.
            if let (Some(default), Some((ty, _))) = (field.default, info.written_to(&field.name)) {
                self.results.insert(default, ty);
            }
            if let Some(default) = field.default.filter(|_| field.is_dynamic && !field.lazy)
                && info.kind != ClassKind::Error
            {
                self.note_dynamic_default("new", default);
            }
        }
    }

    fn check_struct_fields(&mut self, class: &Class) {
        for field in &class.fields {
            if let Some((Mark::Writable, span)) = field.mark {
                let message =
                    "`writable` is not needed in a `struct`: the field can be changed anyway";
                self.error(span, message);
            }
            if field.name == "with" {
                let message = "a struct already has `with`, choose another name for the field";
                self.error(field.span, message);
            }
        }
    }

    /// A struct lies right in the field, so inside itself it would take infinitely much space. We
    /// go without recursion: a chain of structs in a file may be of any length.
    pub fn check_nested_structs(&mut self, items: &[Item]) {
        let structs: Vec<(ClassId, &Class)> = items
            .iter()
            .filter_map(|item| match item {
                Item::Class(id, class) if class.kind == ClassKind::Struct => Some((*id, *class)),
                _ => None,
            })
            .collect();
        let numbers = structs.iter().enumerate();
        let numbers: HashMap<ClassId, usize> = numbers.map(|(n, (id, _))| (*id, n)).collect();
        // Types whose values lie right in the struct, with their bodies and the places where they are
        // written.
        let mixins = self.mixins.clone();
        let direct = structs.iter().map(|(id, class)| {
            let own = class.fields.iter();
            let mut fields: Vec<_> = own
                .map(|field| (&field.ty, self.classes[*id].scope, field.ty.span))
                .collect();
            let next = |id: &ClassId| self.classes[*id].parent;
            let line = std::iter::successors(self.classes[*id].parent, next);
            for link in line.filter_map(|id| self.classes[id].link.as_ref()) {
                let scope = self.classes[link.mixin].scope;
                let own = mixins[&link.mixin].fields.iter();
                fields.extend(own.map(|field| (&field.ty, scope, link.place)));
            }
            let mut found = Vec::new();
            for (ty, scope, span) in fields {
                let mut paths = Vec::new();
                let held = |path: &[String]| self.held_params(scope, path);
                direct_types(ty, &held, &mut paths);
                found.extend(paths.into_iter().map(|path| (path, scope, span)));
            }
            found
        });
        let direct: Vec<Vec<(&[String], ScopeId, Span)>> = direct.collect();
        let mut seen = vec![false; structs.len()];
        let mut around = vec![false; structs.len()];
        for first in 0..structs.len() {
            // The struct and the number of its type from `direct` that we look at next.
            let mut path = vec![(first, 0)];
            while let Some((number, next)) = path.last_mut() {
                let number = *number;
                if *next == 0 {
                    if seen[number] {
                        path.pop();
                        continue;
                    }
                    around[number] = true;
                }
                let Some((path_in, scope, span)) = direct[number].get(*next) else {
                    seen[number] = true;
                    around[number] = false;
                    path.pop();
                    continue;
                };
                *next += 1;
                let inner = self.find_type(*scope, path_in);
                // An `enum` variant lies separately, like an object of a class.
                let Some(Named::Class(inner)) = inner else {
                    continue;
                };
                let Some(inner) = numbers.get(&inner) else {
                    continue;
                };
                if around[*inner] {
                    let message = format!(
                        "struct `{}` ends up inside itself. Make it a `class` or \
                         put it into an array",
                        self.classes[structs[*inner].0].name
                    );
                    self.error(*span, message);
                } else {
                    path.push((*inner, 0));
                }
            }
        }
    }

    /// Which parameters of the struct have values right in it.
    fn held_params(&self, scope: ScopeId, path: &[String]) -> Vec<bool> {
        let Some(Named::Class(id)) = self.find_type(scope, path) else {
            return Vec::new();
        };
        if self.classes[id].kind != ClassKind::Struct {
            return Vec::new();
        }
        let held = self.direct_params(id);
        let params = self.classes[id].params.iter();
        params.map(|param| held.contains(param)).collect()
    }

    /// `info` is the description of the class together with the parent fields.
    fn check_method(&mut self, class: &Class, info: &ClassInfo, method: &Method) {
        let def = &method.def;
        self.check_raises(self.classes[info.id].scope, &def.raises);
        let is_called_silently = ["to_s", "hash", "==", "<=>", "[]="].contains(&def.name.as_str())
            || def.name.ends_with('=') && !is_operator(&def.name);
        if let Some(raised) = def.raises.first()
            && is_called_silently
            && !method.on_class
        {
            let message = format!(
                "`{}` cannot have `raises`: nobody expects an error where it is called. \
                 Catch the error inside",
                def.name
            );
            self.type_error(raised.span, message);
        }
        if class.kind == ClassKind::Actor && !method.on_class {
            self.check_actor_params(def);
            self.check_hook(def);
            self.check_event(self.classes[info.id].scope, def);
        }
        let rest = def.params.iter().find(|param| param.rest);
        let fixed = is_operator(&def.name)
            || def.name.ends_with('=')
            || ["to_s", "hash"].contains(&def.name.as_str());
        if let Some(rest) = rest.filter(|_| fixed && !method.on_class) {
            let message = format!("`{}` cannot have a parameter with `*`", def.name);
            self.error(rest.span, message);
            return;
        }
        if method.on_class && is_operator(&def.name) {
            let message = "only an object can have an operator, do not write `self.` before it";
            self.error(method.span, message);
        } else if method.on_class && def.name.ends_with('=') {
            let message = "only an object can have a setter, do not write `self.` before it";
            self.error(method.span, message);
        } else if is_operator(&def.name) {
            self.check_operator(method);
        } else if def.name == "new" && method.on_class && class.kind == ClassKind::Class {
            // `check_own_new` looks at it when all types are known.
        } else if def.name == "new" {
            let message = match class.kind {
                ClassKind::Actor => "an actor has no `new`, it is started with `spawn`",
                ClassKind::Struct => "a struct already has `new`, it is created automatically",
                ClassKind::Class | ClassKind::Error | ClassKind::Mixin => {
                    "a class already has `new`, it is created automatically"
                }
            };
            self.error(method.span, message);
        } else if method.on_class && def.name == "spawn" && class.kind == ClassKind::Actor {
            let message = "an actor already has `spawn`, it is created automatically";
            self.error(method.span, message);
        } else if method.on_class && def.name == "at" && info.keyed.is_some() {
            let message = "an actor with a `key` already has `at`, it is created automatically";
            self.error(method.span, message);
        } else if method.on_class {
            // Other names do not clash with fields and methods of the object.
        } else if def.name == "with" && class.kind == ClassKind::Struct && !class.is_wrapper {
            let message = "a struct already has `with`, it is created automatically";
            self.error(method.span, message);
        } else if let Some(name) = def.name.strip_suffix('=') {
            let field = info.visible_field(name);
            if info.is_wrapper && name == VALUE {
                self.error(method.span, crate::ir::never_written(&info.name));
                return;
            }
            if field.is_some_and(|field| info.fields[field].lazy) {
                let message = format!(
                    "`{name}` is a `lazy` field, it cannot have a setter: from outside it is only \
                     read"
                );
                self.error(method.span, message);
                return;
            }
            self.check_setter(name, def, method.span);
            let Some(field) = field else {
                return;
            };
            // The modifier cannot be removed from a repeated parent field.
            let written = class.fields.iter().find(|field| field.name == name);
            if let Some((Mark::Writable, span)) = written.and_then(|field| field.mark)
                && info.fields[field].owner == info.id
                && method.private.is_none()
                && class.kind == ClassKind::Class
            {
                let message =
                    format!("field `{name}` has a public setter, so `writable` is not needed here");
                self.error(span, message);
            }
            if let Some(param) = def.params.iter().find(|param| param.name == name) {
                let message = format!(
                    "`{name}` is the field itself, choose another name for the setter parameter"
                );
                self.error(param.span, message);
            }
        } else if def.name == "to_s" {
            self.check_to_s(method);
        } else if def.name == "hash" {
            self.check_hash(method);
        } else if info.visible_field(&def.name).is_some() && !def.params.is_empty() {
            let message = format!("`{0}` is a field, its getter has no parameters", def.name);
            self.error(method.span, message);
        }
    }

    /// Only copies come to an actor, and neither a block nor a `borrow` can be copied.
    fn check_actor_params(&mut self, def: &Def) {
        for param in &def.params {
            let message = if param.block {
                "a method of an actor cannot take a block, take a lambda: `f : (Int) -> Int`"
            } else if param.borrow.is_some() {
                "a method of an actor cannot have `borrow`: everything that comes to an actor is \
                 copied"
            } else {
                continue;
            };
            self.error(param.span, message);
        }
    }

    fn check_setter(&mut self, name: &str, def: &Def, span: Span) {
        match def.params.as_slice() {
            [param] if !param.block => {
                if let Some(default) = &param.default {
                    let message = "a setter parameter cannot have a default value";
                    self.error(default.span, message);
                }
            }
            _ => {
                let message =
                    format!("a setter must have one parameter: `def {name}=(value : Type)`");
                self.error(span, message);
            }
        }
        if let Some(result) = &def.result {
            self.error(result.span, "a setter has no result type");
        }
    }

    fn check_operator(&mut self, method: &Method) {
        let def = &method.def;
        let name = def.name.as_str();
        if let Some(word) = self.hiding_word(method) {
            let message = format!("operator `{name}` cannot be `{word}`");
            self.error(method.span, message);
        }
        for param in &def.params {
            if param.block {
                self.error(param.span, "an operator cannot have a block");
            } else if let Some(default) = &param.default {
                let message = "an operator parameter cannot have a default value";
                self.error(default.span, message);
            }
        }
        let count = def.params.len();
        let problem = match name {
            "[]" if count == 0 => Some("`[]` needs at least one parameter".into()),
            "[]=" if count < 2 => {
                Some("`[]=` needs at least two parameters: an index and the new value".into())
            }
            "[]" | "[]=" => None,
            _ if count != 1 => Some(format!(
                "operator `{name}` must have one parameter: `def {name}(other : Type)`"
            )),
            _ => None,
        };
        if let Some(message) = problem {
            self.error(method.span, message);
        }
        let need = match name {
            "==" => Some("Bool"),
            "<=>" => Some("Int"),
            _ => None,
        };
        match (&def.result, need) {
            (Some(ty), _) if name == "[]=" => self.error(ty.span, "`[]=` has no result type"),
            (Some(ty), Some(need)) if !is_named(ty, need) => {
                let message = format!("`{name}` returns `{need}`, write `: {need}`");
                self.error(ty.span, message);
            }
            (None, Some(need)) => {
                let message = format!("`{name}` needs a result type, write `: {need}`");
                self.error(method.span, message);
            }
            (None, None) if !["<<", "[]="].contains(&name) => {
                let message = format!("`{name}` needs a result type: `def {name}(...) : Type`");
                self.error(method.span, message);
            }
            _ => {}
        }
    }

    fn check_to_s(&mut self, method: &Method) {
        let def = &method.def;
        if let Some(word) = self.hiding_word(method) {
            let message = format!("`to_s` is needed for output, it cannot be `{word}`");
            self.error(method.span, message);
        }
        if !def.params.is_empty() {
            self.error(method.span, "`to_s` has no parameters");
        }
        match &def.result {
            Some(ty) if is_named(ty, "String") => {}
            Some(ty) => self.error(ty.span, "`to_s` returns a string, write `: String`"),
            None => {
                let message = "`to_s` needs a result type: `def to_s : String`";
                self.error(method.span, message);
            }
        }
    }

    fn check_hash(&mut self, method: &Method) {
        let def = &method.def;
        if let Some(word) = self.hiding_word(method) {
            let message = format!("keys are looked up by `hash`, it cannot be `{word}`");
            self.error(method.span, message);
        }
        if !def.params.is_empty() {
            self.error(method.span, "`hash` has no parameters");
        }
        match &def.result {
            Some(ty) if is_named(ty, "Int") => {}
            Some(ty) => self.error(ty.span, "`hash` returns `Int`, write `: Int`"),
            None => {
                let message = "`hash` needs a result type: `def hash : Int`";
                self.error(method.span, message);
            }
        }
    }

    /// Keys are looked up by `hash` and compared through `==`: if only `==` is own, an equal key
    /// will not be found.
    fn check_equality(&mut self, class: &Class) {
        let own = |name: &str| {
            let mut methods = class.methods.iter();
            methods.find(|method| !method.on_class && method.def.name == name)
        };
        if let (Some(equal), None) = (own("=="), own("hash")) {
            let message = "`==` needs its own `hash` with it, write `def hash : Int` next to it";
            self.error(equal.span, message);
        }
    }
}

fn is_named(ty: &Type, name: &str) -> bool {
    match &ty.kind {
        TypeKind::Named { path, args } => args.is_empty() && *path == [name],
        _ => false,
    }
}

/// Names of the types whose values lie right in the field, without repeats. An array and a lambda
/// keep them separately, but a tuple does not.
/// `held` tells which types in parentheses lie right in the struct too: `value : T`.
fn direct_types<'t>(
    ty: &'t Type,
    held: &dyn Fn(&[String]) -> Vec<bool>,
    found: &mut Vec<&'t [String]>,
) {
    match &ty.kind {
        TypeKind::Named { path, args } => {
            if !found.contains(&path.as_slice()) {
                found.push(path);
            }
            if args.is_empty() {
                return;
            }
            for (arg, _) in args.iter().zip(held(path)).filter(|(_, held)| *held) {
                direct_types(arg, held, found);
            }
        }
        TypeKind::Optional(ty) => direct_types(ty, held, found),
        TypeKind::Tuple(parts) => {
            for part in parts {
                direct_types(part, held, found);
            }
        }
        _ => {}
    }
}

/// A method that every object has, even if it was not written.
fn common(name: &str, object: VarId) -> Option<InstrKind> {
    match name {
        "to_s" => Some(InstrKind::Text(object)),
        "hash" => Some(InstrKind::Hash(object)),
        _ => None,
    }
}

/// Whether it is an integer that `Float` cannot hold.
pub fn is_inexact(value: &Expr) -> bool {
    let number = match &value.kind {
        ExprKind::Unary {
            op: Op::Minus,
            value,
        } => &value.kind,
        kind => kind,
    };
    matches!(number, ExprKind::Int(value) if (*value as f64) as u128 != u128::from(*value))
}

impl Builder<'_> {
    // Names inside a class

    fn own_class(&self) -> Option<Rc<ClassInfo>> {
        self.class.map(|id| self.cx.classes[id].clone())
    }

    pub fn own_field(&self, name: &str) -> Option<OwnField> {
        self.class_field(name).filter(|_| self.object)
    }

    /// The type of the place for the value in `x.name = ...`.
    pub fn written_to(&self, class: &ClassInfo, name: &str) -> Option<Ty> {
        let (ty, is_dynamic) = class.written_to(name)?;
        Some(self.seen_type(ty, is_dynamic))
    }

    /// A visible field of the class, even if there is no object here.
    pub fn class_field(&self, name: &str) -> Option<OwnField> {
        let class = self.class?;
        let info = &self.cx.classes[class];
        let id = info.visible_field(name)?;
        let field = &info.fields[id];
        Some(OwnField {
            parent: (!field.own).then_some(field.owner),
            name: field.name.clone(),
            class,
            id,
            hint: self.seen_type(field.ty, field.is_dynamic),
        })
    }

    pub fn own_method(&self, name: &str) -> Option<Rc<Signature>> {
        let info = &self.cx.classes[self.class?];
        // Nothing can be above a type that is not a class, so its method is known at once.
        if let Some(host) = self.extended_host()
            && info.knows(name)
            && let Some(method) = self.cx.classes[host].method(name)
            && info.sees_method(method)
        {
            return self.object.then(|| self.seen(name, &method.signature));
        }
        if let Some((_, method)) = self.promised(name) {
            return self.object.then(|| method.signature.clone());
        }
        let method = info.visible_method(name);
        let method = method.or_else(|| self.cx.only_abstract(info, name))?;
        self.object.then(|| self.seen(name, &method.signature))
    }

    /// The rules of the class for a bare name. Fields and methods of the object of this code have
    /// already been checked.
    pub fn class_rule(&self, name: &str) -> Option<ClassRule> {
        let id = self.class?;
        let info = &self.cx.classes[id];
        let method = info.visible_class_method(name);
        let field = self.class_field(name).is_some();
        if self.object {
            let method = method.filter(|_| !field)?;
            return Some(ClassRule::Wrong(self.through_class(method)));
        }
        if name == "new" || name == info.maker() || method.is_some() {
            return Some(ClassRule::Call(id));
        }
        let what = if field {
            "a field"
        } else if info.visible_method(name).is_some() {
            "an object method"
        } else {
            return None;
        };
        let message = format!("`{name}` is {what}, but {}", self.no_object());
        Some(ClassRule::Wrong(message))
    }

    /// Why `def self.` cannot be called on an object.
    fn through_class(&self, method: &MethodInfo) -> String {
        let (name, class) = (&method.name, &self.cx.classes[method.from].name);
        format!("`{name}` is a class method, write `{class}.{name}`")
    }

    /// The code is in a class but has no object.
    fn no_object(&self) -> &'static str {
        if self.def.is_some() {
            "there is no object in `def self.`"
        } else {
            "there is no object in the value of a constant"
        }
    }

    /// The error in an assignment to the name of a field where there is no object.
    pub fn assign_without_object(&self, target: &Expr, name: &str) -> Option<String> {
        if self.object || self.class_field(name).is_none() {
            return None;
        }
        if matches!(target.kind, ExprKind::Name(_)) {
            let no_object = self.no_object();
            return Some(format!(
                "`{name}` is a field, but {no_object}. Choose another name for the variable"
            ));
        }
        self.is_param(name).then(|| {
            format!(
                "`{name}` is a parameter here, it cannot be changed. Create a variable with \
                     another name"
            )
        })
    }

    /// Whether subclasses have their own method with this name. In the console a subclass may
    /// appear later, so there it is any name it could override.
    fn is_overridden(&self, name: &str) -> bool {
        let Some(class) = self.class.map(|id| &self.cx.classes[id]) else {
            return false;
        };
        if class.extension.is_some() || self.extended_host().is_some() {
            return false;
        }
        if class.overridden.contains(name)
            || self.cx.only_abstract(class, name).is_some()
            || self.promised(name).is_some()
        {
            return true;
        }
        self.cx.in_console
            && class.kind == ClassKind::Class
            && class.hidden == Hidden::No
            && class.is_open(name)
    }

    /// The error if this code does not see the method: it is `internal` in another package.
    fn closed_method(&self, method: &MethodInfo) -> Option<String> {
        let owner = method.signature.internal.as_ref();
        let owner = owner.filter(|owner| **owner != self.package())?;
        let class = self.cx.classes[method.owner].title();
        Some(crate::internal_method(&method.name, &class, owner))
    }

    /// The error about a `private` method of an ancestor.
    pub fn hidden_method(&self, name: &str) -> Option<String> {
        let info = &self.cx.classes[self.class?];
        let method = if self.object {
            info.method(name)
        } else {
            info.class_method(name)
        };
        let method = method.filter(|m| info.knows(name) && !info.sees_method(m))?;
        let owner = self.cx.classes[method.owner].title();
        if info.is_closed(method) {
            return self.closed_method(method);
        }
        Some(format!(
            "`{name}` is a `private` method of {owner}, it is not visible to a subclass"
        ))
    }

    /// The error about a `private` field or method of an ancestor.
    pub fn hidden(&self, name: &str) -> Option<String> {
        if let Some(message) = self.hidden_method(name) {
            return Some(message);
        }
        let info = &self.cx.classes[self.class?];
        let is_seen = self.object && info.knows(name);
        let field = &info.fields[info.field(name).filter(|_| is_seen)?];
        if info.sees_field(field) {
            return None;
        }
        let owner = self.cx.classes[field.owner].title();
        Some(format!(
            "`{name}` is a `private` field of {owner}, it is not visible to a subclass"
        ))
    }

    /// The name of a public parent field is taken: `what` cannot be called that.
    pub fn check_name(&mut self, name: &str, span: Span, what: &str) {
        if name != "_"
            && let Some(parent) = self.class_field(name).and_then(|field| field.parent)
        {
            let parent = self.cx.classes[parent].title();
            let message =
                format!("`{name}` is a field of {parent}, choose another name for {what}");
            self.cx.error(span, message);
        }
    }

    pub fn in_struct(&self) -> bool {
        let class = self.class.map(|id| &self.cx.classes[id]);
        class.is_some_and(|class| class.kind == ClassKind::Struct)
    }

    /// Whether `self` can be written here.
    pub fn has_self(&self) -> bool {
        self.object && self.default_of.is_none() && !self.in_group()
    }

    pub fn self_value(&mut self, span: Span) -> VarId {
        if self.has_self() {
            let object = self.object(span);
            let link = self.class.and_then(|id| self.cx.classes[id].link.clone());
            let value = if self.in_struct() {
                self.emit(InstrKind::Copy(object), span)
            } else if link.is_some() {
                self.emit(InstrKind::Move(object), span)
            } else {
                return object;
            };
            // The same type as when the mixin was checked by itself.
            if let Some(link) = link {
                self.f.vars[value].ty = Ty::Mixin(link.mixin);
            }
            return value;
        }
        let message = if self.default_of.is_some() {
            "there is no `self` in the value of a field: the object is not ready yet".to_string()
        } else if self.class.is_some() && !self.in_group() {
            format!("`self` is not allowed here: {}", self.no_object())
        } else {
            "`self` is only allowed in methods of a class".to_string()
        };
        self.cx.error(span, message);
        self.emit(InstrKind::Nil, span)
    }

    /// The object in whose class the code is written. In a struct it is the place where it lies.
    pub fn object(&mut self, span: Span) -> VarId {
        let (level, id, cell) = match self.local(SELF) {
            Some((level, LocalKind::Var { id, cell, .. })) => (level, *id, *cell),
            _ => unreachable!("inside a class there is always `self`"),
        };
        if level == 0 && !cell {
            if self.extends_struct() {
                return self.emit(InstrKind::Copy(id), span);
            }
            return id;
        }
        let mut read = self.read(level, id, cell, span);
        if self.in_struct() {
            read = InstrKind::Place(Box::new(read));
        }
        self.emit(read, span)
    }

    // Fields

    /// In the default value of a field only the fields above are visible, and without `lazy` ones.
    fn check_field(&mut self, field: &OwnField, span: Span) {
        let Some(current) = self.default_of else {
            return;
        };
        let class = &self.cx.classes[field.class];
        if class.fields[field.id].lazy {
            let message = format!(
                "field `{}` is `lazy`, it is not allowed in the value of another field: the object \
                 is not ready yet",
                field.name
            );
            self.cx.error(span, message);
            return;
        }
        let is_same = field.id == current;
        let wanted = &class.fields[field.id];
        if class.fields[current].turn.is_late() && !is_same {
            return;
        }
        if wanted.turn.is_late() && !is_same {
            // `check_message` has told about it at `message` itself.
            if !wanted.own {
                let message = "field `message` has no value here yet: an error that repeats it \
                               gives it the value last";
                self.cx.error(span, message);
            }
            return;
        }
        if field.id < current {
            return;
        }
        let current = &class.fields[current];
        let reason = if current.owner != class.id && class.fields[field.id].owner == class.id {
            format!("parent field `{}` gets its value earlier", current.name)
        } else {
            "only fields declared above are visible".to_string()
        };
        let message = format!("field `{}` has no value here yet: {reason}", field.name);
        self.cx.error(span, message);
    }

    /// The instruction that reads an own field.
    pub fn field(&mut self, field: &OwnField, span: Span) -> InstrKind {
        self.check_field(field, span);
        InstrKind::Field {
            object: self.object(span),
            class: field.class,
            field: field.id,
        }
    }

    /// A parent field before a dot, `[ ]` or `<<`.
    pub fn parent_place(&mut self, field: &OwnField, span: Span) -> VarId {
        self.check_field(field, span);
        let place = InstrKind::ParentPlace {
            object: self.object(span),
            class: field.class,
            field: field.id,
        };
        self.emit(place, span)
    }

    pub fn read_field(&mut self, field: &OwnField, span: Span) -> VarId {
        let read = self.field(field, span);
        self.emit(read, span)
    }

    /// In a lambda `self` of a struct is a copy: a write to its field would be lost.
    fn check_snapshot(&mut self, field: &OwnField, span: Span) {
        if self.in_struct()
            && (matches!(self.place, Place::Lambda) || self.stop.is_some_and(Point::is_in_lambda))
        {
            let message = format!(
                "field `{}` cannot be changed in a lambda: the lambda sees a copy of the struct",
                field.name
            );
            self.cx.error(span, message);
        }
    }

    /// `count = 5`, `count += 1` and `count ??= 1`, where `count` is a field.
    pub fn assign_field(
        &mut self,
        field: &OwnField,
        place: Span,
        op: Op,
        value: &Expr,
        span: Span,
    ) -> VarId {
        if let Some(message) = self.never_written() {
            self.cx.error(place, message);
            return self.value(value);
        }
        self.check_snapshot(field, place);
        let value = if op == Op::Assign {
            self.check_field(field, place);
            self.value_as(value, field.hint)
        } else {
            let old = self.read_field(field, place);
            if op == Op::CoalesceAssign {
                return self.or_else(old, place, None, |b| {
                    let value = b.value_as(value, field.hint);
                    b.write_field(field, value, span);
                    value
                });
            }
            self.combine(op, old, value, span)
        };
        self.write_field(field, value, span);
        value
    }

    fn write_field(&mut self, field: &OwnField, value: VarId, span: Span) {
        self.check_key_write(field, span);
        let write = InstrKind::SetField {
            object: self.object(span),
            class: field.class,
            field: field.id,
            value,
        };
        self.emit(write, span);
    }

    /// `x.name = 5`, `x.name += 1` and `x.name ??= 1`. The value is what is written on the right,
    /// not what the setter wrote.
    pub fn assign_name(
        &mut self,
        object: &Expr,
        name: &str,
        place: Span,
        op: Op,
        value: &Expr,
        span: Span,
    ) -> VarId {
        if matches!(object.kind, ExprKind::SelfRef) && self.has_self() && self.extended().is_none()
        {
            return self.assign_self(name, place, op, value, span);
        }
        if let Some(Named::Const(_)) = self.named(object) {
            let constant = path(object);
            let message =
                format!("constant `{constant}` cannot be changed, neither can its fields");
            self.cx.error(place, message);
            return self.value(value);
        }
        let written = object;
        let object = self.place(object);
        self.check_table_copy(written, object, place);
        let literal = self.literal(value);
        let write = |b: &mut Self, value: VarId, literal: Literal| {
            let write = InstrKind::SetName {
                object,
                name: name.into(),
                value,
                literal,
            };
            b.emit(write, place);
            value
        };
        let class = self.typed_class(object, span);
        let hint = class.and_then(|id| self.written_to(&self.cx.classes[id], name));
        // Such an integer stays as it is, and then its type is wrong.
        let hint = hint.filter(|_| !is_inexact(value)).unwrap_or_default();
        if op == Op::Assign {
            let setter = class.and_then(|id| self.cx.classes[id].setter(name));
            let new = if setter.is_some_and(|setter| setter.lends_first()) {
                self.lent_value(value, hint, true)
            } else {
                self.looked_up_value(value, hint, &setter_name(name))
            };
            return write(self, new, literal);
        }
        let read = InstrKind::Method {
            receiver: object,
            name: name.into(),
            args: Vec::new(),
            written: Written::default(),
            block: None,
        };
        let old = self.emit(read, place);
        if op == Op::CoalesceAssign {
            return self.or_else(old, place, None, |b| {
                let new = b.value_as(value, hint);
                write(b, new, literal)
            });
        }
        let new = self.combine(op, old, value, span);
        write(self, new, Literal::Other)
    }

    /// `self.name = 5`: the setter or the field is known in advance.
    fn assign_self(&mut self, name: &str, place: Span, op: Op, value: &Expr, span: Span) -> VarId {
        let class = self.own_class().expect("`self` is only allowed in a class");
        let setter_name = setter_name(name);
        let setter = self.own_method(&setter_name);
        let field = self.own_field(name);
        let problem = match (&setter, &field) {
            (Some(_), _) => None,
            (None, Some(_)) => self.hidden_method(&setter_name),
            (None, None) => {
                let hidden = self.hidden_method(&setter_name);
                let unknown = || format!("{} has no field or setter `{name}`", class.title());
                Some(hidden.or_else(|| self.hidden(name)).unwrap_or_else(unknown))
            }
        };
        let problem = match self.never_written() {
            Some(message) if setter.is_none() && field.is_some() => Some(message),
            _ => problem,
        };
        if let Some(message) = problem {
            self.cx.error(place, message);
            return self.value(value);
        }
        if let (None, Some(field)) = (&setter, &field) {
            self.check_snapshot(field, place);
        }
        let hint = match (&setter, &field) {
            (Some(setter), _) => setter.params.first().map(|param| param.ty),
            (None, field) => field.as_ref().map(|field| field.hint),
        };
        let hint = hint.unwrap_or_default();
        if op == Op::Assign {
            let lent = setter.as_ref().is_some_and(|setter| setter.lends_first());
            let value = self.lent_value(value, hint, lent);
            return self.write_self(name, setter.as_deref(), field.as_ref(), value, place);
        }
        let old = self.self_call(name, &[], None, place);
        if op == Op::CoalesceAssign {
            return self.or_else(old, place, None, |b| {
                let value = b.value_as(value, hint);
                b.write_self(name, setter.as_deref(), field.as_ref(), value, place)
            });
        }
        let value = self.combine(op, old, value, span);
        self.write_self(name, setter.as_deref(), field.as_ref(), value, place)
    }

    /// The error about a write to the only field, if this is the text of `struct OrderId(Int)`.
    fn never_written(&self) -> Option<String> {
        let class = &self.cx.classes[self.class?];
        class
            .is_wrapper
            .then(|| crate::ir::never_written(&class.name))
    }

    /// Writes a ready value to `self.name`.
    fn write_self(
        &mut self,
        name: &str,
        setter: Option<&Signature>,
        field: Option<&OwnField>,
        value: VarId,
        place: Span,
    ) -> VarId {
        if self.is_overridden(&setter_name(name)) {
            let object = self.object(place);
            let write = InstrKind::SetName {
                object,
                name: name.into(),
                value,
                // The type has already been applied: a subclass has the same one.
                literal: Literal::Other,
            };
            self.emit(write, place);
            return value;
        }
        match (setter, field) {
            (Some(setter), _) => {
                if let Some(param) = setter.params.first() {
                    let at = self.f.places.get(&value).copied().unwrap_or(place);
                    self.expect_in(&format!("field `{name}`: "), param.ty, value, at);
                }
                let object = self.object(place);
                self.call_setter(setter, object, value, place);
            }
            (None, Some(field)) => self.write_field(field, value, place),
            (None, None) => unreachable!("this has already been checked"),
        }
        value
    }

    fn call_setter(&mut self, setter: &Signature, object: VarId, value: VarId, span: Span) {
        let call = InstrKind::Call {
            func: setter.id,
            args: vec![object, value],
            block: None,
        };
        self.emit(call, span);
    }

    // Calls

    /// `self.name`, `self.rename("x")`: everything is checked before the run.
    pub fn self_call(
        &mut self,
        name: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        if let Some(signature) = self.own_method(name) {
            return self.call_method(name, &signature, args, block, span);
        }
        if let Some(message) = self.hidden_method(name) {
            self.cx.error(span, message);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        if self.own_library(name) {
            return self.library_call(name, args, block, span);
        }
        let plain = args.is_empty() && block.is_none();
        let field = self.own_field(name);
        if let (Some(field), true) = (&field, plain) {
            let value = if self.is_overridden(name) {
                self.call_later(name, Vec::new(), &[], None, None, span)
            } else {
                self.read_field(field, span)
            };
            return self.as_text_sees(name, value);
        }
        let is_common = name == "to_s" || name == "hash";
        if is_common && plain {
            let object = self.object(span);
            let kind = common(name, object).expect("the name has been checked");
            return self.emit(kind, span);
        }
        if name == "with" && self.in_struct() && self.never_written().is_none() {
            return self.self_with(args, block, span);
        }
        if self.extended().is_some() || self.sees_extension(name) {
            if let Some(message) = self.closed_in_type(name) {
                self.cx.error(span, message);
                self.check_rest(name, args, block);
                return self.emit(InstrKind::Nil, span);
            }
            let hint = std::mem::take(&mut self.f.call_place);
            let object = self.object(span);
            return self.object_call(None, object, (name, args, block), hint, span);
        }
        let message = if field.is_some() {
            no_field_args(name)
        } else if is_common {
            format!("`{name}` takes no arguments and no block")
        } else if let Some(message) = self.hidden(name) {
            message
        } else {
            let class = self.own_class().expect("`self` is only allowed in a class");
            if let Some(method) = class.visible_class_method(name) {
                self.through_class(method)
            } else if is_by_name(name) {
                only_dynamic(name)
            } else {
                let hint = self.no_abstract(name).unwrap_or_default() + &bang_hint(name);
                format!("{} has no field or method `{name}`{hint}", class.title())
            }
        };
        self.cx.error(span, message);
        self.check_rest(name, args, block);
        self.emit(InstrKind::Nil, span)
    }

    /// Whether the object has this method from `Enumerable`.
    pub fn own_library(&self, name: &str) -> bool {
        let class = self.class.filter(|_| self.object);
        class.is_some_and(|id| self.cx.classes[id].has_library(name))
    }

    /// `map { ... }` or `self.map { ... }` in a class with `Enumerable`.
    pub fn library_call(
        &mut self,
        name: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        if self.default_of.is_some() {
            let message = format!(
                "method `{name}` cannot be called in the value of a field: the object is not ready \
                 yet"
            );
            self.cx.error(span, message);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        let hint = std::mem::take(&mut self.f.call_place);
        let object = self.object(span);
        self.object_call(None, object, (name, args, block), hint, span)
    }

    /// `self.with(x: 5)`: the names of fields are checked before the run.
    fn self_with(&mut self, args: &[Arg], block: Option<&BlockArg>, span: Span) -> VarId {
        let class = self.own_class().expect("`self` is only allowed in a class");
        let receiver = self.object(span);
        let mut values = Vec::new();
        for arg in args {
            let label = arg.name.as_ref().map(|label| &*label.name);
            let field = label.and_then(|name| class.field(name));
            let hint = field.map(|id| &class.fields[id]);
            let hint = hint.map(|field| self.seen_type(field.ty, field.is_dynamic));
            values.push(self.value_as(&arg.value, hint.unwrap_or_default()));
            let problem = match (label, field) {
                (None, _) => "`with` needs the name of a field: `name: value`".into(),
                (Some(name), None) => format!("{} has no field `{name}`", class.title()),
                (Some(_), Some(_)) => continue,
            };
            self.cx.error(arg.value.span, problem);
        }
        if let Some(block) = block {
            self.method_block("with", Some(block));
            self.no_block("with", block);
        }
        let call = InstrKind::Method {
            receiver,
            name: "with".into(),
            args: values,
            written: self.written(args),
            block: None,
        };
        self.emit(call, span)
    }

    /// Looks for errors in the arguments of a call that has already failed.
    pub fn check_rest(&mut self, name: &str, args: &[Arg], block: Option<&BlockArg>) {
        for arg in args {
            self.value(&arg.value);
        }
        self.method_block(name, block);
    }

    /// An own method by its bare name or through `self`.
    pub fn call_method(
        &mut self,
        name: &str,
        signature: &Signature,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        if self.default_of.is_some() {
            let message = format!(
                "method `{name}` cannot be called in the value of a field: the object is not ready \
                 yet"
            );
            self.cx.error(span, message);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        if let Some(message) = self.closed_hook(name) {
            self.check_rest(name, args, block);
            if self.is_dynamic {
                let text = self.emit(InstrKind::Str(message.into()), span);
                return self.emit(InstrKind::Wrong(text, crate::Wrong::Method), span);
            }
            self.cx.error(span, message);
            return self.emit(InstrKind::Nil, span);
        }
        let object = self.object(span);
        // `Text` checks that a string was returned, and `Hash` that an integer was returned.
        if args.is_empty()
            && block.is_none()
            && let Some(kind) = common(name, object)
        {
            return self.emit(kind, span);
        }
        // `Method` checks the same if there only seem to be arguments: `self.to_s(*[])`.
        let is_common = common(name, object).is_some() && args.iter().any(Arg::is_splat);
        if !self.is_overridden(name) && !is_common {
            let value = self.call_function(name, signature, Some(object), args, block, span);
            return self.as_text_sees(name, value);
        }
        let place = std::mem::take(&mut self.f.call_place);
        let mut infer = Infer::new(signature);
        let (values, block) = if let Some(infer) = &mut infer {
            let values = self.generic_args(signature, args, infer);
            let known = infer.signature(&self.cx.types, signature);
            let ready = ReadyArgs {
                values,
                infer,
                whole: signature,
            };
            let values = self
                .arguments(name, &known, args, Some(ready), None, span)
                .written;
            let any = self.block_result(infer, signature, place);
            (values, self.passed_block(name, &known, block, any, span))
        } else {
            let values = self
                .arguments(name, signature, args, None, None, span)
                .written;
            (
                values,
                self.passed_block(name, signature, block, None, span),
            )
        };
        let found = infer.map(|infer| self.finish_infer(infer, signature, place, span));
        let value = self.call_later(name, values, args, block, found, span);
        self.as_text_sees(name, value)
    }

    /// A call on `self` for which the method or getter is chosen at run time. `values` are the
    /// values of `args`.
    fn call_later(
        &mut self,
        name: &str,
        values: Vec<VarId>,
        args: &[Arg],
        block: Option<BlockSource>,
        found: Option<Found>,
        span: Span,
    ) -> VarId {
        let mut receiver = self.object(span);
        if let Some((mixin, _)) = self.promised(name) {
            receiver = self.emit(InstrKind::Move(receiver), span);
            self.f.vars[receiver].ty = Ty::Mixin(mixin);
        }
        let mut call = self.method_call(receiver, name, values, args, block);
        // Without `*` numbers for `Float` have already become floats and symbols variants: a
        // subclass has the same types.
        if let InstrKind::Method { written, .. } = &mut call {
            written.ints.clear();
            written.symbols.clear();
        }
        self.emit_typed_call(call, None, found, span)
    }

    /// The hint for `Http.get` when the nearest `Http` has no `get` and the one at the top has.
    pub fn advice_from_top(&self, near: Named, receiver: Option<&Expr>, name: &str) -> String {
        let path = receiver.and_then(path_names);
        path.and_then(|path| self.cx.function_from_top(self.scope, near, &path, name))
            .unwrap_or_default()
    }

    /// `User.new(...)` or `User.guest`. `receiver` is what is written before the dot.
    pub fn class_call(
        &mut self,
        id: ClassId,
        receiver: Option<&Expr>,
        (name, args, block): (&str, &[Arg], Option<&BlockArg>),
        span: Span,
    ) -> VarId {
        let class = self.cx.classes[id].clone();
        if class.kind == ClassKind::Mixin {
            self.cx.error(span, class.not_an_object());
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        if class.broken {
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        if class.single.is_some() {
            let message = format!(
                "`{0}` is a `single actor`, the language starts it itself. Call its methods: \
                 `{0}.name(...)`",
                class.name
            );
            self.cx.error(span, message);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        if class.keyed.is_some() && name == "at" {
            return self.at(id, &class, args, block, span);
        }
        if class.keyed.is_some() && ["new", "spawn"].contains(&name) {
            self.cx.error(span, class.only_by_key());
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        if name == "new" && class.kind == ClassKind::Actor {
            let name = &class.name;
            let message = format!("an actor has no `new`, start it like this: `{name}.spawn(...)`");
            self.cx.error(span, message);
            self.check_rest("new", args, block);
            return self.emit(InstrKind::Nil, span);
        }
        if name == "new" && class.own_new().is_some() {
            return self.call_own_new(id, &class, name, args, block, span);
        }
        if name != class.maker() {
            let method = class.class_method(name);
            let message = match method {
                Some(method) if let Some(message) = self.closed_method(method) => message,
                Some(method) if !method.private || self.text_class() == Some(method.owner) => {
                    let name = format!("{}.{name}", class.name);
                    let signature = &self.seen(&method.name, &method.signature);
                    self.f.of_class = Some(id);
                    return self.call_function(&name, signature, None, args, block, span);
                }
                Some(method) => {
                    let owner = self.cx.classes[method.owner].title();
                    format!(
                        "`{name}` is a `private` method of {owner}, it can be called only from the \
                         text of this class"
                    )
                }
                None if class.visible_method(name).is_some() => {
                    format!(
                        "`{name}` is an object method of {}, call it on an object",
                        class.title()
                    )
                }
                None if class.visible_field(name).is_some() => {
                    format!(
                        "`{name}` is a field of {}, read it from an object",
                        class.title()
                    )
                }
                None => {
                    let advice = self.advice_from_top(Named::Class(id), receiver, name);
                    let bang = bang_hint(name);
                    format!("{} has no method `{name}`{advice}{bang}", class.title())
                }
            };
            self.cx.error(span, message);
            self.check_rest(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        let new = format!("{}.{}", class.name, class.maker());
        let values = if class.is_wrapper {
            self.wrapped_arg(&class, &new, args, span)
        } else {
            self.new_args(&class, &new, args)
        };
        if let Some(block) = block {
            self.method_block(&new, Some(block));
            self.no_block(&new, block);
        }
        self.make(id, &class, values, span)
    }

    /// Values of fields by their names, and whether there are wrong ones. `new` is the name of the
    /// call for errors.
    pub fn new_args(
        &mut self,
        class: &ClassInfo,
        new: &str,
        args: &[Arg],
    ) -> (Vec<Option<VarId>>, bool) {
        let mut values: Vec<Option<VarId>> = vec![None; class.fields.len()];
        let mut wrong_args = false;
        for arg in args {
            wrong_args |= !self.new_arg(class, new, arg, &mut values);
        }
        (values, wrong_args)
    }

    /// The value in `OrderId.new(5)`: it is one and has no name.
    fn wrapped_arg(
        &mut self,
        class: &ClassInfo,
        new: &str,
        args: &[Arg],
        span: Span,
    ) -> (Vec<Option<VarId>>, bool) {
        if args.iter().any(Arg::is_splat) {
            self.no_splats(new, args);
            return (vec![None; class.fields.len()], true);
        }
        let problem = match args {
            [Arg { name: None, value }] => {
                let mut values = vec![None; class.fields.len()];
                let arg = Arg {
                    name: Some(Label {
                        name: VALUE.into(),
                        start: value.span.start,
                    }),
                    value: value.clone(),
                };
                let is_right = self.new_arg(class, new, &arg, &mut values);
                return (values, !is_right);
            }
            [
                Arg {
                    name: Some(_),
                    value,
                },
            ] => (
                value.span,
                format!("`{new}` takes a value without a name: `{new}(...)`"),
            ),
            [] => (span, format!("`{new}` needs a value: `{new}(...)`")),
            [_, second, ..] => {
                let count = args.len();
                let message = format!("`{new}` takes one value, got: {count}");
                (second.value.span, message)
            }
        };
        self.cx.error(problem.0, problem.1);
        for arg in args {
            self.value(&arg.value);
        }
        (vec![None; class.fields.len()], true)
    }

    /// Computes one of them. `false` if it is wrong.
    fn new_arg(
        &mut self,
        class: &ClassInfo,
        new: &str,
        arg: &Arg,
        values: &mut [Option<VarId>],
    ) -> bool {
        let label = arg.name.as_ref().map(|label| &*label.name);
        let field = label.and_then(|name| class.field(name));
        let written = label.and_then(|name| self.written_to(class, name));
        let is_loose = label.and_then(|name| class.written_to(name));
        let is_loose = is_loose.is_some_and(|(_, is_dynamic)| is_dynamic) && !self.is_dynamic;
        let value = self.value_as(&arg.value, written.unwrap_or_default());
        if is_loose {
            self.give_away(value, arg.value.span);
        } else if let (Some(name), Some(ty)) = (label, written) {
            let place = if class.is_wrapper {
                format!("`{new}`: ")
            } else {
                format!("field `{name}`: ")
            };
            self.expect_in(&place, ty, value, arg.value.span);
        }
        let problem = match (label, field) {
            (None, _) => format!("`{new}` needs the name of a field: `name: value`"),
            (Some(name), None) => format!("{} has no field `{name}`", class.title()),
            (Some(name), Some(id)) => match class.not_for_new(id) {
                None => {
                    values[id] = Some(value);
                    return true;
                }
                Some(what) => format!("field `{name}` is {what}, it is not passed to `{new}`"),
            },
        };
        self.cx.error(arg.value.span, problem);
        false
    }

    /// The object with these values.
    pub fn make(
        &mut self,
        id: ClassId,
        class: &ClassInfo,
        (values, wrong_args): (Vec<Option<VarId>>, bool),
        span: Span,
    ) -> VarId {
        // Any code from a dynamic file can raise an error.
        let is_foreign =
            !self.is_dynamic && class.kind != ClassKind::Error && self.cx.has_dynamic_code(id);
        self.f.is_making = is_foreign;
        let ready = self.create(id, class, values, wrong_args, span);
        self.f.is_making = false;
        ready
    }

    /// What an actor gets instead of these values: one copy for all of them, so what was shared
    /// stays shared.
    pub fn sent_all(&mut self, values: Vec<Option<VarId>>, span: Span) -> Vec<Option<VarId>> {
        let given: Vec<VarId> = values.iter().flatten().copied().collect();
        let mut copies = match given[..] {
            [] => Vec::new(),
            [one] => vec![self.emit(InstrKind::Message(one), span)],
            _ => {
                let count = given.len();
                let types = given.iter().map(|value| self.f.vars[*value].ty).collect();
                let ty = self.cx.types.tuple(types);
                let all = self.emit_typed(InstrKind::Tuple(given), ty, span);
                let all = self.emit(InstrKind::Message(all), span);
                let parts = (0..count).map(|index| InstrKind::Part {
                    value: all,
                    index,
                    from_end: false,
                });
                let parts: Vec<_> = parts.collect();
                parts
                    .into_iter()
                    .map(|part| self.emit(part, span))
                    .collect()
            }
        }
        .into_iter();
        let values = values.into_iter();
        let copied = values.map(|value| {
            value?;
            copies.next()
        });
        copied.collect()
    }

    /// The object itself. `values` are what the call gives for its fields.
    fn create(
        &mut self,
        id: ClassId,
        class: &ClassInfo,
        values: Vec<Option<VarId>>,
        wrong_args: bool,
        span: Span,
    ) -> VarId {
        if class.is_actor() {
            return self.spawn(id, class, values, wrong_args, span);
        }
        let new = format!("{}.{}", class.name, class.maker());
        let object = self.emit(InstrKind::New(id), span);
        let is_late = |field: &FieldId| class.fields[*field].turn.is_late();
        let mut fields: Vec<_> = values.into_iter().enumerate().collect();
        fields.sort_by_key(|(field, _)| is_late(field));
        for (field, value) in fields {
            let info = &class.fields[field];
            if info.lazy {
                continue;
            }
            let value = match (value, info.default) {
                (Some(value), _) => value,
                (None, Some(default)) => {
                    // Only `new` has the place and not the error itself: the code of the value will
                    // not change it.
                    let object = if class.kind == ClassKind::Error {
                        self.emit(InstrKind::Copy(object), span)
                    } else {
                        object
                    };
                    let call = InstrKind::Call {
                        func: default,
                        args: vec![object],
                        block: None,
                    };
                    let ty = if info.is_dynamic && !self.is_dynamic {
                        Ty::Dynamic
                    } else {
                        info.ty
                    };
                    self.emit_typed_call(call, Some(ty), None, span)
                }
                // Most likely the field is there, but its name is misspelled or missing.
                (None, None) if wrong_args => continue,
                (None, None) => {
                    let message = format!("missing field `{}` in the call to `{new}`", info.name);
                    self.cx.error(span, message);
                    continue;
                }
            };
            if let Some(setter) = class.setter(&info.name) {
                self.call_setter(setter, object, value, span);
            } else {
                let write = InstrKind::SetField {
                    object,
                    class: id,
                    field,
                    value,
                };
                self.emit(write, span);
            }
        }
        let ready = self.emit(InstrKind::Ready(object), span);
        if class.is_wrapper {
            // Nothing changes the value later, so this is the only check.
            for func in &class.invariants {
                let check = InstrKind::Call {
                    func: *func,
                    args: vec![ready],
                    block: None,
                };
                self.emit_typed_call(check, Some(Ty::Nil), None, span);
            }
        }
        ready
    }
}
