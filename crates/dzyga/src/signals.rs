//! SIGTERM and Ctrl+C in a program with actors: they have to stop first.

use std::io::{self, Read};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::Duration;

use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::flag;

/// How often to look for a signal while the program waits for a line.
const PAUSE: Duration = Duration::from_millis(50);

/// From now on the first signal only writes the code the program has to end with, and the second one
/// ends the process at once.
pub fn catch() -> io::Result<Arc<AtomicUsize>> {
    let code = Arc::new(AtomicUsize::new(0));
    let is_second = Arc::new(AtomicBool::new(false));
    for signal in [SIGTERM, SIGINT] {
        // They run in this order.
        flag::register_conditional_default(signal, is_second.clone())?;
        flag::register_usize(signal, code.clone(), 128 + signal as usize)?;
        flag::register(signal, is_second.clone())?;
    }
    Ok(code)
}

type Bytes = io::Result<Vec<u8>>;

/// The input of the program that ends when a signal comes. The system cannot interrupt a read, so
/// another thread does it.
pub struct Input {
    code: Arc<AtomicUsize>,
    reader: Option<(Sender<usize>, Receiver<Bytes>)>,
}

impl Input {
    pub fn new(code: Arc<AtomicUsize>) -> Self {
        Self { code, reader: None }
    }
}

impl Read for Input {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.reader.is_none() {
            let (ask, asked) = channel();
            let (answer, answers) = channel();
            let read = move || {
                for size in asked {
                    let mut bytes = vec![0; size];
                    let result = io::stdin().read(&mut bytes);
                    let result = result.map(|count| {
                        bytes.truncate(count);
                        bytes
                    });
                    if answer.send(result).is_err() {
                        break;
                    }
                }
            };
            thread::Builder::new().spawn(read)?;
            self.reader = Some((ask, answers));
        }
        let (ask, answers) = self.reader.as_ref().expect("it was just started");
        if self.code.load(Ordering::Relaxed) != 0 {
            return Ok(0);
        }
        let gone = |_| io::Error::other("the reading thread has stopped");
        ask.send(buffer.len()).map_err(|_| gone(()))?;
        loop {
            match answers.recv_timeout(PAUSE) {
                Ok(bytes) => {
                    let bytes = bytes?;
                    buffer[..bytes.len()].copy_from_slice(&bytes);
                    return Ok(bytes.len());
                }
                Err(RecvTimeoutError::Timeout) if self.code.load(Ordering::Relaxed) == 0 => {}
                Err(RecvTimeoutError::Timeout) => return Ok(0),
                Err(RecvTimeoutError::Disconnected) => return Err(gone(())),
            }
        }
    }
}
