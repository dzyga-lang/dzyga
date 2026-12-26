//! Several projects in one repository, `members "apps/*"`. The `spin-members` spec. Spins from git are
//! in `git_spins.rs`, the editor is in `lsp.rs` and `--watch` is in `watch.rs`.

mod common;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::save_project;

/// Two programs and a spin for both of them.
const REPO: [(&str, &str); 7] = [
    ("Spinfile", "dzyga \"0.1\"\nmembers \"apps/*\"\n"),
    ("apps/billing/Spinfile", ""),
    (
        "apps/billing/billing.dzg",
        "module Billing\n  def bill : String\n    \"bill\"\n  end\nend\n\ntest \"billing\" do\n  assert \
         Billing.bill == \"bill\"\nend\n",
    ),
    (
        "apps/web/Spinfile",
        "spin \"billing\", path: \"../billing\"\n",
    ),
    ("apps/web/main.dzg", "puts \"web #{Billing.bill}\"\n"),
    (
        "apps/cli/Spinfile",
        "spin \"billing\", path: \"../billing\"\n",
    ),
    ("apps/cli/main.dzg", "puts \"cli #{Billing.bill}\"\n"),
];
const TEST: &str = "test \"one\" do\n  assert 1 == 1\nend\n";

/// A repository with these files over the usual ones. A file without a text is not there.
struct Repo(PathBuf);

impl Repo {
    fn new(name: &str, more: &[(&str, &str)]) -> Self {
        let old = REPO.iter();
        let old = old.filter(|(name, _)| more.iter().all(|(new, _)| new != name));
        let repo = Self::empty(name);
        for (name, text) in old.chain(more) {
            repo.save(name, text);
        }
        repo
    }

    fn empty(name: &str) -> Self {
        let folder = save_project(&format!("members_{name}"), &[("home/.keep", b"")]);
        Self(fs::canonicalize(folder).unwrap())
    }

    fn save(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).unwrap()
    }

    fn command(&self, folder: &str, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
        command
            .env_remove("DZYGA_ENV")
            .env("HOME", self.0.join("home"))
            .env("DZYGA_CACHE", self.0.join("home/cache"))
            .args(args)
            .current_dir(self.0.join(folder));
        command
    }

    fn run(&self, folder: &str, args: &[&str]) -> (String, String, i32) {
        done(&mut self.command(folder, args), "")
    }

    /// No errors, code 0.
    #[track_caller]
    fn check(&self, folder: &str, args: &[&str], expected: &str) {
        let done = self.run(folder, args);
        assert_eq!(done, (expected.into(), String::new(), 0), "{args:?}");
    }

    /// The command prints one error, it starts with the place and has these words.
    #[track_caller]
    fn fails(&self, folder: &str, args: &[&str], place: &str, words: &[&str]) {
        let (out, errors, code) = self.run(folder, args);
        assert_eq!((&*out, code), ("", 1), "{args:?}: {errors}");
        let is_first = |line: &&str| line.contains(".dzg:") || line.contains("Spinfile:");
        let found: Vec<&str> = errors.lines().filter(is_first).collect();
        let [error] = &found[..] else {
            panic!("{args:?}: {errors}");
        };
        assert!(error.starts_with(&format!("{place}: ")), "{error}");
        for word in words {
            assert!(errors.contains(word), "no {word:?} in {errors}");
        }
    }
}

fn done(command: &mut Command, input: &str) -> (String, String, i32) {
    let mut process = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = process.stdin.take().unwrap().write_all(input.as_bytes());
    let out = process.wait_with_output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    let code = out.status.code().unwrap();
    (text(out.stdout), text(out.stderr), code)
}

// Folders of the members

#[test]
fn list_of_members() {
    let repo = Repo::new(
        "list",
        &[
            ("Spinfile", "members \"apps/*\",\n  \"tools/cli\"\n"),
            ("tools/cli/Spinfile", ""),
            ("tools/cli/a.dzg", TEST),
            ("tools/old/Spinfile", ""),
            ("tools/old/a.dzg", TEST),
        ],
    );
    let expected = "apps/billing/billing.dzg\n  ✓ billing\ntools/cli/a.dzg\n  ✓ one\n\nTests: 2, all \
                    passed\n";
    repo.check("", &["test"], expected);
}

#[test]
fn folder_without_a_spinfile() {
    let repo = Repo::new(
        "no_spinfile",
        &[
            ("main.dzg", "puts shared\n"),
            ("apps/shared/a.dzg", "def shared : Int\n  5\nend\n"),
            ("apps/.old/Spinfile", "dzyga \"9.9\""),
        ],
    );
    repo.check("", &["run", "main.dzg"], "5\n");
    repo.check("", &["check"], "");
}

#[test]
fn nothing_is_found() {
    let repo = Repo::new(
        "nothing",
        &[("Spinfile", "members \"apps/*\", \"libs/*\"\n")],
    );
    for _ in 0..2 {
        let words = ["there are no folders with a `Spinfile` in `libs/*`"];
        repo.fails("", &["check"], "Spinfile:1:19", &words);
        repo.fails("", &["test"], "Spinfile:1:19", &words);
        repo.fails("", &["fmt"], "Spinfile:1:19", &words);
        repo.fails("", &["install"], "Spinfile:1:19", &words);
        let main = ["run", "main.dzg"];
        repo.fails("apps/web", &main, "../../Spinfile:1:19", &words);
        repo.save("libs/new/a.dzg", "");
    }
    repo.save("libs/new/Spinfile", "");
    repo.check("", &["check"], "");
}

#[test]
fn no_folder_of_a_member() {
    let repo = Repo::new("no_folder", &[("Spinfile", "members \"tools/cli\"\n")]);
    repo.fails("", &["check"], "Spinfile:1:9", &["there is no folder"]);
    repo.save("tools/cli/a.dzg", "");
    repo.fails("", &["check"], "Spinfile:1:9", &["it has no `Spinfile`"]);
}

#[cfg(unix)]
#[test]
fn member_that_is_a_link() {
    use std::os::unix::fs::symlink;

    let repo = Repo::new("link", &[("libs/web/Spinfile", "")]);
    let outside = Repo::empty("link_outside");
    outside.save("Spinfile", "");
    let words = ["`apps/other` cannot be a member: it is a link"];
    for target in [&*outside.0, Path::new("../libs/web")] {
        let link = repo.0.join("apps/other");
        symlink(target, &link).unwrap();
        repo.fails("", &["check"], "Spinfile:2:9", &words);
        let main = ["run", "main.dzg"];
        repo.fails("apps/web", &main, "../../Spinfile:2:9", &words);
        fs::remove_file(link).unwrap();
    }
    // A link to another member changes nothing.
    symlink("web", repo.0.join("apps/current")).unwrap();
    symlink("nowhere", repo.0.join("apps/broken")).unwrap();
    repo.check("", &["check"], "");
    repo.check("", &["run", "apps/current/main.dzg"], "web bill\n");
}

// The root

#[test]
fn project_that_is_not_in_the_list() {
    let environments = "environments :development, :test, :production, :demo\n";
    let repo = Repo::new(
        "not_in_the_list",
        &[
            ("demo/Spinfile", environments),
            ("demo/a.dzg", TEST),
            ("apps/web/sample/Spinfile", environments),
        ],
    );
    let expected = "apps/billing/billing.dzg\n  ✓ billing\n\nTests: 1, all passed\n";
    repo.check("", &["test"], expected);
    repo.check(
        "demo",
        &["test"],
        "a.dzg\n  ✓ one\n\nTests: 1, all passed\n",
    );
    repo.check("apps/web/sample", &["check"], "");
}

#[test]
fn members_of_a_member() {
    let repo = Repo::new(
        "of_a_member",
        &[
            ("apps/web/Spinfile", "members \"plugins/*\"\n"),
            ("apps/web/plugins/a/Spinfile", ""),
            ("apps/web/plugins/a/main.dzg", "puts 1\n"),
        ],
    );
    let web = "`members` is for the whole repository, only its root can have it: `Spinfile`";
    repo.fails("", &["check"], "apps/web/Spinfile:1:1", &[web]);
    repo.fails(
        "apps/web",
        &["check"],
        "Spinfile:1:1",
        &["`../../Spinfile`"],
    );
    let words = ["`apps/web` is a member of another repository"];
    let main = ["run", "main.dzg"];
    repo.fails("apps/web/plugins/a", &main, "../../Spinfile:1:1", &words);
}

#[test]
fn member_of_two_roots() {
    let repo = Repo::new(
        "two_roots",
        &[
            ("Spinfile", "members \"vendor/x/apps/*\"\n"),
            ("vendor/x/Spinfile", "members \"apps/*\"\n"),
            ("vendor/x/apps/a/Spinfile", ""),
        ],
    );
    let words = ["`vendor/x/apps/a` is already a member of `vendor/x`"];
    repo.fails("", &["check"], "Spinfile:1:9", &words);
    repo.check("vendor/x/apps/a", &["check"], "");
}

#[test]
fn error_in_the_root() {
    let repo = Repo::new("error_in_the_root", &[]);
    for (text, place) in [
        ("dzyga \"0.2\"\nmembers \"apps/*\"\n", "../../Spinfile:1:7"),
        ("members 1\n", "../../Spinfile:1:9"),
    ] {
        repo.save("Spinfile", text);
        for args in [&["run", "main.dzg"][..], &["check"], &["test"], &["fmt"]] {
            repo.fails("apps/web", args, place, &[]);
        }
    }
}

// What the root says for everybody

#[test]
fn environments() {
    let config = "module Billing\n  config Rates\n    size : Int = 1\n    on :staging\n      size = \
                  2\n    end\n  end\n  def bill : String\n    \"#{Rates.size}\"\n  end\nend\n";
    let main = "config App\n  size : Int = 1\n  on :staging\n    size = 3\n  end\nend\nputs \
                \"#{App.size} #{Billing.bill}\"\n";
    let root = "members \"apps/*\"\nenvironments :development, :test, :production, :staging\n";
    let repo = Repo::new(
        "environments",
        &[
            ("Spinfile", root),
            ("apps/billing/billing.dzg", config),
            ("apps/web/main.dzg", main),
        ],
    );
    let mut command = repo.command("apps/web", &["run", "main.dzg"]);
    command.env("DZYGA_ENV", "staging");
    assert_eq!(done(&mut command, ""), ("3 2\n".into(), String::new(), 0));
    repo.check("", &["check"], "");

    // Another repository takes the member and does not know about `staging` itself.
    let other = Repo::empty("environments_other");
    other.save(
        "Spinfile",
        "spin \"billing\", path: \"../members_environments/apps/billing\"\n",
    );
    other.save("main.dzg", "puts Billing.bill\n");
    other.check("", &["run", "main.dzg"], "1\n");
}

#[test]
fn commands_only_for_the_root() {
    let repo = Repo::new("only_root", &[("libs/http/Spinfile", "")]);
    for (text, command) in [
        (
            "environments :development, :test, :production",
            "environments",
        ),
        ("allow_dynamic false", "allow_dynamic"),
        (
            "spin \"http\", path: \"../../libs/http\", force: true",
            "force: true",
        ),
    ] {
        repo.save("apps/billing/Spinfile", text);
        let word = format!("`{command}` is for the whole repository");
        let (_, errors, code) = repo.run("apps/billing", &["check"]);
        assert_eq!(code, 1);
        let first = errors.lines().next().unwrap();
        assert!(first.starts_with("Spinfile:1:1: "), "{errors}");
        assert!(first.contains(&word), "{errors}");
        assert!(first.contains("`../../Spinfile`"), "{errors}");
        // The neighbor that needs it has the same error.
        let (_, errors, _) = repo.run("apps/web", &["run", "main.dzg"]);
        assert!(errors.starts_with("../billing/Spinfile:1:1: "), "{errors}");
        assert!(errors.contains(&word), "{errors}");
    }
}

const MOCKS: [(&str, &str); 2] = [
    ("libs/mocks/Spinfile", ""),
    (
        "libs/mocks/mocks.dzg",
        "# dynamic\nmodule Mocks\n  def five : Int\n    5\n  end\nend\n",
    ),
];

#[test]
fn dynamic_spins_of_members() {
    let repo = Repo::new("dynamic", &MOCKS);
    repo.save(
        "apps/web/Spinfile",
        "spin \"mocks\", path: \"../../libs/mocks\"\n",
    );
    repo.save("apps/web/main.dzg", "x = Mocks.five rescue 0\nputs x\n");
    let root = |except: &str| {
        let text = format!("members \"apps/*\"\nallow_dynamic false{except}\n");
        repo.save("Spinfile", &text);
    };
    root("");
    let main = ["run", "main.dzg"];
    let words = ["except: [\"mocks\"]"];
    let place = "libs/mocks/mocks.dzg:1:1";
    repo.fails("apps/web", &main, &format!("../../{place}"), &words);
    repo.fails("", &["install"], place, &words);
    repo.fails("", &["check"], place, &words);
    // The others do not have it.
    repo.check("apps/cli", &main, "cli bill\n");
    root(", except: [\"mocks\"]");
    repo.check("apps/web", &main, "5\n");
    repo.check("apps/cli", &main, "cli bill\n");
    repo.check("", &["check"], "");
    repo.check("", &["install"], "all spins are installed\n");
    root(", except: [\"mocks\", \"mock\"]");
    let words = ["the program has no spin `mock`"];
    for args in [["check"], ["test"], ["install"]] {
        repo.fails("", &args, "Spinfile:2:40", &words);
    }
}

#[test]
fn spin_for_everybody() {
    let http =
        |word: &str| format!("module Http\n  def word : String\n    \"{word}\"\n  end\nend\n");
    let repo = Repo::new(
        "forced",
        &[
            (
                "Spinfile",
                "members \"apps/*\"\nspin \"http\", path: \"libs/http\", force: true\n",
            ),
            ("libs/http/Spinfile", ""),
            ("libs/http/http.dzg", &http("ours")),
            ("libs/other/Spinfile", ""),
            ("libs/other/http.dzg", &http("other")),
            (
                "apps/web/Spinfile",
                "spin \"http\", path: \"../../libs/other\"\n",
            ),
            ("apps/web/main.dzg", "puts Http.word\n"),
        ],
    );
    repo.check("apps/web", &["run", "main.dzg"], "ours\n");
    repo.check("", &["check"], "");
}

#[test]
fn style() {
    let code = "if true\n puts 1\n\n\n\n puts 2\nend\n";
    let repo = Repo::new(
        "style",
        &[
            (
                "Spinfile",
                "members \"apps/*\"\nformat do\n  indent 4\nend\n",
            ),
            ("apps/web/a.dzg", code),
            ("apps/cli/Spinfile", "format do\n  max_blank_lines 2\nend\n"),
            ("apps/cli/main.dzg", code),
        ],
    );
    repo.check("apps/web", &["fmt"], "a.dzg\n");
    let expected = "if true\n    puts 1\n\n    puts 2\nend\n";
    assert_eq!(repo.read("apps/web/a.dzg"), expected);
    repo.check("", &["fmt", "apps/cli/main.dzg"], "apps/cli/main.dzg\n");
    let expected = "if true\n  puts 1\n\n\n  puts 2\nend\n";
    assert_eq!(repo.read("apps/cli/main.dzg"), expected);
}

#[test]
fn spin_of_the_root() {
    let http = "module Http\n  def get : Int\n    1\n  end\nend\n";
    let repo = Repo::new(
        "spin_of_the_root",
        &[
            (
                "Spinfile",
                "members \"apps/*\"\nspin \"http\", path: \"libs/http\"\n",
            ),
            ("libs/http/Spinfile", ""),
            ("libs/http/http.dzg", http),
            ("main.dzg", "puts Http.get\n"),
            ("apps/web/main.dzg", "puts Http.get\n"),
        ],
    );
    repo.check("", &["run", "main.dzg"], "1\n");
    let main = ["run", "main.dzg"];
    repo.fails("apps/web", &main, "main.dzg:1:6", &["`Http`"]);
    // Now the program has it through `billing`.
    repo.save(
        "apps/billing/Spinfile",
        "spin \"http\", path: \"../../libs/http\"\n",
    );
    let words = ["spin \"http\""];
    repo.fails("apps/web", &main, "main.dzg:1:6", &words);
}

// One spin for the repository

#[test]
fn one_name_for_two_folders() {
    let http = "module Http\nend\n";
    let repo = Repo::new(
        "two_folders",
        &[
            ("libs/http/Spinfile", ""),
            ("libs/http/a.dzg", http),
            ("libs/web/http/Spinfile", ""),
            ("libs/web/http/a.dzg", http),
            (
                "apps/cli/Spinfile",
                "spin \"http\", path: \"../../libs/http\"\n",
            ),
            ("apps/cli/main.dzg", ""),
            (
                "apps/web/Spinfile",
                "spin \"http\", path: \"../../libs/web/http\"\n",
            ),
            ("apps/web/main.dzg", ""),
        ],
    );
    let words = [
        "only one spin `http`",
        "`libs/http` from apps/cli/Spinfile:1",
        "`libs/web/http`",
    ];
    for args in [["check"], ["test"], ["install"]] {
        repo.fails("", &args, "apps/web/Spinfile:1:6", &words);
    }
}

#[test]
fn folders_with_the_same_name() {
    let repo = Repo::new(
        "same_name",
        &[
            ("Spinfile", "members \"apps/*\", \"tools/*\"\n"),
            ("tools/web/Spinfile", ""),
            ("tools/web/main.dzg", "puts 5\n"),
        ],
    );
    repo.check("tools/web", &["run", "main.dzg"], "5\n");
    repo.check("apps/web", &["run", "main.dzg"], "web bill\n");
    for args in [["check"], ["fmt"]] {
        repo.check("", &args, "");
    }
    repo.check("", &["install"], "all spins are installed\n");
}

// A member is a program

#[test]
fn two_programs_from_every_folder() {
    let repo = Repo::new("two_programs", &[]);
    repo.check("", &["run", "apps/web/main.dzg"], "web bill\n");
    repo.check("apps/web", &["run", "main.dzg"], "web bill\n");
    repo.check("apps/cli", &["run", "../web/main.dzg"], "web bill\n");
    repo.check("apps/web", &["run", "../cli/main.dzg"], "cli bill\n");
}

/// `clang` builds what the native code can do already.
#[cfg(target_os = "macos")]
#[test]
fn two_programs_are_built() {
    let repo = Repo::new(
        "build",
        &[
            (
                "apps/billing/billing.dzg",
                "module Billing\n  def bill(x : Int) : Int\n    x * 2\n  end\nend\n",
            ),
            ("apps/web/main.dzg", "puts Billing.bill(5)\n"),
            ("apps/cli/main.dzg", "puts Billing.bill(7)\n"),
        ],
    );
    for (app, expected) in [("web", "10\n"), ("cli", "14\n")] {
        let main = format!("apps/{app}/main.dzg");
        let (_, errors, code) = repo.run("", &["build", "-o", app, &main]);
        assert_eq!((&*errors, code), ("", 0));
        let built = done(&mut Command::new(repo.0.join(app)), "");
        assert_eq!(built, (expected.into(), String::new(), 0));
    }
}

#[test]
fn neighbor_without_spin() {
    let repo = Repo::new("without_spin", &[("apps/web/Spinfile", "")]);
    let main = ["run", "main.dzg"];
    repo.fails("apps/web", &main, "main.dzg:1:13", &["`Billing`"]);
}

#[test]
fn circle_of_members() {
    let repo = Repo::new(
        "circle",
        &[("apps/billing/Spinfile", "spin \"web\", path: \"../web\"\n")],
    );
    let word = "spins need each other in a circle";
    for (folder, args) in [
        ("", &["check"][..]),
        ("", &["test"]),
        ("", &["install"]),
        ("apps/web", &["run", "main.dzg"]),
        ("apps/billing", &["check"]),
    ] {
        let (out, errors, code) = repo.run(folder, args);
        assert_eq!((&*out, code), ("", 1), "{args:?}");
        assert!(errors.contains(word), "{errors}");
    }
}

#[test]
fn commands_in_the_folder_of_a_member() {
    let ugly = "puts   1\n";
    let billing = "module Billing\n  # Makes a bill.\n  def bill : String\n    \"bill\"\n  end\nend\n\n\
                   config Rates\n  size : Int = 1\nend\n\ntest \"billing\" do\n  assert 1 == 1\nend\n";
    let repo = Repo::new(
        "in_a_member",
        &[
            ("apps/billing/billing.dzg", billing),
            ("apps/billing/demo.dzg", ugly),
            ("apps/cli/bad.dzg", "def bad : Int\n  \"text\"\nend\n"),
            ("apps/cli/ugly.dzg", ugly),
            ("ugly.dzg", ugly),
        ],
    );
    let here = "apps/billing";
    let expected = "billing.dzg\n  ✓ billing\n\nTests: 1, all passed\n";
    repo.check(here, &["test"], expected);
    repo.check(here, &["check"], "");
    repo.check(here, &["fmt"], "demo.dzg\n");
    let (out, _, code) = repo.run(here, &["config"]);
    assert!(out.contains("Rates.size = 1") && code == 0, "{out}");
    let (out, _, code) = repo.run(here, &["doc", "Billing.bill"]);
    assert!(out.contains("Makes a bill.") && code == 0, "{out}");
    let (out, errors, code) = done(&mut repo.command(here, &["console"]), "Billing.bill\n");
    assert!(out.contains("\"bill\"") && code == 0, "{out}{errors}");
}

// Commands in the root

#[test]
fn tests_of_everybody() {
    let repo = Repo::new("tests", &[("a.dzg", TEST), ("apps/web/tests/a.dzg", TEST)]);
    let expected = "a.dzg\n  ✓ one\napps/billing/billing.dzg\n  ✓ billing\napps/web/tests/a.dzg\n  ✓ \
                    one\n\nTests: 3, all passed\n";
    repo.check("", &["test"], expected);
    let folder = repo.0.join("apps");
    let expected = expected
        .replace("apps/", "")
        .replace("a.dzg\n  ✓ one\nb", "../a.dzg\n  ✓ one\nb");
    let out = done(repo.command("", &["test"]).current_dir(folder), "");
    assert_eq!(out, (expected, String::new(), 0));
}

#[test]
fn failed_test_of_one() {
    let bad = "test \"bad\" do\n  assert 1 == 2\nend\n";
    let repo = Repo::new(
        "failed",
        &[
            ("apps/billing/tests.dzg", bad),
            ("apps/web/tests.dzg", &format!("{TEST}{bad}")),
        ],
    );
    let (out, errors, code) = repo.run("", &["test"]);
    assert_eq!((&*errors, code), ("", 1));
    for part in [
        "apps/web/tests.dzg\n  ✓ one\n  ✗ bad\n",
        "\n1. bad (apps/billing/tests.dzg:1)\n",
        "\n2. bad (apps/web/tests.dzg:4)\n",
        "\nTests: 4, failed: 2\n",
    ] {
        assert!(out.contains(part), "no {part:?} in {out}");
    }
}

#[test]
fn error_in_one() {
    let repo = Repo::new(
        "error_in_one",
        &[
            (
                "apps/billing/billing.dzg",
                "module Billing\n  def bill : String\n    5\n  end\nend\n",
            ),
            ("apps/cli/tests.dzg", TEST),
        ],
    );
    for args in [["check"], ["test"]] {
        repo.fails("", &args, "apps/billing/billing.dzg:3:5", &[]);
    }
    // The errors of others are shown too.
    repo.save("apps/cli/tests.dzg", "x : Int = 1.5\n");
    let (_, errors, _) = repo.run("", &["test"]);
    assert!(errors.contains("apps/cli/tests.dzg:1:11: "), "{errors}");
    assert!(
        errors.contains("apps/billing/billing.dzg:3:5: "),
        "{errors}"
    );
}

#[test]
fn check_in_the_root() {
    let repo = Repo::new(
        "check",
        &[
            ("apps/billing/billing.spinspec", "name \"billing\"\n"),
            ("apps/web/main.dzg", "puts \"5\".to_i!\n"),
        ],
    );
    let (out, errors, code) = repo.run("", &["check"]);
    assert_eq!((&*out, code), ("apps/web/main.dzg:1:10: to_i!\n", 1));
    assert!(
        errors.contains("apps/billing/billing.spinspec:"),
        "{errors}"
    );
    let (out, errors, code) = repo.run("", &["check", "--docs"]);
    assert_eq!((&*errors, code), ("", 1));
    assert!(out.contains("apps/billing/billing.dzg:"), "{out}");
}

#[test]
fn tag_of_one() {
    let repo = Repo::new(
        "tag",
        &[(
            "apps/web/tests.dzg",
            "test \"tagged\", tags: [:db] do\n  assert 1 == 1\nend\n",
        )],
    );
    let expected = "apps/web/tests.dzg\n  ✓ tagged\n\nTests: 1, all passed\n";
    repo.check("", &["test", "--tag", "db"], expected);
    let (out, errors, code) = repo.run("", &["test", "--tag", "dbb"]);
    assert_eq!((&*out, code), ("", 1));
    assert!(
        errors.contains("no test has the tag `dbb`, there are `db`"),
        "{errors}"
    );
}

#[test]
fn format_of_everybody() {
    let ugly = "puts   1\n";
    let files = [
        ("Spinfile", "members   \"apps/*\"\n"),
        ("a.dzg", ugly),
        ("apps/web/a.dzg", ugly),
        ("demo/Spinfile", ""),
        ("demo/a.dzg", ugly),
    ];
    let repo = Repo::new("format", &files);
    let expected = "Spinfile\na.dzg\napps/web/a.dzg\n";
    let (out, errors, code) = repo.run("", &["fmt", "--check"]);
    assert_eq!((&*out, &*errors, code), (expected, "", 1));
    for args in [&["fmt"][..], &["fmt", "."]] {
        for (name, text) in files {
            repo.save(name, text);
        }
        repo.check("", args, expected);
        assert_eq!(repo.read("Spinfile"), "members \"apps/*\"\n");
        assert_eq!(repo.read("apps/web/a.dzg"), "puts 1\n");
        assert_eq!(repo.read("demo/a.dzg"), ugly);
    }
}

#[test]
fn settings_and_console_of_the_root() {
    let repo = Repo::new(
        "root_alone",
        &[
            (
                "a.dzg",
                "config App\n  size : Int = 1\nend\ndef here : Int\n  5\nend\n",
            ),
            ("apps/web/config.dzg", "config Web\n  port : Int = 1\nend\n"),
        ],
    );
    let (out, errors, code) = repo.run("", &["config"]);
    assert_eq!((&*errors, code), ("", 0));
    assert!(out.contains("App.size") && !out.contains("Web"), "{out}");
    let (out, errors, _) = done(&mut repo.command("", &["console"]), "here\nBilling.bill\n");
    assert!(out.contains('5'), "{out}{errors}");
    assert!(errors.contains("`Billing`"), "{out}{errors}");
}

/// `other.dzg` belongs to `apps/web`, so it is in the way only there.
#[test]
fn check_of_one_file_is_as_strict_as_run() {
    let more = [
        ("apps/web/other.dzg", "puts 5\n"),
        ("apps/web/lib.dzg", TEST),
    ];
    let repo = Repo::new("two_mains", &more);
    for folder in ["", "apps/web"] {
        let file = if folder.is_empty() {
            "apps/web/main.dzg"
        } else {
            "main.dzg"
        };
        let checked = repo.run(folder, &["check", file]);
        assert_eq!(checked, repo.run(folder, &["run", file]));
        assert_eq!((&*checked.0, checked.2), ("", 1), "{}", checked.1);
        assert!(checked.1.contains("other.dzg:1:1: "), "{}", checked.1);
    }
    repo.check("", &["check", "apps/web/lib.dzg"], "");
    repo.check("", &["check", "apps/cli/main.dzg"], "");
    repo.check("", &["check"], "");
}
