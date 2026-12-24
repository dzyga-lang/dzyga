//! Выполняет IR.

mod branches;
mod equal;
mod hash;
mod keys;
mod ops;
mod run;
mod steps;
mod table;
mod value;

pub use run::{Stop, run};
