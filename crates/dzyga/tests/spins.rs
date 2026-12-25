//! Spins from other folders. The `spins` spec.

mod common;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::save_project;

const HTTP: (&str, &str) = (
    "http/http.dzg",
    "module Http\n  # Gets a page.\n  def get(url : String) : String\n    \"page #{url}\"\n  end\nend\n",
);
const USES_HTTP: (&str, &str) = ("app/Spinfile", "spin \"http\", path: \"../http\"\n");
const EMPTY: (&str, &str) = ("http/Spinfile", "");
/// The project `shop` needs `billing`, and `billing` needs `money`.
const CHAIN: [(&str, &str); 5] = [
    ("shop/Spinfile", "spin \"billing\", path: \"../billing\"\n"),
    ("billing/Spinfile", "spin \"money\", path: \"../money\"\n"),
    (
        "billing/billing.dzg",
        "module Billing\n  def bill(cents : Int) : String\n    \"bill #{Money.format(cents)}\"\n  end\nend\n",
    ),
    ("money/Spinfile", "dzyga \"0.1\"\n"),
    (
        "money/money.dzg",
        "module Money\n  COUNT = start\n  struct Coin\n    cents : Int\n  end\n  def start : Int\n    \
         puts \"once\"\n    1\n  end\n  def format(cents : Int) : String\n    \"#{cents} c\"\n  end\nend\n",
    ),
];

fn save(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let files = files.iter().map(|(name, text)| (*name, text.as_bytes()));
    let folder = save_project(&format!("spins_{name}"), &files.collect::<Vec<_>>());
    fs::canonicalize(folder).unwrap()
}

/// The files of `more` stand instead of the ones with the same name.
fn with<'a>(files: &[(&'a str, &'a str)], more: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let old = files
        .iter()
        .filter(|(name, _)| more.iter().all(|(new, _)| new != name));
    old.chain(more).copied().collect()
}

fn run_with(folder: &Path, args: &[&str], input: &str) -> (String, String, i32) {
    let mut process = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .args(args)
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = process.stdin.take().unwrap().write_all(input.as_bytes());
    let out = process.wait_with_output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (
        text(out.stdout),
        text(out.stderr),
        out.status.code().unwrap(),
    )
}

fn run(folder: &Path, args: &[&str]) -> (String, String, i32) {
    run_with(folder, args, "")
}

/// No errors, code 0.
#[track_caller]
fn check(folder: &Path, args: &[&str], expected: &str) {
    let done = run(folder, args);
    assert_eq!(done, (expected.into(), String::new(), 0), "{args:?}");
}

/// First lines of the errors: the place and the text. Nothing was run.
#[track_caller]
fn errors(folder: &Path, args: &[&str]) -> Vec<String> {
    let (out, errors, code) = run(folder, args);
    assert_eq!((out.as_str(), code), ("", 1), "{errors}");
    let is_first = |line: &&str| line.contains(".dzg:") || line.contains("Spinfile:");
    errors.lines().filter(is_first).map(String::from).collect()
}

/// The only error starts with the place and has these words.
#[track_caller]
fn check_error(folder: &Path, args: &[&str], place: &str, words: &[&str]) {
    let errors = errors(folder, args);
    let [error] = &errors[..] else {
        panic!("{errors:#?}");
    };
    assert!(error.starts_with(&format!("{place}: ")), "{error}");
    for word in words {
        assert!(error.contains(word), "no {word:?} in {error}");
    }
}

/// The program `app` with the spin `http` from these files.
#[track_caller]
fn check_app(name: &str, main: &str, http: &str, expected: &str) {
    let files = [
        USES_HTTP,
        EMPTY,
        ("app/main.dzg", main),
        ("http/http.dzg", http),
    ];
    check(&save(name, &files), &["run", "app/main.dzg"], expected);
}

// Files

#[test]
fn spin_of_a_spin() {
    let main = ("shop/main.dzg", "puts Billing.bill(5)\n");
    let folder = save("chain", &with(&CHAIN, &[main]));
    check(&folder, &["run", "shop/main.dzg"], "once\nbill 5 c\n");
}

#[test]
fn spin_for_two() {
    let files = [
        (
            "shop/Spinfile",
            "spin \"billing\", path: \"../billing\"\nspin \"money\", path: \"../money\"\n",
        ),
        ("shop/main.dzg", "puts Billing.bill(5), Money.format(6)\n"),
    ];
    let folder = save("two", &with(&CHAIN, &files));
    let expected = "once\nbill 5 c\n6 c\n";
    check(&folder, &["run", "shop/main.dzg"], expected);
    check(&folder.join("shop"), &["run", "main.dzg"], expected);
}

#[cfg(unix)]
#[test]
fn one_folder_by_different_paths() {
    let files = [
        (
            "shop/Spinfile",
            "spin \"billing\", path: \"../billing\"\nspin \"money\", path: \"../link\"\n",
        ),
        ("shop/main.dzg", "puts Money.format(6)\n"),
    ];
    let folder = save("link", &with(&CHAIN, &files));
    std::os::unix::fs::symlink(folder.join("money"), folder.join("link")).unwrap();
    check(&folder, &["run", "shop/main.dzg"], "once\n6 c\n");
}

/// Its files are not the files of the project around.
#[test]
fn spin_inside_the_project() {
    let files = [
        ("Spinfile", "spin \"json_api\", path: \"libs/json_api\"\n"),
        ("main.dzg", "puts JsonApi::NAME\n"),
        ("libs/json_api/Spinfile", ""),
        (
            "libs/json_api/src/a.dzg",
            "module JsonApi\n  NAME = \"api\"\nend\n",
        ),
    ];
    check(&save("inside", &files), &["run", "main.dzg"], "api\n");
}

// Errors in `Spinfile`

#[test]
fn no_folder() {
    let folder = save("no_folder", &[USES_HTTP, ("app/main.dzg", "puts 1\n")]);
    for args in [&["run", "app/main.dzg"][..], &["check", "app/main.dzg"]] {
        let words = ["there is no folder `../http`"];
        check_error(&folder, args, "app/Spinfile:1:20", &words);
    }
    fs::write(folder.join("http"), "").unwrap();
    let args = ["run", "app/main.dzg"];
    check_error(&folder, &args, "app/Spinfile:1:20", &["no folder"]);
}

#[test]
fn no_spinfile() {
    let folder = save(
        "no_spinfile",
        &[USES_HTTP, HTTP, ("app/main.dzg", "puts 1\n")],
    );
    let args = ["run", "app/main.dzg"];
    check_error(&folder, &args, "app/Spinfile:1:20", &["has no `Spinfile`"]);
}

#[test]
fn circle() {
    let files = [
        ("a/Spinfile", "spin \"b\", path: \"../b\"\n"),
        ("a/main.dzg", "module A\nend\n"),
        ("b/Spinfile", "spin \"c\", path: \"../c\"\n"),
        ("b/b.dzg", "module B\nend\n"),
        ("c/Spinfile", "spin \"a\", path: \"../a\"\n"),
        ("c/c.dzg", "module C\nend\n"),
    ];
    let folder = save("circle", &files);
    let args = ["run", "a/main.dzg"];
    let words = ["in a circle: `a` → `b` → `c` → `a`"];
    check_error(&folder, &args, "c/Spinfile:1:17", &words);
    // The project itself is not in the circle.
    fs::create_dir(folder.join("app")).unwrap();
    fs::write(folder.join("app/Spinfile"), files[0].1).unwrap();
    fs::write(folder.join("app/main.dzg"), "puts 1\n").unwrap();
    let words = ["in a circle: `b` → `c` → `a` → `b`"];
    check_error(&folder, &["run", "app/main.dzg"], "a/Spinfile:1:17", &words);
}

#[test]
fn spin_needs_itself_or_the_project() {
    let main = ("app/main.dzg", "puts 1\n");
    for (name, path, way) in [
        ("http", ".", "`http` → `http`"),
        ("app", "../app", "`app` → `http` → `app`"),
    ] {
        let text = format!("spin \"{name}\", path: \"{path}\"\n");
        let folder = save("itself", &[USES_HTTP, HTTP, main, ("http/Spinfile", &text)]);
        let args = ["run", "app/main.dzg"];
        let place = format!("http/Spinfile:1:{}", 16 + name.len());
        check_error(&folder, &args, &place, &["in a circle", way]);
    }
}

#[test]
fn one_name_for_two_folders() {
    let files = [
        (
            "shop/Spinfile",
            "spin \"money\", path: \"../other\"\nspin \"billing\", path: \"../billing\"\n",
        ),
        ("shop/main.dzg", "puts 1\n"),
        ("other/Spinfile", ""),
        ("other/money.dzg", "module Money\nend\n"),
    ];
    let folder = save("one_name", &with(&CHAIN, &files));
    let words = ["only one spin `money`", "`other`", "`money`"];
    check_error(
        &folder,
        &["run", "shop/main.dzg"],
        "billing/Spinfile:1:6",
        &words,
    );
}

#[test]
fn two_names_for_one_folder() {
    let uses = "spin \"http\", path: \"../http\"\nspin \"web\", path: \"../http\"\n";
    let files = [
        ("app/Spinfile", uses),
        EMPTY,
        HTTP,
        ("app/main.dzg", "puts 1\n"),
    ];
    let folder = save("two_names", &files);
    let args = ["run", "app/main.dzg"];
    check_error(&folder, &args, "app/Spinfile:2:6", &["already spin `http`"]);
}

#[test]
fn error_in_the_spinfile_of_a_spin() {
    let version = ("http/Spinfile", "# a\ndzyga \"0.2\"\n");
    let folder = save(
        "version",
        &[USES_HTTP, HTTP, version, ("app/main.dzg", "puts 1\n")],
    );
    let app = folder.join("app");
    let words = ["only understands 0.1"];
    check_error(&app, &["run", "main.dzg"], "../http/Spinfile:2:7", &words);
}

#[test]
fn file_of_a_spin_that_cannot_be_read() {
    let folder = save(
        "unread",
        &[USES_HTTP, HTTP, EMPTY, ("app/main.dzg", "puts 1\n")],
    );
    fs::write(folder.join("http/bad.dzg"), [0xff, 0xfe]).unwrap();
    let (out, errors, code) = run(&folder, &["run", "app/main.dzg"]);
    let expected = "dzyga: could not read `http/bad.dzg`: it is not UTF-8 text\n";
    assert_eq!((&*out, &*errors, code), ("", expected, 1));
}

// One module

#[test]
fn other_names_at_the_top() {
    let files = [USES_HTTP, HTTP, EMPTY, ("app/main.dzg", "puts 1\n")];
    for code in [
        "def get\nend",
        "class Client\nend",
        "MAX = 1",
        "module Web\nend",
        "macro m()\n  nil\nend",
        "config App\n  size : Int = 1\nend",
        "extend Int as Units\nend",
        "puts 1",
        "enum Color\n  red\nend",
        "use Units",
    ] {
        let text = format!("module Http\nend\n{code}\n");
        let folder = save("other_names", &with(&files, &[("http/a.dzg", &text)]));
        let args = ["run", "app/main.dzg"];
        check_error(&folder, &args, "http/a.dzg:3:1", &["`module Http`"]);
        // On its own it is an ordinary project.
        let (_, errors, _) = run(&folder, &["check", "http/a.dzg"]);
        assert!(!errors.contains("spin"), "{errors}");
    }
}

#[test]
fn module_in_several_files() {
    let extend = "extend Int\n  def twice : Int\n    self * 2\n  end\nend\nmodule Http\n  def size : Int\n    \
                  4.twice\n  end\nend\n";
    let files = [USES_HTTP, HTTP, EMPTY, ("http/b.dzg", extend)];
    let main = ("app/main.dzg", "puts Http.get(\"a\"), Http.size\n");
    let folder = save("parts", &with(&files, &[main]));
    check(&folder, &["run", "app/main.dzg"], "page a\n8\n");
}

#[test]
fn no_module() {
    let files = [USES_HTTP, EMPTY, ("app/main.dzg", "puts 1\n")];
    let folder = save("no_module", &files);
    let args = ["run", "app/main.dzg"];
    check_error(&folder, &args, "app/Spinfile:1:6", &["no `module Http`"]);
}

#[test]
fn spin_on_its_own() {
    let demo = (
        "http/demo.dzg",
        "def show(x : String)\n  puts x\nend\nshow Http.get(\"a\")\n",
    );
    let folder = save("alone", &[HTTP, EMPTY, demo]);
    check(&folder, &["run", "http/demo.dzg"], "page a\n");
}

// Names

#[test]
fn names_of_the_project_in_a_spin() {
    let app = "def format(x : Int) : Int\n  x\nend\nclass User\nend\nLIMIT = 1\n";
    for (code, word) in [
        ("format(5)", "`format`"),
        ("User.new", "`User`"),
        ("::User.new", "`User`"),
        ("LIMIT", "`LIMIT`"),
        ("::LIMIT", "`LIMIT`"),
    ] {
        let http = format!("module Http\n  def f\n    x = {code}\n    puts x\n  end\nend\n");
        let files = [
            USES_HTTP,
            EMPTY,
            ("app/a.dzg", app),
            ("http/http.dzg", &*http),
        ];
        let main = ("app/main.dzg", "Http.f\n");
        let folder = save("hidden", &with(&files, &[main]));
        let found = errors(&folder, &["run", "app/main.dzg"]);
        assert!(found[0].starts_with("http/http.dzg:3:"), "{found:?}");
        assert!(found[0].contains(word), "{found:?}");
    }
}

#[test]
fn decorator_of_the_project_in_a_spin() {
    let http = "module Http\n  class A\n    @log\n    def f\n    end\n  end\nend\n";
    let app = "decorator log\n  around do |call|\n    try call.run\n  end\nend\nputs 1\n";
    let files = [
        USES_HTTP,
        EMPTY,
        ("app/main.dzg", app),
        ("http/http.dzg", http),
    ];
    let folder = save("decorator", &files);
    let args = ["run", "app/main.dzg"];
    let words = ["there is no decorator `log`"];
    check_error(&folder, &args, "http/http.dzg:3:6", &words);
}

#[test]
fn spin_that_is_not_in_spinfile() {
    let advice = "add `spin \"money\"` to `Spinfile`";
    for (code, place) in [
        ("puts Money.format(5)", "1:6"),
        ("puts ::Money.format(5)", "1:6"),
        ("def f(x : Money::Coin)\nend", "1:11"),
        ("class A < Money::Coin\nend", "1:11"),
        ("class A\n  include Money::Named\nend", "2:11"),
        ("x = Money::COUNT", "1:5"),
    ] {
        let code = format!("{code}\n");
        let folder = save("transitive", &with(&CHAIN, &[("shop/main.dzg", &code)]));
        let place = format!("shop/main.dzg:{place}");
        check_error(&folder, &["run", "shop/main.dzg"], &place, &[advice]);
    }
    // One spin does not see another one either.
    let files = [
        (
            "shop/Spinfile",
            "spin \"money\", path: \"../money\"\nspin \"billing\", path: \"../billing\"\n",
        ),
        ("shop/main.dzg", "puts 1\n"),
        ("billing/Spinfile", ""),
    ];
    let folder = save("neighbor", &with(&CHAIN, &files));
    let words = ["add `spin \"money\"` to the `Spinfile` of `billing`"];
    let args = ["run", "shop/main.dzg"];
    check_error(&folder, &args, "billing/billing.dzg:3:13", &words);
}

#[test]
fn spin_from_the_top() {
    let main = "module Shop\n  module Http\n  end\n  def show : String\n    ::Http.get(\"a\")\n  end\nend\n\
                puts Shop.show\n";
    check_app("top", main, HTTP.1, "page a\n");
}

#[test]
fn name_of_a_spin_is_taken() {
    for code in [
        "module Http\nend",
        "class Http\nend",
        "Http = 1",
        "enum Http\n  a\nend",
    ] {
        let main = format!("x = 1\n{code}\nputs x\n");
        let files = [USES_HTTP, HTTP, EMPTY, ("app/main.dzg", &*main)];
        let folder = save("taken", &files);
        let errors = errors(&folder, &["run", "app/main.dzg"]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].starts_with("app/main.dzg:2:"), "{errors:?}");
        assert!(
            errors[0].contains("the module of spin `http`"),
            "{errors:?}"
        );
    }
    // Even if only another spin needs it.
    let main = ("shop/main.dzg", "module Money\nend\n");
    let folder = save("taken_far", &with(&CHAIN, &[main]));
    let words = ["the module of spin `money`"];
    check_error(
        &folder,
        &["run", "shop/main.dzg"],
        "shop/main.dzg:1:8",
        &words,
    );
}

#[test]
fn types_mixins_and_errors_of_a_spin() {
    let http = "module Http\n  class Client\n    def ask : String\n      \"client\"\n    end\n  end\n  \
                mixin Named\n    def name : String\n      \"named\"\n    end\n  end\n  \
                error Timeout\n    after : Int\n  end\n  enum Way\n    fast\n    slow\n  end\n  \
                def fail : Int raises Timeout\n    raise Timeout.new(after: 5)\n  end\nend\n";
    let main = "class Mine < Http::Client\n  include Http::Named\nend\nextend Http::Client\n  \
                def twice : String\n    \"#{ask}#{ask}\"\n  end\nend\nputs Mine.new.ask, Mine.new.name, \
                Mine.new.twice\nbegin\n  try Http.fail\nrescue e : Http::Timeout\n  puts e.after\nend\n\
                way = Http::Way.slow\ncase way\nin :fast\n  puts 1\nin :slow\n  puts 2\nend\n";
    check_app("types", main, http, "client\nnamed\nclientclient\n5\n2\n");
}

// Macros and settings

const ROUTES: &str = "module Http\n  mixin Routes\n    macro get(path)\n      quote\n        def path : String\n          \
                      $path\n        end\n      end\n    end\n    macro load(file)\n      text = File.read!(file.value)\n      \
                      quote\n        def lines : String\n          $text\n        end\n      end\n    end\n  end\n  \
                      class Own\n    include Routes\n    load \"list.txt\"\n  end\nend\n";

#[test]
fn macro_of_a_spin() {
    // The function of the project does not take the name of the macro.
    let main = "def get(x : Int) : Int\n  x\nend\nclass App\n  include Http::Routes\n  get \"/\"\nend\n\
                puts App.new.path, get(5)\n";
    let files = [
        USES_HTTP,
        EMPTY,
        ("app/main.dzg", main),
        ("http/http.dzg", ROUTES),
    ];
    let list = ("http/list.txt", "spin");
    let folder = save("macro", &with(&files, &[list]));
    check(&folder, &["run", "app/main.dzg"], "/\n5\n");
    let (out, errors, code) = run(&folder, &["expand", "app/main.dzg"]);
    assert_eq!((&*errors, code), ("", 0));
    assert!(out.contains("def path : String\n    \"/\"\n"), "{out}");
}

#[test]
fn macro_of_the_project_is_not_in_a_spin() {
    let http = "module Http\n  def twice(x : Int) : Int\n    x * 2\n  end\n  def f : Int\n    twice(4)\n  end\nend\n";
    let main = "macro twice(x)\n  quote\n    puts $x\n    puts $x\n  end\nend\ntwice(Http.f)\n";
    check_app("app_macro", main, http, "8\n8\n");
}

#[test]
fn file_for_a_macro() {
    let main = "class App\n  include Http::Routes\n  load \"list.txt\"\nend\nputs App.new.lines, \
                Http::Own.new.lines\n";
    let test = "test \"files\" do\n  assert App.new.lines == \"app\"\n  assert Http::Own.new.lines == \"spin\"\nend\n";
    let files = [
        USES_HTTP,
        EMPTY,
        ("app/main.dzg", main),
        ("http/http.dzg", ROUTES),
        ("app/list.txt", "app"),
        ("http/list.txt", "spin"),
        ("app/b_test.dzg", test),
    ];
    let main = &main.replace("puts App.new.lines, Http::Own.new.lines\n", "");
    let folder = save("macro_file", &files);
    check(&folder, &["run", "app/main.dzg"], "app\nspin\n");
    fs::write(folder.join("app/main.dzg"), main).unwrap();
    let out = run(&folder, &["test", "app/b_test.dzg"]);
    assert!(out.0.ends_with("Tests: 1, all passed\n"), "{out:?}");
}

#[test]
fn environments_of_a_spin() {
    let spinfile = "environments :development, :test, :staging, :production\n";
    let http = "module Http\n  config Settings\n    size : Int = 1\n    on :staging\n      size = 2\n    end\n  end\n  \
                def size : Int\n    Settings.size\n  end\nend\n";
    let files = [
        USES_HTTP,
        ("http/Spinfile", spinfile),
        ("http/http.dzg", http),
        ("app/main.dzg", "puts Http.size\n"),
    ];
    let folder = save("environments", &files);
    check(&folder, &["run", "app/main.dzg"], "1\n");
    let (out, errors, code) = run(&folder, &["config", "app/main.dzg"]);
    assert_eq!((&*errors, code), ("", 0));
    assert!(out.contains("size"), "{out}");
    // The project has its own list.
    let app = "config Mine\n  size : Int = 1\n  on :staging\n    size = 2\n  end\nend\n";
    fs::write(folder.join("app/main.dzg"), app).unwrap();
    let args = ["run", "app/main.dzg"];
    check_error(&folder, &args, "app/main.dzg:3:6", &["`:staging`"]);
}

// Tests

const TESTED: &str = "module Http\n  # Gets.\n  #\n  #   Http.get(\"a\")  # => \"page a\"\n  \
                      def get(url : String) : String\n    \"page #{url}\"\n  end\n  class User\n    name : String\n  end\n\
                      end\nfactory Http::User do\n  name = \"Ann\"\nend\ntest_setup do\n  before do\n    puts \"setup\"\n  end\n\
                      end\ntest \"one\" do\n  assert build(Http::User).name == \"Ann\"\nend\n\
                      describe \"two\" do\n  it \"gets\" do\n    assert Http.get(\"b\") == \"page b\"\n  end\nend\n";

#[test]
fn tests_of_a_spin() {
    let test = "test \"app\" do\n  assert Http.get(\"a\") == \"page a\"\nend\n";
    let files = [
        USES_HTTP,
        EMPTY,
        ("http/http.dzg", TESTED),
        ("app/a_test.dzg", test),
    ];
    let folder = save("tests", &files);
    check(
        &folder.join("app"),
        &["test"],
        "a_test.dzg\n  ✓ app\n\nTests: 1, all passed\n",
    );
    let (out, errors, code) = run(&folder.join("http"), &["test"]);
    assert_eq!((&*errors, code), ("", 0), "{out}");
    assert!(out.ends_with("Tests: 3, all passed\n"), "{out}");
}

#[test]
fn contracts_of_a_spin() {
    let http =
        "module Http\n  def size(n : Int) : Int\n    ensures result == 0\n    n\n  end\nend\n";
    let main = "def one(n : Int) : Int\n  ensures result == n\n  n\nend\n";
    let files = [
        USES_HTTP,
        EMPTY,
        ("http/http.dzg", http),
        ("app/main.dzg", main),
    ];
    let folder = save("contracts", &files);
    check(
        &folder.join("app"),
        &["test"],
        "main.dzg\n  ✓ contract one\n\nTests: 1, all passed\n",
    );
    let (out, errors, code) = run(&folder.join("http"), &["test"]);
    assert_eq!((&*errors, code), ("", 1), "{out}");
    assert!(out.contains("broken by: Http.size("), "{out}");
}

#[test]
fn stub_of_a_function_of_a_spin() {
    let test = "test \"stub\" do\n  stub Money.format(cents : Int) : String\n    \"x\"\n  end\n  \
                assert Billing.bill(1) == \"bill x\"\n  assert Money.format(1) == \"x\"\nend\n";
    let uses = "spin \"billing\", path: \"../billing\"\nspin \"money\", path: \"../money\"\n";
    let files = [("shop/a_test.dzg", test), ("shop/Spinfile", uses)];
    let folder = save("stub", &with(&CHAIN, &files));
    let (out, errors, code) = run(&folder.join("shop"), &["test"]);
    assert_eq!((&*errors, code), ("", 0), "{out}");
}

// Commands

#[test]
fn error_in_a_spin() {
    let wrong = "module Http\n  def get : Int\n    \"a\"\n  end\nend\n";
    let files = [
        USES_HTTP,
        EMPTY,
        ("http/get.dzg", wrong),
        ("app/main.dzg", "puts 1\n"),
    ];
    let app = save("wrong_type", &files).join("app");
    for args in [&["check"][..], &["check", "main.dzg"], &["run", "main.dzg"]] {
        check_error(&app, args, "../http/get.dzg:3:5", &["Int", "String"]);
    }
}

#[test]
fn only_own_code_in_lists() {
    let http = "module Http\n  def size(x : String) : Int\n    x.to_i!\n  end\nend\n";
    let main = "# Doubles.\ndef own(x : String) : Int\n  x.to_i! * Http.size(x)\nend\n";
    let files = [
        USES_HTTP,
        EMPTY,
        ("http/http.dzg", http),
        ("app/own.dzg", main),
    ];
    let app = save("only_own", &files).join("app");
    check(&app, &["check"], "own.dzg:3:5: to_i!\n");
    check(&app, &["check", "--docs"], "");
    let (json, errors, code) = run(&app, &["doc", "--json"]);
    assert_eq!((&*errors, code), ("", 0));
    assert!(
        json.contains("\"own\"") && !json.contains("\"Http"),
        "{json}"
    );
    let (_, errors, code) = run(&app, &["doc", "--html", "-o", "site"]);
    assert_eq!((&*errors, code), ("", 0));
    assert!(!app.join("site/Http.html").exists());
}

#[test]
fn description_from_a_spin() {
    let app = save(
        "doc",
        &[USES_HTTP, EMPTY, HTTP, ("app/main.dzg", "puts 1\n")],
    )
    .join("app");
    let (out, errors, code) = run(&app, &["doc", "Http.get"]);
    assert_eq!((&*errors, code), ("", 0));
    assert!(
        out.starts_with("Http.get(url : String) : String\n\nGets a page.\n"),
        "{out}"
    );
    assert!(out.contains("../http/http.dzg:3"), "{out}");
}

#[test]
fn console() {
    let app = save("console", &[USES_HTTP, EMPTY, HTTP]).join("app");
    let input = "Http.get(\"a\")\n::Http.get(\"b\")\nmodule Http\nend\nHttp.get(\"c\")\n";
    let (out, errors, code) = run_with(&app, &["console"], input);
    assert_eq!(out, "=> \"page a\"\n=> \"page b\"\n=> \"page c\"\n");
    assert!(
        errors.starts_with("(console 3):1:8: `Http` is the module of spin"),
        "{errors}"
    );
    assert_eq!(code, 0);
}

/// Only the one of the project is read.
#[test]
fn env_file_of_a_spin() {
    let http = "module Http\n  config Settings\n    size : Int = env(\"HTTP_SIZE\", default: 1)\n  end\n  \
                def size : Int\n    Settings.size\n  end\nend\n";
    let files = [
        USES_HTTP,
        EMPTY,
        ("http/http.dzg", http),
        ("http/.env", "HTTP_SIZE=2\n"),
        ("app/main.dzg", "puts Http.size\n"),
    ];
    let folder = save("env", &files);
    check(&folder, &["run", "app/main.dzg"], "1\n");
    fs::write(folder.join("app/.env"), "HTTP_SIZE=3\n").unwrap();
    check(&folder, &["run", "app/main.dzg"], "3\n");
}

/// `# dynamic` files and `debugger` work in a spin as in a project.
#[test]
fn dynamic_file_and_debugger_in_a_spin() {
    let http = "# dynamic\nmodule Http\n  def get(x) : Int\n    debugger\n    x\n  end\nend\n";
    let main = ("app/main.dzg", "puts Http.get!(5)\n");
    let files = [USES_HTTP, EMPTY, ("http/http.dzg", http), main];
    let folder = save("dynamic", &files);
    let args = ["run", "app/main.dzg"];
    let (out, errors, code) = run_with(&folder, &args, "x + 1\ncontinue\n");
    assert_eq!((&*out, code), ("5\n", 0), "{errors}");
    assert!(errors.contains("http/http.dzg:4"), "{errors}");
    assert!(errors.contains("=> 6"), "{errors}");
}

// `allow_dynamic`

const DYNAMIC_HTTP: (&str, &str) = (
    "http/http.dzg",
    "# dynamic\nmodule Http\n  def get(x) : String\n    x\n  end\nend\n",
);

#[test]
fn dynamic_spin_is_not_allowed() {
    let main = ("app/main.dzg", "puts Http.get!(\"a\")\n");
    let uses = |command: &str| format!("{command}\n{}", USES_HTTP.1);
    let banned = uses("allow_dynamic false");
    let test = ("app/tests/a.dzg", "test \"a\" do\n  assert 1 == 1\nend\n");
    let files = [("app/Spinfile", &*banned), main, test, EMPTY, DYNAMIC_HTTP];
    let folder = save("no_dynamic", &files);
    let words = [
        "`http` is dynamic",
        "`allow_dynamic false, except: [\"http\"]`",
    ];
    for command in ["run", "check", "test", "build", "expand", "config"] {
        check_error(
            &folder,
            &[command, "app/main.dzg"],
            "http/http.dzg:1:1",
            &words,
        );
    }
    check_error(
        &folder.join("app"),
        &["test"],
        "../http/http.dzg:1:1",
        &words,
    );
    let spinfile = folder.join("app/Spinfile");
    let run = ["run", "app/main.dzg"];
    fs::write(&spinfile, uses("allow_dynamic false, except: [\"http\"]")).unwrap();
    check(&folder, &run, "a\n");
    fs::write(&spinfile, uses("allow_dynamic false, except: [\"htp\"]")).unwrap();
    let words = ["the program has no spin `htp`"];
    check_error(&folder, &run, "app/Spinfile:1:31", &words);
}

#[test]
fn own_dynamic_files_and_tests_of_a_spin() {
    let banned = format!("allow_dynamic false\n{}", USES_HTTP.1);
    let files = [
        ("app/Spinfile", &*banned),
        ("app/main.dzg", "puts Http.get(own!(\"a\").as(String))\n"),
        ("app/own.dzg", "# dynamic\ndef own(x) : String\n  x\nend\n"),
        EMPTY,
        HTTP,
        (
            "http/tests/a.dzg",
            "# dynamic\ntest \"a\" do\n  assert Http.get(\"a\") == \"page a\"\nend\n",
        ),
    ];
    let folder = save("own_dynamic", &files);
    check(&folder, &["run", "app/main.dzg"], "page a\n");
}

/// Only the `Spinfile` of the project decides.
#[test]
fn allow_dynamic_in_a_spin() {
    let banned = "allow_dynamic false\nspin \"http\", path: \"../http\"\n";
    let files = [
        ("app/Spinfile", "spin \"billing\", path: \"../billing\"\n"),
        ("app/main.dzg", "puts Billing.bill\n"),
        ("billing/Spinfile", banned),
        (
            "billing/billing.dzg",
            "module Billing\n  def bill : String\n    Http.get!(\"a\").as(String)\n  end\nend\n",
        ),
        EMPTY,
        DYNAMIC_HTTP,
    ];
    let folder = save("ban_in_spin", &files);
    check(&folder, &["run", "app/main.dzg"], "a\n");
}
