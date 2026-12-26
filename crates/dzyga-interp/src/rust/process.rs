//! The process of one crate. It gets a socket instead of the input: when `dzyga` is gone, even
//! killed, the socket closes and the process ends by itself.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

/// How long one step can wait. After it somebody looks at Ctrl+C and at the clock.
const STEP: Duration = Duration::from_millis(10);
/// How long the process can live after it has closed the socket.
const END: Duration = Duration::from_secs(1);
/// How much is read at once.
const PIECE: usize = 64 << 10;
/// The length before a call and before an answer.
const LENGTH: usize = 8;

pub struct Process {
    child: Child,
    socket: UnixStream,
    /// The call and how much of it is already sent.
    call: Vec<u8>,
    sent: usize,
    /// What has already come from the answer.
    answer: Vec<u8>,
    piece: Box<[u8]>,
    /// What Rust prints, if it does not go right to the terminal.
    printed: Option<File>,
}

pub enum Step {
    /// The call has not ended yet.
    Waits,
    Answer(Vec<u8>),
    /// The process has ended, and this is why.
    Ended(String),
    TooBig,
}

/// A file without a name: one end to write and one to read. Unlike a pipe it never gets full, and
/// nobody has to read it while Rust is working.
fn nameless() -> io::Result<(File, File)> {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    loop {
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("dzyga-rust-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let mut options = OpenOptions::new();
        let options = options.append(true).create_new(true).mode(0o600);
        let write = match options.open(&path) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            file => file?,
        };
        let read = File::open(&path);
        fs::remove_file(&path)?;
        return Ok((write, read?));
    }
}

impl Process {
    pub fn start(program: &Path, is_captured: bool) -> io::Result<Self> {
        let (socket, theirs) = UnixStream::pair()?;
        socket.set_read_timeout(Some(STEP))?;
        socket.set_write_timeout(Some(STEP))?;
        let mut command = Command::new(program);
        // Ctrl+C is for `dzyga`: actors can still call Rust while they stop.
        command
            .stdin(Stdio::from(OwnedFd::from(theirs)))
            .process_group(0);
        let mut printed = None;
        if is_captured {
            let (write, read) = nameless()?;
            command.stdout(write.try_clone()?).stderr(write);
            printed = Some(read);
        }
        let child = command.spawn()?;
        // `command` holds the other end of the socket, and it closes here.
        drop(command);
        Ok(Self {
            child,
            socket,
            call: Vec::new(),
            sent: 0,
            answer: Vec::new(),
            piece: vec![0; PIECE].into(),
            printed,
        })
    }

    /// The process can end between calls too, for example because of its own thread.
    pub fn has_ended(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    pub fn call(&mut self, call: Vec<u8>) {
        self.call = (call.len() as u64).to_le_bytes().to_vec();
        self.call.extend(call);
        self.sent = 0;
        self.answer = Vec::new();
    }

    /// Sends and reads for some time.
    pub fn step(&mut self, max: usize) -> Step {
        let until = Instant::now() + STEP;
        loop {
            let result = if self.sent < self.call.len() {
                self.send()
            } else {
                self.receive()
            };
            match result {
                Ok(0) => return Step::Ended(self.end()),
                Ok(_) => {}
                Err(error) => match error.kind() {
                    ErrorKind::WouldBlock | ErrorKind::TimedOut => return Step::Waits,
                    ErrorKind::Interrupted => {}
                    _ => return Step::Ended(self.end()),
                },
            }
            if let Some((length, answer)) = self.answer.split_first_chunk::<LENGTH>() {
                let length = u64::from_le_bytes(*length);
                if length > max as u64 {
                    return Step::TooBig;
                }
                if answer.len() as u64 >= length {
                    let mut answer = std::mem::take(&mut self.answer);
                    // What is after it is not an answer to anything.
                    answer.truncate(LENGTH + length as usize);
                    answer.drain(..LENGTH);
                    return Step::Answer(answer);
                }
            }
            if Instant::now() > until {
                return Step::Waits;
            }
        }
    }

    fn send(&mut self) -> io::Result<usize> {
        let sent = self.socket.write(&self.call[self.sent..])?;
        self.sent += sent;
        if self.sent == self.call.len() {
            self.call = Vec::new();
            self.sent = 0;
        }
        Ok(sent)
    }

    fn receive(&mut self) -> io::Result<usize> {
        let size = self.socket.read(&mut self.piece)?;
        self.answer.extend(&self.piece[..size]);
        Ok(size)
    }

    /// Why the process has ended.
    fn end(&mut self) -> String {
        let until = Instant::now() + END;
        while Instant::now() < until {
            match self.child.try_wait() {
                Ok(Some(status)) => return status.to_string(),
                Ok(None) => thread::sleep(Duration::from_millis(1)),
                Err(_) => break,
            }
        }
        "it does not answer".into()
    }

    /// Writes what Rust has printed.
    pub fn pour(&mut self, out: &mut dyn Write) -> io::Result<()> {
        if let Some(printed) = &mut self.printed {
            io::copy(printed, out)?;
        }
        Ok(())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // It could have already ended.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
