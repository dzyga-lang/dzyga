//! Goes through every number in a function and in a description of a type. There is no `_` in the
//! matches on purpose: a new instruction must not be forgotten here.

use std::rc::Rc;

use dzyga_syntax::Span;

use crate::{
    BlockSource, Checked, Class, ClassId, ConstId, Enum, EnumId, FieldId, FuncId, Function,
    InstrKind, Known, MethodParam, ParamId, Params, SpreadCall, Ty, Wanted,
};

/// What to do with the numbers.
pub trait Ids {
    fn class(&mut self, id: &mut ClassId);
    fn variants(&mut self, id: &mut EnumId);
    fn constant(&mut self, id: &mut ConstId);
    /// A function that has a name.
    fn func(&mut self, id: &mut FuncId);
    /// The body of a language block or of a lambda.
    fn code(&mut self, id: &mut FuncId);
    /// `class` is not changed yet.
    fn field(&mut self, class: ClassId, id: &mut FieldId);
    fn param(&mut self, id: &mut ParamId);
    fn ty(&mut self, ty: &mut Ty);
    fn span(&mut self, span: &mut Span);
    fn file(&mut self, file: &mut usize);
}

fn params(ids: &mut dyn Ids, params: &mut Params) {
    if !params.is_empty() {
        let mut list = params.to_vec();
        list.iter_mut().for_each(|id| ids.param(id));
        *params = list.into();
    }
}

fn raises(ids: &mut dyn Ids, raises: &mut [Option<ClassId>]) {
    raises.iter_mut().flatten().for_each(|id| ids.class(id));
    raises.sort_unstable();
}

fn wanted(ids: &mut dyn Ids, wanted: &mut Option<Wanted>) {
    match wanted {
        Some(Wanted::Enum(id)) => ids.variants(id),
        Some(Wanted::Float) | None => {}
    }
}

fn method_params(ids: &mut dyn Ids, params: &mut [MethodParam]) {
    for param in params {
        wanted(ids, &mut param.wanted);
        ids.ty(&mut param.ty);
        if let Some(func) = &mut param.default {
            ids.func(func);
        }
    }
}

fn block(ids: &mut dyn Ids, block: &mut Option<BlockSource>) {
    match block {
        Some(BlockSource::Code(func)) => ids.code(func),
        Some(BlockSource::Value { .. } | BlockSource::Own { .. }) | None => {}
    }
}

fn known(ids: &mut dyn Ids, known: &mut Rc<Known>) {
    let mut new = Known::clone(known);
    if let Some(class) = &mut new.of {
        ids.class(class);
    }
    for (names, args) in new.class.iter_mut().chain(&mut new.forall) {
        params(ids, names);
        let mut list = args.to_vec();
        list.iter_mut().for_each(|ty| ids.ty(ty));
        *args = list.into();
    }
    *known = Rc::new(new);
}

pub fn function(ids: &mut dyn Ids, function: &mut Function) {
    // The other parts of a function have no numbers of the program.
    for class in function.class.iter_mut().chain(&mut function.wraps) {
        ids.class(class);
    }
    ids.file(&mut function.file);
    if let Some(place) = &mut function.place {
        ids.span(place);
    }
    for (_, want) in &mut function.wanted_params {
        match want {
            Wanted::Enum(id) => ids.variants(id),
            Wanted::Float => {}
        }
    }
    for ty in function.block.iter_mut().chain(&mut function.lambda) {
        ids.ty(ty);
    }
    raises(ids, &mut function.leaves);
    for (_, list) in &mut function.raises {
        raises(ids, list);
    }
    params(ids, &mut function.forall);
    for (_, given) in &mut function.given {
        known(ids, given);
    }
    for (_, ty) in &mut function.made {
        ids.ty(ty);
    }
    if let Some(outer) = &mut function.outer {
        ids.code(outer);
    }
    ids.ty(&mut function.result);
    for var in &mut function.vars {
        ids.ty(&mut var.ty);
    }
    for region in &mut function.regions {
        ids.span(&mut region.span);
        if let Some(catches) = &mut region.catches {
            let mut classes = catches.to_vec();
            classes.iter_mut().for_each(|class| ids.class(class));
            *catches = classes.into();
        }
    }
    for block in &mut function.blocks {
        for instr in &mut block.instrs {
            ids.span(&mut instr.span);
            self::instr(ids, &mut instr.kind);
        }
    }
}

fn instr(ids: &mut dyn Ids, kind: &mut InstrKind) {
    match kind {
        InstrKind::Place(read) => instr(ids, read),
        InstrKind::Cast { ty, .. } | InstrKind::Type(ty) => ids.ty(ty),
        InstrKind::ParseJson { ty, error, .. } => {
            ids.ty(ty);
            ids.class(error);
        }
        InstrKind::Rust { ty, error, .. } => {
            ids.ty(ty);
            if let Some(error) = error {
                ids.class(error);
            }
        }
        InstrKind::Gets { error } => ids.class(error),
        InstrKind::HasSlot { slot, .. }
        | InstrKind::Slot { slot, .. }
        | InstrKind::SetSlot { slot, .. }
        | InstrKind::Remember { slot, .. } => ids.func(&mut slot.func),
        InstrKind::Recall(recall) => ids.func(&mut recall.slot.func),
        InstrKind::Lambda { func, .. } => ids.code(func),
        InstrKind::Const(id) | InstrKind::SetConst(id, _) => ids.constant(id),
        InstrKind::Call { func, block: b, .. } => {
            ids.func(func);
            block(ids, b);
        }
        InstrKind::Method { block: b, .. } => block(ids, b),
        InstrKind::Spread(spread) => {
            match &mut spread.call {
                SpreadCall::Function { func, params, .. } => {
                    ids.func(func);
                    method_params(ids, params);
                }
                SpreadCall::Method { .. } | SpreadCall::Block { .. } | SpreadCall::Array => {}
            }
            block(ids, &mut spread.block);
        }
        InstrKind::Variant { of, .. } => ids.variants(of),
        InstrKind::IsClass { class, .. }
        | InstrKind::IsError { class, .. }
        | InstrKind::New(class)
        | InstrKind::Single(class)
        | InstrKind::Pool(class)
        | InstrKind::StartPool(class) => ids.class(class),
        InstrKind::Build { class, values, .. }
        | InstrKind::Spawn { class, values, .. }
        | InstrKind::Seed { class, values, .. } => {
            for (field, _) in values {
                ids.field(*class, field);
            }
            ids.class(class);
        }
        InstrKind::Field { class, field, .. }
        | InstrKind::ParentPlace { class, field, .. }
        | InstrKind::SetField { class, field, .. } => {
            ids.field(*class, field);
            ids.class(class);
        }
        InstrKind::Dbg { expr, .. } => ids.span(expr),
        InstrKind::Sequence(func) | InstrKind::RunExample(func) => ids.func(func),
        InstrKind::Stub {
            func, call, result, ..
        } => {
            ids.func(func);
            ids.class(call);
            ids.class(result);
        }
        InstrKind::Assert { compared, .. } => match compared {
            Checked::One | Checked::Sides(..) | Checked::Match | Checked::Subject(_) => {}
        },
        InstrKind::Nil
        | InstrKind::Bool(_)
        | InstrKind::Int(_)
        | InstrKind::Float(_)
        | InstrKind::Symbol(_)
        | InstrKind::Str(_)
        | InstrKind::Copy(_)
        | InstrKind::Move(_)
        | InstrKind::Outer(_)
        | InstrKind::Member { .. }
        | InstrKind::Snapshot(_)
        | InstrKind::Marks { .. }
        | InstrKind::OnlyMarks { .. }
        | InstrKind::Message(_)
        | InstrKind::SetOuter(..)
        | InstrKind::NewCell(_)
        | InstrKind::Load(_)
        | InstrKind::Store { .. }
        | InstrKind::Unary(..)
        | InstrKind::Binary { .. }
        | InstrKind::WithInt { .. }
        | InstrKind::Text(_)
        | InstrKind::Shown(_)
        | InstrKind::Plain(_)
        | InstrKind::Hash(_)
        | InstrKind::PlainHash(_)
        | InstrKind::Same(..)
        | InstrKind::Concat(_)
        | InstrKind::Bound(_)
        | InstrKind::Range { .. }
        | InstrKind::Array(_)
        | InstrKind::NewHash(_)
        | InstrKind::NewSet(_)
        | InstrKind::Join(_)
        | InstrKind::SetFrom(_)
        | InstrKind::Sum(_)
        | InstrKind::Tuple(_)
        | InstrKind::CheckTuple { .. }
        | InstrKind::CheckParts { .. }
        | InstrKind::Part { .. }
        | InstrKind::Rest { .. }
        | InstrKind::Index { .. }
        | InstrKind::SetIndex { .. }
        | InstrKind::Walk { .. }
        | InstrKind::Item { .. }
        | InstrKind::EndWalk
        | InstrKind::CallBlock { .. }
        | InstrKind::Splat(_)
        | InstrKind::Elements(_)
        | InstrKind::CheckWith(_)
        | InstrKind::IsLiteral { .. }
        | InstrKind::InRange { .. }
        | InstrKind::IsVariant { .. }
        | InstrKind::Data { .. }
        | InstrKind::NoBranch { .. }
        | InstrKind::Ready(_)
        | InstrKind::SetName { .. }
        | InstrKind::NotNil { .. }
        | InstrKind::Puts(_)
        | InstrKind::Raised(_)
        | InstrKind::Unexpected { .. }
        | InstrKind::Panic(_)
        | InstrKind::Wrong(..)
        | InstrKind::Broken(_)
        | InstrKind::Accept
        | InstrKind::Inline(_)
        | InstrKind::Object(_)
        | InstrKind::Old(_)
        | InstrKind::Quote { .. }
        | InstrKind::Exit(_)
        | InstrKind::Debugger { .. }
        | InstrKind::Log { .. }
        | InstrKind::Timer { .. }
        | InstrKind::Publish(_)
        | InstrKind::EnvVar(_)
        | InstrKind::Environment
        | InstrKind::ReadFile(_)
        | InstrKind::ToJson(_) => {}
    }
}

pub fn class(ids: &mut dyn Ids, class: &mut Class) {
    if let Some(single) = &mut class.single {
        ids.constant(&mut single.place);
        ids.span(&mut single.span);
    }
    let parents = class.parent.iter_mut().chain(&mut class.mixin);
    for id in parents.chain(&mut class.kin) {
        ids.class(id);
    }
    if let Some(extension) = &mut class.extension {
        match &mut extension.target {
            crate::Target::Class(id) => ids.class(id),
            crate::Target::Enum(id) => ids.variants(id),
            crate::Target::Builtin(_) => {}
        }
        ids.ty(&mut extension.ty);
        params(ids, &mut extension.params);
        for file in &mut extension.files {
            ids.file(file);
        }
        extension.files.sort_unstable();
    }
    if let Some(items) = &mut class.items {
        ids.ty(items);
    }
    if let Some(include) = &mut class.include {
        ids.span(include);
    }
    params(ids, &mut class.params);
    for field in &mut class.fields {
        ids.class(&mut field.owner);
        wanted(ids, &mut field.wanted);
        ids.ty(&mut field.ty);
        ids.span(&mut field.written.1);
        for func in field.lazy.iter_mut().chain(&mut field.default) {
            ids.func(func);
        }
    }
    for method in &mut class.methods {
        ids.class(&mut method.owner);
        ids.func(&mut method.func);
        method_params(ids, &mut method.params);
        ids.ty(&mut method.result);
        params(ids, &mut method.forall);
    }
    for func in &mut class.invariants {
        ids.func(func);
    }
    for mark in &mut class.marks {
        ids.func(&mut mark.method);
        ids.func(&mut mark.func);
        ids.ty(&mut mark.ty);
        for span in &mut mark.written {
            ids.span(span);
        }
    }
    for method in &mut class.class_methods {
        ids.class(&mut method.owner);
    }
}

pub fn variants(ids: &mut dyn Ids, of: &mut Enum) {
    params(ids, &mut of.params);
    for variant in &mut of.variants {
        for ty in &mut variant.types {
            ids.ty(ty);
        }
        for (_, span) in &mut variant.written {
            ids.span(span);
        }
    }
}
