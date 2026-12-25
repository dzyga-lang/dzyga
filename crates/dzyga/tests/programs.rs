//! Runs everything from `programs/` and compares the output. How a program is run depends on its
//! files, see `programs/README.md`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;

fn programs() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../programs")
}

/// Runs `dzyga` in `folder`. The input comes from the file, if there is one.
fn dzyga(folder: &Path, args: &[&str], input: &Path) -> Output {
    let input = fs::File::open(input).map_or_else(|_| Stdio::null(), Stdio::from);
    Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .args(args)
        .current_dir(folder)
        .stdin(input)
        .output()
        .unwrap()
}

/// The first line that differs, to avoid printing two whole outputs.
fn check(name: &str, out: &Output, expected: &Path) {
    let expected = fs::read_to_string(expected)
        .unwrap_or_else(|error| panic!("{}: {error}", expected.display()));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.is_empty(), "{name}: {stderr}");
    let pairs = stdout.lines().zip(expected.lines());
    for (number, (got, wanted)) in pairs.enumerate() {
        assert_eq!(got, wanted, "{name}: line {} of the output", number + 1);
    }
    assert!(
        stdout == expected,
        "{name}: the output has a different length"
    );
}

/// `name.code` holds the exit code, without the file it is 0.
fn check_code(name: &str, out: &Output) {
    let code = fs::read_to_string(programs().join(format!("{name}.code")));
    let code = code.map_or(0, |text| text.trim().parse().unwrap());
    assert_eq!(out.status.code(), Some(code), "{name}");
}

/// Names of the files or directories right inside `programs/`.
fn names(is_project: bool) -> Vec<String> {
    let entries = fs::read_dir(programs()).unwrap();
    let mut names: Vec<String> = entries
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            if is_project {
                path.join("Spinfile").is_file()
            } else {
                path.extension().is_some_and(|end| end == "dzg")
            }
        })
        .map(|path| path.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn runs_programs() {
    let folder = programs();
    let names = names(false);
    // An empty list would pass without checking anything.
    assert!(names.len() >= 20, "found only {names:?}");
    // One thread takes every few names: all at once would be too many processes.
    let threads = thread::available_parallelism().map_or(1, |count| count.get().min(2));
    thread::scope(|scope| {
        for first in 0..threads {
            let (names, folder) = (&names, &folder);
            scope.spawn(move || {
                for name in names.iter().skip(first).step_by(threads) {
                    run_program(folder, name);
                }
            });
        }
    });
}

fn run_program(folder: &Path, name: &str) {
    let command = if name.ends_with("_test") {
        "test"
    } else {
        "run"
    };
    let input = folder.join(format!("{name}.in"));
    let out = dzyga(folder, &[command, &format!("{name}.dzg")], &input);
    check(name, &out, &folder.join(format!("{name}.out")));
    check_code(name, &out);
}

#[test]
fn runs_projects() {
    let names = names(true);
    assert!(!names.is_empty());
    for name in names {
        let folder = programs().join(&name);
        let out = dzyga(&folder, &["run", "main.dzg"], &folder.join("main.in"));
        check(&name, &out, &folder.join("main.out"));
        assert_eq!(out.status.code(), Some(0), "{name}");
        let out = dzyga(&folder, &["test"], &folder.join("no input"));
        check(&name, &out, &folder.join("test.out"));
        assert_eq!(out.status.code(), Some(0), "{name}");
    }
}
