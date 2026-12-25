//! Where the program runs: its environment, variables and the values of every `config`. They are
//! gathered before the first command.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::OsString;
use std::rc::Rc;

use dzyga_ir::{ConstId, Program, Setting, SettingValue, Ty, type_name};
use dzyga_runtime::strings;
use dzyga_syntax::Error;

use crate::rust::RustCrates;
use crate::value::{Object, Value, Variant, quoted};

/// What is shown instead of a secret.
pub const HIDDEN: &str = "[hidden]";
/// In these environments a person reads the log.
const WITH_TEXT_LOG: [&str; 2] = ["development", "test"];

/// The environment and the variables that the program sees.
#[derive(Clone, Debug)]
pub struct System {
    pub environment: String,
    /// `None` if the value is not UTF-8.
    vars: HashMap<String, Option<String>>,
    /// `.env` files, the first one is stronger.
    pub files: Vec<EnvFile>,
}

/// The variables of one `.env` file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EnvFile {
    /// `.env.test`
    pub name: String,
    pub vars: Vec<(String, String)>,
}

impl Default for System {
    fn default() -> Self {
        Self::new("development", Vec::new(), Vec::new())
    }
}

/// Where a value has come from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    System,
    /// The name of the file.
    File(String),
    /// `on` of this environment.
    On,
    /// What is written for the field: `default` or the value itself, and `nil` for `T?`.
    Default,
}

/// A field of a `config` for a person.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// `App.url`
    pub name: String,
    /// The full name of its variable.
    pub variable: Option<String>,
    /// How the value looks and where it is from, `None` if it is absent or wrong. A secret is
    /// already hidden.
    pub value: Option<(String, Source)>,
}

/// All settings of the program, even if some are wrong.
pub fn rows(program: &Program, system: &System) -> Vec<Row> {
    let configs = program.configs.iter().flat_map(|config| {
        let of = &program.constants[config.constant].name;
        config.settings.iter().map(move |setting| (of, setting))
    });
    let rows = configs.map(|(of, setting)| {
        let value = resolve(program, system, setting).ok();
        let value = value.map(|(value, source)| {
            let is_hidden = setting.is_secret && !matches!(value, Value::Nil);
            let text = if is_hidden {
                HIDDEN.into()
            } else {
                value.shown(program)
            };
            (text, source)
        });
        Row {
            name: format!("{of}.{}", setting.name),
            variable: setting.env.as_deref().map(String::from),
            value,
        }
    });
    rows.collect()
}

impl System {
    pub fn new(
        environment: &str,
        vars: impl IntoIterator<Item = (OsString, OsString)>,
        files: Vec<EnvFile>,
    ) -> Self {
        let vars = vars.into_iter();
        // A program cannot ask for a name that is not UTF-8.
        let vars = vars
            .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok())));
        Self {
            environment: environment.into(),
            vars: vars.collect(),
            files,
        }
    }

    /// The variable and its place. The error says that it is not a text.
    fn find(&self, name: &str) -> Option<(Result<&str, String>, Source)> {
        if let Some(value) = self.vars.get(name) {
            let value = value.as_deref();
            let value = value.ok_or_else(|| format!("variable `{name}` is not UTF-8 text"));
            return Some((value, Source::System));
        }
        self.files.iter().find_map(|file| {
            let (_, value) = file.vars.iter().find(|(known, _)| known == name)?;
            Some((Ok(value.as_str()), Source::File(file.name.clone())))
        })
    }
}

/// Everything that the program gets at the start.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    system: System,
    /// The constants of all `config`s.
    values: Vec<(ConstId, Value)>,
    /// Texts of secrets as they are and as they look in quotes, the longest ones first.
    secrets: Vec<String>,
    rust: Rc<RustCrates>,
}

impl Settings {
    /// Gathers every `config` of the program, or finds everything that is wrong with them.
    pub fn gather(program: &Program, system: System) -> Result<Self, Vec<Error>> {
        let mut values = Vec::new();
        let mut secrets = Vec::new();
        let mut errors = Vec::new();
        for config in &program.configs {
            let object = Object::new(program, config.class, Ty::Class(config.class));
            for (id, setting) in config.settings.iter().enumerate() {
                match resolve(program, &system, setting) {
                    Ok((value, _)) => {
                        if let (true, Value::Str(text)) = (setting.is_secret, &value) {
                            secrets.push(text.to_string());
                            secrets.push(quoted(text));
                        }
                        object.set(id, value);
                    }
                    Err(reason) => {
                        let config = &program.constants[config.constant].name;
                        errors.push(Error {
                            span: setting.place,
                            message: format!(
                                "`{config}.{}` in environment `{}`: {reason}",
                                setting.name, system.environment
                            ),
                        });
                    }
                }
            }
            object.set_open(false);
            values.push((config.constant, Value::Object(Rc::new(object))));
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        secrets.retain(|secret| !secret.is_empty());
        secrets.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        secrets.dedup();
        Ok(Self {
            system,
            values,
            secrets,
            rust: Rc::default(),
        })
    }

    /// The program can call functions of these crates.
    #[must_use]
    pub fn with_rust(self, crates: RustCrates) -> Self {
        let rust = Rc::new(crates);
        Self { rust, ..self }
    }

    pub fn rust(&self) -> &RustCrates {
        &self.rust
    }

    pub fn environment(&self) -> &str {
        &self.system.environment
    }

    /// `ENV[name]`
    pub fn variable(&self, name: &str) -> Result<Value, String> {
        match self.system.find(name) {
            None => Ok(Value::Nil),
            Some((value, _)) => Ok(Value::Str(value?.into())),
        }
    }

    pub fn values(&self) -> impl Iterator<Item = (ConstId, Value)> {
        self.values.iter().map(|(id, value)| (*id, value.clone()))
    }

    /// Whether a record of `Log` is JSON.
    pub fn has_json_log(&self) -> bool {
        !WITH_TEXT_LOG.contains(&self.environment())
    }

    /// The text without secrets.
    pub fn hide<'t>(&self, text: &'t str) -> Cow<'t, str> {
        let mut text = Cow::Borrowed(text);
        for secret in &self.secrets {
            if text.contains(secret) {
                text = Cow::Owned(text.replace(secret, HIDDEN));
            }
        }
        text
    }
}

/// The value of a field and where it is from, or what is wrong with it.
fn resolve(
    program: &Program,
    system: &System,
    setting: &Setting,
) -> Result<(Value, Source), String> {
    let found = setting.env.as_ref();
    let found = found.and_then(|name| Some((name, system.find(name)?)));
    if let Some((name, (text, source))) = found {
        let text = text?;
        let value = read(program, setting.ty, text)
            .map_err(|want| format!("variable `{name}` must be {want}, found `{text}`"))?;
        return Ok((value, source));
    }
    let mut on = setting.on.iter();
    let on = on.find(|on| on.environment == system.environment);
    if let Some(on) = on {
        return Ok((ready(program, setting.ty, &on.value), Source::On));
    }
    if let Some(value) = &setting.value {
        return Ok((ready(program, setting.ty, value), Source::Default));
    }
    if without_nil(program, setting.ty) != setting.ty {
        return Ok((Value::Nil, Source::Default));
    }
    let name = setting.env.as_deref().unwrap_or_default();
    Err(format!("there is no variable `{name}`"))
}

fn without_nil(program: &Program, ty: Ty) -> Ty {
    match ty {
        Ty::Optional(id) => program.types.item(id),
        ty => ty,
    }
}

/// The text of a variable as a value of this type. The error is what it must be.
fn read(program: &Program, ty: Ty, text: &str) -> Result<Value, String> {
    let ty = without_nil(program, ty);
    let value = match ty {
        Ty::Text => Some(Value::Str(text.into())),
        Ty::Int => strings::parse_int(text).map(Value::Int),
        Ty::Float => strings::parse_float(text).map(Value::Float),
        Ty::Bool => match text {
            "true" => Some(Value::Bool(true)),
            "false" => Some(Value::Bool(false)),
            _ => return Err("`Bool`: `true` or `false`".into()),
        },
        Ty::Enum(id) => {
            let about = &program.enums[id];
            let Ok(variant) = about.variant(text) else {
                let names = about.variants.iter();
                let names = names.map(|variant| format!("`{}`", variant.name));
                let names = names.collect::<Vec<_>>().join(", ");
                return Err(format!("`{}`: one of {names}", about.name));
            };
            Some(ready(program, ty, &SettingValue::Variant(variant)))
        }
        _ => unreachable!("the types of settings are checked"),
    };
    value.ok_or_else(|| {
        let name = type_name(&program.classes, &program.enums, &program.types, ty);
        format!("`{name}`")
    })
}

fn ready(program: &Program, ty: Ty, value: &SettingValue) -> Value {
    match value {
        SettingValue::Nil => Value::Nil,
        SettingValue::Bool(value) => Value::Bool(*value),
        SettingValue::Int(value) => Value::Int(*value),
        SettingValue::Float(value) => Value::Float(*value),
        SettingValue::Text(text) => Value::Str(text.clone()),
        SettingValue::Variant(variant) => {
            let ty = without_nil(program, ty);
            let Ty::Enum(of) = ty else {
                unreachable!("the types of settings are checked");
            };
            Variant::value(program, (of, ty), *variant, Vec::new())
        }
    }
}
