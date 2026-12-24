//! Выполняет IR.

mod assert;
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
mod test;
mod value;

pub use run::{Env, Stop, run};
pub use test::{TestEnv, run_test};
