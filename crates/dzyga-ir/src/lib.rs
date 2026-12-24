//! Промежуточный код Dzyga: функции из блоков с переходами.
//! Его выполняет интерпретатор, потом он же пойдёт в LLVM.

mod builtins;
mod ir;
mod lower;
mod names;
mod text;

pub use ir::*;
pub use lower::{
    Added, Console, Lowered, Opened, lower, lower_files, lower_project_tests, lower_tests,
};
