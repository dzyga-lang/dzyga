//! `stub Http.get(url : String) : String`. The body becomes a function like a lambda: it sees the
//! variables of the test in cells. When the instruction runs, calls of the real function start to
//! run this one. What the program sees of the calls are two ordinary classes from the parser.

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Def, GroupItemKind, Hook, Param, Stub, StubTypes};

use super::classes::BUILTIN_TYPES;
use super::kernel::KERNEL;
use super::raises::Fault;
use super::scopes::{Missing, Named, Scope};
use super::{Builder, Context, Item, Local, LocalKind, Signature, borrows};
use crate::names::similar;
use crate::types::Wants;
use crate::{Borrow, End, FuncId, InstrKind, Kept, Ty, VarId};
use std::rc::Rc;

/// They look like modules, but their functions are built into the language.
const BUILTIN_MODULES: &[&str] = &["Log", "Events", "JSON", "File", KERNEL];

impl Context {
    pub fn collect_stubs<'a>(
        &mut self,
        stubs: &'a [StubTypes],
        items: &mut Vec<Item<'a>>,
        next_id: &mut FuncId,
    ) {
        for types in stubs {
            let [call, result] = [&types.call, &types.result].map(|class| {
                let id = self.classes.len();
                let scope = self.scopes.len();
                items.push(Item::Class(id, class));
                let name: Rc<str> = class.name.as_str().into();
                let inner = Scope::new(Some(Scope::FILE), Some(id), Rc::clone(&name));
                self.scopes.push(Rc::new(inner));
                self.collect_class(class, name, scope, next_id);
                (id, scope)
            });
            // Only the class with `calls` sees the name of the other one.
            let place = types.call.name_span;
            let named = Named::Class(call.0);
            self.declare(result.1, &types.call.name, named, place);
            self.stubs.insert(place.start, (call.0, result.0));
        }
    }

    /// The ones in `before`, `around` or a test, but not inside a group.
    pub fn collect_item_stubs<'a>(
        &mut self,
        item: &'a GroupItemKind,
        items: &mut Vec<Item<'a>>,
        next_id: &mut FuncId,
    ) {
        match item {
            GroupItemKind::Before(Hook { stubs, .. })
            | GroupItemKind::After(Hook { stubs, .. })
            | GroupItemKind::Around(Hook { stubs, .. }) => {
                self.collect_stubs(stubs, items, next_id);
            }
            GroupItemKind::Test(test) => self.collect_stubs(&test.stubs, items, next_id),
            GroupItemKind::Group(_) | GroupItemKind::Should(_) | GroupItemKind::Behaves(_) => {}
        }
    }

    /// `get(url : String) : String raises Timeout`: what has to be written after `stub Http.`.
    fn show_stubbed(&self, name: &str, known: &Signature) -> String {
        let of = |ty: Ty| {
            if ty.is_known() {
                format!(" : {}", self.type_name(ty))
            } else {
                String::new()
            }
        };
        let mut params: Vec<String> = Vec::new();
        for param in &known.params {
            let mark = if param.rest { "*" } else { "" };
            let ty = match (of(param.ty), param.borrow) {
                (ty, None) => ty,
                (ty, Some(Borrow::Read)) => ty.replacen(" : ", " : borrow ", 1),
                (ty, Some(Borrow::Mut)) => ty.replacen(" : ", " : borrow mut ", 1),
            };
            params.push(format!("{mark}{}{ty}", param.name));
        }
        if let Some(block) = &known.block {
            let ty = block.as_ref().map(|ty| of(self.types.function_of(ty)));
            let name = known.block_name.as_deref().unwrap_or("block");
            params.push(format!("&{name}{}", ty.unwrap_or_default()));
        }
        let mut text = name.to_string();
        if !params.is_empty() {
            text += &format!("({})", params.join(", "));
        }
        match known.gives {
            Ty::Nil => {}
            ty @ Ty::Function(_) => text += &format!(" : ({})", self.type_name(ty)),
            ty => text += &of(ty),
        }
        let faults = self.known_faults(known.id);
        let raises = self.fault_names(&faults).replace('`', "");
        if !raises.is_empty() {
            text += &format!(" raises {raises}");
        }
        text
    }
}

impl Builder<'_> {
    pub fn stub(&mut self, stub: &Stub, span: Span) -> VarId {
        let known = self.stubbed(stub);
        if let Some(known) = &known {
            self.check_stub(stub, known);
        }
        let lambda = self.stub_code(stub, span);
        let (call, result) = self.cx.stubs[&stub.def.name_span.start];
        let kind = InstrKind::Stub {
            // Without the real function there is an error, and nothing will run.
            func: known.map_or(0, |known| known.id),
            code: lambda,
            call,
            result,
        };
        self.emit_typed(kind, Ty::Class(result), span)
    }

    /// The real function. Tells what is wrong if it cannot be replaced.
    fn stubbed(&mut self, stub: &Stub) -> Option<Rc<Signature>> {
        let (name, span) = (stub.def.name.as_str(), stub.def.name_span);
        let owner = stub.path.join("::");
        let path: Vec<&str> = stub.path.iter().map(String::as_str).collect();
        let problem = match self.cx.find_path(self.scope, &path) {
            Ok(Named::Module(scope)) => {
                let module = &self.cx.scopes[scope];
                match module.functions.get(name) {
                    Some(signature) => match self.closed_function(&module.name, name, signature) {
                        Some(message) => message,
                        None => return self.plain(signature.clone(), span),
                    },
                    None => {
                        let known = module.functions.keys();
                        let known = similar(name, known);
                        let known = known.map(|known| format!(", maybe you meant `{known}`"));
                        let near = Named::Module(scope);
                        let advice = known.or_else(|| {
                            let from = self.scope;
                            self.cx.function_from_top(from, near, &path, name)
                        });
                        let advice = advice.unwrap_or_default();
                        format!("module `{}` has no function `{name}`{advice}", module.name)
                    }
                }
            }
            Ok(Named::Class(id)) => {
                let class = self.cx.classes[id].clone();
                match class.stubbed_method(name) {
                    _ if name == "new" => format!(
                        "`{owner}.new` cannot be replaced, `stub` is only for functions of modules \
                         and `def self.`"
                    ),
                    Some((signature, false, from))
                        if let Some(message) = {
                            let owner = &self.cx.classes[from].name;
                            self.closed_function(owner, name, &signature)
                        } =>
                    {
                        message
                    }
                    Some((_, true, _)) => format!(
                        "`{name}` is a `private` method of {}, `stub` cannot replace it",
                        class.title()
                    ),
                    Some((_, _, from)) if from != id => {
                        let from = &self.cx.classes[from];
                        format!(
                            "`{name}` is written in {}, replace it there: `stub {}.{name}`",
                            from.title(),
                            from.name
                        )
                    }
                    Some((signature, ..)) if !class.params.is_empty() => {
                        let _ = signature;
                        "not supported yet: `stub` of a method of a type with parameters".into()
                    }
                    Some((signature, ..)) => return self.plain(signature, span),
                    None if class.knows_on_object(name) => {
                        "not supported yet: `stub` of an object method".into()
                    }
                    None => {
                        let advice = {
                            let near = Named::Class(id);
                            self.cx.function_from_top(self.scope, near, &path, name)
                        };
                        let advice = advice.unwrap_or_default();
                        format!("{} has no method `self.{name}`{advice}", class.title())
                    }
                }
            }
            Ok(Named::Enum(_)) => format!("`{owner}` is an `enum`, it has no functions to replace"),
            Ok(Named::Const(_)) => {
                format!("`{owner}` is a constant, it has no functions to replace")
            }
            Ok(Named::Table(_)) => {
                format!("`{owner}` is a shared table, it has no functions to replace")
            }
            Ok(Named::TypeName(id)) => self.cx.not_a_name(id),
            Ok(Named::Root) => {
                format!("`{owner}` is a supervisor, it has no functions to replace")
            }
            Err(_)
                if path.len() == 1
                    && (BUILTIN_MODULES.contains(&path[0]) || BUILTIN_TYPES.contains(&path[0])) =>
            {
                format!(
                    "`{owner}.{name}` is built into the language, `stub` only replaces functions of \
                     the program"
                )
            }
            Err(Missing::Error(message)) => {
                self.cx.error(stub.path_span, message);
                return None;
            }
            Err(Missing::Told | Missing::Parent(_)) => return None,
        };
        self.cx.error(span, problem);
        None
    }

    fn plain(&mut self, signature: Rc<Signature>, span: Span) -> Option<Rc<Signature>> {
        if signature.forall.is_empty() {
            return Some(signature);
        }
        self.cx
            .unsupported(span, "`stub` of a function with `forall`");
        None
    }

    fn check_stub(&mut self, stub: &Stub, known: &Signature) {
        let def = &stub.def;
        let name = &def.name;
        let title = format!("{}.{name}", stub.path.join("::"));
        let need = self.cx.show_stubbed(name, known);
        let need = format!("the same as in the real `{title}`: `{need}`");

        let params: Vec<&Param> = def.params.iter().filter(|param| !param.block).collect();
        let block = def.params.iter().find(|param| param.block);
        let same_shape = params.len() == known.params.len()
            && block.map(|block| &*block.name) == known.block_name.as_deref()
            && params
                .iter()
                .zip(&known.params)
                .all(|(a, b)| a.name == b.name && a.rest == b.rest);
        if !same_shape {
            let message = format!("parameters of `stub` must be {need}");
            self.cx.error(def.name_span, message);
            return;
        }
        let place = |param: &Param| param.ty.as_ref().map_or(param.span, |ty| ty.span);
        for (param, known) in params.iter().zip(&known.params) {
            let ty = self.cx.param_type(self.scope, param);
            if param.borrow != known.borrow || !self.cx.same(ty, known.ty) {
                let message = format!("the type of parameter `{}` must be {need}", param.name);
                self.cx.error(place(param), message);
            }
        }
        if let (Some(param), Some(Some(known))) = (block, &known.block) {
            let ty = self.cx.block_type(self.scope, param.ty.as_ref());
            let same = ty.is_none_or(|ty| {
                let types = &self.cx.types;
                self.cx
                    .same(types.function_of(&ty), types.function_of(known))
            });
            if !same {
                let message = format!("the type of the block must be {need}");
                self.cx.error(place(param), message);
            }
        }
        if !self
            .cx
            .same(self.cx.result_type(self.scope, def), known.gives)
        {
            let place = def.result.as_ref().map_or(def.name_span, |ty| ty.span);
            let message = format!("the result type of `stub` must be {need}");
            self.cx.error(place, message);
        }
        let may = self.cx.known_faults(known.id);
        if may
            .iter()
            .any(|fault| matches!(fault, Fault::Any | Fault::Unknown))
        {
            return;
        }
        let faults = self.cx.declared(self.scope, &def.raises);
        for (fault, ty) in faults.into_iter().zip(&def.raises) {
            if fault.is_sure() && !self.cx.allows(&may, fault) {
                let error = self.cx.fault_names(&[fault]);
                let message = format!("`stub` cannot raise {error}, its errors must be {need}");
                self.type_error(ty.span, message);
            }
        }
    }

    /// The body as a function. The result is a lambda with its cells.
    fn stub_code(&mut self, stub: &Stub, span: Span) -> VarId {
        let def: &Def = &stub.def;
        let params: Vec<&Param> = def.params.iter().filter(|param| !param.block).collect();
        let block = def.params.iter().find(|param| param.block);
        let result = self.cx.result_type(self.scope, def);
        let wants = if def.result.is_some() {
            Wants::Type(result)
        } else {
            Wants::Nothing
        };
        let own: Vec<&str> = def.params.iter().map(|param| param.name.as_str()).collect();
        let opened = self.open_lambda(&def.body, &own, wants, span);
        let typed = self.typed(params.iter().copied());
        let types: Vec<Ty> = typed.iter().map(|(_, ty, _)| *ty).collect();
        self.params(typed.into_iter());
        let block_type = block.and_then(|param| self.cx.block_type(self.scope, param.ty.as_ref()));
        if let Some(param) = block {
            let kind = LocalKind::Block {
                ty: block_type.clone(),
                in_lambda: false,
            };
            let name = param.name.clone();
            self.f.locals.push(Local { name, kind });
        }
        // The class of a call has the same types, so they are already checked.
        let before = self.cx.before();
        self.check_signature(def);
        self.cx.check_raises(self.scope, &def.raises);
        self.cx.forget_repeated(before);

        let end = def.body.last().map_or(def.name_span, |last| last.span);
        let value = if def.result.is_some() {
            let value = self.tail(&def.body, result, end);
            self.gives(0, value, def.body.last(), end);
            value
        } else {
            for statement in &def.body {
                self.statement(statement);
            }
            self.emit(InstrKind::Nil, end)
        };
        self.end(End::Return(value));
        self.check_declared(def);
        let title = format!("{}.{}", stub.path.join("::"), def.name);
        let (func, cells, mut function) = self.close_lambda(opened, title, params.len(), span);
        let first = cells.len();
        function.borrows = borrows(&params, first);
        let rest = params.iter().position(|param| param.rest);
        function.rest = rest.map(|rest| first + rest);
        function.block_params = block_type.as_ref().map(|ty| ty.params.len());
        function.block = block_type.map(|ty| self.cx.types.function_of(&ty));
        function.result = result;
        if def.result.is_none() {
            function.kept = Kept::Never;
        }
        self.cx.put_block(func, function);
        let ty = self.cx.types.function(types, result, Vec::new());
        self.emit_typed(InstrKind::Lambda { func, cells }, ty, span)
    }
}
