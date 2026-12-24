//! Процесс, который выполняет тесты. Файл он не читает: текст и номера тестов даёт команда.

use std::cell::RefCell;
use std::io::{self, StdoutLock, Write};
use std::sync::mpsc;
use std::{process, thread};

use dzyga_interp::{TestEnv, run_test};
use dzyga_ir::lower_tests;

use super::messages::{self, Message};
use crate::{Source, compile};

/// Сколько строк одного теста показываем.
const MAX_LINES: usize = 1000;
/// И сколько байт: одна строка тоже бывает очень длинной.
const MAX_SIZE: usize = 1024 * 1024;

/// Выполняет тесты, пока команда их даёт. `Err`, если говорить больше не с кем.
pub fn serve(file: String) -> Result<u8, ()> {
    let quiet = |_: io::Error| ();
    let text = messages::read_text(&mut io::stdin()).map_err(quiet)?;
    let source = Source { file, text };

    // Ввод закрылся, значит, команды больше нет, и заканчиваем сразу: тест может быть вечным.
    let (send, numbers) = mpsc::channel();
    let watch = move || {
        while let Ok(number) = messages::read_number(&mut io::stdin()) {
            if send.send(number).is_err() {
                break;
            }
        }
        process::exit(0);
    };
    thread::Builder::new().spawn(watch).map_err(quiet)?;

    // Об ошибках и предупреждениях уже сказала команда.
    let program = compile(&source, lower_tests, false)?;
    let mut out = io::stdout().lock();
    Message::Ready.write(&mut out).map_err(quiet)?;
    for test in numbers {
        let printed = RefCell::new(Printed::new(&mut out));
        let env = TestEnv {
            file: &source.file,
            source: &source.text,
            out: &mut Shared(&printed),
            errors: &mut Shared(&printed),
            failed: &mut |error| {
                let text = error.render(&source.file, &source.text);
                let text = Message::Failed(shorten(text));
                text.write(printed.borrow_mut().to)
            },
        };
        run_test(&program, test, env).map_err(quiet)?;
        Message::Done.write(&mut out).map_err(quiet)?;
    }
    Ok(0)
}

fn shorten(mut text: String) -> String {
    if text.len() > MAX_SIZE {
        text.truncate(text.floor_char_boundary(MAX_SIZE));
        text.push_str("\n... дальше не показано");
    }
    text
}

/// То, что напечатал один тест. Каждую часть отдаём сразу: тест могут остановить.
struct Printed<'a, 'b> {
    to: &'a mut StdoutLock<'b>,
    lines: usize,
    size: usize,
    /// Дальше ничего не отдаём.
    cut: bool,
}

impl<'a, 'b> Printed<'a, 'b> {
    fn new(to: &'a mut StdoutLock<'b>) -> Self {
        Self {
            to,
            lines: 0,
            size: 0,
            cut: false,
        }
    }

    fn add(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.cut || bytes.is_empty() {
            return Ok(());
        }
        let mut fits = 0;
        for line in bytes.split_inclusive(|byte| *byte == b'\n') {
            if self.lines == MAX_LINES || self.size + fits + line.len() > MAX_SIZE {
                self.cut = true;
                break;
            }
            fits += line.len();
            self.lines += usize::from(line.ends_with(b"\n"));
        }
        // От слишком длинной строки показываем начало, символ пополам не режем.
        if self.cut && self.lines < MAX_LINES {
            fits = MAX_SIZE - self.size;
            while fits > 0 && bytes[fits] & 0xC0 == 0x80 {
                fits -= 1;
            }
        }
        self.size += fits;
        if fits > 0 {
            Message::Output(bytes[..fits].to_vec()).write(self.to)?;
        }
        if self.cut {
            Message::Cut.write(self.to)?;
        }
        Ok(())
    }
}

/// `puts` и `dbg` пишут в одно место, поэтому их порядок сохраняется.
struct Shared<'a, 'b, 'c>(&'a RefCell<Printed<'b, 'c>>);

impl Write for Shared<'_, '_, '_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().add(bytes)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
