//! The program around the crate: `program.rs` and the code that calls each function.

use std::path::Path;
use std::rc::Rc;

use dzyga_ir::RustFunction;

use super::Failure;

/// The part that is the same for all crates.
const PROGRAM: &str = include_str!("program.rs");

pub struct Code {
    pub text: String,
    /// The line of the first function. Each function takes one line, so an error there is an error
    /// in this function.
    first: usize,
    count: usize,
}

impl Code {
    /// The number of the function on this line, from 1.
    pub fn function(&self, line: usize) -> Option<usize> {
        let number = line.checked_sub(self.first)?;
        (number < self.count).then_some(number)
    }
}

/// `folder` is where the crate is.
pub fn code(functions: &[Rc<RustFunction>], folder: &Path) -> Code {
    let mut text = String::from(PROGRAM);
    // A place in a file of the crate is shown from its folder.
    let start = format!("{}/", folder.display());
    text.push_str(&format!("\nconst FOLDER: &str = {start:?};\n"));
    for count in tuples(functions) {
        text.push_str(&tuple(count));
    }
    text.push_str("\nfn call(number: u32, from: &mut &[u8], to: &mut Vec<u8>) {\n");
    text.push_str("    match number {\n");
    let first = text.lines().count() + 1;
    for (number, function) in functions.iter().enumerate() {
        text.push_str(&format!("        {number} => {},\n", call(function)));
    }
    text.push_str("        _ => panic!(\"there is no function {number}\"),\n    }\n}\n");
    Code {
        text,
        first,
        count: functions.len(),
    }
}

/// `{ let f: fn(i64) -> i64 = user::add; let a0 = <i64>::read(from); give(f(a0), to) }`
fn call(function: &RustFunction) -> String {
    let params = &function.params;
    let types: Vec<String> = params.iter().map(|(_, ty)| ty.param()).collect();
    let (types, result) = (types.join(", "), function.result("_"));
    let name = &function.name;
    let mut code = format!("{{ let f: fn({types}) -> {result} = user::{name}; ");
    let mut args = Vec::new();
    for (i, (_, ty)) in params.iter().enumerate() {
        code.push_str(&format!("let a{i} = <{}>::read(from); ", ty.owned()));
        let is_borrowed = ty.param().starts_with('&');
        args.push(format!("{}a{i}", if is_borrowed { "&" } else { "" }));
    }
    let give = if function.raises {
        "give_result"
    } else {
        "give"
    };
    code + &format!("{give}(f({}), to) }}", args.join(", "))
}

/// How many parts there are in the tuples that these functions use.
fn tuples(functions: &[Rc<RustFunction>]) -> Vec<usize> {
    use dzyga_ir::RustType::{self, Array, Optional, Tuple};
    fn find(ty: &RustType, found: &mut Vec<usize>) {
        match ty {
            Array(item) | Optional(item) => find(item, found),
            Tuple(parts) => {
                found.push(parts.len());
                parts.iter().for_each(|part| find(part, found));
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    for function in functions {
        let params = function.params.iter().map(|(_, ty)| ty);
        for ty in params.chain(&function.result) {
            find(ty, &mut found);
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

fn tuple(count: usize) -> String {
    let each = |text: &dyn Fn(usize) -> String| -> String { (0..count).map(text).collect() };
    let names = each(&|i| format!("T{i},"));
    let wants = each(&|i| format!("T{i}: Value,"));
    let reads = each(&|i| format!("T{i}::read(from),"));
    let writes = each(&|i| format!("self.{i}.write(to);"));
    format!(
        "\nimpl<{wants}> Value for ({names}) {{\n    \
             fn read(from: &mut &[u8]) -> Self {{ ({reads}) }}\n    \
             fn write(&self, to: &mut Vec<u8>) {{ {writes} }}\n}}\n"
    )
}

pub fn manifest(name: &str, package: &str, folder: &Path) -> Result<String, Failure> {
    let Some(folder) = folder.to_str() else {
        let folder = folder.display();
        let line = format!("could not build the Rust crate: path `{folder}` is not UTF-8 text");
        return Err(Failure::Line(line));
    };
    let mut path = String::new();
    for c in folder.chars() {
        match c {
            '"' | '\\' => path.extend(['\\', c]),
            c if c.is_control() => path.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => path.push(c),
        }
    }
    Ok(format!(
        "[package]\n\
         name = \"{name}\"\n\
         version = \"0.0.0\"\n\
         edition = \"2021\"\n\
         publish = false\n\
         \n\
         [workspace]\n\
         \n\
         [dependencies]\n\
         user = {{ path = \"{path}\", package = \"{package}\" }}\n\
         \n\
         [profile.release]\n\
         panic = \"unwind\"\n"
    ))
}
