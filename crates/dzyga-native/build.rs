//! Builds `dzyga-runtime` as a static library and puts it inside `dzyga`: after `cargo install`
//! there is no other place to take it from.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

const SOURCE: &str = "../dzyga-runtime/src";

fn main() {
    println!("cargo:rerun-if-changed={SOURCE}");
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(var("OUT_DIR"));
    let target = var("TARGET");
    let library = out.join("runtime.a");
    let result = Command::new(var("RUSTC"))
        .args(["--crate-name", "dzyga_runtime", "--crate-type", "staticlib"])
        .args(["--edition", "2024", "--cfg", "dzyga_native", "-O"])
        .args([
            "-C",
            "panic=abort",
            "-C",
            "lto=fat",
            "-C",
            "codegen-units=1",
        ])
        .args(["--print", "native-static-libs", "--target", &target, "-o"])
        .arg(&library)
        .arg(Path::new(SOURCE).join("lib.rs"))
        .output()
        .expect("rustc does not start");
    let notes = String::from_utf8_lossy(&result.stderr);
    assert!(
        result.status.success(),
        "the runtime did not build:\n{notes}"
    );

    // System libraries the runtime needs, rustc prints them itself.
    let libraries = notes.lines().find_map(|line| {
        let (_, list) = line.split_once("native-static-libs: ")?;
        Some(list.trim())
    });
    fs::write(out.join("libraries.txt"), libraries.unwrap_or_default()).unwrap();

    // With musl the program does not need any files of the system: the C library goes inside too.
    let musl = target.contains("musl").then(|| {
        let sysroot = Command::new(var("RUSTC"))
            .args(["--print", "sysroot"])
            .output()
            .expect("rustc does not start");
        let sysroot = String::from_utf8(sysroot.stdout).unwrap();
        PathBuf::from(sysroot.trim()).join(format!("lib/rustlib/{target}/lib/self-contained"))
    });
    for name in ["crt1.o", "libunwind.a", "libc.a"] {
        let to = out.join(name);
        match &musl {
            Some(folder) => drop(fs::copy(folder.join(name), to).expect("no files of musl")),
            None => fs::write(to, "").unwrap(),
        }
    }
}

fn var(name: &str) -> String {
    env::var(name).unwrap_or_else(|_| panic!("cargo did not set {name}"))
}
