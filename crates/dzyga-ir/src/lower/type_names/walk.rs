//! Puts full types everywhere in the code of the program.

use dzyga_syntax::ast::{
    Arg, Behaves, BlockArg, Body, Branch, Class, Contract, Decorated, Def, Expected, Extend,
    Factory, Field, Group, GroupItemKind, GroupName, Hook, Include, Lambda, Let, Param, Pattern,
    PatternKind, StrPiece, Stub, StubTypes, Test, TestSetup, TimerCode,
};

use super::*;

/// Where the code stands.
#[derive(Clone)]
struct At {
    scope: ScopeId,
    /// `T` and other names from `class Stack(T)` and `forall T`: they come before all others.
    params: Vec<String>,
}

impl At {
    fn with(&self, params: &[dzyga_syntax::ast::TypeParam]) -> Self {
        let mut at = self.clone();
        at.params
            .extend(params.iter().map(|param| param.name.clone()));
        at
    }

    fn inside(scope: ScopeId, params: &[dzyga_syntax::ast::TypeParam]) -> Self {
        let params = params.iter().map(|param| param.name.clone()).collect();
        Self { scope, params }
    }
}

impl Full<'_> {
    pub(super) fn walk(mut self, files: &[&[Expr]]) -> Unfolded {
        let mut unfolded = Unfolded::default();
        for body in files {
            let mut body = body.to_vec();
            if let Some(first) = body.first() {
                let scope = self.cx.top_at(first.span);
                self.body(&mut body, &At::inside(scope, &[]));
            }
            unfolded.files.push(body);
        }
        for (one, state) in self.cx.type_names.iter().zip(&self.states) {
            if matches!(state, State::Ready(None)) {
                unfolded.wrong.insert(one.text.name_span.start);
            }
        }
        unfolded.errors = self.errors;
        unfolded
    }

    // Types

    fn ty(&mut self, ty: &mut Type, at: &At) {
        match &mut ty.kind {
            TypeKind::Nil => {}
            TypeKind::Optional(inner) => self.ty(inner, at),
            TypeKind::Tuple(parts) => self.types(parts, at),
            TypeKind::Function {
                params,
                result,
                raises,
            } => {
                self.types(params, at);
                self.ty(result, at);
                self.types(raises, at);
            }
            TypeKind::Named { path, args } => {
                self.types(args, at);
                if let [name] = &path[..]
                    && args.is_empty()
                    && at.params.contains(name)
                {
                    return;
                }
                *path = self.path(path, at.scope);
                let Some(Named::TypeName(id)) = self.named(path, at.scope) else {
                    return;
                };
                match self.put(id, ty) {
                    Ok(full) => *ty = full,
                    Err(Left::AsIs) => {}
                    Err(Left::TooBig) => self.too_big(&text(ty), ty.span),
                }
            }
        }
    }

    fn types(&mut self, types: &mut [Type], at: &At) {
        for ty in types {
            self.ty(ty, at);
        }
    }

    fn some_type(&mut self, ty: &mut Option<Type>, at: &At) {
        if let Some(ty) = ty {
            self.ty(ty, at);
        }
    }

    /// A name where nothing can stand in parentheses.
    fn names(&mut self, path: &mut Vec<String>, at: &At) {
        *path = self.path(path, at.scope);
        if let Some(Named::TypeName(id)) = self.named(path, at.scope)
            && let Some(short) = self.short(id)
        {
            *path = short;
        }
    }

    fn type_path(&mut self, path: &mut TypePath, at: &At) {
        self.names(&mut path.path, at);
    }

    /// `Stack` in `class Names < Stack(String)`: a second name can bring its own types.
    fn applied(&mut self, path: &mut TypePath, args: &mut Vec<Type>, at: &At) {
        let mut ty = Type {
            kind: TypeKind::Named {
                path: path.path.clone(),
                args: std::mem::take(args),
            },
            span: path.span,
            named: None,
        };
        self.ty(&mut ty, at);
        // The error about `class A < Rows` names `Rows`.
        let is_builtin = |path: &[String]| matches!(path, [one] if BUILTIN_TYPES.contains(&&**one));
        match ty.kind {
            TypeKind::Named {
                path: full,
                args: own,
            } if ty.named.is_none() || !is_builtin(&full) => {
                path.path = full;
                *args = own;
            }
            _ => {}
        }
    }

    /// `Rows` in the code. `is_receiver`: a dot comes next.
    fn type_value(&mut self, expr: &mut Expr, at: &At, is_receiver: bool) {
        let mut ty = match &expr.kind {
            ExprKind::Applied(ty) | ExprKind::Type(ty) => (**ty).clone(),
            _ => {
                let Some(path) = path_names(expr) else {
                    // `(Shop)::Item`, the error comes later.
                    return;
                };
                let path: Vec<String> = path.into_iter().map(String::from).collect();
                let full = self.path(&path, at.scope);
                if !matches!(self.named(&full, at.scope), Some(Named::TypeName(_))) {
                    if full != path {
                        *expr = path_expr(full, expr.span);
                    }
                    return;
                }
                Type {
                    kind: TypeKind::Named {
                        path,
                        args: Vec::new(),
                    },
                    span: expr.span,
                    named: None,
                }
            }
        };
        let is_name = !matches!(expr.kind, ExprKind::Applied(_) | ExprKind::Type(_));
        self.ty(&mut ty, at);
        expr.kind = match ty.kind {
            TypeKind::Nil => ExprKind::Nil,
            TypeKind::Named { path, args } if args.is_empty() && is_name => {
                path_expr(path, expr.span).kind
            }
            TypeKind::Named { .. }
                if matches!(expr.kind, ExprKind::Applied(_)) || is_name && is_receiver =>
            {
                ExprKind::Applied(Box::new(ty))
            }
            _ => ExprKind::Type(Box::new(ty)),
        };
    }

    // Declarations

    fn body(&mut self, body: &mut Body, at: &At) {
        for expr in body {
            self.expr(expr, at);
        }
    }

    fn some_body(&mut self, body: &mut Option<Body>, at: &At) {
        if let Some(body) = body {
            self.body(body, at);
        }
    }

    /// The body of the type or the module with this name.
    fn inner(&self, name: &str, at: &At) -> ScopeId {
        match self.cx.scopes[at.scope].own(name) {
            Some(Named::Class(id)) => self.cx.classes[id].scope,
            Some(Named::Module(scope)) => scope,
            _ => at.scope,
        }
    }

    /// `around` is the place where the class is declared, `inner` is inside it.
    fn class(&mut self, class: &mut Class, around: &At, inner: ScopeId) {
        let head = At::inside(around.scope, &class.params);
        let at = At::inside(inner, &class.params);
        if let Some(parent) = &mut class.parent {
            self.applied(parent, &mut class.parent_args, &head);
        }
        for Include { mixin, args } in &mut class.includes {
            // It can come from an `extend` in another file.
            let from = self.cx.outsider(mixin.span.start);
            let from = from.and_then(|id| self.cx.scopes[self.cx.classes[id].scope].outer);
            let head = At {
                scope: from.unwrap_or(head.scope),
                params: head.params.clone(),
            };
            self.applied(mixin, args, &head);
        }
        self.lets(&mut class.lets, &at);
        self.contracts(&mut class.invariants, &at);
        for field in &mut class.fields {
            self.field(field, &at);
        }
        for method in &mut class.methods {
            match self.cx.outsider(method.def.name_span.start) {
                Some(id) => {
                    let at = At::inside(self.cx.classes[id].scope, &[]);
                    self.def(&mut method.def, &at);
                }
                None => self.def(&mut method.def, &at),
            }
        }
        // The types inside do not see `T`.
        self.body(&mut class.items, &At::inside(inner, &[]));
    }

    fn field(&mut self, field: &mut Field, at: &At) {
        self.ty(&mut field.ty, at);
        self.some(&mut field.default, at);
        if let Some(env) = &mut field.env {
            self.some(&mut env.default, at);
        }
    }

    fn def(&mut self, def: &mut Def, at: &At) {
        let at = &at.with(&def.forall);
        self.params(&mut def.params, at);
        self.some_type(&mut def.result, at);
        self.types(&mut def.raises, at);
        for Decorated { args, .. } in &mut def.decorators {
            self.args(args, at);
        }
        self.contracts(&mut def.contracts, at);
        self.body(&mut def.body, at);
    }

    fn params(&mut self, params: &mut [Param], at: &At) {
        for param in params {
            self.some_type(&mut param.ty, at);
            self.some(&mut param.default, at);
        }
    }

    fn contracts(&mut self, contracts: &mut [Contract], at: &At) {
        for contract in contracts {
            self.expr(&mut contract.condition, at);
        }
    }

    fn lets(&mut self, lets: &mut [Let], at: &At) {
        for one in lets {
            self.some_type(&mut one.ty, at);
            self.expr(&mut one.value, at);
        }
    }

    fn extend(&mut self, extend: &mut Extend, place: Span, at: &At) {
        let id = self.cx.extends_at.get(&place.start);
        let inner = id.map_or(at.scope, |id| self.cx.classes[*id].scope);
        self.class(&mut extend.class, at, inner);
    }

    // Tests

    /// Hidden classes have no names of their own.
    fn hidden(&mut self, class: &mut Class, at: &At) {
        self.class(class, at, at.scope);
    }

    fn stub_types(&mut self, stubs: &mut [StubTypes], at: &At) {
        for StubTypes { call, result } in stubs {
            self.hidden(call, at);
            self.hidden(result, at);
        }
    }

    fn test(&mut self, test: &mut Test, at: &At) {
        self.stub_types(&mut test.stubs, at);
        self.body(&mut test.body, at);
    }

    fn hook(&mut self, hook: &mut Hook, at: &At) {
        self.stub_types(&mut hook.stubs, at);
        self.body(&mut hook.body, at);
    }

    fn setup(&mut self, setup: &mut TestSetup, at: &At) {
        for mixin in &mut setup.mixins {
            self.hidden(&mut mixin.class, at);
        }
        self.hidden(&mut setup.test_class, at);
        for hook in &mut setup.workers {
            self.hook(hook, at);
        }
        for hook in &mut setup.hooks {
            self.group_item(hook, at);
        }
    }

    fn group(&mut self, group: &mut Group, at: &At) {
        // `describe Rows` is only the name of the group.
        let (GroupName::Text(_) | GroupName::Path(_)) = &group.name;
        self.hidden(&mut group.class, at);
        for item in &mut group.items {
            self.group_item(&mut item.kind, at);
        }
    }

    fn group_item(&mut self, item: &mut GroupItemKind, at: &At) {
        match item {
            GroupItemKind::Before(hook)
            | GroupItemKind::After(hook)
            | GroupItemKind::Around(hook) => self.hook(hook, at),
            GroupItemKind::Test(test) => self.test(test, at),
            GroupItemKind::Group(group) => self.group(group, at),
            GroupItemKind::Should(should) => self.args(&mut should.args, at),
            GroupItemKind::Behaves(Behaves { lets, .. }) => self.lets(lets, at),
        }
    }

    fn factory(&mut self, factory: &mut Factory, at: &At) {
        self.names(&mut factory.path, at);
        let traits = factory.traits.iter_mut().flat_map(|one| &mut one.values);
        for value in factory.values.iter_mut().chain(traits) {
            self.expr(&mut value.value, at);
        }
    }

    // Code

    fn some(&mut self, expr: &mut Option<Expr>, at: &At) {
        if let Some(expr) = expr {
            self.expr(expr, at);
        }
    }

    fn boxed(&mut self, expr: &mut Option<Box<Expr>>, at: &At) {
        if let Some(expr) = expr {
            self.expr(expr, at);
        }
    }

    fn args(&mut self, args: &mut [Arg], at: &At) {
        for arg in args {
            self.expr(&mut arg.value, at);
        }
    }

    fn block(&mut self, block: &mut Option<BlockArg>, at: &At) {
        match block {
            Some(BlockArg::Code(block)) => self.body(&mut block.body, at),
            Some(BlockArg::Value { value, .. }) => self.expr(value, at),
            Some(BlockArg::Method(_)) | None => {}
        }
    }

    fn lambda(&mut self, lambda: &mut Lambda, at: &At) {
        self.params(&mut lambda.params, at);
        self.body(&mut lambda.body, at);
    }

    fn branch(&mut self, branch: &mut Branch, at: &At) {
        for pattern in &mut branch.patterns {
            self.pattern(pattern, at);
        }
        self.some(&mut branch.condition, at);
        self.body(&mut branch.body, at);
    }

    fn pattern(&mut self, pattern: &mut Pattern, at: &At) {
        match &mut pattern.kind {
            PatternKind::Any | PatternKind::Name(_) | PatternKind::Range { .. } => {}
            PatternKind::Literal(value) => self.expr(value, at),
            PatternKind::Variant { data, .. } | PatternKind::Either(data) => {
                for pattern in data {
                    self.pattern(pattern, at);
                }
            }
            PatternKind::Struct { path, fields } => {
                self.type_path(path, at);
                for field in fields {
                    self.pattern(&mut field.pattern, at);
                }
            }
            PatternKind::Class { path, .. } | PatternKind::Const(path) => self.type_path(path, at),
        }
    }

    fn stub(&mut self, stub: &mut Stub, at: &At) {
        self.names(&mut stub.path, at);
        self.def(&mut stub.def, at);
    }

    fn expr(&mut self, expr: &mut Expr, at: &At) {
        let place = expr.span;
        match &mut expr.kind {
            ExprKind::Const(_)
            | ExprKind::Path { .. }
            | ExprKind::Applied(_)
            | ExprKind::Type(_) => self.type_value(expr, at, false),
            ExprKind::Nil
            | ExprKind::SelfRef
            | ExprKind::Bool(_)
            | ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Symbol(_)
            | ExprKind::Local(_)
            | ExprKind::Name(_)
            | ExprKind::Debugger(_)
            | ExprKind::RustCode
            | ExprKind::Use(_)
            // Their code runs before the program and does not see its names.
            | ExprKind::Macro(_)
            | ExprKind::Quote(_)
            // It is already in its type.
            | ExprKind::Patch(_) => {}
            ExprKind::Str(pieces) => {
                for piece in pieces {
                    if let StrPiece::Value(value) = piece {
                        self.expr(value, at);
                    }
                }
            }
            ExprKind::Array(items) | ExprKind::Set(items) | ExprKind::Tuple(items) => {
                self.body(items, at);
            }
            ExprKind::Hash(pairs) => {
                for (key, value) in pairs {
                    self.expr(key, at);
                    self.expr(value, at);
                }
            }
            ExprKind::Stub(stub) => self.stub(stub, at),
            ExprKind::Call {
                receiver,
                args,
                block,
                ..
            } => {
                if let Some(receiver) = receiver {
                    match &receiver.kind {
                        ExprKind::Const(_) | ExprKind::Path { .. } => {
                            self.type_value(receiver, at, true);
                        }
                        _ => self.expr(receiver, at),
                    }
                }
                self.args(args, at);
                self.block(block, at);
            }
            ExprKind::Super { args, block, .. } => {
                if let Some(args) = args {
                    self.args(args, at);
                }
                self.block(block, at);
            }
            ExprKind::Index { target, args } => {
                self.expr(target, at);
                self.body(args, at);
            }
            ExprKind::Chain(value)
            | ExprKind::Unary { value, .. }
            | ExprKind::Splat(value)
            | ExprKind::Old(value)
            | ExprKind::Raise(value)
            | ExprKind::Assert(value) => self.expr(value, at),
            ExprKind::Binary { left, right, .. } => {
                self.expr(left, at);
                self.expr(right, at);
            }
            ExprKind::Range { start, end, .. } => {
                self.boxed(start, at);
                self.boxed(end, at);
            }
            ExprKind::Ternary { condition, yes, no } => {
                self.expr(condition, at);
                self.expr(yes, at);
                self.expr(no, at);
            }
            ExprKind::Rescue { value, fallback } => {
                self.expr(value, at);
                self.expr(fallback, at);
            }
            ExprKind::Assign {
                target, ty, value, ..
            } => {
                // A constant is declared here, not read.
                if !matches!(target.kind, ExprKind::Const(_)) {
                    self.expr(target, at);
                }
                if let Some(ty) = ty {
                    self.ty(ty, at);
                }
                self.expr(value, at);
            }
            ExprKind::Unpack { value, .. } => self.expr(value, at),
            ExprKind::If {
                branches,
                otherwise,
            } => {
                for (condition, body) in branches {
                    self.expr(condition, at);
                    self.body(body, at);
                }
                self.some_body(otherwise, at);
            }
            ExprKind::Case { value, branches } => {
                self.boxed(value, at);
                for branch in branches {
                    self.branch(branch, at);
                }
            }
            ExprKind::While { condition, body } => {
                self.expr(condition, at);
                self.body(body, at);
            }
            ExprKind::For { items, body, .. } => {
                self.expr(items, at);
                self.body(body, at);
            }
            ExprKind::Return(value) | ExprKind::Break(value) | ExprKind::Next(value) => {
                self.boxed(value, at);
            }
            ExprKind::Begin(begin) => {
                self.body(&mut begin.body, at);
                for part in &mut begin.rescues {
                    for path in &mut part.types {
                        self.type_path(path, at);
                    }
                    self.body(&mut part.body, at);
                }
                self.some_body(&mut begin.finally, at);
            }
            ExprKind::Def(def) | ExprKind::OnError(def) => self.def(def, at),
            ExprKind::Class(class) => {
                let inner = self.inner(&class.name, at);
                self.class(class, at, inner);
            }
            ExprKind::Enum(one) => {
                let at = At::inside(at.scope, &one.params);
                for data in one.variants.iter_mut().flat_map(|one| &mut one.data) {
                    self.ty(&mut data.ty, &at);
                }
            }
            ExprKind::Module(module) => {
                let inner = self.inner(&module.name, at);
                self.body(&mut module.body, &At::inside(inner, &[]));
            }
            ExprKind::Decorator(one) => {
                self.params(&mut one.params, at);
                for field in &mut one.fields {
                    self.field(field, at);
                }
                self.body(&mut one.body, at);
            }
            ExprKind::Extend(extend) => self.extend(extend, place, at),
            ExprKind::Lambda(lambda) => self.lambda(lambda, at),
            ExprKind::Expect(expect) => {
                self.expr(&mut expect.command, at);
                if let Expected::Error(path) = &mut expect.result {
                    self.type_path(path, at);
                }
            }
            ExprKind::Test(test) => self.test(test, at),
            ExprKind::TestSetup(setup) => self.setup(setup, at),
            ExprKind::Factory(factory) => self.factory(factory, at),
            ExprKind::Config(config) => self.hidden(&mut config.class, at),
            ExprKind::Group(group) | ExprKind::Shared(group) => self.group(group, at),
            ExprKind::Matcher(matcher) => self.def(&mut matcher.def, at),
            ExprKind::Table(table) => {
                self.ty(&mut table.key, at);
                self.ty(&mut table.value, at);
            }
            ExprKind::TypeName(one) => self.type_name(one),
            ExprKind::Supervisor(one) => {
                for line in &mut one.lines {
                    self.type_path(&mut line.name, at);
                }
                for own in &mut one.handlers {
                    self.type_path(&mut own.actor, at);
                    self.def(&mut own.def, at);
                }
            }
            ExprKind::Timer(timer) => {
                self.expr(&mut timer.time, at);
                if let TimerCode::Lambda(code) = &mut timer.code {
                    self.expr(code, at);
                }
            }
        }
    }

    /// The declaration gets the full type too. A wrong one stays as it is written: the error is
    /// about it.
    fn type_name(&mut self, one: &mut TypeName) {
        let id = self.places.get(&one.name_span.start).copied();
        if let Some(full) = id.and_then(|id| self.full_type(id)) {
            one.ty = (*full).clone();
        }
    }
}

fn path_expr(path: Vec<String>, span: Span) -> Expr {
    let mut names = path.into_iter();
    let first = names.next().expect("a path has at least one name");
    let first = Expr {
        kind: ExprKind::Const(first),
        span,
    };
    names.fold(first, |scope, name| Expr {
        kind: ExprKind::Path {
            scope: Box::new(scope),
            name,
        },
        span,
    })
}
