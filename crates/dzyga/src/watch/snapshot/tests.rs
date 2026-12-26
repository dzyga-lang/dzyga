//! Snapshots of a temporary directory before and after an edit. The command is not needed here.

use std::fs::File;
use std::time::Duration;

use super::*;
use crate::project::tests::Folder;

/// A project in which `main.dzg` is run.
const PROJECT: &[&str] = &["Spinfile", "main.dzg", "lib/a.dzg", "lib/b.dzg"];

/// Watches this file, names the others by the path from the directory.
fn watch(folder: &Folder, name: &str) -> Watched {
    Watched {
        path: folder.path(name),
        real: None,
        current: Some(folder.0.clone()),
        environment: "development".into(),
        read: Vec::new(),
    }
}

/// Names of what the edit changed. The file given to the command is called `GIVEN`.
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
        .map(|name| if name == given { "GIVEN".into() } else { name })
        .collect()
}

/// The same when `main.dzg` is run.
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
    assert_eq!(changed, ["GIVEN"]);
    let changed = edit(&folder, || write(&folder, "Spinfile", "# shop"));
    assert_eq!(changed, ["Spinfile"]);
    // The text is the same, the time is newer or older than before.
    for time in [SystemTime::now() + hour, SystemTime::now() - hour] {
        let changed = edit(&folder, || set_time(&folder, "main.dzg", time));
        assert_eq!(changed, ["GIVEN"]);
    }
}

/// Only Unix has a file number, and the time and length are the same here.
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
    assert_eq!(edit(&folder, rename), ["GIVEN"]);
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
    assert_eq!(changed, ["Spinfile", "B.dzg", "GIVEN", "z.dzg"]);
}

/// Files are named as in messages, see the `project` spec.
#[test]
fn names_of_files() {
    let folder = Folder::new(&["shop/Spinfile", "shop/main.dzg", "shop/lib/a.dzg"]);
    let mut watched = Watched {
        path: folder.path("shop/main.dzg"),
        real: None,
        current: Some(folder.path("shop/lib")),
        environment: "development".into(),
        read: Vec::new(),
    };
    let edit = || {
        for name in ["shop/main.dzg", "shop/lib/a.dzg", "shop/Spinfile"] {
            write(&folder, name, "# 1");
        }
    };
    let expected = ["../Spinfile", "a.dzg", "GIVEN"];
    assert_eq!(names(&folder, &mut watched, edit), expected);
    // Given by a full path, so the others are full too.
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
    assert_eq!(names(&folder, &mut watched, edit), ["GIVEN"]);
}

#[test]
fn env_files() {
    let project = Folder::new(PROJECT);
    let alone = Folder::new(&["main.dzg"]);
    for folder in [project, alone] {
        let mut watched = watch(&folder, "main.dzg");
        for name in [".env", ".env.development"] {
            // They are not there at first.
            for text in ["A=1", "A=22"] {
                let edit = || write(&folder, name, text);
                assert_eq!(names(&folder, &mut watched, edit), [name]);
            }
            let edit = || fs::remove_file(folder.path(name)).unwrap();
            assert_eq!(names(&folder, &mut watched, edit), [name]);
        }
        let edit = || write(&folder, ".env.test", "A=1");
        assert_eq!(names(&folder, &mut watched, edit), [""; 0]);
    }
}

/// Files around enter and leave the project, but only `Spinfile` is named.
#[test]
fn spinfile_that_changes_the_root() {
    let folder = Folder::new(&["shop/bin/a.dzg", "shop/bin/b.dzg", "shop/c.dzg", "d.dzg"]);
    let mut watched = watch(&folder, "shop/bin/a.dzg");
    let spinfiles = ["Spinfile", "shop/Spinfile", "shop/bin/Spinfile"];
    // Each next one is nearer to the file.
    for name in spinfiles {
        let edit = || write(&folder, name, "");
        assert_eq!(names(&folder, &mut watched, edit), [name]);
    }
    // This one does not change the root: there is another one nearer.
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
    assert_eq!(names(&folder, &mut watched, edit), ["GIVEN"]);
    assert_eq!(watched.look().given, Err(ErrorKind::NotFound));
    // The others are watched without it too.
    let edit = || write(&folder, "lib/a.dzg", "# 1");
    assert_eq!(names(&folder, &mut watched, edit), ["lib/a.dzg"]);
    let edit = || write(&folder, "main.dzg", "");
    assert_eq!(names(&folder, &mut watched, edit), ["GIVEN"]);
}

#[test]
fn main_file_that_appears_later() {
    let folder = Folder::new(&["Spinfile", "lib/a.dzg"]);
    let mut watched = watch(&folder, "main.dzg");
    let edit = || write(&folder, "main.dzg", "");
    assert_eq!(names(&folder, &mut watched, edit), ["GIVEN"]);
}

#[test]
fn removed_project() {
    let folder = Folder::new(&["shop/Spinfile", "shop/main.dzg", "shop/lib/a.dzg"]);
    let mut watched = watch(&folder, "shop/main.dzg");
    let edit = || fs::remove_dir_all(folder.path("shop")).unwrap();
    let expected = ["shop/Spinfile", "GIVEN"];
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
    assert_eq!(names(&folder, &mut watched, edit), ["GIVEN"]);
    let edit = || write(&folder, "shop/other.dzg", "# 1");
    assert_eq!(names(&folder, &mut watched, edit), ["shop/other.dzg"]);
    // Another file of the same project, then another project.
    let edit = || link("shop/other.dzg");
    assert_eq!(names(&folder, &mut watched, edit), ["GIVEN"]);
    let edit = || link("tools/main.dzg");
    assert_eq!(names(&folder, &mut watched, edit), ["GIVEN"]);
    // Now the new project is watched, and the old one is not.
    let edit = || write(&folder, "shop/main.dzg", "# 23");
    assert_eq!(names(&folder, &mut watched, edit), [""; 0]);
    let edit = || write(&folder, "tools/lib.dzg", "# 1");
    assert_eq!(names(&folder, &mut watched, edit), ["tools/lib.dzg"]);
    // The link was deleted, but the file itself is in place.
    let edit = || fs::remove_file(folder.path("bin/run.dzg")).unwrap();
    assert_eq!(names(&folder, &mut watched, edit), ["GIVEN"]);
}

#[cfg(unix)]
#[test]
fn broken_links() {
    let folder = Folder::new(PROJECT);
    let changed = edit(&folder, || folder.link(Path::new("c.txt"), "lib/c.dzg"));
    assert_eq!(changed, ["lib/c.dzg"]);
    let changed = edit(&folder, || write(&folder, "lib/c.txt", ""));
    assert_eq!(changed, ["lib/c.dzg"]);
    // Through the link the file itself is watched.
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
    for (name, expected) in [("main.dzg", "GIVEN"), ("lib/a.dzg", "lib/a.dzg")] {
        assert_eq!(edit(&folder, || set(name, 0o000)), [expected]);
        assert_eq!(edit(&folder, || set(name, 0o644)), [expected]);
    }
    set("lib", 0o000);
    let is_closed = fs::read_dir(folder.path("lib")).is_err();
    let open = edit(&folder, || set("lib", 0o755));
    // For root there are no closed directories.
    if is_closed {
        assert_eq!(open, ["lib", "lib/a.dzg", "lib/b.dzg"]);
    }
}

// When to check

/// Snapshot of a project where each file has a one-letter name, and the number is its length.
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
        spins: Vec::new(),
        top: None,
        gaps: Vec::new(),
        files: files.collect(),
        read: BTreeMap::new(),
    }
}

/// Names from the answer.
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

/// Scenario about a change during the start: the snapshot was taken before the check, so the next
/// one differs from it.
#[test]
fn change_after_the_answer_gives_a_new_one() {
    let mut changes = Changes::new(snapshot(&[("a", 1), ("b", 1)]));
    answer(&mut changes, &[("a", 2), ("b", 1)]);
    let first = answer(&mut changes, &[("a", 2), ("b", 1)]);
    assert_eq!(first, Some(vec!["a".into()]));
    // The file was changed during the check. The previous change is not mentioned any more.
    assert_eq!(answer(&mut changes, &[("a", 2), ("b", 2)]), None);
    let second = answer(&mut changes, &[("a", 2), ("b", 2)]);
    assert_eq!(second, Some(vec!["b".into()]));
}

/// The file changed for a moment and changed back: this is a change too.
#[test]
fn change_that_was_undone_is_a_change() {
    let mut changes = Changes::new(snapshot(&[("a", 1)]));
    assert_eq!(answer(&mut changes, &[("a", 2)]), None);
    assert_eq!(answer(&mut changes, &[("a", 1)]), None);
    assert_eq!(answer(&mut changes, &[("a", 1)]), Some(vec!["a".into()]));
}

/// `git checkout` may delete `Spinfile` for a moment. A change of a file next to it is named
/// anyway.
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

/// Cost of a snapshot: `cargo test --release -p dzyga cost_of_a_snapshot -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, needs release"]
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
    println!("best {:?}, median {:?}", times[0], times[25]);
    assert!(times[25] < Duration::from_millis(20));
}

// Files for macros

/// Names of what changed since the last answer, there is nothing else to wait for.
fn quiet(changes: &mut Changes, watched: &mut Watched) -> Vec<String> {
    let first = changes.next(watched.look());
    assert!(first.is_none());
    let changed = changes.next(watched.look());
    changed.map_or(Vec::new(), |changed| watched.names(&changed))
}

/// Files that macros have read: the root is the folder.
fn read(folder: &Folder, names: &[&str]) -> Files {
    let files = Files::new(&folder.0);
    for name in names {
        let _ = files.read(None, name);
    }
    files
}

#[test]
fn files_that_macros_read() {
    let folder = Folder::new(PROJECT);
    write(&folder, "b.txt", "b");
    let mut watched = watch(&folder, "main.dzg");
    let mut changes = Changes::new(watched.look());
    let files = read(&folder, &["b.txt", "a.txt", "lib/a.dzg"]);
    changes.follow(watched.follow(&files));
    assert_eq!(quiet(&mut changes, &mut watched), [""; 0]);
    // The files of the project come first. The one that is code too is named once.
    for name in ["b.txt", "a.txt", "lib/a.dzg", "lib/b.dzg"] {
        write(&folder, name, "# 1");
    }
    let all = ["lib/a.dzg", "lib/b.dzg", "a.txt", "b.txt"];
    assert_eq!(quiet(&mut changes, &mut watched), all);
    // The same files again, and then only one of them.
    for names in [&["b.txt", "a.txt"][..], &["a.txt"], &["b.txt", "a.txt"]] {
        changes.follow(watched.follow(&read(&folder, names)));
        assert_eq!(quiet(&mut changes, &mut watched), [""; 0], "{names:?}");
    }
    fs::remove_file(folder.path("a.txt")).unwrap();
    assert_eq!(quiet(&mut changes, &mut watched), ["a.txt"]);
}

/// The file changed after a macro had read it, but before we began to watch it.
#[test]
fn file_for_a_macro_changed_during_the_check() {
    let folder = Folder::new(PROJECT);
    write(&folder, "a.txt", "a");
    let mut watched = watch(&folder, "main.dzg");
    let mut changes = Changes::new(watched.look());
    let files = read(&folder, &["a.txt"]);
    write(&folder, "a.txt", "b");
    changes.follow(watched.follow(&files));
    assert_eq!(quiet(&mut changes, &mut watched), ["a.txt"]);
    // The next check has read the new text, but the file changed once more.
    let files = read(&folder, &["a.txt"]);
    write(&folder, "a.txt", "ccc");
    changes.follow(watched.follow(&files));
    assert_eq!(quiet(&mut changes, &mut watched), ["a.txt"]);
}
