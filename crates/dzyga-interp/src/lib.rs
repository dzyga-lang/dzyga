//! Выполняет IR.

mod branches;
mod equal;
mod hash;
mod keys;
mod lazy;
mod ops;
mod range;
mod run;
mod spread;
mod steps;
mod table;
mod value;

pub use run::{Stop, run};
