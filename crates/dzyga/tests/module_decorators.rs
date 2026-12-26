//! Decorators in modules: `@Web.logged`, `use Web`, names in `around` and in `quote`. The
//! `decorators` spec and what it changes in `module-macros` and `internal`.

mod common;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::save_project;

const WEB: &str = "\
module Web
  # Prints the name of the method.
  decorator logged
    around do |call|
      puts \"web #{call.name}\"
      call.run
    end
  end

  internal decorator traced
    around do |call|
      puts \"traced #{call.name}\"
      call.run
    end
  end

  # Answers to a request.
  decorator get(path : String)
    around do |call|
      puts \"GET #{path}\"
      call.run
    end
  end
end
";
const API: &str = "\
module Api
  decorator get(path : String)
    around do |call|
      puts \"api #{path}\"
      call.run
    end
  end

  decorator traced
    around do |call|
      puts \"api #{call.name}\"
      call.run
    end
  end
end
";
/// The decorator of the program itself.
const OWN: &str = "\
decorator logged
  around do |call|
    puts \"own #{call.name}\"
    call.run
  end
end
";

/// The folder of the program `app` that uses the spins `web` and `api`. The files replace the ready
/// ones with the same names.
fn save(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let spins = "spin \"web\", path: \"../web\"\nspin \"api\", path: \"../api\"\n";
    let ready = [
        ("app/Spinfile", spins),
        ("web/Spinfile", ""),
        ("web/web.dzg", WEB),
        ("api/Spinfile", ""),
        ("api/api.dzg", API),
    ];
    let old = ready
        .iter()
        .filter(|(name, _)| files.iter().all(|(new, _)| new != name));
    let files = old.chain(files);
    let files = files.map(|(name, text)| (*name, text.as_bytes()));
    let folder = save_project(&format!("decorators_{name}"), &files.collect::<Vec<_>>());
    fs::canonicalize(folder).unwrap().join("app")
}

/// `WEB` with more code in the module.
fn web_with(code: &str) -> String {
    let start = WEB.strip_suffix("end\n").unwrap();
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

/// The program is not run. The only error starts with the place and has these words.
#[track_caller]
fn check_wrong(name: &str, files: &[(&str, &str)], place: &str, words: &[&str]) {
    let folder = save(name, files);
    let (out, errors, code) = run_with(&folder, &["run", "main.dzg"], "");
    assert_eq!((out.as_str(), code), ("", 1), "{errors}");
    let is_first = |line: &&str| line.contains(".dzg:") && !line.starts_with(' ');
    let found: Vec<&str> = errors.lines().filter(is_first).collect();
    let [error] = found[..] else {
        panic!("{errors}");
    };
    assert!(error.starts_with(&format!("{place}: ")), "{error}");
    for word in words {
        assert!(error.contains(word), "no {word:?} in {error}");
    }
}

/// A function `f` under these lines, and its call.
fn under(lines: &str) -> String {
    format!("{lines}\ndef f\n  puts 1\nend\nf\n")
}

// In the module

const INSIDE: &str = "
  class App
    @logged
    def b
    end
  end
  module Admin
    class Page
      @logged
      def c
      end
    end
  end
  @logged
  def a
  end
";

#[test]
fn inside_the_module() {
    let web = web_with(INSIDE);
    let files = [
        ("web/web.dzg", &*web),
        (
            "web/more.dzg",
            "module Web\n  @logged\n  def d\n  end\nend\n",
        ),
        (
            "app/main.dzg",
            "Web.a\nWeb::App.new.b\nWeb::Admin::Page.new.c\nWeb.d\n",
        ),
    ];
    check_run("inside", &files, "web a\nweb b\nweb c\nweb d\n");
}

#[test]
fn module_and_file() {
    let main = format!(
        "{OWN}module Shop\n  {}  @logged\n  def a\n  end\n  module Deep\n    @logged\n    def b\n    \
         end\n  end\nend\n@logged\ndef c\nend\nShop.a\nShop::Deep.b\nc\n",
        OWN.replace("own", "shop")
    );
    check_run(
        "file",
        &[("app/main.dzg", &main)],
        "shop a\nshop b\nown c\n",
    );
}

#[test]
fn two_in_one_module() {
    let second = format!("module Web\n{OWN}end\n");
    let files = [("web/web2.dzg", &*second), ("app/main.dzg", "puts 1\n")];
    let words = ["`logged`", "already exists"];
    check_wrong("two", &files, "../web/web2.dzg:2:11", &words);
}

#[test]
fn macro_and_function_with_the_same_name() {
    let own_macro = "  macro get(path)\n    quote\n      puts \"macro\"\n    end\n  end\n";
    let function = "  def get(path : String) : String\n    path\n  end\n";
    let get = "@Web.get(\"/\")";
    for (code, call, expected) in [
        (own_macro, "Web.get(\"/a\")", "GET /\n1\nmacro\n"),
        (function, "puts Web.get(\"/a\")", "GET /\n1\n/a\n"),
        (own_macro, "use Web\nget(\"/a\")", "GET /\n1\nmacro\n"),
    ] {
        let web = web_with(code);
        let main = format!("{}{call}\n", under(get));
        let files = [("web/web.dzg", &*web), ("app/main.dzg", &*main)];
        check_run("same_name", &files, expected);
    }
}

#[test]
fn memoized_is_taken() {
    let web = "module Web\n  decorator memoized\n    around do |call|\n      call.run\n    end\n  \
               end\nend\n";
    let files = [("web/web.dzg", web), ("app/main.dzg", "puts 1\n")];
    check_wrong(
        "memoized",
        &files,
        "../web/web.dzg:2:13",
        &["`@memoized` already exists"],
    );
}

// The full name

#[test]
fn full_name_without_use() {
    let main = under("@Web.logged\n@::Web.get(\"/hi\")");
    check_run("full", &[("app/main.dzg", &main)], "web f\nGET /hi\n1\n");
}

#[test]
fn nested_and_own_module() {
    let main = "\
module Shop
  module Web
    module Admin
      decorator only
        around do |call|
          puts \"only\"
          call.run
        end
      end
    end
  end
  @Web::Admin.only
  @::Web.logged
  def a
  end
end
Shop.a
";
    check_run("nested", &[("app/main.dzg", main)], "only\nweb a\n");
}

#[test]
fn no_such_full_name() {
    for (line, place, word) in [
        ("@Web.loged", "main.dzg:1:6", "`@Web.logged`"),
        ("@Wbe.logged", "main.dzg:1:2", "`@Web.logged`"),
        ("@Web::Admn.x", "main.dzg:1:2", "Admn"),
        ("@String.x", "main.dzg:1:2", "String"),
        ("@Web.memoized", "main.dzg:1:6", "`memoized`"),
    ] {
        check_wrong("no_name", &[("app/main.dzg", &under(line))], place, &[word]);
    }
    let main = format!("class User\nend\n{}", under("@User.x"));
    check_wrong(
        "of_class",
        &[("app/main.dzg", &main)],
        "main.dzg:3:2",
        &["only a module"],
    );
}

#[test]
fn spin_that_is_not_in_the_spinfile() {
    let files = [
        ("app/Spinfile", "spin \"api\", path: \"../api\"\n"),
        ("api/Spinfile", "spin \"web\", path: \"../web\"\n"),
        ("app/main.dzg", &under("@Web.logged")),
    ];
    check_wrong(
        "hidden",
        &files,
        "main.dzg:1:2",
        &["add `spin \"web\"` to `Spinfile`"],
    );
}

// `use`

#[test]
fn after_use() {
    let main = format!("{}use Web\n", under("@logged"));
    check_run("use", &[("app/main.dzg", &main)], "web f\n1\n");
}

#[test]
fn macro_and_decorator_from_one_use() {
    let web = web_with("  macro route(path)\n    quote\n      puts $path\n    end\n  end\n");
    let main = format!("use Web\nroute \"/hi\"\n{}", under("@logged"));
    let files = [("web/web.dzg", &*web), ("app/main.dzg", &*main)];
    check_run("both", &files, "/hi\nweb f\n1\n");
}

#[test]
fn without_use() {
    let words = ["`use Web`", "`@Web.logged`"];
    let main = under("@logged");
    check_wrong("no_use", &[("app/main.dzg", &main)], "main.dzg:1:2", &words);
    let files = [
        ("app/main.dzg", &*main),
        ("app/other.dzg", "use Web\n@logged\ndef g\nend\n"),
    ];
    check_wrong("other_file", &files, "main.dzg:1:2", &words);
}

#[test]
fn typo_after_use() {
    let main = format!("use Web\n{}", under("@loged"));
    check_wrong(
        "typo",
        &[("app/main.dzg", &main)],
        "main.dzg:2:2",
        &["`@logged`"],
    );
}

#[test]
fn own_is_more_important() {
    let main = format!("use Web\n{}", under("@logged\n@Web.logged"));
    let expected = "own f\nweb f\n1\n";
    let one = format!("{OWN}{main}");
    check_run("own", &[("app/main.dzg", &one)], expected);
    let files = [("app/main.dzg", &*main), ("app/log.dzg", OWN)];
    check_run("own_file", &files, expected);
}

#[test]
fn one_name_from_two_spins() {
    let main = format!("use Web\nuse Api\n{}", under("@get(\"/\")"));
    let words = ["`@Web.get`", "`@Api.get`"];
    check_wrong(
        "several",
        &[("app/main.dzg", &main)],
        "main.dzg:3:2",
        &words,
    );
    let main = main.replace("@get", "@Api.get");
    check_run("several_full", &[("app/main.dzg", &main)], "api /\n1\n");
}

#[test]
fn method_with_the_same_name() {
    let main = "use Web\nclass A\n  def logged : Int\n    1\n  end\n  @logged\n  def b\n  end\nend\n\
                A.new.b\n";
    check_run("method", &[("app/main.dzg", main)], "web b\n");
}

#[test]
fn use_with_nothing_to_use() {
    let closed = "module Web\n  internal decorator a\n    around do |call|\n      call.run\n    end\n  \
                  end\nend\n";
    for web in ["module Web\nend\n", closed] {
        let files = [("web/web.dzg", web), ("app/main.dzg", "use Web\nputs 1\n")];
        let words = ["no macros and no decorators"];
        check_wrong("nothing", &files, "main.dzg:1:5", &words);
    }
    let main = "use Web\nuse ::Web\nputs 1\n";
    check_wrong(
        "twice",
        &[("app/main.dzg", main)],
        "main.dzg:2:5",
        &["already"],
    );
    check_run("extra", &[("app/main.dzg", "use Web\nputs 1\n")], "1\n");
}

// Names in `around`

#[test]
fn function_of_the_module() {
    let web = web_with(
        "  decorator shown\n    around do |call|\n      puts format(1)\n      call.run\n    end\n  \
         end\n  def format(x : Int) : String\n    \"web #{x}\"\n  end\n",
    );
    let main = "def format(x : Int) : String\n  \"app\"\nend\nclass A\n  def format(x : Int) : \
                String\n    \"class\"\n  end\n  @Web.shown\n  def a\n  end\nend\nA.new.a\n";
    let files = [("web/web.dzg", &*web), ("app/main.dzg", main)];
    check_run("function", &files, "web 1\n");
}

#[test]
fn internal_of_the_same_spin() {
    let web = web_with(
        "  internal class Timer\n    count : Int = 1\n  end\n  internal def trace(x : Int)\n    puts \
         \"trace #{x}\"\n  end\n  decorator timed\n    around do |call|\n      trace(Timer.new.count)\n    \
         call.run\n    end\n  end\n",
    );
    let main = under("@Web.timed");
    let files = [("web/web.dzg", &*web), ("app/main.dzg", &*main)];
    check_run("internal_inside", &files, "trace 1\n1\n");
}

#[test]
fn name_of_the_program() {
    let web = web_with(
        "  decorator wrong\n    around do |call|\n      helper\n      call.run\n    end\n  end\n",
    );
    let main = format!("def helper\nend\n{}", under("@Web.wrong"));
    let files = [("web/web.dzg", &*web), ("app/main.dzg", &*main)];
    check_wrong("helper", &files, "../web/web.dzg:27:7", &["`helper`"]);
}

#[test]
fn constant_in_an_argument() {
    let web = web_with(
        "  LIMIT = 7\n  decorator retry(times : Int = LIMIT)\n    left : Int = LIMIT + 1\n    around do \
         |call|\n      puts times, left\n      call.run\n    end\n  end\n",
    );
    let main = "LIMIT = 3\nclass A\n  @Web.retry(times: LIMIT)\n  def a\n  end\n  @Web.retry\n  def b\n  \
                end\nend\nA.new.a\nA.new.b\n";
    let files = [("web/web.dzg", &*web), ("app/main.dzg", main)];
    check_run("constant", &files, "3\n8\n7\n8\n");
}

#[test]
fn decorator_does_not_fit() {
    let web = web_with(
        "  error Timeout\n  end\n  decorator limited\n    around do |call|\n      raise Timeout.new if \
         1 > 2\n      call.run\n    end\n  end\n",
    );
    let main = under("@Web.limited");
    let files = [("web/web.dzg", &*web), ("app/main.dzg", &*main)];
    let words = ["`@Web.limited`", "raises Web::Timeout"];
    check_wrong("does_not_fit", &files, "main.dzg:1:1", &words);
}

/// Types of parameters are looked up next to the decorator too.
#[test]
fn types_of_parameters() {
    let web = web_with(
        "  enum Level\n    low\n  end\n  LOW = Level.low\n  decorator at(level : Level = LOW)\n    \
         around do |call|\n      puts level\n      call.run\n    end\n  end\n",
    );
    let main = under("@Web.at(Web::LOW)\n@Web.at");
    let files = [("web/web.dzg", &*web), ("app/main.dzg", &*main)];
    check_run("types", &files, "low\nlow\n1\n");
    let main = under("@Web.at(1)");
    let files = [("web/web.dzg", &*web), ("app/main.dzg", &*main)];
    check_wrong("wrong_type", &files, "main.dzg:1:9", &["Web::Level"]);
}

// `internal decorator`

#[test]
fn internal_in_its_own_spin() {
    let web = web_with("  class App\n    @traced\n    def a\n    end\n  end\n");
    let test = "@Web.traced\ndef f\nend\ntest \"works\" do\n  f\n  Web::App.new.a\nend\n";
    let files = [("web/web.dzg", &*web), ("web/tests/a.dzg", test)];
    let web = save("internal_own", &files).parent().unwrap().join("web");
    let (out, errors, code) = run_with(&web, &["test"], "");
    assert_eq!(code, 0, "{errors}");
    for name in ["f", "a"] {
        assert!(out.contains(&format!("traced {name}\n")), "{out}");
    }
}

#[test]
fn internal_from_outside() {
    let main = under("@Web.traced");
    let words = ["`Web.traced` is `internal`", "`web`"];
    check_wrong(
        "internal_out",
        &[("app/main.dzg", &main)],
        "main.dzg:1:6",
        &words,
    );
    let web = format!("module Web\n  internal module Deep\n{OWN}  end\nend\n");
    let main = under("@Web::Deep.logged");
    let files = [("web/web.dzg", &*web), ("app/main.dzg", &*main)];
    let words = ["`Web::Deep` is `internal`", "`web`"];
    check_wrong("internal_module", &files, "main.dzg:1:2", &words);
}

#[test]
fn internal_does_not_take_the_name() {
    let main = format!("use Web\nuse Api\n{}", under("@traced"));
    check_run("internal_name", &[("app/main.dzg", &main)], "api f\n1\n");
}

// `quote`

fn web_with_macro(line: &str) -> String {
    web_with(&format!(
        "  macro action(name)\n    quote\n      {line}\n      def $name\n      end\n    end\n  end\n"
    ))
}

#[test]
fn decorator_from_a_quote() {
    let web = web_with_macro("@logged");
    let main = format!("{OWN}class A\n  Web.action(a)\nend\nA.new.a\n");
    let files = [("web/web.dzg", &*web), ("app/main.dzg", &*main)];
    let folder = save("quote", &files);
    check(&folder, &["run", "main.dzg"], "web a\n");
    let (out, ..) = run_with(&folder, &["expand", "main.dzg"], "");
    assert!(out.contains("  @::Web.logged\n  def a\n"), "{out}");
}

#[test]
fn internal_from_a_quote() {
    for line in ["@traced", "@Web.traced", "@::Web.traced"] {
        let web = web_with_macro(line);
        let main = "class A\n  Web.action(a)\nend\nA.new.a\n";
        let files = [("web/web.dzg", &*web), ("app/main.dzg", main)];
        check_run("quote_internal", &files, "traced a\n");
    }
    let web = "module Web\n  internal module Deep\n    decorator x\n      around do |call|\n        \
               puts \"deep\"\n        call.run\n      end\n    end\n  end\n  macro action(name)\n    \
               quote\n      @Deep.x\n      def $name\n      end\n    end\n  end\nend\n";
    let main = "Web.action(a)\na\n";
    let files = [("web/web.dzg", web), ("app/main.dzg", main)];
    check_run("quote_deep", &files, "deep\n");
}

/// The name in the argument of a macro is not from its `quote`.
#[test]
fn decorator_in_the_block_of_a_macro() {
    let web = web_with("  macro twice(&body)\n    quote\n      $body\n    end\n  end\n");
    let main = format!("{OWN}Web.twice do\n  @logged\n  def f\n  end\nend\nf\n");
    let files = [("web/web.dzg", &*web), ("app/main.dzg", &*main)];
    check_run("block", &files, "own f\n");
}

/// The macro finds its decorator in the program, or in its own `use`.
#[test]
fn name_is_not_in_the_module_of_the_macro() {
    let web = web_with_macro("@other");
    let main = OWN.replace("logged", "other") + "Web.action(a)\na\n";
    let files = [("web/web.dzg", &*web), ("app/main.dzg", &*main)];
    check_run("quote_program", &files, "own a\n");
    let uses = [
        ("web/Spinfile", "spin \"api\", path: \"../api\"\n"),
        (
            "web/web.dzg",
            &format!(
                "use Api\n{}",
                web_with_macro("@get(\"/\")").replace("get(path", "post(path")
            ),
        ),
        ("app/Spinfile", "spin \"web\", path: \"../web\"\n"),
        ("app/main.dzg", "Web.action(a)\na\n"),
    ];
    check_run("quote_use", &uses, "api /\n");
}

// Commands

#[test]
fn fmt() {
    let ugly = "use Web\n@logged\n@Web.get( \"/\" )\n@::Web::Admin.only( )\ndef f\nend\n";
    let folder = save("fmt", &[("app/main.dzg", ugly)]);
    for _ in 0..2 {
        let (_, errors, code) = run_with(&folder, &["fmt"], "");
        assert_eq!((errors.as_str(), code), ("", 0));
        let text = fs::read_to_string(folder.join("main.dzg")).unwrap();
        let pretty = ugly.replace("( \"/\" )", "(\"/\")").replace("( )", "()");
        assert_eq!(text, pretty);
    }
}

#[test]
fn console() {
    let folder = save("console", &[]);
    let input =
        "@Web.logged\ndef a\nend\na\n@logged\ndef b\nend\nuse Web\n@logged\ndef b\nend\nb\n";
    let (out, errors, code) = run_with(&folder, &["console"], input);
    assert_eq!(code, 0, "{errors}");
    assert_eq!(out, "web a\n=> nil\nweb b\n=> nil\n", "{errors}");
    let errors: Vec<&str> = errors
        .lines()
        .filter(|line| line.starts_with("(console "))
        .collect();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("`use Web`"), "{errors:?}");
}

#[test]
fn dynamic_file() {
    let main =
        "# dynamic\nuse Web\n@logged\ndef a(x)\n  puts x\nend\n@Web.logged\ndef b\nend\na(1)\nb\n";
    check_run("dynamic", &[("app/main.dzg", main)], "web a\n1\nweb b\n");
}

#[test]
fn doc() {
    let web = web_with("  # Takes a page.\n  def get : Int\n    1\n  end\n");
    let folder = save("doc", &[("web/web.dzg", &web)]);
    let expected = "Web.logged\n\nPrints the name of the method.\n\nFile:     ../web/web.dzg:3\n";
    check(&folder, &["doc", "Web.logged"], expected);
    let (out, ..) = run_with(&folder, &["doc", "Web.get"], "");
    for part in [
        "Takes a page.",
        "Web.get(path : String)",
        "Answers to a request.",
    ] {
        assert!(out.contains(part), "no {part:?} in {out}");
    }
}

#[test]
fn doc_for_export() {
    let web = save("export", &[]).parent().unwrap().join("web");
    let (json, errors, code) = run_with(&web, &["doc", "--json"], "");
    assert_eq!((errors.as_str(), code), ("", 0));
    let logged = "\"name\":\"Web.logged\",\"kind\":\"decorator\",\"in\":\"Web\"";
    assert!(json.contains(logged), "{json}");
    assert_eq!(run_with(&web, &["doc", "--html", "-o", "site"], "").2, 0);
    let html = fs::read_to_string(web.join("site/Web.html")).unwrap();
    assert!(html.contains("Prints the name of the method."), "{html}");
    assert!(!json.contains("traced") && !html.contains("traced"));
}

#[cfg(unix)]
#[test]
fn build() {
    let main = format!("use Web\n{}", under("@logged\n@Web.get(\"/\")"));
    let folder = save("build", &[("app/main.dzg", &main)]);
    let (_, errors, code) = run_with(&folder, &["build", "-o", "program", "main.dzg"], "");
    assert_eq!((errors.as_str(), code), ("", 0));
    let out = Command::new(folder.join("program")).output().unwrap();
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "web f\nGET /\n1\n");
}

/// The decorators of `examples/decorators.dzg` in a spin.
#[test]
fn example_with_a_spin() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let text = fs::read_to_string(examples.join("decorators.dzg")).unwrap();
    let expected = fs::read_to_string(examples.join("decorators.out")).unwrap();
    let start = text.find("# A decorator wraps").unwrap();
    let end = text.find("class Station").unwrap();
    let web = format!("module Web\n{}end\n", &text[start..end]);
    let main = format!("use Web\n{}{}", &text[..start], &text[end..]);
    let files = [("web/web.dzg", &*web), ("app/main.dzg", &*main)];
    check_run("example", &files, &expected);
    let main = main.replace("use Web\n", "");
    let main = main
        .replace("@logged", "@Web.logged")
        .replace("@retry", "@Web.retry");
    let files = [("web/web.dzg", &*web), ("app/main.dzg", &*main)];
    check_run("example_full", &files, &expected);
}
