use std::collections::HashMap;
use std::rc::Rc;

pub use dzyga_syntax::ast::{Borrow, ClassKind};
use dzyga_syntax::{Sources, Span};

/// Number of a variable inside a function.
pub type VarId = usize;
/// Number of a block inside a function.
pub type BlockId = usize;
pub type FuncId = usize;
pub type ConstId = usize;
pub type ClassId = usize;
pub type EnumId = usize;
/// Number of a region inside a function.
pub type RegionId = usize;
/// Number of what lies inside a type in `Types`.
pub type TypeId = usize;
/// Number of a field in an object.
pub type FieldId = usize;

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    /// First the commands of the file itself, then the built-in `loop`, `each`, `map`, `select` and
    /// `each` of `Hash`. Then functions and methods from the file, bodies of language blocks and
    /// lambdas.
    pub functions: Vec<Function>,
    pub classes: Vec<Class>,
    pub enums: Vec<Enum>,
    /// The first one is `ARGS`, it has a value even before the first command.
    pub constants: Vec<Constant>,
    /// What lies in arrays of each type: `Ty::Array` has a number in this list.
    pub types: Types,
    /// In file order. A normal run does not execute them.
    pub tests: Vec<Test>,
    /// Whether types are checked in every file of the program.
    pub is_checked: bool,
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
    /// The groups around it, from the outside in. All parts of the test get the same object of the
    /// last group as the first parameter. Without groups they have no parameters.
    pub groups: Vec<ClassId>,
    pub name: String,
    /// From the word `test` or `it` to `end`.
    pub span: Span,
    pub name_span: Span,
    /// The `before` parts in the order they run.
    pub before: Vec<FuncId>,
    pub func: FuncId,
    /// The `after` parts in the order they run.
    pub after: Vec<FuncId>,
}

impl Program {
    pub const ARGS: ConstId = 0;

    pub const MAIN: FuncId = 0;
    pub const LOOP: FuncId = 1;
    pub const EACH: FuncId = 2;
    pub const MAP: FuncId = 3;
    pub const SELECT: FuncId = 4;
    /// `each` of `Hash`: the block gets a key and a value.
    pub const EACH_PAIR: FuncId = 5;
    /// Code from the file starts from this number.
    pub const FIRST_OWN: FuncId = 6;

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
fn line(classes: &[Class], class: ClassId) -> impl Iterator<Item = ClassId> {
    std::iter::successors(Some(class), |id| classes[*id].parent)
}

/// Whether this is the class `ancestor` itself or its subclass.
pub(crate) fn inherits(classes: &[Class], class: ClassId, ancestor: ClassId) -> bool {
    line(classes, class).any(|id| id == ancestor)
}

pub(crate) fn related(classes: &[Class], a: ClassId, b: ClassId) -> bool {
    line(classes, a).last() == line(classes, b).last()
}

/// Description of a class, a struct or an `error`. At run time names after a dot are looked up in
/// it.
#[derive(Clone, Debug, PartialEq)]
pub struct Class {
    pub kind: ClassKind,
    /// The hidden class of a test group: its name is the group name, its fields are the `let`s.
    pub group: bool,
    /// Full name: `Shop::Item`.
    pub name: Rc<str>,
    pub parent: Option<ClassId>,
    /// Values lie in the object in this order. Parent fields go first with the same numbers.
    pub fields: Vec<Field>,
    /// Together with the parent methods the class did not override. Together with getters and
    /// setters, the name of a setter ends with `=`. For an operator it is the operator itself.
    pub methods: Vec<Method>,
    /// `def self.`: they are called directly, here they are only for the hint in `panic`.
    pub class_methods: Vec<ClassMethod>,
}

impl Class {
    pub fn is_struct(&self) -> bool {
        self.kind == ClassKind::Struct
    }

    /// For the text of `panic`: class `User`.
    pub fn title(&self) -> String {
        title(self.kind, &self.name)
    }

    pub fn field(&self, name: &str) -> Option<FieldId> {
        self.fields.iter().position(|field| &*field.name == name)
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
    }
}

/// Description of an `enum`.
#[derive(Clone, Debug, PartialEq)]
pub struct Enum {
    /// Full name: `Shop::Status`.
    pub name: Rc<str>,
    pub variants: Vec<Variant>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Variant {
    pub name: Rc<str>,
    /// Names of the data in order.
    pub data: Vec<Rc<str>>,
    /// Their types.
    pub types: Vec<Ty>,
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
    /// The type of a struct field, `Dynamic` if we do not know it yet.
    pub ty: Ty,
    /// How this type is written and where.
    pub written: (Rc<str>, Span),
    pub bang: Bang,
    /// The function with the `lazy` expression, its parameter is `self`. A subclass may have its
    /// own.
    pub lazy: Option<FuncId>,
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

#[derive(Clone, Debug, PartialEq)]
pub struct Method {
    pub name: Rc<str>,
    pub private: bool,
    /// The class where a method with this name is first declared.
    pub owner: ClassId,
    /// The first parameter of this function is `self`, it is not in `params`.
    pub func: FuncId,
    pub params: Vec<MethodParam>,
    /// Whether the method needs a block.
    pub block: bool,
    pub bang: Bang,
}

impl Method {
    /// The type of the parameter of a setter or an operator.
    pub(crate) fn takes(&self) -> Ty {
        // A wrong number of parameters has already been reported.
        self.params.first().map_or(Ty::Dynamic, |param| param.ty)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClassMethod {
    pub name: Rc<str>,
    pub private: bool,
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
    /// The class in whose text this code is written.
    pub class: Option<ClassId>,
    /// Set for a lambda: how many of the first variables are cells of what it sees outside.
    pub cells: usize,
    /// How many of the next variables are parameters.
    pub params: usize,
    /// The default value of a parameter: it sees the previous parameters themselves, not copies.
    pub is_default: bool,
    /// Numbers of the lambda parameters that have `Float` or an `enum` written.
    pub wanted_params: Vec<(usize, Wanted)>,
    /// Parameters with `borrow` and `borrow mut`.
    pub borrows: Vec<(VarId, Borrow)>,
    /// How many parameters the block passed here must have. `None` if there is no block or its type
    /// is not written.
    pub block_params: Option<usize>,
    /// Set for the body of a language block: the function in whose text it is written.
    pub outer: Option<FuncId>,
    /// The type of the result. Types of parameters are in `vars`.
    pub result: Ty,
    pub vars: Vec<Var>,
    /// Parts of the code whose exits are caught. An outer one always goes before an inner one.
    pub regions: Vec<Region>,
    /// Execution starts from the first block.
    pub blocks: Vec<Block>,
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
    /// The type is known only at run time.
    #[default]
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
    /// `T?`, a value of this type or `nil`.
    Optional(TypeId),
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
}

/// Types inside other types by their number. The same types have the same number.
#[derive(Clone, Debug, PartialEq)]
pub struct Types {
    /// The second is how many types it has inside, with the nested ones.
    list: Vec<(Inner, usize)>,
    numbers: HashMap<Inner, TypeId>,
}

impl Default for Types {
    fn default() -> Self {
        Self {
            // The first number is for `[]`, `{}` and `Set[]`.
            list: vec![(Inner::One(Ty::Never), 1)],
            numbers: HashMap::from([
                (Inner::One(Ty::Never), 0),
                (Inner::Pair(Ty::Never, Ty::Never), 0),
            ]),
        }
    }
}

/// `t = (t, t)` written many times gives a type that is too big to walk through.
const MAX_TYPE: usize = 1000;

impl Types {
    pub fn array(&mut self, item: Ty) -> Ty {
        self.make(Inner::One(item), Ty::Array)
    }

    pub fn hash(&mut self, key: Ty, value: Ty) -> Ty {
        self.make(Inner::Pair(key, value), Ty::Hash)
    }

    pub fn set(&mut self, item: Ty) -> Ty {
        self.make(Inner::One(item), Ty::Set)
    }

    pub fn tuple(&mut self, parts: Vec<Ty>) -> Ty {
        self.make(Inner::Parts(parts.into()), Ty::Tuple)
    }

    pub fn function(&mut self, params: Vec<Ty>, result: Ty, raises: Vec<Option<ClassId>>) -> Ty {
        let function = FunctionType {
            params,
            result,
            raises,
        };
        self.make(Inner::Function(Rc::new(function)), Ty::Function)
    }

    /// We do not check a type that is too big.
    fn make(&mut self, inner: Inner, ty: fn(TypeId) -> Ty) -> Ty {
        self.number(inner).map_or(Ty::Dynamic, ty)
    }

    fn number(&mut self, inner: Inner) -> Option<TypeId> {
        if let Some(number) = self.numbers.get(&inner) {
            return Some(*number);
        }
        let size = |ty: &Ty| ty.number().map_or(1, |id| self.list[id].1);
        let size = 1 + match &inner {
            Inner::One(item) => size(item),
            Inner::Pair(key, value) => size(key) + size(value),
            Inner::Parts(parts) => parts.iter().map(size).sum(),
            Inner::Function(ty) => ty.params.iter().chain([&ty.result]).map(size).sum(),
        };
        if size > MAX_TYPE {
            return None;
        }
        self.list.push((inner.clone(), size));
        self.numbers.insert(inner, self.list.len() - 1);
        Some(self.list.len() - 1)
    }

    /// `ty?`. There is no `T??`, and `nil?` is just `nil`.
    pub fn optional(&mut self, ty: Ty) -> Ty {
        match ty {
            Ty::Never | Ty::Nil => Ty::Nil,
            Ty::Dynamic | Ty::Optional(_) => ty,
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

    /// The types right inside this one. A lambda has no values of its types.
    pub fn inside(&self, ty: Ty) -> Vec<Ty> {
        match ty {
            Ty::Array(id) | Ty::Set(id) | Ty::Optional(id) => vec![self.item(id)],
            Ty::Hash(id) => <[Ty; 2]>::from(self.pair(id)).to_vec(),
            Ty::Tuple(id) => self.parts(id).to_vec(),
            _ => Vec::new(),
        }
    }

    /// The element of an array or of a `Set`, `T` of `T?`.
    pub fn item(&self, id: TypeId) -> Ty {
        match self.list[id].0 {
            Inner::One(item) => item,
            _ => unreachable!("this type has one type inside"),
        }
    }

    /// The key and the value of a `Hash`.
    pub fn pair(&self, id: TypeId) -> (Ty, Ty) {
        match self.list[id].0 {
            Inner::Pair(key, value) => (key, value),
            // `{}`
            _ => (Ty::Never, Ty::Never),
        }
    }

    /// The parts of a tuple.
    pub fn parts(&self, id: TypeId) -> Rc<[Ty]> {
        match &self.list[id].0 {
            Inner::Parts(parts) => parts.clone(),
            _ => unreachable!("only a tuple has parts"),
        }
    }

    pub fn function_type(&self, id: TypeId) -> Rc<FunctionType> {
        match &self.list[id].0 {
            Inner::Function(ty) => ty.clone(),
            _ => unreachable!("this is not a type of a lambda"),
        }
    }

    /// The type of the lambda, if this is a lambda or a lambda with `?`.
    pub fn lambda(&self, ty: Ty) -> Option<Rc<FunctionType>> {
        match self.without_nil(ty) {
            Ty::Function(id) => Some(self.function_type(id)),
            _ => None,
        }
    }

    /// What a value from the code becomes at run time in a place of this type.
    pub fn wanted(&self, ty: Ty) -> Option<Wanted> {
        match self.without_nil(ty) {
            Ty::Float => Some(Wanted::Float),
            Ty::Enum(id) => Some(Wanted::Enum(id)),
            _ => None,
        }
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
    /// A copy of `self` of a struct for a lambda. It cannot be changed.
    Snapshot(VarId),
    /// Changes an outer variable, the result is its new value.
    SetOuter(OuterVar, VarId),
    /// A new cell in the heap with this value. Both the function and the lambdas see it.
    NewCell(VarId),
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
    /// The variant data with this number. Which variant it is has already been checked.
    Data {
        value: VarId,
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
        /// Set if the condition is a comparison: both its sides, to show them.
        compared: Option<(BinaryOp, VarId, VarId)>,
    },
    /// Stops the program: the `assert_raises` block did not raise what was expected. The place of
    /// the instruction is the whole call.
    NoError {
        /// Type names separated by commas.
        expected: Rc<str>,
        /// The error it raised instead.
        raised: Option<VarId>,
    },
    /// Stops the program with this ready string.
    Panic(VarId),
    /// Ends the program with this code. If it is not an `Int`, a `panic`.
    Exit(VarId),
    /// The `dbg` output: the place of the instruction, the code from `expr` and the ready string
    /// `text`.
    Dbg {
        /// The expression inside `dbg`.
        expr: Span,
        text: VarId,
    },
    /// The next line of input or `nil`.
    Gets,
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
            | Self::Gets => Vec::new(),
            Self::Lambda { cells, .. } => cells.clone(),
            Self::Copy(value)
            | Self::Move(value)
            | Self::Snapshot(value)
            | Self::SetOuter(_, value)
            | Self::NewCell(value)
            | Self::Load(value)
            | Self::SetConst(_, value)
            | Self::Unary(_, value)
            | Self::Text(value)
            | Self::Shown(value)
            | Self::Plain(value)
            | Self::Hash(value)
            | Self::PlainHash(value)
            | Self::Bound(value)
            | Self::SetFrom(value)
            | Self::Sum(value)
            | Self::CheckTuple { value, .. }
            | Self::CheckParts { value, .. }
            | Self::Part { value, .. }
            | Self::Rest { value, .. }
            | Self::Walk { items: value, .. }
            | Self::Splat(value)
            | Self::Elements(value)
            | Self::CheckWith(value)
            | Self::IsVariant { value, .. }
            | Self::IsClass { value, .. }
            | Self::IsError { value, .. }
            | Self::Data { value, .. }
            | Self::Ready(value)
            | Self::Raised(value)
            | Self::Panic(value)
            | Self::Exit(value)
            | Self::Dbg { text: value, .. }
            | Self::Member { object: value, .. }
            | Self::Field { object: value, .. }
            | Self::ParentPlace { object: value, .. } => vec![*value],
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
            Self::Puts(value) | Self::NoError { raised: value, .. } => {
                value.iter().copied().collect()
            }
            Self::Assert { value, compared } => {
                let compared = compared.iter().flat_map(|(_, left, right)| [*left, *right]);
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
