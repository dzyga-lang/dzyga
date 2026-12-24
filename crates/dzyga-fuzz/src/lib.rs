//! Looks for crashes of the compiler with random programs. Everything depends only on the seed.
//!
//! The rule it checks: any text gives a result or an error of the language, but never a panic of
//! Rust, a hang or a crash. See `main.rs` for the commands.

mod case;
mod check;
mod corpus;
mod mutate;
mod numbers;
mod programs;
mod rng;

pub mod known;
pub mod reduce;

pub use case::{Case, Corpus, Kind};
pub use check::{Checker, Problem, catch, end_with_stdin, in_thread, watch_panics};
pub use programs::Twists;
