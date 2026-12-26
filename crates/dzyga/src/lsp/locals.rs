//! Finds where a variable is created and what is around a place: the parser only says that a name is
//! a variable.

use std::ops::ControlFlow;

use dzyga_syntax::ast::{
    Arg, BlockArg, Class, Contract, Def, Expr, ExprKind, Factory, Group, GroupItemKind, Hook, Let,
    Param, Pattern, PatternKind, Slot, StrPiece, Test, TimerCode, Type,
};
use dzyga_syntax::{Span, Tree};

/// What the code around a place belongs to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Around {
    /// `Shop::Cart`, empty directly in a file.
    pub path: String,
    /// The code is in a class and not only in a module.
    pub in_class: bool,
    /// The code is in `def self.`.
    pub on_class: bool,
}

/// Where a variable or a parameter is created.
#[derive(Clone, Copy, Debug)]
pub struct Variable<'a> {
    pub span: Span,
    /// The type, if it is written.
    pub ty: Option<&'a Type>,
}

pub fn around(tree: &Tree, at: usize) -> Around {
    let mut found = Around::default();
    look_around(&tree.body, at, &mut found);
    found
}

fn contains(span: Span, at: usize) -> bool {
    (span.start..span.end).contains(&at)
}

fn look_around(body: &[Expr], at: usize, found: &mut Around) {
    let Some(expr) = body.iter().find(|expr| contains(expr.span, at)) else {
        return;
    };
    let (path, class) = match &expr.kind {
        ExprKind::Module(module) => {
            add_path(&mut found.path, &module.name);
            return look_around(&module.body, at, found);
        }
        ExprKind::Class(class) => (class.name.clone(), &**class),
        ExprKind::Extend(extend) => (extend.ty.path.join("::"), &extend.class),
        ExprKind::Patch(patch) => (patch.class.name.clone(), &patch.class),
        _ => return,
    };
    // The parent and the name itself are written outside.
    let is_header = match &class.parent {
        Some(parent) => at < parent.span.end,
        None => at < class.name_span.end,
    };
    if is_header {
        return;
    }
    add_path(&mut found.path, &path);
    found.in_class = true;
    let method = class.methods.iter().find(|one| contains(one.span, at));
    found.on_class = method.is_some_and(|method| method.on_class);
    if method.is_none() {
        look_around(&class.items, at, found);
    }
}

fn add_path(path: &mut String, name: &str) {
    if !path.is_empty() {
        path.push_str("::");
    }
    path.push_str(name);
}

/// The variable that is written or created in this place.
pub fn variable<'a>(tree: &'a Tree, at: usize) -> Option<Variable<'a>> {
    let mut finder = Finder {
        at,
        visible: Vec::new(),
        gone: Vec::new(),
        fields: Vec::new(),
    };
    match finder.body(&tree.body) {
        ControlFlow::Break(found) => found,
        ControlFlow::Continue(()) => None,
    }
}

/// Stops when the place is found. `None` inside means that it is not a variable.
type Step<'a> = ControlFlow<Option<Variable<'a>>>;

struct Finder<'a> {
    at: usize,
    visible: Vec<(&'a str, Variable<'a>)>,
    /// Variables of this function that are not visible any more.
    gone: Vec<(&'a str, Variable<'a>)>,
    /// Fields of the class around: an assignment to them creates nothing.
    fields: Vec<&'a str>,
}

impl<'a> Finder<'a> {
    fn add(&mut self, name: &'a str, span: Span, ty: Option<&'a Type>) -> Step<'a> {
        let variable = Variable { span, ty };
        if contains(span, self.at) {
            return Step::Break(Some(variable));
        }
        self.visible.push((name, variable));
        Step::Continue(())
    }

    fn known(&self, name: &str) -> Option<Variable<'a>> {
        let mut all = self.visible.iter().rev().chain(self.gone.iter().rev());
        all.find(|(known, _)| *known == name).map(|(_, one)| *one)
    }

    /// Variables from this code are not visible after it.
    fn scope(&mut self, code: impl FnOnce(&mut Self) -> Step<'a>) -> Step<'a> {
        let count = self.visible.len();
        code(self)?;
        self.gone.extend(self.visible.drain(count..));
        Step::Continue(())
    }

    /// The code does not see variables outside.
    fn alone(&mut self, code: impl FnOnce(&mut Self) -> Step<'a>) -> Step<'a> {
        let visible = std::mem::take(&mut self.visible);
        let gone = std::mem::take(&mut self.gone);
        code(self)?;
        self.visible = visible;
        self.gone = gone;
        Step::Continue(())
    }

    fn body(&mut self, body: &'a [Expr]) -> Step<'a> {
        self.scope(|finder| finder.all(body))
    }

    fn all(&mut self, exprs: impl IntoIterator<Item = &'a Expr>) -> Step<'a> {
        exprs.into_iter().try_for_each(|expr| self.expr(expr))
    }

    fn params(&mut self, params: &'a [Param]) -> Step<'a> {
        for param in params {
            self.all(&param.default)?;
            let name = &param.name;
            // `*parts`, `&block`, `borrow` is after the name.
            let shift = usize::from(param.block || param.rest);
            let start = param.span.start + shift;
            let end = start + name.len();
            self.add(name, Span { start, end }, param.ty.as_ref())?;
        }
        Step::Continue(())
    }

    fn slots(&mut self, slots: &'a [Slot], is_new: bool) -> Step<'a> {
        for (name, span) in slots.iter().flat_map(Slot::names) {
            if !is_new && let Some(known) = self.known(name) {
                if contains(span, self.at) {
                    return Step::Break(Some(known));
                }
                continue;
            }
            self.add(name, span, None)?;
        }
        Step::Continue(())
    }

    fn pattern(&mut self, pattern: &'a Pattern) -> Step<'a> {
        match &pattern.kind {
            PatternKind::Name(name) => self.add(name, pattern.span, None),
            PatternKind::Class {
                name: Some(name), ..
            } => {
                let start = pattern.span.start;
                let end = start + name.len();
                self.add(name, Span { start, end }, None)
            }
            PatternKind::Variant { data, .. } => {
                data.iter().try_for_each(|pattern| self.pattern(pattern))
            }
            PatternKind::Struct { fields, .. } => fields
                .iter()
                .try_for_each(|field| self.pattern(&field.pattern)),
            PatternKind::Any
            | PatternKind::Literal(_)
            | PatternKind::Class { name: None, .. }
            | PatternKind::Const(_)
            | PatternKind::Either(_)
            | PatternKind::Range { .. } => Step::Continue(()),
        }
    }

    fn contracts(&mut self, contracts: &'a [Contract]) -> Step<'a> {
        self.all(contracts.iter().map(|contract| &contract.condition))
    }

    fn def(&mut self, def: &'a Def) -> Step<'a> {
        for decorated in &def.decorators {
            self.args(&decorated.args)?;
        }
        self.params(&def.params)?;
        self.contracts(&def.contracts)?;
        self.body(&def.body)
    }

    fn lets(&mut self, lets: &'a [Let]) -> Step<'a> {
        self.all(lets.iter().map(|one| &one.value))
    }

    fn class(&mut self, class: &'a Class) -> Step<'a> {
        let fields = class.fields.iter().map(|field| &*field.name);
        let outer = std::mem::replace(&mut self.fields, fields.collect());
        self.all(class.fields.iter().filter_map(|one| one.default.as_ref()))?;
        self.contracts(&class.invariants)?;
        self.lets(&class.lets)?;
        for method in &class.methods {
            self.alone(|finder| finder.def(&method.def))?;
        }
        self.fields = Vec::new();
        self.all(&class.items)?;
        self.fields = outer;
        Step::Continue(())
    }

    fn hook(&mut self, hook: &'a Hook) -> Step<'a> {
        self.alone(|finder| {
            if let Some((name, span)) = &hook.param {
                finder.add(name, *span, None)?;
            }
            finder.body(&hook.body)
        })
    }

    fn test(&mut self, test: &'a Test) -> Step<'a> {
        self.alone(|finder| finder.body(&test.body))
    }

    fn items(&mut self, items: impl IntoIterator<Item = &'a GroupItemKind>) -> Step<'a> {
        items.into_iter().try_for_each(|item| match item {
            GroupItemKind::Before(hook)
            | GroupItemKind::After(hook)
            | GroupItemKind::Around(hook) => self.hook(hook),
            GroupItemKind::Test(test) => self.test(test),
            GroupItemKind::Group(group) => self.group(group),
            GroupItemKind::Should(should) => self.args(&should.args),
            GroupItemKind::Behaves(behaves) => self.lets(&behaves.lets),
        })
    }

    fn group(&mut self, group: &'a Group) -> Step<'a> {
        self.lets(&group.class.lets)?;
        self.items(group.items.iter().map(|item| &item.kind))
    }

    fn factory(&mut self, factory: &'a Factory) -> Step<'a> {
        let traits = factory.traits.iter().flat_map(|one| &one.values);
        let values = factory.values.iter().chain(traits);
        self.all(values.map(|value| &value.value))
    }

    fn args(&mut self, args: &'a [Arg]) -> Step<'a> {
        self.all(args.iter().map(|arg| &arg.value))
    }

    fn block(&mut self, block: Option<&'a BlockArg>) -> Step<'a> {
        match block {
            Some(BlockArg::Code(block)) => self.scope(|finder| {
                finder.slots(&block.params, true)?;
                finder.all(&block.body)
            }),
            Some(BlockArg::Value { value, .. }) => self.expr(value),
            Some(BlockArg::Method(_)) | None => Step::Continue(()),
        }
    }

    fn expr(&mut self, expr: &'a Expr) -> Step<'a> {
        match &expr.kind {
            ExprKind::Local(name) => {
                if contains(expr.span, self.at) {
                    return Step::Break(self.known(name));
                }
                Step::Continue(())
            }
            ExprKind::Nil
            | ExprKind::SelfRef
            | ExprKind::Bool(_)
            | ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Symbol(_)
            | ExprKind::Name(_)
            | ExprKind::Const(_)
            | ExprKind::Path { .. }
            | ExprKind::Applied(_)
            | ExprKind::Type(_)
            | ExprKind::Enum(_)
            | ExprKind::Config(_)
            | ExprKind::Use(_)
            | ExprKind::Table(_)
            | ExprKind::TypeName(_)
            | ExprKind::RustCode
            | ExprKind::Debugger(_) => Step::Continue(()),
            ExprKind::Str(pieces) => self.all(pieces.iter().filter_map(|piece| match piece {
                StrPiece::Value(value) => Some(value),
                StrPiece::Text(_) => None,
            })),
            ExprKind::Array(items) | ExprKind::Set(items) | ExprKind::Tuple(items) => {
                self.all(items)
            }
            ExprKind::Hash(pairs) => self.all(pairs.iter().flat_map(|(key, value)| [key, value])),
            ExprKind::Call {
                receiver,
                args,
                block,
                ..
            } => {
                self.all(receiver.as_deref())?;
                self.args(args)?;
                self.block(block.as_ref())
            }
            ExprKind::Super { args, block, .. } => {
                self.args(args.as_deref().unwrap_or_default())?;
                self.block(block.as_ref())
            }
            ExprKind::Index { target, args } => {
                self.expr(target)?;
                self.all(args)
            }
            ExprKind::Unary { value, .. }
            | ExprKind::Assert(value)
            | ExprKind::Splat(value)
            | ExprKind::Raise(value)
            | ExprKind::Old(value)
            | ExprKind::Chain(value) => self.expr(value),
            ExprKind::Expect(expect) => self.expr(&expect.command),
            ExprKind::Binary { left, right, .. } => self.all([&**left, &**right]),
            ExprKind::Range { start, end, .. } => {
                self.all([start, end].into_iter().flatten().map(|bound| &**bound))
            }
            ExprKind::Ternary { condition, yes, no } => self.all([&**condition, &**yes, &**no]),
            ExprKind::Rescue { value, fallback } => self.all([&**value, &**fallback]),
            ExprKind::Return(value) | ExprKind::Break(value) | ExprKind::Next(value) => {
                self.all(value.as_deref())
            }
            ExprKind::Assign {
                target, ty, value, ..
            } => {
                self.expr(value)?;
                match &target.kind {
                    // The parser has not seen it before.
                    ExprKind::Name(name) if !self.fields.contains(&&**name) => {
                        self.add(name, target.span, ty.as_deref())
                    }
                    _ => self.expr(target),
                }
            }
            ExprKind::Unpack { slots, value } => {
                self.expr(value)?;
                self.slots(slots, false)
            }
            ExprKind::If {
                branches,
                otherwise,
            } => {
                for (condition, body) in branches {
                    self.expr(condition)?;
                    self.body(body)?;
                }
                self.body(otherwise.as_deref().unwrap_or_default())
            }
            ExprKind::Case { value, branches } => {
                self.all(value.as_deref())?;
                for branch in branches {
                    self.scope(|finder| {
                        let mut patterns = branch.patterns.iter();
                        patterns.try_for_each(|pattern| finder.pattern(pattern))?;
                        finder.all(&branch.condition)?;
                        finder.all(&branch.body)
                    })?;
                }
                Step::Continue(())
            }
            ExprKind::While { condition, body } => {
                self.expr(condition)?;
                self.body(body)
            }
            ExprKind::For { slots, items, body } => {
                self.expr(items)?;
                self.scope(|finder| {
                    finder.slots(slots, true)?;
                    finder.all(body)
                })
            }
            ExprKind::Begin(begin) => {
                self.body(&begin.body)?;
                for part in &begin.rescues {
                    self.scope(|finder| {
                        if let Some((name, span)) = &part.name {
                            finder.add(name, *span, None)?;
                        }
                        finder.all(&part.body)
                    })?;
                }
                self.body(begin.finally.as_deref().unwrap_or_default())
            }
            ExprKind::Timer(timer) => {
                self.expr(&timer.time)?;
                match &timer.code {
                    TimerCode::Lambda(code) => self.expr(code),
                    TimerCode::Method(_) => Step::Continue(()),
                }
            }
            ExprKind::Lambda(lambda) => self.scope(|finder| {
                finder.params(&lambda.params)?;
                finder.all(&lambda.body)
            }),
            ExprKind::Stub(stub) => self.scope(|finder| finder.def(&stub.def)),
            ExprKind::Def(def) | ExprKind::OnError(def) => self.alone(|finder| finder.def(def)),
            ExprKind::Supervisor(supervisor) => {
                let mut handlers = supervisor.handlers.iter();
                handlers.try_for_each(|own| self.alone(|finder| finder.def(&own.def)))
            }
            ExprKind::Class(class) => self.alone(|finder| finder.class(class)),
            ExprKind::Extend(extend) => self.alone(|finder| finder.class(&extend.class)),
            ExprKind::Patch(patch) => self.alone(|finder| finder.class(&patch.class)),
            ExprKind::Module(module) => self.alone(|finder| finder.all(&module.body)),
            ExprKind::Decorator(one) => self.alone(|finder| {
                finder.params(&one.params)?;
                finder.all(one.fields.iter().filter_map(|field| field.default.as_ref()))?;
                finder.add(&one.call, one.call_span, None)?;
                finder.all(&one.body)
            }),
            ExprKind::Macro(one) => self.alone(|finder| {
                for param in one.params.iter().chain(&one.block) {
                    finder.add(&param.name, param.span, None)?;
                }
                finder.all(&one.body)
            }),
            ExprKind::Quote(quote) => self.all(quote.holes.iter().map(|hole| &hole.value)),
            ExprKind::Test(test) => self.test(test),
            ExprKind::TestSetup(setup) => {
                for mixin in &setup.mixins {
                    self.lets(&mixin.class.lets)?;
                }
                for hook in &setup.workers {
                    self.hook(hook)?;
                }
                self.items(&setup.hooks)
            }
            ExprKind::Group(group) | ExprKind::Shared(group) => self.group(group),
            ExprKind::Matcher(matcher) => self.alone(|finder| {
                finder.params(&matcher.def.params)?;
                let (name, span) = &matcher.value;
                finder.add(name, *span, None)?;
                finder.all(&matcher.def.body)
            }),
            ExprKind::Factory(factory) => self.factory(factory),
        }
    }
}
