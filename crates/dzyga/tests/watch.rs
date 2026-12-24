//! `dzyga run --watch`. Тесты ждут строк в выводе, а не времени, и следующую правку делают только
//! после строки от прошлой.

mod common;

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, SystemTime};

use common::*;

const DONE: &str = "dzyga: код выхода 0, жду правок. Остановить: Ctrl+C";
const BROKEN: &str = "dzyga: ошибка, жду правок. Остановить: Ctrl+C";
const OLD_WORKS: &str = "dzyga: ошибка, работает старая версия";
const HELLO: &str = "def hello : String\n  \"привет\"\nend";

/// Строки одного потока. Читает их другой поток: чтение могло бы не закончиться.
struct Lines(Receiver<String>);

impl Lines {
    fn new(from: impl Read + Send + 'static) -> Self {
        let (send, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(from).lines() {
                if send.send(line.unwrap()).is_err() {
                    return;
                }
            }
        });
        Self(lines)
    }

    /// `None`, если поток закончился.
    #[track_caller]
    fn next(&self) -> Option<String> {
        match self.0.recv_timeout(LIMIT) {
            Ok(line) => Some(line),
            Err(RecvTimeoutError::Disconnected) => None,
            Err(RecvTimeoutError::Timeout) => panic!("строки нет слишком долго"),
        }
    }

    /// Следующие строки именно такие.
    #[track_caller]
    fn expect(&self, lines: &[&str]) {
        for line in lines {
            assert_eq!(self.next().as_deref(), Some(*line));
        }
    }

    /// Строки до этой, её самой в ответе нет.
    #[track_caller]
    fn until(&self, last: &str) -> Vec<String> {
        let mut lines = Vec::new();
        loop {
            match self.next() {
                Some(line) if line == last => return lines,
                Some(line) => lines.push(line),
                None => panic!("нет строки {last:?}, а были {lines:#?}"),
            }
        }
    }
}

/// Команда, которая работает. Вместе с этим значением останавливаются и она, и программа.
struct Watch {
    folder: PathBuf,
    input: Option<ChildStdin>,
    out: Lines,
    errors: Lines,
    command: Running,
}

impl Watch {
    /// Запускает `dzyga run --watch` в новой папке с этими файлами.
    fn start(name: &str, files: &[(&str, &str)], args: &[&str]) -> Self {
        let files = files.iter().map(|(name, text)| (*name, text.as_bytes()));
        let files: Vec<_> = files.collect();
        let folder = save_project(&format!("watch_{name}"), &files);
        let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
        command
            .args(["run", "--watch"])
            .args(args)
            .current_dir(&folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // Своя группа, чтобы остановить всех сразу.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut command = Running(command.spawn().unwrap());
        Self {
            folder,
            input: command.0.stdin.take(),
            out: Lines::new(command.0.stdout.take().unwrap()),
            errors: Lines::new(command.0.stderr.take().unwrap()),
            command,
        }
    }

    /// Программа из одного файла `a.dzg`, проекта нет.
    fn one(name: &str, text: &str) -> Self {
        Self::start(name, &[("a.dzg", text)], &["a.dzg"])
    }

    /// Сохраняет файл в одно мгновение: иначе на занятой машине команда успела бы увидеть его
    /// пустым.
    fn save(&self, name: &str, text: &str) {
        // Не `.dzg`, поэтому за ним команда не следит.
        let new = self.folder.join("новый текст");
        fs::write(&new, text).unwrap();
        fs::rename(new, self.folder.join(name)).unwrap();
    }

    /// Новое время при том же тексте. Каждый раз другое.
    fn touch(&self, name: &str) {
        let file = File::options().write(true).open(self.folder.join(name));
        let file = file.unwrap();
        let before = file.metadata().unwrap().modified().unwrap();
        let time = before.max(SystemTime::now()) + Duration::from_secs(60);
        file.set_modified(time).unwrap();
    }

    /// Папка `lib` с этими файлами появляется в одно мгновение.
    fn add_lib(&self, files: &[&str]) {
        let new = self.folder.join(".new");
        fs::create_dir(&new).unwrap();
        for file in files {
            fs::write(new.join(file), "").unwrap();
        }
        fs::rename(new, self.folder.join("lib")).unwrap();
    }

    fn remove(&self, name: &str) {
        fs::remove_file(self.folder.join(name)).unwrap();
    }

    /// Правка этих файлов запустила программу, и та дошла до конца.
    #[track_caller]
    fn expect_run(&self, names: &str, out: &str) {
        self.errors.expect(&[&changed(names), DONE]);
        self.out.expect(&[out]);
    }

    /// Процесс с программой.
    #[cfg(unix)]
    #[track_caller]
    fn program(&self) -> u32 {
        match children(self.command.0.id())[..] {
            [id] => id,
            ref ids => panic!("нужен один процесс, а их {}", ids.len()),
        }
    }

    fn stop(&mut self) {
        #[cfg(unix)]
        {
            let group = format!("-{}", self.command.0.id());
            let mut kill = Command::new("kill");
            let _ = kill.args(["-KILL", "--", &group]).status();
        }
        let _ = self.command.0.kill();
        let _ = self.command.0.wait();
    }

    /// Останавливает команду. Лишних строк в обоих потоках нет.
    #[track_caller]
    fn end(mut self) {
        // Сама она не закончилась.
        assert_eq!(self.command.0.try_wait().unwrap(), None);
        self.stop();
        assert_eq!(self.out.next(), None);
        assert_eq!(self.errors.next(), None);
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // После `end` процесса уже нет, а его номер мог достаться другому.
        if let Ok(None) = self.command.0.try_wait() {
            self.stop();
        }
    }
}

fn changed(names: &str) -> String {
    format!("dzyga: правки в {names}, запускаю заново")
}

// «Запуск с `--watch`»

#[test]
fn change() {
    let watch = Watch::one("change", "puts \"a\"");
    watch.out.expect(&["a"]);
    watch.errors.expect(&[DONE]);
    watch.save("a.dzg", "puts \"b\"");
    watch.expect_run("a.dzg", "b");
    watch.end();
}

#[test]
fn arguments() {
    let files = [("a.dzg", "puts ARGS")];
    let watch = Watch::start("arguments", &files, &["a.dzg", "x", "--watch"]);
    let args = "[\"x\", \"--watch\"]";
    watch.out.expect(&[args]);
    watch.errors.expect(&[DONE]);
    watch.touch("a.dzg");
    watch.expect_run("a.dzg", args);
    watch.end();
}

#[test]
fn option_twice() {
    let files = [("a.dzg", "puts ARGS")];
    let watch = Watch::start("option_twice", &files, &["--watch", "a.dzg"]);
    watch.out.expect(&["[]"]);
    watch.errors.expect(&[DONE]);
    watch.end();
}

// «Сообщения команды»

#[test]
fn all_messages() {
    let watch = Watch::one("all_messages", "puts \"a\"");
    watch.errors.expect(&[DONE]);
    watch.touch("a.dzg");
    watch.errors.expect(&[&changed("a.dzg"), DONE]);
    watch.out.expect(&["a", "a"]);
    watch.end();
}

// «Вывод сразу» и «Перезапуск»

#[test]
fn output_is_seen_at_once() {
    let watch = Watch::one("output_at_once", "puts \"a\"\nloop { }");
    watch.out.expect(&["a"]);
    watch.end();
}

#[test]
fn endless_loop() {
    let text = "begin\n  puts \"a\"\n  loop { }\nfinally\n  puts \"закрыли\"\nend";
    let watch = Watch::one("endless_loop", text);
    watch.out.expect(&["a"]);
    watch.save("a.dzg", "puts \"b\"");
    watch.expect_run("a.dzg", "b");
    watch.end();
}

#[test]
fn program_that_waits_for_input() {
    let watch = Watch::one("waits_for_input", "puts \"a\"\nputs gets");
    watch.out.expect(&["a"]);
    watch.save("a.dzg", "puts \"b\"");
    watch.expect_run("a.dzg", "b");
    watch.end();
}

#[cfg(unix)]
#[test]
fn old_process_is_gone_before_the_new_one() {
    let watch = Watch::one("old_process", "puts 0\nloop { }");
    watch.out.expect(&["0"]);
    let mut old = watch.program();
    for n in ["1", "2", "3"] {
        watch.save("a.dzg", &format!("puts {n}\nloop {{ }}"));
        watch.out.expect(&[n]);
        // Уже закончившихся здесь нет, даже если их ещё помнит система.
        assert!(!processes().iter().any(|(id, _)| *id == old));
        let new = watch.program();
        assert_ne!(new, old);
        old = new;
        watch.errors.expect(&[&changed("a.dzg")]);
    }
    watch.end();
}

/// Всё, что программа вывела, остаётся.
#[test]
fn long_output_is_kept() {
    let text = "for n in 1..20_000\n  puts n\nend\nputs \"всё\"\nloop { }";
    let watch = Watch::one("long_output", text);
    assert_eq!(watch.out.until("всё").len(), 20_000);
    watch.save("a.dzg", "puts \"b\"");
    watch.expect_run("a.dzg", "b");
    watch.end();
}

// «Ошибка в правке» и «Сообщение об ожидании»

#[test]
fn error_while_the_program_works() {
    let text = "puts \"Имя?\"\nputs \"старая: #{gets}\"";
    let mut watch = Watch::one("error_while_works", text);
    watch.out.expect(&["Имя?"]);
    watch.save("a.dzg", "puts \"новая\"\nputs nmae");
    let error = watch.errors.until(OLD_WORKS);
    assert!(error[0].starts_with("a.dzg:2:6: "), "{error:?}");
    let input = watch.input.as_mut().unwrap();
    input.write_all("Аня\n".as_bytes()).unwrap();
    watch.out.expect(&["старая: Аня"]);
    watch.errors.expect(&[DONE]);
    watch.end();
}

#[test]
fn error_at_the_start() {
    let watch = Watch::one("error_at_the_start", "puts nmae");
    let error = watch.errors.until(BROKEN);
    assert!(error[0].starts_with("a.dzg:1:6: "), "{error:?}");
    watch.save("a.dzg", "puts \"b\"");
    watch.expect_run("a.dzg", "b");
    watch.end();
}

#[test]
fn error_after_the_program_ended() {
    let watch = Watch::one("error_after_the_end", "puts \"a\"");
    watch.out.expect(&["a"]);
    watch.errors.expect(&[DONE]);
    watch.save("a.dzg", "puts nmae");
    let error = watch.errors.until(BROKEN);
    assert!(error[0].starts_with("a.dzg:1:6: "), "{error:?}");
    // Вернули прежний текст: это тоже правка.
    watch.save("a.dzg", "puts \"a\"");
    watch.expect_run("a.dzg", "a");
    watch.end();
}

#[test]
fn error_in_spinfile() {
    let files = [("Spinfile", "dzyga \"0.1\""), ("main.dzg", "puts \"a\"")];
    let watch = Watch::start("error_in_spinfile", &files, &["main.dzg"]);
    watch.out.expect(&["a"]);
    watch.errors.expect(&[DONE]);
    watch.save("Spinfile", "dzyga \"9.9\"");
    let error = watch.errors.until(BROKEN);
    assert!(error[0].starts_with("Spinfile:1:7: "), "{error:?}");
    watch.save("Spinfile", "dzyga \"0.1\"");
    watch.expect_run("Spinfile", "a");
    watch.end();
}

#[test]
fn removed_file_comes_back() {
    let watch = Watch::one("removed_file", "puts \"a\"");
    watch.out.expect(&["a"]);
    watch.errors.expect(&[DONE]);
    watch.remove("a.dzg");
    let error = watch.errors.until(BROKEN);
    assert_eq!(error.len(), 1);
    assert!(error[0].ends_with("`a.dzg`: такого файла нет"), "{error:?}");
    watch.save("a.dzg", "puts \"b\"");
    watch.expect_run("a.dzg", "b");
    watch.end();
}

#[test]
fn warning_is_printed_once() {
    let text = "n = 1\nfor n in 1..2\nend\nputs \"a\"";
    let watch = Watch::one("warning", text);
    let count = |lines: &[String]| {
        let lines = lines.iter();
        lines.filter(|line| line.contains("предупреждение")).count()
    };
    assert_eq!(count(&watch.errors.until(DONE)), 1);
    watch.touch("a.dzg");
    watch.errors.expect(&[&changed("a.dzg")]);
    assert_eq!(count(&watch.errors.until(DONE)), 1);
    // Вместе с ошибкой видно и предупреждения новой версии.
    watch.save("a.dzg", &format!("{text}\nputs nmae"));
    let lines = watch.errors.until(BROKEN);
    assert_eq!(count(&lines), 1, "{lines:#?}");
    assert!(lines.iter().any(|line| line.starts_with("a.dzg:5:6: ")));
    watch.out.expect(&["a", "a"]);
    watch.end();
}

/// Файл закрыли, пока программа работает, а потом открыли.
#[cfg(unix)]
#[test]
fn file_without_access() {
    use std::os::unix::fs::PermissionsExt;

    let watch = Watch::one("without_access", "puts \"a\"\nloop { }");
    watch.out.expect(&["a"]);
    let set = |mode| {
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(watch.folder.join("a.dzg"), mode).unwrap();
    };
    set(0o000);
    // Для root закрытых файлов нет.
    if fs::read(watch.folder.join("a.dzg")).is_ok() {
        return;
    }
    let error = watch.errors.until(OLD_WORKS);
    assert!(error[0].ends_with("`a.dzg`: нет доступа"), "{error:?}");
    set(0o644);
    watch.errors.expect(&[&changed("a.dzg")]);
    watch.out.expect(&["a"]);
    watch.end();
}

// «Программа закончилась»

#[test]
fn exit_code() {
    let watch = Watch::one("exit_code", "exit 3");
    let code = "dzyga: код выхода 3, жду правок. Остановить: Ctrl+C";
    watch.errors.expect(&[code]);
    watch.save("a.dzg", "puts \"b\"");
    watch.expect_run("a.dzg", "b");
    watch.end();
}

#[test]
fn panic_in_the_program() {
    let watch = Watch::one("panic", "puts 1 / 0");
    let code = "dzyga: код выхода 1, жду правок. Остановить: Ctrl+C";
    let error = watch.errors.until(code);
    assert_eq!(error[0], "a.dzg:1:6: panic: деление на ноль");
    watch.save("a.dzg", "puts 10 / 2");
    watch.expect_run("a.dzg", "5");
    watch.end();
}

#[cfg(unix)]
#[test]
fn killed_program() {
    let watch = Watch::one("killed", "puts \"a\"\nloop { }");
    watch.out.expect(&["a"]);
    kill("KILL", watch.program());
    let stopped = "dzyga: программу остановили, жду правок. Остановить: Ctrl+C";
    watch.errors.expect(&[stopped]);
    watch.save("a.dzg", "puts \"b\"");
    watch.expect_run("a.dzg", "b");
    watch.end();
}

/// Остановили только команду: вечная программа без неё не остаётся.
#[cfg(unix)]
#[test]
fn program_ends_with_the_command() {
    let mut watch = Watch::one("ends_with_the_command", "puts \"a\"\nloop { }");
    watch.out.expect(&["a"]);
    let program = watch.program();
    kill("KILL", watch.command.0.id());
    watch.command.0.wait().unwrap();
    check_gone(&[program]);
}

// «За чем следим»

#[test]
fn another_file_of_the_project() {
    let files = [
        ("Spinfile", ""),
        ("main.dzg", "puts hello"),
        ("lib/text.dzg", HELLO),
    ];
    let watch = Watch::start("another_file", &files, &["main.dzg"]);
    watch.out.expect(&["привет"]);
    watch.errors.expect(&[DONE]);
    watch.save("lib/text.dzg", &HELLO.replace("привет", "пока"));
    watch.expect_run("lib/text.dzg", "пока");
    watch.end();
}

#[test]
fn saved_with_a_rename() {
    let watch = Watch::one("rename", "puts 0");
    watch.out.expect(&["0"]);
    watch.errors.expect(&[DONE]);
    for text in ["1", "2"] {
        let new = watch.folder.join("a.dzg~");
        fs::write(&new, format!("puts {text}")).unwrap();
        fs::rename(new, watch.folder.join("a.dzg")).unwrap();
        watch.expect_run("a.dzg", text);
    }
    watch.end();
}

/// Проект из одного `main.dzg`, который выводит `a` и уже закончился.
fn start_project(name: &str) -> Watch {
    let files = [
        ("Spinfile", ""),
        ("main.dzg", "puts \"a\""),
        ("notes.txt", ""),
        (".old/a.dzg", ""),
        ("tools/Spinfile", ""),
        ("tools/c.dzg", ""),
    ];
    let watch = Watch::start(name, &files, &["main.dzg"]);
    watch.out.expect(&["a"]);
    watch.errors.expect(&[DONE]);
    watch
}

#[test]
fn new_and_removed_file() {
    let watch = start_project("new_and_removed");
    watch.add_lib(&["new.dzg"]);
    watch.expect_run("lib/new.dzg", "a");
    watch.remove("lib/new.dzg");
    watch.expect_run("lib/new.dzg", "a");
    watch.end();
}

#[test]
fn comment_in_spinfile() {
    let watch = start_project("comment_in_spinfile");
    watch.save("Spinfile", "# магазин");
    watch.expect_run("Spinfile", "a");
    watch.end();
}

#[test]
fn spinfile_appears() {
    let files = [("a.dzg", "puts hello"), ("b.dzg", HELLO)];
    let watch = Watch::start("spinfile_appears", &files, &["a.dzg"]);
    let error = watch.errors.until(BROKEN);
    assert!(error[0].starts_with("a.dzg:1:6: `hello`"), "{error:?}");
    watch.save("Spinfile", "");
    watch.expect_run("Spinfile", "привет");
    watch.end();
}

/// Если бы первая правка что-то запустила, были бы лишние строка или имя.
#[test]
fn file_without_a_project() {
    let files = [("a.dzg", "puts 1"), ("b.dzg", "")];
    let watch = Watch::start("no_project", &files, &["a.dzg"]);
    watch.out.expect(&["1"]);
    watch.errors.expect(&[DONE]);
    watch.save("b.dzg", "# 1");
    watch.save("a.dzg", "puts 23");
    watch.expect_run("a.dzg", "23");
    watch.end();
}

#[test]
fn files_that_are_left_out() {
    let watch = start_project("left_out");
    for name in ["notes.txt", ".old/a.dzg", "tools/c.dzg"] {
        watch.save(name, "# 1");
    }
    watch.save("main.dzg", "puts \"bc\"");
    watch.expect_run("main.dzg", "bc");
    watch.end();
}

// «Несколько правок подряд» и «Сообщение о правках»

#[test]
fn two_files() {
    let watch = start_project("two_files");
    watch.add_lib(&["a.dzg", "b.dzg"]);
    watch.expect_run("lib/a.dzg, lib/b.dzg", "a");
    watch.end();
}

#[test]
fn many_files() {
    let watch = start_project("many_files");
    watch.add_lib(&["a.dzg", "b.dzg", "c.dzg", "d.dzg", "e.dzg"]);
    watch.expect_run("lib/a.dzg, lib/b.dzg, lib/c.dzg и ещё 2", "a");
    watch.end();
}
