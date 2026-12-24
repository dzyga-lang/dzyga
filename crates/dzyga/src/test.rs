//! Команда `dzyga test`: раздаёт тесты процессам и печатает отчёт.

mod messages;
pub mod process;
mod report;

use std::collections::BTreeMap;
use std::env;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use dzyga_ir::{Lowered, lower_project_tests, lower_tests};
use dzyga_syntax::{Error, Span, Tree};

use crate::project::Project;
use crate::{Show, compile, wrong_output};
use messages::Message;
use report::Report;

/// Скрытая команда: процесс, который выполняет тесты.
pub const PROCESS: &str = "__test";

/// Сколько секунд есть у теста вместе с `before` и `after`.
const SECONDS: u64 = 10;
/// Как часто процесс, который ждёт тест, смотрит, не пора ли остановиться.
const LOOK: Duration = Duration::from_millis(100);

/// Чем закончился тест.
#[derive(Default)]
struct Outcome {
    output: Vec<u8>,
    /// Напечатано больше, чем показываем.
    cut: bool,
    /// Поломки уже готовым текстом. Пусто, если тест прошёл.
    failures: Vec<String>,
}

impl Outcome {
    /// `true`, если тест закончился.
    fn add(&mut self, message: Message) -> bool {
        match message {
            Message::Output(bytes) => self.output.extend(bytes),
            Message::Cut => self.cut = true,
            Message::Failed(text) => self.failures.push(text),
            Message::Done => return true,
            Message::Ready => {}
        }
        false
    }
}

/// В проекте запущенного файла нет, а файл сам по себе вычисляет константы по порядку строк.
fn lower_for(project: &Project) -> impl Fn(&[Tree]) -> Lowered {
    |trees| {
        if project.is_real() {
            lower_project_tests(trees, &project.sources)
        } else {
            lower_tests(&trees[0].body)
        }
    }
}

/// Проверяет файл вместе с его проектом, выполняет тесты этого файла и даёт код выхода. О
/// проблеме сообщает сам.
pub fn test(path: &Path) -> Result<u8, ()> {
    let (project, main) = Project::read(path)?;
    run_tests(&project, Some(main))
}

/// То же для тестов всего проекта с этим корнем.
pub fn test_all(root: &Path) -> Result<u8, ()> {
    run_tests(&Project::read_all(root)?, None)
}

/// `only` это номер файла, если нужны тесты только из него.
fn run_tests(project: &Project, only: Option<usize>) -> Result<u8, ()> {
    let program = compile(project, lower_for(project), Show::All)?;
    let only = only.map(|file| project.code()[file].start);
    let is_chosen = |test: &usize| {
        let file = project.sources.file(program.tests[*test].span.start);
        only.is_none_or(|start| file.start == start)
    };
    let tests: Vec<usize> = (0..program.tests.len()).filter(is_chosen).collect();
    let mut out = BufWriter::new(io::stdout().lock());
    if tests.is_empty() {
        let printed = writeln!(out, "Тестов нет").and_then(|()| out.flush());
        return printed.map(|()| 0).map_err(wrong_output);
    }

    let run = Run {
        project,
        tests: tests
            .iter()
            .map(|test| (*test, program.tests[*test].name_span))
            .collect(),
        next: AtomicUsize::new(0),
        stopped: AtomicBool::new(false),
        starting: Mutex::new(()),
    };
    let cores = thread::available_parallelism().map_or(1, usize::from);
    let (send, outcomes) = mpsc::channel();
    thread::scope(|scope| {
        for _ in 0..cores.min(tests.len()) {
            let (run, done) = (&run, send.clone());
            let started = thread::Builder::new().spawn_scoped(scope, move || run.work(&done));
            if let Err(error) = started {
                // Тот, кто читает, ещё здесь.
                let _ = send.send((0, Err(error)));
            }
        }
        drop(send);
        let report = Report::new(&program, &project.sources, only.is_none());
        let result = print(report, &tests, &outcomes, &mut out);
        // Процессы, которые ещё работают, больше не нужны.
        run.stopped.store(true, Ordering::Relaxed);
        result
    })
}

/// Печатает тесты по порядку: каждый ждёт все, что выше. `tests` это их номера в программе, ответы
/// приходят с местом в этом списке.
fn print(
    mut report: Report,
    tests: &[usize],
    outcomes: &Receiver<(usize, io::Result<Outcome>)>,
    out: &mut dyn Write,
) -> Result<u8, ()> {
    let mut ready = BTreeMap::new();
    let mut next = 0;
    while next < tests.len() {
        let (place, outcome) = outcomes.recv().expect("на каждый тест есть ответ");
        let outcome = outcome.map_err(|error| {
            eprintln!("dzyga: не получилось запустить процесс с тестами: {error}");
        })?;
        ready.insert(place, outcome);
        while let Some(outcome) = ready.remove(&next) {
            report
                .test(tests[next], outcome, out)
                .map_err(wrong_output)?;
            next += 1;
        }
        out.flush().map_err(wrong_output)?;
    }
    report.end(tests.len(), out).map_err(wrong_output)?;
    Ok(u8::from(report.has_failed()))
}

/// Один прогон: общее для потоков, у каждого из которых свой процесс.
struct Run<'a> {
    project: &'a Project,
    /// Номера тестов, которые нужно выполнить, и места их названий.
    tests: Vec<(usize, Span)>,
    /// Место в `tests`, которое возьмёт следующий свободный процесс.
    next: AtomicUsize,
    /// Отчёт больше никому не нужен.
    stopped: AtomicBool,
    /// Процессы запускаем по одному. Иначе один мог бы унаследовать ввод другого, и тот не
    /// узнал бы, что команды больше нет.
    starting: Mutex<()>,
}

impl Run<'_> {
    /// Берёт тесты по одному, пока они есть.
    fn work(&self, done: &mpsc::Sender<(usize, io::Result<Outcome>)>) {
        let mut process = None;
        loop {
            let place = self.next.fetch_add(1, Ordering::Relaxed);
            let Some(&(test, name)) = self.tests.get(place) else {
                return;
            };
            let Some(outcome) = self.outcome(&mut process, test, name).transpose() else {
                return;
            };
            let failed = outcome.is_err();
            if done.send((place, outcome)).is_err() || failed {
                return;
            }
        }
    }

    /// Выполняет тест в процессе, а если его нет, запускает новый. `name` это место названия.
    /// `None`, если команда заканчивается раньше.
    fn outcome(
        &self,
        process: &mut Option<Process>,
        test: usize,
        name: Span,
    ) -> io::Result<Option<Outcome>> {
        if process.is_none() {
            let started = process.insert(self.start()?);
            // Время теста не включает запуск процесса. Если он не запустился до конца, об этом
            // скажет и следующее ожидание.
            if let Wait::Stopped = started.wait(&self.stopped, None) {
                return Ok(None);
            }
        }
        let running = process.as_mut().expect("он уже есть");
        running.give(test);
        let end = Instant::now() + Duration::from_secs(SECONDS);
        let mut outcome = Outcome::default();
        let reason = loop {
            match running.wait(&self.stopped, Some(end)) {
                Wait::Message(message) => {
                    if outcome.add(message) {
                        return Ok(Some(outcome));
                    }
                }
                Wait::Stopped => return Ok(None),
                Wait::Late => break format!("тест не закончился за {SECONDS} секунд"),
                Wait::Gone => break "процесс с тестом остановился".to_string(),
            }
        };
        // То, что процесс успел сказать, ещё может быть в пути.
        for message in process.take().expect("он только что был").stop() {
            outcome.add(message);
        }
        let error = Error {
            span: name,
            message: reason,
        };
        let failure = error.render(&self.project.sources);
        outcome.failures.push(failure);
        Ok(Some(outcome))
    }

    fn start(&self) -> io::Result<Process> {
        let child = {
            let _one = self.starting.lock().unwrap_or_else(PoisonError::into_inner);
            Command::new(env::current_exe()?)
                .arg(PROCESS)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?
        };
        // С этого места процесс остановится, даже если дальше что-то не получится.
        let mut process = Process {
            child,
            input: None,
            messages: mpsc::channel().1,
        };
        let mut output = process.child.stdout.take().expect("вывод забираем сами");
        let (send, messages) = mpsc::channel();
        thread::Builder::new().spawn(move || {
            while let Ok(message) = Message::read(&mut output) {
                if send.send(message).is_err() {
                    return;
                }
            }
        })?;
        process.messages = messages;
        let mut input = process.child.stdin.take().expect("ввод даём сами");
        // Если процесса уже нет, об этом скажет его вывод.
        let _ = messages::write_project(&mut input, self.project);
        process.input = Some(input);
        Ok(process)
    }
}

/// Процесс, который выполняет тесты. Вместе с этим значением он останавливается.
struct Process {
    child: Child,
    /// Пока ввод открыт, процесс знает, что команда ещё есть.
    input: Option<ChildStdin>,
    messages: Receiver<Message>,
}

enum Wait {
    Message(Message),
    /// Время вышло.
    Late,
    /// Процесс закончился сам.
    Gone,
    /// Пора заканчивать всю команду.
    Stopped,
}

impl Process {
    fn give(&mut self, test: usize) {
        let input = self.input.as_mut().expect("ввод открыт до конца");
        // Если процесса уже нет, об этом скажет его вывод.
        let _ = messages::write_number(input, test);
    }

    fn wait(&self, stopped: &AtomicBool, end: Option<Instant>) -> Wait {
        loop {
            if stopped.load(Ordering::Relaxed) {
                return Wait::Stopped;
            }
            let left = end.map(|end| end.saturating_duration_since(Instant::now()));
            if left.is_some_and(|left| left.is_zero()) {
                return Wait::Late;
            }
            match self.messages.recv_timeout(left.unwrap_or(LOOK).min(LOOK)) {
                Ok(message) => return Wait::Message(message),
                Err(RecvTimeoutError::Disconnected) => return Wait::Gone,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// Останавливает процесс и отдаёт всё, что он успел сказать.
    fn stop(mut self) -> Vec<Message> {
        self.kill();
        self.messages.iter().collect()
    }

    fn kill(&mut self) {
        // Он мог закончиться и сам.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.kill();
    }
}
