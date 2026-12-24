//! Scenarios of the `project` spec: the project root, project files and the file in messages.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::{env, process};

use super::*;

/// A temporary directory. It disappears together with this value.
pub struct Folder(pub PathBuf);

impl Folder {
    /// A directory with these files. They need no text: only the names matter here.
    pub fn new(files: &[&str]) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = env::temp_dir().join(format!("dzyga-project-{}-{number}", process::id()));
        fs::create_dir_all(&path).unwrap();
        let folder = Self(fs::canonicalize(path).unwrap());
        for file in files {
            let path = folder.path(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        folder
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    #[cfg(unix)]
    pub fn link(&self, to: &Path, name: &str) {
        std::os::unix::fs::symlink(to, self.path(name)).unwrap();
    }

    /// Project files from this directory, paths are relative to it.
    #[track_caller]
    fn files(&self, main: Option<&str>) -> Vec<String> {
        let main = main.map(|main| self.path(main));
        let (files, problems) = find_files(&self.0, main.as_deref());
        assert!(problems.is_empty(), "{problems:?}");
        let files = files.iter().map(|file| shown_path(file, Some(&self.0)));
        files.collect()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Project root

#[test]
fn root_is_above_the_file() {
    let folder = Folder::new(&["shop/Spinfile", "shop/text.dzg", "shop/bin/start.dzg"]);
    let shop = Some(folder.path("shop"));
    assert_eq!(find_root(&folder.path("shop/bin")), shop);
    assert_eq!(find_root(&folder.path("shop")), shop);
}

#[test]
fn no_root() {
    let folder = Folder::new(&["a.dzg", "b.dzg", "below/Spinfile"]);
    assert_eq!(find_root(&folder.0), None);
}

#[test]
fn nearest_root_wins() {
    let folder = Folder::new(&["shop/Spinfile", "shop/tools/Spinfile", "shop/tools/a.dzg"]);
    let tools = folder.path("shop/tools");
    assert_eq!(find_root(&tools), Some(tools));
}

#[test]
fn folder_named_spinfile_is_not_a_root() {
    let folder = Folder::new(&["shop/Spinfile", "shop/lib/Spinfile/a.dzg"]);
    let lib = folder.path("shop/lib");
    assert_eq!(find_root(&lib), Some(folder.path("shop")));
    assert_eq!(
        Folder::files(&Folder(folder.path("shop")), None),
        ["lib/Spinfile/a.dzg"]
    );
}

#[cfg(unix)]
#[test]
fn root_of_a_link_is_near_the_real_file() {
    let folder = Folder::new(&["shop/Spinfile", "shop/main.dzg", "bin/other.dzg"]);
    folder.link(&folder.path("shop/main.dzg"), "bin/shop.dzg");
    let (project, main) = Project::read(&folder.path("bin/shop.dzg")).unwrap();
    let files = project.sources.files().iter();
    let names: Vec<_> = files.map(|file| Path::new(&file.name)).collect();
    let spinfile = folder.path("shop/Spinfile");
    // The file is named the way it was written.
    assert_eq!(names, [&*spinfile, &*folder.path("bin/shop.dzg")]);
    assert_eq!((project.code, main), (1, 0));
}

// Project files

#[test]
fn files_of_all_folders() {
    let folder = Folder::new(&["Spinfile", "main.dzg", "lib/shop/cart.dzg", "lib/a.dzg"]);
    let expected = ["lib/a.dzg", "lib/shop/cart.dzg", "main.dzg"];
    assert_eq!(folder.files(None), expected);
    assert_eq!(folder.files(Some("main.dzg")), expected);
}

#[test]
fn files_that_are_left_out() {
    let folder = Folder::new(&[
        "Spinfile",
        ".old/a.dzg",
        ".b.dzg",
        ".dzg",
        "tools/Spinfile",
        "tools/c.dzg",
        "tools/deep/d.dzg",
        "notes.txt",
        "dzg",
        "a.dzg.bak",
        "main.dzg",
    ]);
    assert_eq!(folder.files(None), ["main.dzg"]);
}

#[test]
fn order_is_by_parts_of_the_path() {
    // Directory `a` comes before `a.dzg` although `.` is less than `/`: names are compared, not
    // strings.
    let folder = Folder::new(&[
        "Spinfile",
        "a.dzg",
        "a/z.dzg",
        "a-b/c.dzg",
        "B.dzg",
        "a/b/c.dzg",
        "φάκελος/ωδή.dzg",
        "φάκελος/αετός.dzg",
        "ψωμί.dzg",
        "a10.dzg",
        "a9.dzg",
        "φάκελος.dzg/μέσα.dzg",
    ]);
    let expected = [
        "B.dzg",
        "a/b/c.dzg",
        "a/z.dzg",
        "a-b/c.dzg",
        "a.dzg",
        "a10.dzg",
        "a9.dzg",
        "φάκελος/αετός.dzg",
        "φάκελος/ωδή.dzg",
        "φάκελος.dzg/μέσα.dzg",
        "ψωμί.dzg",
    ];
    assert_eq!(folder.files(None), expected);
}

#[test]
fn main_file_is_always_in() {
    let folder = Folder::new(&["Spinfile", "text.dzg", ".try.dzg", ".old/a.dzg", "script"]);
    assert_eq!(folder.files(Some(".try.dzg")), [".try.dzg", "text.dzg"]);
    assert_eq!(folder.files(Some(".old/a.dzg")), [".old/a.dzg", "text.dzg"]);
    assert_eq!(folder.files(Some("script")), ["script", "text.dzg"]);
    assert_eq!(folder.files(Some("text.dzg")), ["text.dzg"]);
}

#[cfg(unix)]
#[test]
fn links() {
    let folder = Folder::new(&[
        "shop/Spinfile",
        "shop/lib/cart.dzg",
        "out/b.dzg",
        "out/c.dzg",
    ]);
    let shop = Folder(folder.path("shop"));
    // To the root, to a directory outside and to each other.
    shop.link(&shop.0, "again");
    shop.link(&shop.0, "lib/up");
    shop.link(&folder.path("out"), "out");
    shop.link(&folder.path("out"), "folder.dzg");
    // `copy.dzg` comes earlier in order, but the file is already there under its own name.
    shop.link(&shop.path("lib/cart.dzg"), "copy.dzg");
    // Two links to one file outside.
    shop.link(&folder.path("out/b.dzg"), "two.dzg");
    shop.link(&folder.path("out/b.dzg"), "one.dzg");
    assert_eq!(shop.files(None), ["lib/cart.dzg", "one.dzg"]);
}

#[cfg(unix)]
#[test]
fn link_to_the_hidden_main_file() {
    let folder = Folder::new(&["Spinfile", ".try.dzg"]);
    folder.link(&folder.path(".try.dzg"), "a.dzg");
    assert_eq!(folder.files(None), ["a.dzg"]);
    assert_eq!(folder.files(Some(".try.dzg")), [".try.dzg"]);
}

/// They must not be skipped silently: names would be lost. Reading will report them.
#[cfg(unix)]
#[test]
fn broken_links_are_in() {
    let folder = Folder::new(&["Spinfile"]);
    folder.link(Path::new("missing"), "a.dzg");
    folder.link(Path::new("loop.dzg"), "loop.dzg");
    folder.link(Path::new("missing"), "notes.txt");
    assert_eq!(folder.files(None), ["a.dzg", "loop.dzg"]);
}

/// Reading a pipe would never end.
#[cfg(unix)]
#[test]
fn pipes_are_left_out() {
    let folder = Folder::new(&["Spinfile", "main.dzg"]);
    let pipe = folder.path("pipe.dzg");
    let made = process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    folder.link(&pipe, "link.dzg");
    assert_eq!(folder.files(None), ["main.dzg"]);
}

#[cfg(unix)]
#[test]
fn closed_folders_are_named() {
    use std::os::unix::fs::PermissionsExt;

    let folder = Folder::new(&["Spinfile", "main.dzg", "b/x.dzg", "a/x.dzg"]);
    let set = |mode| {
        for name in ["a", "b"] {
            let mode = fs::Permissions::from_mode(mode);
            fs::set_permissions(folder.path(name), mode).unwrap();
        }
    };
    set(0o000);
    let is_closed = fs::read_dir(folder.path("a")).is_err();
    let (files, problems) = find_files(&folder.0, None);
    set(0o755);
    // For root there are no closed directories.
    if !is_closed {
        return;
    }
    assert_eq!(files, [folder.path("main.dzg")]);
    let problems: Vec<_> = problems
        .into_iter()
        .map(|(path, error)| (path, error.kind()))
        .collect();
    let denied = |name| (folder.path(name), ErrorKind::PermissionDenied);
    assert_eq!(problems, [denied("a"), denied("b")]);
}

/// macOS does not allow such a name.
#[cfg(target_os = "linux")]
#[test]
fn name_that_is_not_utf8() {
    use std::os::unix::ffi::OsStrExt;

    let folder = Folder::new(&["Spinfile", "b.dzg"]);
    let strange = folder.0.join(OsStr::from_bytes(b"a\xFF.dzg"));
    fs::write(&strange, "").unwrap();
    let (files, _) = find_files(&folder.0, None);
    assert_eq!(files, [strange, folder.path("b.dzg")]);
    assert_eq!(shown_path(&files[0], Some(&folder.0)), "a\u{FFFD}.dzg");
}

// File in messages

#[cfg(unix)]
#[test]
fn path_from_the_current_folder() {
    for (current, expected) in [
        ("/home/shop", "lib/math.dzg"),
        ("/home/shop/lib", "math.dzg"),
        ("/home", "shop/lib/math.dzg"),
        ("/home/shop/bin/x", "../../lib/math.dzg"),
        // The name starts the same, but it is another directory.
        ("/home/shop/li", "../lib/math.dzg"),
        ("/tmp", "../home/shop/lib/math.dzg"),
        ("/", "home/shop/lib/math.dzg"),
    ] {
        let shown = shown_path(Path::new("/home/shop/lib/math.dzg"), Some(current.as_ref()));
        assert_eq!(shown, expected, "{current}");
    }
    let here = Path::new("/home/shop");
    assert_eq!(shown_path(here, Some(here)), ".");
}

#[cfg(unix)]
#[test]
fn full_path() {
    let path = "/home/shop/lib/math.dzg";
    assert_eq!(shown_path(Path::new(path), None), path);
}
