//! Functions of the Rust crate that a program calls: `rust def add(a : Int) : Int`.

use std::rc::Rc;

use dzyga_syntax::Span;

use crate::{InstrKind, Program, Ty, Types};

/// Types that Rust takes and gives.
pub const RUST_TYPES: &str =
    "`Int`, `Float`, `Bool`, `String`, `Array(T)`, `T?` and tuples of them";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RustType {
    Int,
    Float,
    Bool,
    Text,
    Array(Box<Self>),
    Optional(Box<Self>),
    Tuple(Vec<Self>),
}

/// The first line of a `rust def`.
#[derive(Debug)]
pub struct RustFunction {
    /// Whose crate has it: the number of the spin, `None` for the application.
    pub spin: Option<usize>,
    pub name: Rc<str>,
    pub params: Vec<(Rc<str>, RustType)>,
    /// `None` if the function gives nothing.
    pub result: Option<RustType>,
    /// Whether the function in Rust returns `Result`.
    pub raises: bool,
    /// What it must be in Rust, without the names of its parameters: `add(i64, &str) -> bool`.
    /// Functions with the same text are the same function.
    pub signature: Rc<str>,
    /// `rust def` with the name.
    pub place: Span,
}

/// The place means nothing: lines above a function can change.
impl PartialEq for RustFunction {
    fn eq(&self, other: &Self) -> bool {
        self.spin == other.spin && self.signature == other.signature
    }
}

impl RustType {
    /// `None` if Rust has no such type.
    pub fn of(types: &Types, ty: Ty) -> Option<Self> {
        Some(match ty {
            Ty::Int => Self::Int,
            Ty::Float => Self::Float,
            Ty::Bool => Self::Bool,
            Ty::Text => Self::Text,
            Ty::Array(id) => Self::Array(Self::of(types, types.item(id))?.into()),
            Ty::Optional(id) => Self::Optional(Self::of(types, types.item(id))?.into()),
            Ty::Tuple(id) => {
                let parts = types.parts(id);
                Self::Tuple(
                    parts
                        .iter()
                        .map(|part| Self::of(types, *part))
                        .collect::<Option<_>>()?,
                )
            }
            _ => return None,
        })
    }
}

impl RustType {
    /// The type of a value that Rust owns: `Vec<String>`.
    pub fn owned(&self) -> String {
        match self {
            Self::Int => "i64".into(),
            Self::Float => "f64".into(),
            Self::Bool => "bool".into(),
            Self::Text => "String".into(),
            Self::Array(item) => format!("Vec<{}>", item.owned()),
            Self::Optional(item) => format!("Option<{}>", item.owned()),
            Self::Tuple(parts) => {
                let parts: Vec<String> = parts.iter().map(Self::owned).collect();
                format!("({})", parts.join(", "))
            }
        }
    }

    /// The type of a parameter: `&[String]`.
    pub fn param(&self) -> String {
        match self {
            Self::Int | Self::Float | Self::Bool => self.owned(),
            Self::Text => "&str".into(),
            Self::Array(item) => format!("&[{}]", item.owned()),
            Self::Optional(_) | Self::Tuple(_) => format!("&{}", self.owned()),
        }
    }
}

impl RustFunction {
    /// What the function gives, with `error` as the error: `Result<i64, _>`.
    pub fn result(&self, error: &str) -> String {
        let result = self.result.as_ref();
        let result = result.map_or_else(|| "()".into(), RustType::owned);
        if self.raises {
            format!("Result<{result}, {error}>")
        } else {
            result
        }
    }

    /// How the function has to start in Rust: `pub fn add(a: i64) -> i64`.
    pub fn declaration(&self) -> String {
        let params = self.params.iter();
        let params: Vec<String> = params
            .map(|(name, ty)| format!("{name}: {}", ty.param()))
            .collect();
        let result = match self.result("String") {
            result if result == "()" => String::new(),
            result => format!(" -> {result}"),
        };
        format!("pub fn {}({}){result}", self.name, params.join(", "))
    }

    /// See `RustFunction::signature`.
    pub fn signed(mut self) -> Self {
        let params: Vec<String> = self.params.iter().map(|(_, ty)| ty.param()).collect();
        let (name, params) = (&self.name, params.join(", "));
        self.signature = format!("{name}({params}) -> {}", self.result("_")).into();
        self
    }
}

/// All functions in Rust that the code of the program has, in the order of the code.
pub fn rust_functions(program: &Program) -> Vec<Rc<RustFunction>> {
    let blocks = program.functions.iter().flat_map(|one| &one.blocks);
    let kinds = blocks.flat_map(|block| &block.instrs);
    let functions = kinds.filter_map(|instr| match &instr.kind {
        InstrKind::Rust { function, .. } => Some(function.clone()),
        _ => None,
    });
    functions.collect()
}
