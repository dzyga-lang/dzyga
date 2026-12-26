//! Parsing the text of Dzyga programs: the lexer and the parser.

mod address;
pub mod ast;
pub mod docs;
mod error;
mod lexer;
pub mod names;
mod parser;
mod ruby;
mod similar;
mod sources;
mod spinfile;
mod style;
mod token;
mod version;
mod words;

pub use address::{hide_tokens, is_same_address, wrong_address};
pub use error::Error;
pub use lexer::{Lexed, MARK, lex, lex_at};
pub use parser::patches::{Patched, Targets, has_patch};
pub use parser::timers::{
    START_TIMERS, is_hidden, original_name, plain_name, plain_names, shown_method,
};
pub use parser::{
    BUILTIN_TYPES, Broken, CallPlace, Known, MacroArg, MacroCall, Macros, Part, Read, Tree, VALUE,
    WORDS_FOR_MACROS, check_from, check_last, check_together, has_use, indent, is_one_line,
    macro_names, no_borrow, not_literal, parse, parse_at, parse_one, parse_part, read_unsure,
};
pub use ruby::{bang_hint, ruby_hint};
pub use similar::similar;
pub use sources::{
    Copied, Expanded, Expansion, Layer, LockedPatch, ModuleMacro, Patches, SourceFile, Sources,
    Spin, without_marks,
};
pub use spinfile::{
    MemberPath, Members, Needed, Origin, RustFolder, Spinfile, Spinspec, find_members, module_of,
    parse_spinfile, parse_spinfile_at, parse_spinspec_at, wrong_name,
};
pub use style::Style;
pub use token::{Keyword, Op, Span, StrPart, Token, TokenKind};
pub use version::{Version, Wanted};
pub use words::{words, words_of};
