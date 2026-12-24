//! Разбор текста программ на Dzyga: лексер и парсер.

pub mod ast;
mod error;
mod lexer;
mod parser;
mod sources;
mod spinfile;
mod token;

pub use error::Error;
pub use lexer::{Lexed, lex, lex_at};
pub use parser::{parse, parse_at};
pub use sources::{SourceFile, Sources};
pub use spinfile::parse_spinfile;
pub use token::{Keyword, Op, Span, StrPart, Token, TokenKind};
