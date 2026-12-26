use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

pub use dzyga_syntax::ast::{Borrow, ClassKind, ContractKind, TimerWord};
use dzyga_syntax::{Sources, Span};

use crate::generics::{Classes, Enums, Params, made_id, made_number};
use crate::methods::{self, SUPER_LIBRARY, library_method};
use crate::root::Root;
use crate::rust::RustFunction;

/// Number of a variable inside a function.
pub type VarId = usize;
/// Number of a block inside a function.
pub type BlockId = usize;
pub type FuncId = usize;
/// Number of a place with `debugger`.
pub type PointId = usize;
pub type ConstId = usize;
pub type ClassId = usize;
pub type EnumId = usize;
/// Number of a region inside a function.
pub type RegionId = usize;
/// Number of what lies inside a type in `Types`.
pub type TypeId = usize;
/// Number of a name like `T` in `class Stack(T)`.
pub type ParamId = usize;
/// Number of a field in an object.
pub type FieldId = usize;

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    /// First the commands of the file itself, then the built-in `loop`, `each`, `map`, `select` and
    /// `each` of `Hash`, and the library from `std/methods.dzg`. Then functions and methods from the file, bodies of language blocks and
    /// lambdas.
    pub functions: Vec<Function>,
    pub classes: Classes,
    pub enums: Enums,
    /// The first one is `ARGS`, it has a value even before the first command.
    pub constants: Vec<Constant>,
    /// Their constants must have values before the first command too.
    pub configs: Vec<Config>,
    /// What lies in arrays of each type: `Ty::Array` has a number in this list.
    pub types: Rc<Types>,
    /// In file order. A normal run does not execute them.
    pub tests: Vec<Test>,
    /// `before_worker` parts of `test_setup` and the places of these words. They may have the number
    /// of the process as a parameter.
    pub before_worker: Vec<(FuncId, Span)>,
    /// `supervisor Root`, or the default one.
    pub root: Root,
    /// `on_error`: up to three parameters, the error, its place and the name of the actor.
    pub on_error: Option<FuncId>,
    /// `ActorDown` and `ActorTimeout` of the language, if the program has actors.
    pub misses: [Option<ClassId>; 2],
    /// `CodeError` of the language and its heirs from the library, if the program can catch them.
    pub code_errors: Vec<ClassId>,
    /// `Duration` of the language, if the program uses it.
    pub duration: Option<ClassId>,
    /// Whether types are checked in every file of the program.
    pub is_checked: bool,
    /// Whether ordinary files are correct and there are dynamic ones too: then a value that comes
    /// from there is checked while the program runs.
    pub has_boundary: bool,
    /// Only for `dzyga build`: classes whose objects the program makes.
    pub created: BTreeSet<ClassId>,
    /// Only for `dzyga build`: fields that can be read before they get a value, see
    /// `Program::field_key`.
    pub tracked: BTreeSet<(ClassId, Rc<str>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Constant {
    /// Full name: `Shop::MAX`.
    pub name: String,
    /// The whole assignment. `ARGS` has none.
    pub span: Option<Span>,
    /// Set for a constant from a file that was not run: the function that gives it a value.
    /// The first read calls it.
    pub func: Option<FuncId>,
    /// The written type or the type of the value. `Never` if the commands never give it a value.
    pub ty: Ty,
    /// `shared Name : Table(K, V)`: it is a `Hash` that is there before the start. Only copies of
    /// data go in and out.
    pub is_shared: bool,
}

/// `config App ... end`
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub constant: ConstId,
    /// The hidden class of the value of this constant.
    pub class: ClassId,
    /// For each field of the class.
    pub settings: Vec<Setting>,
}

/// Where the value of a field comes from. The first of these that is there: the variable, `on` of
/// this environment, `value`, and then `nil` for `T?`.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub name: Rc<str>,
    pub place: Span,
    /// `String`, `Int`, `Float`, `Bool`, an `enum` without data or one of them with `?`.
    pub ty: Ty,
    pub is_secret: bool,
    /// The full name of the variable.
    pub env: Option<Rc<str>>,
    /// Environments do not repeat.
    pub on: Vec<OnSetting>,
    /// `default` or the value of the field.
    pub value: Option<SettingValue>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OnSetting {
    pub environment: String,
    pub value: SettingValue,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SettingValue {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(Rc<str>),
    /// The number of the variant.
    Variant(usize),
}

impl Constant {
    /// The file and the line where it gets a value, if `read` is in another file.
    pub fn other_place<'a>(&self, sources: &'a Sources, read: Span) -> Option<(&'a str, usize)> {
        let start = self.span?.start;
        let file = sources.file(start);
        let (line, _) = sources.line_col(start);
        (file.start != sources.file(read.start).start).then_some((&file.name, line))
    }
}

/// One test: what to run for it and in what order.
#[derive(Clone, Debug, PartialEq)]
pub struct Test {
    /// The groups around it, from the outside in.
    pub groups: Vec<ClassId>,
    /// If the test is from `shared_examples`: the names after `it_behaves_like` that brought it
    /// here, from the outside in.
    pub included: Vec<Span>,
    /// The class of the hidden object that all parts of the test get as the first parameter: the
    /// last group or a class of this one test. Without it they have no parameters.
    pub object: Option<ClassId>,
    pub name: String,
    /// From the word `test` or `it` to `end`.
    pub span: Span,
    pub name_span: Span,
    /// Its own tags and the tags of the groups around, without repeats.
    pub tags: Vec<String>,
    /// How many seconds it has if it is written.
    pub timeout: Option<f64>,
    /// No other test runs together with it.
    pub serial: bool,
    /// The `around` parts from the outside in and the places of these words. Parts of `test_setup`
    /// get the object only if it has mixins.
    pub around: Vec<(FuncId, Span)>,
    /// The `before` parts in the order they run.
    pub before: Vec<FuncId>,
    pub func: FuncId,
    /// Set for an example from a comment that could not be compiled: ready errors.
    pub errors: Vec<dzyga_syntax::Error>,
    /// The `after` parts in the order they run.
    pub after: Vec<FuncId>,
}

impl Test {
    /// Where the test is in the report: its text can be in another file.
    pub fn place(&self) -> Span {
        self.included.first().copied().unwrap_or(self.span)
    }
}

/// What `Assert` checks and shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Checked {
    /// Any condition.
    One,
    /// A comparison: both sides are shown.
    Sides(BinaryOp, VarId, VarId),
    /// The result of `match`: it must be `Bool`, `false` is not an error yet.
    Match,
    /// `should` with this `subject`.
    Subject(VarId),
}

impl Program {
    /// Who gets an error of this actor, or an error outside of actors.
    pub fn handler(&self, actor: Option<ClassId>) -> Option<FuncId> {
        let own = actor.and_then(|class| self.root.handler(class));
        own.or(self.on_error)
    }

    pub fn has_handlers(&self) -> bool {
        self.on_error.is_some() || !self.root.handlers.is_empty()
    }

    /// The marks of all methods of an object: of the class itself, then of its mixins and of the
    /// parent, in the order in which a method is looked up. An overridden method has none.
    pub fn marks_of(&self, class: ClassId) -> impl Iterator<Item = &Mark> {
        let methods = &self.classes[class].methods;
        let line = std::iter::successors(Some(class), |id| self.classes[*id].parent);
        let marks = line.flat_map(|id| &self.classes[id].marks);
        marks.filter(|mark| methods.iter().any(|method| method.func == mark.method))
    }

    pub const ARGS: ConstId = 0;

    /// Whether this constant is a `config`.
    pub fn is_config(&self, id: ConstId) -> bool {
        self.configs.iter().any(|config| config.constant == id)
    }

    pub const MAIN: FuncId = 0;
    pub const LOOP: FuncId = 1;
    pub const EACH: FuncId = 2;
    pub const MAP: FuncId = 3;
    pub const SELECT: FuncId = 4;
    /// `each` of `Hash`: the block gets a key and a value.
    pub const EACH_PAIR: FuncId = 5;
    /// The functions of the library that is written in Dzyga: `methods::METHODS` and their blocks.
    pub const FIRST_METHOD: FuncId = 6;
    /// The last one of them.
    pub const PARALLEL_MAP: FuncId = Self::FIRST_METHOD + methods::METHODS.len() - 1;
    /// Code from the file starts from this number.
    pub const FIRST_OWN: FuncId = Self::FIRST_METHOD + 2 * methods::METHODS.len();

    /// Names of the groups around the test and of the test itself, separated by spaces.
    pub fn full_name(&self, test: &Test) -> String {
        let groups = test.groups.iter().map(|id| &*self.classes[*id].name);
        let names: Vec<&str> = groups.chain([test.name.as_str()]).collect();
        names.join(" ")
    }

    /// Whether this is the class `ancestor` itself or its subclass.
    pub fn inherits(&self, class: ClassId, ancestor: ClassId) -> bool {
        inherits(&self.classes, class, ancestor)
    }

    /// Whether the classes have a common ancestor. The class itself counts as an ancestor here.
    pub fn related(&self, a: ClassId, b: ClassId) -> bool {
        related(&self.classes, a, b)
    }

    /// A built-in function: its instructions do not point to a place in the file.
    pub fn is_builtin(func: FuncId) -> bool {
        (Self::LOOP..Self::FIRST_OWN).contains(&func)
    }
}

/// The class, its parent, the parent of its parent and so on.
pub(crate) fn line(classes: &Classes, class: ClassId) -> impl Iterator<Item = ClassId> {
    std::iter::successors(Some(classes.types().base(class)), |id| classes[*id].parent)
}

/// Whether this is the class `ancestor` itself, its subclass or a type with the mixin `ancestor`.
pub(crate) fn inherits(classes: &Classes, class: ClassId, ancestor: ClassId) -> bool {
    let ancestor = classes.types().base(ancestor);
    line(classes, class).any(|id| id == ancestor || classes[id].mixin == Some(ancestor))
}

/// Whether whoever expects these errors is ready for `got` too: an error fits instead of its
/// ancestor. `None` is any error.
pub(crate) fn covers(classes: &Classes, want: &[Option<ClassId>], got: Option<ClassId>) -> bool {
    want.iter().any(|want| match (want, got) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(want), Some(got)) => inherits(classes, got, *want),
    })
}

/// Whether one value can be of both classes, for a class and a mixin or for two mixins. Without a
/// mixin the line of ancestors is enough, see `inherits`.
pub(crate) fn have_common(classes: &Classes, a: ClassId, b: ClassId) -> bool {
    let is_mixin = |id| classes[id].kind == ClassKind::Mixin;
    let is_added = |id: ClassId| {
        let extension = classes[id].extension.as_ref();
        extension.is_some_and(|extension| extension.is_global)
    };
    let mut real = (0..classes.len()).filter(|id| classes[*id].has_objects() || is_added(*id));
    (is_mixin(a) || is_mixin(b))
        && real.any(|id| inherits(classes, id, a) && inherits(classes, id, b))
}

/// A common mixin is a common ancestor too.
pub(crate) fn related(classes: &Classes, a: ClassId, b: ClassId) -> bool {
    let mixins = |class| line(classes, class).filter_map(|id| classes[id].mixin);
    line(classes, a).last() == line(classes, b).last()
        || mixins(a).any(|mixin| mixins(b).any(|other| mixin == other))
        || inherits(classes, a, b)
        || inherits(classes, b, a)
}

/// The type an `extend` is for, without its parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Builtin(&'static str),
    /// A class or a struct.
    Class(ClassId),
    Enum(EnumId),
}

impl Target {
    pub const BUILTIN: [&'static str; 9] = [
        "Int", "Float", "Bool", "String", "Symbol", "Range", "Array", "Hash", "Set",
    ];

    /// `None` for a type that no `extend` can be for, or if it is not known.
    pub fn of(types: &Types, ty: Ty) -> Option<Self> {
        Some(Self::Builtin(match ty {
            Ty::Int => "Int",
            Ty::Float => "Float",
            Ty::Bool => "Bool",
            Ty::Text => "String",
            Ty::Symbol => "Symbol",
            Ty::Range => "Range",
            Ty::Array(_) => "Array",
            Ty::Hash(_) => "Hash",
            Ty::Set(_) => "Set",
            Ty::Class(id) | Ty::Struct(id) => return Some(Self::Class(types.base(id))),
            Ty::Enum(id) => return Some(Self::Enum(types.base(id))),
            _ => return None,
        }))
    }
}

/// `extend Int`: its methods are in a hidden class.
#[derive(Clone, Debug, PartialEq)]
pub struct Extension {
    pub target: Target,
    /// The type of `self`: `Array(T)`.
    pub ty: Ty,
    /// `T` in this type.
    pub params: Params,
    /// The name after `as`.
    pub name: Option<Rc<str>>,
    /// The files that see its methods, see `Function::file`.
    pub files: Vec<usize>,
    /// Whether every file sees them: the `extend` has a mixin.
    pub is_global: bool,
    /// From the standard library: every file sees it, but own extensions are more important.
    pub is_library: bool,
}

impl Extension {
    pub fn is_visible(&self, file: usize) -> bool {
        self.is_global || self.is_library || self.files.contains(&file)
    }

    /// Whether a value of type `target` has these methods.
    pub fn fits(&self, classes: &Classes, target: Target) -> bool {
        match (self.target, target) {
            (Target::Class(want), Target::Class(got)) => inherits(classes, got, want),
            (want, got) => want == got,
        }
    }
}

/// The method that this file of the package sees in an extension of the type, and the hidden class
/// where it is. If the only method is closed for this code, gives it too.
/// In the console the last one is taken.
pub fn extension_method<'a>(
    classes: &'a Classes,
    target: Target,
    name: &str,
    (file, package): (usize, &Package),
) -> Option<(ClassId, &'a Method)> {
    let all = classes.iter().enumerate().rev();
    let own = all.clone().filter(|(_, class)| !class.is_from_library());
    let ready = all.filter(|(_, class)| class.is_from_library());
    let all = own.chain(ready);
    let mut found = all.filter_map(|(id, class)| {
        let extension = class.extension.as_ref()?;
        if !extension.is_visible(file) || !extension.fits(classes, target) {
            return None;
        }
        Some((id, class.method(name)?))
    });
    let first = found.next()?;
    let is_open = |method: &Method| !method.private && method.closed(classes, package).is_none();
    if is_open(first.1) {
        return Some(first);
    }
    // A closed method hides nothing: other extensions do not see it.
    found.find(|(_, method)| is_open(method)).or(Some(first))
}

/// Why this file does not see a method of an extension, if some extension has it.
pub fn closed_extension(
    classes: &Classes,
    ty: &str,
    target: Target,
    name: &str,
    from: (usize, &Package),
) -> Option<String> {
    if let Some((_, method)) = extension_method(classes, target, name, from) {
        let message = format!(
            "`{name}` is a `private` method of an `extend` for `{ty}`, only that `extend` sees it"
        );
        return method.private.then_some(message);
    }
    let mut all = classes.iter().filter_map(|class| {
        let extension = class.extension.as_ref()?;
        let method = class.method(name).filter(|method| !method.private);
        (method.is_some() && extension.fits(classes, target)).then_some(extension)
    });
    let advice = match &all.next()?.name {
        Some(name) => format!("to see the extension from another file, write `use {name}`"),
        None => {
            "the extension from another file has no name. Write `extend ... as Name` there and \
                 `use Name` here"
                .into()
        }
    };
    Some(format!("`{ty}` has no method `{name}` here, {advice}"))
}

/// Whether some `extend` adds this mixin to a built-in type or an `enum`.
pub fn is_extended(classes: &Classes, target: Target, mixin: ClassId) -> bool {
    let mut all = classes.iter().enumerate();
    all.any(|(id, class)| {
        let extension = class.extension.as_ref();
        extension.is_some_and(|extension| extension.is_global && extension.target == target)
            && inherits(classes, id, mixin)
    })
}

/// Built-in types and enums that got this mixin from an `extend`.
pub(crate) fn extended_types(classes: &Classes, mixin: ClassId) -> impl Iterator<Item = Ty> {
    let all = classes.iter().enumerate();
    all.filter_map(move |(id, class)| {
        let extension = class.extension.as_ref()?;
        (extension.is_global && inherits(classes, id, mixin)).then_some(extension.ty)
    })
}

/// An actor that is only one in the program. The language starts it itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Single {
    /// Where the reference to it is, among the constants. No code reads this constant itself, see
    /// `InstrKind::Single`.
    pub place: ConstId,
    /// Its name in the declaration.
    pub span: Span,
    pub is_main: bool,
}

/// Description of a class, a struct, an `error` or a mixin. At run time names after a dot are looked up in
/// it.
#[derive(Clone, Debug, PartialEq)]
pub struct Class {
    pub kind: ClassKind,
    /// Set for `single actor` and `main actor`.
    pub single: Option<Single>,
    /// Set for an actor with a `key`.
    pub keyed: Option<Keyed>,
    /// The hidden class of a test group: its name is the group name, its fields are the `let`s.
    pub group: bool,
    /// The class of the only object of a `config`: it is never changed.
    pub is_config: bool,
    /// Whether it is declared in a dynamic file.
    pub is_dynamic: bool,
    /// Full name: `Shop::Item`.
    pub name: Rc<str>,
    /// Mixins stand in the line of ancestors too: each type has its own copy of the mixin there.
    pub parent: Option<ClassId>,
    /// Set for such a copy: the mixin itself.
    pub mixin: Option<ClassId>,
    /// Set if the language knows this type by itself.
    pub library: Option<Library>,
    /// Set for the hidden class of an `extend`: it has no objects, only methods.
    pub extension: Option<Extension>,
    /// `Song` in `include Enumerable(Song)`, also from an ancestor.
    pub items: Option<Ty>,
    /// The `include` that brought the first mixin to this class or to its ancestor.
    pub include: Option<Span>,
    /// `T` in `class Stack(T)`.
    pub params: Params,
    /// The parent together with its types: `Stack(Int)`.
    pub kin: Option<ClassId>,
    /// Values lie in the object in this order. Parent fields go first with the same numbers.
    pub fields: Vec<Field>,
    /// Together with the parent methods the class did not override. Together with getters and
    /// setters, the name of a setter ends with `=`. For an operator it is the operator itself.
    pub methods: Vec<Method>,
    /// Functions with the `invariant` lines of the ancestors and then of the class itself.
    pub invariants: Vec<FuncId>,
    /// `def self.`: they are called directly, here they are only for the hint in `panic`.
    pub class_methods: Vec<ClassMethod>,
    /// Marks of its own methods from top to bottom.
    pub marks: Vec<Mark>,
}

/// `@get("/")` above a method, where `get` is a decorator with `mark`.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// The number by which the method is called. A heir that overrides the method does not have its
    /// marks.
    pub method: FuncId,
    /// It creates the mark. It is a lambda, and its only cell is the object itself.
    pub func: FuncId,
    /// The type of the mark.
    pub ty: Ty,
    /// The line with `@` and the text of the decorator.
    pub written: [Span; 2],
}

/// `key user_id : Int`: `Wallet.at(5)` is always the same actor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keyed {
    pub key: FieldId,
    /// `idle_stop`, in seconds.
    pub idle: Option<u64>,
}

/// A type of the standard library.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Library {
    Comparable,
    Enumerable,
    Json,
}

/// Why a call of an actor gives no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Miss {
    /// The actor has fallen or has stopped: `ActorDown`.
    Down,
    /// It has not answered in time: `ActorTimeout`.
    Late,
}

impl Miss {
    pub const ALL: [Self; 2] = [Self::Down, Self::Late];

    /// The name of its error.
    pub fn name(self) -> &'static str {
        match self {
            Self::Down => "ActorDown",
            Self::Late => "ActorTimeout",
        }
    }
}

/// Some of the reasons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Misses {
    down: bool,
    late: bool,
}

impl Misses {
    pub const ALL: Self = Self {
        down: true,
        late: true,
    };

    /// The reasons for which this is true.
    pub fn of(mut fits: impl FnMut(Miss) -> bool) -> Self {
        Self {
            down: fits(Miss::Down),
            late: fits(Miss::Late),
        }
    }

    pub fn has(self, miss: Miss) -> bool {
        match miss {
            Miss::Down => self.down,
            Miss::Late => self.late,
        }
    }

    pub fn iter(self) -> impl Iterator<Item = Miss> {
        Miss::ALL.into_iter().filter(move |miss| self.has(*miss))
    }
}

impl Program {
    /// The error for this reason. `None` if there are no actors.
    pub fn miss_class(&self, miss: Miss) -> Option<ClassId> {
        self.misses[miss as usize]
    }

    /// The reason that an error of this class tells about.
    pub fn miss_of(&self, class: ClassId) -> Option<Miss> {
        let mut all = Miss::ALL.into_iter();
        all.find(|miss| self.miss_class(*miss) == Some(class))
    }

    /// The error in the code with this name. `None` if the program cannot catch it.
    pub fn code_class(&self, name: &str) -> Option<ClassId> {
        let mut all = self.code_errors.iter().copied();
        all.find(|id| &*self.classes[*id].name == name)
    }

    /// Whether this is an error in the code: `CodeError` or its heir.
    pub fn is_code_error(&self, class: ClassId) -> bool {
        let parent = self.code_errors.first();
        parent.is_some_and(|parent| self.inherits(class, *parent))
    }

    /// Whether a region that catches these errors catches this one too.
    pub fn catches(&self, caught: Option<&[ClassId]>, error: ClassId) -> bool {
        caught.is_none_or(|all| all.iter().any(|one| self.inherits(error, *one)))
    }
}

impl Class {
    fn is_from_library(&self) -> bool {
        let extension = self.extension.as_ref();
        extension.is_some_and(|extension| extension.is_library)
    }

    /// Whether numbers and strings have this mixin.
    pub fn is_comparable(&self) -> bool {
        self.library == Some(Library::Comparable)
    }

    /// Whether arrays, `Set` and ranges have this mixin.
    pub fn is_enumerable(&self) -> bool {
        self.library == Some(Library::Enumerable)
    }

    /// Whether a call of `name` runs a method that comes with `Enumerable`.
    pub fn has_library(&self, name: &str) -> bool {
        self.items.is_some()
            && self.method(name).is_none()
            && self.field(name).is_none()
            && library_method(name, 0).is_some()
    }

    /// The method of the class that this call runs: methods from `Enumerable` run `each`.
    pub fn runs<'a>(&self, name: &'a str) -> &'a str {
        if self.has_library(name) || name.starts_with(SUPER_LIBRARY) {
            "each"
        } else {
            name
        }
    }

    pub fn is_struct(&self) -> bool {
        self.kind == ClassKind::Struct
    }

    pub fn is_actor(&self) -> bool {
        self.kind == ClassKind::Actor
    }

    /// The method of the class itself that gives a new object.
    pub fn maker(&self) -> &'static str {
        maker(self.kind)
    }

    /// For the text of `panic`: class `User`.
    pub fn title(&self) -> String {
        let is_copy = self.mixin.is_some();
        if self.extension.is_some() {
            return format!("`{}`", self.name);
        }
        if self.is_config {
            return format!("`config {}`", self.name);
        }
        title(
            if is_copy { ClassKind::Mixin } else { self.kind },
            &self.name,
        )
    }

    /// Whether there are objects of exactly this class.
    pub fn has_objects(&self) -> bool {
        self.mixin.is_none() && self.kind != ClassKind::Mixin && self.extension.is_none()
    }

    pub fn field(&self, name: &str) -> Option<FieldId> {
        self.fields.iter().position(|field| &*field.name == name)
    }

    /// The types after `on` with the names of the hidden methods, if this is an actor.
    pub fn events(&self) -> impl Iterator<Item = (Rc<str>, ClassId)> {
        let methods = self.methods.iter();
        let methods = methods.filter(|method| method.name.starts_with("on#"));
        methods.filter_map(|method| Some((method.name.clone(), method.takes().class()?)))
    }

    pub fn method(&self, name: &str) -> Option<&Method> {
        self.methods.iter().find(|method| &*method.name == name)
    }

    /// The type of values that can be written to this field with `x.name = ...`.
    pub(crate) fn written_to(&self, field: FieldId) -> Ty {
        let field = &self.fields[field];
        let setter = self.setter(&field.name);
        setter.map_or(field.ty, Method::takes)
    }

    pub fn setter(&self, field: &str) -> Option<&Method> {
        let is_setter = |method: &&Method| method.name.strip_suffix('=') == Some(field);
        self.methods.iter().find(is_setter)
    }
}

pub(crate) fn title(kind: ClassKind, name: &str) -> String {
    match kind {
        ClassKind::Class => format!("class `{name}`"),
        ClassKind::Struct => format!("struct `{name}`"),
        ClassKind::Error => format!("error `{name}`"),
        ClassKind::Mixin => format!("mixin `{name}`"),
        ClassKind::Actor => format!("actor `{name}`"),
    }
}

/// Description of an `enum`.
#[derive(Clone, Debug, PartialEq)]
pub struct Enum {
    /// Full name: `Shop::Status`.
    pub name: Rc<str>,
    /// `T` in `enum Option(T)`.
    pub params: Params,
    pub variants: Vec<Variant>,
    /// Whether it is declared in a dynamic file: then any data fits.
    pub is_dynamic: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Variant {
    pub name: Rc<str>,
    /// Names of the data in order.
    pub data: Vec<Rc<str>>,
    /// Their types.
    pub types: Vec<Ty>,
    /// How these types are written and where.
    pub written: Vec<(Rc<str>, Span)>,
}

/// The error here is the text both for an error before the run and for `panic`.
impl Enum {
    pub fn variant(&self, name: &str) -> Result<usize, String> {
        let found = self.variants.iter().position(|v| &*v.name == name);
        found.ok_or_else(|| format!("`enum {}` has no variant `{name}`", self.name))
    }

    /// A variant without data, written as a symbol.
    pub fn by_symbol(&self, name: &str) -> Result<usize, String> {
        let id = self.variant(name)?;
        if self.variants[id].data.is_empty() {
            return Ok(id);
        }
        let path = &self.name;
        Err(format!(
            "variant `{name}` has data, write `{path}.{name}(...)`"
        ))
    }

    /// The variant a symbol is compared with through `==`.
    pub fn compared(&self, name: &str) -> Result<usize, String> {
        let id = self.variant(name)?;
        if self.variants[id].data.is_empty() {
            return Ok(id);
        }
        let pattern = self.pattern(id);
        Err(format!(
            "variant `{name}` has data, it cannot be compared with a symbol. \
             Check it with the branch `in {pattern}`"
        ))
    }

    /// The variant from an `in` branch where `count` patterns are written for the data.
    pub fn matched(&self, name: &str, count: usize) -> Result<usize, String> {
        let id = self.variant(name)?;
        let need = self.variants[id].data.len();
        if need == count {
            return Ok(id);
        }
        let pattern = self.pattern(id);
        Err(format!(
            "variant `{name}` has data: {need}, but the branch has: {count}, write `{pattern}`"
        ))
    }

    /// A branch that matches this variant with any data: `:paid(_)`.
    fn pattern(&self, id: usize) -> String {
        let variant = &self.variants[id];
        let data = vec!["_"; variant.data.len()].join(", ");
        if data.is_empty() {
            format!(":{}", variant.name)
        } else {
            format!(":{}({data})", variant.name)
        }
    }
}

/// The type of a place where it matters what is written in the code: `2` or `:ok`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    Float,
    Enum(EnumId),
}

/// What `!` can do after the name of a function, a method or a field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bang {
    /// The type is written as `T?`: there will be a `panic` instead of `nil`.
    Optional,
    /// The function, or the same method of an ancestor, has `raises`: there will be a `panic`
    /// instead of an error.
    Raises {
        /// The result is written as `T?`: instead of `nil` too.
        optional: bool,
    },
    /// Nothing.
    #[default]
    Useless,
}

/// The error here is the text both for an error before the run and for `panic`.
impl Bang {
    /// Whether `name!` can be written.
    pub fn check(self, name: &str) -> Result<(), String> {
        match self {
            Self::Optional | Self::Raises { .. } => Ok(()),
            Self::Useless => Err(format!(
                "`!` after `{name}` changes nothing: the type there is not `T?`. Write `{name}`"
            )),
        }
    }

    /// Whether a call with `!` returns its `nil` as is.
    pub fn keeps_nil(self) -> bool {
        self == Self::Raises { optional: false }
    }

    /// The error about `!` on a call of a lambda or a block. `call` is the call as written, without
    /// `!`.
    pub fn after_call(call: &str) -> String {
        format!("`call` cannot have `!`, write `{call} ?? panic(\"...\")`")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: Rc<str>,
    pub access: Access,
    /// The class where the field is declared. For a repeated field it is the parent.
    pub owner: ClassId,
    /// Set if the written type is `Float` or an `enum`.
    pub wanted: Option<Wanted>,
    /// The type, `Unknown` if there is an error about it.
    pub ty: Ty,
    /// How this type is written and where.
    pub written: (Rc<str>, Span),
    pub bang: Bang,
    /// The function with the `lazy` expression, its parameter is `self`. A subclass may have its
    /// own.
    pub lazy: Option<FuncId>,
    /// The function with the default value, its parameter is `self` too.
    pub default: Option<FuncId>,
    /// Whether it is declared in a dynamic file: then any value can be there.
    pub is_dynamic: bool,
    /// `secret` in a `config`: its value is not shown.
    pub is_secret: bool,
    /// Whether it is `let` of tests: `ty` does not know its type.
    pub is_let: bool,
}

impl Field {
    /// Why the field cannot be changed from outside.
    pub fn closed(&self) -> &'static str {
        if self.lazy.is_some() {
            "`lazy`"
        } else {
            "not `writable`"
        }
    }
}

/// What can be done with a field outside the text of the class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    ReadWrite,
    Private,
}

/// Whose code it is. Only the code of the same package sees its `internal` names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Package {
    /// The project itself, the console too.
    #[default]
    Project,
    /// The spin with this name.
    Spin(Rc<str>),
    /// The standard library: it calls only names that cannot be `internal`.
    Language,
}

impl Package {
    /// The end of an error: "only the code of spin `http` can use it".
    pub fn only(&self) -> String {
        match self {
            Self::Spin(name) => format!("only the code of spin `{name}` can use it"),
            Self::Project | Self::Language => "only the code of the project can use it".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Method {
    pub name: Rc<str>,
    pub private: bool,
    /// Set if `internal` stands before it: the package that sees it.
    pub internal: Option<Package>,
    /// The class where a method with this name is first declared.
    pub owner: ClassId,
    /// The first parameter of this function is `self`, it is not in `params`.
    pub func: FuncId,
    pub params: Vec<MethodParam>,
    /// The type of the result.
    pub result: Ty,
    /// `T` in `forall T`.
    pub forall: Params,
    /// Whether the method needs a block.
    pub block: bool,
    pub bang: Bang,
}

impl Method {
    /// The error for the code of the package `from` that does not see this `internal` method.
    pub fn closed(&self, classes: &Classes, from: &Package) -> Option<String> {
        let owner = self.internal.as_ref().filter(|owner| *owner != from)?;
        let (name, class) = (&self.name, classes[self.owner].title());
        Some(internal_method(name, &class, owner)).filter(|_| *from != Package::Language)
    }

    /// The type of the parameter of a setter or an operator.
    pub(crate) fn takes(&self) -> Ty {
        // A wrong number of parameters has already been reported.
        self.params.first().map_or(Ty::Unknown, |param| param.ty)
    }
}

/// `class` is the title of the class with the method.
pub fn internal_method(name: &str, class: &str, owner: &Package) -> String {
    format!(
        "`{name}` is an `internal` method of {class}, {}",
        owner.only()
    )
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClassMethod {
    pub name: Rc<str>,
    pub private: bool,
    /// The same as for a method.
    pub internal: Option<Package>,
    /// The class where a method with this name is first declared.
    pub owner: ClassId,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MethodParam {
    pub name: Rc<str>,
    /// Set if the written type is `Float` or an `enum`.
    pub wanted: Option<Wanted>,
    pub ty: Ty,
    /// The function of the default value, it takes `self` and the previous parameters.
    pub default: Option<FuncId>,
    /// Set for `borrow` and `borrow mut`.
    pub borrow: Option<Borrow>,
    /// `*parts`: an array of the remaining arguments, `wanted` is about its element. Parameters
    /// after it are passed only by name.
    pub rest: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    pub name: String,
    /// Where the name after `def` is. Only a function with a `def` has it.
    pub place: Option<Span>,
    /// The class in whose text this code is written.
    pub class: Option<ClassId>,
    /// Set for a decorator: the class of its method. The code of the decorator is outside it.
    pub wraps: Option<ClassId>,
    /// The number of the file where it is written: it tells which extensions the code sees. All
    /// inputs of the console are one file.
    pub file: usize,
    pub package: Package,
    /// Set for a lambda: how many of the first variables are cells of what it sees outside.
    pub cells: usize,
    /// How many of the next variables are parameters.
    pub params: usize,
    /// The default value of a parameter: it sees the previous parameters themselves, not copies.
    pub is_default: bool,
    /// It checks `requires` before `Accept`: a `panic` until then is not the fault of the method.
    pub refuses: bool,
    /// Which errors about actors of the language can leave it by its `raises`: without a `rescue` the
    /// one who waits gets them as such errors and does not fall.
    pub passes: Misses,
    /// Numbers of the lambda parameters that have `Float` or an `enum` written.
    pub wanted_params: Vec<(usize, Wanted)>,
    /// Parameters with `borrow` and `borrow mut`.
    pub borrows: Vec<(VarId, Borrow)>,
    /// Whether somebody can still have the result after the call.
    pub kept: Kept,
    /// How many parameters the block passed here must have. `None` if there is no block or its type
    /// is not written.
    pub block_params: Option<usize>,
    /// The type of that block.
    pub block: Option<Ty>,
    /// `*parts`
    pub rest: Option<VarId>,
    /// The whole type of a lambda from an ordinary file.
    pub lambda: Option<Ty>,
    /// Whether it is written in a dynamic file.
    pub is_dynamic: bool,
    /// Errors that calls in this code can give, by the variable of the result. `None` is any error,
    /// and a call that is not here gives none. Only in an ordinary file of a program that has
    /// dynamic ones.
    pub raises: Vec<(VarId, Vec<Option<ClassId>>)>,
    /// Errors after its own `raises`, `None` is any error. Only a function with a name has them.
    pub leaves: Vec<Option<ClassId>>,
    /// `T` in `forall T`.
    pub forall: Params,
    /// What stands for the parameters of types in calls, by the variable of the result.
    pub given: Vec<(VarId, Rc<Known>)>,
    /// Types with parameters of the values made here, by the variable of the result. In a dynamic
    /// file `Stack.new` has the type `Stack(T)`.
    pub made: Vec<(VarId, Ty)>,
    /// Set for the body of a language block: the function in whose text it is written.
    pub outer: Option<FuncId>,
    /// The type of the result. Types of parameters are in `vars`.
    pub result: Ty,
    pub vars: Vec<Var>,
    /// Parts of the code whose exits are caught. An outer one always goes before an inner one.
    pub regions: Vec<Region>,
    /// Execution starts from the first block.
    pub blocks: Vec<Block>,
    /// Only for `dzyga build`: where the code of each block is from, if calls with blocks have been
    /// replaced with the code of what they call. Otherwise it is empty.
    pub inlined: Vec<Inlined>,
    /// Only for `dzyga build`: `dzyga run` does this without a call, so the depth of calls and places
    /// of errors are those of the caller.
    pub is_bridge: bool,
}

impl Function {
    /// The class whose `private` names the code sees when it asks for `name` of the class `id`. With
    /// code of other functions inside there is no such class, but types have checked it already.
    pub fn sees(&self, classes: &Classes, id: ClassId, name: &str) -> Option<ClassId> {
        if self.inlined.is_empty() {
            return self.class;
        }
        let class = &classes[id];
        let field = class.field(name).map(|field| class.fields[field].owner);
        let setter = format!("{name}=");
        let method = class.method(name).or_else(|| class.method(&setter));
        method.map(|method| method.owner).or(field).or(self.class)
    }
}

/// Where the code of a block is from, see `Function::inlined`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inlined {
    /// How many calls `dzyga run` would make to get here from the function itself.
    pub depth: usize,
    /// The function with this code.
    pub func: FuncId,
    /// The call that a broken `requires` blames. `None` if the function itself was really called.
    pub blames: Option<Span>,
    /// The call in the text of the function itself that led here.
    pub start: Option<Span>,
    /// The method of the library that is named in an error here: `` `sum`: ... ``.
    pub method: Option<&'static str>,
}

impl Function {
    /// Code without branches that gives the value of the last instruction. The first `params` of
    /// `vars` are its parameters.
    pub fn straight(name: &str, params: usize, vars: Vec<Var>, instrs: Vec<Instr>) -> Self {
        let last = instrs.last().expect("there is something to do").target;
        Self {
            result: vars[last].ty,
            blocks: vec![Block {
                region: None,
                instrs,
                end: End::Return(last),
            }],
            ..Self::empty(name, params, vars)
        }
    }

    /// A function without code.
    pub fn empty(name: &str, params: usize, vars: Vec<Var>) -> Self {
        Self {
            name: name.into(),
            place: None,
            class: None,
            wraps: None,
            file: 0,
            package: Package::default(),
            cells: 0,
            params,
            is_default: false,
            refuses: false,
            passes: Misses::default(),
            wanted_params: Vec::new(),
            borrows: Vec::new(),
            kept: Kept::Always,
            block_params: None,
            block: None,
            rest: None,
            lambda: None,
            is_dynamic: false,
            raises: Vec::new(),
            leaves: Vec::new(),
            forall: Rc::default(),
            given: Vec::new(),
            made: Vec::new(),
            outer: None,
            result: Ty::Nil,
            vars,
            regions: Vec::new(),
            blocks: Vec::new(),
            inlined: Vec::new(),
            is_bridge: false,
        }
    }

    pub fn instrs(&self) -> impl Iterator<Item = &Instr> {
        self.blocks.iter().flat_map(|block| &block.instrs)
    }

    /// Whether it checks an `ensures`. Then it stands around the method.
    pub fn has_ensures(&self) -> bool {
        let is_ensures = |instr: &Instr| instr.kind == InstrKind::Broken(ContractKind::Ensures);
        self.refuses && self.instrs().any(is_ensures)
    }
}

/// What stands for the parameters of types in the code that is running, or what a call gives to the
/// function.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Known {
    /// Only in a call: the class before the dot, `Stack(Int)` in `Stack(Int).load`.
    pub of: Option<ClassId>,
    /// The parameters of the class and the types instead of them. It is not here in a call.
    pub class: Option<(Params, Rc<[Ty]>)>,
    /// The same for `forall`.
    pub forall: Option<(Params, Rc<[Ty]>)>,
}

impl Known {
    pub fn replace(&self, types: &Types, ty: Ty) -> Ty {
        let parts = self.class.iter().chain(&self.forall);
        parts.fold(ty, |ty, (params, args)| types.replace(ty, params, args))
    }
}

/// What happens to the result of a function: an array from `borrow` cannot be there if it is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    Always,
    /// Nobody needs the result.
    Never,
    /// It is the default value of a parameter with `borrow`.
    Borrowed(Borrow),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Var {
    /// Variables from the program have it, intermediate values do not.
    pub name: Option<String>,
    pub ty: Ty,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Ty {
    /// The variable never gets a value: the code before it always leaves.
    Never,
    /// We do not know it: there is an error about it already, or the file is dynamic.
    #[default]
    Unknown,
    /// A value from a dynamic file, or `Dynamic` is written. It can be carried around, and
    /// everything else needs `.as`.
    Dynamic,
    Int,
    Float,
    Bool,
    Nil,
    Text,
    Symbol,
    Range,
    Struct(ClassId),
    /// An object of this class or of its subclass.
    Class(ClassId),
    /// A value of any type with this mixin: an object or a struct.
    Mixin(ClassId),
    Enum(EnumId),
    /// `None` is any error: `Error`.
    Error(Option<ClassId>),
    /// The number in `Types`: `Ty` stays small and is copied.
    Array(TypeId),
    Hash(TypeId),
    Set(TypeId),
    Tuple(TypeId),
    /// A lambda or a block.
    Function(TypeId),
    /// The answer of an actor that may not be there yet. Inside it is like a lambda without
    /// parameters: the result and the errors that `await` gives.
    Future(TypeId),
    /// `T?`, a value of this type or `nil`.
    Optional(TypeId),
    /// `Type(T)`: the parameter takes a type and not a value.
    Type(TypeId),
    /// `T` inside the declaration it belongs to.
    Param(ParamId),
}

/// The type of a block or a lambda: `(Int) -> Int`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FunctionType {
    pub params: Vec<Ty>,
    /// If it is `nil`, the call gives `nil`, whatever stands at the end of the body.
    pub result: Ty,
    /// Errors that can leave the call, in order and without repeats. `None` is any error, it stands
    /// alone. For a block an empty list means that nobody knows them here.
    pub raises: Vec<Option<ClassId>>,
}

/// What lies inside a type.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Inner {
    /// The element of an array or of a `Set`, `T` of `T?`.
    One(Ty),
    /// The key and the value of a `Hash`.
    Pair(Ty, Ty),
    /// The parts of a tuple.
    Parts(Rc<[Ty]>),
    Function(Rc<FunctionType>),
    /// `Stack(Int)`: `Stack` and the types in parentheses.
    Made(Ty, Rc<[Ty]>),
}

/// Types inside other types by their number. The same types have the same number.
/// The list only grows, so everybody can add to it.
#[derive(Clone, Debug, PartialEq)]
pub struct Types {
    /// The second is how many types it has inside, with the nested ones.
    list: RefCell<Vec<(Inner, usize)>>,
    numbers: RefCell<HashMap<Inner, TypeId>>,
    /// Names of `T` in declarations.
    params: RefCell<Vec<Rc<str>>>,
    /// Classes and enums with parameters.
    generic: RefCell<HashMap<Ty, Params>>,
}

impl Default for Types {
    fn default() -> Self {
        Self {
            // The first number is for `[]`, `{}` and `Set[]`.
            list: vec![(Inner::One(Ty::Never), 1)].into(),
            numbers: RefCell::new(HashMap::from([
                (Inner::One(Ty::Never), 0),
                (Inner::Pair(Ty::Never, Ty::Never), 0),
            ])),
            params: RefCell::default(),
            generic: RefCell::default(),
        }
    }
}

/// `t = (t, t)` written many times gives a type that is too big to walk through.
const MAX_TYPE: usize = 1000;

impl Types {
    pub fn array(&self, item: Ty) -> Ty {
        self.make(Inner::One(item), Ty::Array)
    }

    pub fn hash(&self, key: Ty, value: Ty) -> Ty {
        self.make(Inner::Pair(key, value), Ty::Hash)
    }

    pub fn set(&self, item: Ty) -> Ty {
        self.make(Inner::One(item), Ty::Set)
    }

    /// `Type(T)`
    pub fn type_of(&self, ty: Ty) -> Ty {
        self.make(Inner::One(ty), Ty::Type)
    }

    pub fn tuple(&self, parts: Vec<Ty>) -> Ty {
        self.make(Inner::Parts(parts.into()), Ty::Tuple)
    }

    pub fn function(&self, params: Vec<Ty>, result: Ty, raises: Vec<Option<ClassId>>) -> Ty {
        let function = FunctionType {
            params,
            result,
            raises,
        };
        self.make(Inner::Function(Rc::new(function)), Ty::Function)
    }

    /// `Future(T)`, `raises` are the errors of `await`.
    pub fn future(&self, result: Ty, raises: Vec<Option<ClassId>>) -> Ty {
        let answer = FunctionType {
            params: Vec::new(),
            result,
            raises,
        };
        self.make(Inner::Function(Rc::new(answer)), Ty::Future)
    }

    /// We do not check a type that is too big.
    fn make(&self, inner: Inner, ty: fn(TypeId) -> Ty) -> Ty {
        self.number(inner).map_or(Ty::Dynamic, ty)
    }

    fn number(&self, inner: Inner) -> Option<TypeId> {
        if let Some(number) = self.numbers.borrow().get(&inner) {
            return Some(*number);
        }
        let mut list = self.list.borrow_mut();
        let size = |ty: &Ty| {
            let made = match ty {
                Ty::Class(id) | Ty::Struct(id) | Ty::Enum(id) => made_number(*id),
                ty => ty.number(),
            };
            made.map_or(1, |id| list[id].1)
        };
        let size = 1 + match &inner {
            Inner::One(item) => size(item),
            Inner::Pair(key, value) => size(key) + size(value),
            Inner::Parts(parts) | Inner::Made(_, parts) => parts.iter().map(size).sum(),
            Inner::Function(ty) => ty.params.iter().chain([&ty.result]).map(size).sum(),
        };
        if size > MAX_TYPE {
            return None;
        }
        list.push((inner.clone(), size));
        self.numbers.borrow_mut().insert(inner, list.len() - 1);
        Some(list.len() - 1)
    }

    /// `ty?`. There is no `T??`, and `nil?` is just `nil`.
    pub fn optional(&self, ty: Ty) -> Ty {
        match ty {
            Ty::Never | Ty::Nil => Ty::Nil,
            Ty::Unknown | Ty::Dynamic | Ty::Optional(_) => ty,
            ty => self.make(Inner::One(ty), Ty::Optional),
        }
    }

    /// The type without `?`. After `nil` itself is taken away nothing is left.
    pub fn without_nil(&self, ty: Ty) -> Ty {
        match ty {
            Ty::Optional(id) => self.item(id),
            Ty::Nil => Ty::Never,
            ty => ty,
        }
    }

    /// Whether `dzyga build` can keep `ty?`. In a struct and an `enum` every type in parentheses must
    /// be like this too.
    pub fn is_plain(&self, ty: Ty) -> bool {
        match ty {
            Ty::Int | Ty::Float | Ty::Bool | Ty::Text | Ty::Symbol | Ty::Range => true,
            Ty::Struct(_) | Ty::Enum(_) | Ty::Class(_) => {
                let args = self.args(ty).unwrap_or_default();
                args.iter().all(|arg| self.is_argument(*arg))
            }
            Ty::Tuple(id) => self.parts(id).iter().all(|part| self.is_part(*part)),
            // Nobody knows what will lie in `[]`.
            Ty::Array(id) => self.item(id) == Ty::Never || self.is_argument(self.item(id)),
            _ => false,
        }
    }

    /// Whether `dzyga build` can keep a tuple with such a part.
    pub fn is_part(&self, ty: Ty) -> bool {
        matches!(ty, Ty::Nil | Ty::Never) || self.is_argument(ty)
    }

    /// Whether `dzyga build` can put this type instead of `T`.
    pub fn is_argument(&self, ty: Ty) -> bool {
        match ty {
            Ty::Optional(id) => self.is_plain(self.item(id)),
            ty => self.is_plain(ty),
        }
    }

    /// The types right inside this one. A lambda has no values of its types.
    pub fn inside(&self, ty: Ty) -> Vec<Ty> {
        match ty {
            Ty::Array(id) | Ty::Set(id) | Ty::Optional(id) | Ty::Type(id) => vec![self.item(id)],
            Ty::Hash(id) => <[Ty; 2]>::from(self.pair(id)).to_vec(),
            Ty::Tuple(id) => self.parts(id).to_vec(),
            _ => Vec::new(),
        }
    }

    /// The element of an array or of a `Set`, `T` of `T?`.
    pub fn item(&self, id: TypeId) -> Ty {
        match self.list.borrow()[id].0 {
            Inner::One(item) => item,
            _ => unreachable!("this type has one type inside"),
        }
    }

    /// The key and the value of a `Hash`.
    pub fn pair(&self, id: TypeId) -> (Ty, Ty) {
        match self.list.borrow()[id].0 {
            Inner::Pair(key, value) => (key, value),
            // `{}`
            _ => (Ty::Never, Ty::Never),
        }
    }

    /// The parts of a tuple.
    pub fn parts(&self, id: TypeId) -> Rc<[Ty]> {
        match &self.list.borrow()[id].0 {
            Inner::Parts(parts) => parts.clone(),
            _ => unreachable!("only a tuple has parts"),
        }
    }

    pub fn function_type(&self, id: TypeId) -> Rc<FunctionType> {
        match &self.list.borrow()[id].0 {
            Inner::Function(ty) => ty.clone(),
            _ => unreachable!("this is not a type of a lambda"),
        }
    }

    /// The number of a type that is already here.
    pub fn function_of(&self, ty: &FunctionType) -> Ty {
        self.function(ty.params.clone(), ty.result, ty.raises.clone())
    }

    /// The type of the lambda, if this is a lambda or a lambda with `?`.
    pub fn lambda(&self, ty: Ty) -> Option<Rc<FunctionType>> {
        match self.without_nil(ty) {
            Ty::Function(id) => Some(self.function_type(id)),
            _ => None,
        }
    }

    /// What `await` of a value of this type gives, if this is `Future(T)`.
    pub fn answer(&self, ty: Ty) -> Option<Rc<FunctionType>> {
        match self.without_nil(ty) {
            Ty::Future(id) => Some(self.function_type(id)),
            _ => None,
        }
    }

    /// What a value from the code becomes at run time in a place of this type.
    pub fn wanted(&self, ty: Ty) -> Option<Wanted> {
        match self.without_nil(ty) {
            Ty::Float => Some(Wanted::Float),
            Ty::Enum(id) => Some(Wanted::Enum(self.base(id))),
            _ => None,
        }
    }

    // Types with parameters

    /// New names of types that are not known yet.
    pub fn new_params(&self, names: impl Iterator<Item = Rc<str>>) -> Params {
        let mut params = self.params.borrow_mut();
        let first = params.len();
        params.extend(names);
        (first..params.len()).collect()
    }

    pub fn param_name(&self, param: ParamId) -> Rc<str> {
        self.params.borrow()[param].clone()
    }

    /// Remembers the parameters of a class, a struct or an `enum`.
    pub fn declare(&self, base: Ty, params: Params) {
        let mut generic = self.generic.borrow_mut();
        if params.is_empty() {
            // A mistake in the console could leave another type with this number.
            generic.remove(&base);
        } else {
            generic.insert(base, params);
        }
    }

    /// The parameters of a type from the program itself.
    pub fn params_of(&self, base: Ty) -> Option<Params> {
        self.generic.borrow().get(&base).cloned()
    }

    /// `Stack(Int)`: `base` is `Stack`. With its own parameters it is the type `self` has inside.
    pub fn with_args(&self, base: Ty, args: Vec<Ty>) -> Ty {
        let own = self.params_of(base);
        let is_own = own.is_some_and(|own| {
            let own = own.iter().map(|param| Ty::Param(*param));
            own.eq(args.iter().copied())
        });
        if is_own {
            return base;
        }
        let Some(number) = self.number(Inner::Made(base, args.into())) else {
            return Ty::Dynamic;
        };
        match base {
            Ty::Struct(_) => Ty::Struct(made_id(number)),
            Ty::Enum(_) => Ty::Enum(made_id(number)),
            _ => Ty::Class(made_id(number)),
        }
    }

    /// What the class or the `enum` with this number was made from.
    pub(crate) fn made_from(&self, number: usize) -> (usize, Rc<[Ty]>) {
        match &self.list.borrow()[number].0 {
            Inner::Made(Ty::Class(base) | Ty::Struct(base) | Ty::Enum(base), args) => {
                (*base, args.clone())
            }
            _ => unreachable!("this is not a type with types in parentheses"),
        }
    }

    /// The type a type with types in parentheses was made from, and these types.
    pub(crate) fn made_of(&self, number: usize) -> (Ty, Rc<[Ty]>) {
        match &self.list.borrow()[number].0 {
            Inner::Made(base, args) => (*base, args.clone()),
            _ => unreachable!("this is not a type with types in parentheses"),
        }
    }

    /// The number of a class or an `enum` in the program itself.
    pub fn base(&self, id: usize) -> usize {
        made_number(id).map_or(id, |number| self.made_from(number).0)
    }

    /// The types in parentheses, and inside the declaration its parameters. `None` if the type has
    /// no parameters.
    pub fn args(&self, ty: Ty) -> Option<Rc<[Ty]>> {
        let (Ty::Class(id) | Ty::Struct(id) | Ty::Enum(id)) = ty else {
            return None;
        };
        if let Some(number) = made_number(id) {
            return Some(self.made_from(number).1);
        }
        let params = self.params_of(ty)?;
        Some(params.iter().map(|param| Ty::Param(*param)).collect())
    }

    /// The type without the types in parentheses.
    pub fn base_type(&self, ty: Ty) -> Ty {
        match ty {
            Ty::Class(id) => Ty::Class(self.base(id)),
            Ty::Struct(id) => Ty::Struct(self.base(id)),
            Ty::Enum(id) => Ty::Enum(self.base(id)),
            ty => ty,
        }
    }

    /// The type with other types right inside: each one goes through `change`.
    pub fn map(&self, ty: Ty, change: &mut dyn FnMut(Ty) -> Ty) -> Ty {
        match ty {
            _ if ty.is_empty() => ty,
            Ty::Array(id) => {
                let item = change(self.item(id));
                self.array(item)
            }
            Ty::Set(id) => {
                let item = change(self.item(id));
                self.set(item)
            }
            Ty::Type(id) => {
                let item = change(self.item(id));
                self.type_of(item)
            }
            Ty::Optional(id) => {
                let item = change(self.item(id));
                self.optional(item)
            }
            Ty::Hash(id) => {
                let (key, value) = self.pair(id);
                let (key, value) = (change(key), change(value));
                self.hash(key, value)
            }
            Ty::Tuple(id) => {
                let parts = self.parts(id).iter().map(|part| change(*part)).collect();
                self.tuple(parts)
            }
            Ty::Function(id) => {
                let ty = self.function_type(id);
                let params = ty.params.iter().map(|param| change(*param)).collect();
                let result = change(ty.result);
                self.function(params, result, ty.raises.clone())
            }
            Ty::Future(id) => {
                let ty = self.function_type(id);
                self.future(change(ty.result), ty.raises.clone())
            }
            Ty::Class(_) | Ty::Struct(_) | Ty::Enum(_) => match self.args(ty) {
                Some(args) => {
                    let args = args.iter().map(|arg| change(*arg)).collect();
                    self.with_args(self.base_type(ty), args)
                }
                None => ty,
            },
            ty => ty,
        }
    }

    /// The type where `args` stand instead of `params`.
    pub fn replace(&self, ty: Ty, params: &[ParamId], args: &[Ty]) -> Ty {
        if params.is_empty() {
            return ty;
        }
        match ty {
            Ty::Param(id) => {
                let place = params.iter().position(|param| *param == id);
                place
                    .and_then(|place| args.get(place))
                    .copied()
                    .unwrap_or(ty)
            }
            ty => self.map(ty, &mut |ty| self.replace(ty, params, args)),
        }
    }

    /// Everything in the type with the nested ones, the type itself goes first. `false` stops.
    pub fn walk(&self, ty: Ty, see: &mut dyn FnMut(Ty) -> bool) -> bool {
        if !see(ty) {
            return false;
        }
        match ty {
            Ty::Function(id) | Ty::Future(id) => {
                let ty = self.function_type(id);
                let mut parts = ty.params.iter().chain([&ty.result]);
                parts.all(|part| self.walk(*part, see))
            }
            Ty::Class(_) | Ty::Struct(_) | Ty::Enum(_) => {
                let args = self.args(ty).unwrap_or_default();
                args.iter().all(|arg| self.walk(*arg, see))
            }
            ty if ty.is_empty() => true,
            ty => self.inside(ty).iter().all(|part| self.walk(*part, see)),
        }
    }

    /// Whether one of these parameters is somewhere in the type.
    pub fn mentions(&self, ty: Ty, params: &[ParamId]) -> bool {
        !self.walk(
            ty,
            &mut |ty| !matches!(ty, Ty::Param(id) if params.contains(&id)),
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    /// The innermost region the block lies in.
    pub region: Option<RegionId>,
    pub instrs: Vec<Instr>,
    pub end: End,
}

/// A part of the code whose exits are caught. It adds nothing to the normal course of the program:
/// it is looked at only when a call returned an error or is being interrupted.
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    /// The region around. The code of the catching part itself already lies in it.
    pub outer: Option<RegionId>,
    pub kind: RegionKind,
    /// The whole `begin`, `value rescue fallback` or call with `!`. The region can have no code.
    pub span: Span,
    /// How many iterations of this call were started before the region. The rest are ended on the
    /// jump.
    pub walks: usize,
    /// Which errors this `rescue` catches, `None` is any. The handler also gets other errors that
    /// were raised, but not errors in the code or about actors.
    pub catches: Option<Rc<[ClassId]>>,
}

/// What the region catches and which block to go to after that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionKind {
    /// Only an error, and puts it into this variable.
    Rescue { error: VarId, handler: BlockId },
    /// The code after which `finally` runs: any exit. The exit waits until the body ends.
    Finally { body: BlockId },
    /// The `finally` body itself. It catches nothing, but an exit from here replaces the one that
    /// waits. A `panic` cannot be replaced, it goes on by itself, and `exit` replaces only a
    /// `panic` or another `exit`.
    FinallyBody,
    /// The `find!` call itself, without its arguments: an error from it becomes a `panic`.
    Bang,
}

/// How a block ends.
#[derive(Clone, Debug, PartialEq)]
pub enum End {
    Jump(BlockId),
    Branch {
        condition: VarId,
        yes: BlockId,
        no: BlockId,
    },
    Return(VarId),
    /// A jump that leaves code with `finally` or the `finally` itself.
    JumpOut(BlockId),
    /// The same for `return`.
    ReturnOut(VarId),
    /// The end of a `finally` body: continues the exit that was waiting.
    Resume,
    /// `break` in a language block: interrupts the call the block is passed to and gives its
    /// result.
    Break(VarId),
    /// `return` in a language block: ends the function in whose text it is written.
    ReturnOuter(VarId),
    /// Raises a ready error. The region around gets it, or the calling function if there is none.
    Raise(VarId),
}

/// A variable of the function a language block is written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OuterVar {
    /// How many language blocks are between this code and the variable, at least 1.
    pub level: usize,
    pub var: VarId,
}

/// What to take from a `Hash` when iterating. For an array and a `Set` it is always `Key`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemPart {
    Key,
    Value,
}

/// What is passed to a call as a block.
#[derive(Clone, Debug, PartialEq)]
pub enum BlockSource {
    /// The body of a language block written after the call.
    Code(FuncId),
    /// `&f`. Whether it is a lambda is seen only at run time.
    Value {
        value: VarId,
        /// The result of the lambda is replaced with `nil`: the type of the variable says so.
        discard: bool,
    },
    /// `&block`: the block passed to the function that is `level` language blocks above.
    Own { level: usize, discard: bool },
}

/// What stands in the code in place of a value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Literal {
    /// An integer.
    Int,
    /// A symbol.
    Symbol,
    #[default]
    Other,
}

/// How the arguments are written. Which method or lambda is called is seen only at run time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Written {
    /// Numbers of the arguments where the code has an integer.
    pub ints: Vec<usize>,
    /// Numbers of the arguments where the code has a symbol.
    pub symbols: Vec<usize>,
    /// Names of the named arguments in order. They go after the ordinary ones.
    pub labels: Vec<Rc<str>>,
}

impl Written {
    /// Adds an argument with this number.
    pub fn add(&mut self, arg: usize, literal: Literal) {
        match literal {
            Literal::Int => self.ints.push(arg),
            Literal::Symbol => self.symbols.push(arg),
            Literal::Other => {}
        }
    }

    pub fn literal(&self, arg: usize) -> Literal {
        if self.ints.contains(&arg) {
            Literal::Int
        } else if self.symbols.contains(&arg) {
            Literal::Symbol
        } else {
            Literal::Other
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Instr {
    /// Where to write the result.
    pub target: VarId,
    pub kind: InstrKind,
    pub span: Span,
}

/// Looks for a remembered value.
#[derive(Clone, Debug, PartialEq)]
pub struct Recall {
    pub object: VarId,
    /// The table is here, and the slots after it hold one argument for each parameter: the types of
    /// the others are compared with it.
    pub slot: SlotId,
    pub args: Vec<VarId>,
    /// The names for errors.
    pub method: Rc<str>,
    pub params: Vec<Rc<str>>,
}

/// A field of a decorator in an object. Each `@name` of each method has its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotId {
    /// The function of the decorator.
    pub func: FuncId,
    pub index: usize,
}

/// The level of a record in the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    pub const ALL: [Self; 4] = [Self::Debug, Self::Info, Self::Warn, Self::Error];

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.name() == name)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

/// The code of a timer.
#[derive(Clone, Debug, PartialEq)]
pub enum TimerSource {
    /// The name of a hidden method of the actor.
    Method(Rc<str>),
    Lambda(VarId),
}

/// The error of `InstrKind::Wrong`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrong {
    /// `CallError`.
    Call,
    /// `NoMethodError`.
    Method,
    /// `TypeError`.
    Type,
}

#[derive(Clone, Debug, PartialEq)]
pub enum InstrKind {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Symbol(Rc<str>),
    Str(Rc<str>),
    /// The value of a variable. Copies a struct, like the other reads do: `Outer`, `Load`, `Const`,
    /// `Field`, `Index` and `Method`, if it reads a field.
    Copy(VarId),
    /// Puts a ready value into a variable. Nobody else needs it, so there is no copy.
    Move(VarId),
    Outer(OuterVar),
    /// The same read but without a copy: a dot, `[ ]` or `<<` follows. The struct stays where it
    /// lies, and along with it we remember whether it can be changed.
    Place(Box<InstrKind>),
    /// `x.name` without arguments, also without a copy. If it is not a field, a normal call.
    Member {
        object: VarId,
        name: Rc<str>,
        /// How `x.name` is written in the code, for the text of `panic`.
        path: Rc<str>,
    },
    /// `x.as(Int)`: the same value, or a `panic` if it has another type.
    Cast {
        value: VarId,
        ty: Ty,
        /// `x.to(Array(Int))`: looks into collections and copies them.
        copy: bool,
    },
    /// A copy of `self` of a struct for a lambda. It cannot be changed.
    Snapshot(VarId),
    /// What gets from one actor to another instead of this value: a full copy of the data.
    Message(VarId),
    /// Changes an outer variable, the result is its new value.
    SetOuter(OuterVar, VarId),
    /// A new cell in the heap with this value. Both the function and the lambdas see it.
    NewCell(VarId),
    /// Whether the object already has this field of a decorator.
    HasSlot {
        object: VarId,
        slot: SlotId,
    },
    /// The cell with a field of a decorator.
    Slot {
        object: VarId,
        slot: SlotId,
    },
    /// Leaves this cell in the object for the next calls.
    SetSlot {
        object: VarId,
        slot: SlotId,
        cell: VarId,
    },
    /// What `@memoized` has remembered for these arguments: a tuple of one value or `nil`. The
    /// table is in the object.
    Recall(Box<Recall>),
    /// Lambdas that create the marks of the object, only the ones that can be of this type.
    Marks {
        object: VarId,
        ty: VarId,
    },
    /// The ready marks of this type.
    OnlyMarks {
        marks: VarId,
        ty: VarId,
    },
    /// Remembers the value for these arguments.
    Remember {
        object: VarId,
        slot: SlotId,
        args: Vec<VarId>,
        value: VarId,
    },
    /// The value from a cell.
    Load(VarId),
    /// Changes the value in a cell, the result is the new value.
    Store {
        cell: VarId,
        value: VarId,
    },
    /// Creates a lambda with these cells.
    Lambda {
        func: FuncId,
        cells: Vec<VarId>,
    },
    Const(ConstId),
    /// Writes a constant, the result is its value.
    SetConst(ConstId, VarId),
    Unary(UnaryOp, VarId),
    /// An operator between an `Int` and a number from the code. Only `shorten` makes it, right before
    /// the run.
    WithInt {
        op: BinaryOp,
        left: VarId,
        right: i64,
    },
    Binary {
        op: BinaryOp,
        left: VarId,
        right: VarId,
        /// What stands on the right in the code.
        literal: Literal,
    },
    /// Converts a value to a string, as for output.
    Text(VarId),
    /// Converts a value to a string, as inside an array.
    Shown(VarId),
    /// The default look of an object: its own `to_s` is not called.
    Plain(VarId),
    /// `x.hash` of an object: its own, or the built-in one if there is none.
    Hash(VarId),
    /// The built-in `hash` of an object: its own is not called.
    PlainHash(VarId),
    /// Whether it is the same object.
    Same(VarId, VarId),
    /// Joins ready strings.
    Concat(Vec<VarId>),
    /// A range bound: the same value if it is an `Int`.
    Bound(VarId),
    /// A range with these bounds, `Bound` has already checked them.
    Range {
        /// `None` in `..5`
        start: Option<VarId>,
        /// `None` in `1..`
        end: Option<VarId>,
        exclusive: bool,
    },
    Array(Vec<VarId>),
    /// A new `Hash` of these keys and values.
    NewHash(Vec<(VarId, VarId)>),
    NewSet(Vec<VarId>),
    /// A new array of the elements of these arrays. Nobody else needs them, they are left empty.
    Join(Vec<VarId>),
    /// A new `Set` of the elements of this array.
    SetFrom(VarId),
    /// `items.sum` for `Array(Float)`: an empty array gives `0.0` and not `0`.
    Sum(VarId),
    Tuple(Vec<VarId>),
    /// Stops the program if this is not a tuple of `count` parts. Nobody needs the result.
    CheckTuple {
        value: VarId,
        count: usize,
        /// Set for `a, b = ...`: the places as written. For an array `panic` will show `a, b, *_`.
        places: Option<Rc<str>>,
    },
    /// The same for unpacking with `*`: it is an array or a tuple with at least `count` parts.
    CheckParts {
        value: VarId,
        count: usize,
    },
    /// A copy of the part of a tuple or an array with this number. `CheckTuple` or `CheckParts` has
    /// already checked that it exists.
    Part {
        value: VarId,
        index: usize,
        /// Count from the end, the last part has number 0.
        from_end: bool,
    },
    /// A new array of copies of the parts, except the `before` first and the `after` last ones.
    Rest {
        value: VarId,
        before: usize,
        after: usize,
    },
    Index {
        target: VarId,
        args: Vec<VarId>,
        written: Written,
    },
    /// Replaces an element or calls the object's own `[]=`. Nobody needs the result.
    SetIndex {
        target: VarId,
        /// The indexes, the new value is the last.
        args: Vec<VarId>,
        written: Written,
    },
    /// Starts iterating over an array, a `Hash`, a `Set` or a range, the result is its size. The
    /// size does not change until the iteration ends.
    Walk {
        items: VarId,
        /// Set if `for` has two places: as they are written, for the text of `panic`.
        pair: Option<Rc<str>>,
    },
    /// A copy of the element with this number. The iteration has started, the number is less than
    /// the size.
    Item {
        items: VarId,
        index: VarId,
        part: ItemPart,
    },
    /// Ends the last iteration started in this function call.
    EndWalk,
    Call {
        func: FuncId,
        args: Vec<VarId>,
        block: Option<BlockSource>,
    },
    /// Calls the block passed to the function that is `level` language blocks above.
    CallBlock {
        level: usize,
        args: Vec<VarId>,
        /// There are no names here: with `block.call` that is an error before the run.
        written: Written,
    },
    /// A new array of the elements of what stands after `*` in a call. Structs in it are copies.
    /// There are no more elements than a call can have arguments.
    Splat(VarId),
    /// The same for `*` in `[ ]` and `Set[ ]`, without the limit.
    Elements(VarId),
    /// A call with `*items`: how many arguments it has is seen only at run time.
    Spread(Box<Spread>),
    /// Stops the program if this is a struct: its `with` cannot have `*`. Nobody needs the result.
    CheckWith(VarId),
    /// An `enum` variant with this data.
    Variant {
        of: EnumId,
        /// Number of the variant.
        variant: usize,
        data: Vec<VarId>,
    },
    // Checks of `in` branches. The result is a `Bool`, a value of another type gives a `panic`.
    /// Whether the value is equal to the literal from the branch.
    IsLiteral {
        value: VarId,
        literal: VarId,
    },
    /// Whether the number lies in the range from the branch, like `include?`.
    InRange {
        value: VarId,
        range: VarId,
    },
    /// Whether it is this variant or symbol. `count` is how much data it has in the branch.
    IsVariant {
        value: VarId,
        name: Rc<str>,
        count: usize,
    },
    /// Whether it is a struct `class`, or, if that is a class, an object of it or of a subclass.
    IsClass {
        value: VarId,
        class: ClassId,
    },
    /// Whether it is this error. `value` is always an error: `rescue` caught it.
    IsError {
        value: VarId,
        class: ClassId,
    },
    /// The data with this number of the variant `name`. That it is this variant has already been
    /// checked.
    Data {
        value: VarId,
        name: Rc<str>,
        index: usize,
    },
    /// No branch matched these values: stops the program.
    NoBranch {
        /// The function the branches are in. `case` has none.
        def: Option<Rc<str>>,
        values: Vec<VarId>,
    },
    /// A new object, its fields have no values yet.
    New(ClassId),
    /// Checks that all fields of a new object have values. The result is the object itself.
    Ready(VarId),
    /// `super` in an own `new`: creates the object and gives values to its fields. `seed` is the
    /// hidden parameter of `new`: `nil`, or what a subclass has made with `Seed`.
    Build {
        class: ClassId,
        seed: VarId,
        values: Vec<(FieldId, VarId)>,
    },
    /// A new actor: its own code gives it default values and runs `on_start`. The values are already
    /// copies.
    Spawn {
        class: ClassId,
        values: Vec<(FieldId, VarId)>,
        /// `Root.spawn` and `Wallet.at(5)`: its owner is the supervisor and not the actor whose code this is.
        under_root: bool,
    },
    /// The reference to this `single actor`. If it has not started yet, starts it.
    Single(ClassId),
    /// A reference to a free actor from this `pool`. If there is none, starts one more while the
    /// pool is not full.
    Pool(ClassId),
    /// Starts all actors of this `pool` that have not started yet.
    StartPool(ClassId),
    /// What a subclass tells the own `new` of an ancestor: its class and values of the fields it
    /// adds. It is an object that is never seen by the program. `from` is set in an own `new`: its
    /// hidden parameter, it can come from a subclass of this one.
    Seed {
        class: ClassId,
        from: Option<VarId>,
        values: Vec<(FieldId, VarId)>,
    },
    /// The field itself of an object of this class, bypassing the getter.
    Field {
        object: VarId,
        class: ClassId,
        field: FieldId,
    },
    /// A parent field by its bare name in a subclass, without a copy: a dot, `[ ]` or `<<` follows.
    /// Does not call the getter, but if the field has a setter, a struct in it cannot be changed.
    ParentPlace {
        object: VarId,
        class: ClassId,
        field: FieldId,
    },
    /// Changes the field itself, bypassing the setter. The result is the new value.
    SetField {
        object: VarId,
        class: ClassId,
        field: FieldId,
        value: VarId,
    },
    /// `x.name = value`: the setter or the field is looked up at run time.
    SetName {
        object: VarId,
        name: Rc<str>,
        value: VarId,
        /// What stands on the right in the code.
        literal: Literal,
    },
    /// The same value, or a `panic` if it is `nil`.
    NotNil {
        value: VarId,
        /// The name of the call together with `!`, for the text of `panic`.
        name: Rc<str>,
        /// Set if the method is chosen at run time: the object it was called on. Whether `nil` may
        /// be returned is also seen only there.
        receiver: Option<VarId>,
    },
    /// Prints a ready string. Without it prints an empty one.
    Puts(Option<VarId>),
    /// The error for `raise`: remembers its place if it has not been raised yet. Another value
    /// stops the program.
    Raised(VarId),
    /// Stops the program if `value` is `false` or `nil`. The place of the instruction is the
    /// condition. The result is `nil`.
    Assert {
        value: VarId,
        compared: Checked,
    },
    /// Stops the program: the `assert_raises` block or a command of an example did not give what
    /// was expected. The place of the instruction is the whole call or the comment.
    Unexpected {
        /// `assert_raises` or `example`, for the text.
        what: &'static str,
        expected: Rc<str>,
        /// The error or the ready text of the value we got. `None` if there was no error.
        got: Option<VarId>,
    },
    /// Stops the program with this ready string.
    Panic(VarId),
    /// The code itself is wrong here, and this is known only now. The ready string tells why.
    Wrong(VarId, Wrong),
    /// Stops the program: the condition of the contract is false. The place is the contract itself.
    Broken(ContractKind),
    /// All `requires` are fine, the method starts now.
    Accept,
    /// Only for `dzyga build`: what is left of a call after its code has been put in its place.
    Inline(Inline),
    /// Only for `dzyga build`: what `dzyga run` does with objects by itself.
    Object(ObjectOp),
    /// The value for `old(...)`. It is a `panic` if the method can change it.
    Old(VarId),
    /// `quote` in a macro: the values of `$` in the quote that starts at this place.
    Quote {
        id: usize,
        values: Vec<VarId>,
    },
    /// Ends the program with this code. If it is not an `Int`, a `panic`.
    Exit(VarId),
    /// The `dbg` output: the place of the instruction, the code from `expr` and the ready string
    /// `text`.
    Dbg {
        /// The expression inside `dbg`.
        expr: Span,
        text: VarId,
    },
    /// `debugger`. `cells` are the cells of the variables that are visible there.
    Debugger {
        point: PointId,
        cells: Vec<VarId>,
    },
    /// `Log.info(text, name: value)`. `values` are ready strings. If `text` is not a string, a
    /// `panic`.
    Log {
        level: Level,
        text: VarId,
        values: Vec<LogValue>,
    },
    /// `every` or `after`: this actor runs the code later. If `time` is not a `Duration`, a `panic`.
    Timer {
        actor: VarId,
        word: TimerWord,
        time: VarId,
        code: TimerSource,
    },
    /// `Events.publish(event)`. If this is not an object of a class or a struct, a `panic`.
    Publish(VarId),
    /// The next line of input or `nil`.
    Gets {
        /// `InputError`
        error: ClassId,
    },
    /// `ENV["HOME"]`: the variable or `nil`. If the name is not a string, a `panic`.
    EnvVar(VarId),
    /// `Dzyga.env`
    Environment,
    /// The next number of the `sequence` from this function: 1, 2 and so on in one process.
    Sequence(FuncId),
    /// `File.read!(path)` in a macro: the text of the file.
    ReadFile(VarId),
    /// `example.run` in the `around` of a test with this number.
    RunExample(FuncId),
    /// `stub Http.get(...)`: until the end of the test calls of this function run the lambda from
    /// the variable. Each call becomes an object of the first class, the value is an object of the
    /// second one.
    Stub {
        func: FuncId,
        code: VarId,
        call: ClassId,
        result: ClassId,
    },
    /// A type in the place of `Type(T)`.
    Type(Ty),
    /// The JSON of a value.
    ToJson(VarId),
    /// `JSON.parse(text, type)`
    ParseJson {
        text: VarId,
        ty: Ty,
        /// `JsonError`
        error: ClassId,
    },
    /// The whole body of a `rust def`: a call of a function in Rust.
    Rust {
        function: Rc<RustFunction>,
        args: Vec<VarId>,
        /// The type of the result.
        ty: Ty,
        /// `RustError`, if the function can raise it.
        error: Option<ClassId>,
    },
    /// The method is looked up at run time by the type of the value. Reading a field through a dot
    /// is here too.
    Method {
        receiver: VarId,
        /// Without `!`.
        name: Rc<str>,
        /// Whether `!` follows the name: before the call we check that it changes something there.
        bang: bool,
        args: Vec<VarId>,
        written: Written,
        block: Option<BlockSource>,
    },
}

/// See `InstrKind::Object`. A class here is the one of the variable or its ancestor.
#[derive(Clone, Debug, PartialEq)]
pub enum ObjectOp {
    /// Whether it was made of this very class.
    Exactly {
        object: VarId,
        class: ClassId,
    },
    /// Its method starts: until the end `invariant` is not checked. Gives `false` if another method
    /// has already done this.
    Open(VarId),
    Shut(VarId),
    /// Checks a function with `invariant` lines. `after` is the method that has just ended.
    Invariant {
        func: FuncId,
        object: VarId,
        after: Option<Rc<str>>,
    },
    /// Stops the program if the field has no value.
    Need {
        object: VarId,
        class: ClassId,
        field: FieldId,
        absent: Absent,
    },
    /// Whether the value of this `lazy` field must be computed now. Stops the program if it is
    /// being computed already.
    Start {
        object: VarId,
        class: ClassId,
        field: FieldId,
    },
    /// The program never gets here: there are no such objects.
    Never,
}

/// When a field turned out to have no value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Absent {
    Yet,
    AfterNew,
}

impl ObjectOp {
    pub fn object(&self) -> Option<VarId> {
        match self {
            Self::Exactly { object, .. }
            | Self::Open(object)
            | Self::Shut(object)
            | Self::Invariant { object, .. }
            | Self::Need { object, .. }
            | Self::Start { object, .. } => Some(*object),
            Self::Never => None,
        }
    }
}

/// See `InstrKind::Inline`.
#[derive(Clone, Debug, PartialEq)]
pub enum Inline {
    /// The code of a call starts: it needs room for one more call, and its own depth counts it
    /// already.
    Enter,
    /// Takes the array out of a variable that is not needed any more.
    Take(VarId),
    /// Checks the collection and the number that a method of the library got before it starts.
    Check {
        name: Rc<str>,
        items: VarId,
        count: Option<VarId>,
    },
    /// These arguments of a call with `borrow mut` cannot be one array.
    Apart { args: [VarId; 2], reason: Rc<str> },
    /// Sorts numbers in an array right where they lie.
    Sort(VarId),
    /// The last number of a range that is not empty and has an end.
    Last(VarId),
}

impl Inline {
    fn uses(&self) -> Vec<VarId> {
        match self {
            Self::Enter => Vec::new(),
            Self::Take(value) | Self::Sort(value) | Self::Last(value) => vec![*value],
            Self::Check { items, count, .. } => std::iter::once(*items).chain(*count).collect(),
            Self::Apart { args, .. } => args.to_vec(),
        }
    }
}

/// `sum: 100` in a call of `Log`.
#[derive(Clone, Debug, PartialEq)]
pub struct LogValue {
    pub name: Rc<str>,
    pub value: VarId,
    /// The ready string.
    pub shown: VarId,
}

/// A call with `*items`. Behind a `Box` so that the other instructions do not get larger.
#[derive(Clone, Debug, PartialEq)]
pub struct Spread {
    pub call: SpreadCall,
    pub args: Vec<VarId>,
    /// Numbers of the arguments with `*` in order. These variables hold what `Splat` gave.
    pub splats: Vec<usize>,
    /// The numbers here are also those before the unpacking.
    pub written: Written,
    pub block: Option<BlockSource>,
}

/// What to call with the ready arguments.
#[derive(Clone, Debug, PartialEq)]
pub enum SpreadCall {
    Function {
        func: FuncId,
        /// For the text of `panic`.
        name: Rc<str>,
        /// A method has it: its `self`.
        object: Option<VarId>,
        params: Vec<MethodParam>,
    },
    /// The same as `InstrKind::Method`.
    Method {
        receiver: VarId,
        name: Rc<str>,
        bang: bool,
    },
    /// The block passed to the function that is `level` language blocks above.
    Block { level: usize },
    /// Nothing: the result is an array of the arguments themselves.
    Array,
}

impl InstrKind {
    /// The same with the numbers of classes and enums from the program itself: nothing depends on
    /// `Int` in `Stack(Int)` at run time.
    pub(crate) fn without_types(mut self, types: &Types) -> Self {
        match &mut self {
            Self::Place(read) => {
                let inner = std::mem::replace(&mut **read, Self::Nil);
                **read = inner.without_types(types);
            }
            Self::New(id)
            | Self::Build { class: id, .. }
            | Self::Spawn { class: id, .. }
            | Self::Seed { class: id, .. }
            | Self::Variant { of: id, .. }
            | Self::IsClass { class: id, .. }
            | Self::IsError { class: id, .. }
            | Self::Field { class: id, .. }
            | Self::ParentPlace { class: id, .. }
            | Self::SetField { class: id, .. } => *id = types.base(*id),
            _ => {}
        }
        self
    }

    /// What is passed to the call as a block.
    pub fn block(&self) -> Option<&BlockSource> {
        match self {
            Self::Call { block, .. } | Self::Method { block, .. } => block.as_ref(),
            Self::Spread(spread) => spread.block.as_ref(),
            _ => None,
        }
    }

    /// The variables this instruction reads, in no particular order.
    pub fn uses(&self) -> Vec<VarId> {
        let block = |block: &Option<BlockSource>| match block {
            Some(BlockSource::Value { value, .. }) => Some(*value),
            _ => None,
        };
        match self {
            Self::Nil
            | Self::Bool(_)
            | Self::Int(_)
            | Self::Float(_)
            | Self::Symbol(_)
            | Self::Str(_)
            | Self::Outer(_)
            | Self::Const(_)
            | Self::EndWalk
            | Self::New(_)
            | Self::Single(_)
            | Self::Pool(_)
            | Self::StartPool(_)
            | Self::RunExample(_)
            | Self::Sequence(_)
            | Self::Broken(_)
            | Self::Accept
            | Self::Environment
            | Self::Type(_)
            | Self::Gets { .. } => Vec::new(),
            Self::Inline(inline) => inline.uses(),
            Self::Object(object) => object.object().into_iter().collect(),
            Self::Lambda { cells, .. } | Self::Debugger { cells, .. } => cells.clone(),
            Self::SetSlot { object, cell, .. } => vec![*object, *cell],
            Self::Build { seed, values, .. } => {
                let values = values.iter().map(|(_, value)| *value);
                std::iter::once(*seed).chain(values).collect()
            }
            Self::Spawn { values, .. } => values.iter().map(|(_, value)| *value).collect(),
            Self::Seed { from, values, .. } => {
                let values = values.iter().map(|(_, value)| *value);
                from.iter().copied().chain(values).collect()
            }
            Self::Recall(recall) => {
                let args = recall.args.iter().copied();
                std::iter::once(recall.object).chain(args).collect()
            }
            Self::Marks { object: one, ty } | Self::OnlyMarks { marks: one, ty } => vec![*one, *ty],
            Self::Remember {
                object,
                args,
                value,
                ..
            } => {
                let args = args.iter().copied();
                [*object, *value].into_iter().chain(args).collect()
            }
            Self::Copy(value)
            | Self::Old(value)
            | Self::Move(value)
            | Self::Cast { value, .. }
            | Self::Snapshot(value)
            | Self::Message(value)
            | Self::SetOuter(_, value)
            | Self::NewCell(value)
            | Self::Load(value)
            | Self::SetConst(_, value)
            | Self::Unary(_, value)
            | Self::WithInt { left: value, .. }
            | Self::Text(value)
            | Self::Shown(value)
            | Self::Plain(value)
            | Self::Hash(value)
            | Self::PlainHash(value)
            | Self::Bound(value)
            | Self::SetFrom(value)
            | Self::Sum(value)
            | Self::HasSlot { object: value, .. }
            | Self::Slot { object: value, .. }
            | Self::CheckTuple { value, .. }
            | Self::CheckParts { value, .. }
            | Self::Part { value, .. }
            | Self::Rest { value, .. }
            | Self::Walk { items: value, .. }
            | Self::Splat(value)
            | Self::Stub { code: value, .. }
            | Self::Elements(value)
            | Self::CheckWith(value)
            | Self::IsVariant { value, .. }
            | Self::IsClass { value, .. }
            | Self::IsError { value, .. }
            | Self::Data { value, .. }
            | Self::Ready(value)
            | Self::Raised(value)
            | Self::Panic(value)
            | Self::Wrong(value, _)
            | Self::ReadFile(value)
            | Self::EnvVar(value)
            | Self::ToJson(value)
            | Self::ParseJson { text: value, .. }
            | Self::Exit(value)
            | Self::Publish(value)
            | Self::Dbg { text: value, .. }
            | Self::Member { object: value, .. }
            | Self::Field { object: value, .. }
            | Self::ParentPlace { object: value, .. } => vec![*value],
            Self::Log { text, values, .. } => {
                let values = values.iter().flat_map(|one| [one.value, one.shown]);
                std::iter::once(*text).chain(values).collect()
            }
            Self::Timer {
                actor, time, code, ..
            } => match code {
                TimerSource::Method(_) => vec![*actor, *time],
                TimerSource::Lambda(code) => vec![*actor, *time, *code],
            },
            Self::Place(read) => read.uses(),
            Self::Store { cell: a, value: b }
            | Self::Same(a, b)
            | Self::Binary {
                left: a, right: b, ..
            }
            | Self::Item {
                items: a, index: b, ..
            }
            | Self::IsLiteral {
                value: a,
                literal: b,
            }
            | Self::InRange { value: a, range: b }
            | Self::SetField {
                object: a,
                value: b,
                ..
            }
            | Self::SetName {
                object: a,
                value: b,
                ..
            } => vec![*a, *b],
            Self::Concat(values)
            | Self::Array(values)
            | Self::NewSet(values)
            | Self::Join(values)
            | Self::Tuple(values)
            | Self::Rust { args: values, .. }
            | Self::Quote { values, .. }
            | Self::CallBlock { args: values, .. }
            | Self::Variant { data: values, .. }
            | Self::NoBranch { values, .. } => values.clone(),
            Self::NewHash(pairs) => pairs.iter().flat_map(|(a, b)| [*a, *b]).collect(),
            Self::Range { start, end, .. } => start.iter().chain(end).copied().collect(),
            Self::Index { target, args, .. } | Self::SetIndex { target, args, .. } => {
                std::iter::once(target).chain(args).copied().collect()
            }
            Self::NotNil {
                value, receiver, ..
            } => std::iter::once(value).chain(receiver).copied().collect(),
            Self::Puts(value) | Self::Unexpected { got: value, .. } => {
                value.iter().copied().collect()
            }
            Self::Assert { value, compared } => {
                let compared = match compared {
                    Checked::One | Checked::Match => Vec::new(),
                    Checked::Sides(_, left, right) => vec![*left, *right],
                    Checked::Subject(subject) => vec![*subject],
                };
                std::iter::once(*value).chain(compared).collect()
            }
            Self::Call { args, block: b, .. } => args.iter().copied().chain(block(b)).collect(),
            Self::Method {
                receiver,
                args,
                block: b,
                ..
            } => {
                let args = std::iter::once(receiver).chain(args).copied();
                args.chain(block(b)).collect()
            }
            Self::Spread(spread) => {
                let object = match &spread.call {
                    SpreadCall::Function { object, .. } => *object,
                    SpreadCall::Method { receiver, .. } => Some(*receiver),
                    SpreadCall::Block { .. } | SpreadCall::Array => None,
                };
                let args = object.into_iter().chain(spread.args.iter().copied());
                args.chain(block(&spread.block)).collect()
            }
        }
    }

    /// Goes over the same variables as `uses` and can put others in their places. It does not look
    /// inside `Outer` and `SetOuter`: their variables belong to another function.
    pub(crate) fn each_var(&mut self, see: &mut dyn FnMut(&mut VarId)) {
        let block = |block: &mut Option<BlockSource>, see: &mut dyn FnMut(&mut VarId)| {
            if let Some(BlockSource::Value { value, .. }) = block {
                see(value);
            }
        };
        match self {
            Self::Nil
            | Self::Bool(_)
            | Self::Int(_)
            | Self::Float(_)
            | Self::Symbol(_)
            | Self::Str(_)
            | Self::Outer(_)
            | Self::Const(_)
            | Self::EndWalk
            | Self::New(_)
            | Self::Single(_)
            | Self::Pool(_)
            | Self::StartPool(_)
            | Self::RunExample(_)
            | Self::Sequence(_)
            | Self::Broken(_)
            | Self::Accept
            | Self::Environment
            | Self::Type(_)
            | Self::Gets { .. } => {}
            Self::Object(object) => match object {
                ObjectOp::Exactly { object, .. }
                | ObjectOp::Open(object)
                | ObjectOp::Shut(object)
                | ObjectOp::Invariant { object, .. }
                | ObjectOp::Need { object, .. }
                | ObjectOp::Start { object, .. } => see(object),
                ObjectOp::Never => {}
            },
            Self::Inline(inline) => match inline {
                Inline::Enter => {}
                Inline::Take(value) | Inline::Sort(value) | Inline::Last(value) => see(value),
                Inline::Check { items, count, .. } => {
                    see(items);
                    count.iter_mut().for_each(see);
                }
                Inline::Apart { args, .. } => args.iter_mut().for_each(see),
            },
            Self::Lambda { cells, .. } | Self::Debugger { cells, .. } => {
                cells.iter_mut().for_each(see);
            }
            Self::SetSlot { object, cell, .. } => {
                see(object);
                see(cell);
            }
            Self::Build { seed, values, .. } => {
                see(seed);
                values.iter_mut().for_each(|(_, value)| see(value));
            }
            Self::Spawn { values, .. } => values.iter_mut().for_each(|(_, value)| see(value)),
            Self::Seed { from, values, .. } => {
                from.iter_mut().for_each(&mut *see);
                values.iter_mut().for_each(|(_, value)| see(value));
            }
            Self::Recall(recall) => {
                see(&mut recall.object);
                recall.args.iter_mut().for_each(see);
            }
            Self::Marks { object: one, ty } | Self::OnlyMarks { marks: one, ty } => {
                see(one);
                see(ty);
            }
            Self::Remember {
                object,
                args,
                value,
                ..
            } => {
                see(object);
                see(value);
                args.iter_mut().for_each(see);
            }
            Self::Copy(value)
            | Self::Old(value)
            | Self::Move(value)
            | Self::Cast { value, .. }
            | Self::Snapshot(value)
            | Self::Message(value)
            | Self::SetOuter(_, value)
            | Self::NewCell(value)
            | Self::Load(value)
            | Self::SetConst(_, value)
            | Self::Unary(_, value)
            | Self::WithInt { left: value, .. }
            | Self::Text(value)
            | Self::Shown(value)
            | Self::Plain(value)
            | Self::Hash(value)
            | Self::PlainHash(value)
            | Self::Bound(value)
            | Self::SetFrom(value)
            | Self::Sum(value)
            | Self::HasSlot { object: value, .. }
            | Self::Slot { object: value, .. }
            | Self::CheckTuple { value, .. }
            | Self::CheckParts { value, .. }
            | Self::Part { value, .. }
            | Self::Rest { value, .. }
            | Self::Walk { items: value, .. }
            | Self::Splat(value)
            | Self::Stub { code: value, .. }
            | Self::Elements(value)
            | Self::CheckWith(value)
            | Self::IsVariant { value, .. }
            | Self::IsClass { value, .. }
            | Self::IsError { value, .. }
            | Self::Data { value, .. }
            | Self::Ready(value)
            | Self::Raised(value)
            | Self::Panic(value)
            | Self::Wrong(value, _)
            | Self::ReadFile(value)
            | Self::EnvVar(value)
            | Self::ToJson(value)
            | Self::ParseJson { text: value, .. }
            | Self::Exit(value)
            | Self::Publish(value)
            | Self::Dbg { text: value, .. }
            | Self::Member { object: value, .. }
            | Self::Field { object: value, .. }
            | Self::ParentPlace { object: value, .. } => see(value),
            Self::Log { text, values, .. } => {
                see(text);
                for one in values {
                    see(&mut one.value);
                    see(&mut one.shown);
                }
            }
            Self::Timer {
                actor, time, code, ..
            } => {
                see(actor);
                see(time);
                if let TimerSource::Lambda(code) = code {
                    see(code);
                }
            }
            Self::Place(read) => read.each_var(see),
            Self::Store { cell: a, value: b }
            | Self::Same(a, b)
            | Self::Binary {
                left: a, right: b, ..
            }
            | Self::Item {
                items: a, index: b, ..
            }
            | Self::IsLiteral {
                value: a,
                literal: b,
            }
            | Self::InRange { value: a, range: b }
            | Self::SetField {
                object: a,
                value: b,
                ..
            }
            | Self::SetName {
                object: a,
                value: b,
                ..
            } => {
                see(a);
                see(b);
            }
            Self::Concat(values)
            | Self::Array(values)
            | Self::NewSet(values)
            | Self::Join(values)
            | Self::Tuple(values)
            | Self::Rust { args: values, .. }
            | Self::Quote { values, .. }
            | Self::CallBlock { args: values, .. }
            | Self::Variant { data: values, .. }
            | Self::NoBranch { values, .. } => values.iter_mut().for_each(see),
            Self::NewHash(pairs) => {
                for (key, value) in pairs {
                    see(key);
                    see(value);
                }
            }
            Self::Range { start, end, .. } => start.iter_mut().chain(end).for_each(see),
            Self::Index { target, args, .. } | Self::SetIndex { target, args, .. } => {
                std::iter::once(target).chain(args).for_each(see);
            }
            Self::NotNil {
                value, receiver, ..
            } => std::iter::once(value).chain(receiver).for_each(see),
            Self::Puts(value) | Self::Unexpected { got: value, .. } => {
                value.iter_mut().for_each(see);
            }
            Self::Assert { value, compared } => {
                see(value);
                match compared {
                    Checked::One | Checked::Match => {}
                    Checked::Sides(_, left, right) => {
                        see(left);
                        see(right);
                    }
                    Checked::Subject(subject) => see(subject),
                }
            }
            Self::Call { args, block: b, .. } => {
                args.iter_mut().for_each(&mut *see);
                block(b, see);
            }
            Self::Method {
                receiver,
                args,
                block: b,
                ..
            } => {
                std::iter::once(receiver).chain(args).for_each(&mut *see);
                block(b, see);
            }
            Self::Spread(spread) => {
                match &mut spread.call {
                    SpreadCall::Function { object, .. } => object.iter_mut().for_each(&mut *see),
                    SpreadCall::Method { receiver, .. } => see(receiver),
                    SpreadCall::Block { .. } | SpreadCall::Array => {}
                }
                spread.args.iter_mut().for_each(&mut *see);
                block(&mut spread.block, see);
            }
        }
    }

    /// An operation on ready values.
    pub fn binary(op: BinaryOp, left: VarId, right: VarId) -> Self {
        Self::Binary {
            op,
            left,
            right,
            literal: Literal::Other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
    /// `~`
    BitNot,
    /// Conversion to `Bool` by the rules of a condition.
    Truth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    WrappingAdd,
    WrappingSub,
    WrappingMul,
    Eq,
    NotEq,
    Less,
    LessEq,
    Greater,
    GreaterEq,
    /// `<=>`
    Compare,
    /// `<<`: add an element, and for `Int` a shift.
    Push,
    /// `>>`
    Shr,
    BitAnd,
    BitOr,
    BitXor,
}

impl BinaryOp {
    /// `<`, `<=`, `>` and `>=`
    pub fn is_order(self) -> bool {
        matches!(
            self,
            Self::Less | Self::LessEq | Self::Greater | Self::GreaterEq
        )
    }

    /// How the operation is written in a program.
    pub fn text(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::Rem => "%",
            Self::WrappingAdd => "+%",
            Self::WrappingSub => "-%",
            Self::WrappingMul => "*%",
            Self::Eq => "==",
            Self::NotEq => "!=",
            Self::Less => "<",
            Self::LessEq => "<=",
            Self::Greater => ">",
            Self::GreaterEq => ">=",
            Self::Compare => "<=>",
            Self::Push => "<<",
            Self::Shr => ">>",
            Self::BitAnd => "&",
            Self::BitOr => "|",
            Self::BitXor => "^",
        }
    }
}

/// An error before the run and the text for `panic`. `title` is whose call it is, `named` says that
/// the parameter stands after `*parts`.
pub fn missing_argument(title: &str, param: &str, named: bool) -> String {
    let advice = if named {
        format!(". Pass it by name: `{param}: ...`")
    } else {
        String::new()
    };
    format!("missing argument `{param}` in the call to {title}{advice}")
}

/// The same when `*parts` was passed as `parts: ...`.
pub fn rest_by_name(param: &str) -> String {
    format!(
        "`*{param}` cannot be passed by name, write the values or an array with a star: `*list`"
    )
}

/// The method of the type itself that gives a new object.
pub(crate) fn maker(kind: ClassKind) -> &'static str {
    match kind {
        ClassKind::Actor => "spawn",
        _ => "new",
    }
}
