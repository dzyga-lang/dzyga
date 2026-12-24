//! Intermediate code of Dzyga: functions made of blocks with jumps.
//! The interpreter runs it, and later the same code will go to LLVM.

mod builtins;
mod ir;
mod lower;
mod names;
mod text;
mod types;

pub use ir::*;
pub use lower::{
    Added, Console, Lowered, Opened, lower, lower_files, lower_project_tests, lower_tests,
};
pub use types::TypeError;
