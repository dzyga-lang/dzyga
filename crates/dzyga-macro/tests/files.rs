//! `File.read!` in macros. `macros`.

mod common;

use std::fs;
use std::path::PathBuf;

use common::*;
use dzyga_macro::Files;

const COUNTRIES: &str = "macro country_methods(path)\n  File.read!(path.value).lines.map do |code|\n    \
                         quote\n      def $(\"#{code}?\") : Bool\n        code == $code\n      end\n    \
                         end\n  end\nend\n";

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("files_{name}"));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("app/lib")).unwrap();
        fs::write(folder.join("secret.txt"), "xx\n").unwrap();
        fs::write(folder.join("app/countries.txt"), "ua\npl\n").unwrap();
        Self(fs::canonicalize(folder).unwrap())
    }

    fn files(&self) -> Files {
        Files::new(&self.0.join("app"))
    }

    fn run(&self, path: &str) -> Outcome {
        let source = format!(
            "{COUNTRIES}class User\n  code : String\n  country_methods \"{path}\"\nend\n\
             u = User.new(code: \"ua\")\nputs u.ua?, u.pl?\n"
        );
        launch_with(&[("a.dzg", &source)], &self.files())
    }

    #[track_caller]
    fn fails(&self, path: &str, words: &[&str]) {
        let done = self.run(path);
        let [error] = &done.errors[..] else {
            panic!("{path}: {:?}", done.errors);
        };
        let shown = error.render(&done.sources);
        assert!(shown.starts_with("a.dzg:12:3: "), "{shown}");
        for word in words {
            assert!(error.message.contains(word), "no {word:?} in:\n{shown}");
        }
    }
}

#[test]
fn list_from_a_file() {
    let folder = Folder::new("list");
    for path in ["countries.txt", "lib/../countries.txt", "./countries.txt"] {
        let done = folder.run(path);
        assert_eq!(done.errors, [], "{path}");
        assert_eq!(done.output, "true\nfalse\n");
    }
}

#[test]
fn wrong_files() {
    let folder = Folder::new("wrong");
    fs::write(folder.0.join("app/bytes"), [0xff, 0xfe]).unwrap();
    folder.fails("nope.txt", &["nope.txt", "no such file"]);
    folder.fails("lib", &["`lib`", "it is a directory"]);
    folder.fails("bytes", &["`bytes`", "UTF-8"]);
}

#[test]
fn outside_of_the_project() {
    let folder = Folder::new("outside");
    let words = &["only read files of the project"];
    folder.fails("../secret.txt", words);
    folder.fails("../nope.txt", words);
    folder.fails(&folder.0.join("secret.txt").display().to_string(), words);
    #[cfg(unix)]
    {
        let link = folder.0.join("app/link.txt");
        std::os::unix::fs::symlink(folder.0.join("secret.txt"), link).unwrap();
        folder.fails("link.txt", words);
        let link = folder.0.join("app/out");
        std::os::unix::fs::symlink(&folder.0, link).unwrap();
        folder.fails("out/secret.txt", words);
    }
}

#[test]
fn file_is_read_once() {
    let folder = Folder::new("once");
    let files = folder.files();
    assert_eq!(files.read(None, "countries.txt").unwrap(), "ua\npl\n");
    fs::write(folder.0.join("app/countries.txt"), "de").unwrap();
    assert_eq!(files.read(None, "countries.txt").unwrap(), "ua\npl\n");
    assert!(!files.is_same(&(None, "countries.txt".into())));
    assert!(files.read(None, "no.txt").is_err());
    assert!(files.is_same(&(None, "no.txt".into())));
    let places: Vec<PathBuf> = files.places().into_iter().map(|(place, _)| place).collect();
    let app = folder.0.join("app");
    assert_eq!(places, [app.join("countries.txt"), app.join("no.txt")]);
    let ready = Files::ready(files.texts());
    assert_eq!(ready.texts(), files.texts());
    assert!(ready.read(None, "lib/a").is_err());
}

#[test]
fn only_reading() {
    for call in [
        "File.read(\"a\")",
        "File.write!(\"a\", \"b\")",
        "File.read!",
        "File.read!(\"a\", \"b\")",
        "File.read!(\"a\") { 1 }",
        "File",
    ] {
        let source = format!("macro m()\n  x = {call}\n  nil\nend\nm()\n");
        check_line(&source, 2, &["only read a file", "`File.read!(path)`"]);
    }
    let source = "macro m()\n  x = File.read!(5)\n  nil\nend\nm()\n";
    check_line(source, 2, &["must be `String`"]);
}

#[test]
fn outside_a_macro() {
    let source = "def f : String\n  File.read!(\"a.txt\")\nend\nputs f\n";
    check_error(source, "File", &["not supported yet"]);
    let own = "class File\n  def self.read(path : String) : String\n    path\n  end\nend\nputs File.read(\"a\")\n";
    check(own, "a\n");
}

/// Lines of a file from another system.
#[test]
fn lines_with_a_carriage_return() {
    let folder = Folder::new("lines");
    fs::write(folder.0.join("app/countries.txt"), "ua\r\npl\r\n").unwrap();
    assert_eq!(folder.run("countries.txt").output, "true\nfalse\n");
}
