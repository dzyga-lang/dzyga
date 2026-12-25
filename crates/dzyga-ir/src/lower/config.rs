//! `config App ... end`, `ENV["NAME"]` and `Dzyga.env`. A `config` is a constant with the only
//! object of a hidden class. Nothing here computes its values: they are gathered at the start.

use std::rc::Rc;

use dzyga_syntax::ast::{
    Arg, BlockArg, Class, ClassKind, Config, Expr, ExprKind, Field, On, StrPiece,
};
use dzyga_syntax::{Span, not_literal};

use super::classes::show_type;
use super::scopes::{Named, Scope, ScopeId};
use super::{Builder, Context, Item, split_bang};
use crate::{ClassId, ConstId, Constant, FuncId, InstrKind, OnSetting, Setting, SettingValue, Ty};

pub const ENV: &str = "ENV";
pub const DZYGA: &str = "Dzyga";

pub const ENV_NOT_A_VALUE: &str =
    "`ENV` is not a value, read one variable: `ENV[\"HOME\"]`, it is `nil` if there is none";
pub const DZYGA_NOT_A_VALUE: &str =
    "`Dzyga` is not a value, it only has the environment of the program: `Dzyga.env`";
pub const NOT_IN_MACRO: &str = "it is not known in a macro: its code runs before the program";
const TYPES: &str = "a setting can only be `String`, `Int`, `Float`, `Bool`, an `enum` without data or \
                     one of them with `?`";

/// A `config` of the program.
#[derive(Clone)]
pub struct ConfigInfo {
    pub constant: ConstId,
    class: ClassId,
    text: Rc<Config>,
}

impl Context {
    pub fn collect_config<'a>(
        &mut self,
        outer: ScopeId,
        config: &'a Config,
        items: &mut Vec<Item<'a>>,
        next_id: &mut FuncId,
    ) {
        let text = &config.class;
        self.check_type_name(&text.name, text.name_span, "the `config`");
        let class = self.classes.len();
        let scope = self.scopes.len();
        let name: Rc<str> = self.scopes[outer].full_name(&text.name).into();
        items.push(Item::Class(class, text));
        let inner = Scope::new(Some(outer), Some(class), name.clone());
        self.scopes.push(Rc::new(inner));
        self.collect_class(text, name.clone(), scope, next_id);
        self.class_mut(class).is_config = true;
        let constant = self.constants.len();
        self.constants.push(Constant {
            is_shared: false,
            name: name.to_string(),
            span: None,
            func: None,
            ty: Ty::Class(class),
        });
        self.configs.push(ConfigInfo {
            constant,
            class,
            text: Rc::new(config.clone()),
        });
        self.declare(outer, &text.name, Named::Const(constant), text.name_span);
    }

    pub fn is_config(&self, id: ConstId) -> bool {
        self.configs.iter().any(|config| config.constant == id)
    }

    /// Checks all `config`s when the types of their fields are known.
    pub fn lower_configs(&mut self) -> Vec<crate::Config> {
        let configs = self.configs.clone();
        let configs = configs.iter().map(|config| {
            let text = &config.text;
            let fields = self.setting_fields(config);
            self.check_on(text, &fields);
            let tys = self.classes[config.class].field_types();
            let settings = fields.iter().zip(tys);
            let settings = settings.map(|(field, ty)| self.setting(text, field, ty));
            crate::Config {
                constant: config.constant,
                class: config.class,
                settings: settings.collect(),
            }
        });
        configs.collect()
    }

    /// Fields of the class in order, each one as it is written in the closest place.
    fn setting_fields(&mut self, config: &ConfigInfo) -> Vec<Field> {
        let own = &config.text.class.fields;
        let next = |id: &ClassId| self.classes[*id].parent;
        let line = std::iter::successors(self.classes[config.class].parent, next);
        let links = line.filter_map(|id| self.classes[id].link.clone());
        let mixins: Vec<_> = links
            .map(|link| (self.mixins[&link.mixin].clone(), link))
            .collect();
        let mut fields = Vec::new();
        for name in self.classes[config.class].field_names() {
            let is_it = |field: &&Field| *field.name == *name;
            let written = own.iter().find(is_it);
            let mut mixed = mixins.iter();
            let mixed = mixed.find_map(|(text, link)| {
                let field = text.fields.iter().find(is_it)?;
                Some((field, link))
            });
            if let (Some(written), Some((mixed, _))) = (written, mixed)
                && written.secret.is_some() != mixed.secret.is_some()
            {
                let word = if mixed.secret.is_some() {
                    "is"
                } else {
                    "is not"
                };
                let message =
                    format!("`{name}` {word} `secret` in the mixin, so here it must be the same");
                self.error(name_of(written), message);
            }
            if let (None, Some((field, link))) = (written, mixed)
                && field.default.is_none()
                && field.env.is_none()
            {
                let mixin = &self.classes[link.mixin].name;
                let ty = show_type(&field.ty);
                let message = format!(
                    "field `{name}` of mixin `{mixin}` has no value, give it one here: `{name} : \
                     {ty} = ...`"
                );
                self.error(link.place, message);
            }
            let field = written.or(mixed.map(|(field, _)| field));
            fields.push(field.expect("the field is written somewhere").clone());
        }
        fields
    }

    /// Where mixins with settings are included and what is in the mixins of a `config`.
    pub fn check_setting_mixins(&mut self, first_new: usize) {
        for id in first_new..self.classes.len() {
            let class = self.classes[id].clone();
            let Some(link) = &class.link else {
                // The types of settings are checked even if nobody includes the mixin.
                if class.kind == ClassKind::Mixin {
                    self.check_settings_of(id);
                }
                continue;
            };
            let host = &self.classes[link.host];
            if host.kind == ClassKind::Mixin {
                continue;
            }
            let (text, title) = (&self.mixins[&link.mixin], self.classes[link.mixin].title());
            let message = if host.is_config {
                let is_plain = |field: &Field| field.mark.is_none() && !field.lazy;
                let is_right = self.classes[link.mixin].library.is_none()
                    && text.methods.is_empty()
                    && text.items.is_empty()
                    && text.lets.is_empty()
                    && text.invariants.is_empty()
                    && text.fields.iter().all(is_plain);
                (!is_right).then(|| {
                    format!(
                        "{title} cannot be included in a `config`: such a mixin can only have \
                         fields, without `private`, `writable` and `lazy`"
                    )
                })
            } else {
                has_settings(text).then(|| {
                    format!(
                        "{title} has `env(...)` or `secret`, so it can only be included in a \
                         `config` or in another mixin"
                    )
                })
            };
            if let Some(message) = message {
                self.tell_setting(link.place, message);
            }
        }
    }

    fn check_settings_of(&mut self, mixin: ClassId) {
        let Some(text) = self.mixins.get(&mixin).cloned() else {
            return;
        };
        if !has_settings(&text) {
            return;
        }
        let names = self.classes[mixin].field_names();
        let tys = self.classes[mixin].field_types();
        for field in text.fields.iter().filter(|field| is_setting(field)) {
            if let Some(at) = names.iter().position(|name| **name == *field.name) {
                self.setting_of(&[], "", field, tys[at]);
            }
        }
    }

    fn setting(&mut self, config: &Config, field: &Field, ty: Ty) -> Setting {
        self.setting_of(&config.on, &config.prefix, field, ty)
    }

    fn setting_of(&mut self, blocks: &[On], prefix: &str, field: &Field, ty: Ty) -> Setting {
        let base = self.without_nil(ty);
        let is_known = match base {
            Ty::Text | Ty::Int | Ty::Float | Ty::Bool => true,
            Ty::Enum(id) => {
                let about = &self.enums[id].about;
                about.variants.iter().all(|variant| variant.data.is_empty())
            }
            // Somebody has already told about it.
            Ty::Unknown => true,
            _ => false,
        };
        if !is_known {
            self.tell_setting(field.ty.span, TYPES.into());
        } else if field.secret.is_some() && !matches!(base, Ty::Text | Ty::Unknown) {
            let message = "a secret can only be `String` or `String?`: the log looks for its text \
                           to hide it";
            self.tell_setting(field.ty.span, message.into());
        }
        // With another type than in the mixin, which is already told, the value does not matter.
        let is_told = self.errors.iter().any(|error| error.span == field.span);
        let mut value = |value: &Expr| {
            if is_known && !is_told {
                self.setting_value(value, ty)
            } else {
                None
            }
        };
        let written = match &field.env {
            Some(env) => env.default.as_ref(),
            None => field.default.as_ref(),
        };
        let written = written.and_then(&mut value);
        let mut on = Vec::new();
        for block in blocks {
            for one in block.values.iter().filter(|one| one.name == field.name) {
                let Some(value) = value(&one.value) else {
                    continue;
                };
                on.extend(block.names.iter().map(|(name, _)| OnSetting {
                    environment: name.clone(),
                    value: value.clone(),
                }));
            }
        }
        Setting {
            name: field.name.as_str().into(),
            place: name_of(field),
            ty,
            is_secret: field.secret.is_some(),
            env: field
                .env
                .as_ref()
                .map(|env| format!("{prefix}{}", env.name).into()),
            on,
            value: written,
        }
    }

    /// Names of environments and fields in all `on`.
    fn check_on(&mut self, config: &Config, fields: &[Field]) {
        // A field and an environment where it already has a value.
        let mut known: Vec<(&str, &str)> = Vec::new();
        let environments = match self.spin_at(config.class.name_span) {
            Some(spin) => self.spins[spin].environments.clone(),
            None => self.environments.clone(),
        };
        for block in &config.on {
            for (i, (name, span)) in block.names.iter().enumerate() {
                if !environments.contains(name) {
                    let list = environments.iter().map(|name| format!("`:{name}`"));
                    let list = list.collect::<Vec<_>>().join(", ");
                    let message = format!(
                        "there is no environment `:{name}`, there are {list}. The list is in \
                         `Spinfile` after `environments`"
                    );
                    self.error(*span, message);
                }
                if block.names[..i].iter().any(|(known, _)| known == name) {
                    self.error(
                        *span,
                        format!("environment `:{name}` is already in this `on`"),
                    );
                }
            }
            for value in &block.values {
                let name = &value.name;
                let span = value.name_span;
                let Some(field) = fields.iter().find(|f| f.name == *name) else {
                    let title = &config.class.name;
                    self.error(span, format!("`config {title}` has no field `{name}`"));
                    continue;
                };
                if field.secret.is_some() {
                    let message = format!(
                        "`{name}` is a secret: it is not written in the code, it only comes from a \
                         variable"
                    );
                    self.error(span, message);
                    continue;
                }
                let first = known.len();
                for (environment, _) in &block.names {
                    let one = (name.as_str(), environment.as_str());
                    if known[..first].contains(&one) {
                        let message = format!("`{name}` already has a value for `:{environment}`");
                        self.error(span, message);
                        break;
                    }
                    known.push(one);
                }
            }
        }
    }

    /// The value of a literal for a place of this type. Tells if it does not fit.
    fn setting_value(&mut self, value: &Expr, ty: Ty) -> Option<SettingValue> {
        let base = self.without_nil(ty);
        if base == Ty::Unknown {
            return None;
        }
        if let Some(message) = not_literal(value) {
            self.tell_setting(value.span, message.into());
            return None;
        }
        let (negative, literal) = match &value.kind {
            ExprKind::Unary { value, .. } => (true, &value.kind),
            kind => (false, kind),
        };
        let found = match (literal, base) {
            (ExprKind::Nil, _) if base != ty => return Some(SettingValue::Nil),
            (ExprKind::Nil, _) => "nil",
            (ExprKind::Bool(value), Ty::Bool) => return Some(SettingValue::Bool(*value)),
            (ExprKind::Bool(_), _) => "Bool",
            (ExprKind::Int(number), Ty::Int | Ty::Float) => {
                let wide = i128::from(*number);
                let number = i64::try_from(if negative { -wide } else { wide });
                return match number {
                    Ok(number) if base == Ty::Int => Some(SettingValue::Int(number)),
                    Ok(number) => Some(SettingValue::Float(number as f64)),
                    Err(_) => {
                        self.tell_setting(value.span, "the number does not fit in `Int`".into());
                        None
                    }
                };
            }
            (ExprKind::Int(_), _) => "Int",
            (ExprKind::Float(number), Ty::Float) => {
                let number = if negative { -number } else { *number };
                return Some(SettingValue::Float(number));
            }
            (ExprKind::Float(_), _) => "Float",
            (ExprKind::Symbol(name), Ty::Enum(id)) => {
                return match self.enums[id].about.by_symbol(name) {
                    Ok(variant) => Some(SettingValue::Variant(variant)),
                    Err(message) => {
                        self.tell_setting(value.span, message);
                        None
                    }
                };
            }
            (ExprKind::Symbol(_), _) => "Symbol",
            (ExprKind::Str(pieces), Ty::Text) => {
                let text = pieces.iter().map(|piece| match piece {
                    StrPiece::Text(text) => text.as_str(),
                    StrPiece::Value(_) => "",
                });
                return Some(SettingValue::Text(text.collect::<String>().into()));
            }
            _ => "String",
        };
        let message = format!("expected `{}`, found `{found}`", self.type_name(ty));
        self.tell_setting(value.span, message);
        None
    }

    /// The class of the settings can have told about this value already.
    fn tell_setting(&mut self, span: Span, message: String) {
        let mut errors = self.errors.iter().chain(&self.type_errors);
        if !errors.any(|error| error.span == span) {
            self.error(span, message);
        }
    }
}

fn is_setting(field: &Field) -> bool {
    field.env.is_some() || field.secret.is_some()
}

fn has_settings(mixin: &Class) -> bool {
    mixin.fields.iter().any(is_setting)
}

fn name_of(field: &Field) -> Span {
    Span {
        start: field.span.start,
        end: field.span.start + field.name.len(),
    }
}

impl Builder<'_> {
    /// A read of a constant.
    pub fn read_constant(&mut self, id: ConstId, span: Span) -> InstrKind {
        if self.cx.is_config(id) {
            let name = self.cx.constants[id].name.clone();
            self.not_in_constant(&name, span);
        }
        InstrKind::Const(id)
    }

    fn not_in_constant(&mut self, name: &str, span: Span) {
        if self.cx.in_constant {
            let message = format!(
                "a constant is computed when the program is built, and `{name}` is known only when \
                 it starts. Read it in a `def`"
            );
            self.cx.error(span, message);
        }
    }

    fn is_builtin_name(&self, expr: &Expr, name: &str) -> bool {
        self.cx.is_builtin(self.scope, expr, name)
    }

    /// Whether this is the built-in `ENV`.
    pub fn is_env(&self, target: &Expr) -> bool {
        !self.cx.in_macro && self.is_builtin_name(target, ENV)
    }

    /// `ENV["HOME"]`
    pub fn env(&mut self, target: &Expr, args: &[Expr]) -> InstrKind {
        self.not_in_constant(ENV, target.span);
        let [name] = args else {
            for arg in args {
                self.value(arg);
            }
            let span = args.last().map_or(target.span, |arg| arg.span);
            self.cx
                .error(span, "`ENV` takes one name of a variable: `ENV[\"HOME\"]`");
            return InstrKind::Nil;
        };
        let name = self.value_as(name, Ty::Text);
        InstrKind::EnvVar(name)
    }

    /// `ENV["HOME"] = value`
    pub fn assign_env(&mut self, args: &[Expr], value: &Expr, span: Span) {
        for arg in args {
            self.value(arg);
        }
        self.value(value);
        let message =
            "`ENV` is only for reading, the program cannot change variables of the system";
        self.cx.error(span, message);
    }

    /// Whether this is the built-in `Dzyga`.
    pub fn is_dzyga(&self, receiver: &Expr) -> bool {
        !self.cx.in_macro && self.is_builtin_name(receiver, DZYGA)
    }

    /// `Dzyga.env`
    pub fn dzyga(
        &mut self,
        receiver: &Expr,
        written: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> crate::VarId {
        self.not_in_constant(DZYGA, receiver.span);
        if written == "env" && args.is_empty() && block.is_none() {
            return self.emit(InstrKind::Environment, span);
        }
        let (name, _) = split_bang(written);
        self.check_rest(name, args, block);
        let message = "`Dzyga` only has the environment of the program: `Dzyga.env`";
        self.cx.error(span, message);
        self.emit(InstrKind::Nil, span)
    }
}
