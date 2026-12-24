//! What a name after a dot means for a struct and how arguments match parameters. The interpreter
//! looks the same up at run time, and compiled programs need it before the run.

use std::rc::Rc;

use crate::{
    Access, Class, ClassId, FieldId, Literal, MethodParam, Written, missing_argument, rest_by_name,
};

/// What `x.name(...)` does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    /// The number in `Class::methods`.
    Method(usize),
    Field(FieldId),
    With,
    /// The built-in `to_s` or `hash`.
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
    /// `x.name` or `x.name(...)` for a struct with the number `id`. `from` is the class whose text
    /// contains the code.
    pub fn find(&self, id: ClassId, name: &str, from: Option<ClassId>) -> Result<Use, String> {
        let found = self.methods.iter().position(|method| &*method.name == name);
        if let Some(found) = found {
            self.see_method(id, found, from)?;
            return Ok(Use::Method(found));
        }
        if let Some(field) = self.field(name) {
            self.see_field(id, field, from)?;
            return Ok(Use::Field(field));
        }
        match name {
            "to_s" | "hash" => return Ok(Use::Common),
            "with" => return Ok(Use::With),
            _ => {}
        }
        let class = &self.name;
        let mut of_class = self.class_methods.iter();
        let of_class =
            of_class.any(|method| &*method.name == name && (!method.private || from == Some(id)));
        let hint = if of_class {
            format!(", it is a method of the class itself: `{class}.{name}`")
        } else {
            String::new()
        };
        Err(format!("`{class}` has no method `{name}`{hint}"))
    }

    /// `x.name = value`: the setter or the field.
    pub fn find_write(
        &self,
        id: ClassId,
        name: &str,
        from: Option<ClassId>,
    ) -> Result<Use, String> {
        let is_setter = |name_of: &Rc<str>| name_of.strip_suffix('=') == Some(name);
        let setter = self
            .methods
            .iter()
            .position(|method| is_setter(&method.name));
        if let Some(setter) = setter {
            self.see_method(id, setter, from)?;
            return Ok(Use::Method(setter));
        }
        let Some(field) = self.field(name) else {
            let class = &self.name;
            return Err(format!("`{class}` has no field or setter `{name}`"));
        };
        self.see_field(id, field, from)?;
        Ok(Use::Field(field))
    }

    fn see_method(&self, id: ClassId, method: usize, from: Option<ClassId>) -> Result<(), String> {
        let method = &self.methods[method];
        if !method.private || from == Some(id) {
            return Ok(());
        }
        let (name, class) = (&method.name, self.title());
        Err(format!(
            "`{name}` is a `private` method of {class}, it cannot be called from outside"
        ))
    }

    fn see_field(&self, id: ClassId, field: FieldId, from: Option<ClassId>) -> Result<(), String> {
        let field = &self.fields[field];
        if field.access != Access::Private || from == Some(id) {
            return Ok(());
        }
        let (name, class) = (&field.name, self.title());
        Err(format!(
            "`{name}` is a `private` field of {class}, it is not visible from outside"
        ))
    }

    /// The fields `x.with(...)` changes and the numbers of the arguments for them.
    pub fn with_fields(
        &self,
        id: ClassId,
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
            self.see_field(id, field, from)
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

/// The number of the argument for each parameter, `None` if the default value is needed. `title` is
/// how to call the method in an error. There must be no `*parts` among the parameters.
pub fn arrange(
    params: &[MethodParam],
    title: &str,
    count: usize,
    written: &Written,
) -> Result<Vec<Option<usize>>, Misfit> {
    let mut found = vec![None; params.len()];
    let unnamed = count - written.labels.len();
    for arg in 0..count {
        let param = if arg < unnamed {
            if arg >= params.len() {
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
    for (param, arg) in params.iter().zip(&found) {
        if arg.is_none() && param.default.is_none() {
            return Err(Misfit::call(missing_argument(title, &param.name, false)));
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
