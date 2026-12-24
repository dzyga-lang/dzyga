//! Ввод программы: строки для `gets`.

use std::io::{self, BufRead, BufReader, ErrorKind, Read};

use crate::ops::Outcome;
use crate::value::Value;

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

    /// Может ли следующий `gets` ждать: целой строки ещё нет.
    pub fn may_wait(&self) -> bool {
        !self.ended && !self.from.buffer().contains(&b'\n')
    }

    /// Следующая строка без переноса в конце или `nil`. Ошибка это текст для `panic`.
    pub fn line(&mut self) -> Outcome {
        if self.ended {
            return Ok(Value::Nil);
        }
        let mut line = Vec::new();
        let read = self.from.read_until(b'\n', &mut line);
        read.map_err(|error| format!("не получилось прочитать ввод: {}", reason(&error)))?;
        if line.pop_if(|last| *last == b'\n').is_some() {
            line.pop_if(|last| *last == b'\r');
        } else {
            self.ended = true;
            if line.is_empty() {
                return Ok(Value::Nil);
            }
        }
        match String::from_utf8(line) {
            Ok(line) => Ok(Value::Str(line.into())),
            Err(_) => Err("строка ввода не в UTF-8".into()),
        }
    }
}

fn reason(error: &io::Error) -> String {
    match error.kind() {
        ErrorKind::IsADirectory => "это папка".into(),
        _ => error.to_string(),
    }
}
