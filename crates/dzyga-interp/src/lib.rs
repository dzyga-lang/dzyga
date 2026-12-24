//! Выполняет IR.

mod branches;
mod equal;
mod hash;
mod input;
mod keys;
mod lazy;
mod ops;
mod output;
mod range;
mod run;
mod spread;
mod steps;
mod table;
mod value;

pub use run::{Env, Stop, run};
