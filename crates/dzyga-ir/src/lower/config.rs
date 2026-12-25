//! `config App ... end`, `ENV["NAME"]` and `Dzyga.env`. A `config` is a constant with the only
//! object of a hidden class. Nothing here computes its values: they are gathered at the start.

use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Arg, BlockArg, Config, Expr, ExprKind, Field, StrPiece};

use super::scopes::{Missing, Named, Scope, ScopeId};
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
            self.check_on(text);
            let fields = text.class.fields.iter().enumerate();
            let settings = fields.map(|(id, field)| {
                let ty = self.classes[config.class].field_types()[id];
                self.setting(text, field, ty)
            });
            crate::Config {
                constant: config.constant,
                class: config.class,
                settings: settings.collect(),
            }
        });
        configs.collect()
    }

    fn setting(&mut self, config: &Config, field: &Field, ty: Ty) -> Setting {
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
            self.error(field.ty.span, TYPES);
        } else if field.secret.is_some() && !matches!(base, Ty::Text | Ty::Unknown) {
            let message = "a secret can only be `String` or `String?`: the log looks for its text \
                           to hide it";
            self.error(field.ty.span, message);
        }
        let mut value = |value: &Expr| {
            if is_known {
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
        for block in &config.on {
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
            place: Span {
                start: field.span.start,
                end: field.span.start + field.name.len(),
            },
            ty,
            is_secret: field.secret.is_some(),
            env: field.env.as_ref().map(|env| env.name.as_str().into()),
            on,
            value: written,
        }
    }

    /// Names of environments and fields in all `on`.
    fn check_on(&mut self, config: &Config) {
        // A field and an environment where it already has a value.
        let mut known: Vec<(&str, &str)> = Vec::new();
        for block in &config.on {
            for (i, (name, span)) in block.names.iter().enumerate() {
                if !self.environments.contains(name) {
                    let list = self.environments.iter().map(|name| format!("`:{name}`"));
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
                let Some(field) = config.class.fields.iter().find(|f| f.name == *name) else {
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
                        self.told_setting(value.span, "the number does not fit in `Int`".into());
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
                        self.told_setting(value.span, message);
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
        self.told_setting(value.span, message);
        None
    }

    /// The class of the settings can have told about this value already.
    fn told_setting(&mut self, span: Span, message: String) {
        let mut errors = self.errors.iter().chain(&self.type_errors);
        if !errors.any(|error| error.span == span) {
            self.error(span, message);
        }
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
        matches!(&expr.kind, ExprKind::Const(found) if found == name)
            && matches!(
                self.cx.find_path(self.scope, &[name]),
                Err(Missing::Error(_))
            )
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
