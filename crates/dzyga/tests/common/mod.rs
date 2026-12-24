//! Общее для тестов команды. Каждый файл тестов берёт отсюда только часть.
#![allow(dead_code)]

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

/// Столько ждём программу, прежде чем решить, что она зависла.
pub const LIMIT: Duration = Duration::from_secs(30);

/// Останавливает программу, даже если тест упал.
pub struct Running(pub Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Пустая папка `имя` с этими файлами.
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

/// Номера всех процессов и их родителей, кроме уже закончившихся.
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

/// Из этих процессов не осталось ни одного. Если остались, останавливает их сам.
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
            panic!("остались процессы {left:?}");
        }
        thread::sleep(Duration::from_millis(10));
    }
}
