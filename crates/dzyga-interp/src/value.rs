use std::fmt::{self, Display, Formatter};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub enum Value {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Symbol(Rc<str>),
    Str(Rc<str>),
}

impl Value {
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Nil => "nil",
            Self::Bool(_) => "Bool",
            Self::Int(_) => "Int",
            Self::Float(_) => "Float",
            Self::Symbol(_) => "Symbol",
            Self::Str(_) => "String",
        }
    }

    /// Как значение понимает условие: `false` и `nil` это «нет».
    pub fn truth(&self) -> bool {
        !matches!(self, Self::Nil | Self::Bool(false))
    }
}

/// Текст для `puts`, `to_s` и `#{}`.
impl Display for Value {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            Self::Nil => Ok(()),
            Self::Bool(value) => write!(f, "{value}"),
            Self::Int(value) => write!(f, "{value}"),
            // `{:?}` даёт самую короткую запись и всегда с `.0` или степенью.
            Self::Float(value) => write!(f, "{value:?}"),
            Self::Symbol(text) | Self::Str(text) => f.write_str(text),
        }
    }
}
