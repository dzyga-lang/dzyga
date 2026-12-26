//! There are no processes with functions in Rust on this system yet.

use std::io::{self, ErrorKind, Write};
use std::path::Path;

pub enum Process {}

#[allow(dead_code)]
pub enum Step {
    Waits,
    Answer(Vec<u8>),
    Ended(String),
    TooBig,
}

impl Process {
    pub fn start(_: &Path, _: bool) -> io::Result<Self> {
        Err(ErrorKind::Unsupported.into())
    }

    pub fn has_ended(&mut self) -> bool {
        match *self {}
    }

    pub fn call(&mut self, _: Vec<u8>) {
        match *self {}
    }

    pub fn step(&mut self, _: usize) -> Step {
        match *self {}
    }

    pub fn pour(&mut self, _: &mut dyn Write) -> io::Result<()> {
        match *self {}
    }
}
