//! The process that runs tests. It does not read files: the command gives it their texts and the
//! numbers of tests, functions with contracts go after all tests. If the program has `before_worker`,
//! before them comes the number of the process, or 0 if there are only contracts.

use std::cell::RefCell;
use std::io::{self, LineWriter, StdoutLock, Write};
use std::sync::mpsc;
use std::{process, thread};

use dzyga_interp::{
    RustCrates, Sequences, Settings, TestEnv, Verdict, check_contract, contract_checks,
    run_before_worker, run_test,
};

use super::examples;
use super::messages::{self, Message};
use crate::Show;

/// How many lines of one test we show.
const MAX_LINES: usize = 1000;
/// And how many bytes: a single line can be very long too.
const MAX_SIZE: usize = 1024 * 1024;

/// Runs tests while the command gives them. `Err` if there is nobody left to talk to.
pub fn serve() -> Result<u8, ()> {
    let quiet = |_: io::Error| ();
    let mut project = messages::read_project(&mut io::stdin()).map_err(quiet)?;
    let system = messages::read_system(&mut io::stdin()).map_err(quiet)?;
    let crates = messages::read_crates(&mut io::stdin()).map_err(quiet)?;
    let seed = messages::read_seed(&mut io::stdin()).map_err(quiet)?;

    // The input closed, so the command is gone and we end at once: the test may be endless.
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

    // The command has already reported errors and warnings.
    let mut program = examples::compile(&mut project, Show::Nothing)?;
    let settings = Settings::gather(&program, system).map_err(|_| ())?;
    // Our own output is for messages, so what Rust prints goes another way.
    let settings = settings.with_rust(RustCrates::new(crates, true));
    let project = &project;
    let mut out = io::stdout().lock();
    Message::Ready.write(&mut out).map_err(quiet)?;
    let mut sequences = Sequences::default();
    let number = if program.before_worker.is_empty() {
        0
    } else {
        let Ok(number) = numbers.recv() else {
            return Ok(0);
        };
        number
    };
    if number > 0 {
        let env = TestEnv {
            sequences: &mut sequences,
            sources: &project.sources,
            settings: &settings,
            out: &mut LineWriter::new(io::stderr()),
            errors: &mut io::stderr(),
            failed: &mut |error| {
                let text = shorten(error.render(&project.sources));
                Message::Failed(text).write(&mut out)
            },
        };
        run_before_worker(&program, number as i64, env).map_err(quiet)?;
        Message::Done.write(&mut out).map_err(quiet)?;
    }
    let mut checks = None;
    for test in numbers {
        if let Some(check) = test.checked_sub(program.tests.len()) {
            let checks = checks.get_or_insert_with(|| contract_checks(&program));
            let sources = &project.sources;
            let verdict = check_contract(&mut program, &checks[check], seed, sources, &settings);
            let message = match verdict {
                Verdict::Passed => None,
                Verdict::Broken { call, error } => {
                    let text = format!("broken by: {call}\n{}", error.render(sources));
                    Some(Message::Failed(shorten(text)))
                }
                Verdict::Skipped(reason) => Some(Message::Skipped(reason)),
            };
            for message in message.into_iter().chain([Message::Done]) {
                message.write(&mut out).map_err(quiet)?;
            }
            continue;
        }
        let printed = RefCell::new(Printed::new(&mut out));
        let env = TestEnv {
            sequences: &mut sequences,
            sources: &project.sources,
            settings: &settings,
            out: &mut Shared(&printed),
            errors: &mut Shared(&printed),
            failed: &mut |error| {
                let text = error.render(&project.sources);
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
        text.push_str("\n... the rest is not shown");
    }
    text
}

/// What one test printed. Each part is sent at once: the test may be stopped.
struct Printed<'a, 'b> {
    to: &'a mut StdoutLock<'b>,
    lines: usize,
    size: usize,
    /// Nothing more is sent.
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
        // Of a line that is too long we show the start and never cut a character in half.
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

/// `puts` and `dbg` write to the same place, so their order is kept.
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
