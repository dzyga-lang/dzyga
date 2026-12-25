//! Runs the IR.

mod actors;
mod assert;
mod boundary;
mod branches;
mod by_name;
mod console;
mod contracts;
mod debugger;
mod equal;
mod extensions;
mod falls;
mod futures;
mod hash;
mod input;
mod json;
mod keys;
#[cfg(debug_assertions)]
mod kinds;
mod lazy;
mod macros;
mod making;
mod memo;
mod ops;
mod output;
mod parallel;
mod range;
mod ready;
mod run;
mod settings;
mod sort;
mod spread;
mod steps;
mod strings;
mod table;
mod tags;
mod test;
mod value;

pub use console::{Session, Streams};
pub use debugger::{Debugger, Talk, Typed};
pub use falls::Clock;
pub use input::{Input, Lines, NOT_TEXT, STOPPED};
pub use macros::{MacroEnv, run_macro};
pub use run::{Env, Stop, run, run_at, run_with};
pub use settings::{EnvFile, Row, Settings, Source, System, rows};
pub use test::{Sequences, TestEnv, run_before_worker, run_test};
pub use value::{Asked, Code, TextParts, Value};
