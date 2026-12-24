//! Команда `dzyga run --watch`: следит за файлами и после правки запускает программу заново.
//! Сама программа работает в другом процессе, иначе вечный цикл не остановить.

mod snapshot;

use std::env;
use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command};
use std::thread;
use std::time::{Duration, Instant};

use crate::project::check_can_reread;
use crate::{Show, prepare, run_to};
use snapshot::{Changes, Snapshot, Watched};

/// Скрытая команда: процесс, который выполняет программу. Дальше идут номер процесса самой
/// `dzyga run --watch`, файл и аргументы.
pub const PROCESS: &str = "__run";

/// Столько файлы не должны меняться, чтобы начать проверку.
const PAUSE: Duration = Duration::from_millis(100);

const WAITING: &str = "жду правок. Остановить: Ctrl+C";

/// Следит за файлом и его проектом, пока команду не остановят. `Err`, если за файлом не
/// проследить или говорить больше некому.
pub fn watch(path: &Path, args: Vec<String>) -> Result<u8, ()> {
    // Это почти всегда опечатка в имени, ждать нечего.
    check_can_reread(path)?;
    let dzyga = env::current_exe()
        .map_err(|error| eprintln!("dzyga: не получилось начать работу: {error}"))?;
    let mut runner = Runner {
        dzyga,
        path,
        args,
        input: InputFile::new(),
        program: None,
    };
    let mut watched = Watched::new(path);
    // Снимок всегда раньше проверки: правку, сделанную во время неё, покажет следующий.
    let (first, mut pause) = look(&mut watched);
    let mut changes = Changes::new(first);
    runner.update(None)?;
    loop {
        thread::sleep(pause);
        runner.look()?;
        let (next, next_pause) = look(&mut watched);
        pause = next_pause;
        if let Some(changed) = changes.next(next) {
            runner.update(Some(&watched.names(&changed)))?;
        }
    }
}

/// Снимок и пауза до следующего.
fn look(watched: &mut Watched) -> (Snapshot, Duration) {
    let start = Instant::now();
    let snapshot = watched.look();
    (snapshot, pause_after(start.elapsed()))
}

/// Большой проект смотрим реже, чтобы не занимать процессор.
fn pause_after(look: Duration) -> Duration {
    PAUSE.max(look * 10)
}

/// Сообщение команды. `Err`, если его некуда писать.
fn say(text: &str) -> Result<(), ()> {
    // Одной записью: рядом может писать программа.
    let line = format!("dzyga: {text}\n");
    io::stderr().write_all(line.as_bytes()).map_err(|_| ())
}

fn changed_text(names: &[String]) -> String {
    let shown = names.len().min(3);
    let mut text = format!("правки в {}", names[..shown].join(", "));
    if names.len() > shown {
        text += &format!(" и ещё {}", names.len() - shown);
    }
    text + ", запускаю заново"
}

/// Запускает и останавливает программу.
struct Runner<'a> {
    dzyga: PathBuf,
    path: &'a Path,
    args: Vec<String>,
    /// `None`, если ввод это терминал или канал.
    input: Option<InputFile>,
    /// Программа, если она ещё работает.
    program: Option<Running>,
}

impl Runner<'_> {
    /// Если программа закончилась, говорит об этом.
    fn look(&mut self) -> Result<(), ()> {
        let Some(program) = &mut self.program else {
            return Ok(());
        };
        let reason = match program.0.try_wait() {
            Ok(None) => return Ok(()),
            Ok(Some(status)) => match status.code() {
                Some(code) => format!("код выхода {code}"),
                None => "программу остановили".to_string(),
            },
            Err(error) => format!("не получилось узнать, работает ли программа: {error}"),
        };
        self.program = None;
        say(&format!("{reason}, {WAITING}"))
    }

    /// Проверяет новую версию и, если она в порядке, запускает её вместо старой. `names` это
    /// изменённые файлы, при первом запуске их нет.
    fn update(&mut self, names: Option<&[String]>) -> Result<(), ()> {
        // О предупреждениях скажет сама программа.
        let is_good = check_can_reread(self.path)
            .and_then(|()| prepare(self.path, Show::IfBroken))
            .is_ok();
        // Пока проверяли, старая могла закончиться.
        self.look()?;
        if !is_good {
            return match self.program {
                Some(_) => say("ошибка, работает старая версия"),
                None => say(&format!("ошибка, {WAITING}")),
            };
        }
        // Новая начинается, когда старой уже нет.
        self.program = None;
        if let Some(names) = names {
            say(&changed_text(names))?;
        }
        if let Some(input) = &mut self.input {
            input.rewind();
        }
        let started = Command::new(&self.dzyga)
            .arg(PROCESS)
            .arg(process::id().to_string())
            .arg(self.path)
            .args(&self.args)
            .spawn();
        match started {
            Ok(child) => self.program = Some(Running(child)),
            Err(error) => say(&format!(
                "не получилось запустить программу: {error}, {WAITING}"
            ))?,
        }
        Ok(())
    }
}

/// Файл, который дали команде как ввод. Место в нём общее с программой: она получает тот же
/// открытый файл.
struct InputFile {
    file: File,
    start: u64,
}

impl InputFile {
    fn new() -> Option<Self> {
        #[cfg(unix)]
        let input = std::os::fd::AsFd::as_fd(&io::stdin()).try_clone_to_owned();
        #[cfg(windows)]
        let input = std::os::windows::io::AsHandle::as_handle(&io::stdin()).try_clone_to_owned();
        let mut file = File::from(input.ok()?);
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        let start = file.stream_position().ok()?;
        Some(Self { file, start })
    }

    /// Возвращает на место, с которого читал первый запуск.
    fn rewind(&mut self) {
        // У обычного файла это получается всегда.
        let _ = self.file.seek(SeekFrom::Start(self.start));
    }
}

/// Процесс с программой. Вместе с этим значением он останавливается.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        // Он мог закончиться и сам.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Выполняет программу для команды, у процесса которой этот номер.
pub fn process(command: u32, path: &Path, args: Vec<String>) -> Result<u8, ()> {
    end_with(command).map_err(|error| eprintln!("dzyga: не получилось начать работу: {error}"))?;
    // Этот вывод отдаёт каждую строку сразу: программу могут остановить.
    run_to(&mut io::stdout().lock(), path, args)
}

/// Заканчивает этот процесс, когда команды больше нет: программа может быть вечной.
#[cfg(unix)]
fn end_with(command: u32) -> io::Result<()> {
    let watch = move || {
        // Процесс без родителя система отдаёт другому.
        while std::os::unix::process::parent_id() == command {
            thread::sleep(PAUSE);
        }
        process::exit(1);
    };
    thread::Builder::new().spawn(watch).map(|_| ())
}

/// Номера родителя в std для Windows нет.
#[cfg(not(unix))]
fn end_with(_command: u32) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_about_changes() {
        for (names, expected) in [
            (&["a.dzg"][..], "правки в a.dzg, запускаю заново"),
            (
                &["Spinfile", "lib/a.dzg", "../b.dzg"],
                "правки в Spinfile, lib/a.dzg, ../b.dzg, запускаю заново",
            ),
            (
                &["a", "b", "c", "d"],
                "правки в a, b, c и ещё 1, запускаю заново",
            ),
            (
                &["a", "b", "c", "d", "e"],
                "правки в a, b, c и ещё 2, запускаю заново",
            ),
        ] {
            let names: Vec<String> = names.iter().map(ToString::to_string).collect();
            assert_eq!(changed_text(&names), expected);
        }
    }

    #[test]
    fn pause_grows_with_the_project() {
        for (look, pause) in [(0, 100), (5, 100), (10, 100), (31, 310)] {
            let look = Duration::from_millis(look);
            assert_eq!(pause_after(look), Duration::from_millis(pause));
        }
    }
}
