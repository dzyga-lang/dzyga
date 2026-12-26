//! Macros in modules, `use` with a module and names from `quote`. The `module-macros` spec and
//! what it changes in `macros`, `spins` and `extensions`.

mod common;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::save_project;

/// The spin with tests in the style of RSpec.
const SPEC: &str = "\
module Spec
  macro describe(name, &body)
    quote
      $body
    end
  end

  # Makes one test.
  macro it(name, &body)
    quote
      test \"#{$name}\" do
        $body
      end
    end
  end

  macro twice(x)
    quote
      $x * 2
    end
  end

  def format(x : Int) : String
    \"spec #{x}\"
  end
end
";
const USES_SPEC: (&str, &str) = ("app/Spinfile", "spin \"spec\", path: \"../spec\"\n");
const EMPTY: (&str, &str) = ("spec/Spinfile", "");
const USES_BOTH: (&str, &str) = (
    "app/Spinfile",
    "spin \"spec\", path: \"../spec\"\nspin \"bdd\", path: \"../bdd\"\n",
);
const EMPTY_BDD: (&str, &str) = ("bdd/Spinfile", "");

/// The folder of the program `app`. It has the spin `spec` if there is no other `Spinfile` among
/// the files.
fn save(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let ready = [USES_SPEC, EMPTY, ("spec/spec.dzg", SPEC)];
    let old = ready
        .iter()
        .filter(|(name, _)| files.iter().all(|(new, _)| new != name));
    let files = old.chain(files);
    let files = files.map(|(name, text)| (*name, text.as_bytes()));
    let folder = save_project(&format!("module_{name}"), &files.collect::<Vec<_>>());
    fs::canonicalize(folder).unwrap().join("app")
}

/// A program without spins.
fn save_own(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let files = files.iter().map(|(name, text)| (*name, text.as_bytes()));
    let files = files.chain([("Spinfile", &b""[..])]);
    let folder = save_project(&format!("module_{name}"), &files.collect::<Vec<_>>());
    fs::canonicalize(folder).unwrap()
}

/// `SPEC` with more code in the module.
fn spec_with(code: &str) -> String {
    let start = SPEC.strip_suffix("end\n").unwrap();
    format!("{start}\n{code}end\n")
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

/// No errors, code 0.
#[track_caller]
fn check(folder: &Path, args: &[&str], expected: &str) {
    let done = run_with(folder, args, "");
    assert_eq!(done, (expected.into(), String::new(), 0), "{args:?}");
}

/// The program prints this.
#[track_caller]
fn check_run(name: &str, files: &[(&str, &str)], expected: &str) {
    check(&save(name, files), &["run", "main.dzg"], expected);
}

/// All these tests of the program pass, and there are no others.
#[track_caller]
fn check_tests(folder: &Path, file: &str, names: &[&str]) {
    let (out, errors, code) = run_with(folder, &["test", file], "");
    assert_eq!((errors.as_str(), code), ("", 0), "{out}");
    let passed = out
        .lines()
        .filter_map(|line| line.trim().strip_prefix("✓ "));
    assert_eq!(passed.collect::<Vec<_>>(), names, "{out}");
}

/// First lines of the errors: the place and the text. Nothing was run.
#[track_caller]
fn errors(folder: &Path, args: &[&str]) -> Vec<String> {
    let (out, errors, code) = run_with(folder, args, "");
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

/// The program `main.dzg` has the only error.
#[track_caller]
fn check_wrong(name: &str, files: &[(&str, &str)], place: &str, words: &[&str]) {
    check_error(&save(name, files), &["check", "main.dzg"], place, words);
}

const SHOP: &str = "\
module Shop
  macro twice(x)
    quote
      $x * 2
    end
  end
  def one : Int
    twice(4)
  end
  struct Item
    def two : Int
      twice(5)
    end
  end
  module Deep
    def three : Int
      twice(6)
    end
  end
end
";

// A macro in a module

#[test]
fn inside_the_module() {
    let main = "puts Shop.one, Shop::Item.new.two, Shop::Deep.three, Shop.four\n";
    let part = "module Shop\n  def four : Int\n    twice(7)\n  end\nend\n";
    let files = [
        ("main.dzg", main),
        ("shop.dzg", SHOP),
        ("lib/part.dzg", part),
    ];
    check(
        &save_own("inside", &files),
        &["run", "main.dzg"],
        "8\n10\n12\n14\n",
    );
}

#[test]
fn module_and_file() {
    let main = format!(
        "macro twice(x)\n  quote\n    $x * 100\n  end\nend\n{SHOP}\
         puts Shop.one, twice(1)\n"
    );
    let folder = save_own("and_file", &[("main.dzg", &main)]);
    check(&folder, &["run", "main.dzg"], "8\n100\n");
}

#[test]
fn closest_module() {
    let main = "\
module A
  macro name
    quote
      \"far\"
    end
  end
  module B
    macro name
      quote
        \"near\"
      end
    end
    def show : String
      name()
    end
  end
  mixin Named
    macro name
      quote
        \"mixin\"
      end
    end
  end
  class C
    include Named
    def show : String
      name()
    end
  end
  def show : String
    name()
  end
end
puts A.show, A::B.show, A::C.new.show
";
    let folder = save_own("closest", &[("main.dzg", main)]);
    check(&folder, &["run", "main.dzg"], "far\nnear\nmixin\n");
}

#[test]
fn name_is_taken_in_the_module() {
    let other = "module Shop\n  macro twice(x)\n  end\nend\n";
    let files = [("main.dzg", "puts 1\n"), ("a.dzg", SHOP), ("b.dzg", other)];
    let folder = save_own("taken", &files);
    check_error(&folder, &["check", "main.dzg"], "b.dzg:2:9", &["`twice`"]);
    let other = "module Shop\n  def twice(x : Int) : Int\n    x\n  end\nend\n";
    let files = [("main.dzg", "puts 1\n"), ("a.dzg", SHOP), ("b.dzg", other)];
    let folder = save_own("taken_def", &files);
    check_error(&folder, &["check", "main.dzg"], "a.dzg:2:9", &["`twice`"]);
}

#[test]
fn outside_without_a_name() {
    let files = [("main.dzg", "puts twice(4)\n"), ("shop.dzg", SHOP)];
    let folder = save_own("outside", &files);
    let words = &["`twice`", "`use Shop`", "`Shop.twice`"];
    check_error(&folder, &["check", "main.dzg"], "main.dzg:1:6", words);
}

// Words of tests

#[test]
fn words_of_the_language() {
    for (word, params) in [
        ("test", "name, &body"),
        ("assert", "x"),
        ("stub", "x"),
        ("test_setup", "&body"),
        ("puts", "x"),
    ] {
        let main = format!("module Spec\n  macro {word}({params})\n  end\nend\n");
        let folder = save_own("words", &[("main.dzg", &main)]);
        let name = format!("`{word}`");
        check_error(&folder, &["check", "main.dzg"], "main.dzg:2:9", &[&name]);
    }
}

#[test]
fn every_word_that_a_macro_can_be_called() {
    for word in [
        "describe",
        "context",
        "it",
        "let",
        "before",
        "after",
        "around",
        "shared_examples",
        "it_behaves_like",
        "should",
        "matcher",
        "factory",
    ] {
        let main = format!(
            "use Words\nmodule Words\n  macro {word}(x)\n    quote\n      \"{word} #{{$x}}\"\n    \
             end\n  end\n  def inside : String\n    {word}(1)\n  end\nend\n\
             puts {word}(2), Words.{word}(3), Words.inside\n"
        );
        let folder = save_own("each_word", &[("main.dzg", &main)]);
        let expected = format!("{word} 2\n{word} 3\n{word} 1\n");
        check(&folder, &["run", "main.dzg"], &expected);
    }
}

#[test]
fn word_outside_a_module() {
    let main = "macro describe(name, &body)\nend\n";
    let folder = save_own("word_file", &[("main.dzg", main)]);
    check_error(
        &folder,
        &["check", "main.dzg"],
        "main.dzg:1:7",
        &["`describe`", "module"],
    );
    let main = "mixin Dsl\n  macro describe(name, &body)\n  end\nend\n";
    let folder = save_own("word_mixin", &[("main.dzg", main)]);
    check_error(
        &folder,
        &["check", "main.dzg"],
        "main.dzg:2:9",
        &["`describe`", "module"],
    );
}

#[test]
fn file_with_use_and_without() {
    let text = "class Account\nend\n";
    let tests = "describe Account do\n  it \"works\" do\n    assert true\n  end\nend\n";
    let with_use = format!("use Spec\n{tests}");
    let files = [
        ("app/account.dzg", text),
        ("app/a.dzg", &with_use),
        ("app/b.dzg", tests),
    ];
    let folder = save("words_in_files", &files);
    let (out, errors, code) = run_with(&folder, &["test"], "");
    assert_eq!((errors.as_str(), code), ("", 0), "{out}");
    let expected = "a.dzg\n  ✓ works\nb.dzg\n  Account\n    ✓ works\n\nTests: 2, all passed\n";
    assert_eq!(out, expected);
}

// Full names

const ACCOUNT: (&str, &str) = ("app/account.dzg", "class Account\nend\n");

#[test]
fn full_name_with_a_block() {
    let tests = "Spec.describe Account do\n  Spec.it \"works\" do\n    assert true\n  end\nend\n";
    let folder = save("full_block", &[ACCOUNT, ("app/a.dzg", tests)]);
    check_tests(&folder, "a.dzg", &["works"]);
}

#[test]
fn full_name_everywhere() {
    let main = "\
module Shop
  def a : Int
    ::Spec.twice(1)
  end
end
def b(x : Int = Spec.twice(2)) : Int
  x
end
c = Spec.twice 3
if Spec.twice(4) == 8
  puts Shop.a, b, c, \"in #{Spec.twice(5)}\", [Spec.twice(6)], Spec.twice(7) + 1
end
puts [1, 2].map { |x| Spec.twice(x) }
";
    let expected = "2\n4\n6\nin 10\n[12]\n15\n[2, 4]\n";
    check_run("full_everywhere", &[("app/main.dzg", main)], expected);
}

#[test]
fn full_name_with_a_string() {
    let spec = spec_with(
        "  macro sql(text)\n    line = \"#{text.values.size} #{text.parts.join(\"?\")}\"\n    \
         quote\n      $line\n    end\n  end\n",
    );
    let main = "id = 5\nputs Spec.sql\"id = #{id}\"\n";
    let files = [("spec/spec.dzg", &*spec), ("app/main.dzg", main)];
    check_run("full_string", &files, "1 id = ?\n");
}

#[test]
fn full_name_in_a_class() {
    let main = "\
module Web
  macro route(path)
    quote
      def handle : String
        $path
      end
    end
  end
end
class App
  Web.route \"/hi\"
end
puts App.new.handle
";
    let folder = save_own("full_class", &[("main.dzg", main)]);
    check(&folder, &["run", "main.dzg"], "/hi\n");
    let main = "module Web\nend\nclass App\n  Web.route \"/hi\"\nend\n";
    let folder = save_own("full_class_no", &[("main.dzg", main)]);
    let errors = errors(&folder, &["check", "main.dzg"]);
    assert!(errors[0].starts_with("main.dzg:4:3: "), "{errors:?}");
}

#[test]
fn word_in_a_block_of_a_full_name() {
    let tests = "Spec.describe Account do\n  it \"works\" do\n    assert true\n  end\nend\n";
    let folder = save("word_in_block", &[ACCOUNT, ("app/a.dzg", tests)]);
    check_error(
        &folder,
        &["test", "a.dzg"],
        "a.dzg:2:3",
        &["`it`", "`Spec.it`", "`use Spec`"],
    );
}

#[test]
fn no_macro_with_this_name() {
    let tests = "Spec.descrbe Account do\n  Spec.it \"works\" do\n    assert true\n  end\nend\n";
    let folder = save("typo", &[ACCOUNT, ("app/a.dzg", tests)]);
    check_error(
        &folder,
        &["test", "a.dzg"],
        "a.dzg:1:6",
        &["`descrbe`", "`Spec.describe`"],
    );
}

#[test]
fn macro_of_a_mixin_has_no_full_name() {
    let spec = "module Spec\n  mixin Dsl\n    macro checks(name)\n      quote\n        1\n      \
                end\n    end\n  end\nend\n";
    for (call, place) in [
        ("Spec.checks \"a\"", "main.dzg:1:6"),
        ("Spec::Dsl.checks \"a\"", "main.dzg:1:11"),
    ] {
        let files = [("spec/spec.dzg", spec), ("app/main.dzg", call)];
        let words = &["`checks`", "`include Spec::Dsl`"];
        check_wrong("mixin_full", &files, place, words);
    }
}

#[test]
fn own_module_with_the_same_name() {
    let main = "\
module Shop
  module Spec
    def twice(x : Int) : Int
      0
    end
  end
  def a : Int
    ::Spec.twice(4)
  end
  def b : Int
    Spec.twice(4)
  end
end
puts Shop.a, Shop.b
";
    check_run("own_module", &[("app/main.dzg", main)], "8\n0\n");
}

// `use`

#[test]
fn only_macros() {
    let main = "use Spec\nputs twice(2)\nputs format(1)\n";
    check_wrong(
        "only_macros",
        &[("app/main.dzg", main)],
        "main.dzg:3:6",
        &["`format`"],
    );
}

#[test]
fn use_is_anywhere_in_its_file() {
    let main = "puts twice(2)\nuse ::Spec\n";
    check_run("use_below", &[("app/main.dzg", main)], "4\n");
}

#[test]
fn another_file() {
    let test = "it \"works\" do\n  assert true\nend\n";
    let with_use = format!("use Spec\n{test}");
    let files = [("app/tests/a.dzg", &*with_use), ("app/tests/b.dzg", test)];
    let folder = save("another_file", &files);
    check_error(&folder, &["test"], "tests/b.dzg:1:1", &["`it`"]);
}

#[test]
fn own_module() {
    let test = "use Spec\nit \"works\" do\n  assert twice(2) == 4\nend\n";
    let folder = save("own", &[("spec/tests/a.dzg", test)]);
    let spec = folder.parent().unwrap().join("spec");
    check_tests(&spec, "tests/a.dzg", &["works"]);
}

#[test]
fn nested_module() {
    let spec = "module Spec\n  macro it(name)\n  end\n  module Matchers\n    macro have(x)\n      \
                quote\n        $x + 1\n      end\n    end\n  end\nend\n";
    let main =
        "use Spec::Matchers\nputs have(1), Spec::Matchers.have(2), ::Spec::Matchers.have(3)\n";
    let files = [("spec/spec.dzg", spec), ("app/main.dzg", main)];
    check_run("nested", &files, "2\n3\n4\n");
    let main = "use Spec\nputs have(1)\n";
    let files = [("spec/spec.dzg", spec), ("app/main.dzg", main)];
    check_wrong("nested_no", &files, "main.dzg:2:6", &["`have`"]);
}

#[test]
fn use_without_macros() {
    let closed = "module Http\n  internal macro a(x)\n  end\nend\n";
    for http in ["module Http\nend\n", closed] {
        let files = [
            ("app/Spinfile", "spin \"http\", path: \"../http\"\n"),
            ("http/Spinfile", ""),
            ("http/http.dzg", http),
            ("app/main.dzg", "use Http\nputs 1\n"),
        ];
        check_wrong("no_macros", &files, "main.dzg:1:5", &["`Http`", "macros"]);
    }
}

#[test]
fn use_of_something_else() {
    let main = "use Shop\nclass Shop\nend\n";
    let folder = save_own("use_class", &[("main.dzg", main)]);
    check_error(
        &folder,
        &["check", "main.dzg"],
        "main.dzg:1:5",
        &["a class"],
    );
    for path in ["Shp", "Shop::Web", "Web::Shop"] {
        let main = format!("use {path}\n{SHOP}");
        let folder = save_own("use_unknown", &[("main.dzg", &main)]);
        check_error(&folder, &["check", "main.dzg"], "main.dzg:1:5", &["no "]);
    }
}

const BILLING: [(&str, &str); 3] = [
    ("app/Spinfile", "spin \"billing\", path: \"../billing\"\n"),
    ("billing/Spinfile", "spin \"spec\", path: \"../spec\"\n"),
    (
        "billing/billing.dzg",
        "module Billing\n  macro checks\n    quote\n      Spec.it \"works\" do\n        \
         assert ::Spec.format(1) == Spec.format(1)\n      end\n    end\n  end\nend\n",
    ),
];

#[test]
fn spin_that_is_not_in_the_spinfile() {
    for main in [
        "use Spec\n",
        "use Spec::Deep\n",
        "Spec.it \"works\" do\nend\n",
    ] {
        let mut files = BILLING.to_vec();
        files.push(("app/main.dzg", main));
        let folder = save("hidden", &files);
        let errors = errors(&folder, &["check", "main.dzg"]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("`spin \"spec\"`"), "{errors:?}");
    }
}

#[test]
fn use_twice() {
    for second in ["Spec", "::Spec"] {
        let main = format!("use Spec\nuse {second}\nputs 1\n");
        let files = [("app/main.dzg", &*main)];
        check_wrong("use_twice", &files, "main.dzg:2:5", &["already"]);
    }
}

#[test]
fn extra_use() {
    check_run(
        "extra_use",
        &[("app/main.dzg", "use Spec\nputs 1\n")],
        "1\n",
    );
}

#[test]
fn use_in_a_wrong_place() {
    for around in [
        "module A",
        "class A",
        "def f",
        "test \"a\" do",
        "describe Account do",
        "test_setup do",
        "if true",
        "[1].each do |x|",
    ] {
        let main = format!("{around}\n  use Spec\nend\n");
        let files = [ACCOUNT, ("app/main.dzg", &*main)];
        check_error(
            &save("use_place", &files),
            &["check", "main.dzg"],
            "main.dzg:2:3",
            &[],
        );
    }
}

#[test]
fn use_in_a_spinfile() {
    let spinfile = "spin \"spec\", path: \"../spec\"\nuse Spec\n";
    let files = [("app/Spinfile", spinfile), ("app/main.dzg", "puts 1\n")];
    check_wrong("use_spinfile", &files, "Spinfile:2:1", &["`spin`"]);
}

#[test]
fn file_with_test_setup() {
    let setup = "use Spec\ntest_setup do\n  before do\n    puts twice(4)\n  end\nend\n";
    let test = "test \"a\" do\n  assert true\nend\n";
    let files = [("app/tests/setup.dzg", setup), ("app/tests/a.dzg", test)];
    let (out, errors, code) = run_with(&save("setup", &files), &["test"], "");
    assert_eq!((errors.as_str(), code), ("", 0), "{out}");
    assert!(out.contains("8\n"), "{out}");
    let test = "test \"a\" do\n  assert twice(4) == 8\nend\n";
    let files = [("app/tests/setup.dzg", setup), ("app/tests/a.dzg", test)];
    let folder = save("setup_no", &files);
    check_error(&folder, &["test"], "tests/a.dzg:2:10", &["`twice`"]);
}

#[test]
fn use_from_a_macro() {
    let main = "macro setup\n  quote\n    use Spec\n  end\nend\nputs 1\n";
    let files = [("app/main.dzg", main)];
    check_wrong("use_quote", &files, "main.dzg:3:5", &["`use`"]);
}

// Whose name is more important

#[test]
fn own_macro_and_function() {
    let spec = spec_with(
        "  macro shout(x)\n    quote\n      \"spec #{$x}\"\n    end\n  end\n  \
         macro context(x)\n    quote\n      0\n    end\n  end\n",
    );
    let own = "macro shout(x)\n  quote\n    \"own #{$x}\"\n  end\nend\n\
               def context(x : Int) : Int\n  x + 1\nend\n";
    let main = "use Spec\nputs shout(1), context(1), Spec.shout(1)\n";
    let files = [
        ("spec/spec.dzg", &*spec),
        ("app/own.dzg", own),
        ("app/main.dzg", main),
    ];
    check_run("own_first", &files, "own 1\n2\nspec 1\n");
}

#[test]
fn own_names_next_to_use() {
    let spec = spec_with(
        "  macro context(x)\n    quote\n      0\n    end\n  end\n  macro before(x)\n    quote\n      \
         0\n    end\n  end\n  macro build(x)\n    quote\n      \"built #{$x}\"\n    end\n  end\n",
    );
    let main = "\
use Spec
context = 5
puts context
def f(context : Int) : Int
  context + 1
end
puts f(1)
class Child < Parent
  size : Int = 3
  def after : Int
    before + 1
  end
  def last : Int
    it (2)
  end
  def it(x : Int) : Int
    x
  end
end
puts Child.new.after, Child.new.last
puts build(1)
module Shop
  def twice(x : Int) : Int
    -x
  end
  def a : Int
    twice(1)
  end
end
puts Shop.a, twice(1)
";
    let parent = "class Parent\n  def before : Int\n    10\n  end\nend\n";
    let files = [
        ("spec/spec.dzg", &*spec),
        ("app/parent.dzg", parent),
        ("app/main.dzg", main),
    ];
    check_run("own_names", &files, "5\n2\n11\n2\nbuilt 1\n-1\n2\n");
}

#[test]
fn name_from_a_macro_is_not_own() {
    let main = "\
use Spec
macro make
  quote
    def twice(x : Int) : Int
      0
    end
  end
end
class A
  make()
  def show : Int
    twice(4)
  end
end
puts A.new.show
";
    check_run("made_name", &[("app/main.dzg", main)], "8\n");
}

const BDD: &str = "\
module Bdd
  macro it(name, &body)
    quote
      test \"bdd #{$name}\" do
        $body
      end
    end
  end
  macro named_test(name, &body)
    quote
      test \"bdd #{$name}\" do
        $body
      end
    end
  end
end
";

#[test]
fn one_name_from_two() {
    let test = "use Spec\nuse Bdd\nit \"works\" do\n  assert true\nend\n";
    let files = [
        USES_BOTH,
        EMPTY_BDD,
        ("bdd/bdd.dzg", BDD),
        ("app/a.dzg", test),
    ];
    check_error(
        &save("two", &files),
        &["test", "a.dzg"],
        "a.dzg:3:1",
        &["`it`", "`Spec.it`", "`Bdd.it`"],
    );
    let test =
        "use Spec\nuse Bdd\ndescribe 1 do\n  Bdd.it \"works\" do\n    assert true\n  end\nend\n";
    let files = [
        USES_BOTH,
        EMPTY_BDD,
        ("bdd/bdd.dzg", BDD),
        ("app/a.dzg", test),
    ];
    check_tests(&save("two_full", &files), "a.dzg", &["bdd works"]);
}

// `internal macro`

const CLOSED: &str = "\
module Spec
  macro it(name, &body)
    quote
      named_test $name do
        $body
      end
    end
  end
  internal macro named_test(name, &body)
    quote
      test \"named #{$name}\" do
        $body
      end
    end
  end
  internal module Deep
    macro deep(x)
      quote
        $x
      end
    end
  end
end
";

#[test]
fn internal_from_a_quote() {
    for test in [
        "Spec.it \"works\" do\n  assert true\nend\n",
        "use Spec\nit \"works\" do\n  assert true\nend\n",
    ] {
        let files = [("spec/spec.dzg", CLOSED), ("app/a.dzg", test)];
        check_tests(&save("closed", &files), "a.dzg", &["named works"]);
    }
}

#[test]
fn internal_from_outside() {
    let test = "Spec.named_test \"works\" do\n  assert true\nend\n";
    let files = [("spec/spec.dzg", CLOSED), ("app/main.dzg", test)];
    let words = &["`named_test`", "`Spec.named_test`", "`internal`", "`spec`"];
    check_wrong("closed_full", &files, "main.dzg:1:6", &words[1..]);
    let files = [
        ("spec/spec.dzg", CLOSED),
        ("app/main.dzg", "puts Spec::Deep.deep(1)\n"),
    ];
    check_wrong(
        "closed_deep",
        &files,
        "main.dzg:1:17",
        &["`Spec::Deep.deep`", "`internal`", "`spec`"],
    );
}

#[test]
fn internal_does_not_take_the_name() {
    let test = "use Spec\nuse Bdd\nnamed_test \"a\" do\n  assert true\nend\n";
    let files = [
        USES_BOTH,
        EMPTY_BDD,
        ("spec/spec.dzg", CLOSED),
        ("bdd/bdd.dzg", BDD),
        ("app/a.dzg", test),
    ];
    check_tests(&save("closed_name", &files), "a.dzg", &["bdd a"]);
}

#[test]
fn internal_in_tests_of_the_spin() {
    let test = "use Spec\nnamed_test \"a\" do\n  assert Spec::Deep.deep(1) == 1\nend\n";
    let files = [("spec/spec.dzg", CLOSED), ("spec/tests/a.dzg", test)];
    let folder = save("closed_own", &files);
    let spec = folder.parent().unwrap().join("spec");
    check_tests(&spec, "tests/a.dzg", &["named a"]);
}

// Names from `quote`

/// `Spec.pair` calls another macro of the same module.
const PAIR: &str = "\
module Spec
  macro pair
    quote
      check(1)
    end
  end
  macro check(x)
    quote
      puts \"spec #{$x}\"
    end
  end
end
";

#[test]
fn another_macro_of_the_spin() {
    let files = [("spec/spec.dzg", PAIR), ("app/main.dzg", "Spec.pair()\n")];
    check_run("pair", &files, "spec 1\n");
    let spec = spec_with(
        "  macro pair\n    quote\n      it \"first\" do\n        assert true\n      \
                          end\n    end\n  end\n",
    );
    let files = [("spec/spec.dzg", &*spec), ("app/a.dzg", "Spec.pair()\n")];
    check_tests(&save("pair_it", &files), "a.dzg", &["first"]);
    // The program has its own macro.
    let main = "macro check(x)\n  quote\n    puts \"own\"\n  end\nend\nSpec.pair()\ncheck(1)\n";
    let files = [("spec/spec.dzg", PAIR), ("app/main.dzg", main)];
    check_run("pair_own", &files, "spec 1\nown\n");
}

#[test]
fn macro_only_in_the_program() {
    let spec = "module Spec\n  macro pair\n    quote\n      check(1)\n    end\n  end\nend\n";
    let own = "macro check(x)\n  quote\n    puts \"own #{$x}\"\n  end\nend\n";
    let main = format!("{own}Spec.pair()\n");
    let files = [("spec/spec.dzg", spec), ("app/main.dzg", &*main)];
    check_run("only_app", &files, "own 1\n");
    let bdd = own.replace("own", "bdd").replace('\n', "\n  ");
    let bdd = format!("module Bdd\n  {}\nend\n", bdd.trim_end());
    let files = [
        USES_BOTH,
        EMPTY_BDD,
        ("spec/spec.dzg", spec),
        ("bdd/bdd.dzg", &*bdd),
        ("app/main.dzg", "use Bdd\nSpec.pair()\n"),
    ];
    check_run("only_use", &files, "bdd 1\n");
}

/// The same code in a macro of a module and in a macro of a mixin.
const SHOWN: &str = "\
module Spec
  MAX = 7
  class Query
    def to_s : String
      \"spec query\"
    end
  end
  error Lost
  end
  mixin Named
    def title : String
      \"spec title\"
    end
  end
  def format(x : Int) : String
    \"spec #{x}\"
  end
  macro show
    quote
      def show : String
        \"#{format(1)} #{Query.new} #{MAX}\"
      end
    end
  end
  macro print
    quote
      puts format(1)
    end
  end
  macro types
    quote
      include Named
      query : Query = Query.new
      def find : String
        raise Lost
      rescue e : Lost
        \"lost #{query}\"
      end
    end
  end
  mixin Dsl
    macro shown
      quote
        def show : String
          \"#{format(1)} #{Query.new} #{MAX}\"
        end
      end
    end
  end
end
";

#[test]
fn name_is_taken_in_the_program() {
    let own = "\
MAX = 0
class Query
end
error Lost
end
mixin Named
  def title : String
    \"own title\"
  end
end
class A
  Spec.show()
  def format(x : Int) : String
    \"method\"
  end
end
class B
  include Spec::Dsl
  shown()
  def format(x : Int) : String
    \"method\"
  end
end
class C
  Spec.types()
end
puts A.new.show, B.new.show, C.new.find, C.new.title
Spec.print()
";
    let expected =
        "spec 1 spec query 7\nspec 1 spec query 7\nlost spec query\nspec title\nspec 1\n";
    let function = format!("def format(x : Int) : String\n  \"function\"\nend\n{own}");
    let files = [("spec/spec.dzg", SHOWN), ("app/main.dzg", &*function)];
    check_run("taken_function", &files, expected);
    // A method cannot be called like a macro of the file.
    let own = own.replace(
        "  def format(x : Int) : String\n    \"method\"\n  end\n",
        "",
    );
    let with_macro = format!("macro format(x)\n  quote\n    \"macro\"\n  end\nend\n{own}");
    let files = [("spec/spec.dzg", SHOWN), ("app/main.dzg", &*with_macro)];
    check_run("taken_macro", &files, expected);
}

#[test]
fn type_only_in_the_program() {
    let spec = "module Spec\n  macro on(x)\n    quote\n      puts Features.enabled?($x), LIMIT, \
                title(2)\n    end\n  end\nend\n";
    let main = "LIMIT = 9\nmodule Features\n  def enabled?(x : Int) : Bool\n    x == 1\n  end\nend\n\
                def title(x : Int) : Int\n  x\nend\nSpec.on(1)\n";
    let files = [("spec/spec.dzg", spec), ("app/main.dzg", main)];
    check_run("type_in_app", &files, "true\n9\n2\n");
}

#[test]
fn full_name_of_the_spin_in_a_quote() {
    let spec = "module Spec\n  class Query\n    def to_s : String\n      \"spec\"\n    end\n  end\n  \
                macro make\n    quote\n      \"#{Spec::Query.new}\"\n    end\n  end\nend\n";
    let main = "module Shop\n  module Spec\n    class Query\n    end\n  end\n  def a : String\n    \
                ::Spec.make()\n  end\nend\nputs Shop.a\n";
    let files = [("spec/spec.dzg", spec), ("app/main.dzg", main)];
    check_run("spin_name", &files, "spec\n");
}

#[test]
fn own_project() {
    let main = "\
macro show
  quote
    puts format(1), Item.new
  end
end
class Item
  def to_s : String
    \"file item\"
  end
end
def format(x : Int) : String
  \"file #{x}\"
end
module Shop
  class Item
  end
  def format(x : Int) : String
    \"shop #{x}\"
  end
  def run
    show()
  end
end
Shop.run
";
    let folder = save_own("own_project", &[("main.dzg", main)]);
    check(&folder, &["run", "main.dzg"], "file 1\nfile item\n");
}

#[test]
fn built_in_function() {
    let spec = "module Spec\n  macro say\n    quote\n      puts \"a\"\n    end\n  end\nend\n";
    let main = "module Out\n  def puts(x : String)\n    Kernel.puts \"own #{x}\"\n  end\n  \
                def run\n    Spec.say()\n    puts \"b\"\n  end\nend\nOut.run\n";
    let files = [("spec/spec.dzg", spec), ("app/main.dzg", main)];
    check_run("builtin", &files, "a\nown b\n");
}

#[test]
fn method_of_the_class() {
    let spec = "module Spec\n  macro show\n    quote\n      def show : String\n        title + title()\n      \
                end\n    end\n  end\nend\n"
        .replace("title + title()", "\"#{title} #{self.title}\"");
    let main =
        "class A\n  Spec.show()\n  def title : String\n    \"mine\"\n  end\nend\nputs A.new.show\n";
    let files = [("spec/spec.dzg", &*spec), ("app/main.dzg", main)];
    check_run("method", &files, "mine mine\n");
}

#[test]
fn name_is_nowhere() {
    let spec = "module Spec\n  macro pair\n    quote\n      check(1)\n    end\n  end\nend\n";
    let files = [("spec/spec.dzg", spec), ("app/main.dzg", "Spec.pair()\n")];
    check_wrong("nowhere", &files, "main.dzg:1:1", &["`check`", "`pair`"]);
}

#[test]
fn spin_over_a_spin() {
    let mut files = BILLING.to_vec();
    files.push(("app/a.dzg", "Billing.checks()\n"));
    check_tests(&save("over", &files), "a.dzg", &["works"]);
}

#[test]
fn macro_calls_itself() {
    let spec = "module Spec\n  macro it(name, &body)\n    quote\n      it \"a\" do\n      end\n    \
                end\n  end\nend\n";
    let main = "Spec.it \"b\" do\nend\n";
    let files = [("spec/spec.dzg", spec), ("app/main.dzg", main)];
    check_wrong("itself", &files, "main.dzg:1:1", &["`it`", "does not end"]);
}

// Pieces from `$`

#[test]
fn pieces_belong_to_the_call() {
    let spec = "\
module Spec
  class Query
    def to_s : String
      \"spec\"
    end
  end
  macro make(type)
    quote
      puts $type.new, Query.new
    end
  end
  macro deep(type, name, &body)
    quote
      make($type)
      puts $(name)(1)
      $body
    end
  end
  macro check(x)
    quote
      puts \"spec check\"
    end
  end
  def format(x : Int) : String
    \"spec format\"
  end
end
";
    let main = "\
class Query
  def to_s : String
    \"own\"
  end
end
macro check(x)
  quote
    puts \"own check\"
  end
end
def format(x : Int) : String
  \"own format\"
end
Spec.make(Query)
Spec.deep(Query, :format) do
  check(1)
  puts \"#{Query.new} #{format(1)}\"
end
";
    let files = [("spec/spec.dzg", spec), ("app/main.dzg", main)];
    let expected = "own\nspec\nown\nspec\nown format\nown check\nown own format\n";
    check_run("pieces", &files, expected);
}

// Declarations from a `quote`

#[test]
fn class_from_a_macro() {
    let spec = "\
module Spec
  class Row
    def to_s : String
      \"spec row\"
    end
  end
  macro table(name)
    quote
      class $(name)
        def row : Row
          Row.new
        end
      end
      class Row
        def to_s : String
          \"own row\"
        end
      end
      puts Row.new
    end
  end
end
";
    let main = "Spec.table(:Point)\nputs Point.new.row, Row.new, Spec::Row.new\n";
    let files = [("spec/spec.dzg", spec), ("app/main.dzg", main)];
    check_run(
        "made_class",
        &files,
        "own row\nown row\nown row\nspec row\n",
    );
}

#[test]
fn constant_in_a_class() {
    let main = "\
MAX = 1
def twice(x : Int) : Int
  0
end
macro limited
  quote
    MAX = 2
    def limit : Int
      twice(MAX)
    end
    def twice(x : Int) : Int
      x * 2
    end
  end
end
class A
  limited()
end
puts A.new.limit, MAX
";
    let folder = save_own("made_const", &[("main.dzg", main)]);
    check(&folder, &["run", "main.dzg"], "4\n1\n");
}

#[test]
fn internal_names_in_a_quote() {
    let spec = "\
module Spec
  macro pair
    quote
      puts secret(1)
    end
  end
  macro parse
    quote
      puts Parser.new
    end
  end
  internal def secret(x : Int) : Int
    x
  end
  internal class Parser
  end
end
";
    for (call, name) in [
        ("Spec.pair()", "`Spec.secret`"),
        ("Spec.parse()", "`Spec::Parser`"),
    ] {
        let main = format!("def secret(x : Int) : Int\n  0\nend\nclass Parser\nend\n{call}\n");
        let files = [("spec/spec.dzg", spec), ("app/main.dzg", &*main)];
        check_wrong(
            "closed_quote",
            &files,
            "main.dzg:6:1",
            &[name, "`internal`", "`spec`"],
        );
    }
}

#[test]
fn field_of_the_class_is_written() {
    let main = "\
def count(x : Int) : Int
  0
end
macro more
  quote
    count += 1
    self.count = self.count + 1
  end
end
class A
  writable count : Int = 0
  def add
    more()
  end
end
a = A.new
a.add
puts a.count
";
    let folder = save_own("written_field", &[("main.dzg", main)]);
    check(&folder, &["run", "main.dzg"], "2\n");
}

// Files of a spin

const USES_HTTP: (&str, &str) = ("app/Spinfile", "spin \"http\", path: \"../http\"\n");
const HTTP_USES_SPEC: (&str, &str) = ("http/Spinfile", "spin \"spec\", path: \"../spec\"\n");

#[test]
fn tests_of_a_spin_with_macros() {
    let http = "use Spec\nmodule Http\n  def get(x : Int) : Int\n    twice(x)\n  end\nend\n\
                it \"works\" do\n  assert Http.get(1) == 2\nend\n";
    let files = [
        USES_HTTP,
        HTTP_USES_SPEC,
        ("http/http.dzg", http),
        ("app/main.dzg", "puts Http.get(4)\n"),
        ("app/a.dzg", "test \"own\" do\nend\n"),
    ];
    let folder = save("spin_tests", &files);
    check(&folder, &["run", "main.dzg"], "8\n");
    let (out, errors, code) = run_with(&folder, &["test"], "");
    assert_eq!((errors.as_str(), code), ("", 0), "{out}");
    assert!(out.contains("Tests: 1, all passed"), "{out}");
    let http = folder.parent().unwrap().join("http");
    check_tests(&http, "http.dzg", &["works"]);
}

#[test]
fn macro_of_a_spin_with_other_code() {
    let spec = spec_with(
        "  macro make\n    quote\n      def get : Int\n        1\n      end\n    \
                          end\n  end\n",
    );
    let files = [
        USES_HTTP,
        HTTP_USES_SPEC,
        ("spec/spec.dzg", &*spec),
        ("http/http.dzg", "module Http\nend\nSpec.make()\n"),
        ("app/main.dzg", "puts 1\n"),
    ];
    let folder = save("spin_other", &files);
    let errors = errors(&folder, &["check", "main.dzg"]);
    assert_eq!(errors.len(), 1, "{errors:?}");
    let is_right = errors[0].contains("http.dzg:3:1") && errors[0].contains("`module Http`");
    assert!(is_right, "{errors:?}");
}

#[test]
fn macro_of_a_spin_goes_through_its_own_use() {
    // The application has neither `spec` in its `Spinfile` nor `use`.
    let http = "use Spec\nmodule Http\n  macro check(x)\n    quote\n      puts twice($x), \
                format2(1)\n    end\n  end\n  def format2(x : Int) : Int\n    x\n  end\nend\n";
    let files = [
        USES_HTTP,
        HTTP_USES_SPEC,
        ("http/http.dzg", http),
        ("app/main.dzg", "use Http\ncheck(4)\n"),
    ];
    check_run("own_use", &files, "8\n1\n");
}

// Console and examples

/// Types this in the console of the program.
fn console(folder: &Path, input: &str) -> (String, Vec<String>) {
    let (out, errors, code) = run_with(folder, &["console"], input);
    assert_eq!(code, 0, "{errors}");
    let errors = errors.lines().filter(|line| line.starts_with("(console "));
    (out, errors.map(String::from).collect())
}

#[test]
fn use_in_the_console() {
    let folder = save("console", &[]);
    let input = "Spec.twice(4)\ntwice(4)\nuse Spec\ntwice(4)\nuse Spec\ntwice(5)\n";
    let (out, errors) = console(&folder, input);
    assert_eq!(out, "=> 8\n=> 8\n=> 10\n");
    assert_eq!(errors.len(), 1, "{errors:?}");
    let is_right = errors[0].starts_with("(console 2):1:1: ") && errors[0].contains("`use Spec`");
    assert!(is_right, "{errors:?}");
}

#[test]
fn use_of_a_file_is_not_for_the_console() {
    let folder = save(
        "console_file",
        &[("app/a.dzg", "use Spec\ndef f : Int\n  twice(4)\nend\n")],
    );
    let (out, errors) = console(&folder, "f\ntwice(4)\nuse Nope\n1\n");
    assert_eq!(out, "=> 8\n=> 1\n");
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[1].starts_with("(console 3):1:5: "), "{errors:?}");
}

#[test]
fn example_in_a_comment() {
    let main = "use Spec\n\n# Makes it bigger.\n#\n#   twice(4)  # => 8\n\
                def f : Int\n  twice(1)\nend\n";
    let folder = save("example", &[("app/main.dzg", main)]);
    let (out, errors, code) = run_with(&folder, &["test", "main.dzg"], "");
    assert_eq!((errors.as_str(), code), ("", 0), "{out}");
    assert!(out.contains("Tests: 1, all passed"), "{out}");
}

#[test]
fn dynamic_file() {
    let main = "# dynamic\nuse Spec\nputs twice(4), Spec.twice(5)\n";
    check_run("dynamic", &[("app/main.dzg", main)], "8\n10\n");
}

#[test]
fn use_at_a_debugger() {
    let main = "use Spec\ndef f(x : Int) : Int\n  debugger\n  x\nend\nputs f(3)\n";
    let folder = save("debugger", &[("app/main.dzg", main)]);
    let input = "use Spec\ntwice(x)\nSpec.twice(x + 1)\ncontinue\n";
    let (out, errors, code) = run_with(&folder, &["run", "main.dzg"], input);
    assert_eq!((out.as_str(), code), ("3\n", 0), "{errors}");
    for part in ["(debug 1):1:1: ", "=> 6", "=> 8"] {
        assert!(errors.contains(part), "no {part:?} in {errors}");
    }
}

// Commands

const TESTS: &str = "\
use Spec

describe Int do
  it \"works\" do
    assert twice(2) == 4
  end
end
";

#[test]
fn expand() {
    let main = "use Spec\nit \"works\" do\n  assert 1 == 1\nend\nputs Spec.twice(4)\n";
    let expected = "use Spec\ntest \"works\" do\n  assert 1 == 1\nend\nputs (4 * 2)\n";
    let folder = save("expand", &[("app/main.dzg", main)]);
    check(&folder, &["expand", "main.dzg"], expected);
}

#[test]
fn full_names_in_expand() {
    let spec = spec_with(
        "  class Query\n  end\n  macro show\n    quote\n      puts format(1)\n      \
         q = Query.new\n    end\n  end\n",
    );
    let files = [
        ("spec/spec.dzg", &*spec),
        ("app/main.dzg", "use Spec\nshow()\n"),
    ];
    let folder = save("expand_names", &files);
    let (out, errors, code) = run_with(&folder, &["expand", "main.dzg"], "");
    assert_eq!((errors.as_str(), code), ("", 0));
    assert!(out.contains("puts ::Spec.format(1)"), "{out}");
    assert!(out.contains("q = ::Spec::Query.new"), "{out}");
}

#[test]
fn fmt() {
    let ugly = "use   Spec\nSpec.describe   Account do\nit \"works\" do\nassert   true\nend\nend\n";
    let good =
        "use Spec\nSpec.describe Account do\n  it \"works\" do\n    assert true\n  end\nend\n";
    let folder = save("fmt", &[("app/main.dzg", ugly)]);
    let (_, errors, code) = run_with(&folder, &["fmt"], "");
    assert_eq!((errors.as_str(), code), ("", 0));
    let text = || fs::read_to_string(folder.join("main.dzg")).unwrap();
    assert_eq!(text(), good);
    // Without `use` the block is still code of the macro.
    fs::write(folder.join("main.dzg"), ugly.replace("use   Spec\n", "")).unwrap();
    assert_eq!(run_with(&folder, &["fmt"], "").2, 0);
    assert_eq!(text(), good.replace("use Spec\n", ""));
}

#[test]
fn fmt_of_words_next_to_macros() {
    // The spin has macros with these names, but this file does not use them.
    let spec = spec_with(
        "  macro factory(x)\n    quote\n      $x\n    end\n  end\n  macro matcher(x)\n    quote\n      \
         $x\n    end\n  end\n",
    );
    let text = "matcher have_size(size : Int)\n  match do |list|\n    \
                list.size == size\n  end\nend\n\nfactory User do\n  name = \"Anya\"\n\n  \
                trait :admin do\n    role = :admin\n  end\nend\n";
    let files = [("spec/spec.dzg", &*spec), ("app/a.dzg", text)];
    let folder = save("fmt_words", &files);
    let (_, errors, code) = run_with(&folder, &["fmt"], "");
    assert_eq!((errors.as_str(), code), ("", 0));
    assert_eq!(fs::read_to_string(folder.join("a.dzg")).unwrap(), text);
}

#[test]
fn doc() {
    let spec = spec_with(
        "  # Nobody sees it.\n  internal macro hidden(x)\n    quote\n      $x\n    end\n  end\n",
    );
    let folder = save("doc", &[("spec/spec.dzg", &spec)]);
    let expected = "Spec.it(name, &body)\n\nMakes one test.\n\nFile:     ../spec/spec.dzg:9\n";
    check(&folder, &["doc", "Spec.it"], expected);
    let (out, ..) = run_with(&folder, &["doc", "Spec"], "");
    let at = |text: &str| {
        out.find(text)
            .unwrap_or_else(|| panic!("no {text:?} in {out}"))
    };
    assert!(at("describe(name, &body)") < at("it(name, &body)\n  Makes one test."));
    assert!(at("twice(x)") < at("format(x : Int) : String"));
    assert!(!out.contains("hidden"), "{out}");
}

#[test]
fn doc_for_export() {
    let spec = spec_with("  internal macro hidden(x)\n    quote\n      $x\n    end\n  end\n");
    let spin = save("doc_export", &[("spec/spec.dzg", &spec)]);
    let spin = spin.parent().unwrap().join("spec");
    let (json, errors, code) = run_with(&spin, &["doc", "--json"], "");
    assert_eq!((errors.as_str(), code), ("", 0));
    let it = "\"name\":\"Spec.it\",\"kind\":\"macro\",\"in\":\"Spec\",\"signature\":\"Spec.it(name, &body)\"";
    assert!(json.contains(it), "{json}");
    assert_eq!(run_with(&spin, &["doc", "--html", "-o", "site"], "").2, 0);
    let html = fs::read_to_string(spin.join("site/Spec.html")).unwrap();
    for text in ["Makes one test.", "twice", "format"] {
        assert!(html.contains(text), "no {text:?} in {html}");
    }
    assert!(!json.contains("hidden") && !html.contains("hidden"));
}

#[cfg(unix)]
#[test]
fn build() {
    let main = "use Spec\ndef f : Int\n  Spec.twice(4)\nend\nputs f, twice(5)\n";
    let folder = save("build", &[("app/main.dzg", main)]);
    check(&folder, &["check", "main.dzg"], "");
    check(&folder, &["run", "main.dzg"], "8\n10\n");
    let (_, errors, code) = run_with(&folder, &["build", "-o", "program", "main.dzg"], "");
    assert_eq!((errors.as_str(), code), ("", 0));
    let out = Command::new(folder.join("program")).output().unwrap();
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "8\n10\n");
}

#[test]
fn describe_and_it_of_a_spin() {
    let folder = save("rspec", &[("app/int_test.dzg", TESTS)]);
    check_tests(&folder, "int_test.dzg", &["works"]);
}

#[test]
fn macro_of_a_module_that_never_ends() {
    let code = "  macro forever(x)\n    loop { }\n  end\n\n  macro through(x)\n    quote\n      \
                forever($x)\n    end\n  end\n";
    let spec = spec_with(code);
    for (name, main) in [
        ("forever", "puts 1\nSpec.forever(3)\n"),
        ("forever_use", "use Spec\nthrough(3)\n"),
    ] {
        let files = [("app/main.dzg", main), ("spec/spec.dzg", &spec)];
        let words = ["macro `forever` was stopped", "10000000 steps"];
        for command in ["check", "run"] {
            check_error(
                &save(name, &files),
                &[command, "main.dzg"],
                "main.dzg:2:1",
                &words,
            );
        }
    }
}
