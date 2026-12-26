//! Parsing the text of Dzyga programs: the lexer and the parser.

pub mod ast;
pub mod docs;
mod error;
mod lexer;
mod parser;
mod ruby;
mod similar;
mod sources;
mod spinfile;
mod style;
mod token;

pub use error::Error;
pub use lexer::{Lexed, MARK, lex, lex_at};
pub use parser::timers::{START_TIMERS, is_hidden, shown_method};
pub use parser::{
    BUILTIN_TYPES, Broken, CallPlace, Known, MacroArg, MacroCall, Macros, Part, Read, Tree,
    check_from, check_last, check_together, macro_names, no_borrow, not_literal, parse, parse_at,
    parse_one, parse_part,
};
pub use ruby::ruby_hint;
pub use similar::similar;
pub use sources::{Copied, Expanded, Expansion, Layer, SourceFile, Sources, Spin, without_marks};
pub use spinfile::{Needed, RustFolder, Spinfile, module_of, parse_spinfile, parse_spinfile_at};
pub use style::Style;
pub use token::{Keyword, Op, Span, StrPart, Token, TokenKind};
