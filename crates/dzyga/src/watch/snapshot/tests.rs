//! Снимки временной папки до и после правки. Команда здесь не нужна.

use std::fs::File;
use std::time::Duration;

use super::*;
use crate::project::tests::Folder;

/// Проект, в котором запущен `main.dzg`.
const PROJECT: &[&str] = &["Spinfile", "main.dzg", "lib/a.dzg", "lib/b.dzg"];

/// Следит за этим файлом, остальные называет путём от папки.
fn watch(folder: &Folder, name: &str) -> Watched {
    Watched {
        path: folder.path(name),
        real: None,
        current: Some(folder.0.clone()),
    }
}

/// Имена того, что изменила правка. Файл, который дали команде, называется `ДАЛИ`.
fn names(folder: &Folder, watched: &mut Watched, edit: impl FnOnce()) -> Vec<String> {
    let old = watched.look();
    assert_eq!(watched.look(), old);
    edit();
    let new = watched.look();
    let mut changed = Changed::default();
    changed.add(&old, &new);
    assert_eq!(changed.is_empty(), old == new);
    let given = watched.path.display().to_string();
    assert!(given.starts_with(&folder.0.display().to_string()));
    let names = watched.names(&changed).into_iter();
    names
        .map(|name| {
            if name == given {
                "ДАЛИ".into()
            } else {
                name
            }
        })
        .collect()
}

/// То же, когда запущен `main.dzg`.
fn edit(folder: &Folder, edit: impl FnOnce()) -> Vec<String> {
    names(folder, &mut watch(folder, "main.dzg"), edit)
}

fn write(folder: &Folder, name: &str, text: &str) {
    let path = folder.path(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn set_time(folder: &Folder, name: &str, time: SystemTime) {
    let file = File::options().write(true).open(folder.path(name));
    file.unwrap().set_modified(time).unwrap();
}

#[test]
fn saved_files() {
    let folder = Folder::new(PROJECT);
    let hour = Duration::from_secs(3600);
    assert_eq!(edit(&folder, || {}), [""; 0]);
    let changed = edit(&folder, || write(&folder, "lib/a.dzg", "a = 1"));
    assert_eq!(changed, ["lib/a.dzg"]);
    let changed = edit(&folder, || write(&folder, "main.dzg", "puts 1"));
    assert_eq!(changed, ["ДАЛИ"]);
    let changed = edit(&folder, || write(&folder, "Spinfile", "# магазин"));
    assert_eq!(changed, ["Spinfile"]);
    // Текст прежний, время новое или старше прежнего.
    for time in [SystemTime::now() + hour, SystemTime::now() - hour] {
        let changed = edit(&folder, || set_time(&folder, "main.dzg", time));
        assert_eq!(changed, ["ДАЛИ"]);
    }
}

/// Номер файла есть только на Unix, а время и длина здесь одинаковые.
#[cfg(unix)]
#[test]
fn another_file_with_the_same_time() {
    let folder = Folder::new(PROJECT);
    let time = SystemTime::now();
    write(&folder, "main.dzg~", "");
    for file in ["main.dzg", "main.dzg~"] {
        set_time(&folder, file, time);
    }
    let rename = || fs::rename(folder.path("main.dzg~"), folder.path("main.dzg")).unwrap();
    assert_eq!(edit(&folder, rename), ["ДАЛИ"]);
}

#[test]
fn new_and_removed_files() {
    let folder = Folder::new(PROJECT);
    let changed = edit(&folder, || write(&folder, "lib/deep/new.dzg", ""));
    assert_eq!(changed, ["lib/deep/new.dzg"]);
    let changed = edit(&folder, || fs::remove_dir_all(folder.path("lib")).unwrap());
    assert_eq!(changed, ["lib/a.dzg", "lib/b.dzg", "lib/deep/new.dzg"]);
}

#[test]
fn order_of_names() {
    let folder = Folder::new(&["Spinfile", "B.dzg", "main.dzg", "z.dzg"]);
    let changed = edit(&folder, || {
        for name in ["z.dzg", "main.dzg", "Spinfile", "B.dzg"] {
            write(&folder, name, "# 1");
        }
    });
    assert_eq!(changed, ["Spinfile", "B.dzg", "ДАЛИ", "z.dzg"]);
}

/// Имена как в «Файл в сообщениях» из спеки `project`.
#[test]
fn names_of_files() {
    let folder = Folder::new(&["shop/Spinfile", "shop/main.dzg", "shop/lib/a.dzg"]);
    let mut watched = Watched {
        path: folder.path("shop/main.dzg"),
        real: None,
        current: Some(folder.path("shop/lib")),
    };
    let edit = || {
        for name in ["shop/main.dzg", "shop/lib/a.dzg", "shop/Spinfile"] {
            write(&folder, name, "# 1");
        }
    };
    let expected = ["../Spinfile", "a.dzg", "ДАЛИ"];
    assert_eq!(names(&folder, &mut watched, edit), expected);
    // Дали полным путём, и остальные полным.
    let mut watched = Watched::new(&folder.path("shop/main.dzg"));
    let edit = || write(&folder, "shop/lib/a.dzg", "# 23");
    let full = folder.path("shop/lib/a.dzg").display().to_string();
    assert_eq!(names(&folder, &mut watched, edit), [full]);
}

#[test]
fn files_that_are_left_out() {
    let folder = Folder::new(&[
        "Spinfile",
        "main.dzg",
        "notes.txt",
        ".old/a.dzg",
        "tools/Spinfile",
        "tools/c.dzg",
    ]);
    let changed = edit(&folder, || {
        for name in ["notes.txt", ".old/a.dzg", "tools/Spinfile", "tools/c.dzg"] {
            write(&folder, name, "# 1");
        }
        write(&folder, ".new.dzg", "");
    });
    assert_eq!(changed, [""; 0]);
}

#[test]
fn file_without_a_project() {
    let folder = Folder::new(&["a.dzg", "b.dzg"]);
    let mut watched = watch(&folder, "a.dzg");
    let edit = || write(&folder, "b.dzg", "# 1");
    assert_eq!(names(&folder, &mut watched, edit), [""; 0]);
    let edit = || write(&folder, "a.dzg", "# 1");
    assert_eq!(names(&folder, &mut watched, edit), ["ДАЛИ"]);
}

/// Файлы вокруг входят и выходят из проекта, но называем только `Spinfile`.
#[test]
fn spinfile_that_changes_the_root() {
    let folder = Folder::new(&["shop/bin/a.dzg", "shop/bin/b.dzg", "shop/c.dzg", "d.dzg"]);
    let mut watched = watch(&folder, "shop/bin/a.dzg");
    let spinfiles = ["Spinfile", "shop/Spinfile", "shop/bin/Spinfile"];
    // Каждый следующий ближе к файлу.
    for name in spinfiles {
        let edit = || write(&folder, name, "");
        assert_eq!(names(&folder, &mut watched, edit), [name]);
    }
    // Этот корень не меняет: ближе есть другой.
    let edit = || write(&folder, "shop/Spinfile", "# 1");
    assert_eq!(names(&folder, &mut watched, edit), [""; 0]);
    for name in spinfiles.into_iter().rev() {
        let edit = || fs::remove_file(folder.path(name)).unwrap();
        assert_eq!(names(&folder, &mut watched, edit), [name]);
    }
}

#[test]
fn removed_main_file() {
    let folder = Folder::new(PROJECT);
    let mut watched = watch(&folder, "main.dzg");
    let edit = || fs::remove_file(folder.path("main.dzg")).unwrap();
    assert_eq!(names(&folder, &mut watched, edit), ["ДАЛИ"]);
    assert_eq!(watched.look().given, Err(ErrorKind::NotFound));
    // За остальными следим и без него.
    let edit = || write(&folder, "lib/a.dzg", "# 1");
    assert_eq!(names(&folder, &mut watched, edit), ["lib/a.dzg"]);
    let edit = || write(&folder, "main.dzg", "");
    assert_eq!(names(&folder, &mut watched, edit), ["ДАЛИ"]);
}

#[test]
fn main_file_that_appears_later() {
    let folder = Folder::new(&["Spinfile", "lib/a.dzg"]);
    let mut watched = watch(&folder, "main.dzg");
    let edit = || write(&folder, "main.dzg", "");
    assert_eq!(names(&folder, &mut watched, edit), ["ДАЛИ"]);
}

#[test]
fn removed_project() {
    let folder = Folder::new(&["shop/Spinfile", "shop/main.dzg", "shop/lib/a.dzg"]);
    let mut watched = watch(&folder, "shop/main.dzg");
    let edit = || fs::remove_dir_all(folder.path("shop")).unwrap();
    let expected = ["shop/Spinfile", "ДАЛИ"];
    assert_eq!(names(&folder, &mut watched, edit), expected);
}

#[cfg(unix)]
#[test]
fn main_file_is_a_link() {
    let folder = Folder::new(&[
        "shop/Spinfile",
        "shop/main.dzg",
        "shop/other.dzg",
        "tools/Spinfile",
        "tools/main.dzg",
        "tools/lib.dzg",
        "bin/readme.txt",
    ]);
    let link = |to: &str| {
        let _ = fs::remove_file(folder.path("bin/run.dzg"));
        folder.link(&folder.path(to), "bin/run.dzg");
    };
    link("shop/main.dzg");
    let mut watched = watch(&folder, "bin/run.dzg");
    let edit = || write(&folder, "shop/main.dzg", "# 1");
    assert_eq!(names(&folder, &mut watched, edit), ["ДАЛИ"]);
    let edit = || write(&folder, "shop/other.dzg", "# 1");
    assert_eq!(names(&folder, &mut watched, edit), ["shop/other.dzg"]);
    // Другой файл того же проекта, потом другой проект.
    let edit = || link("shop/other.dzg");
    assert_eq!(names(&folder, &mut watched, edit), ["ДАЛИ"]);
    let edit = || link("tools/main.dzg");
    assert_eq!(names(&folder, &mut watched, edit), ["ДАЛИ"]);
    // Теперь следим за новым проектом, а за старым нет.
    let edit = || write(&folder, "shop/main.dzg", "# 23");
    assert_eq!(names(&folder, &mut watched, edit), [""; 0]);
    let edit = || write(&folder, "tools/lib.dzg", "# 1");
    assert_eq!(names(&folder, &mut watched, edit), ["tools/lib.dzg"]);
    // Ссылку удалили, а сам файл на месте.
    let edit = || fs::remove_file(folder.path("bin/run.dzg")).unwrap();
    assert_eq!(names(&folder, &mut watched, edit), ["ДАЛИ"]);
}

#[cfg(unix)]
#[test]
fn broken_links() {
    let folder = Folder::new(PROJECT);
    let changed = edit(&folder, || folder.link(Path::new("c.txt"), "lib/c.dzg"));
    assert_eq!(changed, ["lib/c.dzg"]);
    let changed = edit(&folder, || write(&folder, "lib/c.txt", ""));
    assert_eq!(changed, ["lib/c.dzg"]);
    // По ссылке следим за самим файлом.
    let changed = edit(&folder, || write(&folder, "lib/c.txt", "# 1"));
    assert_eq!(changed, ["lib/c.dzg"]);
}

#[cfg(unix)]
#[test]
fn access() {
    use std::os::unix::fs::PermissionsExt;

    let folder = Folder::new(PROJECT);
    let set = |name: &str, mode| {
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(folder.path(name), mode).unwrap();
    };
    for (name, expected) in [("main.dzg", "ДАЛИ"), ("lib/a.dzg", "lib/a.dzg")] {
        assert_eq!(edit(&folder, || set(name, 0o000)), [expected]);
        assert_eq!(edit(&folder, || set(name, 0o644)), [expected]);
    }
    set("lib", 0o000);
    let is_closed = fs::read_dir(folder.path("lib")).is_err();
    let open = edit(&folder, || set("lib", 0o755));
    // Для root закрытых папок нет.
    if is_closed {
        assert_eq!(open, ["lib", "lib/a.dzg", "lib/b.dzg"]);
    }
}

// Когда проверять

/// Снимок проекта, где у каждого файла одна буква в имени, а число это его длина.
fn snapshot(files: &[(&str, u64)]) -> Snapshot {
    let state = |size| {
        Ok(State {
            saved: None,
            size,
            #[cfg(unix)]
            id: (0, 0),
            #[cfg(unix)]
            mode: 0,
        })
    };
    let files = files.iter().map(|(name, size)| (name.into(), state(*size)));
    Snapshot {
        given: state(0),
        real: Some("main".into()),
        root: Some("".into()),
        files: files.collect(),
    }
}

/// Имена из ответа.
fn answer(changes: &mut Changes, files: &[(&str, u64)]) -> Option<Vec<String>> {
    let changed = changes.next(snapshot(files))?;
    assert!(!changed.given);
    let names = changed.files.iter();
    Some(names.map(|(_, path)| path.display().to_string()).collect())
}

#[test]
fn waits_until_files_are_quiet() {
    let mut changes = Changes::new(snapshot(&[("a", 1)]));
    assert_eq!(answer(&mut changes, &[("a", 1)]), None);
    assert_eq!(answer(&mut changes, &[("a", 1)]), None);
    assert_eq!(answer(&mut changes, &[("a", 2)]), None);
    assert_eq!(answer(&mut changes, &[("a", 2)]), Some(vec!["a".into()]));
    assert_eq!(answer(&mut changes, &[("a", 2)]), None);
}

#[test]
fn many_changes_give_one_answer() {
    let mut changes = Changes::new(snapshot(&[("a", 1), ("b", 1), ("d", 1)]));
    for files in [
        &[("a", 2), ("b", 1), ("d", 1)][..],
        &[("a", 2), ("b", 2), ("d", 1)],
        &[("a", 2), ("b", 3), ("d", 1)],
        &[("a", 2), ("b", 3), ("c", 1), ("d", 1)],
        &[("a", 2), ("b", 3), ("c", 1)],
    ] {
        assert_eq!(answer(&mut changes, files), None);
    }
    let last = [("a", 2), ("b", 3), ("c", 1)];
    let all = ["a", "b", "c", "d"].map(String::from).to_vec();
    assert_eq!(answer(&mut changes, &last), Some(all));
    assert_eq!(answer(&mut changes, &last), None);
}

/// Сценарий «Правка при запуске»: снимок брали до проверки, поэтому следующий от него отличается.
#[test]
fn change_after_the_answer_gives_a_new_one() {
    let mut changes = Changes::new(snapshot(&[("a", 1), ("b", 1)]));
    answer(&mut changes, &[("a", 2), ("b", 1)]);
    let first = answer(&mut changes, &[("a", 2), ("b", 1)]);
    assert_eq!(first, Some(vec!["a".into()]));
    // Файл изменили, пока шла проверка. О прошлой правке уже не говорим.
    assert_eq!(answer(&mut changes, &[("a", 2), ("b", 2)]), None);
    let second = answer(&mut changes, &[("a", 2), ("b", 2)]);
    assert_eq!(second, Some(vec!["b".into()]));
}

/// Файл на миг изменился и вернулся: это тоже правка.
#[test]
fn change_that_was_undone_is_a_change() {
    let mut changes = Changes::new(snapshot(&[("a", 1)]));
    assert_eq!(answer(&mut changes, &[("a", 2)]), None);
    assert_eq!(answer(&mut changes, &[("a", 1)]), None);
    assert_eq!(answer(&mut changes, &[("a", 1)]), Some(vec!["a".into()]));
}

/// `git checkout` может на миг удалить `Spinfile`. Правку соседнего файла называем всё равно.
#[test]
fn spinfile_disappears_for_a_moment() {
    let with_root = |size| snapshot(&[("Spinfile", 1), ("a", size)]);
    let mut without = snapshot(&[]);
    without.root = None;
    let mut changes = Changes::new(with_root(1));
    assert_eq!(changes.next(without), None);
    assert_eq!(changes.next(with_root(2)), None);
    let changed = changes.next(with_root(2)).unwrap();
    let expected = [(Kind::Spinfile, "Spinfile"), (Kind::Code, "a")];
    let expected = expected.map(|(kind, name)| (kind, PathBuf::from(name)));
    assert_eq!(changed.files, BTreeSet::from(expected));
}

/// Цена снимка: `cargo test --release -p dzyga cost_of_a_snapshot -- --ignored --nocapture`.
#[test]
#[ignore = "замер, нужен release"]
fn cost_of_a_snapshot() {
    let files: Vec<String> = (0..2000)
        .map(|n| format!("lib/{}/{n}.dzg", n % 100))
        .collect();
    let files = files.iter().map(String::as_str);
    let files: Vec<&str> = files.chain(["Spinfile", "main.dzg"]).collect();
    let folder = Folder::new(&files);
    let mut watched = watch(&folder, "main.dzg");
    let mut changes = Changes::new(watched.look());
    let mut times: Vec<Duration> = (0..50)
        .map(|_| {
            let start = std::time::Instant::now();
            assert_eq!(changes.next(watched.look()), None);
            start.elapsed()
        })
        .collect();
    times.sort();
    println!("лучший {:?}, средний {:?}", times[0], times[25]);
    assert!(times[25] < Duration::from_millis(20));
}
