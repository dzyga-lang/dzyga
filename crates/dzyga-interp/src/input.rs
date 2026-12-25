//! The input of the program: lines for `gets` and for the console.

use std::io::{self, BufRead, BufReader, ErrorKind, Read};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::value::Value;

pub const NOT_TEXT: &str = "the input line is not UTF-8 text";

/// The text of the `panic` after Ctrl+C.
pub const STOPPED: &str = "stopped by Ctrl+C";

/// Why `gets` has no line.
pub enum NoLine {
    /// Ctrl+C stops the code.
    Stopped,
    /// The message of `InputError`.
    Failed(String),
}

/// Gives lines for `gets` instead of the stream: the one who edits text in the terminal can
/// already hold what is typed ahead.
pub trait Lines {
    /// The next line without the line break at the end. `None` if the input has ended.
    fn line(&self) -> Result<Option<String>, NoLine>;
}

/// Input that is read line by line.
pub struct Input<'a> {
    from: BufReader<&'a mut dyn Read>,
    lines: Option<Rc<dyn Lines>>,
    stop: Arc<AtomicBool>,
    signal: Arc<AtomicUsize>,
    /// The input has ended. A terminal can give more lines after that, but `gets` does not read
    /// them.
    ended: bool,
}

impl<'a> Input<'a> {
    pub fn new(from: &'a mut dyn Read) -> Self {
        Self {
            from: BufReader::new(from),
            lines: None,
            stop: Arc::default(),
            signal: Arc::default(),
            ended: false,
        }
    }

    /// From now on `gets` takes lines from here.
    pub fn read_from(&mut self, lines: Rc<dyn Lines>) {
        self.lines = Some(lines);
    }

    /// When somebody sets this flag, the code that is running stops with a `panic`, and the flag
    /// is cleared.
    pub fn stop_with(&mut self, flag: Arc<AtomicBool>) {
        self.stop = flag;
    }

    /// When somebody writes a number here, the program has to stop its actors and end with this
    /// code.
    pub(crate) fn end_with(&mut self, code: Arc<AtomicUsize>) {
        self.signal = code;
    }

    /// The code after a signal, if it has come.
    pub(crate) fn signal(&self) -> Option<u8> {
        match self.signal.load(Ordering::Relaxed) {
            0 => None,
            code => Some(code as u8),
        }
    }

    pub(crate) fn stop_flag(&self) -> Arc<AtomicBool> {
        self.stop.clone()
    }

    /// Ctrl+C that came when nothing was running stops nothing.
    pub fn forget_stop(&self) {
        self.stop.store(false, Ordering::Relaxed);
    }

    /// Keep reading even if the input has ended: Ctrl+D in a terminal ends only one
    /// read.
    pub fn reopen(&mut self) {
        self.ended = false;
    }

    /// Whether the next `gets` may wait: there is no whole line yet.
    pub fn may_wait(&self) -> bool {
        !self.ended && (self.lines.is_some() || !self.from.buffer().contains(&b'\n'))
    }

    /// The next line without the line break at the end, or `nil`. A line that is not text is
    /// read too: the next call gives the line after it.
    pub fn line(&mut self) -> Result<Value, NoLine> {
        if let Some(lines) = &self.lines {
            if self.ended {
                return Ok(Value::Nil);
            }
            // It could have come right before this `gets`.
            if self.stop.swap(false, Ordering::Relaxed) {
                return Err(NoLine::Stopped);
            }
            let line = lines.line()?;
            self.ended = line.is_none();
            return Ok(line.map_or(Value::Nil, |line| Value::Str(line.into())));
        }
        let line = self.bytes();
        let line = line.map_err(|error| {
            NoLine::Failed(format!("could not read the input: {}", reason(&error)))
        })?;
        let Some(line) = line else {
            return Ok(Value::Nil);
        };
        match String::from_utf8(line) {
            Ok(line) => Ok(Value::Str(line.into())),
            Err(_) => Err(NoLine::Failed(NOT_TEXT.into())),
        }
    }

    /// The next line of code for the console. `None` if the input has ended. The second `Err` is a
    /// line that was read but could not be understood.
    pub fn code(&mut self) -> Result<Option<Result<String, &'static str>>, String> {
        let line = self.bytes().map_err(|error| reason(&error))?;
        Ok(line.map(|line| String::from_utf8(line).map_err(|_| NOT_TEXT)))
    }

    /// The next line without the line break at the end.
    fn bytes(&mut self) -> io::Result<Option<Vec<u8>>> {
        if self.ended {
            return Ok(None);
        }
        let mut line = Vec::new();
        self.from.read_until(b'\n', &mut line)?;
        if line.pop_if(|last| *last == b'\n').is_some() {
            line.pop_if(|last| *last == b'\r');
        } else {
            self.ended = true;
            if line.is_empty() {
                return Ok(None);
            }
        }
        Ok(Some(line))
    }
}

fn reason(error: &io::Error) -> String {
    match error.kind() {
        ErrorKind::IsADirectory => "it is a directory".into(),
        _ => error.to_string(),
    }
}
