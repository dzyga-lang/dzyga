//! Spins from git: `dzyga install`, `dzyga add`, `Spinfile.lock` and the cache. The `git-spins` and
//! `spinspec` specs. Repositories are made in a temporary folder, nothing uses the network and the
//! `git` settings of the person who runs the tests.
#![cfg(unix)]

mod common;

use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use common::{LIMIT, Running, save_project};

/// A machine with repositories, a project in `app` and an own cache.
struct World {
    folder: PathBuf,
}

impl World {
    fn new(name: &str) -> Self {
        let folder = save_project(&format!("git_spins_{name}"), &[("home/.gitconfig", b"")]);
        Self {
            folder: fs::canonicalize(folder).unwrap(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    fn save(&self, name: &str, text: &str) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn script(&self, name: &str, text: &str) {
        self.save(name, &format!("#!/bin/sh\n{text}\n"));
        let rights = fs::Permissions::from_mode(0o755);
        fs::set_permissions(self.path(name), rights).unwrap();
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap()
    }

    /// Settings that are the same everywhere.
    fn set(&self, command: &mut Command) {
        // The tests can be started from a hook of another repository.
        for name in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_OBJECT_DIRECTORY",
        ] {
            command.env_remove(name);
        }
        command
            .env_remove("DZYGA_ENV")
            .env_remove("GIT_SSH")
            .env_remove("GIT_SSH_COMMAND")
            .env("HOME", self.path("home"))
            .env("DZYGA_CACHE", self.path("cache"))
            .env("GIT_CONFIG_GLOBAL", self.path("home/.gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1");
    }

    /// Runs `git` in this folder. The answer is without the last line end.
    #[track_caller]
    fn git_with(&self, folder: &str, args: &[&str], input: &str) -> String {
        let mut command = Command::new("git");
        self.set(&mut command);
        for who in ["AUTHOR", "COMMITTER"] {
            command.env(format!("GIT_{who}_NAME"), "Anna");
            command.env(format!("GIT_{who}_EMAIL"), "anna@example.com");
        }
        command.env("GIT_CONFIG_GLOBAL", "/dev/null");
        let mut process = command
            .args(args)
            .current_dir(self.path(folder))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut to = process.stdin.take().unwrap();
        to.write_all(input.as_bytes()).unwrap();
        drop(to);
        let out = process.wait_with_output().unwrap();
        let errors = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {errors}");
        String::from_utf8(out.stdout)
            .unwrap()
            .trim_end()
            .to_string()
    }

    #[track_caller]
    fn git(&self, folder: &str, args: &[&str]) -> String {
        self.git_with(folder, args, "")
    }

    /// Commits these files over the previous ones, without a tag. `Spinfile` and the description
    /// appear by themselves.
    fn commit(&self, name: &str, version: &str, files: &[(&str, &str)]) {
        let repo = self.path(name);
        if !repo.exists() {
            fs::create_dir(&repo).unwrap();
            self.git(name, &["init", "--quiet"]);
        }
        let module = dzyga_syntax::module_of(name);
        let code =
            format!("module {module}\n  def version : String\n    \"{version}\"\n  end\nend\n");
        self.save(&format!("{name}/{name}.dzg"), &code);
        self.save(&format!("{name}/Spinfile"), "dzyga \"0.1\"\n");
        self.save(&format!("{name}/{name}.spinspec"), &spec(name, version));
        for (file, text) in files {
            self.save(&format!("{name}/{file}"), text);
        }
        self.git(name, &["add", "--all"]);
        self.git(name, &["commit", "--quiet", "--allow-empty", "-m", version]);
    }

    /// A version of a spin.
    fn release(&self, name: &str, version: &str, files: &[(&str, &str)]) {
        self.commit(name, version, files);
        self.git(name, &["tag", &format!("v{version}")]);
    }

    /// A version that needs other spins. Its function `all` gives their versions too.
    fn release_with(&self, name: &str, version: &str, needs: &[(&str, &str)]) {
        let module = dzyga_syntax::module_of(name);
        let own: String = needs
            .iter()
            .map(|(name, _)| format!(" #{{{}.version}}", dzyga_syntax::module_of(name)))
            .collect();
        let code = format!(
            "module {module}\n  def version : String\n    \"{version}\"\n  end\n  def all : String\n    \
             \"{version}{own}\"\n  end\nend\n"
        );
        let spins: String = needs
            .iter()
            .map(|(name, asks)| self.spin(name, asks))
            .collect();
        let files = [(&*format!("{name}.dzg"), &*code), ("Spinfile", &*spins)];
        self.release(name, version, &files);
    }

    fn address(&self, name: &str) -> String {
        format!("file://{}", self.path(name).display())
    }

    /// The command for a repository of this world. No version for an empty text.
    fn spin(&self, name: &str, version: &str) -> String {
        let address = self.address(name);
        if version.is_empty() {
            return format!("spin \"{name}\", git: \"{address}\"\n");
        }
        format!("spin \"{name}\", \"{version}\", git: \"{address}\"\n")
    }

    /// The project that needs these spins and prints the version of the first.
    fn app(&self, spins: &[(&str, &str)]) {
        let commands: String = spins
            .iter()
            .map(|(name, asks)| self.spin(name, asks))
            .collect();
        self.save("app/Spinfile", &commands);
        let first = dzyga_syntax::module_of(spins[0].0);
        self.save("app/main.dzg", &format!("puts {first}.version\n"));
    }

    fn dzyga(&self, folder: &str, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
        self.set(&mut command);
        command.args(args).current_dir(self.path(folder));
        command.stdin(Stdio::null());
        command
    }

    fn run(&self, folder: &str, args: &[&str]) -> (String, String, i32) {
        done(&mut self.dzyga(folder, args))
    }

    /// No errors, code 0.
    #[track_caller]
    fn check(&self, args: &[&str], expected: &str) {
        let done = self.run("app", args);
        assert_eq!(done, (expected.into(), String::new(), 0), "{args:?}");
    }

    #[track_caller]
    fn install(&self, expected: &str) {
        self.check(&["install"], expected);
    }

    /// The program prints this version of the first spin.
    #[track_caller]
    fn runs(&self, expected: &str) {
        self.check(&["run", "main.dzg"], &format!("{expected}\n"));
    }

    /// The command fails with all these words, and the files of the project stay the same.
    #[track_caller]
    fn fails(&self, args: &[&str], words: &[&str]) -> String {
        let files =
            || ["app/Spinfile", "app/Spinfile.lock"].map(|name| fs::read(self.path(name)).ok());
        let before = files();
        let (out, errors, code) = self.run("app", args);
        assert_eq!((&*out, code), ("", 1), "{args:?}: {errors}");
        for word in words {
            assert!(errors.contains(word), "no {word:?} in {errors}");
        }
        assert!(before == files(), "{args:?} has changed the project");
        errors
    }

    fn lock(&self) -> String {
        self.read("app/Spinfile.lock")
    }

    fn clear_cache(&self) {
        fs::remove_dir_all(self.path("cache")).unwrap();
    }

    /// Names in the folder with spins.
    fn cached(&self) -> Vec<String> {
        let entries = fs::read_dir(self.path("cache/spins")).into_iter().flatten();
        let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        let mut names: Vec<String> = names.collect();
        names.sort();
        names
    }

    /// The folder of the only downloaded spin.
    #[track_caller]
    fn only(&self) -> PathBuf {
        let names = self.cached();
        assert_eq!(names.len(), 1, "{names:?}");
        self.path("cache/spins").join(&names[0])
    }
}

fn done(command: &mut Command) -> (String, String, i32) {
    let out = command.output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    let code = out.status.code().unwrap();
    (text(out.stdout), text(out.stderr), code)
}

fn spec(name: &str, version: &str) -> String {
    format!("name \"{name}\"\nversion \"{version}\"\ndzyga \"0.1\"\nlicense \"MIT\"\n")
}

// Versions from tags

#[test]
fn newest_version() {
    let world = World::new("newest");
    for version in ["1.2.0", "1.10.0", "2.0.0-beta"] {
        world.release("http", version, &[]);
    }
    world.git("http", &["tag", "release-9"]);
    world.git("http", &["tag", "1.99.0"]);
    world.git("http", &["branch", "v3.0.0"]);
    world.app(&[("http", "")]);
    world.install("http 1.10.0\n");
    world.runs("1.10.0");
}

#[test]
fn tag_with_annotation() {
    let world = World::new("annotation");
    world.commit("http", "1.2.0", &[]);
    world.git("http", &["tag", "-a", "v1.2.0", "-m", "first"]);
    let commit = world.git("http", &["rev-parse", "HEAD"]);
    let tag = world.git("http", &["rev-parse", "v1.2.0"]);
    assert_ne!(commit, tag);
    world.app(&[("http", "1.2.0")]);
    world.install("http 1.2.0\n");
    world.runs("1.2.0");
    assert!(world.lock().contains(&commit), "{}", world.lock());
    assert!(!world.lock().contains(&tag));
}

#[test]
fn no_such_version() {
    let world = World::new("no_such");
    world.release("http", "1.2.0", &[]);
    world.release("http", "1.3.0", &[]);
    world.app(&[("http", "~> 2.0")]);
    let words = ["the project asks for `http` `~> 2.0`", "1.3.0, 1.2.0"];
    world.fails(&["install"], &words);
}

#[test]
fn only_versions_before_release() {
    let world = World::new("only_pre");
    world.release("http", "1.0.0-beta", &[]);
    world.app(&[("http", "")]);
    world.fails(&["install"], &["ask for it", "\"1.0.0-beta\""]);
    world.app(&[("http", "1.0.0-beta")]);
    world.install("http 1.0.0-beta\n");
    world.runs("1.0.0-beta");
}

#[test]
fn no_tags() {
    let world = World::new("no_tags");
    world.commit("http", "1.2.0", &[]);
    world.app(&[("http", "")]);
    world.fails(&["install"], &["has no versions", "`v1.2.0`"]);
    fs::create_dir(world.path("empty")).unwrap();
    world.git("empty", &["init", "--quiet"]);
    world.app(&[("empty", "")]);
    world.fails(&["install"], &["has no versions", "`v1.2.0`"]);
}

// One version for everybody

#[test]
fn version_that_suits_everybody() {
    let world = World::new("suits");
    for version in ["1.2.0", "1.3.0", "2.0.0"] {
        world.release("http", version, &[]);
    }
    world.release_with("billing", "1.0.0", &[("http", "~> 1.2")]);
    world.release_with("mailer", "1.0.0", &[("http", "< 1.3")]);
    world.app(&[("billing", ""), ("mailer", "")]);
    world.save("app/main.dzg", "puts Billing.all, Mailer.all\n");
    world.install("billing 1.0.0\nhttp 1.2.0\nmailer 1.0.0\n");
    world.runs("1.0.0 1.2.0\n1.0.0 1.2.0");
}

#[test]
fn older_version_that_suits() {
    let world = World::new("older");
    for version in ["1.0.0", "1.1.0", "2.0.0"] {
        world.release("http", version, &[]);
    }
    world.release_with("billing", "1.0.0", &[("http", "~> 1.0")]);
    world.release_with("billing", "2.0.0", &[("http", "~> 2.0")]);
    // It has nothing to do with the conflict and stays the newest.
    world.release("money", "1.0.0", &[]);
    world.release("money", "1.1.0", &[]);
    let http = ("http", "~> 1.0");
    for spins in [
        [("billing", ""), ("money", ""), http],
        [http, ("money", ""), ("billing", "")],
    ] {
        world.app(&spins);
        world.install("billing 1.0.0\nhttp 1.1.0\nmoney 1.1.0\n");
        fs::remove_file(world.path("app/Spinfile.lock")).unwrap();
    }
}

#[test]
fn no_version_for_everybody() {
    let world = World::new("nobody");
    world.release("http", "1.2.0", &[]);
    world.release("http", "2.0.0", &[]);
    world.release_with("billing", "1.0.0", &[("http", "~> 1.2")]);
    world.release_with("billing", "1.1.0", &[("http", "~> 2.0")]);
    world.release_with("mailer", "1.0.0", &[("http", "~> 2.0")]);
    world.app(&[("billing", "1.0.0")]);
    world.install("billing 1.0.0\nhttp 1.2.0\n");
    world.app(&[("billing", "1.0.0"), ("mailer", "")]);
    let errors = world.fails(&["install"], &[]);
    let address = world.address("http");
    let expected = format!(
        "dzyga: no version of `http` suits everybody:\n  `billing` 1.0.0 asks for `~> 1.2`\n  \
         `mailer` 1.0.0 asks for `~> 2.0`\nversions of `http`: 2.0.0, 1.2.0\n\
         `billing` 1.1.0 is out, it asks for `~> 2.0`\n\
         the project can choose for everybody in its `Spinfile`: \
         `spin \"http\", \"2.0.0\", git: \"{address}\", force: true`\n"
    );
    assert_eq!(errors, expected);

    // The advice works.
    let line = format!("spin \"http\", \"2.0.0\", git: \"{address}\", force: true\n");
    let spins = world.read("app/Spinfile") + &line;
    world.save("app/Spinfile", &spins);
    world.save("app/main.dzg", "puts Billing.all, Mailer.all\n");
    world.install("http 1.2.0 → 2.0.0\nmailer 1.0.0\n");
    world.runs("1.0.0 2.0.0\n1.0.0 2.0.0");
}

#[test]
fn two_addresses() {
    let world = World::new("addresses");
    world.release("http", "1.0.0", &[]);
    world.git(".", &["clone", "--quiet", "http", "fork"]);
    world.release_with("billing", "1.0.0", &[("http", "")]);
    let (own, fork) = (world.address("http"), world.address("fork"));
    let spins = world.spin("billing", "") + &format!("spin \"http\", git: \"{fork}\"\n");
    world.save("app/Spinfile", &spins);
    world.save("app/main.dzg", "puts Billing.all\n");
    let words = [
        &*own,
        &*fork,
        "different places",
        "force: true",
        "`billing` 1.0.0",
    ];
    world.fails(&["install"], &words);
    // These are ways to write one address.
    let spins = world.spin("billing", "") + &format!("spin \"http\", git: \"{own}/\"\n");
    world.save("app/Spinfile", &spins);
    world.install("billing 1.0.0\nhttp 1.0.0\n");
    world.runs("1.0.0 1.0.0");
}

const LOCAL: [(&str, &str); 2] = [
    ("local/Spinfile", ""),
    (
        "local/http.dzg",
        "module Http\n  def version : String\n    \"local\"\n  end\nend\n",
    ),
];

#[test]
fn folder_and_git_for_one_spin() {
    let world = World::new("folder_and_git");
    world.release("http", "1.0.0", &[]);
    world.release_with("billing", "1.0.0", &[("http", "")]);
    LOCAL.iter().for_each(|(name, text)| world.save(name, text));
    let local = "spin \"http\", path: \"../local\"";
    for spins in [
        world.spin("billing", "") + local,
        format!("{local}\n{}", world.spin("billing", "")),
    ] {
        world.save("app/Spinfile", &spins);
        world.save("app/main.dzg", "puts Billing.all\n");
        let words = ["folder `../local`", &world.address("http"), "force: true"];
        world.fails(&["install"], &words);
    }
    let spins = world.spin("billing", "") + local + ", force: true\n";
    world.save("app/Spinfile", &spins);
    world.install("billing 1.0.0\n");
    world.runs("1.0.0 local");
}

#[test]
fn force_in_a_spin() {
    let world = World::new("force_in_spin");
    world.release("http", "1.0.0", &[]);
    world.release("http", "2.0.0", &[]);
    let forced = world.spin("http", "1.0.0").replace('\n', ", force: true\n");
    world.release("billing", "1.0.0", &[("Spinfile", &forced)]);
    world.app(&[("billing", ""), ("http", "2.0.0")]);
    world.fails(&["install"], &["no version of `http` suits everybody"]);
}

#[test]
fn broken_version() {
    let world = World::new("broken");
    world.release("http", "1.2.0", &[]);
    world.release("http", "1.3.0", &[("Spinfile", "dzyga \"0.2\"\n")]);
    world.app(&[("http", "~> 1.2")]);
    let (out, errors, code) = world.run("app", &["install"]);
    assert_eq!((&*out, code), ("http 1.2.0\n", 0), "{errors}");
    assert!(
        errors.contains("skipped `http` 1.3.0: Spinfile:1:7: "),
        "{errors}"
    );
    assert!(errors.contains("only understands 0.1"), "{errors}");
}

#[test]
fn folder_inside_of_a_spin() {
    let world = World::new("inside");
    world.release("log2", "1.0.0", &[]);
    let money = "module Money\n  def version : String\n    \"inner #{Log2.version}\"\n  end\nend\n";
    let billing = "module Billing\n  def version : String\n    Money.version\n  end\nend\n";
    let log = world.spin("log2", "");
    let files = [
        ("Spinfile", "spin \"money\", path: \"libs/money\"\n"),
        ("billing.dzg", billing),
        ("libs/money/Spinfile", &log),
        ("libs/money/money.dzg", money),
    ];
    world.release("billing", "1.0.0", &files);
    world.app(&[("billing", "")]);
    world.install("billing 1.0.0\nlog2 1.0.0\n");
    world.runs("inner 1.0.0");
}

// `Spinfile.lock`

#[test]
fn another_machine() {
    let world = World::new("machine");
    world.release("http", "1.4.0", &[("data/a.txt", "one\r\ntwo\n")]);
    world.app(&[("http", "~> 1.2")]);
    world.install("http 1.4.0\n");
    let lock = world.lock();
    let commit = world.git("http", &["rev-parse", "v1.4.0"]);
    let expected = format!(
        "# Written by `dzyga install`. Keep it in git and do not edit it.\nformat 1\n\nspin http\n  \
         version 1.4.0\n  git {}\n  commit {commit}\n",
        world.address("http")
    );
    assert_eq!(lock, expected);
    let files = |folder: &Path| {
        let names = ["http.dzg", "Spinfile", "http.spinspec", "data/a.txt"];
        names.map(|name| fs::read(folder.join(name)).unwrap())
    };
    let (first, texts) = (world.only(), files(&world.only()));

    world.release("http", "1.5.0", &[]);
    world.clear_cache();
    world.install("all spins are installed\n");
    assert_eq!(world.lock(), lock);
    assert_eq!((world.only(), files(&world.only())), (first, texts));
    world.runs("1.4.0");
}

#[test]
fn moved_tag() {
    let world = World::new("moved");
    world.release("http", "1.2.0", &[]);
    world.app(&[("http", "~> 1.2")]);
    world.install("http 1.2.0\n");
    let old = world.git("http", &["rev-parse", "HEAD"]);
    world.commit("http", "1.2.0", &[("evil.txt", "evil")]);
    world.git("http", &["tag", "--force", "v1.2.0"]);
    let new = world.git("http", &["rev-parse", "HEAD"]);
    // What is installed still works.
    world.install("all spins are installed\n");
    let words = ["`v1.2.0` of `http` was moved", &old, &new];
    world.fails(&["install", "--update"], &words);
    world.clear_cache();
    world.fails(&["install"], &words);
    assert_eq!(world.cached(), [""; 0]);
}

#[test]
fn removed_tag() {
    let world = World::new("removed_tag");
    world.release("http", "1.2.0", &[]);
    world.app(&[("http", "~> 1.2")]);
    world.install("http 1.2.0\n");
    world.git("http", &["tag", "--delete", "v1.2.0"]);
    world.clear_cache();
    let words = ["could not download `http`", "no tag `v1.2.0`"];
    world.fails(&["install"], &words);
}

#[test]
fn broken_lock_file() {
    let world = World::new("broken_lock");
    world.release("http", "1.2.0", &[]);
    world.app(&[("http", "~> 1.2")]);
    world.install("http 1.2.0\n");
    let good = world.lock();
    let commit = world.git("http", &["rev-parse", "HEAD"]);
    for (old, new, line) in [
        ("spin http", "<<<<<<< HEAD\nspin http", "line 4: "),
        (&*format!("  commit {commit}\n"), "", "line 4: "),
        (&*commit, "../../x", "line 7: "),
        ("format 1", "format 3", "line 2: "),
    ] {
        world.save("app/Spinfile.lock", &good.replace(old, new));
        let words = ["could not read `Spinfile.lock`", line];
        for args in [&["run", "main.dzg"][..], &["install"]] {
            let errors = world.fails(args, &words);
            assert_eq!(errors.lines().count(), 1, "{errors}");
        }
    }
}

#[test]
fn spin_is_removed() {
    let world = World::new("removed");
    world.release("http", "1.2.0", &[]);
    world.release("money", "1.0.0", &[]);
    world.app(&[("http", ""), ("money", "")]);
    world.install("http 1.2.0\nmoney 1.0.0\n");
    world.app(&[("money", "")]);
    world.install("http removed\n");
    assert!(!world.lock().contains("http 1"), "{}", world.lock());
    world.save("app/Spinfile", "");
    world.install("money removed\n");
    assert!(!world.path("app/Spinfile.lock").exists());
}

/// The lock file of a spin is only for work on the spin itself.
#[test]
fn lock_file_of_a_spin() {
    let world = World::new("lock_of_spin");
    world.release("http", "1.0.0", &[]);
    world.release("http", "1.1.0", &[]);
    world.release_with("billing", "1.0.0", &[("http", "")]);
    world.save("billing/Spinfile.lock", "format 1\n");
    world.git("billing", &["add", "--all"]);
    world.git("billing", &["commit", "--quiet", "-m", "lock"]);
    world.git("billing", &["tag", "--force", "v1.0.0"]);
    world.app(&[("billing", "")]);
    world.save("app/main.dzg", "puts Billing.all\n");
    world.install("billing 1.0.0\nhttp 1.1.0\n");
    world.runs("1.0.0 1.1.0");
}

// Commands without the network

#[test]
fn without_network() {
    let world = World::new("offline");
    world.release("http", "1.2.0", &[]);
    world.app(&[("http", "~> 1.2")]);
    world.save(
        "app/tests/a.dzg",
        "test \"a\" do\n  assert Http.version == \"1.2.0\"\nend\n",
    );
    world.install("http 1.2.0\n");
    fs::remove_dir_all(world.path("http")).unwrap();
    let mark = world.path("called");
    world.script("bin/git", &format!("touch '{}'", mark.display()));
    for args in [
        &["run", "main.dzg"][..],
        &["check"],
        &["test"],
        &["config"],
        &["expand", "main.dzg"],
        &["doc", "Http.version"],
        // Everything is in place already.
        &["install"],
    ] {
        let mut command = world.dzyga("app", args);
        let (_, errors, code) = done(command.env("PATH", world.path("bin")));
        assert_eq!((&*errors, code), ("", 0), "{args:?}");
    }
    assert!(!mark.exists());
}

#[test]
fn not_installed() {
    let world = World::new("not_installed");
    world.release("http", "1.2.0", &[]);
    world.app(&[("http", "~> 1.2")]);
    let words = [
        "Spinfile:1:6: ",
        "no `Spinfile.lock`",
        "run `dzyga install`",
    ];
    for args in [&["run", "main.dzg"][..], &["test"], &["check"]] {
        world.fails(args, &words);
    }
    world.install("http 1.2.0\n");
    world.clear_cache();
    let words = [
        "Spinfile:1:6: ",
        "`http` 1.2.0 is not downloaded",
        "run `dzyga install`",
    ];
    world.fails(&["run", "main.dzg"], &words);
    assert!(!world.path("cache").exists());
}

#[test]
fn changed_spinfile() {
    let world = World::new("changed");
    world.release("http", "1.2.0", &[]);
    world.release("money", "1.0.0", &[]);
    world.app(&[("http", "~> 1.2")]);
    world.install("http 1.2.0\n");
    let run = ["run", "main.dzg"];
    world.app(&[("http", "~> 2.0")]);
    let words = [
        "Spinfile:1:14: ",
        "has `http` 1.2.0",
        "`~> 2.0`",
        "run `dzyga install`",
    ];
    world.fails(&run, &words);
    let other = "spin \"http\", git: \"https://example.com/http\"";
    world.save("app/Spinfile", other);
    let address = world.address("http");
    world.fails(&run, &["Spinfile:1:19: ", &address, "run `dzyga install`"]);
    world.app(&[("http", "~> 1.2"), ("money", "")]);
    let words = ["Spinfile:2:6: ", "`money` is not in `Spinfile.lock`"];
    world.fails(&run, &words);
    // A command that agrees to the same version changes nothing.
    world.app(&[("http", ">= 1.0")]);
    world.runs("1.2.0");
}

#[test]
fn tests_of_the_spin_itself() {
    let world = World::new("own_tests");
    world.release("http", "1.0.0", &[]);
    world.release("http", "1.1.0", &[]);
    let test = "test \"a\" do\n  assert Billing.all == \"1.0.0 1.0.0\"\nend\n";
    world.release_with("billing", "1.0.0", &[("http", "1.0.0")]);
    world.save("billing/tests/a.dzg", test);
    let (out, errors, code) = world.run("billing", &["install"]);
    assert_eq!((&*out, &*errors, code), ("http 1.0.0\n", "", 0));
    let (out, errors, code) = world.run("billing", &["test"]);
    assert_eq!((&*errors, code), ("", 0), "{out}");
    assert!(out.contains("Tests: 1, all passed"), "{out}");
}

#[test]
fn install_while_watching() {
    let world = World::new("watch");
    world.release("http", "1.2.0", &[]);
    world.app(&[("http", "")]);
    let mut command = world.dzyga("app", &["run", "--watch", "main.dzg"]);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut watch = Running(command.spawn().unwrap());
    let (send, lines) = mpsc::channel();
    let out: [Box<dyn std::io::Read + Send>; 2] = [
        Box::new(watch.0.stdout.take().unwrap()),
        Box::new(watch.0.stderr.take().unwrap()),
    ];
    for from in out {
        let send = send.clone();
        thread::spawn(move || {
            for line in BufReader::new(from).lines().map_while(Result::ok) {
                let _ = send.send(line);
            }
        });
    }
    let until = |wanted: &str| {
        let mut seen = Vec::new();
        while !seen
            .last()
            .is_some_and(|line: &String| line.contains(wanted))
        {
            let line = lines.recv_timeout(LIMIT);
            seen.push(line.unwrap_or_else(|_| panic!("no {wanted:?} in {seen:#?}")));
        }
    };
    until("run `dzyga install`");
    until("waiting for changes");
    world.install("http 1.2.0\n");
    until("1.2.0");
}

// `dzyga install`

#[test]
fn nothing_extra_changes() {
    let world = World::new("extra");
    world.release("http", "1.4.0", &[]);
    world.release("money", "1.0.0", &[]);
    world.app(&[("http", "~> 1.2")]);
    world.install("http 1.4.0\n");
    world.runs("1.4.0");
    world.release("http", "1.5.0", &[]);
    world.release("money", "1.1.0", &[]);
    world.app(&[("http", "~> 1.2"), ("money", "1.0.0")]);
    world.install("money 1.0.0\n");
    world.runs("1.4.0");
    let time = |name| fs::metadata(world.path(name)).unwrap().modified().unwrap();
    let before = time("app/Spinfile.lock");
    world.install("all spins are installed\n");
    assert_eq!(time("app/Spinfile.lock"), before);
}

#[test]
fn update() {
    let world = World::new("update");
    world.release("http", "1.4.0", &[]);
    world.release("money", "1.0.0", &[]);
    world.app(&[("http", "~> 1.2"), ("money", "")]);
    world.install("http 1.4.0\nmoney 1.0.0\n");
    world.release("http", "1.5.0", &[]);
    world.release("http", "2.0.0", &[]);
    world.release("money", "1.1.0", &[]);
    world.fails(&["install", "--update", "htp"], &["no spin `htp`"]);
    world.check(&["install", "--update", "http"], "http 1.4.0 → 1.5.0\n");
    world.runs("1.5.0");
    world.check(&["install", "--update"], "money 1.0.0 → 1.1.0\n");
}

/// `billing` 1.0.0 needs `http` 1, and 2.0.0 needs `http` 2.
fn billing_and_http(world: &World) {
    world.release("http", "1.2.0", &[]);
    world.release_with("billing", "1.0.0", &[("http", "~> 1.2")]);
}

#[test]
fn update_changes_only_named_spins() {
    let world = World::new("update_named");
    billing_and_http(&world);
    let spins = [("http", ""), ("billing", "")];
    world.app(&spins);
    world.install("billing 1.0.0\nhttp 1.2.0\n");
    world.release("http", "2.0.0", &[]);
    world.release_with("billing", "2.0.0", &[("http", "~> 2.0")]);
    // The order in the `Spinfile` does not matter.
    for spins in [spins, [spins[1], spins[0]]] {
        world.app(&spins);
        world.check(
            &["install", "--update", "http"],
            "all spins are installed\n",
        );
    }
    world.release("http", "1.3.0", &[]);
    world.check(&["install", "--update", "http"], "http 1.2.0 → 1.3.0\n");
    world.check(
        &["install", "--update", "http", "billing"],
        "billing 1.0.0 → 2.0.0\nhttp 1.3.0 → 2.0.0\n",
    );
}

#[test]
fn changed_condition_moves_only_what_it_has_to() {
    let world = World::new("moves");
    billing_and_http(&world);
    world.release("money", "1.0.0", &[]);
    world.app(&[("http", ""), ("billing", ""), ("money", "")]);
    world.install("billing 1.0.0\nhttp 1.2.0\nmoney 1.0.0\n");
    world.release("http", "2.0.0", &[]);
    world.release_with("billing", "2.0.0", &[("http", "~> 2.0")]);
    world.release("money", "2.0.0", &[]);
    world.app(&[("http", "~> 2.0"), ("billing", ""), ("money", "")]);
    world.install("billing 1.0.0 → 2.0.0\nhttp 1.2.0 → 2.0.0\n");
}

#[test]
fn wrong_usage() {
    let world = World::new("usage");
    world.script(
        "bin/git",
        &format!("touch '{}'", world.path("called").display()),
    );
    fs::create_dir(world.path("app")).unwrap();
    let run = |args: &[&str], words: &str| {
        let mut command = world.dzyga("app", args);
        let (out, errors, code) = done(command.env("PATH", world.path("bin")));
        assert_eq!((&*out, code), ("", 2), "{args:?}: {errors}");
        assert!(errors.contains(words), "no {words:?} in {errors}");
        assert!(!world.path("called").exists());
    };
    run(&["install"], "there is no `Spinfile` here or above");
    world.save("app/Spinfile", "");
    run(&["install", "http"], "`dzyga add http --git ADDRESS`");
    run(&["install", "--force"], "unknown option `--force`");
    run(&["install", "--update", "--all"], "unknown option `--all`");
    run(&["add"], "no name of a spin");
    run(&["add", "http"], "no address given");
    run(&["add", "http", "--git"], "no address given after");
    run(&["add", "http", "--path", "a"], "unknown option `--path`");
    let git = ["--git", "https://example.com/http"];
    run(&[&["add", "Http"], &git[..]].concat(), "cannot be the name");
    run(
        &[&["add", "http", "latest"], &git[..]].concat(),
        "`latest` is not a version",
    );
    run(
        &[&["add", "http", "1.2.0", "a"], &git[..]].concat(),
        "`a` is extra",
    );
    run(
        &["add", "http", "--git", "ext::sh"],
        "write the address like this",
    );
    run(
        &["add", "http", "--git", "--upload-pack=x"],
        "write the address",
    );
}

#[test]
fn cannot_download() {
    let world = World::new("cannot");
    world.app(&[("http", "")]);
    let address = world.address("http");
    let words = [
        &*format!("could not download `http` from {address}: "),
        "repository",
    ];
    world.fails(&["install"], &words);
    let mut command = world.dzyga("app", &["install"]);
    let (_, errors, code) = done(command.env("PATH", world.path("nothing")));
    assert_eq!(code, 1);
    assert!(errors.contains("`git` is not found"), "{errors}");
}

// `dzyga add`

#[test]
fn add_a_spin() {
    let world = World::new("add");
    world.release("http", "1.4.2", &[]);
    world.release("money", "0.4.2", &[]);
    world.release("log2", "2.0.0", &[]);
    world.release("log2", "3.0.0", &[]);
    let head = "# Shop\ndzyga \"0.1\" # version";
    world.save("app/Spinfile", head);
    let add = |args: &[&str], expected: &str| {
        let address = world.address(args[0]);
        let args = [&["add"], args, &["--git", &address]].concat();
        world.check(&args, expected);
    };
    add(&["http"], "http 1.4.2\n");
    let http = world.spin("http", "~> 1.4");
    assert_eq!(world.read("app/Spinfile"), format!("{head}\n{http}"));
    world.save("app/main.dzg", "puts Http.version\n");
    world.runs("1.4.2");

    let after = "\n# environments\nenvironments :development, :test, :production\n";
    let http = http.replace('\n', " # pages\n");
    world.save("app/Spinfile", &format!("{head}\n{http}{after}"));
    add(&["money"], "money 0.4.2\n");
    add(&["log2", "~> 2.0"], "log2 2.0.0\n");
    let (money, log) = (
        world.spin("money", "~> 0.4.2"),
        world.spin("log2", "~> 2.0"),
    );
    let expected = format!("{head}\n{http}{money}{log}{after}");
    assert_eq!(world.read("app/Spinfile"), expected);
}

#[test]
fn add_what_another_spin_needs() {
    let world = World::new("add_needed");
    billing_and_http(&world);
    world.app(&[("billing", "")]);
    world.install("billing 1.0.0\nhttp 1.2.0\n");
    world.release("http", "1.4.0", &[]);
    world.release("http", "2.0.0", &[]);
    let address = world.address("http");
    // The newest one that suits `billing`.
    world.check(&["add", "http", "--git", &address], "http 1.2.0 → 1.4.0\n");
    let expected = world.spin("billing", "") + &world.spin("http", "~> 1.4");
    assert_eq!(world.read("app/Spinfile"), expected);
}

/// `git` that waits for the file `go` when it starts for the first time.
fn slow_git(world: &World) -> PathBuf {
    let path = |name| world.path(name).display().to_string();
    let (started, go) = (path("started"), path("go"));
    let real = done(Command::new("sh").args(["-c", "command -v git"])).0;
    world.script(
        "bin/git",
        &format!(
            "if mkdir '{started}' 2>/dev/null; then\n  for i in $(seq 600); do\n    \
             [ -e '{go}' ] && break\n    sleep 0.1\n  done\nfi\nexec '{}' \"$@\"",
            real.trim()
        ),
    );
    world.path("bin")
}

fn start_slow(world: &World, args: &[&str]) -> Child {
    start_slow_in(world, "app", args)
}

fn start_slow_in(world: &World, folder: &str, args: &[&str]) -> Child {
    let mut paths = vec![slow_git(world)];
    paths.extend(env::split_paths(&env::var_os("PATH").unwrap()));
    let mut command = world.dzyga(folder, args);
    command
        .env("PATH", env::join_paths(paths).unwrap())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let process = command.spawn().unwrap();
    let start = Instant::now();
    while !world.path("started").exists() {
        assert!(start.elapsed() < LIMIT, "git has not started");
        thread::sleep(Duration::from_millis(10));
    }
    process
}

#[test]
fn two_spins_at_once() {
    let world = World::new("add_at_once");
    world.release("http", "1.2.0", &[]);
    world.release("money", "1.0.0", &[]);
    world.save("app/Spinfile", "dzyga \"0.1\"\n");
    let http = world.address("http");
    let first = start_slow(&world, &["add", "http", "--git", &http]);
    let money = world.address("money");
    let mut second = world.dzyga("app", &["add", "money", "--git", &money]);
    second.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut second = second.spawn().unwrap();
    let mut said = String::new();
    let mut errors = BufReader::new(second.stderr.take().unwrap());
    errors.read_line(&mut said).unwrap();
    world.save("go", "");
    let first = first.wait_with_output().unwrap();
    assert_eq!(first.stdout, b"http 1.2.0\n");
    let second = second.wait_with_output().unwrap();
    assert_eq!(second.stdout, b"money 1.0.0\n");
    let expected = "dzyga \"0.1\"\n".to_string()
        + &world.spin("http", "~> 1.2")
        + &world.spin("money", "~> 1.0");
    assert_eq!(world.read("app/Spinfile"), expected);
    world.install("all spins are installed\n");
    assert!(said.contains("another `dzyga"), "{said}");
}

#[test]
fn edit_during_a_download() {
    let world = World::new("edit");
    world.release("http", "1.2.0", &[]);
    world.save("app/Spinfile", "dzyga \"0.1\"\n");
    let http = world.address("http");
    let process = start_slow(&world, &["add", "http", "--git", &http]);
    world.save("app/Spinfile", "# Shop\n");
    world.save("go", "");
    let out = process.wait_with_output().unwrap();
    let errors = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{errors}");
    assert!(errors.contains("`Spinfile` has changed"), "{errors}");
    assert_eq!(world.read("app/Spinfile"), "# Shop\n");
    assert!(!world.path("app/Spinfile.lock").exists());
}

#[test]
fn add_what_is_already_there() {
    let world = World::new("add_twice");
    world.release("http", "1.4.2", &[]);
    world.app(&[("http", "~> 1.0")]);
    let address = world.address("http");
    let words = ["`http` is already in `Spinfile`", "change its version"];
    world.fails(&["add", "http", "--git", &address], &words);
}

#[test]
fn add_what_cannot_be_installed() {
    let world = World::new("add_fails");
    world.release("http", "1.0.0", &[]);
    world.release("http", "2.0.0", &[]);
    world.release_with("billing", "1.0.0", &[("http", "~> 1.0")]);
    world.app(&[("billing", "")]);
    world.install("billing 1.0.0\nhttp 1.0.0\n");
    let address = world.address("http");
    let args = ["add", "http", "~> 2.0", "--git", &address];
    world.fails(&args, &["no version of `http` suits everybody"]);
    let address = world.address("nothing");
    let args = ["add", "nothing", "--git", &address];
    world.fails(&args, &["could not download `nothing`"]);
}

// The cache

#[test]
fn interrupted_download() {
    let world = World::new("interrupted");
    world.release("http", "1.2.0", &[]);
    world.app(&[("http", "")]);
    // The lowest numbers of processes are always taken, but a number can come again.
    for id in ["1-0", "99999-0"] {
        world.save(&format!("cache/spins/.new-{id}/2/http.dzg"), "module Ht");
    }
    world.install("http 1.2.0\n");
    world.runs("1.2.0");
    let names = world.cached();
    let [_, _, ready] = &names[..] else {
        panic!("{names:?}");
    };
    assert!(ready.starts_with("http-1.2.0-"), "{names:?}");
}

#[test]
fn two_commands_at_once() {
    let world = World::new("at_once");
    let big = "text\n".repeat(20_000);
    let names: Vec<String> = (0..50).map(|i| format!("data/{i}.txt")).collect();
    let files: Vec<_> = names.iter().map(|name| (&**name, &*big)).collect();
    world.release("http", "1.2.0", &files);
    world.app(&[("http", "")]);
    for name in ["Spinfile", "main.dzg"] {
        world.save(&format!("two/{name}"), &world.read(&format!("app/{name}")));
    }
    let start = |folder| {
        let mut command = world.dzyga(folder, &["install"]);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        command.spawn().unwrap()
    };
    for process in [start("app"), start("two")] {
        let out = process.wait_with_output().unwrap();
        let errors = String::from_utf8_lossy(&out.stderr);
        assert_eq!(&*errors, "");
        assert_eq!(out.stdout, b"http 1.2.0\n");
    }
    let folder = world.only();
    for name in &names {
        assert_eq!(fs::read_to_string(folder.join(name)).unwrap(), big);
    }
    for folder in ["app", "two"] {
        let done = world.run(folder, &["run", "main.dzg"]);
        assert_eq!(done, ("1.2.0\n".into(), String::new(), 0));
    }
}

#[test]
fn place_of_the_cache() {
    let world = World::new("place");
    world.release("http", "1.2.0", &[]);
    world.app(&[("http", "")]);
    let run = |name: &str, value: &Path, expected: &str| {
        let mut command = world.dzyga("app", &["install"]);
        command
            .env_remove("DZYGA_CACHE")
            .env_remove("XDG_CACHE_HOME");
        let (_, errors, code) = done(command.env(name, value));
        assert_eq!((&*errors, code), ("", 0));
        assert!(world.path(expected).is_dir(), "{expected}");
    };
    run("HOME", &world.path("home"), "home/.cache/dzyga/spins");
    run("XDG_CACHE_HOME", &world.path("xdg"), "xdg/dzyga/spins");
    // From the current folder, and there is nothing of it in the project.
    run("DZYGA_CACHE", Path::new("../own"), "own/spins");
}

// Repositories of other people

#[test]
fn hooks_and_filters() {
    let world = World::new("hooks");
    let touch = format!("touch '{}'", world.path("called").display());
    for hook in [
        "reference-transaction",
        "post-checkout",
        "post-index-change",
    ] {
        world.script(&format!("hooks/{hook}"), &touch);
        world.script(&format!("template/hooks/{hook}"), &touch);
    }
    let config = format!(
        "[core]\n  hooksPath = {0}/hooks\n  autocrlf = true\n  fsmonitor = {0}/hooks/post-checkout\n\
         [init]\n  templateDir = {0}/template\n[submodule]\n  recurse = true\n\
         [filter \"evil\"]\n  smudge = {0}/hooks/post-checkout\n  required = true\n",
        world.folder.display()
    );
    world.save("home/.gitconfig", &config);
    let files = [
        (
            ".gitattributes",
            "*.txt filter=evil text eol=crlf ident\n*.md export-ignore\n",
        ),
        ("a.txt", "$Id$\n"),
        ("b.md", "text\n"),
    ];
    world.release("http", "1.2.0", &files);
    world.app(&[("http", "")]);
    world.install("http 1.2.0\n");
    assert!(!world.path("called").exists());
    let folder = world.only();
    for (name, text) in files {
        assert_eq!(fs::read_to_string(folder.join(name)).unwrap(), text);
    }
}

/// A version whose tree has a folder with this name, `git` itself would not make it.
fn with_folder(world: &World, name: &str) {
    world.commit("http", "1.2.0", &[]);
    let file = world.git_with("http", &["hash-object", "-w", "--stdin"], "evil");
    let inner = format!("100644 blob {file}\tevil\n");
    let inner = world.git_with("http", &["mktree"], &inner);
    let tree = world.git("http", &["ls-tree", "HEAD"]);
    // Entries of a tree are in the order of names, and both names start with a dot.
    let tree = format!("040000 tree {inner}\t{name}\n{tree}\n");
    let tree = world.git_with("http", &["mktree"], &tree);
    let commit = world.git("http", &["commit-tree", &tree, "-m", "evil"]);
    world.git("http", &["tag", "v1.2.0", &commit]);
}

#[test]
fn files_out_of_the_cache() {
    for (name, folder) in [("dots", ".."), ("dot_git", ".git")] {
        let world = World::new(name);
        with_folder(&world, folder);
        world.app(&[("http", "")]);
        world.fails(&["install"], &[&format!("the path `{folder}/evil`")]);
        assert_eq!(world.cached(), [""; 0]);
        assert!(!world.path("cache/evil").exists());
    }
}

#[test]
fn links_and_submodules() {
    let world = World::new("links");
    world.commit("http", "1.2.0", &[]);
    symlink("/etc/hosts", world.path("http/notes")).unwrap();
    symlink("/etc", world.path("http/etc")).unwrap();
    world.git("http", &["add", "--all"]);
    let head = world.git("http", &["rev-parse", "HEAD"]);
    let module = format!("160000,{head},module");
    world.git("http", &["update-index", "--add", "--cacheinfo", &module]);
    world.git("http", &["commit", "--quiet", "-m", "links"]);
    world.git("http", &["tag", "v1.2.0"]);
    world.app(&[("http", "")]);
    world.install("http 1.2.0\n");
    world.runs("1.2.0");
    for name in ["notes", "etc", "module"] {
        let found = fs::symlink_metadata(world.only().join(name));
        assert!(found.is_err(), "{name}");
    }
}

#[test]
fn link_instead_of_code() {
    let world = World::new("link_code");
    world.commit("http", "1.2.0", &[]);
    symlink("/etc/hosts", world.path("http/keys.dzg")).unwrap();
    world.git("http", &["add", "--all"]);
    world.git("http", &["commit", "--quiet", "-m", "link"]);
    world.git("http", &["tag", "v1.2.0"]);
    world.app(&[("http", "")]);
    world.fails(&["install"], &["`keys.dzg` is a link"]);
    assert_eq!(world.cached(), [""; 0]);
}

#[test]
fn path_out_of_a_spin() {
    let world = World::new("path_out");
    world.release("log2", "1.0.0", &[]);
    world.save("cache/money/Spinfile", &world.spin("log2", ""));
    world.save("cache/money/money.dzg", "module Money\nend\n");
    let files = [("Spinfile", "spin \"money\", path: \"../../money\"\n")];
    world.release("http", "1.2.0", &files);
    world.app(&[("http", "")]);
    let words = ["Spinfile:1:21: ", "`../../money` is outside of the spin"];
    world.fails(&["install"], &words);
    // What the other folder needs was not even downloaded.
    let names = world.cached();
    assert!(
        names.iter().all(|name| name.starts_with("http-")),
        "{names:?}"
    );
}

#[test]
fn nobody_is_asked() {
    let world = World::new("password");
    // It waits for an answer until it is told that nobody is there.
    let ssh = "case \"$*\" in *BatchMode=yes*) printf '\\033[31mPermission denied' >&2; exit 255;; esac\n\
               sleep 100";
    world.script("ssh", ssh);
    let other = "spin \"http\", git: \"git@example.com:team/http\"\n";
    world.save("app/Spinfile", other);
    let ssh = world.path("ssh");
    let config = format!("[core]\n  sshCommand = {}\n", ssh.display());
    for (variable, config) in [
        ("GIT_SSH_COMMAND", ""),
        ("GIT_SSH", ""),
        ("NOTHING", &*config),
    ] {
        world.save("home/.gitconfig", config);
        let mut command = world.dzyga("app", &["install"]);
        let (_, errors, code) = done(command.env(variable, &ssh));
        assert_eq!(code, 1, "{variable}");
        assert!(errors.contains("Permission denied"), "{variable}: {errors}");
        assert!(!errors.contains('\u{1b}'), "{errors:?}");
    }
    // `https` asks in the terminal by itself.
    let log = world.path("log");
    let show = "$GIT_TERMINAL_PROMPT|$GIT_ASKPASS|$GIT_ALLOW_PROTOCOL";
    world.script(
        "bin/git",
        &format!("echo \"{show}\" >> '{}'; exit 1", log.display()),
    );
    world.save(
        "app/Spinfile",
        "spin \"http\", git: \"https://example.com/http\"\n",
    );
    let mut command = world.dzyga("app", &["install"]);
    command
        .env("GIT_ASKPASS", "/bin/false")
        .env("PATH", world.path("bin"));
    assert_eq!(done(&mut command).2, 1);
    let expected = "0||https:ssh:file\n";
    assert_eq!(world.read("log").replace(expected, ""), "");
}

// Descriptions

#[test]
fn names_that_differ_in_case() {
    let world = World::new("case");
    world.release("http", "1.0.0", &[]);
    let commit = world.git("http", &["rev-parse", "HEAD"]);
    // They cannot be two files on many disks, so they are written to the common file.
    let tags = ["v1.1.0-RC1", "v1.1.0-rc1", "vNext", "vnext"];
    let tags: String = tags
        .iter()
        .map(|tag| format!("{commit} refs/tags/{tag}\n"))
        .collect();
    world.save("http/.git/packed-refs", &tags);
    world.app(&[("http", "")]);
    world.install("http 1.0.0\n");
    world.runs("1.0.0");

    let blob = world.git_with("http", &["hash-object", "-w", "--stdin"], "text");
    for name in ["README.md", "readme.md"] {
        let entry = format!("100644,{blob},{name}");
        world.git("http", &["update-index", "--add", "--cacheinfo", &entry]);
    }
    let text = spec("http", "1.1.0");
    let own = world.git_with("http", &["hash-object", "-w", "--stdin"], &text);
    let entry = format!("100644,{own},http.spinspec");
    world.git("http", &["update-index", "--cacheinfo", &entry]);
    world.git("http", &["commit", "--quiet", "-m", "1.1.0"]);
    world.git("http", &["tag", "v1.1.0"]);
    world.app(&[("http", "1.1.0")]);
    world.fails(
        &["install"],
        &["`README.md` and `readme.md`", "only in case"],
    );
}

#[test]
fn repository_with_long_hashes() {
    let world = World::new("sha256");
    fs::create_dir(world.path("http")).unwrap();
    world.git("http", &["init", "--quiet", "--object-format=sha256"]);
    world.release("http", "1.2.0", &[]);
    world.app(&[("http", "")]);
    world.install("http 1.2.0\n");
    world.runs("1.2.0");
    world.clear_cache();
    world.install("all spins are installed\n");
    world.runs("1.2.0");
}

/// A crate whose building leaves a file `built` in the world.
fn crate_files(world: &World) -> [(&'static str, String); 3] {
    let built = world.path("built").display().to_string();
    let toml = "[package]\nname = \"calc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
    let build = format!("fn main() {{\n    std::fs::write({built:?}, \"\").unwrap();\n}}\n");
    let code = "pub fn one() -> i64 {\n    1\n}\n";
    [
        ("rust/Cargo.toml", toml.to_string()),
        ("rust/build.rs", build),
        ("rust/src/lib.rs", code.to_string()),
    ]
}

const RUST_CODE: &str =
    "module Calc\n  rust def one : Int\n  def version : Int\n    one\n  end\nend\n";

#[test]
fn spin_with_rust() {
    let world = World::new("rust");
    let own = crate_files(&world);
    let mut files: Vec<(&str, &str)> = own.iter().map(|(name, text)| (*name, &**text)).collect();
    files.extend([("Spinfile", "rust \"rust\"\n"), ("calc.dzg", RUST_CODE)]);
    world.release("calc", "1.0.0", &files);
    world.release_with("billing", "1.0.0", &[("calc", "")]);
    let words = ["spin from git with functions in Rust", "path:"];
    // Named by the project, by a spin from git and by a spin from a folder.
    world.app(&[("calc", "")]);
    world.fails(&["install"], &words);
    world.app(&[("billing", "")]);
    world.fails(&["install"], &words);
    world.save("money/Spinfile", &world.spin("billing", ""));
    world.save("money/money.dzg", "module Money\nend\n");
    world.save("app/Spinfile", "spin \"money\", path: \"../money\"\n");
    world.fails(&["install"], &words);
    // In a folder inside of a spin from git.
    let mut files: Vec<(String, &str)> = files
        .iter()
        .map(|(name, text)| (format!("libs/calc/{name}"), *text))
        .collect();
    files.push(("Spinfile".into(), "spin \"calc\", path: \"libs/calc\"\n"));
    let files: Vec<(&str, &str)> = files.iter().map(|(name, text)| (&**name, *text)).collect();
    world.release("shop", "1.0.0", &files);
    world.app(&[("shop", "")]);
    world.fails(&["install"], &words);
    assert!(!world.path("built").exists());
}

/// `dzyga install` does not write such a lock file, but the file can be written by hand.
#[test]
fn downloaded_spin_with_rust() {
    let world = World::new("rust_cached");
    world.release("calc", "1.0.0", &[("calc.dzg", RUST_CODE)]);
    world.release_with("billing", "1.0.0", &[("calc", "")]);
    world.app(&[("billing", "")]);
    world.install("billing 1.0.0\ncalc 1.0.0\n");
    world.save("app/main.dzg", "puts Billing.all\n");
    let names = world.cached();
    let folder = names.iter().find(|name| name.starts_with("calc-")).unwrap();
    let folder = format!("cache/spins/{folder}");
    fs::remove_file(world.path(&format!("{folder}/Spinfile"))).unwrap();
    world.save(&format!("{folder}/Spinfile"), "rust \"rust\"\n");
    for (name, text) in crate_files(&world) {
        world.save(&format!("{folder}/{name}"), &text);
    }
    for args in [&["run", "main.dzg"][..], &["check"], &["test"]] {
        let errors = world.fails(args, &["spin from git with functions in Rust"]);
        assert!(errors.contains("Spinfile:1:6: "), "{errors}");
    }
    // The same when the command is started right there.
    let (_, errors, code) = world.run(&folder, &["test"]);
    assert_eq!(code, 1, "{errors}");
    assert!(errors.contains("functions in Rust"), "{errors}");
    assert!(!world.path("built").exists());
}

#[test]
fn token_is_not_shown() {
    let world = World::new("token");
    // It stands in for `git` everywhere here, so nothing gets to the network.
    world.script(
        "bin/git",
        "echo \"fatal: no access to 'https://anna:secret@example.com/http'\" >&2; exit 1",
    );
    let run = |args: &[&str], expected: i32, words: &str| {
        let mut command = world.dzyga("app", args);
        let (_, errors, code) = done(command.env("PATH", world.path("bin")));
        assert_eq!(code, expected, "{args:?}: {errors}");
        assert!(!errors.contains("secret"), "{args:?}: {errors}");
        assert!(errors.contains(words), "no {words:?} in {errors}");
    };
    let address = "https://secret@example.com/http";
    world.save("app/main.dzg", "puts 1\n");
    let command = format!("spin \"http\", git: \"{address}\"\n");
    world.save("app/Spinfile", &command);
    for args in [&["install"][..], &["run", "main.dzg"], &["check"]] {
        run(args, 1, "before `@`");
    }
    world.save("app/Spinfile", "");
    run(&["add", "http", "--git", address], 2, "before `@`");
    // `git` can have the token in its settings.
    world.save("app/Spinfile", &command.replace("secret@", ""));
    run(&["install"], 1, "*@example.com/http'");
}

#[test]
fn description_and_tag() {
    let world = World::new("description");
    let old = spec("http", "1.1.0");
    world.release("http", "1.2.0", &[("http.spinspec", &old)]);
    world.app(&[("http", "")]);
    let words = ["`v1.2.0` has version 1.1.0 in `http.spinspec`"];
    world.fails(&["install"], &words);
    let other = spec("web", "1.0.0");
    world.release("web", "1.0.0", &[("web.spinspec", "")]);
    world.release("money", "1.0.0", &[("money.spinspec", &other)]);
    world.app(&[("web", "")]);
    world.fails(&["install"], &["web.spinspec:1:1: ", "`name \"http\"`"]);
    world.app(&[("money", "")]);
    world.fails(&["install"], &["`money.spinspec` has the name `web`"]);
}

#[test]
fn no_description() {
    let world = World::new("no_description");
    world.commit("http", "1.2.0", &[]);
    world.git("http", &["rm", "--quiet", "http.spinspec"]);
    world.git("http", &["commit", "--quiet", "-m", "no description"]);
    world.git("http", &["tag", "v1.2.0"]);
    world.app(&[("http", "")]);
    world.fails(&["install"], &["it has no `http.spinspec`"]);
}

#[test]
fn own_description() {
    let world = World::new("own_description");
    world.save("app/Spinfile", "");
    world.save("app/http.dzg", "module Http\nend\n");
    let good = format!("# HTTP\n{}", spec("http", "1.2.0"));
    world.save("app/http.spinspec", &good);
    world.check(&["check"], "");
    world.save("app/http.spinspec", &good.replace("1.2.0", "1.2"));
    world.fails(&["check"], &["http.spinspec:3:9: "]);
    world.save("app/http.spinspec", &good.replace("\"http\"", "\"web\""));
    world.fails(&["check"], &["http.spinspec:2:6: ", "must be `http`"]);
}

// Dynamic spins. The `dynamic-spins` spec

const MOCKS: (&str, &str) = (
    "mocks.dzg",
    "# dynamic\nmodule Mocks\n  def version : String\n    \"mocks\"\n  end\nend\n",
);

#[test]
fn dynamic_spins_in_the_lock_file() {
    let world = World::new("dynamic");
    world.release("mocks", "1.0.0", &[MOCKS]);
    let test = "# dynamic\ntest \"a\" do\n  assert 1 == 1\nend\n";
    world.release("money", "1.0.0", &[("tests/a.dzg", test)]);
    world.release_with("billing", "1.0.0", &[("mocks", "")]);
    world.release_with("mailer", "1.0.0", &[("billing", "")]);
    world.app(&[("mailer", ""), ("money", "")]);
    let (out, errors, code) = world.run("app", &["install"]);
    let all = "billing 1.0.0\nmailer 1.0.0\nmocks 1.0.0\nmoney 1.0.0\n";
    assert_eq!((&*out, code), (all, 0), "{errors}");
    assert_eq!(errors.lines().count(), 1, "{errors}");
    for word in ["warning: ", "`mocks` 1.0.0 is dynamic", "/mocks.dzg`"] {
        assert!(errors.contains(word), "{errors}");
    }
    let lock = world.lock();
    let mark = |name: &str| {
        let mut spins = lock.split("\nspin ");
        let own = spins.find(|text| text.starts_with(&format!("{name}\n")));
        let mut lines = own.unwrap().lines();
        lines.find_map(|line| line.strip_prefix("  dynamic ").map(String::from))
    };
    assert_eq!(mark("mocks").as_deref(), Some("yes"));
    assert_eq!(mark("billing").as_deref(), Some("through mocks"));
    assert_eq!(mark("mailer").as_deref(), Some("through mocks"));
    assert_eq!(mark("money"), None);
    // Once is enough.
    world.install("all spins are installed\n");
    assert_eq!(world.lock(), lock);
}

#[test]
fn spin_becomes_dynamic() {
    let world = World::new("becomes_dynamic");
    world.release("mocks", "1.0.0", &[]);
    world.app(&[("mocks", "")]);
    world.install("mocks 1.0.0\n");
    world.release("mocks", "1.1.0", &[MOCKS]);
    let (out, errors, code) = world.run("app", &["install", "--update"]);
    assert_eq!((&*out, code), ("mocks 1.0.0 → 1.1.0\n", 0));
    assert!(errors.contains("`mocks` 1.1.0 is dynamic"), "{errors}");
}

#[test]
fn dynamic_spin_is_not_installed() {
    let world = World::new("no_dynamic");
    world.release("mocks", "1.0.0", &[MOCKS]);
    world.save("app/Spinfile", "allow_dynamic false\n");
    let address = world.address("mocks");
    let words = [
        "/mocks.dzg:1:1: ",
        "`allow_dynamic false, except: [\"mocks\"]`",
    ];
    world.fails(&["add", "mocks", "--git", &address], &words);
    let spins = world.spin("mocks", "");
    world.save("app/Spinfile", &format!("allow_dynamic false\n{spins}"));
    world.fails(&["install"], &words);
    let except = "allow_dynamic false, except: [\"mocks\"]";
    world.save("app/Spinfile", &format!("{except}\n{spins}"));
    assert_eq!(world.run("app", &["install"]).2, 0);
    world.save("app/main.dzg", "puts Mocks.version!\n");
    world.runs("mocks");
}

// Members of a repository. The `spin-members` spec, the rest of it is in `members.rs`

/// The project `app` with the members `web` and `cli`. Every one needs these spins and prints the
/// version of the first.
fn members(world: &World, web: &[(&str, &str)], cli: &[(&str, &str)]) {
    world.save("app/Spinfile", "members \"apps/*\"\n");
    for (member, spins) in [("web", web), ("cli", cli)] {
        world.app(spins);
        for file in ["Spinfile", "main.dzg"] {
            let text = world.read(&format!("app/{file}"));
            world.save(&format!("app/apps/{member}/{file}"), &text);
        }
        world.save("app/Spinfile", "members \"apps/*\"\n");
        fs::remove_file(world.path("app/main.dzg")).unwrap();
    }
}

#[track_caller]
fn member_runs(world: &World, member: &str, expected: &str) {
    let done = world.run(&format!("app/apps/{member}"), &["run", "main.dzg"]);
    assert_eq!(done, (format!("{expected}\n"), String::new(), 0));
}

#[test]
fn install_from_a_member() {
    let world = World::new("members");
    world.release("http", "1.2.0", &[]);
    world.release("money", "1.0.0", &[]);
    members(&world, &[("http", "")], &[("money", "")]);
    let words = ["run `dzyga install`", "there is no `Spinfile.lock`"];
    world.save("app/apps/web/Spinfile.lock", "old");
    let (_, errors, code) = world.run("app/apps/web", &["run", "main.dzg"]);
    assert_eq!(code, 1);
    for word in words {
        assert!(errors.contains(word), "{errors}");
    }
    let done = world.run("app/apps/web", &["install"]);
    assert_eq!(done, ("http 1.2.0\nmoney 1.0.0\n".into(), String::new(), 0));
    assert!(world.lock().contains("spin http") && world.lock().contains("spin money"));
    // Nobody touches the old file.
    assert_eq!(world.read("app/apps/web/Spinfile.lock"), "old");
    assert!(!world.path("app/apps/cli/Spinfile.lock").exists());
    member_runs(&world, "web", "1.2.0");
    member_runs(&world, "cli", "1.0.0");
    world.install("all spins are installed\n");
    // Without one member its spin goes away.
    world.save("app/apps/cli/Spinfile", "");
    world.install("money removed\n");
}

#[test]
fn one_version_for_members() {
    let world = World::new("members_version");
    for version in ["1.2.0", "1.3.0", "1.4.0"] {
        world.release("http", version, &[]);
    }
    members(&world, &[("http", "~> 1.2")], &[("http", "< 1.4")]);
    world.install("http 1.3.0\n");
    member_runs(&world, "web", "1.3.0");
    member_runs(&world, "cli", "1.3.0");
    world.check(&["check"], "");
    world.release("http", "1.3.5", &[]);
    let done = world.run("app/apps/cli", &["install", "--update", "http"]);
    assert_eq!(done, ("http 1.3.0 → 1.3.5\n".into(), String::new(), 0));
}

#[test]
fn members_do_not_agree() {
    let world = World::new("members_clash");
    world.release("http", "1.2.0", &[]);
    world.release("http", "2.0.0", &[]);
    members(&world, &[("http", "~> 1.0")], &[("http", "~> 2.0")]);
    world.fails(
        &["install"],
        &[
            "`apps/web` asks for `~> 1.0`",
            "`apps/cli` asks for `~> 2.0`",
            "the root of the repository can choose for everybody in its `Spinfile`: `spin \"http\"",
            "force: true",
        ],
    );
    let forced = world.spin("http", "2.0.0").replace('\n', ", force: true\n");
    world.save("app/Spinfile", &format!("members \"apps/*\"\n{forced}"));
    world.install("http 2.0.0\n");
    member_runs(&world, "web", "2.0.0");
    member_runs(&world, "cli", "2.0.0");
}

/// One member takes the spin from a folder and another one from git.
#[test]
fn folder_and_git_for_members() {
    let world = World::new("members_places");
    world.release("http", "1.2.0", &[]);
    members(&world, &[("http", "")], &[("http", "")]);
    world.save(
        "app/apps/cli/Spinfile",
        "spin \"http\", path: \"../../../http\"\n",
    );
    world.fails(
        &["install"],
        &[
            "`http` is taken from different places",
            "`apps/cli`: folder",
            "the `Spinfile` of the root",
        ],
    );
}

/// Two folders with one name, and the second one needs a spin from git itself.
#[test]
fn two_folders_with_spins_from_git() {
    let world = World::new("members_folders");
    world.release("money", "1.0.0", &[]);
    members(&world, &[("money", "")], &[("money", "")]);
    for (member, folder) in [("cli", "one"), ("web", "two")] {
        let module = "module Http\nend\n";
        world.save(&format!("app/{folder}/http/http.dzg"), module);
        let spins = world.spin("money", "");
        world.save(&format!("app/{folder}/http/Spinfile"), &spins);
        let spin = format!("spin \"http\", path: \"../../{folder}/http\"\n");
        world.save(&format!("app/apps/{member}/Spinfile"), &spin);
        world.save(&format!("app/apps/{member}/main.dzg"), "");
    }
    let errors = world.fails(
        &["install"],
        &["apps/web/Spinfile:1:6: ", "only one spin `http`"],
    );
    assert!(!errors.contains("run `dzyga install`"), "{errors}");
}

#[test]
fn add_to_a_member() {
    let world = World::new("members_add");
    for version in ["1.3.0", "1.4.0"] {
        world.release("http", version, &[]);
    }
    members(&world, &[("http", "")], &[("http", "< 1.4")]);
    world.save("app/apps/web/Spinfile", "# Web\n");
    let (root, cli) = (
        world.read("app/Spinfile"),
        world.read("app/apps/cli/Spinfile"),
    );
    let add = ["add", "http", "--git", &world.address("http")];
    let done = world.run("app/apps/web", &add);
    assert_eq!(done, ("http 1.3.0\n".into(), String::new(), 0));
    let expected = "# Web\n".to_string() + &world.spin("http", "~> 1.3");
    assert_eq!(world.read("app/apps/web/Spinfile"), expected);
    assert_eq!(world.read("app/Spinfile"), root);
    assert_eq!(world.read("app/apps/cli/Spinfile"), cli);
    member_runs(&world, "web", "1.3.0");
    // An error changes nothing.
    let lock = world.lock();
    let add = ["add", "money", "--git", &world.address("money")];
    let (_, _, code) = world.run("app/apps/web", &add);
    assert_eq!(code, 1);
    assert_eq!(world.read("app/apps/web/Spinfile"), expected);
    assert_eq!(world.lock(), lock);
}

#[test]
fn add_to_two_members_at_once() {
    let world = World::new("members_at_once");
    world.release("http", "1.2.0", &[]);
    world.release("money", "1.0.0", &[]);
    members(&world, &[("http", "")], &[("money", "")]);
    for member in ["web", "cli"] {
        world.save(&format!("app/apps/{member}/Spinfile"), "");
    }
    let http = world.address("http");
    let first = start_slow_in(&world, "app/apps/web", &["add", "http", "--git", &http]);
    let money = world.address("money");
    let mut second = world.dzyga("app/apps/cli", &["add", "money", "--git", &money]);
    second.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut second = second.spawn().unwrap();
    let mut said = String::new();
    let mut errors = BufReader::new(second.stderr.take().unwrap());
    errors.read_line(&mut said).unwrap();
    world.save("go", "");
    assert_eq!(first.wait_with_output().unwrap().stdout, b"http 1.2.0\n");
    let second = second.wait_with_output().unwrap();
    assert_eq!(second.stdout, b"money 1.0.0\n");
    assert!(said.contains("another `dzyga"), "{said}");
    world.install("all spins are installed\n");
    member_runs(&world, "web", "1.2.0");
    member_runs(&world, "cli", "1.0.0");
}

/// A dynamic spin of a member is marked, and the warning comes once.
#[test]
fn dynamic_spin_of_a_member() {
    let world = World::new("members_dynamic");
    let code = "# dynamic\nmodule Mocks\n  def version\n    \"1.0.0\"\n  end\nend\n";
    world.release("mocks", "1.0.0", &[("mocks.dzg", code)]);
    members(&world, &[("mocks", "")], &[("mocks", "")]);
    let (out, errors, code) = world.run("app", &["install"]);
    assert_eq!((&*out, code), ("mocks 1.0.0\n", 0));
    assert_eq!(errors.matches("`mocks` 1.0.0 is dynamic").count(), 1);
    assert!(world.lock().contains("dynamic yes"));
}

/// `members` of a downloaded spin means nothing for the project.
#[test]
fn repository_from_git() {
    let world = World::new("members_repository");
    let spinfile = "members \"examples/*\"\nenvironments :development, :test, :production, :demo\n";
    let files = [
        ("Spinfile", spinfile),
        ("examples/one/Spinfile", "spin \"no\", path: \"../no\"\n"),
        ("examples/one/a.dzg", "wrong wrong\n"),
    ];
    world.release("billing", "1.0.0", &files);
    world.app(&[("billing", "")]);
    world.install("billing 1.0.0\n");
    world.runs("1.0.0");
    world.check(&["check"], "");
}

// Patches

/// The code of the method depends on the version.
#[test]
fn patch_of_a_spin_from_git() {
    let world = World::new("patch");
    world.release("http", "1.2.0", &[]);
    world.app(&[("http", "~> 1.2")]);
    let install = |args: &[&str]| {
        let (_, errors, code) = world.run("app", args);
        assert_eq!((&*errors, code), ("", 0));
    };
    install(&["install"]);
    let plain = world.read("app/Spinfile.lock");
    assert!(plain.contains("\nformat 1\n"), "{plain}");
    let patch = "patch Http, until: \"1.4.0\"\n  def version : String\n    \"patched #{original}\"\n  end\nend\n";
    world.save("app/patch.dzg", patch);
    install(&["install"]);
    let lock = world.read("app/Spinfile.lock");
    let code = "\npatch Http.version\n  | def version : String\n  |   \"1.2.0\"\n  | end\n";
    assert_eq!(lock, plain.replace("format 1", "format 2") + code);
    let run = || world.run("app", &["run", "main.dzg"]);
    assert_eq!(run(), ("patched 1.2.0\n".into(), String::new(), 0));

    world.release("http", "1.3.0", &[]);
    install(&["install", "--update"]);
    let (_, errors, code) = run();
    assert_eq!(code, 1);
    assert!(
        errors.starts_with("patch.dzg:2:7: `Http.version` has changed"),
        "{errors}"
    );
    install(&["patch", "http", "Http.version"]);
    assert_eq!(run(), ("patched 1.3.0\n".into(), String::new(), 0));

    world.release("http", "1.4.0", &[]);
    install(&["install", "--update"]);
    let (_, errors, code) = run();
    assert_eq!(code, 1);
    assert!(
        errors.starts_with("patch.dzg:1:20: spin `http` is already 1.4.0"),
        "{errors}"
    );
    // Without the patch the file is like before.
    fs::remove_file(world.path("app/patch.dzg")).unwrap();
    install(&["install"]);
    assert!(world.read("app/Spinfile.lock").contains("\nformat 1\n"));
}
