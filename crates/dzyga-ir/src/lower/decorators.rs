//! Decorators. Each `@name` above a `def` is a function with the parameters of the method and the code
//! of `around`, and `call.run` in it is a direct call of the next one. The method is called by the
//! number of the outer wrapper, so nobody around knows about the decorators.

use std::rc::Rc;

use dzyga_syntax::ast::{
    Arg, BlockArg, ClassKind, Decorated, Decorator, Def, Expr, ExprKind, Label, Param,
};
use dzyga_syntax::{Error, Span, plain_name};

use super::classes::{Before, ClassInfo, is_operator};
use super::contracts::wrappers;
use super::scopes::{Scope, ScopeId};
use super::{
    Builder, Context, Local, LocalKind, Owner, ParamInfo, Place, Signature, sign, split_bang,
};
use crate::names::SELF;
use crate::types::told;
use crate::{Bang, End, FuncId, Function, InstrKind, Package, Params, Recall, SlotId, Ty, VarId};

mod find;

/// Names that a program cannot write: `around` does not see the parameters of the method.
pub const PARAM: &str = "call.";
pub const BLOCK: &str = "call.&";
pub const CALL: &str = "call.";

pub struct DecoratorInfo {
    pub text: Decorator,
    /// The file or the module: its names are looked up there.
    pub scope: ScopeId,
    /// The only package that sees it.
    internal: Option<Package>,
    /// Together with `end`.
    pub place: Span,
    /// Whether its own text has errors: then there is no need to repeat them for each method.
    pub is_wrong: bool,
    is_checked: bool,
}

/// The ready decorator. Its wrapper is written here and not in Dzyga: the key is a list of values of
/// different types.
const MEMOIZED: &str = "memoized";

/// What `call` in `around` runs.
pub struct Wrapped {
    pub name: Rc<str>,
    pub signature: Rc<Signature>,
    pub owner: Owner,
    /// Names of the parameters, `true` for `*rest`.
    pub params: Vec<(String, bool)>,
    pub has_block: bool,
}

/// The error about `call` that is not `call.run`, `call.name` or `call.args`, or about `example` of a
/// test that is not `example.run`.
pub fn only_calls(name: &str, of_test: bool) -> String {
    if of_test {
        return format!("`{name}` is not a value, there is only `{name}.run`");
    }
    format!("`{name}` is not a value, there are only `{name}.run`, `{name}.name` and `{name}.args`")
}

/// `number` of `def.decorators`, and `first` is the number of the outer wrapper.
pub fn lower_wrapper(
    cx: &mut Context,
    def: &Def,
    number: usize,
    owner: Owner,
    first: FuncId,
    full_name: &str,
    functions: &mut Vec<Function>,
) {
    let decorated = &def.decorators[number];
    let own = usize::from(owner.object);
    let params: Vec<&Param> = def.params.iter().filter(|param| !param.block).collect();
    let is_memoized = decorated.path.is_empty() && decorated.name == MEMOIZED;
    let found = (!is_memoized).then(|| cx.find_decorator(owner.scope, decorated));
    let (found, is_fine) = match found {
        None => (None, cx.check_memoized(def, decorated, owner)),
        Some(Ok(found)) => (Some(found), true),
        Some(Err(error)) => {
            cx.error(error.span, error.message);
            (None, false)
        }
    };
    if !is_fine {
        // It only holds its place.
        let function = Builder::new(cx, Place::Value, owner, functions.len(), &[]);
        functions.push(empty(function, full_name, decorated.span));
        return;
    }
    let info = found.as_deref();
    let text = info.map(|info| &info.text);
    if let Some(text) = text {
        cx.check_owner(text, decorated, owner);
    }
    let id = functions.len();
    let body = text.map_or(&[][..], |text| &text.body);
    let home = info.map_or(Owner::FILE, |info| Owner::scope(cx, info.scope));
    let mut function = Builder::new(cx, Place::Around(Some(def)), home, id, body);
    let written = text.map_or(def.name_span, |text| text.name_span);
    function.is_dynamic = function.cx.is_dynamic(written);
    function.file = function.cx.unit(written);

    let is_foreign = function.cx.is_dynamic(def.name_span) && !function.is_dynamic;
    let names: Vec<String> = (0..params.len()).map(|i| format!("{PARAM}{i}")).collect();
    let typed = params.iter().zip(&names).map(|(param, name)| {
        let ty = function.cx.param_var_type(owner.scope, param);
        let ty = if is_foreign && param.ty.is_none() {
            Ty::Dynamic
        } else {
            ty
        };
        (name.as_str(), ty, param.span)
    });
    let typed: Vec<_> = typed.collect();
    let object = owner.object.then_some((SELF, Ty::Unknown, def.name_span));
    function.as_method(owner, |b| {
        b.params(object.into_iter().chain(typed.iter().copied()));
        if owner.object && !b.is_dynamic && b.f.vars[0].ty == told() {
            b.f.vars[0].ty = Ty::Dynamic;
        }
    });
    for (name, ty, _) in &typed {
        function.set_declared(name, *ty);
    }
    let block = def.params.iter().find(|param| param.block);
    if let Some(block) = block {
        let ty = function.cx.block_type(owner.scope, block.ty.as_ref());
        let in_lambda = false;
        function.add_local(BLOCK, LocalKind::Block { ty, in_lambda });
    }

    function.scope = owner.scope;
    let values = info.map(|info| function.decorator_args(info, decorated));
    function.scope = home.scope;

    let before = function.cx.before();
    // The names of types in the text of the decorator are not the ones the method sees.
    let visible = std::mem::take(&mut function.cx.visible);
    let signature = function.cx.decorated[&first].1.clone();
    let next = Signature {
        id: id + 1,
        ..signature
    };
    let wrapped = Wrapped {
        name: plain_name(&def.name).into(),
        signature: Rc::new(next),
        owner,
        params: names
            .iter()
            .cloned()
            .zip(params.iter().map(|param| param.rest))
            .collect(),
        has_block: block.is_some(),
    };
    function.wrapped = Some(Rc::new(wrapped));
    let object = owner.object.then_some(0);
    match (text, values) {
        (Some(text), Some(values)) => function.around(text, &values, object, Some(def)),
        _ => function.memoize(def, decorated, &typed),
    }
    let reads_args = function.reads_args;
    let mut function = function.finish(full_name.into(), own + params.len());
    cx.visible = visible;
    sign(cx, def, owner, first, &mut function);
    if is_foreign && def.result.is_some() {
        function.result = Ty::Dynamic;
    }
    function.wraps = owner.class.map(|id| cx.classes[id].home());
    let borrowed = params.iter().find(|param| param.borrow.is_some());
    let is_wrong = info.is_some_and(|info| info.is_wrong);
    if let (Some(param), Some(text)) = (borrowed, text)
        && reads_args
        && !is_wrong
    {
        let (call, param) = (&text.call, &param.name);
        let message = format!("`{call}.args` would keep `{param}`, and it is `borrow`");
        cx.error(decorated.span, message);
    }
    cx.blame_decorator(before, is_wrong, decorated);
    functions.push(function);
}

fn empty(mut function: Builder, name: &str, span: Span) -> Function {
    let nil = function.emit(InstrKind::Nil, span);
    function.end(End::Return(nil));
    function.finish(name.into(), 0)
}

impl Context {
    pub fn collect_decorator(&mut self, scope: ScopeId, decorator: &Decorator, place: Span) {
        if decorator.name == MEMOIZED {
            let message =
                format!("`@{MEMOIZED}` already exists in the language, choose another name");
            self.error(decorator.name_span, message);
            return;
        }
        let key = (scope, decorator.name.clone());
        let known = self.decorators.get(&key);
        let known = known
            .map(|known| known.place)
            .filter(|known| !self.is_old(*known));
        if let Some(known) = known {
            let message = format!("decorator `{}` already exists", decorator.name);
            self.repeated(decorator.name_span, message, known);
            return;
        }
        let info = DecoratorInfo {
            text: decorator.clone(),
            scope,
            internal: self.internal_at(place),
            place,
            is_wrong: false,
            is_checked: false,
        };
        self.decorators.insert(key, Rc::new(info));
    }

    /// The functions around the method and the method itself raise and give the same.
    pub fn note_wrappers(&mut self, def: &Def, signature: &Signature) {
        let count = wrappers(def);
        if count > 0 {
            self.sign_wrappers(count, signature);
        }
    }

    /// An extension knows the type of `self` later.
    pub fn sign_wrappers_again(&mut self, signature: &Signature) {
        if let Some((count, _)) = self.decorated.get(&signature.id) {
            self.sign_wrappers(*count, signature);
        }
    }

    fn sign_wrappers(&mut self, count: usize, signature: &Signature) {
        let first = signature.id;
        self.decorated.insert(first, (count, signature.clone()));
        for id in first + 1..=first + count {
            if let Some(result) = self.results.get(&first).copied() {
                self.results.insert(id, result);
            }
            if let Some(raises) = self.raises.get(&first).cloned() {
                self.raises.insert(id, raises);
            }
            if let Some(forall) = self.forall.get(&first).cloned() {
                self.forall.insert(id, forall);
            }
        }
    }

    /// Checks the new decorators without any method: errors in their own text are shown there.
    pub fn check_decorators(&mut self) {
        let mut new: Vec<Rc<DecoratorInfo>> = self.decorators.values().cloned().collect();
        new.retain(|info| !info.is_checked);
        new.sort_by_key(|info| info.place.start);
        for info in new {
            let before = self.before();
            self.check_decorator(&info);
            let info = DecoratorInfo {
                text: info.text.clone(),
                scope: info.scope,
                internal: info.internal.clone(),
                place: info.place,
                is_wrong: self.has_errors_since(before),
                is_checked: true,
            };
            let key = (info.scope, info.text.name.clone());
            self.decorators.insert(key, Rc::new(info));
        }
    }

    fn check_decorator(&mut self, info: &DecoratorInfo) {
        let (text, scope) = (&info.text, info.scope);
        let types = text.params.iter().filter_map(|param| param.ty.as_ref());
        for ty in types.chain(text.fields.iter().map(|field| &field.ty)) {
            self.check_type(scope, ty);
        }
        let blocks = self.blocks.len();
        let unsupported = self.unsupported.len();
        let given = self.given.len();
        let notes = self.notes.clone();
        // Nobody will call this function.
        let id = FuncId::MAX;
        let home = Owner::scope(self, scope);
        let place = if text.is_mark {
            Place::Mark
        } else {
            Place::Around(None)
        };
        let mut function = Builder::new(self, place, home, id, &text.body);
        function.is_dynamic = function.cx.is_dynamic(text.name_span);
        function.file = function.cx.unit(text.name_span);
        let typed = function.typed(text.params.iter());
        let names: Vec<String> = (0..typed.len()).map(|i| format!("{PARAM}{i}")).collect();
        let params = typed.iter().zip(&names);
        function.params(params.map(|((_, ty, span), name)| (name.as_str(), *ty, *span)));
        let mut values = Vec::new();
        for (param, name) in text.params.iter().zip(&names) {
            if let Some(default) = &param.default {
                let ty = function.cx.param_type(scope, param);
                let value = function.value_as(default, ty);
                function.expect(ty, value, default.span);
            }
            let value = function.read_local(name, param.span);
            values.push(value);
        }
        function.check_no_errors("but no error can leave the default value of a parameter");
        if text.is_mark {
            function.mark(text, &values);
        } else {
            function.around(text, &values, None, None);
        }
        function.finish(text.name.clone(), 0);
        self.blocks.truncate(blocks);
        self.unsupported.truncate(unsupported);
        self.given.truncate(given);
        self.notes = notes;
    }

    /// Fields of a decorator live in an object of a class.
    fn check_owner(&mut self, text: &Decorator, decorated: &Decorated, owner: Owner) {
        if !text.fields.is_empty() {
            let why = format!("`@{}` has fields, and they live", decorated.written());
            self.check_object(&why, decorated, owner);
        }
    }

    /// Whether the method has an object of a class. `why` tells what lives there.
    fn check_object(&mut self, why: &str, decorated: &Decorated, owner: Owner) -> bool {
        let class = owner.class.map(|id| self.classes[id].clone());
        let host = class.as_ref().and_then(|class| class.link.as_ref());
        let host_class = host.map(|link| self.classes[link.host].clone());
        let is_object =
            |class: &ClassInfo| class.extension.is_none() && class.kind != ClassKind::Struct;
        let is_fine = owner.object
            && class.as_deref().is_some_and(is_object)
            && host_class.as_deref().is_none_or(is_object);
        if is_fine {
            return true;
        }
        let why = format!("{why} in an object of a class");
        if let (Some(link), Some(host)) = (host, host_class) {
            let mixin = self.classes[link.mixin].title();
            let message = format!(
                "{mixin} cannot be included here: {why}, but {} is not a class",
                host.title()
            );
            self.error(link.place, message);
        } else {
            let message = format!("{why}: it is only allowed on a method of a class");
            self.error(decorated.span, message);
        }
        false
    }

    /// Whether the method has a result to remember and arguments to compare.
    fn check_memoized(&mut self, def: &Def, decorated: &Decorated, owner: Owner) -> bool {
        let name = &def.name;
        let why = format!("`@{MEMOIZED}` remembers the result of `{name}`, and it lives");
        if !self.check_object(&why, decorated, owner) {
            return false;
        }
        let problem = if let Some(arg) = decorated.args.first() {
            let message = format!("`@{MEMOIZED}` takes no arguments");
            self.error(arg.value.span, message);
            return false;
        } else if let Some(param) = def.params.iter().find(|param| param.block || param.rest) {
            let mark = if param.block { "&" } else { "*" };
            Some(format!(
                "`@{MEMOIZED}` compares arguments, and `{mark}{}` cannot be compared",
                param.name
            ))
        } else if is_operator(name) || name.ends_with('=') {
            Some(format!(
                "`@{MEMOIZED}` is not allowed on operators and setters"
            ))
        } else if def.result.is_none() {
            Some(format!(
                "`@{MEMOIZED}` has nothing to remember: `{name}` has no type of the result"
            ))
        } else {
            None
        };
        let is_fine = problem.is_none();
        if let Some(message) = problem {
            self.error(decorated.span, message);
        }
        is_fine
    }

    /// The text of the decorator is right by itself, so its errors are about the method. The first
    /// one is enough.
    pub fn blame_decorator(&mut self, before: Before, is_wrong: bool, decorated: &Decorated) {
        self.warnings.truncate(before.warnings);
        for (errors, first) in [
            (&mut self.errors, before.errors),
            (&mut self.type_errors, before.type_errors),
        ] {
            let new: Vec<Error> = errors.split_off(first.min(errors.len()));
            let error = new.into_iter().next().filter(|_| !is_wrong);
            errors.extend(error.map(|error| Error {
                span: decorated.span,
                message: if error.span == decorated.span {
                    error.message
                } else {
                    format!(
                        "`@{}` cannot be here: {}",
                        decorated.written(),
                        error.message
                    )
                },
            }));
        }
    }

    fn decorator_signature(&self, info: &DecoratorInfo) -> Signature {
        let text = &info.text;
        let params = text.params.iter().map(|param| ParamInfo {
            name: param.name.clone(),
            ty: self.param_type(info.scope, param),
            // The value is computed in the wrapper itself.
            default: param.default.as_ref().map(|_| 0),
            borrow: None,
            rest: false,
        });
        Signature {
            id: 0,
            params: params.collect(),
            result: Ty::Unknown,
            gives: Ty::Nil,
            forall: Params::default(),
            on: None,
            bang: Bang::Useless,
            block: None,
            block_name: None,
            is_dynamic: self.is_dynamic(text.name_span),
            is_loose: false,
            internal: None,
        }
    }
}

impl Builder<'_> {
    pub fn add_local(&mut self, name: &str, kind: LocalKind) {
        let name = name.to_string();
        self.f.locals.push(Local { name, kind });
    }

    /// `code` sees the object and the class of the method.
    pub fn as_method<T>(&mut self, owner: Owner, code: impl FnOnce(&mut Self) -> T) -> T {
        self.class = owner.class;
        self.object = owner.object;
        let result = code(self);
        self.class = None;
        self.object = false;
        result
    }

    /// The arguments after `@name` in the order of parameters, `None` for the ones with defaults.
    pub fn decorator_args(
        &mut self,
        info: &DecoratorInfo,
        decorated: &Decorated,
    ) -> Vec<Option<VarId>> {
        let visible = std::mem::take(&mut self.cx.visible);
        let signature = Rc::new(self.cx.decorator_signature(info));
        self.cx.visible = visible;
        let name = decorated.written();
        let signature = self.seen(&name, &signature);
        let given = self.arguments(
            &name,
            &signature,
            &decorated.args,
            None,
            None,
            decorated.span,
        );
        given.params
    }

    /// The parameters of the decorator as variables.
    pub fn decorator_params(
        &mut self,
        text: &Decorator,
        values: &[impl Copy + Into<Option<VarId>>],
    ) {
        for (param, value) in text.params.iter().zip(values) {
            let ty = self.cx.param_type(self.scope, param);
            let value = match ((*value).into(), &param.default) {
                (Some(value), _) => value,
                (None, Some(default)) => {
                    let value = self.value_as(default, ty);
                    self.expect(ty, value, default.span);
                    value
                }
                // It has been reported.
                (None, None) => self.emit(InstrKind::Nil, param.span),
            };
            self.declare(&param.name, ty, InstrKind::Copy(value), param.span);
            self.set_declared(&param.name, ty);
        }
    }

    /// The code of `around` up to the end of the function. `object` is the variable with `self`,
    /// it holds the fields.
    fn around(
        &mut self,
        text: &Decorator,
        values: &[impl Copy + Into<Option<VarId>>],
        object: Option<VarId>,
        def: Option<&Def>,
    ) {
        self.decorator_params(text, values);
        for (index, field) in text.fields.iter().enumerate() {
            let default = field.default.as_ref().expect("the parser asks for a value");
            let ty = self.cx.written(self.scope, &field.ty);
            let id = self.var(Some(field.name.clone()));
            let after = object.map(|object| {
                let slot = SlotId {
                    func: self.f.id,
                    index,
                };
                let has = self.emit(InstrKind::HasSlot { object, slot }, field.span);
                let (ready, new, after) = (self.block(), self.block(), self.block());
                self.branch(has, ready, new);
                self.f.current = ready;
                self.emit_to(id, InstrKind::Slot { object, slot }, field.span);
                self.end(End::Jump(after));
                self.f.current = new;
                (object, slot, after)
            });
            let value = self.value_as(default, ty);
            self.expect(ty, value, default.span);
            self.emit_to(id, InstrKind::NewCell(value), field.span);
            if let Some((object, slot, after)) = after {
                let cell = id;
                self.emit(InstrKind::SetSlot { object, slot, cell }, field.span);
                self.end(End::Jump(after));
                self.f.current = after;
            }
            self.f.see_cell(&field.name, id, ty);
            self.f.vars[id].ty = ty;
            // The method can change it while it runs.
            self.changes.loose.insert((self.f.id, id));
        }
        if !text.fields.is_empty() && def.is_none() {
            self.check_no_errors("but no error can leave the default value of a field");
        }
        let (in_lambda, of_test) = (false, false);
        self.add_local(&text.call, LocalKind::Call { in_lambda, of_test });
        let end = text.body.last().map_or(text.call_span, |last| last.span);
        let result = self.tail(&text.body, Ty::Unknown, end);
        let result = self.around_result(def, result, end);
        self.end(End::Return(result));
        if let Some(def) = def {
            self.leave_around(def);
        }
    }

    /// The errors that leave the wrapper are in `raises` of the method.
    fn leave_around(&mut self, def: &Def) {
        let scope = self.wrapped.as_ref().map(|wrapped| wrapped.owner.scope);
        self.scope = scope.unwrap_or(Scope::FILE);
        self.check_declared(def);
    }

    /// Runs the method only if there is no value for these arguments. `params` are the parameters of
    /// the wrapper.
    fn memoize(&mut self, def: &Def, decorated: &Decorated, params: &[(&str, Ty, Span)]) {
        let (object, span) = (0, decorated.span);
        let slot = SlotId {
            func: self.f.id,
            index: 0,
        };
        let mut args = Vec::new();
        for (param, (name, ty, _)) in def.params.iter().zip(params) {
            if let Some(problem) = self.cx.key_problem(*ty) {
                let message = format!(
                    "`@{MEMOIZED}` cannot compare `{}` of `{}`: {problem}",
                    param.name, def.name
                );
                self.type_error(span, message);
            }
            let arg = self.read_local(name, span);
            args.push(self.emit(InstrKind::Copy(arg), span));
        }
        let recall = Recall {
            object,
            slot,
            args: args.clone(),
            method: plain_name(&def.name).into(),
            params: def
                .params
                .iter()
                .map(|param| param.name.as_str().into())
                .collect(),
        };
        let found = self.emit_typed(InstrKind::Recall(Box::new(recall)), Ty::Dynamic, span);
        let (known, new) = (self.block(), self.block());
        self.branch(found, known, new);
        self.f.current = known;
        let part = InstrKind::Part {
            value: found,
            index: 0,
            from_end: false,
        };
        let id = self.code(self.outer.len()).id;
        let ty = self.cx.results.get(&id).copied().unwrap_or(Ty::Dynamic);
        let result = self.emit_typed(part, ty, span);
        self.end(End::Return(result));
        self.f.current = new;
        let value = self.run_method(span);
        let kept = self.emit(InstrKind::Copy(value), span);
        let remember = InstrKind::Remember {
            object,
            slot,
            args,
            value: kept,
        };
        self.emit(remember, span);
        self.end(End::Return(value));
        self.leave_around(def);
    }

    /// The value that leaves `around` as the result of the method.
    pub fn around_result(&mut self, def: Option<&Def>, value: VarId, span: Span) -> VarId {
        let Some(def) = def else {
            self.give_away(value, span);
            return value;
        };
        if def.result.is_none() {
            self.give_away(value, span);
            return self.emit(InstrKind::Nil, span);
        }
        // Everybody sees `Dynamic` instead of a type from a dynamic file.
        if self.cx.is_dynamic(def.name_span) && !self.is_dynamic {
            self.give_away(value, span);
            return value;
        }
        let id = self.code(self.outer.len()).id;
        let want = self.cx.results[&id];
        self.expect(want, value, span);
        value
    }

    pub fn is_around_call(&mut self, receiver: &Expr) -> bool {
        let ExprKind::Local(name) = &receiver.kind else {
            return false;
        };
        matches!(self.local(name), Some((_, LocalKind::Call { .. })))
    }

    pub fn read_local(&mut self, name: &str, span: Span) -> VarId {
        let kind = ExprKind::Local(name.to_string());
        self.value(&Expr { kind, span })
    }

    /// `call.run`, `call.name` and `call.args`.
    pub fn around_call(
        &mut self,
        receiver: &Expr,
        safe: bool,
        (written, args, block): (&str, &[Arg], Option<&BlockArg>),
        span: Span,
    ) -> VarId {
        let ExprKind::Local(call) = &receiver.kind else {
            unreachable!("`is_around_call` has checked it");
        };
        let (name, bang) = split_bang(written);
        let (in_lambda, of_test) = match self.local(call) {
            Some((_, LocalKind::Call { in_lambda, of_test })) => (*in_lambda, *of_test),
            _ => (false, false),
        };
        let known: &[&str] = if of_test {
            &["run"]
        } else {
            &["run", "name", "args"]
        };
        let problem = if self.stop.is_some() {
            Some(format!("not supported yet: `{call}` at a `debugger`"))
        } else if in_lambda {
            Some(format!(
                "`{call}` is not allowed inside a lambda: the lambda may outlive the {}",
                if of_test { "test" } else { "call" }
            ))
        } else if !known.contains(&name) {
            Some(only_calls(call, of_test))
        } else if safe {
            Some(format!(
                "`{call}` always exists, write it with a dot: `{call}.{name}`"
            ))
        } else if bang {
            Some(Bang::after_call(&format!("{call}.{name}")))
        } else if !args.is_empty() || block.is_some() {
            Some(format!("`{call}.{name}` takes no arguments and no block"))
        } else {
            None
        };
        if let Some(message) = problem {
            self.cx.error(receiver.span, message);
            self.check_rest(name, args, block);
            let value = self.emit(InstrKind::Nil, span);
            self.f.vars[value].ty = told();
            return value;
        }
        if of_test {
            let id = self.code(self.outer.len()).id;
            return self.emit(InstrKind::RunExample(id), span);
        }
        let wrapped = self.wrapped.clone();
        match name {
            "name" => {
                let name = wrapped.map_or("".into(), |wrapped| wrapped.name.clone());
                self.emit(InstrKind::Str(name), span)
            }
            "args" => {
                self.reads_args = true;
                self.cannot_build(span, &format!("`{call}.args`"));
                let params = wrapped.iter().flat_map(|wrapped| &wrapped.params);
                let values = params.map(|(name, _)| Expr {
                    kind: ExprKind::Local(name.clone()),
                    span,
                });
                let hint = self.cx.array_of(Ty::Dynamic);
                let values: Vec<Expr> = values.collect();
                let value = self.new_array(&values, hint, span);
                self.f.vars[value].ty = hint;
                value
            }
            _ => self.run_wrapped(call, wrapped.as_deref(), span),
        }
    }

    fn run_wrapped(&mut self, call: &str, wrapped: Option<&Wrapped>, span: Span) -> VarId {
        let Some(wrapped) = wrapped else {
            self.note_any_fault(&format!("{call}.run"), span);
            let value = self.emit(InstrKind::Nil, span);
            self.f.vars[value].ty = told();
            return value;
        };
        let owner = wrapped.owner;
        let object = owner
            .object
            .then(|| self.as_method(owner, |b| b.object(span)));
        let object = object.or_else(|| self.seed_here());
        let rest = wrapped.params.iter().position(|(_, is_rest)| *is_rest);
        let args = wrapped.params.iter().enumerate();
        let args = args.map(|(i, (name, is_rest))| {
            let kind = ExprKind::Local(name.clone());
            let mut value = Expr { kind, span };
            if *is_rest {
                let kind = ExprKind::Splat(Box::new(value));
                value = Expr { kind, span };
            }
            // After `*rest` there are only names.
            let name = rest.is_some_and(|rest| i > rest).then(|| Label {
                name: wrapped.signature.params[i].name.as_str().into(),
                start: span.start,
            });
            Arg { name, value }
        });
        let args: Vec<Arg> = args.collect();
        let block = wrapped.has_block.then(|| {
            let kind = ExprKind::Local(BLOCK.into());
            let value = Box::new(Expr { kind, span });
            BlockArg::Value { value, span }
        });
        let signature = self.seen(&wrapped.name, &wrapped.signature);
        // Only the place can tell `T` in `def none : Array(T) forall T`.
        self.f.call_place = signature.result;
        let name = wrapped.name.clone();
        self.call_function(&name, &signature, object, &args, block.as_ref(), span)
    }
}
