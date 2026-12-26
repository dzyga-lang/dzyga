//! The program tree.

use std::sync::Arc;

use crate::names::is_root;
use crate::{Error, Op, Span};

#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

pub type Body = Vec<Expr>;

#[derive(Clone, Debug, PartialEq)]
pub enum ExprKind {
    Nil,
    SelfRef,
    Bool(bool),
    Int(u64),
    Float(f64),
    Symbol(String),
    Str(Vec<StrPiece>),
    Array(Vec<Expr>),
    /// `{"a" => 1}`: keys and values in the order of the code.
    Hash(Vec<(Expr, Expr)>),
    /// `Set[1, 2]`
    Set(Vec<Expr>),
    /// `(a, b)`, two parts or more.
    Tuple(Vec<Expr>),
    /// A variable or a parameter: the parser saw where it appeared.
    Local(String),
    /// Another name without parentheses: a field or a method without arguments.
    Name(String),
    Const(String),
    /// `Http::Url`
    Path {
        scope: Box<Expr>,
        name: String,
    },
    /// `stub Http.get(url : String) : String`
    Stub(Box<Stub>),
    /// `Stack(Int)` before a dot: the type is always `Named` with arguments.
    Applied(Box<Type>),
    /// The type in `x.as(Int?)`. A name alone, as in `x.as(Int)`, stays `Const` or `Path`: it may be
    /// a constant.
    Type(Box<Type>),
    Call {
        receiver: Option<Box<Expr>>,
        /// `x?.y`
        safe: bool,
        name: String,
        args: Vec<Arg>,
        block: Option<BlockArg>,
    },
    /// The whole chain with `?.` up to its very end: `a?.b.c[0]`. If there is `nil` to the left
    /// of `?.`, the rest of the chain is skipped.
    Chain(Box<Expr>),
    /// A call of the parent's method.
    Super {
        /// `None` for `super` without parentheses and arguments: the parent gets the parameters
        /// of the method.
        args: Option<Vec<Arg>>,
        block: Option<BlockArg>,
        /// `original` in a method of a `patch`: the method that was there before.
        is_original: bool,
    },
    Index {
        target: Box<Expr>,
        args: Vec<Expr>,
    },
    /// `!x` or `-x`
    Unary {
        op: Op,
        value: Box<Expr>,
    },
    Binary {
        op: Op,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Range {
        /// `None` for `..5`. There is always at least one bound.
        start: Option<Box<Expr>>,
        /// `None` for an open range: `1..`
        end: Option<Box<Expr>>,
        exclusive: bool,
    },
    /// `*items` in a call, `[ ]` and `Set[ ]`. Only directly in `Arg.value` when the argument has
    /// no name, and directly in an element.
    Splat(Box<Expr>),
    /// `condition ? yes : no`
    Ternary {
        condition: Box<Expr>,
        yes: Box<Expr>,
        no: Box<Expr>,
    },
    /// `old(x)` in `ensures`: the value before the method.
    Old(Box<Expr>),
    /// `value rescue fallback`
    Rescue {
        value: Box<Expr>,
        fallback: Box<Expr>,
    },
    Assign {
        /// `Local`, `Name`, `Const`, `Index` or `Call` without arguments.
        /// `Name` is a new variable or a field of the own class. `Chain` never appears here.
        target: Box<Expr>,
        ty: Option<Box<Type>>,
        /// `Assign`, `PlusAssign` and others.
        op: Op,
        value: Box<Expr>,
    },
    /// `a, (b, _) = value`. Two slots or more, names do not repeat, at most one `Rest`.
    Unpack {
        slots: Vec<Slot>,
        value: Box<Expr>,
    },
    If {
        /// The condition and the body: `if`, then all `elsif`.
        branches: Vec<(Expr, Body)>,
        otherwise: Option<Body>,
    },
    Case {
        /// `None` for branches directly in `def`: they match its parameters.
        value: Option<Box<Expr>>,
        branches: Vec<Branch>,
    },
    While {
        condition: Box<Expr>,
        body: Body,
    },
    For {
        /// One or two: `for name, age in ages`. Names do not repeat.
        slots: Vec<Slot>,
        items: Box<Expr>,
        body: Body,
    },
    Return(Option<Box<Expr>>),
    /// Only a block can have a value, a loop has none.
    Break(Option<Box<Expr>>),
    Next(Option<Box<Expr>>),
    /// A separate statement, what is to the right of `??`, `||` and `&&`, or a part of `?:`.
    Raise(Box<Expr>),
    /// `begin ... end`. For a `def`, block or lambda with `rescue` or `finally` at the end the
    /// whole body is one such statement.
    Begin(Box<Begin>),
    Def(Box<Def>),
    Class(Box<Class>),
    Enum(Box<Enum>),
    Module(Box<Module>),
    /// `decorator logged ... end`
    Decorator(Box<Decorator>),
    /// `macro twice(&body) ... end`, directly in a file and in the `items` of a mixin.
    Macro(Box<Macro>),
    /// `quote ... end`, only allowed in a macro.
    Quote(Arc<Quote>),
    Extend(Box<Extend>),
    /// `patch Http::Client, until: "1.4.0"`
    Patch(Box<Patch>),
    /// `use TimeUnits`
    Use(TypePath),
    Lambda(Box<Lambda>),
    /// `assert a == b`, the condition is inside. Always a separate statement.
    Assert(Box<Expr>),
    /// `1 + 1  # => 2`, only directly in an example from a comment.
    Expect(Box<Expect>),
    /// `debugger`, always a separate statement.
    Debugger(Arc<Stop>),
    /// The whole body of a `rust def`: the code is in the Rust crate. The place is the word `rust`.
    RustCode,
    /// `test "name" do ... end`, only allowed directly in a file.
    Test(Box<Test>),
    TestSetup(Box<TestSetup>),
    /// `factory User do ... end`
    Factory(Box<Factory>),
    /// `config App ... end`, directly in a file or in a module.
    Config(Box<Config>),
    /// `describe Account do ... end`, only allowed directly in a file.
    Group(Box<Group>),
    /// `shared_examples "list" do ... end`: the body of a group that is not in any group yet.
    Shared(Box<Group>),
    Matcher(Box<Matcher>),
    /// `shared Sessions : Table(String, User)`, only allowed directly in a file or a module.
    Table(Box<SharedTable>),
    /// `type Rows = Hash(String, Array(Row))`, directly in a file, a module or a type.
    TypeName(Box<TypeName>),
    /// `supervisor Root ... end`, only allowed directly in a file.
    Supervisor(Box<Supervisor>),
    /// `on_error do |e| ... end`, only allowed directly in a file. It is a function with a hidden name.
    OnError(Box<Def>),
    Timer(Box<Timer>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Macro {
    pub name: String,
    pub name_span: Span,
    pub params: Vec<MacroParam>,
    /// `&body`
    pub block: Option<MacroParam>,
    pub body: Body,
    /// Names in the body that are not variables and have no dot before them.
    pub outside: Vec<(String, Span)>,
    /// All quotes in the body.
    pub quotes: Vec<Arc<Quote>>,
    /// The whole declaration.
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MacroParam {
    pub name: String,
    pub span: Span,
}

/// The code of a quote is kept as text: only the place of a call shows what it means.
#[derive(Clone, Debug, PartialEq)]
pub struct Quote {
    /// From the line after `quote` to `end`.
    pub code: String,
    /// Where this text starts.
    pub start: usize,
    /// In the order of the text.
    pub holes: Vec<Hole>,
    /// Where the variables created in the quote are written.
    pub names: Vec<QuoteName>,
    /// The code is one expression.
    pub is_value: bool,
    /// There is no code.
    pub is_empty: bool,
}

/// `$name` or `$(...)` in a quote.
#[derive(Clone, Debug, PartialEq)]
pub struct Hole {
    /// Together with `$`.
    pub span: Span,
    /// `$(...)` gives a name.
    pub is_name: bool,
    pub place: HolePlace,
    pub value: Expr,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HolePlace {
    /// The place of the hole if there is nothing else in this `#{}`.
    pub in_string: Option<Span>,
    /// The hole is a whole line.
    pub is_line: bool,
    /// Parentheses are not allowed here.
    pub in_pattern: bool,
    /// `(` comes right after.
    pub is_declared: bool,
}

/// A variable written in a quote.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuoteName {
    pub span: Span,
    /// `name:` is a label and the variable at once.
    pub is_short: bool,
    /// In the body of a type it is a field.
    pub is_field: bool,
}

/// `test` or `it`. The whole test has its own place: from the word to `end`.
#[derive(Clone, Debug, PartialEq)]
pub struct Test {
    /// Not empty. Does not repeat in one group and directly in a file.
    pub name: String,
    pub name_span: Span,
    pub options: TestOptions,
    /// Types for each `stub` in the body.
    pub stubs: Vec<StubTypes>,
    pub body: Body,
    /// An example from a comment.
    pub example: Option<Example>,
}

/// What an example has and an ordinary test does not.
#[derive(Clone, Debug, PartialEq)]
pub struct Example {
    /// Errors in it, ready to be shown. With them the body is empty and the example has failed.
    pub errors: Vec<Error>,
}

/// What has to be known to read code typed at a `debugger` as if it stood there. The visible
/// variables are not here.
#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    /// Names of the fields of the class around.
    pub fields: Option<Vec<String>>,
    /// The parent of this class.
    pub parent: Option<String>,
    /// Modules around, from outer to inner.
    pub modules: Vec<String>,
    /// Types around, from outer to inner.
    pub types: Vec<String>,
    /// Where the file starts, for its `use`.
    pub file: usize,
    /// The spin of the file.
    pub spin: Option<usize>,
    /// Inside `def self.`
    pub on_class: bool,
    /// Which words of tests the file declares with `def`.
    pub own_words: Vec<&'static str>,
}

/// A command of an example with `# => ...` at the end of its last line.
#[derive(Clone, Debug, PartialEq)]
pub struct Expect {
    pub command: Expr,
    pub result: Expected,
    /// The comment.
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expected {
    /// `# => 20`: the value looks like this in `dbg`.
    Value(String),
    /// `# => raises NotFound`
    Error(TypePath),
}

/// What stands after the name of a test or a group: `tags: [:db], timeout: 60, serial: true`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TestOptions {
    pub tags: Vec<String>,
    /// Seconds, more than zero.
    pub timeout: Option<f64>,
    pub serial: Option<bool>,
}

/// `stub Http.get(url : String) : String ... end`: until the end of the test this code runs instead
/// of the real function.
#[derive(Debug, Clone, PartialEq)]
pub struct Stub {
    /// `Http` or `Shop::Http`
    pub path: Vec<String>,
    pub path_span: Span,
    /// Without default values and decorators. The body sees the variables of the test, a parameter
    /// hides the one with the same name.
    pub def: Def,
}

/// Hidden classes of one `stub`. They have the place of its name: `stub.def.name_span`.
#[derive(Debug, Clone, PartialEq)]
pub struct StubTypes {
    /// One call, `Http.get`: a field for each parameter.
    pub call: Class,
    /// The value, `stub Http.get`. It only has `calls`.
    pub result: Class,
}

/// `before`, `after`, `around` or `before_worker`.
#[derive(Clone, Debug, PartialEq)]
pub struct Hook {
    /// Types for each `stub` in the body.
    pub stubs: Vec<StubTypes>,
    pub word: Span,
    /// `before tag: :db do`
    pub tag: Option<String>,
    /// `example` of `around`, the number of `before_worker`.
    pub param: Option<(String, Span)>,
    pub body: Body,
}

/// `test_setup do ... end`, only allowed directly in a file.
#[derive(Clone, Debug, PartialEq)]
pub struct TestSetup {
    /// Seconds, more than zero.
    pub timeout: Option<f64>,
    /// The mixins from the `include` lines. If there is at least one, the first of these has no
    /// tag.
    pub mixins: Vec<SetupMixin>,
    /// An empty hidden class for a test that has mixins and no group of its own.
    pub test_class: Class,
    pub workers: Vec<Hook>,
    /// Only `Before`, `After` and `Around`, in the order of the file.
    pub hooks: Vec<GroupItemKind>,
}

/// A hidden mixin with everything that a hook with this tag sees.
#[derive(Clone, Debug, PartialEq)]
pub struct SetupMixin {
    pub tag: Option<String>,
    pub class: Class,
}

/// `describe` or `context`.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: GroupName,
    pub name_span: Span,
    pub options: TestOptions,
    /// A hidden class with the `include` and `let` lines of the group.
    pub class: Class,
    /// The name after `it_behaves_like` if the group comes from `shared_examples`. The parser
    /// never gives it.
    pub included: Option<Span>,
    /// Everything else, in the order of the file.
    pub items: Vec<GroupItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum GroupName {
    /// `describe "login"`
    Text(String),
    /// `describe Shop::Cart`
    Path(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct GroupItem {
    pub kind: GroupItemKind,
    /// From the first word to the end.
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum GroupItemKind {
    Before(Hook),
    After(Hook),
    /// Has a parameter.
    Around(Hook),
    Test(Test),
    Group(Box<Group>),
    Should(Should),
    Behaves(Behaves),
}

/// `it_behaves_like "list" do ... end`
#[derive(Clone, Debug, PartialEq)]
pub struct Behaves {
    pub name: String,
    pub name_span: Span,
    /// They replace the ones from `shared_examples`.
    pub lets: Vec<Let>,
}

/// `should have_balance(50)`: a test in one line.
#[derive(Clone, Debug, PartialEq)]
pub struct Should {
    /// The whole line, it is the name of the test.
    pub text: String,
    /// The name of the `matcher`.
    pub name: String,
    pub name_span: Span,
    pub args: Vec<Arg>,
    pub span: Span,
}

/// `factory User do ... end`
#[derive(Clone, Debug, PartialEq)]
pub struct Factory {
    pub path: Vec<String>,
    pub path_span: Span,
    pub values: Vec<FactoryValue>,
    pub traits: Vec<Trait>,
}

/// `email = sequence { |n| "user#{n}@test.com" }` in a factory.
#[derive(Clone, Debug, PartialEq)]
pub struct FactoryValue {
    pub name: String,
    pub name_span: Span,
    pub value: Expr,
}

/// `trait :admin do ... end` in a factory.
#[derive(Clone, Debug, PartialEq)]
pub struct Trait {
    pub name: String,
    pub name_span: Span,
    pub values: Vec<FactoryValue>,
}

/// `matcher have_balance(amount : Int)`
#[derive(Clone, Debug, PartialEq)]
pub struct Matcher {
    /// The parameter of `match do |account|`.
    pub value: (String, Span),
    /// The name and the parameters of the matcher and the body of `match`.
    pub def: Def,
}

/// `let balance : Int = 100`. A read of such a name in the tree is a `Name`.
#[derive(Clone, Debug, PartialEq)]
pub struct Let {
    /// Does not repeat in one group.
    pub name: String,
    pub name_span: Span,
    pub ty: Option<Type>,
    pub value: Expr,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Begin {
    pub body: Body,
    /// In the order of the code.
    pub rescues: Vec<RescuePart>,
    pub finally: Option<Body>,
}

/// `rescue e : NotFound, Timeout` on a new line and the statements after it.
#[derive(Clone, Debug, PartialEq)]
pub struct RescuePart {
    /// A new variable, only visible in `body`.
    pub name: Option<(String, Span)>,
    /// At least one.
    pub types: Vec<TypePath>,
    pub body: Body,
    /// From `rescue` to the end of the last type.
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StrPiece {
    Text(String),
    Value(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arg {
    /// A named argument has it: `greeting: "Hello"`
    pub name: Option<Label>,
    pub value: Expr,
}

impl Arg {
    /// Whether the argument is written as `*items`.
    pub fn is_splat(&self) -> bool {
        matches!(self.value.kind, ExprKind::Splat(_))
    }
}

/// The name of an argument in a call.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    /// `Box<str>`, so that the name with its place takes as much space as a `String`.
    pub name: Box<str>,
    /// Where the name starts.
    pub start: usize,
}

impl Label {
    pub fn span(&self) -> Span {
        Span {
            start: self.start,
            end: self.start + self.name.len(),
        }
    }
}

/// What is passed to a call as a block.
#[derive(Clone, Debug, PartialEq)]
pub enum BlockArg {
    /// `{ |n| ... }` or `do |n| ... end` after a call.
    Code(Box<CodeBlock>),
    /// `&double`. The place includes `&`.
    Value { value: Box<Expr>, span: Span },
    /// `&:name`: a block that calls this method on its parameter.
    Method(Box<MethodName>),
}

impl BlockArg {
    pub fn span(&self) -> Span {
        match self {
            Self::Code(block) => block.span,
            Self::Value { span, .. } => *span,
            Self::Method(method) => method.span,
        }
    }
}

/// `&:name` after a call.
#[derive(Clone, Debug, PartialEq)]
pub struct MethodName {
    /// Together with `?` or `!`.
    pub name: String,
    /// Together with `&`.
    pub span: Span,
}

/// `every 1.minutes do ... end` or `after 5.seconds do ... end` in an actor.
#[derive(Clone, Debug, PartialEq)]
pub struct Timer {
    pub word: TimerWord,
    pub word_span: Span,
    pub time: Expr,
    pub code: TimerCode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerWord {
    Every,
    After,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TimerCode {
    /// The timer is in the body of the actor, this is the name of its hidden method.
    Method(String),
    /// The timer is in a method.
    Lambda(Expr),
}

/// `->(a : Int, b) { ... }` or the same with `do ... end`.
#[derive(Clone, Debug, PartialEq)]
pub struct Lambda {
    /// Without `&block` and default values.
    pub params: Vec<Param>,
    pub body: Body,
}

/// A block that is written after a call.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeBlock {
    pub params: Vec<Slot>,
    pub body: Body,
    /// From `{` or `do` to the end of the block.
    pub span: Span,
}

/// Where a value goes: a block parameter, a slot in `for` or to the left of `=` with commas.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub kind: SlotKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SlotKind {
    /// `_`
    Skip,
    Name(String),
    /// `(a, b)` unpacks a tuple. There are two slots or more inside.
    Group(Vec<Slot>),
    /// `*rest` or `*_` to the left of `=`: all that the other slots did not take. `*_` has no name.
    Rest(Option<String>),
}

impl Slot {
    /// All names from left to right, together with those in parentheses. `_` is not included.
    pub fn names(&self) -> Vec<(&str, Span)> {
        match &self.kind {
            SlotKind::Skip | SlotKind::Rest(None) => Vec::new(),
            SlotKind::Name(name) => vec![(name, self.span)],
            SlotKind::Rest(Some(name)) => {
                let start = self.span.end - name.len();
                vec![(name, Span { start, ..self.span })]
            }
            SlotKind::Group(slots) => slots.iter().flat_map(Self::names).collect(),
        }
    }
}

/// `in :paid(sum) if sum < total then ...`
#[derive(Clone, Debug, PartialEq)]
pub struct Branch {
    /// One in `case`, one for each parameter in `def`.
    pub patterns: Vec<Pattern>,
    pub condition: Option<Expr>,
    pub body: Body,
}

/// What a value is matched with in a branch.
#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    pub kind: PatternKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PatternKind {
    /// `_`
    Any,
    /// A name takes any value.
    Name(String),
    /// A number, a string without interpolation, `true`, `false` or `nil`.
    Literal(Expr),
    /// `:pending` and `:paid(sum)`. Without parentheses there is no data.
    Variant { name: String, data: Vec<Pattern> },
    /// `Point(x: 0, y:)`
    Struct {
        path: TypePath,
        fields: Vec<FieldPattern>,
    },
    /// `d : Dog`
    Class {
        /// `None` for `_ : Dog`.
        name: Option<String>,
        path: TypePath,
    },
    /// `MAX` and `Http::Timeout`. This is always an error: which one depends on what the name is.
    Const(TypePath),
    /// `1 | 2..5`: any of them fits. There are two or more, with no new names inside.
    Either(Vec<Pattern>),
    /// `3..9`. The bounds are integers, negative ones too.
    Range {
        /// `None` for `..5`. There is always at least one bound.
        start: Option<Box<Expr>>,
        /// `None` for `10..`
        end: Option<Box<Expr>>,
        exclusive: bool,
    },
}

impl Pattern {
    /// The first new name in the pattern and its place.
    pub fn first_name(&self) -> Option<(&str, Span)> {
        match &self.kind {
            PatternKind::Name(name) => Some((name, self.span)),
            PatternKind::Class {
                name: Some(name), ..
            } => {
                let end = self.span.start + name.len();
                Some((name, Span { end, ..self.span }))
            }
            PatternKind::Variant { data, .. } => data.iter().find_map(Self::first_name),
            PatternKind::Struct { fields, .. } => {
                fields.iter().find_map(|field| field.pattern.first_name())
            }
            PatternKind::Const(_)
            | PatternKind::Any
            | PatternKind::Literal(_)
            | PatternKind::Class { name: None, .. }
            | PatternKind::Either(_)
            | PatternKind::Range { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldPattern {
    pub name: String,
    pub name_span: Span,
    /// `false` for `n` in `OrderId(n)`: the field is `value` there.
    pub is_named: bool,
    /// For `y:` it is the name `y`.
    pub pattern: Pattern,
}

/// `enum Payment`
#[derive(Clone, Debug, PartialEq)]
pub struct Enum {
    pub name: String,
    pub name_span: Span,
    pub params: Vec<TypeParam>,
    /// At least one, names do not repeat.
    pub variants: Vec<Variant>,
}

/// `paid(sum : Int)`
#[derive(Clone, Debug, PartialEq)]
pub struct Variant {
    pub name: String,
    pub data: Vec<VariantData>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VariantData {
    pub name: String,
    pub ty: Type,
}

/// `type Pairs(T) = Array((T, T))`: a second name, not a new type.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeName {
    pub name: String,
    pub name_span: Span,
    pub params: Vec<TypeParam>,
    /// The full type.
    pub ty: Type,
}

/// `module Shop`
#[derive(Clone, Debug, PartialEq)]
pub struct Module {
    pub name: String,
    pub name_span: Span,
    /// Only functions, constants, classes, structs, actors, `enum`, `error`, shared tables and
    /// modules.
    pub body: Body,
}

/// The word before an `actor` that is only one in the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Single {
    Single,
    /// There is one such actor in the whole program.
    Main,
}

impl Single {
    pub fn word(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Main => "main",
        }
    }
}

/// `supervisor Root`: it starts actors and says what happens when they fall.
#[derive(Clone, Debug, PartialEq)]
pub struct Supervisor {
    pub name_span: Span,
    pub restart: Option<Restart>,
    pub limit: Option<Limit>,
    /// `child` and `pool` in the order they are written.
    pub lines: Vec<Supervised>,
    pub handlers: Vec<Handler>,
}

/// Which of the actors start again together with the one that has fallen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Restart {
    #[default]
    One,
    All,
    /// Those that are written after it.
    Rest,
}

/// `limit 3, within: 5.seconds`: how many times an actor starts again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
    pub restarts: u64,
    pub seconds: u64,
}

/// `child Metrics` or `pool Mailer, size: 4`
#[derive(Clone, Debug, PartialEq)]
pub struct Supervised {
    pub name: TypePath,
    /// Set for `pool`.
    pub size: Option<usize>,
}

/// `on_error Billing do |e, place, actor| ... end`
#[derive(Clone, Debug, PartialEq)]
pub struct Handler {
    pub actor: TypePath,
    pub def: Def,
}

/// `shared Sessions : Table(String, User)`
#[derive(Clone, Debug, PartialEq)]
pub struct SharedTable {
    pub name: String,
    pub name_span: Span,
    pub key: Type,
    pub value: Type,
    /// The type as it is written, with `Table`.
    pub ty: Span,
}

/// A class, a struct, an `error`, a mixin or an actor.
#[derive(Clone, Debug, PartialEq)]
pub struct Class {
    pub kind: ClassKind,
    /// Set for `single actor` and `main actor`.
    pub single: Option<Single>,
    /// Only an actor has it.
    pub key: Option<Key>,
    /// Only an actor has it.
    pub idle_stop: Option<IdleStop>,
    pub name: String,
    pub name_span: Span,
    /// `struct OrderId(Int)`: the only field is `value`, its place is the type in parentheses.
    pub is_wrapper: bool,
    /// `T` in `class Stack(T)`. An `error` and a mixin never have them.
    pub params: Vec<TypeParam>,
    /// `Animal` in `class Dog < Animal`. Only a class can have it.
    pub parent: Option<TypePath>,
    /// `String` in `class Names < Stack(String)`.
    pub parent_args: Vec<Type>,
    /// The mixins from the `include` lines, in the order of the file.
    pub includes: Vec<Include>,
    /// Only a mixin and the hidden class of a group have them.
    pub lets: Vec<Let>,
    /// Only a class and an actor have them.
    pub invariants: Vec<Contract>,
    /// In the order of the file, names do not repeat.
    pub fields: Vec<Field>,
    /// Empty for `error`, and so is `items`.
    pub methods: Vec<Method>,
    /// Constants, classes, structs, `enum` and `error` directly in the body, in the order of the
    /// file.
    pub items: Body,
    /// Where the lines with only `private` are, in the order of the file.
    pub privates: Vec<Span>,
}

/// `key user_id : Int`. It is also one of the fields.
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub name: String,
    /// The word `key`.
    pub span: Span,
}

/// `idle_stop 10.minutes`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IdleStop {
    /// More than zero.
    pub seconds: u64,
    /// The word `idle_stop`.
    pub span: Span,
}

/// `config App ... end`
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// The hidden class of its only object. It has the name of the settings and only fields, each
    /// with a literal in `default` or with `env`.
    pub class: Class,
    /// The start of the names of all its variables.
    pub prefix: String,
    /// In the order of the file.
    pub on: Vec<On>,
}

/// `env("NAME", default: 5)`
#[derive(Clone, Debug, PartialEq)]
pub struct FromEnv {
    /// Not empty.
    pub name: String,
    pub span: Span,
    /// A literal.
    pub default: Option<Expr>,
}

/// `on :development, :test ... end`
#[derive(Clone, Debug, PartialEq)]
pub struct On {
    /// Environments, at least one. They can repeat, and so can the names of fields.
    pub names: Vec<(String, Span)>,
    pub values: Vec<OnValue>,
}

/// `page_size = 5`
#[derive(Clone, Debug, PartialEq)]
pub struct OnValue {
    pub name: String,
    pub name_span: Span,
    /// A literal.
    pub value: Expr,
}

/// `extend Int as TimeUnits`: new methods for a type that is declared somewhere else.
#[derive(Clone, Debug, PartialEq)]
pub struct Extend {
    pub ty: TypePath,
    /// The name after `as`.
    pub name: Option<TypeParam>,
    /// The body: only mixins and methods of an object. It is called like the type, and `Array`,
    /// `Set` and `Hash` have their usual parameters.
    pub class: Class,
}

/// A type name outside a signature: the parent of a class or a type in an `in` branch.
#[derive(Clone, Debug, PartialEq)]
pub struct TypePath {
    /// `Http::Client` is two names. `::Http::Client` has an empty name before them: it is looked up
    /// from the top.
    pub path: Vec<String>,
    pub span: Span,
}

impl TypePath {
    /// The same for a place where names are always looked up from the top.
    pub fn in_file(mut self) -> Self {
        if self.path[0].is_empty() {
            self.path.remove(0);
        }
        self
    }
}

/// `patch Http::Client, until: "1.4.0"`
#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
    /// The full name of the type or the module.
    pub ty: TypePath,
    pub until: Option<Until>,
    /// Known when the spin is read.
    pub is_module: bool,
    /// Only `methods` are not empty. For a module these are its functions.
    pub class: Class,
}

/// The version of the spin where the patch is not needed any more.
#[derive(Clone, Debug, PartialEq)]
pub struct Until {
    pub version: String,
    pub span: Span,
}

/// `include Enumerable(Song)`
#[derive(Clone, Debug, PartialEq)]
pub struct Include {
    pub mixin: TypePath,
    pub args: Vec<Type>,
}

/// The name of a type that is not known yet: `T` in `class Stack(T)` and in `forall T`.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeParam {
    pub name: String,
    pub span: Span,
}

/// Which word declares the type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClassKind {
    Class,
    Struct,
    Error,
    Mixin,
    Actor,
}

/// `private name : String = ""`
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    /// `private` can also be a separate line above, then the place points at it.
    pub mark: Option<(Mark, Span)>,
    /// `lazy total : Int = ...`. Then there is always an expression, and never `writable`.
    pub lazy: bool,
    pub ty: Type,
    pub default: Option<Expr>,
    /// `= env("NAME")` of a setting. Then there is no `default`.
    pub env: Option<Box<FromEnv>>,
    /// Where the word `secret` is. Such a field always has `env`.
    pub secret: Option<Span>,
    /// Without a modifier.
    pub span: Span,
}

impl Field {
    /// Whether it is the only field of `struct OrderId(Int)`: its name is not written.
    pub fn is_unnamed(&self) -> bool {
        self.span == self.ty.span
    }
}

/// The word before a field or a method.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Private,
    Writable,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Method {
    /// Where `private` is: before `def` or on a separate line above. The line does not affect
    /// `def self.`.
    pub private: Option<Span>,
    /// `def self.guest`: a method of the class itself, not of an object.
    pub on_class: bool,
    /// `abstract def area : Int` in a mixin: the type itself must have such a method. The body is
    /// empty.
    pub is_abstract: bool,
    pub def: Def,
    /// Without `private`.
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Def {
    /// For a setter together with `=`: `email=`. For an operator it is the operator: `+`, `[]=`.
    pub name: String,
    pub name_span: Span,
    pub params: Vec<Param>,
    pub result: Option<Type>,
    pub raises: Vec<Type>,
    pub forall: Vec<TypeParam>,
    /// `@name` in the lines above, from top to bottom.
    pub decorators: Vec<Decorated>,
    /// `requires` and `ensures`, in the order of the file.
    pub contracts: Vec<Contract>,
    pub body: Body,
}

impl Def {
    /// Where the word `rust` is, if this is a `rust def`.
    pub fn rust(&self) -> Option<Span> {
        match &self.body[..] {
            [only] if only.kind == ExprKind::RustCode => Some(only.span),
            _ => None,
        }
    }
}

/// `requires sum > 0`
#[derive(Clone, Debug, PartialEq)]
pub struct Contract {
    pub kind: ContractKind,
    pub condition: Expr,
    /// Together with the word.
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ContractKind {
    /// Checked before the method.
    Requires,
    /// Checked after it. Only here there are `result`, it is a `Local`, and `old`.
    Ensures,
    /// Checked after everything that is done to the object from outside.
    Invariant,
}

impl ContractKind {
    pub fn word(self) -> &'static str {
        match self {
            Self::Requires => "requires",
            Self::Ensures => "ensures",
            Self::Invariant => "invariant",
        }
    }
}

/// `@retry(times: 3)` or `@Web.get("/")` above a `def`.
#[derive(Clone, Debug, PartialEq)]
pub struct Decorated {
    /// The names before the dot, empty for a bare name. `::Web` has an empty name first. If a
    /// `quote` wrote the name, the path starts with `ANYWHERE`, even for a bare name.
    pub path: Vec<String>,
    /// Where the path is. For a bare name it is empty and stands before the name.
    pub path_span: Span,
    /// A `quote` of the package that declares the decorator wrote it: it can be `internal`.
    pub is_own: bool,
    pub name: String,
    pub name_span: Span,
    /// Only literals, constants and collections of them.
    pub args: Vec<Arg>,
    /// Together with `@` and the arguments.
    pub span: Span,
}

impl Decorated {
    /// What a person writes after `@`: `Web.get`.
    pub fn written(&self) -> String {
        let path = self.path.iter().filter(|name| !is_root(name));
        let path: Vec<&str> = path.map(String::as_str).collect();
        if path.is_empty() {
            return self.name.clone();
        }
        format!("{}.{}", path.join("::"), self.name)
    }
}

/// `decorator retry(times : Int)`
#[derive(Clone, Debug, PartialEq)]
pub struct Decorator {
    pub name: String,
    pub name_span: Span,
    /// All with types, without `&block`, `*rest` and `borrow`.
    pub params: Vec<Param>,
    /// All with values and without modifiers.
    pub fields: Vec<Field>,
    /// Whether it has `mark` instead of `around`: it does not change the call of the method.
    pub is_mark: bool,
    /// `call` in `around do |call|` or `method` in `mark do |method|`
    pub call: String,
    pub call_span: Span,
    /// The body of `around` or `mark`.
    pub body: Body,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: String,
    /// `&block`
    pub block: bool,
    /// `*parts`: an array of the remaining arguments, `ty` is the type of one element. There is
    /// only one such parameter.
    pub rest: bool,
    /// `borrow` before the type. Whether the type can have it is checked together with the types.
    pub borrow: Option<Borrow>,
    /// Where this word is. Without it the place means nothing.
    pub borrow_span: Span,
    /// Required in `strict`, this is checked together with the types.
    pub ty: Option<Type>,
    pub default: Option<Expr>,
    pub span: Span,
}

/// What a function can do with a value that belongs to somebody else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Borrow {
    /// `borrow`: only read it.
    Read,
    /// `borrow mut`: change it too.
    Mut,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Type {
    pub kind: TypeKind,
    pub span: Span,
    /// The name the code has here, if this type was put in place of `Rows` or `Pairs(Int)`.
    pub named: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TypeKind {
    Nil,
    /// `Int`, `Array(T)`, `Http::Url`. See `TypePath` about `::Http::Url`.
    Named {
        path: Vec<String>,
        args: Vec<Type>,
    },
    /// `T?`
    Optional(Box<Type>),
    Tuple(Vec<Type>),
    /// `(Int, String) -> Bool`
    Function {
        params: Vec<Type>,
        result: Box<Type>,
        raises: Vec<Type>,
    },
}
