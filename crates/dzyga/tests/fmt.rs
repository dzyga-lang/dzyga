//! Scenarios of the `format` spec about the command `dzyga fmt`.

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

use common::*;

const BAD: &[u8] = b"def f\nx=1\nx\nend";
const GOOD: &str = "def f\n  x = 1\n  x\nend\n";

struct Done {
    code: Option<i32>,
    out: String,
    errors: String,
}

fn fmt(folder: &Path, args: &[&str]) -> Done {
    let done = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .current_dir(folder)
        .arg("fmt")
        .args(args)
        .output()
        .unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    Done {
        code: done.status.code(),
        out: text(done.stdout),
        errors: text(done.stderr),
    }
}

/// Everything is fine, and these files have been changed.
#[track_caller]
fn check(folder: &Path, args: &[&str], changed: &str) {
    let done = fmt(folder, args);
    let found = (done.code, done.out.as_str(), done.errors.as_str());
    assert_eq!(found, (Some(0), changed, ""), "{args:?}");
}

fn read(folder: &Path, name: &str) -> String {
    fs::read_to_string(folder.join(name)).unwrap()
}

/// All names in the folder.
fn names(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<String> = names.collect();
    names.sort();
    names
}

// The command

#[test]
fn whole_project() {
    let root = save_project(
        "fmt_project",
        &[
            ("Spinfile", b"dzyga   \"0.1\"\n"),
            ("main.dzg", BAD),
            ("lib/cart.dzg", BAD),
            ("nested/Spinfile", b"dzyga   \"0.1\"\n"),
            ("nested/a.dzg", BAD),
            (".hidden/a.dzg", BAD),
            ("notes.txt", BAD),
        ],
    );
    check(
        &root.join("lib"),
        &[],
        "../Spinfile\ncart.dzg\n../main.dzg\n",
    );
    assert_eq!(read(&root, "Spinfile"), "dzyga \"0.1\"\n");
    assert_eq!(read(&root, "main.dzg"), GOOD);
    assert_eq!(read(&root, "lib/cart.dzg"), GOOD);
    for name in ["nested/a.dzg", ".hidden/a.dzg", "notes.txt"] {
        assert_eq!(read(&root, name).as_bytes(), BAD, "{name}");
    }
    assert_eq!(read(&root, "nested/Spinfile"), "dzyga   \"0.1\"\n");
}

#[test]
fn files_and_folders() {
    let root = save_project(
        "fmt_paths",
        &[
            ("main.dzg", BAD),
            ("other.dzg", BAD),
            ("lib/cart.dzg", BAD),
            ("lib/deep/item.dzg", BAD),
        ],
    );
    check(
        &root,
        &["main.dzg", "lib", "lib/cart.dzg"],
        "main.dzg\nlib/cart.dzg\nlib/deep/item.dzg\n",
    );
    assert_eq!(read(&root, "other.dzg").as_bytes(), BAD);
    // A full path is shown in full.
    let path = root.join("other.dzg").display().to_string();
    check(&root, &[&path], &format!("{path}\n"));
}

#[test]
fn style_of_its_own_project() {
    let root = save_project(
        "fmt_styles",
        &[
            ("shop/Spinfile", b"format do\n    indent 4\nend\n"),
            ("shop/main.dzg", BAD),
            ("a.dzg", BAD),
        ],
    );
    check(&root, &["shop/main.dzg", "a.dzg"], "shop/main.dzg\na.dzg\n");
    assert_eq!(
        read(&root, "shop/main.dzg"),
        "def f\n    x = 1\n    x\nend\n"
    );
    assert_eq!(read(&root, "a.dzg"), GOOD);
}

#[test]
fn macro_from_another_file() {
    let root = save_project(
        "fmt_macro",
        &[
            ("Spinfile", b""),
            // It would fail if somebody ran it.
            ("macros.dzg", b"macro twice(x)\n  panic(\"it runs\")\nend\n"),
            ("main.dzg", b"twice   :a\n"),
        ],
    );
    check(&root, &["main.dzg"], "main.dzg\n");
    assert_eq!(read(&root, "main.dzg"), "twice :a\n");
}

#[test]
fn macro_from_a_spin() {
    let root = save_project(
        "fmt_spin",
        &[
            ("app/Spinfile", b"spin   \"http\",path: \"../http\"\n"),
            ("app/main.dzg", b"twice   :a\nx=::Http\n"),
            ("http/Spinfile", b"format do\n    indent 4\nend\n"),
            ("http/http.dzg", b"macro twice(x)\n  1\nend\n"),
        ],
    );
    check(&root.join("app"), &[], "Spinfile\nmain.dzg\n");
    let spinfile = "spin \"http\", path: \"../http\"\n";
    assert_eq!(read(&root, "app/Spinfile"), spinfile);
    assert_eq!(read(&root, "app/main.dzg"), "twice :a\nx = ::Http\n");
    // Files of the spin belong to another project, and it has its own style.
    let http = read(&root, "http/http.dzg");
    assert!(http.contains("\n  1"), "{http}");
    check(&root, &["http"], "http/http.dzg\n");
    let http = read(&root, "http/http.dzg");
    assert!(http.contains("\n    1"), "{http}");
}

#[test]
fn no_project() {
    // The folder of the build has no `Spinfile` above.
    let folder = save_project("fmt_no_project", &[("a.dzg", BAD)]);
    let done = fmt(&folder, &[]);
    assert_eq!(done.code, Some(2));
    assert!(done.errors.contains("no file given"), "{}", done.errors);
    assert_eq!(read(&folder, "a.dzg").as_bytes(), BAD);
}

#[test]
fn unknown_option() {
    let folder = save_project("fmt_option", &[("a.dzg", BAD)]);
    let done = fmt(&folder, &["--fix", "a.dzg"]);
    assert_eq!(done.code, Some(2));
    assert!(
        done.errors.contains("unknown option `--fix`"),
        "{}",
        done.errors
    );
    assert_eq!(read(&folder, "a.dzg").as_bytes(), BAD);
}

#[test]
fn help_names_fmt() {
    let out = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .arg("--help")
        .output();
    let help = String::from_utf8(out.unwrap().stdout).unwrap();
    assert!(help.contains("dzyga fmt [--check] [PATH...]"), "{help}");
}

// The output

#[test]
fn only_changed_files_are_named() {
    let root = save_project(
        "fmt_changed",
        &[
            ("Spinfile", b""),
            ("a.dzg", BAD),
            ("b.dzg", GOOD.as_bytes()),
        ],
    );
    let time = |name: &str| fs::metadata(root.join(name)).unwrap().modified().unwrap();
    let before = time("b.dzg");
    check(&root, &[], "a.dzg\n");
    assert_eq!(time("b.dzg"), before);
    let before = time("a.dzg");
    check(&root, &[], "");
    assert_eq!(time("a.dzg"), before);
}

#[test]
fn check_changes_nothing() {
    let root = save_project(
        "fmt_check",
        &[
            ("Spinfile", b""),
            ("a.dzg", BAD),
            ("b.dzg", GOOD.as_bytes()),
        ],
    );
    let done = fmt(&root, &["--check"]);
    let found = (done.code, done.out.as_str(), done.errors.as_str());
    assert_eq!(found, (Some(1), "a.dzg\n", ""));
    assert_eq!(read(&root, "a.dzg").as_bytes(), BAD);
    // The option can also come after the names.
    assert_eq!(fmt(&root, &["a.dzg", "--check"]).code, Some(1));
    check(&root, &[], "a.dzg\n");
    check(&root, &["--check"], "");
}

// Files with errors

#[test]
fn file_with_an_error_stays() {
    let broken = b"x=1\ndef f\n  y=2\n";
    let root = save_project(
        "fmt_broken",
        &[("Spinfile", b""), ("a.dzg", broken), ("b.dzg", BAD)],
    );
    let done = fmt(&root, &[]);
    assert_eq!((done.code, done.out.as_str()), (Some(1), "b.dzg\n"));
    assert!(done.errors.starts_with("a.dzg:"), "{}", done.errors);
    assert_eq!(read(&root, "a.dzg").as_bytes(), broken);
    assert_eq!(read(&root, "b.dzg"), GOOD);
}

#[test]
fn file_with_try_stays() {
    let old = b"def find(id : Int) : Int\n  id\nend\n\nputs try find(1)\n";
    let root = save_project("fmt_try", &[("Spinfile", b""), ("a.dzg", old)]);
    let done = fmt(&root, &[]);
    assert_eq!((done.code, done.out.as_str()), (Some(1), ""));
    let text = "there is no `try` keyword, just remove it";
    assert!(done.errors.starts_with("a.dzg:5:6:"), "{}", done.errors);
    assert!(done.errors.contains(text), "{}", done.errors);
    assert_eq!(read(&root, "a.dzg").as_bytes(), old);
}

#[test]
fn no_such_file() {
    let root = save_project("fmt_missing", &[("b.dzg", BAD), ("c.dzg", b"\xff")]);
    let done = fmt(&root, &["nope.dzg", "c.dzg", "b.dzg"]);
    assert_eq!((done.code, done.out.as_str()), (Some(1), "b.dzg\n"));
    for part in ["`nope.dzg`: no such file", "`c.dzg`: it is not UTF-8"] {
        assert!(done.errors.contains(part), "{}", done.errors);
    }
}

#[test]
fn error_in_spinfile() {
    let root = save_project(
        "fmt_spinfile",
        &[("Spinfile", b"format do\n  indnt 4\nend\n"), ("a.dzg", BAD)],
    );
    let done = fmt(&root, &[]);
    assert_eq!((done.code, done.out.as_str()), (Some(1), ""));
    assert!(done.errors.starts_with("Spinfile:2:3:"), "{}", done.errors);
    // Once, and not for every file.
    assert_eq!(done.errors.matches("maybe you meant `indent`").count(), 1);
    assert_eq!(read(&root, "a.dzg").as_bytes(), BAD);
}

// Writing

#[cfg(unix)]
#[test]
fn rights_stay() {
    use std::os::unix::fs::PermissionsExt;

    let root = save_project("fmt_rights", &[("a.dzg", BAD)]);
    let path = root.join("a.dzg");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    check(&root, &["a.dzg"], "a.dzg\n");
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert_eq!(names(&root), ["a.dzg"]);
}

#[cfg(unix)]
#[test]
fn link_stays_a_link() {
    let root = save_project("fmt_link", &[("lib/real.dzg", BAD)]);
    std::os::unix::fs::symlink("lib/real.dzg", root.join("link.dzg")).unwrap();
    check(&root, &["link.dzg"], "link.dzg\n");
    assert!(
        fs::symlink_metadata(root.join("link.dzg"))
            .unwrap()
            .is_symlink()
    );
    assert_eq!(read(&root, "lib/real.dzg"), GOOD);
    // A folder with the file and the link has one file.
    fs::write(root.join("lib/real.dzg"), BAD).unwrap();
    check(&root, &["."], "lib/real.dzg\n");
}

#[cfg(unix)]
#[test]
fn cannot_write() {
    use std::os::unix::fs::PermissionsExt;

    let root = save_project("fmt_locked", &[("lib/a.dzg", BAD), ("b.dzg", BAD)]);
    let rights = |name: &str, mode| {
        fs::set_permissions(root.join(name), fs::Permissions::from_mode(mode)).unwrap();
    };
    rights("lib", 0o555);
    rights("b.dzg", 0o444);
    let done = fmt(&root, &["lib/a.dzg", "b.dzg"]);
    rights("lib", 0o755);
    rights("b.dzg", 0o644);
    assert_eq!((done.code, done.out.as_str()), (Some(1), ""));
    for name in ["lib/a.dzg", "b.dzg"] {
        let expected = format!("could not write `{name}`: access denied");
        assert!(done.errors.contains(&expected), "{}", done.errors);
        assert_eq!(read(&root, name).as_bytes(), BAD);
    }
    assert_eq!(names(&root.join("lib")), ["a.dzg"]);
}
