use std::process::{Command, Output};

fn dzyga(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn prints_version() {
    let out = dzyga(&["--version"]);
    assert!(out.status.success());
    let expected = format!("dzyga {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);
}

#[test]
fn prints_help_without_arguments() {
    let out = dzyga(&[]);
    assert!(out.status.success());
    assert!(String::from_utf8(out.stdout).unwrap().contains("--version"));
}

#[test]
fn rejects_unknown_arguments() {
    let out = dzyga(&["нет-такой"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8(out.stderr).unwrap().contains("нет-такой"));
}
