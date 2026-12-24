//! Разбор текста программ на Dzyga: лексер и парсер.

pub mod ast;
mod error;
mod lexer;
mod parser;
mod token;

pub use error::{Error, line_col};
pub use lexer::{Lexed, lex};
pub use parser::parse;
pub use token::{Keyword, Op, Span, StrPart, Token, TokenKind};
