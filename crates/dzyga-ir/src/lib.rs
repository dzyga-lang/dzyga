//! Intermediate code of Dzyga: functions made of blocks with jumps.
//! The interpreter runs it, and later the same code will go to LLVM.

pub mod borrow;
mod builtins;
pub mod changes;
pub mod contracts;
mod copies;
mod cover;
mod generics;
mod ir;
mod json;
mod lower;
mod methods;
mod names;
pub mod parallel;
mod purity;
pub mod reload;
mod root;
mod rust;
mod shorten;
mod structs;
mod text;
mod types;

pub use copies::{Copied, copy_generic};
pub use generics::{Classes, Enums, Params, Table};
pub use ir::*;
pub use lower::library::is_library;
pub use lower::{
    Added, Console, Lowered, MacroProgram, Opened, Stopped, lower, lower_file_tests, lower_files,
    lower_macros, lower_project_check, lower_project_tests, lower_seeing, lower_tests, split_bang,
};
pub use lower::{UPDATE, is_builtin};
pub use methods::{
    LibraryMethod, SUPER_LIBRARY, library_method, library_names, typed_methods, without_super,
};
pub use names::{ASYNC, AWAIT, ON_START, ON_STOP, WITHIN, is_hook, similar};
pub use purity::{Outside, in_update, uses_table};
pub use root::{Line, Pool, Restart, Root};
pub use rust::{RustFunction, RustType, rust_functions};
pub use shorten::shorten;
pub use structs::{Misfit, Use, arrange, closed_hook, is_exact};
pub use types::{
    SEND, Unsupported, accepts, block_methods, builtin_methods, is_by_name, is_complete,
    own_operator, same, type_name,
};
