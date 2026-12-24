//! The input of the program: lines for `gets` and for the console.

use std::io::{self, BufRead, BufReader, ErrorKind, Read};

use crate::ops::Outcome;
use crate::value::Value;

const NOT_TEXT: &str = "the input line is not UTF-8 text";

/// Input that is read line by line.
pub struct Input<'a> {
    from: BufReader<&'a mut dyn Read>,
    /// The input has ended. A terminal can give more lines after that, but `gets` does not read
    /// them.
    ended: bool,
}

impl<'a> Input<'a> {
    pub fn new(from: &'a mut dyn Read) -> Self {
        Self {
            from: BufReader::new(from),
            ended: false,
        }
    }

    /// Keep reading even if the input has ended: Ctrl+D in a terminal ends only one
    /// read.
    pub fn reopen(&mut self) {
        self.ended = false;
    }

    /// Whether the next `gets` may wait: there is no whole line yet.
    pub fn may_wait(&self) -> bool {
        !self.ended && !self.from.buffer().contains(&b'\n')
    }

    /// The next line without the line break at the end, or `nil`. The error is a text for `panic`.
    pub fn line(&mut self) -> Outcome {
        let line = self.bytes();
        let line = line.map_err(|error| format!("could not read the input: {}", reason(&error)))?;
        let Some(line) = line else {
            return Ok(Value::Nil);
        };
        match String::from_utf8(line) {
            Ok(line) => Ok(Value::Str(line.into())),
            Err(_) => Err(NOT_TEXT.into()),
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
