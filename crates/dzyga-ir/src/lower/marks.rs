//! `mark` in a decorator and `marks(object, Type)`. Every line like `@get("/")` above a method is a
//! lambda of the object that creates the mark, and the class has a list of them.

use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{
    Arg, BlockArg, ClassKind, CodeBlock, Decorated, Decorator, Def, Expr, ExprKind, Lambda, Param,
    Slot, SlotKind,
};

use super::blocks::BlockPlace;
use super::classes::ClassInfo;
use super::decorators::{PARAM, Wrapped};
use super::scopes::ScopeId;
use super::{Builder, Context, LocalKind, Owner, Place, Signature, split_bang};
use crate::names::SELF;
use crate::types::{Wants, told};
use crate::{Bang, End, FuncId, Function, FunctionType, InstrKind, Mark, Ty, VarId};

pub const MARKS: &str = "marks";
const USE: &str = "write it like this: `marks(object, Route)`";

/// What a program cannot write: the call of the method in the lambda that `method` is, and the names
/// of the parameters in the code of `marks`.
const RUN: &str = "method.";
const ONE: &str = "marks.";

pub fn not_replaced(name: &str) -> String {
    format!("`{name}` is the method under the mark, it cannot be replaced")
}

/// `number` of `def.decorators`, and `method` is the number by which the method is called.
pub fn lower_mark(
    cx: &mut Context,
    def: &Def,
    number: usize,
    owner: Owner,
    method: FuncId,
    full_name: &str,
    functions: &mut Vec<Function>,
) {
    let decorated = &def.decorators[number];
    let info = cx.find_decorator(owner.scope, decorated);
    let info = info.expect("`is_mark` has found it");
    let text = &info.text;
    let is_fine = cx.check_marked(def, decorated, owner, method);
    let home = Owner::scope(cx, info.scope);
    let mut function = Builder::new(cx, Place::Mark, home, functions.len(), &text.body);
    function.is_dynamic = function.cx.is_dynamic(text.name_span);
    function.file = function.cx.unit(text.name_span);
    let object = owner
        .object
        .then_some((SELF, Ty::Unknown, def.name_span))
        .into_iter();
    function.as_method(owner, |b| b.params(object));

    function.scope = owner.scope;
    let values = function.decorator_args(&info, decorated);
    function.scope = home.scope;

    let before = function.cx.before();
    // The names of types in the text of the decorator are not the ones the method sees.
    let visible = std::mem::take(&mut function.cx.visible);
    let signature = function.cx.decorated[&method].1.clone();
    function.wrapped = Some(Rc::new(Wrapped {
        name: def.name.as_str().into(),
        signature: Rc::new(signature),
        owner,
        params: Vec::new(),
        has_block: false,
    }));
    let ty = if is_fine {
        function.mark(text, &values)
    } else {
        let nil = function.emit(InstrKind::Nil, decorated.span);
        function.end(End::Return(nil));
        told()
    };
    let mut function = function.finish(format!("{full_name}.{MARKS}@{number}"), 1);
    cx.visible = visible;
    // It is never called by a name: `marks` gives it as a lambda.
    function.cells = function.params;
    function.params = 0;
    function.result = ty;
    function.wraps = owner.class.map(|id| cx.classes[id].home());
    cx.blame_decorator(before, info.is_wrong, decorated);
    // The method of a spin that a patch has replaced: nobody but `original` calls it.
    let is_replaced = cx.originals.values().any(|name| *name == def.name);
    if let Some(class) = owner.class.filter(|_| !is_replaced) {
        let mark = Mark {
            method,
            func: functions.len(),
            ty,
            written: [decorated.span, info.place],
        };
        Rc::make_mut(&mut cx.classes.own_mut()[class])
            .marks
            .push(mark);
    }
    functions.push(function);
}

/// Why no lambda can have the same parameters.
fn not_lambda(name: &str, signature: &Signature) -> Option<String> {
    let mut params = signature.params.iter();
    let what = if let Some(param) = params.find(|param| param.rest || param.borrow.is_some()) {
        if param.rest {
            format!("`*{}`", param.name)
        } else {
            format!("`{}` with `borrow`", param.name)
        }
    } else if signature.block.is_some() {
        format!("`&{}`", signature.block_name.as_deref().unwrap_or("block"))
    } else if !signature.forall.is_empty() {
        "`forall`".into()
    } else {
        return None;
    };
    Some(format!(
        "`{name}` has {what}, and a lambda cannot have it: only the name of this method can be taken"
    ))
}

impl Context {
    /// Whether it is a decorator with `mark`. The error about a wrong name is told later.
    pub fn is_mark(&self, scope: ScopeId, decorated: &Decorated) -> bool {
        let found = self.find_decorator(scope, decorated);
        found.is_ok_and(|info| info.text.is_mark)
    }

    /// Whether `marks` can find the method.
    fn check_marked(
        &mut self,
        def: &Def,
        decorated: &Decorated,
        owner: Owner,
        method: FuncId,
    ) -> bool {
        let written = decorated.written();
        let class = owner.class.map(|id| self.classes[id].clone());
        let host = class.as_ref().and_then(|class| class.link.as_ref());
        let host_class = host.map(|link| self.classes[link.host].clone());
        let is_object = |class: &ClassInfo| {
            let is_kind = matches!(class.kind, ClassKind::Class | ClassKind::Mixin);
            is_kind && class.extension.is_none() && !class.is_hidden()
        };
        if let (Some(link), Some(host)) = (host, host_class)
            && !is_object(&host)
        {
            let mixin = self.classes[link.mixin].title();
            let message = format!(
                "not supported yet: {mixin} has the mark `@{written}` on `{}`, and {} is not a class",
                def.name,
                host.title()
            );
            self.error(link.place, message);
            return false;
        }
        let is_known = owner.object && class.as_deref().is_some_and(is_object);
        if !is_known {
            let message = format!(
                "not supported yet: `@{written}` is a mark, and only methods of a class or a mixin \
                 can have marks"
            );
            self.error(decorated.span, message);
            return false;
        }
        if class.is_some_and(|class| class.is_private(method)) {
            let message = format!(
                "`@{written}` cannot be here: `{}` is `private`, and `marks` gives the method to \
                 everybody",
                def.name
            );
            self.error(decorated.span, message);
            return false;
        }
        true
    }
}

impl Builder<'_> {
    /// The code of `mark` up to the end of the function. The result is the type of the mark.
    pub fn mark(&mut self, text: &Decorator, values: &[impl Copy + Into<Option<VarId>>]) -> Ty {
        self.f.wants = Wants::Any(Ty::Unknown);
        self.decorator_params(text, values);
        self.add_local(&text.call, LocalKind::Method);
        let end = text.body.last().map_or(text.call_span, |last| last.span);
        let value = self.tail(&text.body, Ty::Unknown, end);
        self.gives(0, value, text.body.last(), end);
        self.end(End::Return(value));
        let ty = self.given_type("`mark`");
        self.check_no_errors("but no error can leave `mark`");
        if matches!(ty, Ty::Nil | Ty::Optional(_)) {
            let message = "a mark cannot be `nil`: the last line of `mark` is the mark itself, for \
                           example `Route.new(path: path)`";
            self.type_error(end, message.into());
            return told();
        }
        ty
    }

    /// Whether this is `method` in `mark`.
    pub fn is_marked(&mut self, receiver: &Expr) -> bool {
        let ExprKind::Local(name) = &receiver.kind else {
            return false;
        };
        matches!(self.local(name), Some((_, LocalKind::Method)))
    }

    /// The object of the marked method, `None` when the decorator is checked by itself.
    pub fn marked_object(&mut self, span: Span) -> Option<VarId> {
        let owner = self.wrapped.as_ref()?.owner;
        owner
            .object
            .then(|| self.as_method(owner, |b| b.object(span)))
    }

    /// `method.name`, and the call of the method in the lambda. `None` for methods of the lambda
    /// itself.
    pub fn of_method(
        &mut self,
        receiver: &Expr,
        safe: bool,
        (written, args, block): (&str, &[Arg], Option<&BlockArg>),
        span: Span,
    ) -> Option<VarId> {
        if !self.is_marked(receiver) {
            return None;
        }
        let ExprKind::Local(method) = &receiver.kind else {
            return None;
        };
        if written == RUN {
            return Some(self.run_marked(args, span));
        }
        let (name, bang) = split_bang(written);
        let problem = if self.stop.is_some() {
            format!("not supported yet: `{method}` at a `debugger`")
        } else if safe {
            format!("`{method}` always exists, write it with a dot: `{method}.{name}`")
        } else if name != "name" {
            return None;
        } else if bang {
            Bang::after_call(&format!("{method}.name"))
        } else if !args.is_empty() || block.is_some() {
            format!("`{method}.name` takes no arguments and no block")
        } else {
            let name = self.wrapped.as_ref().map(|wrapped| wrapped.name.clone());
            return Some(self.emit(InstrKind::Str(name.unwrap_or_default()), span));
        };
        self.cx.error(receiver.span, problem);
        self.check_rest(name, args, block);
        let value = self.emit(InstrKind::Nil, span);
        self.f.vars[value].ty = told();
        Some(value)
    }

    /// `method` as a value: a lambda that calls the method, as if it is written in this place.
    pub fn marked_method(&mut self, name: &str, hint: Ty, span: Span) -> VarId {
        let mut problem = None;
        if self.stop.is_some() {
            problem = Some(format!("not supported yet: `{name}` at a `debugger`"));
        }
        let wrapped = self.wrapped.clone();
        let wrapped = wrapped.filter(|_| problem.is_none());
        let Some(wrapped) = wrapped else {
            if let Some(message) = problem {
                self.cx.error(span, message);
            }
            let value = self.emit(InstrKind::Nil, span);
            self.f.vars[value].ty = told();
            return value;
        };
        let signature = self.seen(&wrapped.name, &wrapped.signature);
        let want = self.cx.types.lambda(hint);
        let problem = not_lambda(&wrapped.name, &signature)
            .or_else(|| self.unfit(&wrapped.name, &signature, want.as_deref()));
        if let Some(message) = problem {
            // The number of parameters is checked in a dynamic file too.
            self.cx.error(span, message);
            let value = self.emit(InstrKind::Nil, span);
            self.f.vars[value].ty = told();
            return value;
        }
        let place = match &want {
            Some(want) => BlockPlace::of(want),
            None => BlockPlace {
                params: Some(signature.params.iter().map(|param| param.ty).collect()),
                ..BlockPlace::default()
            },
        };
        let count = signature.params.len();
        let names: Vec<String> = (0..count).map(|i| format!("{PARAM}{i}")).collect();
        let local = |name: &str| Expr {
            kind: ExprKind::Local(name.to_string()),
            span,
        };
        let args = names.iter().map(|name| Arg {
            name: None,
            value: local(name),
        });
        let call = ExprKind::Call {
            receiver: Some(Box::new(local(name))),
            safe: false,
            name: RUN.into(),
            args: args.collect(),
            block: None,
        };
        let params = names.iter().map(|name| Param {
            name: name.clone(),
            block: false,
            rest: false,
            borrow: None,
            borrow_span: span,
            ty: None,
            default: None,
            span,
        });
        let lambda = Lambda {
            params: params.collect(),
            body: vec![Expr { kind: call, span }],
        };
        self.lambda(&lambda, &place, span)
    }

    /// Why the method cannot be where a lambda of this type is needed.
    fn unfit(
        &mut self,
        name: &str,
        signature: &Signature,
        want: Option<&FunctionType>,
    ) -> Option<String> {
        let want = want?;
        let types: Vec<Ty> = signature.params.iter().map(|param| param.ty).collect();
        let result = signature.gives;
        let is_foreign = signature.is_dynamic && !self.is_dynamic;
        let fits = |cx: &Context, want: Ty, got: Ty| {
            !want.is_known() || !got.is_known() || got == Ty::Dynamic || cx.accepts(want, got)
        };
        let is_count = types.len() == want.params.len();
        let mut pairs = types.iter().zip(&want.params);
        let is_params = is_count && pairs.all(|(want, got)| fits(self.cx, *want, *got));
        let is_result = is_foreign || want.result == Ty::Nil || fits(self.cx, want.result, result);
        if is_params && is_result {
            return None;
        }
        let needed = self.cx.types.function_of(want);
        let needed = self.cx.type_name(needed);
        let shown: Vec<Ty> = types
            .iter()
            .map(|ty| if ty.is_known() { *ty } else { Ty::Dynamic })
            .collect();
        let got = self.cx.types.function(shown, result, Vec::new());
        let got = self.cx.type_name(got);
        let why = if !is_count {
            let (need, has) = (want.params.len(), types.len());
            let optional = signature.params.iter().any(|param| param.default.is_some());
            let note = if optional {
                ". A parameter with a default value counts too"
            } else {
                ""
            };
            format!("the method needs parameters: {has}, and it will get: {need}{note}")
        } else if is_params {
            let result = self.cx.type_name(result);
            let wanted = self.cx.type_name(want.result);
            format!("its result is `{result}`, and `{wanted}` is needed")
        } else {
            let mut pairs = types.iter().zip(&want.params);
            let wrong = pairs.find(|(want, got)| !fits(self.cx, **want, **got));
            let (takes, gets) = wrong.expect("some parameter does not fit");
            let (takes, gets) = (self.cx.type_name(*takes), self.cx.type_name(*gets));
            format!("the method takes `{takes}`, and it will get `{gets}`")
        };
        Some(format!(
            "`{needed}` is needed, and `{name}` is `{got}`: {why}"
        ))
    }

    /// The call of the method in the lambda from `marked_method`.
    fn run_marked(&mut self, args: &[Arg], span: Span) -> VarId {
        let wrapped = self.wrapped.clone().expect("only it makes such calls");
        let object = self.marked_object(span);
        let signature = self.seen(&wrapped.name, &wrapped.signature);
        let name = wrapped.name.clone();
        let value = self.call_function(&name, &signature, object, args, None, span);
        if let Wants::Type(ty) = self.f.wants
            && self.f.vars[value].ty == Ty::Dynamic
            && ty != Ty::Dynamic
            && !self.is_dynamic
        {
            // The method is in a dynamic file.
            let copy = false;
            return self.emit(InstrKind::Cast { value, ty, copy }, span);
        }
        value
    }

    /// `marks(object, Type)`
    pub fn marks(
        &mut self,
        bang: bool,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let told_before = self.told_now();
        if bang && let Err(message) = Bang::Useless.check(MARKS) {
            self.cx.error(span, message);
        }
        if let Some(block) = block {
            self.method_block(MARKS, Some(block));
            self.no_block(MARKS, block);
        }
        if args.iter().any(Arg::is_splat) {
            self.no_splats(MARKS, args);
        } else if let Some(arg) = args.iter().find(|arg| arg.name.is_some()) {
            let message = format!("`{MARKS}` has no named arguments, {USE}");
            self.cx.error(arg.value.span, message);
        } else if args.len() != 2 {
            let message = format!("`{MARKS}` needs an object and a type of marks, {USE}");
            let place = args.get(2).map_or(span, |extra| extra.value.span);
            self.cx.error(place, message);
        }
        if self.told_now() > told_before {
            let value = self.emit(InstrKind::Nil, span);
            self.f.vars[value].ty = told();
            return value;
        }
        let object = self.value(&args[0].value);
        self.check_with_marks(object, args[0].value.span);
        let ty = self.type_argument(&args[1].value);
        let want = match self.f.vars[ty].ty {
            Ty::Type(id) => self.cx.types.item(id),
            _ => told(),
        };
        // The marks are created one after another by ordinary calls.
        let create = self.cx.types.function(Vec::new(), Ty::Dynamic, Vec::new());
        let list = self.cx.array_of(create);
        let lambdas = self.emit_typed(InstrKind::Marks { object, ty }, list, span);
        let one = Expr {
            kind: ExprKind::Local(ONE.into()),
            span,
        };
        let call = ExprKind::Call {
            receiver: Some(Box::new(one)),
            safe: false,
            name: "call".into(),
            args: Vec::new(),
            block: None,
        };
        let block = CodeBlock {
            params: vec![Slot {
                kind: SlotKind::Name(ONE.into()),
                span,
            }],
            body: vec![Expr { kind: call, span }],
            span,
        };
        let block = BlockArg::Code(Box::new(block));
        let call = ("map", &[][..], Some(&block));
        let marks = self.object_call(None, lambdas, call, Ty::Unknown, span);
        let result = self.cx.array_of(want);
        self.emit_typed(InstrKind::OnlyMarks { marks, ty }, result, span)
    }

    /// The first argument of `marks` is an object of a class.
    fn check_with_marks(&mut self, object: VarId, span: Span) {
        let ty = self.f.vars[object].ty;
        let class = match ty {
            Ty::Dynamic | Ty::Unknown | Ty::Never | Ty::Mixin(_) => return,
            Ty::Class(id) => Some(self.cx.classes[id].kind),
            _ => None,
        };
        if class == Some(ClassKind::Class) {
            return;
        }
        let name = self.cx.type_name(ty);
        let message = if matches!(ty, Ty::Optional(_)) {
            format!("this is `{name}`, it can be `nil`: check it with `if` first")
        } else {
            format!("`{MARKS}` needs an object of a class, and this is `{name}`")
        };
        self.type_error(span, message);
    }
}
