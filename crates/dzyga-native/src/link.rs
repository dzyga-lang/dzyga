//! Calls `clang`: it compiles LLVM IR and links it with the runtime.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, io, process};

/// The variable with another `clang`.
pub const CLANG: &str = "DZYGA_CLANG";

static RUNTIME: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/runtime.a"));
/// The C library of musl, empty for other systems.
static MUSL: [(&str, &[u8]); 3] = [
    (
        "crt1.o",
        include_bytes!(concat!(env!("OUT_DIR"), "/crt1.o")),
    ),
    (
        "libunwind.a",
        include_bytes!(concat!(env!("OUT_DIR"), "/libunwind.a")),
    ),
    (
        "libc.a",
        include_bytes!(concat!(env!("OUT_DIR"), "/libc.a")),
    ),
];
const LIBRARIES: &str = include_str!(concat!(env!("OUT_DIR"), "/libraries.txt"));

/// Files that are not needed after the build. Removed even if the build fails.
struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = if self.0.is_dir() {
            fs::remove_dir_all(&self.0)
        } else {
            fs::remove_file(&self.0)
        };
    }
}

pub fn link(code: &str, output: &Path) -> Result<(), String> {
    let cannot =
        |what: &Path, error: io::Error| format!("cannot write {}: {error}", what.display());
    let name = format!("dzyga-build-{}", process::id());
    let folder = new_folder(&env::temp_dir(), &name)
        .map(Temporary)
        .map_err(|(folder, error)| cannot(&folder, error))?;
    let (program, runtime) = (folder.0.join("program.ll"), folder.0.join("runtime.a"));
    let write =
        |path: &Path, bytes: &[u8]| fs::write(path, bytes).map_err(|error| cannot(path, error));
    write(&program, code.as_bytes())?;
    write(&runtime, RUNTIME)?;

    // Next to the result, so that it can take the place of the old file at once.
    let mut ready = output.as_os_str().to_owned();
    ready.push(format!(".{}.tmp", process::id()));
    let ready = Temporary(ready.into());

    let clang = env::var_os(CLANG).unwrap_or_else(|| "clang".into());
    let mut command = Command::new(&clang);
    // `fast-math` would change numbers, and joined `*` and `+` round differently.
    command.args(["-O2", "-ffp-contract=off", "-Wno-override-module"]);
    command.arg(&program);
    if cfg!(target_env = "musl") {
        command.args(["-static", "-nostdlib"]);
        // The C library and the runtime need each other.
        command.arg("-Wl,--start-group").arg(&runtime);
        for (name, bytes) in MUSL {
            let path = folder.0.join(name);
            write(&path, bytes)?;
            command.arg(path);
        }
        command.arg("-Wl,--end-group");
    } else {
        command.arg(&runtime).args(LIBRARIES.split_whitespace());
    }
    command.arg(if cfg!(target_os = "macos") {
        "-Wl,-dead_strip"
    } else {
        "-Wl,--gc-sections"
    });
    command.arg("-o").arg(&ready.0);
    let result = command.output().map_err(|error| no_clang(&clang, &error))?;
    if !result.status.success() {
        let errors = String::from_utf8_lossy(&result.stderr);
        // This is how `clang` 14 answers to `ptr`.
        let old = errors.contains("opaque-pointers");
        let advice = if old {
            ", `clang` 15 or newer is needed"
        } else {
            ""
        };
        return Err(format!(
            "`{}` could not build the program{advice}:\n{}",
            clang.display(),
            errors.trim_end()
        ));
    }
    fs::rename(&ready.0, output).map_err(|error| cannot(output, error))
}

/// Makes a folder that was not there. A stopped build leaves its folder, and a later process can
/// get the same number, so a taken name gets one more number.
fn new_folder(parent: &Path, name: &str) -> Result<PathBuf, (PathBuf, io::Error)> {
    let mut folder = parent.join(name);
    for number in 1.. {
        match fs::create_dir(&folder) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && number < 1000 => {
                folder = parent.join(format!("{name}-{number}"));
            }
            Err(error) => return Err((folder, error)),
            Ok(()) => break,
        }
    }
    Ok(folder)
}

fn no_clang(clang: &OsStr, error: &io::Error) -> String {
    let advice = if cfg!(target_os = "macos") {
        "Install it with `xcode-select --install`"
    } else {
        "Install the package `clang`"
    };
    let clang = OsString::from(clang);
    format!(
        "cannot start `{}`: {error}. {advice} or write the path to `clang` in {CLANG}",
        clang.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_is_inside() {
        assert!(RUNTIME.starts_with(b"!<arch>\n"));
        assert!(RUNTIME.len() > 100_000);
    }

    #[test]
    fn folder_of_a_stopped_build_is_not_in_the_way() {
        let parent = env::temp_dir().join(format!("dzyga-link-test-{}", process::id()));
        let _ = fs::remove_dir_all(&parent);
        fs::create_dir(&parent).unwrap();
        let parent = Temporary(parent);
        let names = [(); 3].map(|()| new_folder(&parent.0, "build").unwrap());
        assert_eq!(
            names,
            ["build", "build-1", "build-2"].map(|name| parent.0.join(name))
        );
        // Other errors are not hidden.
        let (folder, error) = new_folder(&parent.0.join("none"), "build").unwrap_err();
        assert_eq!(folder, parent.0.join("none").join("build"));
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }
}
