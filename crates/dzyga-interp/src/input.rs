//! Ввод программы: строки для `gets` и для консоли.

use std::io::{self, BufRead, BufReader, ErrorKind, Read};

use crate::ops::Outcome;
use crate::value::Value;

const NOT_TEXT: &str = "строка ввода не в UTF-8";

/// Ввод, который читают строками.
pub struct Input<'a> {
    from: BufReader<&'a mut dyn Read>,
    /// Ввод закончился. Терминал после этого может дать ещё строки, но `gets` их не читает.
    ended: bool,
}

impl<'a> Input<'a> {
    pub fn new(from: &'a mut dyn Read) -> Self {
        Self {
            from: BufReader::new(from),
            ended: false,
        }
    }

    /// Читать дальше, даже если ввод закончился: Ctrl+D в терминале заканчивает только одно
    /// чтение.
    pub fn reopen(&mut self) {
        self.ended = false;
    }

    /// Может ли следующий `gets` ждать: целой строки ещё нет.
    pub fn may_wait(&self) -> bool {
        !self.ended && !self.from.buffer().contains(&b'\n')
    }

    /// Следующая строка без переноса в конце или `nil`. Ошибка это текст для `panic`.
    pub fn line(&mut self) -> Outcome {
        let line = self.bytes();
        let line =
            line.map_err(|error| format!("не получилось прочитать ввод: {}", reason(&error)))?;
        let Some(line) = line else {
            return Ok(Value::Nil);
        };
        match String::from_utf8(line) {
            Ok(line) => Ok(Value::Str(line.into())),
            Err(_) => Err(NOT_TEXT.into()),
        }
    }

    /// Следующая строка кода для консоли. `None`, если ввод закончился. Второй `Err` это строка,
    /// которую прочитать получилось, а понять нет.
    pub fn code(&mut self) -> Result<Option<Result<String, &'static str>>, String> {
        let line = self.bytes().map_err(|error| reason(&error))?;
        Ok(line.map(|line| String::from_utf8(line).map_err(|_| NOT_TEXT)))
    }

    /// Следующая строка без переноса в конце.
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
        ErrorKind::IsADirectory => "это папка".into(),
        _ => error.to_string(),
    }
}
