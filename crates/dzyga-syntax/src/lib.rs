//! Parsing the text of Dzyga programs: the lexer and the parser.

pub mod ast;
mod error;
mod lexer;
mod parser;
mod ruby;
mod sources;
mod spinfile;
mod token;

pub use error::Error;
pub use lexer::{Lexed, lex, lex_at};
pub use parser::{
    Broken, Tree, check_last, check_together, parse, parse_at, parse_one, parse_part,
};
pub use ruby::ruby_hint;
pub use sources::{SourceFile, Sources};
pub use spinfile::parse_spinfile;
pub use token::{Keyword, Op, Span, StrPart, Token, TokenKind};
