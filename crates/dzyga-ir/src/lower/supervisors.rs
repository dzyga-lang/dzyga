//! `supervisor Root`: checks of its lines, `Root.spawn(...)` and the name of an actor from a `pool`.

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Arg, BlockArg, ClassKind, Expr, Supervised, Supervisor, TypePath};

use super::scopes::{Missing, Named, Scope, path_names, with_article};
use super::{Builder, Context, Item, split_bang};
use crate::root::{Line, Pool, Root};
use crate::{ClassId, Constant, FuncId, InstrKind, Ty, VarId};

const ROOT: &str = "Root";

pub const NOT_A_VALUE: &str = "`Root` is the supervisor of the program, not a value. It can only \
                               start an actor: `Root.spawn(Account, balance: 100)`";

const SPAWN: &str = "`Root.spawn` starts an actor, so its type goes first: `Root.spawn(Account, \
                     balance: 100)`";

/// `supervisor Root` of the program.
#[derive(Clone)]
pub struct Declared {
    root: Root,
    /// Whether it is in the file being run: then it starts its actors in its own place.
    in_main: bool,
    span: Span,
}

impl Context {
    pub fn collect_supervisor<'a>(
        &mut self,
        supervisor: &'a Supervisor,
        items: &mut Vec<Item<'a>>,
        next_id: &mut FuncId,
    ) {
        self.declare(Scope::FILE, ROOT, Named::Root, supervisor.name_span);
        let handlers = supervisor.handlers.iter();
        let handlers = handlers.map(|own| self.collect_error_code(&own.def, items, next_id));
        let handlers = handlers.collect();
        items.push(Item::Supervisor(supervisor, self.in_main, handlers));
    }

    /// The actors can be found only when all classes are known.
    pub fn find_supervised(&mut self, items: &[Item]) {
        for item in items {
            let Item::Supervisor(supervisor, in_main, handlers) = item else {
                continue;
            };
            let mut root = Root {
                restart: supervisor.restart.unwrap_or_default(),
                ..Root::default()
            };
            if let Some(limit) = supervisor.limit {
                root.limit = usize::try_from(limit.restarts).unwrap_or(usize::MAX);
                root.seconds = limit.seconds;
            }
            for line in &supervisor.lines {
                let Some(class) = self.supervised(line) else {
                    continue;
                };
                if root.line_of(class).is_some() {
                    let name = &self.classes[class].name;
                    let message = format!("`{name}` is already in `Root`, an actor has one line");
                    self.error(line.name.span, message);
                    continue;
                }
                let pool = line.size.map(|size| self.pool_place(class, size));
                root.lines.push(Line { class, pool });
            }
            for (own, func) in supervisor.handlers.iter().zip(handlers) {
                let Some(class) = self.actor(&own.actor, "`on_error` in `Root` is for an actor")
                else {
                    continue;
                };
                if root.handler(class).is_some() {
                    let name = &self.classes[class].name;
                    let message = format!("`{name}` already has its own `on_error`");
                    self.error(own.actor.span, message);
                    continue;
                }
                root.handlers.push((class, *func));
            }
            self.root = Some(Declared {
                root,
                in_main: *in_main,
                span: supervisor.name_span,
            });
        }
    }

    /// A repeated `supervisor` in the console keeps the actors of the pool.
    fn pool_place(&mut self, class: ClassId, size: usize) -> Pool {
        if let Some(old) = self.pool(class) {
            return Pool { size, ..old };
        }
        let place = self.constants.len();
        self.constants.push(Constant {
            name: self.classes[class].name.to_string(),
            // Its actors appear there when they start.
            span: None,
            func: None,
            ty: Ty::Never,
            is_shared: false,
        });
        Pool { place, size }
    }

    /// The actor in this line, if it fits.
    fn supervised(&mut self, line: &Supervised) -> Option<ClassId> {
        let id = self.actor(&line.name, "`Root` starts only actors")?;
        let Some(problem) = self.misfit(id, line.size.is_some()) else {
            return Some(id);
        };
        self.error(line.name.span, problem);
        None
    }

    /// The actor with this name. `rule` says why nothing else fits.
    fn actor(&mut self, written: &TypePath, rule: &str) -> Option<ClassId> {
        let path: Vec<&str> = written.path.iter().map(String::as_str).collect();
        let name = path.join("::");
        let what = match self.find_path(Scope::FILE, &path) {
            Ok(Named::Class(id)) if self.classes[id].is_actor() => return Some(id),
            Ok(Named::Class(id)) => with_article(self.classes[id].kind).into(),
            Ok(named) => self.with_article(named),
            Err(Missing::Error(_)) if path.len() == 1 => {
                self.error(written.span, format!("there is no actor `{name}`"));
                return None;
            }
            Err(Missing::Error(message)) => {
                self.error(written.span, message);
                return None;
            }
            Err(Missing::Told | Missing::Parent(_)) => return None,
        };
        self.error(written.span, format!("`{name}` is {what}, {rule}"));
        None
    }

    fn misfit(&self, id: ClassId, is_pool: bool) -> Option<String> {
        let class = &self.classes[id];
        let name = &class.name;
        if class.keyed.is_some() {
            return Some(class.only_by_key());
        }
        if !is_pool {
            return class.single.is_none().then(|| {
                format!(
                    "`child` is for a `single actor`: nobody could call `{name}` by its name. \
                     Declare it as `single actor`, or start it with `Root.spawn({name}, ...)`"
                )
            });
        }
        if class.single.is_some() {
            return Some(format!(
                "`{name}` is a `single actor`, there is only one. Write `child {name}`, or declare \
                 it as `actor`"
            ));
        }
        if let Some(field) = class.field_without_value() {
            return Some(format!(
                "field `{field}` of `{name}` needs a default value: `pool` starts the actors itself"
            ));
        }
        let method = class.first_class_method()?;
        Some(format!(
            "`{name}` in a `pool` cannot have `def self.{method}`: `{name}.{method}` calls a method \
             of one of its actors"
        ))
    }

    pub fn root(&self) -> Root {
        let declared = self.root.as_ref();
        declared.map_or_else(Root::default, |declared| declared.root.clone())
    }

    pub fn has_handlers(&self) -> bool {
        let root = self.root.as_ref();
        root.is_some_and(|declared| !declared.root.handlers.is_empty())
    }

    pub fn pool(&self, class: ClassId) -> Option<Pool> {
        self.root.as_ref()?.root.pool(class)
    }

    /// Whether the supervisor starts it and not the place where it is declared.
    pub fn is_child(&self, class: ClassId) -> bool {
        let root = self.root.as_ref();
        root.is_some_and(|declared| declared.root.line_of(class).is_some())
    }

    /// Whether the supervisor is in another file: then its actors start before the first command.
    pub fn has_root_outside(&self) -> bool {
        self.root.as_ref().is_some_and(|root| !root.in_main)
    }
}

impl Builder<'_> {
    /// Starts the actors of `Root` one by one. Nothing happens to those that have already started.
    pub fn start_root(&mut self) {
        let Some(declared) = self.cx.root.clone() else {
            return;
        };
        for line in declared.root.lines {
            let start = match line.pool {
                Some(_) => InstrKind::StartPool(line.class),
                None => InstrKind::Single(line.class),
            };
            self.emit(start, declared.span);
        }
    }

    /// The actor type if `named` is a `pool`.
    pub fn pool_of(&self, named: Option<Named>) -> Option<ClassId> {
        match named {
            Some(Named::Class(id)) => self.cx.pool(id).map(|_| id),
            _ => None,
        }
    }

    /// Whether `Mailer.name` is a call of a method of an actor that the language has started itself.
    pub fn calls_own_actor(&self, named: Option<Named>, name: &str) -> bool {
        if self.pool_of(named).is_some() {
            // `spawn` makes one more actor that is not in the pool.
            return !["new", "spawn"].contains(&name);
        }
        self.is_single(named) && !self.starts_single(named, name)
    }

    /// Whether this is `Root` of the language and not something that the program calls so.
    pub fn is_root(&self, receiver: &Expr) -> bool {
        let is_found =
            |path: &Vec<&str>| matches!(self.cx.find_path(self.scope, path), Ok(Named::Root));
        self.cx.is_builtin(self.scope, receiver, ROOT)
            || path_names(receiver).as_ref().is_some_and(is_found)
    }

    /// `Root.spawn(Account, balance: 100)`
    pub fn root_call(
        &mut self,
        written: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let (name, _) = split_bang(written);
        let problem = if name == "spawn" {
            match self.spawned(args, span) {
                Ok(id) => return self.spawn_under_root(id, written, &args[1..], block, span),
                Err(problem) => problem,
            }
        } else {
            Some((span, NOT_A_VALUE.into()))
        };
        if let Some((place, message)) = problem {
            self.cx.error(place, message);
        }
        // The type itself is not a value.
        let rest = if name == "spawn" { args.get(1..) } else { None };
        self.check_rest(name, rest.unwrap_or_default(), block);
        self.emit(InstrKind::Nil, span)
    }

    /// The actor type in the first argument. The error is `None` if it has been reported.
    fn spawned(&mut self, args: &[Arg], span: Span) -> Result<ClassId, Option<(Span, String)>> {
        let Some(first) = args.first() else {
            return Err(Some((span, SPAWN.into())));
        };
        let value = &first.value;
        let is_plain = first.name.is_none() && !first.is_splat() && self.is_type_name(value);
        if !is_plain {
            return Err(Some((value.span, SPAWN.into())));
        }
        let what = match self.receiver_type(value, "spawn") {
            Some(Named::Class(id)) => {
                let class = &self.cx.classes[id];
                if class.broken {
                    return Err(None);
                }
                if class.keyed.is_some() {
                    return Err(Some((value.span, class.only_by_key())));
                }
                match class.kind {
                    ClassKind::Actor if class.single.is_some() => "a `single actor`",
                    ClassKind::Actor => return Ok(id),
                    kind => with_article(kind),
                }
            }
            Some(named) => self.cx.with_article(named),
            None => return Err(Some((value.span, SPAWN.into()))),
        };
        let name = super::path(value);
        let message = format!("`{name}` is {what}, `Root.spawn` only starts an `actor`");
        Err(Some((value.span, message)))
    }

    fn spawn_under_root(
        &mut self,
        id: ClassId,
        written: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let class = self.cx.classes[id].clone();
        let values = self.new_args(&class, "Root.spawn", args);
        if let Some(block) = block {
            self.method_block("Root.spawn", Some(block));
            self.no_block("Root.spawn", block);
        }
        // Everything that can have its own `spawn` is already computed.
        self.f.under_root = true;
        self.make(id, &class, written, values, span)
    }
}
