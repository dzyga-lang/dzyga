//! Who sees a declaration with `internal`. The `internal` spec.

mod common;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::save_project;

const USES_HTTP: (&str, &str) = ("app/Spinfile", "spin \"http\", path: \"../http\"\n");
const SPINFILE: (&str, &str) = ("http/Spinfile", "");

/// Every kind of declaration that can have `internal`.
const HTTP: (&str, &str) = (
    "http/http.dzg",
    r#"module Http
  mixin Page
    abstract def text : String
  end
  internal class Parser
    include Page
    n : Int = 1
    def text : String
      "parsed"
    end
  end
  internal struct Pair
    x : Int
  end
  internal enum Kind
    big
    small
  end
  internal mixin Named
    def name : String
      "named"
    end
  end
  internal actor Worker
    def go : Int
      2
    end
  end
  internal single actor Cache
    def get : Int
      3
    end
  end
  internal module Wire
    LIMIT = 4
    error Lost
    end
    def go : Int
      5
    end
  end
  internal def secret : Int
    7
  end
  def open : Page
    Parser.new
  end
  def client : Client
    Client.new
  end
  class Client
    private size : Int = 0
    internal class Pool
    end
    internal def drop : Int
      8
    end
    internal def self.build : Client
      Client.new
    end
    internal def limit=(value : Int)
      self.size = value
    end
    def ok : Int
      drop
    end
  end
  mixin Goer
    internal def hidden : Int
      9
    end
    def shown : Int
      hidden
    end
    macro add_got
      quote
        def got : Int
          Http.secret
        end
      end
    end
  end
  mixin Twice
    abstract def two : Int
  end
end
extend Int
  include Http::Twice
  def two : Int
    self * 2
  end
  internal def twice : Int
    self * 2
  end
end
"#,
);

fn save(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let files = files.iter().map(|(name, text)| (*name, text.as_bytes()));
    let folder = save_project(&format!("internal_{name}"), &files.collect::<Vec<_>>());
    fs::canonicalize(folder).unwrap()
}

/// The program `app` with the spin `http`.
fn save_app(name: &str) -> PathBuf {
    save(name, &[USES_HTTP, SPINFILE, HTTP])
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

/// Nothing was run, and the only error stands at `place` and has these words.
#[track_caller]
fn check_error(folder: &Path, args: &[&str], place: &str, words: &[&str]) {
    let (out, errors, code) = run(folder, args);
    assert_eq!((out.as_str(), code), ("", 1), "{errors}");
    let lines = errors.lines().filter(|line| line.contains(".dzg:"));
    let lines: Vec<&str> = lines.collect();
    let [error] = lines[..] else {
        panic!("{errors}");
    };
    assert!(error.starts_with(&format!("{place}: ")), "{error}");
    assert!(!error.contains(": panic: "), "{error}");
    for word in words {
        assert!(error.contains(word), "no {word:?} in {error}");
    }
}

/// Where `part` starts in the text: "2:5".
#[track_caller]
fn place(text: &str, part: &str) -> String {
    let at = text
        .find(part)
        .unwrap_or_else(|| panic!("no {part} in {text}"));
    let line = text[..at].matches('\n').count() + 1;
    let column = at - text[..at].rfind('\n').map_or(0, |end| end + 1) + 1;
    format!("{line}:{column}")
}

/// Each program of `app` has one error at `part`, it has these words.
#[track_caller]
fn check_programs(name: &str, programs: &[(&str, &str, &[&str])]) {
    let folder = save_app(name);
    for (text, part, words) in programs {
        fs::write(folder.join("app/main.dzg"), text).unwrap();
        let place = format!("app/main.dzg:{}", place(text, part));
        check_error(&folder, &["run", "app/main.dzg"], &place, words);
    }
}

/// Runs the program of `app`.
#[track_caller]
fn check_app(name: &str, main: &str, expected: &str) {
    let folder = save_app(name);
    fs::write(folder.join("app/main.dzg"), main).unwrap();
    check(&folder, &["run", "app/main.dzg"], expected);
}

/// Where the error is and what words it has.
type Wrong<'a> = (&'a str, &'a [&'a str]);

/// `text` stands in the module after these types. `None` means that there is no error, else it is at
/// this part and has these words.
const TYPES: &str = "module Http\n  internal class Parser\n  end\n  internal mixin Named\n  end\n  \
                     internal module Wire\n    error Lost\n    end\n  end\n";

#[track_caller]
fn check_module(name: &str, modules: &[(&str, Option<Wrong>)]) {
    let folder = save(name, &[SPINFILE]).join("http");
    for (text, expected) in modules {
        let whole = format!("{TYPES}{text}end\n");
        fs::write(folder.join("http.dzg"), &whole).unwrap();
        match expected {
            None => check(&folder, &["check"], ""),
            Some((part, words)) => {
                let at = TYPES.len() + text.find(part).expect(part);
                let line = whole[..at].matches('\n').count() + 1;
                let column = at - whole[..at].rfind('\n').unwrap();
                let place = format!("http.dzg:{line}:{column}");
                check_error(&folder, &["check"], &place, words);
            }
        }
    }
}

// Names

#[test]
fn every_kind_from_another_package() {
    let name = |text, part| (text, part, &["`internal`", "`http`"][..]);
    check_programs(
        "kinds",
        &[
            name("x = Http::Parser.new\n", "Http"),
            name("x = Http::Pair.new(x: 1)\n", "Http"),
            name("x = Http::Kind.big\n", "Http"),
            name("class A\n  include Http::Named\nend\n", "Http"),
            name("x = Http::Worker.spawn\n", "Http"),
            name("puts Http::Cache.get\n", "Http"),
            name("puts Http::Wire.go\n", "Http"),
            name("puts Http.secret\n", "Http"),
        ],
    );
}

#[test]
fn every_kind_from_the_same_package() {
    let uses = r##"module Http
  class Page2
    include Named
  end
  def all : String
    kind = case Kind.big
    in :big
      "big"
    in :small
      "small"
    end
    parts = [Parser.new.n, Worker.spawn.go, Cache.get, Wire::LIMIT, Wire.go, Pair.new(x: 6).x]
    "#{parts} #{secret} #{kind} #{Client.build.drop}"
  end
end
"##;
    let uses = uses.replace("  class Page2", "  internal class Page2");
    let main = ("app/main.dzg", "puts Http.all, 5.two\n");
    let files = [USES_HTTP, SPINFILE, HTTP, ("http/uses.dzg", &uses), main];
    let folder = save("own", &files);
    check(
        &folder,
        &["run", "app/main.dzg"],
        "[1, 2, 3, 4, 5, 6] 7 big 8\n10\n",
    );
}

#[test]
fn every_place_of_a_name() {
    let name = |text, part| (text, part, &["`Http::Parser`", "`internal`", "`http`"][..]);
    check_programs(
        "places",
        &[
            name("def f(x : Http::Parser)\nend\n", "Http"),
            name("def f(x : Array(Http::Parser?))\nend\n", "Http"),
            name("def f(&block : Http::Parser -> nil)\nend\n", "Http"),
            name("def f : Http::Parser?\n  nil\nend\n", "Http"),
            name("class A < Http::Parser\nend\n", "Http"),
            name("class A\n  x : Http::Parser?\nend\n", "Http"),
            name("def f : Int raises Http::Parser\n  1\nend\n", "Http"),
            name(
                "begin\n  puts 1\nrescue e : Http::Parser\n  puts 2\nend\n",
                "Http",
            ),
            name(
                "case Http.open\nin _ : Http::Parser\n  puts 1\nin _\n  puts 2\nend\n",
                "Http::Parser",
            ),
            name(
                "case Http.open\nin Http::Parser\n  puts 1\nin _\n  puts 2\nend\n",
                "Http::Parser",
            ),
            name("x : Dynamic = 1\nputs x.as(Http::Parser)\n", "Http"),
            name("extend Http::Parser as X\nend\n", "Http"),
            name(
                "def none(type : Type(T)) : Array(T) forall T\n  []\nend\nx = none(Http::Parser)\n",
                "Http",
            ),
            name("x = Http::Parser.new\n", "Http"),
            name("x = ::Http::Parser.new\n", "::Http"),
        ],
    );
}

#[test]
fn dynamic_file() {
    let words = &["`internal`", "`http`"][..];
    check_programs(
        "dynamic_names",
        &[
            ("# dynamic\nx = Http::Parser.new\n", "Http", words),
            ("# dynamic\nputs Http.secret\n", "Http", words),
            ("# dynamic\ndef f(x : Http::Parser)\nend\n", "Http", words),
        ],
    );
}

#[test]
fn program_without_spins() {
    let types = "internal class Parser\n  def go : Int\n    1\n  end\nend\ninternal def go : Int\n  2\n\
                 end\nmodule Shop\n  internal class Cart\n    internal def go : Int\n      3\n    end\n  \
                 end\n  internal def go : Int\n    4\n  end\nend\n";
    let main = "puts Parser.new.go, go, Shop::Cart.new.go, Shop.go\n";
    let files = [
        ("Spinfile", "dzyga \"0.1\"\n"),
        ("lib/types.dzg", types),
        ("main.dzg", main),
    ];
    let folder = save("no_spins", &files);
    check(&folder, &["run", "main.dzg"], "1\n2\n3\n4\n");
}

#[test]
fn spin_uses_a_spin() {
    let money = "module Money\n  internal def secret : Int\n    1\n  end\nend\n";
    let billing = "module Billing\n  def bill : Int\n    Money.secret\n  end\nend\n";
    let files = [
        ("shop/Spinfile", "spin \"billing\", path: \"../billing\"\n"),
        ("shop/main.dzg", "puts Billing.bill\n"),
        ("billing/Spinfile", "spin \"money\", path: \"../money\"\n"),
        ("billing/billing.dzg", billing),
        ("money/Spinfile", ""),
        ("money/money.dzg", money),
    ];
    let folder = save("chain", &files);
    check_error(
        &folder,
        &["run", "shop/main.dzg"],
        "billing/billing.dzg:3:5",
        &["`Money.secret`", "`internal`", "`money`"],
    );
}

// What is inside

#[test]
fn everything_in_an_internal_module() {
    let words = &["`Http::Wire`", "`internal`", "`http`"][..];
    let rescue = "begin\n  puts 1\nrescue e : Http::Wire::Lost\n  puts 2\nend\n";
    check_programs(
        "inside",
        &[
            (rescue, "Http", words),
            (
                "def f : Int raises Http::Wire::Lost\n  1\nend\n",
                "Http",
                words,
            ),
            ("puts Http::Wire::LIMIT\n", "Http", words),
            ("puts Http::Wire.go\n", "Http", words),
        ],
    );
}

#[test]
fn parts_of_a_module() {
    let closed = "module Http\n  internal module Wire\n  end\nend\n";
    let open = "module Http\n  module Wire\n  end\nend\n";
    for (name, first, second, place) in [
        ("parts_1", closed, open, "b.dzg:2:10"),
        ("parts_2", open, closed, "a.dzg:2:10"),
    ] {
        let files = [SPINFILE, ("http/a.dzg", first), ("http/b.dzg", second)];
        let folder = save(name, &files).join("http");
        let (_, errors, code) = run(&folder, &["check"]);
        assert_eq!(code, 1, "{errors}");
        assert!(errors.starts_with(&format!("{place}: ")), "{errors}");
        assert!(errors.contains("`internal`"), "{errors}");
    }
    let files = [SPINFILE, ("http/a.dzg", closed), ("http/b.dzg", closed)];
    check(&save("parts_3", &files).join("http"), &["check"], "");
}

// Methods

#[test]
fn internal_methods() {
    let client = "client = Http.client\n";
    let setter = format!("{client}client.limit = 5\n");
    let call = format!("{client}puts client.drop\n");
    let maybe = "def f(client : Http::Client?)\n  puts client?.drop\nend\n";
    check_programs(
        "methods",
        &[
            (&call, "client.drop", &["`drop`", "`internal`", "`http`"]),
            (maybe, "client?.", &["`drop`", "`internal`", "`http`"]),
            (
                "[Http.client].each(&:drop)\n",
                "&:drop",
                &["`drop`", "`internal`", "`http`"],
            ),
            (
                "x = Http::Client.build\n",
                "Http",
                &["`build`", "`internal`", "`http`"],
            ),
            (
                &setter,
                "client.limit",
                &["`limit=`", "`internal`", "`http`"],
            ),
            (
                "puts 5.twice\n",
                "5.twice",
                &["`twice`", "`internal`", "`http`"],
            ),
        ],
    );
}

#[test]
fn value_of_an_unknown_type() {
    let folder = save_app("unknown");
    for (text, place, name) in [
        ("# dynamic\nHttp.client.drop\n", "2:1", "`drop`"),
        (
            "# dynamic\nc = Http.client\nc.limit = 4\n",
            "3:1",
            "`limit=`",
        ),
        ("# dynamic\nputs Http.client.send(:drop)\n", "2:6", "`drop`"),
        ("# dynamic\nputs 5.twice\n", "2:6", "`twice`"),
    ] {
        fs::write(folder.join("app/main.dzg"), text).unwrap();
        let (out, errors, code) = run(&folder, &["run", "app/main.dzg"]);
        assert_eq!((&*out, code), ("", 1), "{errors}");
        let start = format!("app/main.dzg:{place}: NoMethodError: {name} is an `internal` method");
        assert!(errors.starts_with(&start), "{errors}");
        assert!(errors.contains("`http`"), "{errors}");
    }
}

#[test]
fn rescue_of_a_closed_call() {
    let main = "# dynamic\nbegin\n  Http.client.drop\nrescue e : NoMethodError\n  puts 1\nend\n";
    check_app("rescue", main, "1\n");
}

/// Only the name of the class is closed.
#[test]
fn object_of_an_internal_class() {
    let main = "puts Http.open.text\n";
    check_app("object", main, "parsed\n");
    check_app("object_dynamic", &format!("# dynamic\n{main}"), "parsed\n");
}

#[test]
fn stub_of_an_internal_function() {
    let folder = save_app("stub").join("app");
    let test = |head: &str, body: &str| {
        format!("test \"a\" do\n  stub {head}\n    {body}\n  end\n  assert 1 == 1\nend\n")
    };
    let function = test("Http.secret : Int", "5");
    let method = test("Http::Client.build : Http::Client", "Http.client");
    for (text, name) in [(function, "secret"), (method, "build")] {
        fs::write(folder.join("a_test.dzg"), &text).unwrap();
        let place = format!("a_test.dzg:{}", place(&text, name));
        check_error(&folder, &["test"], &place, &[name, "`internal`", "`http`"]);
    }
}

/// The method of a public actor is closed however it is called, a decorator above it changes nothing.
#[test]
fn internal_methods_of_actors_and_with_a_decorator() {
    let http = "module Http\n  actor Acc\n    internal def drop : Int\n      5\n    end\n  end\n  \
                single actor Metrics\n    internal def drop : Int\n      6\n    end\n  end\n  \
                class Client\n    @memoized\n    internal def drop : Int\n      7\n    end\n  end\n  \
                def all : Array(Int)\n    acc = Acc.spawn\n    \
                [acc.drop, acc.async.drop.await, acc.within(1.seconds).drop, Metrics.drop, \
                Client.new.drop]\n  end\nend\n";
    let files = [
        USES_HTTP,
        SPINFILE,
        ("http/http.dzg", http),
        ("app/main.dzg", "puts Http.all\n"),
    ];
    let folder = save("actors", &files);
    let run_main = ["run", "app/main.dzg"];
    check(&folder, &run_main, "[5, 5, 5, 6, 7]\n");
    for call in [
        "Http::Acc.spawn.drop",
        "Http::Acc.spawn.async.drop",
        "Http::Acc.spawn.within(1.seconds).drop",
        "Http::Metrics.drop",
        "Http::Metrics.async.drop",
        "Http::Client.new.drop",
    ] {
        let words = &["`drop`", "`internal`", "`http`"];
        fs::write(folder.join("app/main.dzg"), format!("{call}\n")).unwrap();
        check_error(&folder, &run_main, "app/main.dzg:1:1", words);
        fs::write(folder.join("app/main.dzg"), format!("# dynamic\n{call}\n")).unwrap();
        let (out, errors, code) = run(&folder, &run_main);
        assert_eq!((&*out, code), ("", 1), "{errors}");
        let start = "app/main.dzg:2:1: NoMethodError: `drop` is an `internal` method";
        assert!(errors.starts_with(start), "{errors}");
    }
}

// A subclass in another package

/// `class Mine < Http::Client` with this text inside.
fn mine(text: &str) -> String {
    format!("class Mine < Http::Client\n{text}end\n")
}

#[test]
fn method_of_an_ancestor() {
    let words = &["`drop`", "`internal`", "`http`"][..];
    let bare = mine("  def a : Int\n    drop\n  end\n");
    let itself = mine("  def a : Int\n    self.drop\n  end\n");
    let mixin = "class A\n  include Http::Goer\n  def a : Int\n    hidden\n  end\nend\n";
    let class = mine("  def self.a : Int\n    build\n    1\n  end\n");
    check_programs(
        "ancestor",
        &[
            (&bare, "drop", words),
            (&itself, "self.drop", words),
            (mixin, "hidden", &["`hidden`", "`internal`", "`http`"]),
            (&class, "build", &["`build`", "`internal`", "`http`"]),
        ],
    );
    let main = "class A\n  include Http::Goer\nend\nputs A.new.shown, Http.client.ok\n";
    check_app("ancestor_inside", main, "9\n8\n");
}

#[test]
fn the_name_is_taken() {
    let method = mine("  def drop : Int\n    1\n  end\n");
    let class_method = mine("  def self.build : Http::Client\n    Http.client\n  end\n");
    check_programs(
        "taken",
        &[
            (
                &method,
                "def drop",
                &["`drop`", "`internal`", "another name"],
            ),
            (
                &class_method,
                "def self.build",
                &["`build`", "`internal`", "another name"],
            ),
        ],
    );
}

/// The method of the ancestor does not fit a mixin of the program: nobody can call it here.
#[test]
fn mixin_needs_a_foreign_internal_method() {
    let main = "mixin Need\n  abstract def drop : Int\nend\nclass Mine < Http::Client\n  include Need\n\
                end\n";
    let words = &["`drop`", "`internal`", "`http`"][..];
    check_programs("foreign_need", &[(main, "Need\nend", words)]);
}

#[test]
fn type_with_the_same_name() {
    let pool = "class Pool\n  n : Int = 5\nend\n";
    let mine = mine("  def a : Int\n    Pool.new.n\n  end\n");
    check_app(
        "same_type",
        &format!("{pool}{mine}puts Mine.new.a\n"),
        "5\n",
    );
}

// Public declarations

#[test]
fn internal_type_in_a_function() {
    let at = Some(("Parser", &["`Http::Parser`", "`internal`", "public"][..]));
    check_module(
        "signatures",
        &[
            ("  def f(x : Parser)\n  end\n", at),
            ("  def f(&block : Parser -> nil)\n  end\n", at),
            ("  def f(x : (Int, Parser))\n  end\n", at),
            ("  def f : Parser\n    Parser.new\n  end\n", at),
            ("  def f : Array(Parser?)\n    []\n  end\n", at),
            ("  class A\n    def f(x : Parser)\n    end\n  end\n", at),
            (
                "  class A\n    def self.f(x : Parser)\n    end\n  end\n",
                at,
            ),
            ("  actor A\n    def f(x : Parser)\n    end\n  end\n", at),
            ("  mixin A\n    abstract def f(x : Parser)\n  end\n", at),
            ("  module Deep\n    def f(x : Parser)\n    end\n  end\n", at),
        ],
    );
}

#[test]
fn internal_error_in_raises() {
    let at = Some(("Wire::Lost", &["`Http::Wire::Lost`", "`internal`"][..]));
    let text = "  def f : Int raises Wire::Lost\n    1\n  end\n";
    check_module("raises", &[(text, at)]);
}

#[test]
fn internal_type_in_data() {
    let at = Some(("Parser", &["`Http::Parser`", "`internal`"][..]));
    check_module(
        "data",
        &[
            ("  class A\n    parser : Parser\n  end\n", at),
            ("  error A\n    parser : Parser\n  end\n", at),
            ("  enum A\n    ready(parser : Parser)\n  end\n", at),
            ("  MAIN : Array(Parser) = []\n", at),
        ],
    );
    // The type of the value is not written.
    let kind = "  internal enum Kind\n    big\n  end\n  MAIN = [{\"a\" => Kind.big}]\n";
    let shared = "  internal enum Kind\n    big\n  end\n  shared Hits : Table(String, Kind)\n";
    let words = &["`Http::Kind`", "`internal`"][..];
    check_module(
        "constants",
        &[
            (kind, Some(("[{", words))),
            (shared, Some(("Kind)", words))),
        ],
    );
}

#[test]
fn internal_ancestor() {
    let parent = Some(("Parser", &["`Http::Parser`", "class `Http::A`"][..]));
    let mixin = Some(("Named", &["`Http::Named`", "class `Http::A`"][..]));
    let args = "  class Box(T)\n  end\n  class A < Box(Parser)\n  end\n";
    check_module(
        "ancestors",
        &[
            ("  class A < Parser\n  end\n", parent),
            ("  class A\n    include Named\n  end\n", mixin),
            (args, parent),
        ],
    );
}

#[test]
fn hidden_declarations_name_everything() {
    let private = "  class A\n    private x : Parser?\n    private def f : Parser\n      Parser.new\n    \
                   end\n    internal def g : Parser\n      f\n    end\n  end\n";
    let class = "  internal class A < Parser\n    x : Parser?\n    def f : Parser\n      Parser.new\n    \
                 end\n    class In\n      y : Parser?\n    end\n  end\n";
    let module = "  internal module Deep\n    MAIN : Array(Parser) = []\n    def f : Parser\n      \
                  Parser.new\n    end\n  end\n";
    let function = "  internal def f : Parser\n    Parser.new\n  end\n";
    check_module(
        "hidden",
        &[
            (private, None),
            (class, None),
            (module, None),
            (function, None),
        ],
    );
}

/// `extend` with a mixin is seen everywhere.
#[test]
fn internal_mixin_in_extend() {
    let text =
        "module Http\n  internal mixin Named\n  end\nend\nextend Int\n  include Http::Named\nend\n";
    let folder = save("extend", &[SPINFILE, ("http/http.dzg", text)]).join("http");
    let words = &["`Http::Named`", "`internal`"];
    check_error(&folder, &["check"], "http.dzg:6:11", words);
}

#[test]
fn internal_function_in_rust() {
    let http = "module Http\n  internal rust def fast(a : Int) : Int\nend\n";
    let cargo = "[package]\nname = \"native\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
    let files = [
        USES_HTTP,
        ("http/Spinfile", "rust \"native\"\n"),
        ("http/http.dzg", http),
        ("http/native/Cargo.toml", cargo),
        (
            "http/native/src/lib.rs",
            "pub fn fast(a: i64) -> i64 { a }\n",
        ),
        ("app/main.dzg", "puts Http.fast(1)\n"),
    ];
    let folder = save("rust", &files);
    let words = &["`Http.fast`", "`internal`", "`http`"];
    check_error(&folder, &["run", "app/main.dzg"], "app/main.dzg:1:6", words);
}

#[test]
fn app_without_modules() {
    let main = "internal class Parser\n  n : Int = 5\nend\ndef parse : Parser\n  Parser.new\nend\n\
                class Page\n  parser : Parser = Parser.new\nend\nputs parse.n, Page.new.parser.n\n";
    check_app("top", main, "5\n5\n");
}

#[test]
fn check_of_a_spin_and_of_its_user() {
    let http = "module Http\n  internal class Parser\n  end\n  def open : Parser\n    Parser.new\n  end\n\
                end\n";
    let files = [
        USES_HTTP,
        SPINFILE,
        ("http/http.dzg", http),
        ("app/main.dzg", "puts 1\n"),
    ];
    let folder = save("both", &files);
    let words = &["`Http::Parser`", "`internal`", "`open`"];
    let own = folder.join("http");
    check_error(&own, &["check"], "http.dzg:4:14", words);
    let app = folder.join("app");
    check_error(&app, &["check"], "../http/http.dzg:4:14", words);
    let dynamic = format!("# dynamic\n{http}");
    fs::write(own.join("http.dzg"), dynamic).unwrap();
    check_error(&own, &["check"], "http.dzg:5:14", words);
}

// Methods that everybody needs

#[test]
fn public_method_of_an_ancestor() {
    let animal = "  class Animal\n    age : Int = 1\n    def voice : String\n      \"a\"\n    end\n    \
                  def self.kind : Int\n      1\n    end\n  end\n";
    let dog = |text: &str| format!("{animal}  class Dog < Animal\n    internal {text}\n  end\n");
    let voice = dog("def voice : String\n      \"b\"\n    end");
    let age = dog("def age : Int\n      2\n    end");
    let kind = dog("def self.kind : Int\n      2\n    end");
    let names = |name: &'static str| [name, "class `Http::Animal`"];
    let place = |text: &str| text[text.find("internal").unwrap() + 9..].to_string();
    let (voice_at, age_at, kind_at) = (place(&voice), place(&age), place(&kind));
    check_module(
        "public_ancestor",
        &[
            (&voice, Some((&voice_at, &names("`voice`")))),
            (&age, Some((&age_at, &names("`age`")))),
            (&kind, Some((&kind_at, &names("`kind`")))),
        ],
    );
}

#[test]
fn method_that_a_mixin_needs() {
    let text = "  mixin Goer\n    abstract def go : Int\n  end\n  class A\n    include Goer\n    \
                internal def go : Int\n      1\n    end\n  end\n";
    let closed = text.replace("  mixin", "  internal mixin");
    let closed = closed.replace("  class", "  internal class");
    let words = &["`go`", "mixin `Http::Goer`", "`internal`"][..];
    check_module(
        "need",
        &[
            (text, Some(("def go : Int\n      1", words))),
            (&closed, None),
        ],
    );
}

#[test]
fn methods_of_the_language() {
    let class = |text: &str| format!("  class A\n    include Enumerable(Int)\n{text}  end\n");
    let each = "    def each(&block : Int -> nil)\n    end\n";
    let method = |text: &str| class(&format!("{each}    internal {text}\n    end\n"));
    let plus = method("def +(other : A) : A\n      other");
    let text = method("def to_s : String\n      \"a\"");
    let new = method("def self.new : A\n      super()");
    let hash = method("def hash : Int\n      1");
    let first = method("def map : Int\n      1");
    let own_each = class("    internal def each(&block : Int -> nil)\n    end\n");
    let words = &["`internal"][..];
    check_module(
        "language",
        &[
            (&plus, Some(("def +", words))),
            (&text, Some(("def to_s", words))),
            (&new, Some(("def self.new", words))),
            (&hash, Some(("def hash", words))),
            (&first, Some(("def map", words))),
            (&own_each, Some(("def each", words))),
        ],
    );
}

// `extend`

/// Types are looked up where the `extend` is written, not in the class of the spin.
#[test]
fn extend_of_a_class_of_a_spin() {
    let main = "class Parser\n  n : Int = 5\nend\nmixin Reads\n  abstract def f(x : Parser) : Int\nend\n\
                extend Http::Client\n  include Reads\n  def f(x : Parser) : Int\n    x.n + helper\n  end\n  \
                internal def helper : Int\n    1\n  end\nend\n\
                puts Http.client.f(Parser.new), Http.client.helper\n";
    check_app("extend_class", main, "6\n1\n");
}

/// A mixin must not open an `internal` method of a spin.
#[test]
fn extend_with_a_mixin_that_needs_an_internal_method() {
    let text = "mixin Need\n  abstract def drop : Int\nend\nextend Http::Client\n  include Need\nend\n\
                def f(n : Need) : Int\n  n.drop\nend\nputs f(Http.client)\n";
    let closed = format!("internal {text}");
    let dynamic = format!("# dynamic\n{closed}");
    let words = &["`drop`", "`internal`", "`http`"][..];
    check_programs(
        "extend_need",
        &[
            (text, "Need\nend\ndef", words),
            (&closed, "Need\nend\ndef", words),
            (&dynamic, "Need\nend\ndef", words),
        ],
    );
}

#[test]
fn extend_of_an_internal_type() {
    let types = "module Shop\n  internal enum Kind\n    big\n  end\n  internal class Cart\n  end\n  \
                 internal mixin Named\n    def name : Int\n      5\n    end\n  end\nend\n";
    let extend = "extend Shop::Kind\n  include Shop::Named\nend\nextend Shop::Cart\n  \
                  include Shop::Named\nend\nputs Shop::Kind.big.name, Shop::Cart.new.name\n";
    check_app("extend_internal", &format!("{types}{extend}"), "5\n5\n");
    // Everybody sees this `enum`.
    let open = types.replace("internal enum", "enum");
    let main = format!("{open}extend Shop::Kind\n  include Shop::Named\nend\n");
    let words = &["`Shop::Named`", "`internal`"][..];
    check_programs("extend_open", &[(&main, "Shop::Named\nend", words)]);
}

/// The same `internal` name in two spins: each one calls its own method.
#[test]
fn the_same_internal_method_in_two_spins() {
    let spin = |module: &str, times: &str| {
        format!(
            "module {module}\n  mixin Two\n    abstract def two{times} : Int\n  end\n  def go : Int\n    \
             5.twice\n  end\nend\nextend Int\n  include {module}::Two\n  def two{times} : Int\n    \
             twice + self.twice\n  end\n  internal def twice : Int\n    self * {times}\n  end\nend\n"
        )
    };
    let (http, money) = (spin("Http", "2"), spin("Money", "3"));
    let uses = "spin \"http\", path: \"../http\"\nspin \"money\", path: \"../money\"\n";
    let files = [
        ("app/Spinfile", uses),
        SPINFILE,
        ("money/Spinfile", ""),
        ("http/http.dzg", &http),
        ("money/money.dzg", &money),
        ("app/main.dzg", "puts Http.go, Money.go, 5.two2, 5.two3\n"),
    ];
    let folder = save("two_spins", &files);
    let run_main = ["run", "app/main.dzg"];
    check(&folder, &run_main, "10\n15\n20\n30\n");
    for name in ["http/http.dzg", "money/money.dzg"] {
        let text = fs::read_to_string(folder.join(name)).unwrap();
        fs::write(folder.join(name), format!("# dynamic\n{text}")).unwrap();
    }
    let main = "puts Http.go, Money.go, 5.two2, 5.two3\n";
    fs::write(folder.join("app/main.dzg"), main).unwrap();
    check(&folder, &run_main, "10\n15\n20\n30\n");
    fs::write(folder.join("app/main.dzg"), "puts 5.twice\n").unwrap();
    let words = &["`twice`", "`internal`"][..];
    check_error(&folder, &run_main, "app/main.dzg:1:6", words);
    // An open method is seen in the other spin too.
    let open = money.replace("internal def", "def");
    fs::write(folder.join("money/money.dzg"), open).unwrap();
    let place = format!(
        "money/money.dzg:{}",
        place(&money.replace("internal def", "def"), "twice : Int")
    );
    check_error(&folder, &run_main, &place, &["another `extend`", "`twice`"]);
}

// Macros

#[test]
fn macro_of_a_spin() {
    let main = "class A\n  include Http::Goer\n  add_got()\nend\nputs A.new.got\n";
    let words = &["`add_got`", "`Http.secret`", "`internal`", "`http`"][..];
    check_programs("macro", &[(main, "add_got", words)]);
    let own = "module Http\n  class Own\n    include Goer\n    add_got()\n  end\nend\n";
    let files = [
        USES_HTTP,
        SPINFILE,
        HTTP,
        ("http/own.dzg", own),
        ("app/main.dzg", "puts Http::Own.new.got\n"),
    ];
    check(&save("own_macro", &files), &["run", "app/main.dzg"], "7\n");
}

// Commands

#[test]
fn tests_of_a_spin() {
    let test = "test \"own\" do\n  assert Http.secret == 7\n  assert Http::Parser.new.n == 1\n  \
                assert Http.client.drop == 8\nend\n";
    let folder = save("tests", &[SPINFILE, HTTP, ("http/a_test.dzg", test)]);
    let expected = "a_test.dzg\n  ✓ own\n\nTests: 1, all passed\n";
    check(&folder.join("http"), &["test"], expected);
}

#[test]
fn console() {
    let folder = save_app("console");
    let input = "Http.secret\nHttp.open.text\nx = Http::Parser.new\nc = Http.client\nc.drop\n";
    let (out, errors, code) = run_with(&folder.join("app"), &["console"], input);
    assert_eq!((&*out, code), ("=> \"parsed\"\n=> Http::Client()\n", 0));
    for start in [
        "(console 1):1:1: `Http.secret`",
        "(console 3):1:5: `Http::Parser`",
    ] {
        assert!(errors.contains(start), "{errors}");
    }
    assert!(errors.contains("(console 5):1:1: `drop`"), "{errors}");
    // The spin itself sees everything, and `internal` of the console too.
    let input = "Http.secret\nHttp::Parser.new.n\ninternal class A\n  n : Int = 5\nend\nA.new.n\n";
    let (out, errors, code) = run_with(&folder.join("http"), &["console"], input);
    assert_eq!((&*out, &*errors, code), ("=> 7\n=> 1\n=> 5\n", "", 0));
}

/// The debugger sees what the code at the stop sees.
#[test]
fn debugger() {
    let stop = "module Http\n  def stop : Int\n    debugger\n    5\n  end\nend\n";
    let main = "x = 1\ndebugger\nputs Http.stop\n";
    let files = [
        USES_HTTP,
        SPINFILE,
        HTTP,
        ("http/stop.dzg", stop),
        ("app/main.dzg", main),
    ];
    let folder = save("debugger", &files);
    let input = "Http.secret\ncontinue\nHttp.secret\nHttp::Parser.new.n\ncontinue\n";
    let (out, errors, code) = run_with(&folder, &["run", "app/main.dzg"], input);
    assert_eq!((&*out, code), ("5\n", 0), "{errors}");
    let wrong = "(debug 1):1:1: `Http.secret` is `internal`";
    assert!(errors.contains(wrong), "{errors}");
    assert!(
        errors.contains("=> 7") && errors.contains("=> 1"),
        "{errors}"
    );
}

#[test]
fn no_description() {
    let folder = save_app("doc").join("app");
    for name in ["Http.secret", "Http::Parser", "Http::Client.drop"] {
        let (out, errors, code) = run(&folder, &["doc", name]);
        assert_eq!((&*out, code), ("", 1), "{errors}");
        assert!(
            errors.contains(&format!("`{name}` is `internal`")),
            "{errors}"
        );
    }
}

#[test]
fn second_names_of_types() {
    let shop = "module Http\n  class Row\n    n : Int\n  end\n  type Rows = Array(Row)\n  \
                internal type Raw = Array(Int)\n  def raw : Int\n    x : Raw = [6]\n    x[0]\n  \
                end\nend\n";
    let use_it = "rows : Http::Rows = [Http::Row.new(n: 5)]\nputs rows[0].n, Http.raw\n";
    let main = ("app/main.dzg", use_it);
    let folder = save(
        "type_names",
        &[USES_HTTP, SPINFILE, ("http/http.dzg", shop), main],
    );
    check(&folder, &["run", "app/main.dzg"], "5\n6\n");
    fs::write(folder.join("app/main.dzg"), "x : Http::Raw = [1]\n").unwrap();
    let words = ["`Http::Raw`", "`internal`", "`http`"];
    check_error(
        &folder,
        &["check", "app/main.dzg"],
        "app/main.dzg:1:5",
        &words,
    );
    let closed = ["`Http::Parser`", "`internal`"];
    check_module(
        "type_names_open",
        &[
            ("  type All = Array(Parser)\n", Some(("Parser", &closed))),
            ("  internal type All = Array(Parser)\n", None),
        ],
    );
}
