//! Blocks after calls, lambdas and `&`: their code and types.

use dzyga_syntax::ast::{
    Arg, BlockArg, CodeBlock, Expr, ExprKind, Lambda, MethodName, Slot, SlotKind,
};
use dzyga_syntax::{Op, Span};

use super::flow::{Outside, place_of};
use super::raises::Thrown;
use super::unpack::{is_group, slot_text};
use super::{Builder, Code, Context, Local, LocalKind, Place, Signature, super_params};
use crate::methods::without_super;
use crate::names::{SELF, SUPER, names};
use crate::parallel::PARALLEL_MAP;
use crate::types::{self, Mixed, Wants, told};
use crate::{
    Bang, BlockSource, ClassId, End, FuncId, Function, FunctionType, InstrKind, Kept, Misses,
    Program, SpreadCall, Ty, Var, VarId,
};
use std::collections::HashSet;
use std::rc::Rc;

/// What is known about a block before its body.
#[derive(Default)]
pub struct BlockPlace {
    /// Types of the parameters.
    pub params: Option<Vec<Ty>>,
    pub wants: Wants,
    /// Whether the type is written in the function that is called: then the number of parameters is
    /// checked in any file.
    pub written: bool,
    /// Errors in the type of the block. If there are none there, the block can raise any.
    pub raises: Vec<Option<ClassId>>,
    /// Whether the block goes to a function from a dynamic file: any lambda fits there.
    pub is_loose: bool,
    /// Whether this is the block of `parallel_map`.
    pub is_parallel: bool,
}

impl Context {
    /// The function of a lambda is ready.
    pub fn put_block(&mut self, func: FuncId, function: Function) {
        self.blocks[func - self.first_block] = Some(function);
    }
}

impl BlockPlace {
    pub fn of(ty: &FunctionType) -> Self {
        Self {
            params: Some(ty.params.clone()),
            wants: Wants::of(ty.result),
            written: true,
            raises: ty.raises.clone(),
            is_loose: false,
            is_parallel: false,
        }
    }

    pub fn loose(self, is_loose: bool) -> Self {
        if !is_loose {
            return self;
        }
        Self {
            wants: Wants::Type(Ty::Dynamic),
            raises: Vec::new(),
            is_loose,
            ..self
        }
    }

    /// The type of a parameter that is not in `params`.
    fn other_param(&self) -> Ty {
        if self.is_loose { Ty::Dynamic } else { told() }
    }

    /// The type of the call depends on what the block gives, `any` is what the place suggests.
    pub fn with_result(self, any: Option<Ty>) -> Self {
        let wants = any.map_or(self.wants, Wants::Any);
        Self { wants, ..self }
    }
}

/// A value a block or a lambda gives.
pub struct GivenValue {
    value: Option<VarId>,
    ty: Ty,
    span: Span,
}

/// The block that has just been built, until its call gets into the IR.
pub struct Ready {
    pub source: BlockSource,
    /// What the block gives.
    pub gives: Ty,
    /// Values of `break`, each of them can be the value of the call.
    breaks: Mixed,
    /// Errors that leave the block.
    pub thrown: Vec<Thrown>,
    /// Whether the block stands after `&`: then its errors are told at the call.
    pub is_free: bool,
}

/// `receiver.call(args)`
pub struct CallValue<'a> {
    pub receiver: &'a Expr,
    /// `?.`
    pub safe: bool,
    /// `call!`
    pub bang: bool,
    pub args: &'a [Arg],
}

/// Whether it is an integer from the code that cannot be written as `Float`.
fn is_inexact(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Int(value) => (*value as f64) as u128 != u128::from(*value),
        ExprKind::Unary {
            op: Op::Minus,
            value,
        } => is_inexact(value),
        _ => false,
    }
}

/// The code around a lambda while its own code is being built.
pub struct OpenLambda<'a> {
    cells: Vec<VarId>,
    place: Place<'a>,
    outer: Vec<Code>,
    around: Code,
    outside: Outside,
}

impl<'a> Builder<'a> {
    /// Starts the function of a lambda, see `close_lambda`. What it sees outside lies in cells.
    /// `own` are its parameters if they can hide names from outside.
    pub fn open_lambda(
        &mut self,
        body: &[Expr],
        own: &[&str],
        wants: Wants,
        span: Span,
    ) -> OpenLambda<'a> {
        let index = self.cx.blocks.len();
        self.cx.blocks.push(None);
        self.note_dead_block(self.cx.first_block + index);
        let in_lambdas = self.cx.for_cells(body, self.class);
        let in_lambdas_all = in_lambdas.all;
        let mut code = Code::new(self.cx.first_block + index, in_lambdas);
        code.wants = wants;

        // The cells are taken here, inside the lambda they become the first variables.
        let mut cells = Vec::new();
        let is_own = |name: &str| self.class.is_some_and(|id| self.cx.has_name(id, name));
        let names = names(body, &is_own);
        let names = names.into_iter().flat_map(|name| match self.def {
            Some(def) if name == SUPER => super_params(def),
            _ => vec![name],
        });
        let mut names: Vec<String> = names.collect();
        if in_lambdas_all {
            // A lambda does not see borrowed parameters.
            let params = self.def.map_or(&[][..], |def| &def.params);
            let is_borrowed =
                |name: &str| (params.iter()).any(|one| one.name == name && one.borrow.is_some());
            let visible = self.visible_names().into_iter();
            names.extend(visible.filter(|name| !is_borrowed(name)));
            let mut seen = HashSet::new();
            names.retain(|name| seen.insert(name.clone()));
        }
        names.retain(|name| !own.contains(&name.as_str()));
        let outside = self.enter_lambda(span, &names);
        for name in names {
            let Some((level, kind)) = self.local(&name) else {
                continue;
            };
            let kind = match kind {
                LocalKind::Var { id, hint, .. } => {
                    let (id, hint) = (*id, *hint);
                    // A lambda outlives the method, and the struct may disappear or change.
                    cells.push(if name == SELF && self.in_struct() {
                        let object = self.object(span);
                        let copy = self.emit(InstrKind::Snapshot(object), span);
                        self.emit(InstrKind::NewCell(copy), span)
                    } else {
                        self.cell(level, id, span)
                    });
                    let cell = *cells.last().expect("the cell has just been added");
                    let key = (self.code(level).id, id);
                    if let Some(note) = self.cx.notes.get(&key).cloned() {
                        self.cx.notes.insert((code.id, code.vars.len()), note);
                    }
                    code.vars.push(Var {
                        name: Some(name.clone()),
                        ty: self.f.vars[cell].ty,
                    });
                    LocalKind::Var {
                        id: code.vars.len() - 1,
                        cell: true,
                        hint,
                    }
                }
                LocalKind::Block { ty, .. } => LocalKind::Block {
                    ty: ty.clone(),
                    in_lambda: true,
                },
                LocalKind::Call { of_test, .. } => LocalKind::Call {
                    in_lambda: true,
                    of_test: *of_test,
                },
                LocalKind::Method => {
                    // The lambda calls the method of the same object.
                    if let Some(object) = self.marked_object(span) {
                        let cell = self.emit(InstrKind::NewCell(object), span);
                        cells.push(cell);
                        let name = Some(SELF.to_string());
                        let ty = self.f.vars[cell].ty;
                        code.vars.push(Var { name, ty });
                        let kind = LocalKind::Var {
                            id: code.vars.len() - 1,
                            cell: true,
                            hint: Ty::Unknown,
                        };
                        let name = SELF.to_string();
                        code.locals.push(Local { name, kind });
                    }
                    LocalKind::Method
                }
            };
            code.locals.push(Local { name, kind });
        }

        let place = std::mem::replace(&mut self.place, Place::Lambda);
        let outer = std::mem::take(&mut self.outer);
        let around = std::mem::replace(&mut self.f, code);
        self.see_outside(&outside);
        OpenLambda {
            cells,
            place,
            outer,
            around,
            outside,
        }
    }

    /// Goes back to the code around. The function has to be put into its place with `put_block`.
    pub fn close_lambda(
        &mut self,
        opened: OpenLambda<'a>,
        name: String,
        params: usize,
        span: Span,
    ) -> (FuncId, Vec<VarId>, Function) {
        self.settle_empty();
        self.settle_mixed();
        let mut code = std::mem::replace(&mut self.f, opened.around);
        self.outer = opened.outer;
        self.place = opened.place;
        self.leave_lambda(span, opened.outside);
        let func = code.id;
        let text = self.text();
        let seen = std::mem::take(&mut code.seen);
        let types = &self.cx.types;
        let mut function = code.finish(types, name, text, params, None, self.is_dynamic);
        self.cx.see(seen, &function.vars);
        function.cells = opened.cells.len();
        (func, opened.cells, function)
    }
}

impl Builder<'_> {
    pub fn loop_forever(&mut self, args: &[Arg], block: Option<&BlockArg>, span: Span) -> VarId {
        // A named argument has already been reported.
        if let Some(arg) = args.iter().find(|arg| arg.name.is_none()) {
            self.cx.error(arg.value.span, "`loop` takes no arguments");
        }
        match block {
            None => self.needs_block("loop", span),
            Some(BlockArg::Code(block)) if !block.params.is_empty() => {
                self.cx
                    .error(block.span, "the `loop` block has no parameters");
            }
            Some(BlockArg::Method(method)) => {
                let MethodName { name, span } = &**method;
                let message = format!(
                    "the `loop` block has no parameters, there is nothing to call `&:{name}` on"
                );
                self.cx.error(*span, message);
            }
            Some(_) => {}
        }
        let nothing = BlockPlace {
            params: Some(Vec::new()),
            wants: Wants::Nothing,
            written: true,
            ..BlockPlace::default()
        };
        let source = block.and_then(|block| self.block_arg("loop", block, &nothing));
        if let (Some(block), Some(BlockSource::Value { .. })) = (block, &source) {
            let message = "a lambda cannot stop `loop`, write a block: `loop { ... }`";
            self.cx.error(block.span(), message);
        }
        let call = InstrKind::Call {
            func: Program::LOOP,
            args: Vec::new(),
            block: source,
        };
        self.emit(call, span)
    }

    pub fn needs_block(&mut self, name: &str, span: Span) {
        let message = format!("`{name}` needs a block: `{{ ... }}` or `do ... end` after the call");
        self.cx.error(span, message);
    }

    pub fn no_block(&mut self, name: &str, block: &BlockArg) {
        let message = format!("`{name}` does not take a block");
        self.cx.error(block.span(), message);
    }

    /// `x.call(...)` where `x` is a block, a variable with a lambda type or any other value.
    pub fn call_value(&mut self, call: &CallValue, block: Option<&BlockArg>, span: Span) -> VarId {
        let CallValue {
            receiver,
            safe,
            bang,
            args,
        } = *call;
        let mut ty = None;
        let mut owner = "";
        if let ExprKind::Local(name) = &receiver.kind {
            owner = name;
            match self.local(name) {
                Some((level, LocalKind::Block { ty, in_lambda })) => {
                    let (ty, in_lambda) = (ty.clone(), *in_lambda);
                    if in_lambda {
                        let message = format!(
                            "`{name}.call` is not allowed inside a lambda: the lambda may outlive \
                             the block"
                        );
                        self.cx.error(span, message);
                        return self.emit(InstrKind::Nil, span);
                    }
                    if safe || bang {
                        let message = if safe {
                            format!(
                                "a block always exists, write it with a dot: `{name}.call(...)`"
                            )
                        } else {
                            Bang::after_call(&format!("{name}.call(...)"))
                        };
                        self.cx.error(span, message);
                        self.check_rest("call", args, block);
                        return self.emit(InstrKind::Nil, span);
                    }
                    return self.call_block(name, level, ty, args, block, span);
                }
                Some((_, LocalKind::Var { hint, .. })) => {
                    let hint = *hint;
                    ty = self.cx.types.lambda(hint);
                }
                Some((_, LocalKind::Call { .. } | LocalKind::Method)) | None => {}
            }
        }
        if let ExprKind::Name(name) = &receiver.kind
            && let Some(field) = self.own_field(name)
        {
            owner = name;
            ty = self.cx.types.lambda(field.hint);
        }
        if bang && ty.is_some() {
            let dot = if safe { "?." } else { "." };
            let message = Bang::after_call(&format!("{owner}{dot}call(...)"));
            self.cx.error(span, message);
        }
        let receiver = self.before_dot(receiver, safe);
        let what = format!("lambda `{owner}`");
        let values = match &ty {
            Some(ty) => self.typed_args(&what, owner, Some(ty), args, span),
            // The instruction itself checks these arguments.
            None => {
                ty = self.known_lambda(receiver, span);
                let types = ty.as_ref().map_or(&[][..], |ty| &ty.params);
                // After `*items` the place of an argument is not known.
                let first = args.iter().position(Arg::is_splat).unwrap_or(args.len());
                let types = types.iter().zip(args).take(first);
                // Such a number does not become `Float`.
                let types = types.map(|(ty, arg)| Some(*ty).filter(|_| !is_inexact(&arg.value)));
                self.hinted(args, types.chain(std::iter::repeat(None)))
            }
        };
        let block = self.method_block("call", block);
        let call = self.method_call(receiver, "call", bang, values, args, block);
        self.guarded(bang, span, |b| {
            let value = b.emit_call(call, ty.as_deref(), span);
            if bang {
                return b.not_nil("call!", value, Some(receiver), span);
            }
            value
        })
    }

    /// The type of this value if it is a lambda. In a dynamic file only a written type counts.
    fn known_lambda(&self, value: VarId, span: Span) -> Option<Rc<FunctionType>> {
        let ty = self.f.vars[value].ty;
        let ty = self.cx.types.lambda(ty);
        ty.filter(|_| !self.cx.is_dynamic(span))
    }

    /// Arguments of `call` when the type of the block or lambda is known. Without a type only the
    /// names are checked.
    pub fn typed_args(
        &mut self,
        what: &str,
        name: &str,
        ty: Option<&FunctionType>,
        args: &[Arg],
        span: Span,
    ) -> Vec<VarId> {
        if let Some(ty) = ty
            && args.iter().any(Arg::is_splat)
        {
            return self.typed_spread(what, name, ty, args);
        }
        let mut values = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            if arg.name.is_some() {
                let message = format!("`{name}.call` has no named arguments");
                self.cx.error(arg.value.span, message);
            }
            let hint = ty.and_then(|ty| ty.params.get(i));
            values.push(self.value_as(&arg.value, hint.copied().unwrap_or_default()));
        }
        if let Some(ty) = ty
            && ty.params.len() != args.len()
        {
            let (need, given) = (ty.params.len(), args.len());
            let message = format!("{what} expects arguments: {need}, got: {given}");
            self.cx.error(span, message);
        }
        values
    }

    /// A call of a block or a lambda. If the result in the type is `nil`, there will be no other.
    pub fn emit_call(&mut self, call: InstrKind, ty: Option<&FunctionType>, span: Span) -> VarId {
        let result = self.emit(call, span);
        if ty.is_some_and(|ty| ty.result == Ty::Nil) {
            return self.emit(InstrKind::Nil, span);
        }
        result
    }

    /// `block.call(...)`
    pub fn call_block(
        &mut self,
        name: &str,
        level: usize,
        ty: Option<Rc<FunctionType>>,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let what = format!("block `{name}`");
        let values = self.typed_args(&what, name, ty.as_deref(), args, span);
        if let Some(block) = block {
            self.method_block("call", Some(block));
            self.no_block(&format!("{name}.call"), block);
        }
        let call = if args.iter().any(Arg::is_splat) {
            self.spread(SpreadCall::Block { level }, values, args, None)
        } else {
            InstrKind::CallBlock {
                level,
                args: values,
                written: self.written(args),
            }
        };
        self.emit_call(call, ty.as_deref(), span)
    }

    /// A block for a method: how many parameters it must have is seen only at run time.
    pub fn method_block(&mut self, name: &str, block: Option<&BlockArg>) -> Option<BlockSource> {
        self.block_arg(name, block?, &BlockPlace::default())
    }

    /// The block after the call to `name` or the value after `&`. `None` if it cannot be passed.
    pub fn block_arg(
        &mut self,
        name: &str,
        block: &BlockArg,
        place: &BlockPlace,
    ) -> Option<BlockSource> {
        self.f.ready = None;
        let (value, span) = match block {
            BlockArg::Code(block) => {
                return Some(BlockSource::Code(self.code_block(block, place)));
            }
            BlockArg::Method(method) => {
                return Some(BlockSource::Code(self.method_name(method, place)));
            }
            BlockArg::Value { value, span } => (value, *span),
        };
        let mut discard = false;
        if let ExprKind::Local(own) = &value.kind {
            match self.local(own) {
                Some((_, LocalKind::Block { in_lambda, .. })) if *in_lambda => {
                    let message = format!(
                        "`&{own}` is not allowed inside a lambda: the lambda may outlive the block"
                    );
                    self.cx.error(span, message);
                    return None;
                }
                Some((level, LocalKind::Block { ty, .. })) => {
                    let ty = ty.clone();
                    let discard = ty.as_ref().is_some_and(|ty| ty.result == Ty::Nil);
                    let given = ty.as_ref().map(|ty| ty.params.len());
                    let need = place.params.as_ref().filter(|_| place.written);
                    if let (Some(need), Some(given)) = (need.map(Vec::len), given)
                        && need != given
                    {
                        let message = format!(
                            "block `{own}` has parameters: {given}, but the block for `{name}` \
                             must have: {need}"
                        );
                        self.cx.error(span, message);
                    }
                    let source = BlockSource::Own { level, discard };
                    self.check_passed(name, place, ty.as_deref(), span);
                    self.passed_ready(source.clone(), name, place, ty.as_deref());
                    return Some(source);
                }
                Some((_, LocalKind::Var { hint, .. })) => {
                    let hint = *hint;
                    discard = self.gives_nothing(hint);
                }
                Some((_, LocalKind::Call { .. } | LocalKind::Method)) | None => {}
            }
        }
        if let ExprKind::Name(name) = &value.kind
            && let Some(field) = self.own_field(name)
        {
            discard = self.gives_nothing(field.hint);
        }
        let value_span = value.span;
        let value = if let ExprKind::Lambda(lambda) = &value.kind {
            // `passed_block` checks the number of parameters.
            self.lambda(lambda, place, value.span)
        } else {
            self.value(value)
        };
        let ty = self.known_lambda(value, span);
        discard |= ty.as_ref().is_some_and(|ty| ty.result == Ty::Nil);
        let got = self.f.vars[value].ty;
        if ty.is_some() && !matches!(got, Ty::Optional(_)) {
            self.check_passed(name, place, ty.as_deref(), value_span);
        } else if got.is_known() && self.is_reachable() {
            let got = self.cx.type_name(got);
            let message = match ty {
                Some(_) => format!("this is `{got}`, it can be `nil`: check it with `if` first"),
                None => format!("expected a lambda after `&`, found `{got}`"),
            };
            self.type_error(value_span, message);
        }
        let source = BlockSource::Value { value, discard };
        self.passed_ready(source.clone(), name, place, ty.as_deref());
        Some(source)
    }

    /// `&f` and `&block` do not have `break`, and what they give is known from their type.
    fn passed_ready(
        &mut self,
        source: BlockSource,
        name: &str,
        place: &BlockPlace,
        ty: Option<&FunctionType>,
    ) {
        let gives = match place.wants {
            Wants::Type(ty) => ty,
            Wants::Nothing => Ty::Nil,
            _ => ty.map_or_else(told, |ty| ty.result),
        };
        let faults = self.passed_faults(&source, ty);
        self.f.ready = Some(Ready {
            source,
            gives,
            breaks: Vec::new(),
            thrown: Self::thrown_by(faults, name),
            is_free: true,
        });
    }

    /// Whether `&f` or `&block` with this type fits the block of `name`.
    fn check_passed(
        &mut self,
        name: &str,
        place: &BlockPlace,
        ty: Option<&FunctionType>,
        span: Span,
    ) {
        let (Some(ty), Some(params)) = (ty, &place.params) else {
            return;
        };
        let (need, given) = (params.len(), ty.params.len());
        if need != given {
            // For a function with a written type it is an error in any file.
            let message =
                format!("the block for `{name}` must have parameters: {need}, got: {given}");
            self.type_error(span, message);
            return;
        }
        if place.is_loose {
            return;
        }
        let mut pairs = params.iter().zip(&ty.params);
        if let Some((want, got)) = pairs.find(|(want, got)| !self.cx.same(**want, **got)) {
            let (want, got) = (self.cx.type_name(*want), self.cx.type_name(*got));
            let message =
                format!("the block for `{name}` gets `{want}`, but this one takes `{got}`");
            self.type_error(span, message);
            return;
        }
        let is_extra = |id: &&Option<ClassId>| !self.cx.expects(&place.raises, **id);
        if !place.raises.is_empty()
            && let Some(extra) = ty.raises.iter().find(is_extra)
        {
            let extra = extra.map_or("Error".into(), |id| self.cx.classes[id].name.clone());
            let message = format!(
                "this block can raise `{extra}`, but it is not in `raises` of the block for `{name}`"
            );
            self.type_error(span, message);
            return;
        }
        let got = self.cx.type_name(ty.result);
        let want = match place.wants {
            Wants::Type(want) if !self.cx.same(want, ty.result) => self.cx.type_name(want),
            Wants::Condition
                if !matches!(ty.result, Ty::Bool | Ty::Optional(_)) && ty.result.is_known() =>
            {
                "Bool".into()
            }
            _ => return,
        };
        let message =
            format!("the block for `{name}` must give `{want}`, but this one gives `{got}`");
        self.type_error(span, message);
    }

    /// Whether a call of the lambda with this type always gives `nil`.
    pub fn gives_nothing(&self, ty: Ty) -> bool {
        let ty = self.cx.types.lambda(ty);
        ty.is_some_and(|ty| ty.result == Ty::Nil)
    }

    /// What a built-in method wants from its block. `hint` is the place of the call.
    pub fn builtin_place(
        &mut self,
        receiver: VarId,
        name: &str,
        args: &[VarId],
        block: &BlockArg,
        hint: Ty,
        span: Span,
    ) -> BlockPlace {
        let ty = self.f.vars[receiver].ty;
        let is_ready = ty.class().is_none() || self.has_ready(ty, name);
        let name = without_super(name);
        let start = args.first().map(|start| match name {
            "reduce" => self.start_type(*start, hint),
            _ => self.f.vars[*start].ty,
        });
        let known = types::block_of(self.classes(), &self.cx.types, ty, name, start);
        let known = known.filter(|_| is_ready);
        let Some((params, wants)) = known.filter(|_| !self.cx.is_dynamic(span)) else {
            return BlockPlace::default();
        };
        self.check_block_params(name, params.len(), block);
        let wants = match wants {
            Wants::Any(_) => Wants::Any(match name {
                "map" | PARALLEL_MAP => self.item_place(hint),
                "flat_map" => hint,
                "group_by" => self.pair_place(hint).0,
                _ => Ty::Unknown,
            }),
            wants => wants,
        };
        BlockPlace {
            params: Some(params),
            wants,
            is_parallel: name == PARALLEL_MAP,
            ..BlockPlace::default()
        }
    }

    /// A lambda written where its type is known: the number of parameters must match.
    pub fn check_lambda_params(&mut self, lambda: &Lambda, ty: &FunctionType, span: Span) {
        let (need, given) = (ty.params.len(), lambda.params.len());
        if need != given {
            let message = format!(
                "by its type the lambda must have parameters: {need}, got: {given}. \
                 Write an unneeded parameter as `_`"
            );
            self.cx.error(span, message);
        }
    }

    /// A lambda is a separate IR function. `place` is what is known about it from the place it goes
    /// to.
    pub fn lambda(&mut self, lambda: &Lambda, place: &BlockPlace, span: Span) -> VarId {
        let index = self.cx.blocks.len();
        let wants = match place.wants {
            Wants::Unknown | Wants::Condition => Wants::Any(Ty::Unknown),
            wants => wants,
        };
        let types = self.lambda_params(lambda, place);
        let opened = self.open_lambda(&lambda.body, &[], wants, span);
        self.f.passes = self.cx.misses_in(&place.raises);
        let params = &lambda.params;
        for param in params {
            let (start, end) = (param.span.start, param.span.start + param.name.len());
            self.check_name(&param.name, Span { start, end }, "the lambda parameter");
        }
        let typed = self.typed(params.iter());
        let wanted = typed.iter().enumerate();
        let wanted = wanted.filter_map(|(i, (_, hint, _))| {
            let wanted = self.cx.types.wanted(*hint)?;
            Some((i, wanted))
        });
        let wanted = wanted.collect();
        let known = typed.iter().zip(&types);
        let known: Vec<_> = known
            .map(|((name, _, span), ty)| (*name, *ty, *span))
            .collect();
        self.params(known.into_iter());
        for ty in params.iter().filter_map(|param| param.ty.as_ref()) {
            self.cx.check_type(self.scope, ty);
        }
        let value = self.tail(&lambda.body, self.f.wants.place(), span);
        self.gives(0, value, lambda.body.last(), span);
        self.end(End::Return(value));
        let result = self.given_type("the lambda");
        let raises = self.raises_here();
        let name = format!("<lambda{}>", index + 1);
        let (func, cells, mut function) = self.close_lambda(opened, name, params.len(), span);
        function.wanted_params = wanted;
        let (named, raised) = (function.passes, self.cx.misses_in(&raises));
        function.passes = Misses::of(|miss| named.has(miss) || raised.has(miss));
        let ty = if self.is_dynamic {
            told()
        } else {
            let ty = self.cx.types.function(types, result, raises);
            function.lambda = Some(ty);
            ty
        };
        self.cx.put_block(func, function);
        self.emit_typed(InstrKind::Lambda { func, cells }, ty, span)
    }

    /// Types of the parameters. If the type is not written, it comes from the place.
    fn lambda_params(&mut self, lambda: &Lambda, place: &BlockPlace) -> Vec<Ty> {
        let mut types = Vec::new();
        for (i, param) in lambda.params.iter().enumerate() {
            let from_place = place.params.as_ref().map(|params| params.get(i));
            let ty = match (&param.ty, from_place) {
                (Some(_), _) => self.cx.param_var_type(self.scope, param),
                (None, Some(ty)) => ty.map_or_else(told, |ty| self.param_place(*ty, param.span)),
                (None, None) if place.is_loose => Ty::Dynamic,
                (None, None) => {
                    self.no_param_type(param);
                    told()
                }
            };
            types.push(ty);
        }
        types
    }

    /// `&:name` is the block `{ |x| x.name }`. The parameter is called `&:name`: a program cannot
    /// have such a variable.
    pub fn method_name(&mut self, method: &MethodName, place: &BlockPlace) -> FuncId {
        let MethodName { name, span } = method;
        let span = *span;
        let param = format!("&:{name}");
        let receiver = Expr {
            kind: ExprKind::Local(param.clone()),
            span,
        };
        let call = ExprKind::Call {
            receiver: Some(Box::new(receiver)),
            safe: false,
            name: name.clone(),
            args: Vec::new(),
            block: None,
        };
        let block = CodeBlock {
            params: vec![Slot {
                kind: SlotKind::Name(param),
                span,
            }],
            body: vec![Expr { kind: call, span }],
            span,
        };
        self.block_code(&block, place, true)
    }

    pub fn code_block(&mut self, block: &CodeBlock, place: &BlockPlace) -> FuncId {
        self.block_code(block, place, false)
    }

    /// The body of a language block is a separate IR function. `is_free` is for `&:name`.
    fn block_code(&mut self, block: &CodeBlock, place: &BlockPlace, is_free: bool) -> FuncId {
        // The place is taken at once: there may be other blocks inside.
        let index = self.cx.blocks.len();
        self.cx.blocks.push(None);
        self.note_dead_block(self.cx.first_block + index);
        let names = self.f.in_lambdas.clone();
        let mut code = Code::new(self.cx.first_block + index, names);
        code.wants = place.wants;
        code.is_parallel = place.is_parallel;
        let around = self.enter_repeated(place_of(&block.body));
        let known = self.flow_now();
        self.outer.push(std::mem::replace(&mut self.f, code));

        self.check_slots(&block.params, "the block parameter");
        // The parameter of a group is hidden: it is called as the group is written, there are no
        // such names.
        let names: Vec<String> = block.params.iter().map(slot_text).collect();
        let params = names.iter().map(String::as_str);
        let types = place.params.iter().flatten().copied();
        let types = types.map(|ty| self.param_place(ty, block.span));
        let types: Vec<Ty> = types
            .chain(std::iter::repeat(place.other_param()))
            .take(names.len())
            .collect();
        let places = block.params.iter().map(|slot| slot.span);
        let params = params.zip(types).zip(places);
        self.params(params.map(|((name, ty), place)| (name, ty, place)));
        for (param, slot) in block.params.iter().enumerate() {
            if is_group(slot) {
                self.declare_parts(slot, param);
            }
        }
        let value = self.tail(&block.body, place.wants.place(), block.span);
        self.gives(0, value, block.body.last(), block.span);
        self.end(End::Return(value));
        let gives = self.given_type("the block");
        self.check_block_raises(&place.raises);
        self.settle_empty();
        self.settle_mixed();

        let outer = self
            .outer
            .pop()
            .expect("a block is written inside a function");
        let mut code = std::mem::replace(&mut self.f, outer);
        let breaks = std::mem::take(&mut code.breaks);
        let thrown = std::mem::take(&mut code.thrown);
        self.flow = known;
        self.leave_repeated(around);
        let id = code.id;
        let name = format!("<block{}>", index + 1);
        let text = self.text();
        let seen = std::mem::take(&mut code.seen);
        let mut function = code.finish(
            &self.cx.types,
            name,
            text,
            block.params.len(),
            Some(self.f.id),
            self.is_dynamic,
        );
        if !matches!(place.wants, Wants::Any(_) | Wants::Type(_)) {
            function.kept = Kept::Never;
        }
        self.cx.see(seen, &function.vars);
        self.cx.blocks[index] = Some(function);
        self.f.ready = Some(Ready {
            source: BlockSource::Code(id),
            gives,
            breaks,
            thrown,
            is_free,
        });
        id
    }

    /// The type of a block parameter. In a dynamic file nothing is known about it.
    fn param_place(&self, ty: Ty, span: Span) -> Ty {
        if self.cx.is_dynamic(span) || ty == Ty::Never || self.cx.has_empty(ty) {
            told()
        } else {
            ty
        }
    }

    /// The value of a block or a lambda: the last expression, `next` or `return`. `level` is how
    /// many language blocks away its code is, `expr` is the expression itself if there is one.
    pub fn gives(&mut self, level: usize, value: VarId, expr: Option<&Expr>, span: Span) {
        if !self.is_reachable() {
            return;
        }
        let span = expr.map_or(span, |expr| expr.span);
        match self.code(level).wants {
            Wants::Unknown => self.give_away(value, span),
            Wants::Nothing => {
                self.take_branches(value, span);
                self.empty_goes_away(value, span);
            }
            Wants::Type(ty) => self.expect(ty, value, span),
            Wants::Condition => self.check_condition(expr, value, span),
            Wants::Any(_) => {
                let one = (self.f.vars[value].ty, span);
                let branches = self.take_branches(value, span).unwrap_or(vec![one]);
                // `return` from a block inside the lambda: the variable is not in its code.
                if level > 0 {
                    self.empty_goes_away(value, span);
                }
                let value = Some(value).filter(|_| level == 0);
                let given = |(ty, span)| GivenValue { value, ty, span };
                let given = branches.into_iter().map(given);
                self.code(level).values.extend(given);
            }
        }
    }

    /// The type of all values the block or the lambda gives. `what` is the name for the error.
    pub fn given_type(&mut self, what: &str) -> Ty {
        let Wants::Any(hint) = self.f.wants else {
            return match self.f.wants {
                Wants::Type(ty) => ty,
                Wants::Nothing => Ty::Nil,
                _ => told(),
            };
        };
        let given = std::mem::take(&mut self.f.values);
        let types: Vec<Ty> = given.iter().map(|given| given.ty).collect();
        // `[nil]` is not `Array(Int?)`, so the place helps: `items : Array(Int?) = ...`.
        let fits_hint = !types.is_empty() && types.iter().all(|ty| self.cx.accepts(hint, *ty));
        let common = if hint.is_known() && fits_hint {
            Ok(hint)
        } else {
            self.cx.common(&types)
        };
        match common {
            Ok(ty) => {
                for value in given.iter().filter_map(|given| given.value) {
                    let var = &self.f.vars[value];
                    if var.name.is_none() && self.cx.has_empty(var.ty) {
                        self.f.vars[value].ty = ty;
                    }
                }
                if self.cx.has_empty(ty) { told() } else { ty }
            }
            Err((first, second)) => {
                let name = |i: usize| self.cx.type_name(types[i]);
                let message = format!(
                    "{what} must give values of one type, but here are `{}` and `{}`",
                    name(first),
                    name(second)
                );
                self.type_error(given[second].span, message);
                told()
            }
        }
    }

    /// A block written after `exit` never runs, and nothing is known about its parameters.
    fn note_dead_block(&mut self, id: FuncId) {
        let is_dead = self.flow_now().dead;
        if is_dead || self.cx.dead_blocks.contains(&self.f.id) {
            self.cx.dead_blocks.insert(id);
        } else {
            // The number may be left from code that was lowered only to find a type.
            self.cx.dead_blocks.remove(&id);
        }
    }

    /// `break` from a block with this value.
    pub fn note_break_value(&mut self, value: VarId, span: Span) {
        if !self.is_reachable() {
            return;
        }
        let place = self.f.places.get(&value).copied().unwrap_or(span);
        let one = (self.f.vars[value].ty, place);
        let branches = self.take_branches(value, span).unwrap_or(vec![one]);
        self.f.breaks.extend(branches);
        self.empty_goes_away(value, span);
    }

    /// The type the block of this instruction gives.
    pub fn block_gives(&self, kind: &InstrKind) -> Ty {
        let ready = self.f.ready.as_ref();
        let ready = ready.filter(|ready| kind.block() == Some(&ready.source));
        ready.map_or_else(told, |ready| ready.gives)
    }

    /// The call with a block is in the IR: `break` can also give its value.
    pub fn add_breaks(&mut self, call: VarId, kind: &InstrKind) {
        let Some(block) = kind.block() else {
            return;
        };
        let ready = self.f.ready.take();
        let ready = ready.filter(|ready| ready.source == *block);
        let breaks = ready.map_or_else(Vec::new, |ready| ready.breaks);
        if self.is_endless(kind) {
            // Such a call never gives its own value.
            self.f.vars[call].ty = Ty::Never;
            if breaks.is_empty() {
                self.stop_flow();
            }
        } else if self.f.vars[call].ty == Ty::Never {
            return;
        }
        for (ty, place) in breaks {
            self.put_type(0, call, ty, place, place);
            if ty == Ty::Nil
                && let Some((_, message)) = self.f.maybe_nil.get_mut(&call)
            {
                *message =
                    "this can be `nil`: `break` has no value. Write it: `break value`".into();
            }
        }
    }

    /// `loop` and `(1..).each` are stopped only from the block.
    fn is_endless(&self, kind: &InstrKind) -> bool {
        match kind {
            InstrKind::Call { func, .. } => *func == Program::LOOP,
            InstrKind::Method { receiver, name, .. } if &**name == "each" => {
                let mut instrs = self.f.blocks[self.f.current].instrs.iter().rev();
                let range = instrs.find(|instr| instr.target == *receiver);
                range.is_some_and(|range| matches!(range.kind, InstrKind::Range { end: None, .. }))
            }
            _ => false,
        }
    }

    pub fn passed_block(
        &mut self,
        name: &str,
        signature: &Signature,
        block: Option<&BlockArg>,
        any: Option<Ty>,
        span: Span,
    ) -> Option<BlockSource> {
        let ty = signature.block.as_ref().and_then(|ty| ty.as_deref());
        let Some(block) = block else {
            if signature.block.is_some() {
                self.needs_block(name, span);
            }
            return None;
        };
        if let (Some(ty), BlockArg::Code(block)) = (ty, block)
            && ty.params.len() != block.params.len()
        {
            let (need, given) = (ty.params.len(), block.params.len());
            let message = format!(
                "the block for `{name}` must have parameters: {need}, got: {given}. \
                 Write an unneeded parameter as `_`"
            );
            self.cx.error(block.span, message);
        }
        if let (Some(ty), BlockArg::Method(method)) = (ty, block)
            && ty.params.len() != 1
        {
            let need = ty.params.len();
            let message = format!(
                "the block for `{name}` must have parameters: {need}, but `&:{}` has only one",
                method.name
            );
            self.cx.error(method.span, message);
        }
        // A lambda from a variable is checked at run time, but this one is written right here.
        if let (Some(ty), BlockArg::Value { value, .. }) = (ty, block)
            && let ExprKind::Lambda(lambda) = &value.kind
        {
            self.check_lambda_params(lambda, ty, value.span);
        }
        let place = ty.map(BlockPlace::of).unwrap_or_default().with_result(any);
        let place = place.loose(signature.is_loose);
        let source = self.block_arg(name, block, &place);
        if signature.block.is_none() {
            self.no_block(name, block);
        }
        source
    }
}
