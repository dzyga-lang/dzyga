//! Shared by the tests of the command. Each test file takes only a part of this.
#![allow(dead_code)]

#[cfg(unix)]
pub mod terminal;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Child;
#[cfg(unix)]
use std::process::Command;
#[cfg(unix)]
use std::thread;
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

/// How long we wait for a program before deciding that it hangs.
pub const LIMIT: Duration = Duration::from_secs(30);

/// Stops the program even if the test failed.
pub struct Running(pub Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// An empty directory `name` with these files.
pub fn save_project(name: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&folder);
    for (file, text) in files {
        let path = folder.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    folder
}

/// Numbers of all processes and of their parents, except those that have already ended.
#[cfg(unix)]
pub fn processes() -> Vec<(u32, u32)> {
    let out = Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,stat="])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let lines = text.lines().filter_map(|line| {
        let mut parts = line.split_whitespace();
        let ids = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
        parts
            .next()
            .is_some_and(|state| !state.starts_with('Z'))
            .then_some(ids)
    });
    lines.collect()
}

#[cfg(unix)]
pub fn children(parent: u32) -> Vec<u32> {
    let all = processes().into_iter();
    all.filter(|(_, of)| *of == parent)
        .map(|(id, _)| id)
        .collect()
}

#[cfg(unix)]
pub fn kill(signal: &str, id: u32) {
    let status = Command::new("kill")
        .args([format!("-{signal}"), id.to_string()])
        .status();
    assert!(status.unwrap().success());
}

/// None of these processes is left. If some are, stops them itself.
#[cfg(unix)]
#[track_caller]
pub fn check_gone(ids: &[u32]) {
    let left = || -> Vec<u32> {
        let all = processes().into_iter().map(|(id, _)| id);
        all.filter(|id| ids.contains(id)).collect()
    };
    let start = Instant::now();
    while !left().is_empty() {
        if start.elapsed() > LIMIT {
            let left = left();
            left.iter().for_each(|id| kill("KILL", *id));
            panic!("processes are left: {left:?}");
        }
        thread::sleep(Duration::from_millis(10));
    }
}
