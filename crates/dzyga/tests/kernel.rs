//! `Kernel` in the commands: the `kernel` spec. Compiled programs are in `build/kernel.rs`, the
//! editor is in `lsp.rs`.

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use common::save_project;

/// Exit code, output and errors.
fn dzyga(folder: &Path, args: &[&str], input: &str) -> (Option<i32>, String, String) {
    let mut process = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .args(args)
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The command may end without reading the input.
    let _ = process.stdin.take().unwrap().write_all(input.as_bytes());
    let out = process.wait_with_output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (out.status.code(), text(out.stdout), text(out.stderr))
}

#[test]
fn console() {
    let folder = save_project("kernel_console", &[("Spinfile", b"")]);
    let input = "Kernel.puts \"a\"\nKernel.put 1\nKernel.exit 3\nputs \"never\"\n";
    let (code, out, errors) = dzyga(&folder, &["console"], input);
    assert_eq!((code, &*out), (Some(3), "a\n=> nil\n"), "{errors}");
    assert!(errors.contains("maybe you meant `Kernel.puts`"), "{errors}");
}

#[test]
fn docs() {
    let text = "# Prints like `Kernel.puts`, and `Kernel.put` is not checked either.\n\
                def show(x : Int)\n  Kernel.puts x\nend\n";
    let files: &[(&str, &[u8])] = &[("Spinfile", b""), ("lib/a.dzg", text.as_bytes())];
    let folder = save_project("kernel_docs", files);
    for name in ["Kernel", "Kernel.puts"] {
        let (code, _, errors) = dzyga(&folder, &["doc", name], "");
        assert_eq!(code, Some(1), "{errors}");
        let expected = "`Kernel` is a part of the language";
        assert!(errors.contains(expected), "{errors}");
    }
    let (code, _, errors) = dzyga(&folder, &["check", "--docs"], "");
    assert_eq!((code, &*errors), (Some(0), ""));
}
