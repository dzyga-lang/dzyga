//! A terminal for tests: the command thinks that a person types to it.

use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use nix::libc;
use nix::pty::{Winsize, openpty};
use nix::sys::signal::{SigHandler, Signal};

use super::{LIMIT, Running};

const COLUMNS: u16 = 80;

/// The command and the terminal it runs in.
pub struct Terminal {
    keys: File,
    /// Everything that has been written to the terminal.
    written: Arc<(Mutex<Vec<u8>>, Condvar)>,
    /// How much of it `next` has already passed.
    passed: usize,
    process: Running,
}

/// `dzyga` with these arguments. The home folder is the same as the current one, so a test
/// never sees the real history.
pub fn dzyga(folder: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
    command.args(args).current_dir(folder);
    command.env("HOME", folder).env("TERM", "xterm-256color");
    command.env_remove("NO_COLOR");
    command
}

impl Terminal {
    /// The console in the usual terminal.
    pub fn console(folder: &Path) -> Self {
        Self::start(&mut dzyga(folder, &["console"]))
    }

    /// All three streams are the terminal.
    pub fn start(command: &mut Command) -> Self {
        Self::start_with(command, None)
    }

    /// `out` is the file for the output of the command.
    pub fn start_with(command: &mut Command, out: Option<File>) -> Self {
        let size = Winsize {
            ws_row: 50,
            ws_col: COLUMNS,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let pair = openpty(&size, None).unwrap();
        let copy = || Stdio::from(pair.slave.try_clone().unwrap());
        command.stdin(copy()).stderr(copy());
        command.stdout(out.map_or_else(copy, Stdio::from));
        // SAFETY: all calls are allowed between `fork` and `exec`.
        unsafe {
            // Without this the command would open the terminal the tests are run in.
            command.pre_exec(|| {
                nix::unistd::setsid()?;
                // A shell turns Ctrl+C off for what it runs in the background, tests included.
                nix::sys::signal::signal(Signal::SIGINT, SigHandler::SigDfl)?;
                match libc::ioctl(0, libc::TIOCSCTTY as _, 0) {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                }
            });
        }
        let process = Running(command.spawn().unwrap());
        let written = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        let mut from = File::from(pair.master.try_clone().unwrap());
        let to = written.clone();
        thread::spawn(move || {
            let mut part = [0; 4096];
            while let Ok(count @ 1..) = from.read(&mut part) {
                to.0.lock().unwrap().extend_from_slice(&part[..count]);
                to.1.notify_all();
            }
        });
        Self {
            keys: File::from(pair.master),
            written,
            passed: 0,
            process,
        }
    }

    /// Presses these keys one right after another.
    pub fn press(&mut self, keys: &str) {
        self.keys.write_all(keys.as_bytes()).unwrap();
    }

    /// Waits until everything that is written passes the check.
    #[track_caller]
    fn wait(&self, wanted: &str, is_there: impl Fn(&[u8]) -> bool) {
        let start = Instant::now();
        let (written, changed) = &*self.written;
        let mut bytes = written.lock().unwrap();
        while !is_there(&bytes) {
            let left = LIMIT.saturating_sub(start.elapsed());
            if left.is_zero() {
                let screen = screen(&bytes);
                drop(bytes);
                panic!("no {wanted:?} in the terminal, there is:\n{screen}");
            }
            bytes = changed.wait_timeout(bytes, left).unwrap().0;
        }
    }

    /// Waits until the visible text ends with this one.
    #[track_caller]
    pub fn ends(&self, text: &str) {
        self.wait(text, |bytes| screen(bytes).ends_with(text));
    }

    /// Waits for this text after the place where the last such call has found its own.
    #[track_caller]
    pub fn next(&mut self, text: &str) {
        let find = |bytes: &[u8], from: usize| {
            let mut parts = bytes[from..].windows(text.len());
            parts.position(|part| part == text.as_bytes())
        };
        let from = self.passed;
        self.wait(text, |bytes| find(bytes, from).is_some());
        let at = find(&self.written.0.lock().unwrap(), from).unwrap();
        self.passed = from + at + text.len();
    }

    /// The visible text without spaces at the ends of lines.
    pub fn screen(&self) -> String {
        screen(&self.raw())
    }

    /// Everything together with the control codes.
    pub fn raw(&self) -> Vec<u8> {
        self.written.0.lock().unwrap().clone()
    }

    pub fn id(&self) -> u32 {
        self.process.0.id()
    }

    /// Waits for the end of the command.
    #[track_caller]
    pub fn status(&mut self) -> ExitStatus {
        let start = Instant::now();
        loop {
            if let Some(status) = self.process.0.try_wait().unwrap() {
                return status;
            }
            if start.elapsed() > LIMIT {
                panic!("the command goes on:\n{}", self.screen());
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}

/// What a person sees after these bytes. Knows only the codes that the editor uses.
pub fn screen(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut lines: Vec<Vec<char>> = vec![Vec::new()];
    let (mut row, mut col) = (0_usize, 0_usize);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => col = 0,
            '\n' => row += 1,
            '\x08' => col = col.saturating_sub(1),
            '\x1b' if chars.next_if_eq(&'[').is_some() => {
                let mut number = String::new();
                let end = loop {
                    match chars.next() {
                        Some(c) if c.is_ascii_digit() || "?;".contains(c) => number.push(c),
                        end => break end,
                    }
                };
                let count = number.parse().unwrap_or(1);
                match end {
                    Some('A') => row = row.saturating_sub(count),
                    Some('B') => row += count,
                    Some('C') => col += count,
                    Some('D') => col = col.saturating_sub(count),
                    Some('G') => col = count - 1,
                    Some('H') => (row, col) = (0, 0),
                    Some('K') => {
                        if let Some(line) = lines.get_mut(row) {
                            line.truncate(col);
                        }
                    }
                    Some('J') => {
                        if number == "2" {
                            lines.clear();
                        } else {
                            lines.truncate(row + 1);
                            if let Some(line) = lines.get_mut(row) {
                                line.truncate(col);
                            }
                        }
                    }
                    _ => {}
                }
            }
            c if c.is_control() => {}
            c => {
                if col == usize::from(COLUMNS) {
                    (row, col) = (row + 1, 0);
                }
                lines.resize_with(lines.len().max(row + 1), Vec::new);
                let line = &mut lines[row];
                line.resize(line.len().max(col + 1), ' ');
                line[col] = c;
                col += 1;
            }
        }
    }
    lines.resize_with(lines.len().max(row + 1), Vec::new);
    let lines = lines.iter().map(|line| {
        let line: String = line.iter().collect();
        line.trim_end().to_string()
    });
    lines.collect::<Vec<_>>().join("\n")
}
