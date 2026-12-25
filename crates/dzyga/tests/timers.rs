//! Timers in the commands. When exactly they come is checked in `crates/dzyga-interp/tests`.

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use common::{Running, save_project};

fn dzyga(folder: &str, file: &str, args: &[&str]) -> Command {
    let folder = save_project(folder, &[("a.dzg", file.as_bytes())]);
    let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
    command.env_remove("DZYGA_ENV").args(args);
    command.current_dir(folder);
    command
}

/// The program prints into a pipe, and the timer is an hour away.
#[test]
fn output_before_the_wait() {
    let source = "actor A\n  after 3600.seconds do\n  end\nend\nA.spawn\nputs \"ready\"\n";
    let mut command = dzyga("timers_output", source, &["run", "a.dzg"]);
    let process = command.stdout(Stdio::piped()).spawn().unwrap();
    let mut process = Running(process);
    let mut lines = BufReader::new(process.0.stdout.take().unwrap()).lines();
    assert_eq!(lines.next().unwrap().unwrap(), "ready");
    assert!(process.0.try_wait().unwrap().is_none());
}

#[test]
fn exit_code() {
    let source =
        "actor A\n  after 0.seconds do\n    puts \"after\"\n  end\nend\nA.spawn\nputs \"end\"\n";
    let out = dzyga("timers_code", source, &["run", "a.dzg"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "end\nafter\n");
    assert_eq!(out.status.code(), Some(0));
}

/// The console answers at once, and the timer comes with an input after its time.
#[test]
fn console() {
    let mut command = dzyga("timers_console", "", &["console"]);
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut process = Running(command.spawn().unwrap());
    let mut input = process.0.stdin.take().unwrap();
    let mut lines = BufReader::new(process.0.stdout.take().unwrap()).lines();
    let code = "actor A\n  after 1.seconds do\n    puts \"late\"\n  end\nend\na = A.spawn\n7\n";
    let start = Instant::now();
    input.write_all(code.as_bytes()).unwrap();
    let mut next = || lines.next().unwrap().unwrap();
    while next() != "=> 7" {}
    // The timer has been set before this moment, and its time has passed after the pause.
    thread::sleep(Duration::from_secs(2));
    assert!(start.elapsed() > Duration::from_secs(1));
    input.write_all(b"1\n2\n").unwrap();
    drop(input);
    assert_eq!([next(), next(), next()], ["late", "=> 1", "=> 2"]);
    assert!(process.0.wait().unwrap().success());
}

/// The program that only waits for its timers takes the new code too.
#[test]
fn watch() {
    let text = |word: &str| {
        format!(
            "actor A\n  every 1.seconds do\n    puts \"{word}\"\n  end\nend\nA.spawn\nputs \"start\"\n"
        )
    };
    let mut command = dzyga("timers_watch", &text("old"), &["run", "--watch", "a.dzg"]);
    command.stdin(Stdio::null());
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut process = Running(command.spawn().unwrap());
    let mut lines = BufReader::new(process.0.stdout.take().unwrap()).lines();
    let mut errors = process.0.stderr.take().unwrap();
    let mut next = || lines.next().unwrap().unwrap();
    assert_eq!([next(), next()], ["start", "old"]);
    let folder = command.get_current_dir().unwrap();
    std::fs::write(folder.join("a.dzg"), text("new")).unwrap();
    let mut word = next();
    while word == "old" {
        word = next();
    }
    // Not `start`: this is the same program.
    assert_eq!(word, "new");
    drop(process);
    let mut text = String::new();
    errors.read_to_string(&mut text).unwrap();
    assert!(text.contains("a.dzg"), "{text}");
}

#[test]
fn build() {
    let actor = "actor A\n  every 1.seconds do\n  end\n  on Changed do\n  end\nend\n";
    let programs = [
        format!("class Changed\nend\n{actor}A.spawn\n"),
        "class Changed\nend\nEvents.publish(Changed.new)\n".to_string(),
    ];
    for source in programs {
        let mut command = dzyga("timers_build", &source, &["build", "a.dzg"]);
        let out = command.output().unwrap();
        let errors = String::from_utf8(out.stderr).unwrap();
        assert!(errors.starts_with("a.dzg:"), "{errors}");
        assert!(errors.contains("not supported yet"), "{errors}");
        assert_eq!(out.status.code(), Some(1));
        assert!(!command.get_current_dir().unwrap().join("a").exists());
    }
}
