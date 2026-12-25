//! Compiles the IR: finds what the program uses, writes LLVM IR as text and gives it to `clang`.

mod arrays;
mod check;
mod frames;
mod link;
mod llvm;
mod optional;
mod problems;
mod structs;

use std::path::Path;

use dzyga_ir::{Program, Unsupported};
use dzyga_syntax::{Error, Sources};

pub use check::check;
pub use link::CLANG;

/// Why there is no program.
pub enum Failure {
    /// Something is wrong in the text of the program or is not supported yet.
    Program(Vec<Error>),
    /// The program is fine, but it could not be built.
    Build(String),
}

/// Builds the program and puts it at `output`. An old file there stays if something goes wrong.
pub fn build(
    program: &Program,
    type_errors: &[Error],
    unsupported: &[Unsupported],
    sources: &Sources,
    output: &Path,
) -> Result<(), Failure> {
    let functions = check(program, type_errors, unsupported).map_err(Failure::Program)?;
    let code = llvm::write(program, &functions, sources);
    let code = code.map_err(|error| Failure::Program(vec![error]))?;
    link::link(&code, output).map_err(Failure::Build)
}
