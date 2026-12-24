//! Команда `dzyga console`: читает код строками, выполняет и печатает ответ.

use std::io::{self, BufWriter, IsTerminal, Read, Write};

use dzyga_interp::{Input, Session, Stop, Streams};
use dzyga_ir::Added;
use dzyga_syntax::{Error, Sources, Tree, check_last, parse_part};

use crate::project::{self, Project};
use crate::{as_warnings, wrong_output};

#[cfg(test)]
mod tests;

/// Открывает консоль, даёт код выхода. О проблеме сообщает сам.
pub fn console() -> Result<u8, ()> {
    let project = match project::current_root() {
        Some(root) => Project::read_all(&root)?,
        None => Project {
            sources: Sources::default(),
            code: 0,
        },
    };
    let stdin = io::stdin();
    let is_terminal = stdin.is_terminal();
    let out = &mut BufWriter::new(io::stdout().lock());
    talk(
        project,
        &mut stdin.lock(),
        is_terminal,
        out,
        &mut io::stderr(),
    )
}

/// То же, но читает и пишет туда, куда скажут.
fn talk(
    project: Project,
    input: &mut dyn Read,
    is_terminal: bool,
    out: &mut dyn Write,
    errors: &mut dyn Write,
) -> Result<u8, ()> {
    let trees = project.parse().map_err(|found| {
        show(errors, &project.sources, found);
    })?;
    let opened = dzyga_ir::Console::open(&trees, &project.sources);
    show(errors, &project.sources, as_warnings(opened.warnings));
    let ir = opened
        .console
        .map_err(|found| show(errors, &project.sources, found))?;
    let mut input = Input::new(input);
    let streams = Streams {
        sources: &project.sources,
        out,
        errors,
    };
    let started = Session::start(ir.program(), &mut input, streams);
    let session = match started {
        Ok(session) => session,
        Err(stop) => {
            let code = flush(out).and_then(|()| match stop {
                Stop::Exit { code, .. } => Ok(code),
                Stop::Panic(error) | Stop::Raised(error) => {
                    show(errors, &project.sources, vec![error]);
                    Err(())
                }
                Stop::Output(error) => {
                    wrong_output(error);
                    Err(())
                }
            });
            return code;
        }
    };
    let console = Console {
        sources: project.sources,
        trees,
        ir,
        session,
        number: 1,
        input,
        is_terminal,
        out,
        errors,
    };
    console.talk()
}

/// Незаконченный ввод.
#[derive(Default)]
struct Pending {
    /// Строки, у каждой в конце перенос.
    text: String,
    /// Что показать, если продолжения не будет.
    errors: Vec<Error>,
}

struct Console<'a> {
    /// Файлы проекта и вводы, которые уже выполнили или отклонили.
    sources: Sources,
    trees: Vec<Tree>,
    ir: dzyga_ir::Console,
    session: Session,
    /// Номер ввода, который сейчас читаем.
    number: usize,
    input: Input<'a>,
    is_terminal: bool,
    out: &'a mut dyn Write,
    errors: &'a mut dyn Write,
}

impl Console<'_> {
    fn talk(mut self) -> Result<u8, ()> {
        let mut pending = Pending::default();
        loop {
            let is_new = pending.text.is_empty();
            if self.is_terminal {
                // Конец ввода здесь мог увидеть `gets`.
                self.input.reopen();
                let sign = if is_new { '>' } else { '*' };
                let prompt = write!(self.out, "dzyga {}{sign} ", self.number);
                prompt.map_err(wrong_output)?;
            }
            // Сначала человек видит всё, что уже напечатано.
            flush(self.out)?;
            let line = self.input.code().map_err(|reason| {
                let _ = writeln!(self.errors, "dzyga: не получилось прочитать ввод: {reason}");
            })?;
            match line {
                None => {
                    if self.is_terminal {
                        // Курсор остался после приглашения.
                        writeln!(self.out).map_err(wrong_output)?;
                    }
                    if is_new {
                        flush(self.out)?;
                        return Ok(0);
                    }
                    let Pending { text, errors } = std::mem::take(&mut pending);
                    self.refuse(text, errors)?;
                }
                Some(Err(problem)) => {
                    pending = Pending::default();
                    self.number += 1;
                    flush(self.out)?;
                    let _ = writeln!(self.errors, "dzyga: {problem}");
                }
                Some(Ok(line)) => {
                    pending.text += &line;
                    pending.text.push('\n');
                    if let Some(code) = self.read(&mut pending)? {
                        return Ok(code);
                    }
                }
            }
        }
    }

    /// Разбирает прочитанное и выполняет, если оно закончено. `Some`, если консоль закончилась с
    /// этим кодом.
    fn read(&mut self, pending: &mut Pending) -> Result<Option<u8>, ()> {
        let start = self.sources.next_start();
        let parsed = parse_part(&pending.text, start, &self.ir.vars());
        let tree = match parsed {
            Err(broken) if broken.unfinished => {
                pending.errors = broken.errors;
                return Ok(None);
            }
            Err(broken) => {
                let text = std::mem::take(&mut pending.text);
                self.refuse(text, broken.errors)?;
                return Ok(None);
            }
            Ok(tree) => tree,
        };
        let text = std::mem::take(&mut pending.text);
        // Пустые строки и комментарии.
        if tree.body.is_empty() {
            return Ok(None);
        }
        self.trees.push(tree);
        if let Err(errors) = check_last(&self.trees) {
            self.trees.pop();
            self.refuse(text, errors)?;
            return Ok(None);
        }
        self.run(text)
    }

    /// Ввод с ошибкой до запуска.
    fn refuse(&mut self, text: String, errors: Vec<Error>) -> Result<(), ()> {
        self.name_input(text);
        self.show(errors)
    }

    /// Даёт тексту ввода имя: теперь на него могут указывать ошибки.
    fn name_input(&mut self, text: String) {
        self.sources.add(format!("(console {})", self.number), text);
        self.number += 1;
    }

    /// Выполняет ввод, его дерево последнее в `trees`.
    fn run(&mut self, text: String) -> Result<Option<u8>, ()> {
        self.name_input(text);
        let tree = self.trees.last().expect("дерево только что добавили");
        let Added { func, warnings } = self.ir.add(tree);
        self.show(as_warnings(warnings))?;
        let func = match func {
            Ok(func) => func,
            Err(errors) => {
                self.trees.pop();
                self.show(errors)?;
                return Ok(None);
            }
        };
        let streams = Streams {
            sources: &self.sources,
            out: self.out,
            errors: self.errors,
        };
        let program = self.ir.program();
        let result = self.session.run(program, func, &mut self.input, streams);
        let vars = self.session.keep();
        let session = &self.session;
        self.ir.keep(&vars, |id| session.has_constant(id));
        match result {
            Ok(None) => {}
            Ok(Some(value)) => writeln!(self.out, "=> {value}").map_err(wrong_output)?,
            Err(Stop::Panic(error) | Stop::Raised(error)) => self.show(vec![error])?,
            Err(Stop::Exit { code, .. }) => {
                flush(self.out)?;
                return Ok(Some(code));
            }
            Err(Stop::Output(error)) => {
                wrong_output(error);
                return Err(());
            }
        }
        Ok(None)
    }

    fn show(&mut self, errors: Vec<Error>) -> Result<(), ()> {
        // Оба потока могут идти в одно место, порядок там как в программе.
        flush(self.out)?;
        show(self.errors, &self.sources, errors);
        Ok(())
    }
}

fn flush(out: &mut dyn Write) -> Result<(), ()> {
    out.flush().map_err(wrong_output)
}

fn show(to: &mut dyn Write, sources: &Sources, errors: Vec<Error>) {
    for error in errors {
        // Без этой записи консоль работает так же.
        let _ = writeln!(to, "{}", error.render(sources));
    }
}
