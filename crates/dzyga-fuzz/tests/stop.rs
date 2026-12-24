//! Nothing keeps running after `dzyga-fuzz`, even if it was killed.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use std::{fs, thread};

/// Instead of `dzyga`: the build is fast, the compiled program ends at once, and `run` does not
/// end by itself in time.
/// Writes the ids of itself and of the process that has started it.
const DZYGA: &str = "#!/bin/sh
if [ \"$1\" = build ]; then
  printf '#!/bin/sh\\n' > a.out
  chmod +x a.out
  exit 0
fi
echo $$ $PPID > \"${0%/*}/new.$$\"
mv \"${0%/*}/new.$$\" \"${0%/*}/ids.$$\"
exec sleep 120
";

fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("stop_{name}"));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    let dzyga = folder.join("dzyga");
    fs::write(&dzyga, DZYGA).unwrap();
    fs::set_permissions(&dzyga, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(folder.join("a.dzg"), "puts 1\n").unwrap();
    folder
}

fn fuzz(folder: &Path, args: &[&str]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_dzyga-fuzz"))
        .args(args)
        .current_dir(folder)
        .env("DZYGA", folder.join("dzyga"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

fn ids(folder: &Path) -> Vec<String> {
    let files = fs::read_dir(folder).unwrap().map(|file| file.unwrap());
    files
        .filter(|file| file.file_name().to_string_lossy().starts_with("ids."))
        .flat_map(|file| {
            let text = fs::read_to_string(file.path()).unwrap();
            text.split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>()
        })
        .collect()
}

fn is_alive(id: &str) -> bool {
    let ps = Command::new("ps").args(["-p", id]).output().unwrap();
    ps.status.success()
}

fn within(seconds: u64, mut ready: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(seconds) {
        if ready() {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    false
}

#[track_caller]
fn check_killed(name: &str, args: &[&str], programs: usize) {
    let folder = folder(name);
    let mut main = fuzz(&folder, args);
    let started = within(60, || ids(&folder).len() == programs * 2);
    main.kill().unwrap();
    main.wait().unwrap();
    assert!(started, "the programs have not started");
    let ids = ids(&folder);
    // Less than the 20 seconds one program can take: after them it is stopped anyway.
    let gone = within(10, || !ids.iter().any(|id| is_alive(id)));
    assert!(gone, "still running: {ids:?}");
}

#[test]
fn nothing_is_left_after_a_killed_run() {
    let args = ["build", "--seconds", "600", "--jobs", "2"];
    check_killed("run", &args, 2);
}

#[test]
fn nothing_is_left_after_a_killed_reduce() {
    check_killed("reduce", &["reduce", "build", "a.dzg"], 1);
}

#[test]
fn nothing_is_left_when_the_time_is_over() {
    // On a busy machine the programs may not start in time.
    for seconds in ["1", "4", "16"] {
        let folder = folder("time");
        let args = ["build", "--seconds", seconds, "--jobs", "2"];
        assert!(fuzz(&folder, &args).wait().unwrap().success());
        let ids = ids(&folder);
        // It waits for them, so they are gone at once.
        let left: Vec<_> = ids.iter().filter(|id| is_alive(id)).collect();
        assert!(left.is_empty(), "still running: {left:?}");
        if !ids.is_empty() {
            return;
        }
    }
    panic!("the programs have not started");
}

/// A person can run it from a script, where stdin is empty.
#[test]
fn check_does_not_need_stdin() {
    let folder = folder("check");
    let status = fuzz(&folder, &["check", "text", "a.dzg"]).wait().unwrap();
    assert_eq!(status.code(), Some(0));
}
