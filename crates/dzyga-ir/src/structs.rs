//! What a name after a dot means for an object, a struct or an error and how arguments match
//! parameters. The interpreter looks the same up at run time, here it is known before the run.

use dzyga_syntax::ast::ClassKind;
use dzyga_syntax::{bang_hint, is_hidden};

use crate::ir::inherits;
use crate::names::{ON_START, is_hook, similar};
use crate::types::TO_JSON;
use crate::{
    Access, Class, ClassId, Classes, Field, FieldId, Literal, Method, MethodParam, Written,
    missing_argument, rest_by_name,
};

/// What `x.name(...)` does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    /// The number in `Class::methods`.
    Method(usize),
    Field(FieldId),
    With,
    /// The built-in `to_s` or `hash`, and `to_json` of a struct of one value.
    Common,
}

/// Why a call does not fit.
#[derive(Clone, Debug, PartialEq)]
pub struct Misfit {
    /// The number of the wrong argument, if one argument is to blame.
    pub arg: Option<usize>,
    pub message: String,
}

impl Misfit {
    fn call(message: String) -> Self {
        Self { arg: None, message }
    }

    fn arg(arg: usize, message: String) -> Self {
        Self {
            arg: Some(arg),
            message,
        }
    }
}

impl Class {
    /// `x.name` or `x.name(...)` where the type of `x` is the class with the number `id`. `from` is
    /// the class whose text contains the code.
    pub fn find(
        classes: &Classes,
        id: ClassId,
        name: &str,
        from: Option<ClassId>,
    ) -> Result<Use, String> {
        let own = &classes[id];
        let found = own.methods.iter().position(|method| &*method.name == name);
        if let Some(found) = found {
            if own.is_actor() && is_hook(name) {
                return Err(closed_hook(&own.name, name));
            }
            see_method(classes, &own.methods[found], from)?;
            return Ok(Use::Method(found));
        }
        if let Some(field) = own.field(name) {
            see_field(classes, &own.fields[field], from)?;
            return Ok(Use::Field(field));
        }
        match name {
            "to_s" | "hash" => return Ok(Use::Common),
            TO_JSON if own.is_wrapper => return Ok(Use::Common),
            "with" if own.is_wrapper => {
                let class = &own.name;
                return Err(format!(
                    "`{class}` has only one value and no `with`. Create a new one: \
                     `{class}.new(...)`"
                ));
            }
            "with" if own.is_struct() => return Ok(Use::With),
            _ => {}
        }
        let (class, hint) = (&own.name, own.other_name(classes, id, name, from));
        Err(format!("`{class}` has no method `{name}`{hint}"))
    }

    /// What the program may have meant by a method that does not exist.
    fn other_name(
        &self,
        classes: &Classes,
        id: ClassId,
        name: &str,
        from: Option<ClassId>,
    ) -> String {
        let mut of_class = self.class_methods.iter();
        let sees = |private: bool, owner: ClassId| !private || from == Some(owner);
        if of_class.any(|method| &*method.name == name && sees(method.private, method.owner)) {
            let class = &self.name;
            return format!(", it is a method of the class itself: `{class}.{name}`");
        }
        let mut heirs = classes.iter().enumerate().filter(|(heir, class)| {
            let field = class.field(name).map(|field| &class.fields[field]);
            let has = class.method(name).is_some_and(|method| !method.private)
                || field.is_some_and(|field| field.access != Access::Private);
            has && class.has_objects() && inherits(classes, *heir, id)
        });
        if let Some((_, heir)) = heirs.next() {
            return format!(", only `{}` has `{name}`", heir.name);
        }
        let methods = self.methods.iter();
        let methods = methods.filter(|method| sees(method.private, method.owner));
        let methods = methods.filter(|method| !is_hidden(&method.name));
        let fields = self.fields.iter().filter(|_| !self.is_actor());
        let fields = fields.filter(|field| sees(field.access == Access::Private, field.owner));
        let names = methods.map(|method| &*method.name);
        let names = names.chain(fields.map(|field| &*field.name));
        if let Some(plain) = name.strip_suffix('!')
            && names.clone().any(|known| known == plain)
        {
            return bang_hint(name);
        }
        let names = names.filter(|name| name.starts_with(|c: char| c.is_alphabetic() || c == '_'));
        similar(name, names.filter(|name| !name.ends_with('='))).map_or(bang_hint(name), |name| {
            format!(", maybe you meant `{name}`")
        })
    }

    /// `x.name = value`: the setter or the field.
    pub fn find_write(
        classes: &Classes,
        id: ClassId,
        name: &str,
        from: Option<ClassId>,
    ) -> Result<Use, String> {
        let own = &classes[id];
        let is_setter = |method: &Method| method.name.strip_suffix('=') == Some(name);
        let setter = own.methods.iter().position(is_setter);
        let field = own.field(name);
        if own.kind == ClassKind::Error && (setter.is_some() || field.is_some()) {
            return Err(own.never_changes(name));
        }
        if let Some(setter) = setter {
            see_method(classes, &own.methods[setter], from)?;
            return Ok(Use::Method(setter));
        }
        let Some(id) = field else {
            let class = &own.name;
            return Err(format!("`{class}` has no field or setter `{name}`"));
        };
        let field = &own.fields[id];
        see_field(classes, field, from)?;
        if own.is_config {
            let config = own.title();
            return Err(format!("{config} never changes, neither do its fields"));
        }
        if own.is_wrapper {
            return Err(own.never_written());
        }
        if !field.is_open(classes, from) {
            let (class, why) = (&own.name, field.closed());
            return Err(format!(
                "field `{name}` of class `{class}` cannot be changed from outside: it is {why}"
            ));
        }
        Ok(Use::Field(id))
    }

    /// The error about a write to the field `name` of an error.
    pub fn never_changes(&self, name: &str) -> String {
        let class = self.title();
        format!("field `{name}` of {class} cannot be changed: errors never change")
    }

    /// The error about a field in code that has only a reference to the actor.
    pub fn closed_field(&self, name: &str) -> Option<String> {
        self.is_actor().then(|| closed_field(name, &self.name))
    }

    /// The fields `x.with(...)` changes and the numbers of the arguments for them.
    pub fn with_fields(
        &self,
        classes: &Classes,
        count: usize,
        written: &Written,
        from: Option<ClassId>,
    ) -> Result<Vec<(FieldId, usize)>, Misfit> {
        if count > written.labels.len() {
            let message = "`with` needs the name of a field: `name: value`";
            return Err(Misfit::arg(0, message.into()));
        }
        let mut fields: Vec<(FieldId, usize)> = Vec::new();
        for (arg, name) in written.labels.iter().enumerate() {
            let Some(field) = self.field(name) else {
                let message = format!("{} has no field `{name}`", self.title());
                return Err(Misfit::arg(arg, message));
            };
            see_field(classes, &self.fields[field], from)
                .map_err(|message| Misfit::arg(arg, message))?;
            if fields.iter().any(|(known, _)| *known == field) {
                let message = format!("field `{name}` is given twice in the call to `with`");
                return Err(Misfit::arg(arg, message));
            }
            fields.push((field, arg));
        }
        Ok(fields)
    }
}

impl Field {
    /// Whether the field can be written in the text of the class `from`, if it is visible there.
    pub fn is_open(&self, classes: &Classes, from: Option<ClassId>) -> bool {
        self.access != Access::Read || from.is_some_and(|from| inherits(classes, from, self.owner))
    }
}

/// What matters is the class where the name is declared, not the class of the object.
fn see_method(classes: &Classes, method: &Method, from: Option<ClassId>) -> Result<(), String> {
    if !method.private || from == Some(method.owner) {
        return Ok(());
    }
    let (name, class) = (&method.name, classes[method.owner].title());
    Err(format!(
        "`{name}` is a `private` method of {class}, it cannot be called from outside"
    ))
}

pub fn closed_hook(actor: &str, name: &str) -> String {
    let when = if name == ON_START { "starts" } else { "stops" };
    format!(
        "`{name}` of actor `{actor}` cannot be called: the language calls it itself when the \
         actor {when}"
    )
}

pub(crate) fn closed_field(name: &str, actor: &str) -> String {
    format!(
        "`{name}` is a field of actor `{actor}`, and from outside an actor has only methods: \
         write a method for it"
    )
}

fn see_field(classes: &Classes, field: &Field, from: Option<ClassId>) -> Result<(), String> {
    if let Some(message) = classes[field.owner].closed_field(&field.name) {
        return Err(message);
    }
    if field.access != Access::Private || from == Some(field.owner) {
        return Ok(());
    }
    let (name, class) = (&field.name, classes[field.owner].title());
    Err(format!(
        "`{name}` is a `private` field of {class}, it is not visible from outside"
    ))
}

/// The number of the argument for each parameter, `None` if the default value is needed or it is
/// `*parts`. `title` is how to call the method in an error.
pub fn arrange(
    params: &[MethodParam],
    title: &str,
    count: usize,
    written: &Written,
) -> Result<Vec<Option<usize>>, Misfit> {
    let mut found = vec![None; params.len()];
    let unnamed = count - written.labels.len();
    let rest = params.iter().position(|param| param.rest);
    // This many parameters are filled in order, the other arguments go to `*parts`.
    let places = rest.unwrap_or(params.len());
    for arg in 0..count {
        let param = if arg < unnamed {
            if arg >= places && rest.is_some() {
                continue;
            }
            if arg >= places {
                let need = params.len();
                return Err(Misfit::arg(
                    arg,
                    format!("extra argument: {title} expects arguments: {need}, got: {unnamed}"),
                ));
            }
            arg
        } else {
            let label = &written.labels[arg - unnamed];
            let param = params.iter().position(|param| param.name == *label);
            param.ok_or_else(|| Misfit::arg(arg, format!("{title} has no parameter `{label}`")))?
        };
        if params[param].rest {
            let reason = rest_by_name(&params[param].name);
            let message = format!("in the call to {title}: {reason}");
            return Err(Misfit::arg(arg, message));
        }
        if found[param].is_some() {
            let name = &params[param].name;
            let message = format!("argument `{name}` is given twice in the call to {title}");
            return Err(Misfit::arg(arg, message));
        }
        found[param] = Some(arg);
    }
    for (i, (param, arg)) in params.iter().zip(&found).enumerate() {
        if arg.is_none() && param.default.is_none() && !param.rest {
            let message = missing_argument(title, &param.name, i > places);
            return Err(Misfit::call(message));
        }
    }
    Ok(found)
}

/// Whether an integer from the code can be written as this `Float`.
pub fn is_exact(value: i64) -> bool {
    (value as f64) as i128 == i128::from(value)
}

impl Literal {
    pub fn is_int(self) -> bool {
        self == Self::Int
    }
}
