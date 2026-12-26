//! `dzyga build`: the command itself, and compiled programs next to the interpreter.
//! These tests need `clang`.
//!
//! With `DZYGA_SANITIZE=1` the programs are built with AddressSanitizer: it finds reads of freed
//! memory and memory that is freed twice.
//!
//! With `DZYGA_GC=1` the GC runs before every string and array: one that it does not see is lost at
//! once, and not after a megabyte of others.
//!
//! With `DZYGA_SHARED=1` the compiler puts every array in the heap, even one with a single owner.
//! All three can be set together.

use std::env;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "../common/mod.rs"]
mod common;

mod actors;
mod arrays;
mod blocks;
mod borrow;
mod branches;
mod checks;
mod classes;
mod collections;
mod command;
mod constants;
mod contracts;
mod decorators;
mod enums;
mod floats;
mod generics;
mod invariants;
mod kernel;
mod macros;
mod memory;
mod mixins;
mod nil;
mod numbers;
mod objects;
mod only_requires;
mod output;
mod ranges;
mod results;
mod settings;
mod shared_arrays;
mod shared_tables;
mod stack;
mod strings;
mod structs;
mod structs_of_one_value;
mod symbols;
mod to_s;
mod tuples;
mod type_names;
mod unreachable;

use common::save_project;

/// Operands get to the operation through a function, so `clang` cannot compute it in advance.
const HIDE: &str = "def int(n : Int) : Int\n  n\nend\ndef num(n : Float) : Float\n  n\nend\n";

/// Exit code, output and errors.
type Outcome = (Option<i32>, String, String);

fn outcome(out: Output) -> Outcome {
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (out.status.code(), text(out.stdout), text(out.stderr))
}

fn command(folder: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
    command.env_remove("DZYGA_ENV");
    command.args(args).current_dir(folder);
    command
}

fn dzyga(folder: &Path, args: &[&str]) -> Outcome {
    outcome(command(folder, args).output().unwrap())
}

fn with_clang(folder: &Path, clang: impl AsRef<OsStr>, args: &[&str]) -> Outcome {
    let out = command(folder, args).env("DZYGA_CLANG", clang).output();
    outcome(out.unwrap())
}

/// Runs a compiled program from this folder.
fn program(folder: &Path, name: &str) -> Outcome {
    let out = Command::new(folder.join(name)).current_dir(folder).output();
    outcome(out.unwrap())
}

fn done(output: &str) -> Outcome {
    (Some(0), output.into(), String::new())
}

fn files(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<String> = names.collect();
    names.sort();
    names
}

/// A new folder with the program in `a.dzg`.
fn save(name: &str, source: &str) -> PathBuf {
    save_project(&format!("build_{name}"), &[("a.dzg", source.as_bytes())])
}

/// Runs the program both ways, checks that nothing differs and gives what came out.
#[track_caller]
fn same(name: &str, source: &str) -> Outcome {
    let folder = save(name, source);
    let gc = env::var_os("DZYGA_GC").map_or("", |_| ALWAYS);
    let built = match env::var_os("DZYGA_SANITIZE") {
        Some(_) => sanitized(&folder, gc),
        None if gc.is_empty() => dzyga(&folder, &["build", "a.dzg"]),
        None => changed(&folder, gc, ""),
    };
    assert_eq!(built, done(""), "is `clang` installed?\n{source}");
    let compiled = program(&folder, "a");
    compare(&compiled, &dzyga(&folder, &["run", "a.dzg"]), source);
    compiled
}

/// The change of the code that turns on the GC before every string and array.
const ALWAYS: &str = "s/@dzyga_heap(i1 zeroext false)/@dzyga_heap(i1 zeroext true)/";

/// The same as `same_done`, and one more time with the GC before every string.
#[track_caller]
fn same_with_gc(name: &str, source: &str) -> String {
    let output = same_done(name, source);
    let folder = save(&format!("{name}_gc"), source);
    assert_eq!(changed(&folder, ALWAYS, ""), done(""));
    assert_eq!(program(&folder, "a"), done(&output), "{source}");
    output
}

/// Builds `a.dzg` with AddressSanitizer. It looks only at functions with a mark. `sed` is one more
/// change of the code.
fn sanitized(folder: &Path, sed: &str) -> Outcome {
    let sed = format!("/^define /s/ {{$/ sanitize_address {{/\n{sed}");
    changed(folder, &sed, "-fsanitize=address")
}

/// Builds `a.dzg`, but a script changes the code with `sed` before it calls `clang`.
fn changed(folder: &Path, sed: &str, option: &str) -> Outcome {
    let clang = env::var("DZYGA_CLANG").unwrap_or_else(|_| "clang".into());
    let script = format!(
        "#!/bin/sh\nfor file in \"$@\"; do case \"$file\" in *program.ll)\n\
         sed -e '{sed}' \"$file\" > \"$file.new\" && mv \"$file.new\" \"$file\" || exit 1\n\
         ;; esac; done\nexec '{clang}' {option} \"$@\"\n"
    );
    // In a separate folder: tests look at what is in this one.
    let tools = folder.with_extension("tools");
    fs::create_dir_all(&tools).unwrap();
    let path = tools.join("clang.sh");
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    with_clang(folder, path, &["build", "a.dzg"])
}

#[track_caller]
fn compare(compiled: &Outcome, interpreted: &Outcome, source: &str) {
    assert_eq!(compiled, interpreted, "compiled and interpreted\n{source}");
}

/// Runs a program both ways: it prints something and does not panic.
#[track_caller]
fn same_done(name: &str, source: &str) -> String {
    let (code, output, errors) = same(name, source);
    assert_eq!((code, &*errors), (Some(0), ""), "{source}");
    output
}

#[test]
#[should_panic(expected = "compiled and interpreted\nputs 1\n  left: (Some(0), \"2")]
fn comparison_shows_the_difference() {
    compare(&done("2\n"), &done("1\n"), "puts 1");
}

/// Both ways the program panics with this reason at this place of `a.dzg`.
#[track_caller]
fn same_panic(name: &str, source: &str, place: &str, reason: &str) {
    let (code, _, errors) = same(name, source);
    assert_eq!(code, Some(1), "{source}");
    let error = errors.strip_prefix(&format!("a.dzg:{place}: "));
    // Both ways the name is the same, `same` has checked this.
    let (name, text) = error
        .and_then(|error| error.split_once(": "))
        .expect(&errors);
    assert!(name.ends_with("Error"), "{errors}");
    assert!(text.starts_with(reason), "{errors}");
}

/// The build fails with exactly these errors: a place and a part of the text.
#[track_caller]
fn check_errors(name: &str, source: &str, expected: &[(&str, &str)]) {
    let folder = save(name, source);
    let (code, output, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!((code, &*output), (Some(1), ""), "{source}\n{errors}");
    let lines: Vec<&str> = errors.lines().collect();
    let found = lines.iter().filter(|line| line.starts_with("a.dzg:"));
    let found: Vec<&&str> = found.collect();
    assert_eq!(found.len(), expected.len(), "{source}\n{errors}");
    for (line, (place, text)) in found.iter().zip(expected) {
        assert!(line.starts_with(&format!("a.dzg:{place}: ")), "{errors}");
        assert!(line.contains(text), "{errors}");
    }
    assert_eq!(files(&folder), ["a.dzg"]);
}

fn repo(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

/// A struct of `count` numbers with a method that changes it.
fn wide(count: usize) -> String {
    let mut source = "struct Wide\n".to_string();
    for i in 0..count {
        writeln!(source, "  a{i} : Int = {i}").unwrap();
    }
    source
        + "  def bump : Int\n    a0 += 1\n    a0\n  end\n  def first : Int\n    a0\n  end\n  \
           def +(other : Wide) : Wide\n    self.with(a0: a0 + other.a0)\n  end\nend\n"
}
