//! Spins from git: which versions suit everybody, how they are downloaded and what is written to
//! `Spinfile.lock`. Only [`choose`] runs `git` and uses the network.

mod cache;
mod choose;
mod git;
mod lock;

pub use cache::Cache;
pub use choose::{Asker, Chosen, NO_RUST, Request, Update, choose};
pub use lock::{Dynamic, Lock, Locked};
