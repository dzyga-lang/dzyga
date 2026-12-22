//! Выполняет IR.

mod branches;
mod equal;
mod ops;
mod run;
mod steps;
mod value;

pub use run::{Stop, run};
