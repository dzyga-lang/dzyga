//! `patch Http::Client` and `dzyga patch`. The `patch` spec. Spins are folders next to the project,
//! nothing uses the network. The editor is in `lsp.rs`.

mod common;

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use common::save_project;

/// The spin that most tests fix.
const HTTP: &str = r#"module Http
  error Timeout
  end

  class Socket
    text : String
    open : Bool = true

    def close
      open = false
    end

    def open? : Bool
      open
    end
  end

  internal def limit : Int
    100
  end

  # Reads pages.
  class Client
    private total : Int = 0

    def self.open(name : String) : String
      "open #{name}"
    end

    def get(text : String, times : Int = 1) : String raises Timeout
      read_body(Socket.new(text: text), times)
    end

    def count : Int
      total
    end

    # Reads the answer.
    private def read_body(socket : Socket, times : Int) : String raises Timeout
      raise Timeout.new if socket.text == "slow"
      total += times
      "body of #{socket.text}"
    end
  end

  def join(a : Int, b : Int = 2) : Int
    a + b
  end

  def sum : Int
    join(1) + join(1, 1)
  end
end
"#;
const SPEC: &str = "name \"http\"\nversion \"1.3.0\"\ndzyga \"0.1\"\nlicense \"MIT\"\n";
const JOIN: &str =
    "patch Http\n  def join(a : Int, b : Int = 2) : Int\n    original * 10\n  end\nend\n";

/// A project in `app` with the spin `http`.
struct App(PathBuf);

impl App {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let folder = save_project(&format!("patch_{name}"), &[("home/.keep", b"")]);
        let app = Self(fs::canonicalize(folder).unwrap());
        app.save("app/Spinfile", "spin \"http\", path: \"../http\"\n");
        app.save("http/Spinfile", "");
        app.save("http/http.spinspec", SPEC);
        app.save("http/http.dzg", HTTP);
        for (name, text) in files {
            app.save(name, text);
        }
        app
    }

    /// The same after `dzyga install`.
    fn ready(name: &str, files: &[(&str, &str)]) -> Self {
        let app = Self::new(name, files);
        app.install();
        app
    }

    fn save(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn edit(&self, name: &str, old: &str, new: &str) {
        let text = self.read(name);
        assert!(text.contains(old), "no {old:?} in {text}");
        self.save(name, &text.replacen(old, new, 1));
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).unwrap()
    }

    fn has(&self, name: &str) -> bool {
        self.0.join(name).exists()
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

    fn done(&self, folder: &str, args: &[&str], input: &str) -> (String, String, i32) {
        let mut process = self
            .command(folder, args)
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
    fn check_in(&self, folder: &str, args: &[&str], expected: &str) {
        let done = self.done(folder, args, "");
        assert_eq!(done, (expected.into(), String::new(), 0), "{args:?}");
    }

    #[track_caller]
    fn check(&self, args: &[&str], expected: &str) {
        self.check_in("app", args, expected);
    }

    #[track_caller]
    fn runs(&self, expected: &str) {
        self.check(&["run", "main.dzg"], expected);
    }

    #[track_caller]
    fn install(&self) {
        let (_, errors, code) = self.done("app", &["install"], "");
        assert_eq!((&*errors, code), ("", 0));
    }

    /// There is one error, it starts with the place and has these words.
    #[track_caller]
    fn fails_in(&self, folder: &str, args: &[&str], place: &str, words: &[&str]) -> String {
        let (out, errors, code) = self.done(folder, args, "");
        assert_eq!((&*out, code), ("", 1), "{args:?}: {errors}");
        let found = errors.lines().filter(|line| line.contains(".dzg:"));
        let found: Vec<&str> = found.collect();
        let [error] = &found[..] else {
            panic!("{args:?}: {errors}");
        };
        assert!(error.starts_with(&format!("{place}: ")), "{errors}");
        for word in words {
            assert!(errors.contains(word), "no {word:?} in {errors}");
        }
        errors
    }

    #[track_caller]
    fn fails(&self, place: &str, words: &[&str]) -> String {
        self.fails_in("app", &["check"], place, words)
    }
}

/// What the program prints with this patch, after `dzyga install`.
#[track_caller]
fn patched(name: &str, http: &str, patch: &str, main: &str, expected: &str) -> App {
    let app = App::ready(
        name,
        &[
            ("http/http.dzg", http),
            ("app/patches/a.dzg", patch),
            ("app/main.dzg", main),
        ],
    );
    app.runs(expected);
    app
}

/// The error in this patch.
#[track_caller]
fn wrong(name: &str, http: &str, patch: &str, place: &str, words: &[&str]) {
    let app = App::new(
        name,
        &[("http/http.dzg", http), ("app/patches/a.dzg", patch)],
    );
    app.done("app", &["install"], "");
    app.fails(&format!("patches/a.dzg:{place}"), words);
}

// What a patch does

/// The patch that closes the socket after an error.
const CLOSES: &str = r#"# Does not close the socket after a timeout, fixed in 1.4.0
patch Http::Client, until: "1.4.0"
  private def read_body(socket : Socket, times : Int) : String raises Timeout
    original
  rescue e : Timeout
    socket.close
    puts "open: #{socket.open?}"
    raise e
  end
end
"#;
const SLOW: &str = r#"client = Http::Client.new
puts client.get("a")
begin
  puts client.get("slow")
rescue e : Http::Timeout
  puts "timeout"
end
"#;
const SLOW_OUT: &str = "body of a\nopen: false\ntimeout\n";

#[test]
fn example_from_the_decision() {
    patched("example", HTTP, CLOSES, SLOW, SLOW_OUT);
}

#[test]
fn code_of_the_spin_gets_the_patch() {
    patched("module", HTTP, JOIN, "puts Http.sum\n", "50\n");
    let patch = "patch Http::Client\n  private def read_body(socket : Socket, times : Int) : String raises Timeout\n    \"new\"\n  end\nend\n";
    let main = "begin\n  puts Http::Client.new.get(\"slow\")\nrescue e : Http::Timeout\n  puts \"no\"\nend\n";
    patched("private", HTTP, patch, main, "new\n");
}

#[test]
fn arguments_of_original() {
    let http = "module Http\n  def add(a : Int, b : Int = 2) : Int\n    a + b\n  end\nend\n";
    let patch = "patch Http\n  def add(a : Int, b : Int = 2) : Int\n    original + original(10) + original(1, b: 1)\n  end\nend\n";
    patched("args", http, patch, "puts Http.add(5)\n", "21\n");
    // The values of the parameters as they are now, like `super`.
    let patch = "patch Http\n  def add(a : Int, b : Int = 2) : Int\n    a = 100\n    original\n  end\nend\n";
    patched("args_now", http, patch, "puts Http.add(5)\n", "102\n");
    let patch =
        "patch Http\n  def add(a : Int, b : Int = 2) : Int\n    original(\"a\")\n  end\nend\n";
    let app = App::ready(
        "args_wrong",
        &[("http/http.dzg", http), ("app/patches/a.dzg", patch)],
    );
    app.fails("patches/a.dzg:3:14", &["expected `Int`"]);
    app.edit("app/patches/a.dzg", "\"a\"", "1, 2, 3");
    let errors = app.fails("patches/a.dzg:3:20", &["`add`"]);
    assert!(!errors.contains("original#"), "{errors}");
}

#[test]
fn block_of_original() {
    let http = "module Http
  def twice(n : Int, &block : Int -> Int) : Int
    block.call(n) + block.call(n)
  end
end
";
    let patch = "patch Http
  def twice(n : Int, &block : Int -> Int) : Int
    puts original, original(3) { |x| x * 2 }
    puts [1, 2].map { |x| original(x) { |y| y } }
    0
  end
end
";
    let main = "Http.twice(5) { |x| x + 1 }\n";
    patched("block", http, patch, main, "12\n12\n[2, 4]\n");
}

#[test]
fn borrow_of_original() {
    let http = "module Http
  def fill(items : borrow mut Array(Int), count : Int)
    items << count
  end
  class Box
    total : Int = 0
    def total : Int
      total
    end
    def take(items : borrow mut Array(Int), *more : Int)
      items << more.size
      total += 1
    end
  end
end
";
    let patch = "patch Http
  def fill(items : borrow mut Array(Int), count : Int)
    original
    original(items, 7)
  end
end
patch Http::Box
  def take(items : borrow mut Array(Int), *more : Int)
    original
    original
  end
end
";
    let main = "list = [1]\nHttp.fill(list, 2)\nbox = Http::Box.new\nbox.take(list, 5, 6, 7)\nputs list, box.total\n";
    patched("borrow", http, patch, main, "[1, 2, 7, 3, 3]\n2\n");
}

#[test]
fn class_methods() {
    let patch = "patch Http::Client\n  def self.open(name : String) : String\n    \"#{original}, #{original(\"b\")}\"\n  end\nend\n";
    patched(
        "self",
        HTTP,
        patch,
        "puts Http::Client.open(\"a\")\n",
        "open a, open b\n",
    );
}

#[test]
fn children() {
    let http = "module Http
  class Base
    def name : String
      \"base\"
    end
  end
  class Child < Base
  end
  class Own < Base
    def name : String
      \"own of #{super}\"
    end
  end
end
";
    let patch = "patch Http::Base\n  def name : String\n    \"new #{original}\"\n  end\nend\n";
    let main = "class Mine < Http::Base\nend\nputs Http::Child.new.name, Http::Own.new.name, Mine.new.name\n";
    patched(
        "children",
        http,
        patch,
        main,
        "new base\nown of new base\nnew base\n",
    );
}

#[test]
fn more_precise_result() {
    let http = "module Http
  class Base
    def copy : Base
      Base.new
    end
  end
  class Child < Base
    def copy : Child
      Child.new
    end
    def name : String
      \"child\"
    end
  end
end
";
    let patch = |ty: &str| {
        format!(
            "patch Http::{ty}\n  def copy : {ty}\n    puts \"{ty}\"\n    original\n  end\nend\n"
        )
    };
    let main = "base : Http::Base = Http::Child.new\nputs base.copy, Http::Child.new.copy.name\n";
    let child = "Child\nChild\nHttp::Child()\nchild\n";
    patched("precise_child", http, &patch("Child"), main, child);
    // A patch of the parent does not touch the method of the heir.
    let base = "Http::Child()\nchild\n";
    patched("precise_base", http, &patch("Base"), main, base);
}

#[test]
fn patched_method_calls_the_parent() {
    let http = "module Http
  class Base
    def name : String
      \"base\"
    end
  end
  class Child < Base
    def name : String
      \"old #{super}\"
    end
  end
end
";
    let patch =
        "patch Http::Child\n  def name : String\n    \"new #{super}, #{original}\"\n  end\nend\n";
    let main = "puts Http::Child.new.name\n";
    patched("super", http, patch, main, "new base, old base\n");
}

const NAMED: &str = "module Http
  mixin Named
    count : Int = 0
    def name : String
      count += 1
      \"named #{count}\"
    end
  end
  class Page
    include Named
  end
end
";

#[test]
fn mixins() {
    let patch = "patch Http::Named\n  def name : String\n    count += 10\n    \"new #{original}\"\n  end\nend\n";
    let main = "class Mine\n  include Http::Named\nend\nputs Http::Page.new.name, Mine.new.name\n";
    patched("mixin", NAMED, patch, main, "new named 11\nnew named 11\n");
}

#[test]
fn structs_and_actors() {
    let http = "module Http
  struct Point
    x : Int
    def twice : Int
      x * 2
    end
  end
  actor Counter
    total : Int = 0
    def on_start
      puts \"start\"
    end
    def add(n : Int) : Int
      total += n
      total
    end
  end
end
";
    let patch = "patch Http::Point
  def twice : Int
    original + x
  end
end
patch Http::Counter
  def on_start
    original
    puts \"more\"
  end
  def add(n : Int) : Int
    total += 100
    original
  end
end
";
    let main = "puts Http::Point.new(x: 2).twice\ncounter = Http::Counter.spawn\nputs counter.add(1), counter.add(1)\n";
    patched("actor", http, patch, main, "6\nstart\nmore\n101\n202\n");
}

#[test]
fn forall_decorator_and_contract() {
    let http = "module Http
  def first(items : Array(T), other : T) : T forall T
    items[0] ?? other
  end
  class Page
    @memoized
    def slow(n : Int) : Int
      puts \"slow\"
      n
    end
  end
  def half(n : Int) : Int
    requires n > 0
    n / 2
  end
end
";
    let patch = "patch Http
  def first(items : Array(T), other : T) : T forall T
    puts \"first\"
    original
  end
  def half(n : Int) : Int
    original(n - 10)
  end
end
patch Http::Page
  def slow(n : Int) : Int
    original + original
  end
end
";
    let main = "puts Http.first([1], 2), Http.first([\"a\"], \"b\")\npage = Http::Page.new\nputs page.slow(4), page.slow(4), Http.half(14)\n";
    let app = patched(
        "kinds",
        http,
        patch,
        main,
        "first\nfirst\n1\na\nslow\n8\n8\n2\n",
    );
    app.save("app/main.dzg", "Http.half(4)\n");
    let (_, errors, code) = app.done("app", &["run", "main.dzg"], "");
    assert_eq!(code, 1);
    assert!(errors.contains("n > 0"), "{errors}");
}

#[test]
fn decorator_of_the_spin() {
    let http = "module Http
  decorator logged
    around do |call|
      puts \"log #{call.name}\"
      call.run
    end
  end
  class Page
    @logged
    def size(n : Int) : Int
      n
    end
  end
end
";
    let patch = |decorator: &str| {
        format!(
            "patch Http::Page\n{decorator}  def size(n : Int) : Int\n    original + 1\n  end\nend\n"
        )
    };
    let main = "puts Http::Page.new.size(1)\n";
    let app = patched("logged", http, &patch(""), main, "log size\n2\n");
    for decorator in ["  @logged\n", "  @Http.logged\n"] {
        app.save("app/patches/a.dzg", &patch(decorator));
        app.runs("log size\nlog size\n2\n");
    }
}

/// The marks of a method are the ones in the patch, as other decorators.
#[test]
fn mark_of_the_spin() {
    let http = "module Http
  class Route
    path : String
    code : Int -> Int
  end
  decorator get(path : String)
    mark do |method|
      Route.new(path: \"#{path} #{method.name}\", code: method)
    end
  end
  class Page
    @get(\"/size\")
    def size(n : Int) : Int
      n
    end
    @get(\"/other\")
    def other(n : Int) : Int
      n
    end
  end
end
";
    let patch = |decorator: &str| {
        format!(
            "patch Http::Page\n{decorator}  def size(n : Int) : Int\n    original + 1\n  end\nend\n"
        )
    };
    let main = "for route in marks(Http::Page.new, Http::Route)\n  puts \"#{route.path} \
                #{route.code.call(1)}\"\nend\n";
    let same = "/size size 2\n/other other 1\n";
    let app = patched("marked", http, &patch("  @get(\"/size\")\n"), main, same);
    app.save("app/patches/a.dzg", &patch(""));
    app.runs("/other other 1\n");
}

#[test]
fn all_kinds_of_methods() {
    let http = "module Http
  class Stack(T)
    items : Array(T) = []
    total : Int = 0
    def push(item : T)
      items << item
    end
    def size : Int
      items.size
    end
    def total=(value : Int)
      total = value
    end
    def ==(other : Stack(T)) : Bool
      false
    end
    def hash : Int
      1
    end
    def to_s : String
      \"stack\"
    end
    @memoized
    def slow(n : Int) : Int
      puts \"slow\"
      n
    end
  end
  def kind(n : Int) : String
    in 0 then \"zero\"
    in _ then \"many\"
  end
end
";
    let patch = "patch Http::Stack
  def push(item : T)
    original
    [1].each { |x| original }
    again = ->() { original }
    again.call
  end
  def total=(value : Int)
    original(value + 1)
  end
  def ==(other : Stack(T)) : Bool
    !original
  end
  def to_s : String
    \"new #{original}\"
  end
  @memoized
  def slow(n : Int) : Int
    puts \"new\"
    original + 1
  end
end
patch Http
  def kind(n : Int) : String
    in 1 then \"one\"
    in _ then original
  end
end
";
    let main = "stack = Http::Stack(Int).new
stack.push(5)
stack.total = 3
puts stack.size, stack.total, stack == stack, stack
puts stack.slow(1), stack.slow(1)
puts Http.kind(0), Http.kind(1), Http.kind(2)
";
    let out = "3\n4\ntrue\nnew stack\nnew\nslow\n2\n2\nzero\none\nmany\n";
    patched("all_kinds", http, patch, main, out);
}

#[test]
fn spin_of_another_spin() {
    let app = App::new(
        "far",
        &[
            ("app/Spinfile", "spin \"billing\", path: \"../billing\"\n"),
            ("billing/Spinfile", "spin \"http\", path: \"../http\"\n"),
            (
                "billing/billing.dzg",
                "module Billing\n  def pay : Int\n    Http.join(1)\n  end\nend\n",
            ),
            ("app/patches/a.dzg", JOIN),
            ("app/main.dzg", "puts Billing.pay\n"),
        ],
    );
    app.install();
    app.runs("30\n");
}

// Names

#[test]
fn names_of_the_spin() {
    let http = "module Http
  macro twice(x)
    quote
      $x + $x
    end
  end
  internal def limit : Int
    100
  end
  class Socket
    def name : String
      \"of the spin\"
    end
  end
  class Client
    LIMIT = 5
    private total : Int = 1
    private def own : Int
      total
    end
    def sum : Int
      1
    end
    def total : Int
      total
    end
  end
end
";
    let patch = "patch Http::Client
  def sum : Int
    puts Socket.new.name, Http::Socket.new.name
    total += 1
    total = total + 1
    twice(own + limit) + LIMIT + original
  end
end
";
    let main = "class Socket\nend\nclient = Http::Client.new\nputs client.sum, client.total\n";
    let app = patched(
        "names",
        http,
        patch,
        main,
        "of the spin\nof the spin\n212\n3\n",
    );
    let (out, errors, code) = app.done("app", &["expand", "patches/a.dzg"], "");
    assert_eq!((&*errors, code), ("", 0));
    assert!(
        out.contains("patch Http::Client") && !out.contains("twice"),
        "{out}"
    );
}

#[test]
fn names_of_the_project() {
    let patch = "patch Http\n  def join(a : Int, b : Int = 2) : Int\n    helper\n  end\nend\n";
    let helper = "def helper : Int\n  1\nend\n";
    let app = App::ready(
        "own_names",
        &[("app/patches/a.dzg", patch), ("app/lib/a.dzg", helper)],
    );
    app.fails("patches/a.dzg:3:5", &["helper"]);
}

// What can be patched

#[test]
fn unknown_names() {
    for (name, patch, place, words) in [
        (
            "spin",
            "patch Htp::Client\n  def a\n  end\nend\n",
            "1:7",
            &["no spin with module `Htp`", "`Http`"][..],
        ),
        (
            "type",
            "patch Http::Clent\n  def a\n  end\nend\n",
            "1:7",
            &["has no `Http::Clent`", "`Client`"],
        ),
        (
            "method",
            "patch Http::Client\n  def read_bdy\n  end\nend\n",
            "2:7",
            &["has no `Http::Client#read_bdy`", "`read_body`"],
        ),
        (
            "function",
            "patch Http\n  def jion\n  end\nend\n",
            "2:7",
            &["has no `Http.jion`", "`join`"],
        ),
    ] {
        wrong(&format!("no_{name}"), HTTP, patch, place, words);
    }
}

#[test]
fn not_of_a_spin() {
    let body = "\n  def a\n  end\nend\n";
    for (name, ty, words) in [
        ("own", "Shop::Cart", "change its code there"),
        ("int", "Int", "a part of the language"),
        ("json", "JSON", "a part of the language"),
        ("array", "Array", "a part of the language"),
    ] {
        let patch = format!("patch {ty}{body}");
        let app = App::new(
            &format!("not_{name}"),
            &[
                ("app/patches/a.dzg", &patch),
                (
                    "app/shop.dzg",
                    "module Shop\n  class Cart\n    def a\n    end\n  end\nend\n",
                ),
            ],
        );
        app.fails("patches/a.dzg:1:7", &[words]);
    }
    let patch = format!("patch Array(Int){body}");
    wrong("not_types", HTTP, &patch, "1:12", &["without parentheses"]);
}

#[test]
fn methods_from_another_place() {
    let http = "module Http
  mixin Dsl
    def ask
    end
    macro get(name)
      quote
        def made : Int
          1
        end
      end
    end
  end
  class Base
    def name
    end
  end
  class Client < Base
    include Dsl
    get \"a\"
    def own
    end
    def self.new : Client
      Client.build
    end
  end
  enum Way
    fast
  end
  error Lost
    id : Int
  end
  mixin Shape
    abstract def area : Int
  end
end
extend Http::Client
  def more
  end
end
";
    for (name, patch, place, words) in [
        (
            "parent",
            "patch Http::Client\n  def name\n  end\nend\n",
            "2:7",
            &["patch Http::Base"][..],
        ),
        (
            "mixin",
            "patch Http::Client\n  def ask\n  end\nend\n",
            "2:7",
            &["patch Http::Dsl"],
        ),
        (
            "extend",
            "patch Http::Client\n  def more\n  end\nend\n",
            "2:7",
            &["from `extend`"],
        ),
        (
            "macro",
            "patch Http::Client\n  def made : Int\n    2\n  end\nend\n",
            "2:7",
            &["made by a macro"],
        ),
        (
            "enum",
            "patch Http::Way\n  def a\n  end\nend\n",
            "1:7",
            &["`Http::Way` cannot be patched"],
        ),
        (
            "error",
            "patch Http::Lost\n  def text : String\n    \"\"\n  end\nend\n",
            "1:7",
            &["`Http::Lost` cannot be patched"],
        ),
        (
            "abstract",
            "patch Http::Shape\n  def area : Int\n    1\n  end\nend\n",
            "2:7",
            &["has no body"],
        ),
        (
            "new",
            "patch Http::Client\n  def self.new : Client\n    original\n  end\nend\n",
            "2:12",
            &["not supported yet"],
        ),
        (
            "kind",
            "patch Http::Client\n  def self.own\n  end\nend\n",
            "2:12",
            &["write `def own`"],
        ),
        (
            "rust",
            "patch Http::Client\n  rust def own\nend\n",
            "2:3",
            &["rust def"],
        ),
    ] {
        wrong(&format!("from_{name}"), http, patch, place, words);
    }
}

#[test]
fn two_patches() {
    let app = App::ready("two", &[("app/patches/a.dzg", JOIN)]);
    app.save("app/patches/b.dzg", JOIN);
    app.fails(
        "patches/b.dzg:2:7",
        &["`Http.join` already has a patch in patches/a.dzg:2"],
    );
}

#[test]
fn signatures() {
    let method = |text: &str| format!("patch Http::Client\n  {text}\n    \"\"\n  end\nend\n");
    for (name, text) in [
        (
            "type",
            "private def read_body(socket : Socket, times : Float) : String raises Timeout",
        ),
        (
            "name",
            "private def read_body(socket : Socket, n : Int) : String raises Timeout",
        ),
        (
            "private",
            "def read_body(socket : Socket, times : Int) : String raises Timeout",
        ),
        (
            "raises",
            "private def read_body(socket : Socket, times : Int) : String",
        ),
        (
            "default",
            "private def read_body(socket : Socket, times : Int = 1) : String raises Timeout",
        ),
    ] {
        let column = text.find("read_body").unwrap() + 3;
        let old = "`private def read_body(socket : Socket, times : Int) : String raises Timeout`";
        wrong(
            &format!("header_{name}"),
            HTTP,
            &method(text),
            &format!("2:{column}"),
            &[old],
        );
    }
    let text = "private def read_body(\n    socket : Socket, # it is open\n    times : Int\n  ) : String raises Timeout";
    patched(
        "header_lines",
        HTTP,
        &method(text),
        "puts Http::Client.new.count\n",
        "0\n",
    );
    // `internal` is a part of it too.
    let patch = "patch Http\n  internal def limit : Int\n    original + 1\n  end\nend\n";
    patched("header_internal", HTTP, patch, "puts Http.sum\n", "5\n");
    wrong(
        "header_no_internal",
        HTTP,
        &patch.replace("internal ", ""),
        "2:7",
        &["`internal def limit : Int`"],
    );
}

#[test]
fn only_patches_in_a_file() {
    let method = "\n  def join(a : Int, b : Int = 2) : Int\n    1\n  end\nend\n";
    for (name, code) in [
        ("puts", "puts 1\n"),
        ("def", "def helper : Int\n  1\nend\n"),
    ] {
        let patch = format!("patch Http{method}{code}");
        wrong(
            &format!("near_{name}"),
            HTTP,
            &patch,
            "6:1",
            &["another file"],
        );
    }
    let app = App::new(
        "two_spins",
        &[
            (
                "app/Spinfile",
                "spin \"http\", path: \"../http\"\nspin \"json\", path: \"../json\"\n",
            ),
            ("json/Spinfile", ""),
            (
                "json/json.dzg",
                "module Json\n  def join(a : Int, b : Int = 2) : Int\n    1\n  end\nend\n",
            ),
            (
                "app/patches/a.dzg",
                &format!("patch Http{method}patch Json{method}"),
            ),
        ],
    );
    app.install();
    app.fails("patches/a.dzg:6:7", &["one spin"]);
}

#[test]
fn patch_in_a_spin() {
    let app = App::new(
        "in_spin",
        &[
            ("app/Spinfile", "spin \"billing\", path: \"../billing\"\n"),
            ("billing/Spinfile", "spin \"http\", path: \"../http\"\n"),
            ("billing/a.dzg", JOIN),
            ("app/main.dzg", "puts 1\n"),
        ],
    );
    app.fails("../billing/a.dzg:1:1", &["only the application"]);
}

// `Spinfile.lock`

#[test]
fn not_in_the_lock_yet() {
    let app = App::new(
        "no_lock",
        &[
            ("app/patches/a.dzg", JOIN),
            ("app/main.dzg", "puts Http.join(1)\n"),
        ],
    );
    let run = ["run", "main.dzg"];
    app.fails_in("app", &run, "patches/a.dzg:2:7", &["run `dzyga install`"]);
    app.save("app/Spinfile.lock", "format 1\n");
    app.fails_in("app", &run, "patches/a.dzg:2:7", &["run `dzyga install`"]);
    app.install();
    app.runs("30\n");
    let lock = app.read("app/Spinfile.lock");
    let code = "format 2\n\npatch Http.join\n  | def join(a : Int, b : Int = 2) : Int\n  |   a + b\n  | end\n";
    assert!(lock.ends_with(code), "{lock}");
    app.install();
    assert_eq!(app.read("app/Spinfile.lock"), lock);
    // No patch, no code, and there is nothing else in the file.
    fs::remove_file(app.0.join("app/patches/a.dzg")).unwrap();
    app.install();
    assert!(!app.has("app/Spinfile.lock"));
}

#[test]
fn broken_file_keeps_the_lock() {
    let app = App::ready("broken", &[("app/patches/a.dzg", JOIN)]);
    let lock = app.read("app/Spinfile.lock");
    app.save("app/patches/a.dzg", "patch Http\n  def join\n");
    app.done("app", &["install"], "");
    assert_eq!(app.read("app/Spinfile.lock"), lock);
}

#[test]
fn same_method() {
    let http = HTTP.replace(
        "  private def read_body",
        "  @memoized\n    private def read_body",
    );
    let http = http.replace(
        "    # Reads the answer.\n    @memoized\n",
        "    # Reads the answer.\n",
    );
    let main = "puts Http::Client.new.count\n";
    let app = patched("same", &http, CLOSES, main, "0\n");
    let new = http
        .replace(
            "      total += times\n",
            "\n      # How many.\n      total   +=   times # here\n\n",
        )
        .replace("      total\n", "      total + 1\n");
    app.save("http/http.dzg", &new);
    app.runs("1\n");
    app.done("http", &["fmt"], "");
    assert_ne!(app.read("http/http.dzg"), new);
    app.runs("1\n");
}

#[test]
fn changed_method() {
    let test = "test \"a\" do\n  assert true\nend\n";
    let app = App::ready(
        "changed",
        &[
            ("app/patches/a.dzg", CLOSES),
            ("app/main.dzg", SLOW),
            ("app/a_test.dzg", test),
        ],
    );
    let lock = app.read("app/Spinfile.lock");
    app.runs(SLOW_OUT);
    app.edit("http/http.dzg", "\"body of ", "\"text of ");
    let words = [
        "`Http::Client#read_body` has changed in spin `http`",
        "    \"body of #{socket.text}\"",
        "    \"text of #{socket.text}\"",
        "`dzyga patch http Http::Client#read_body`",
    ];
    let place = "patches/a.dzg:3:15";
    for args in [
        &["run", "main.dzg"][..],
        &["test"],
        &["check"],
        &["build", "-o", "main", "main.dzg"],
    ] {
        app.fails_in("app", args, place, &words);
    }
    // `install` does not take the new code.
    app.install();
    assert_eq!(app.read("app/Spinfile.lock"), lock);
    app.fails(place, &words);
    let shown = "`Spinfile.lock` has the new code of the method";
    let (out, errors, code) = app.done("app", &["patch", "http", "Http::Client#read_body"], "");
    assert!(out.contains(shown), "{out}");
    assert_eq!((&*errors, code), ("", 0));
    assert_eq!(app.read("app/patches/a.dzg"), CLOSES);
    app.runs(&SLOW_OUT.replace("body", "text"));
}

#[test]
fn changed_contract_and_decorator() {
    let http = "module Http\n  def f(a : Int) : Int\n    requires a > 0\n    a\n  end\nend\n";
    let patch = "patch Http\n  def f(a : Int) : Int\n    a\n  end\nend\n";
    let app = App::ready(
        "contract",
        &[("http/http.dzg", http), ("app/patches/a.dzg", patch)],
    );
    for (old, new) in [("a > 0", "a > 1"), ("  def f", "  @memoized\n  def f")] {
        app.save("http/http.dzg", &http.replace(old, new));
        app.fails("patches/a.dzg:2:7", &["has changed"]);
    }
}

// `until`

#[test]
fn until() {
    let app = App::ready(
        "until",
        &[("app/patches/a.dzg", CLOSES), ("app/main.dzg", SLOW)],
    );
    for version in ["1.3.9", "1.4.0-beta"] {
        app.save("http/http.spinspec", &SPEC.replace("1.3.0", version));
        app.runs(SLOW_OUT);
    }
    app.edit("http/http.dzg", "\"body of ", "\"text of ");
    for version in ["1.4.0", "2.0.0"] {
        app.save("http/http.spinspec", &SPEC.replace("1.3.0", version));
        let says = format!("spin `http` is already {version}");
        app.fails("patches/a.dzg:2:28", &[&says, "remove it"]);
    }
    fs::remove_file(app.0.join("http/http.spinspec")).unwrap();
    app.fails("patches/a.dzg:2:28", &["has no version"]);
}

// `dzyga patch`

#[test]
fn new_patch() {
    let app = App::new("new", &[("app/main.dzg", SLOW)]);
    app.check(
        &["patch", "http", "Http::Client#read_body"],
        "patches/http_client.dzg\n",
    );
    let expected = "patch Http::Client
  # Reads the answer.
  private def read_body(socket : Socket, times : Int) : String raises Timeout
    raise Timeout.new if socket.text == \"slow\"
    total += times
    \"body of #{socket.text}\"
  end
end
";
    assert_eq!(app.read("app/patches/http_client.dzg"), expected);
    let out = "body of a\ntimeout\n";
    app.runs(out);
    // `fmt` has nothing to change.
    app.check(&["fmt", "--check"], "");
    app.check(
        &["patch", "http", "Http::Client.open"],
        "patches/http_client.dzg\n",
    );
    let both = expected.strip_suffix("end\n").unwrap().to_string()
        + "\n  def self.open(name : String) : String\n    \"open #{name}\"\n  end\nend\n";
    assert_eq!(app.read("app/patches/http_client.dzg"), both);
    app.check(&["patch", "http", "Http.join"], "patches/http.dzg\n");
    app.runs(out);
    // There is nothing to download, and `install` agrees with the lock.
    let lock = app.read("app/Spinfile.lock");
    let names = lock.lines().filter(|line| line.starts_with("patch "));
    let names: Vec<&str> = names.collect();
    assert_eq!(
        names,
        [
            "patch Http.join",
            "patch Http::Client#read_body",
            "patch Http::Client.open"
        ]
    );
    app.install();
    assert_eq!(app.read("app/Spinfile.lock"), lock);
}

#[test]
fn new_patch_of_a_decorated_method() {
    let http = "# dynamic
module Http
  class Page
    # Slow.
    # Really.
    @memoized
    def slow(n : Int) : Int
      puts \"slow\"

      n
    end
  end

  internal def own
  end
end
";
    let main = "page = Http::Page.new\nputs page.slow(1), page.slow(1)\n";
    let app = App::new(
        "decorated",
        &[("http/http.dzg", http), ("app/main.dzg", main)],
    );
    app.check(
        &["patch", "http", "Http::Page#slow"],
        "patches/http_page.dzg\n",
    );
    app.check(&["patch", "http", "Http.own"], "patches/http.dzg\n");
    let expected = "# dynamic

patch Http::Page
  # Slow.
  # Really.
  @memoized
  def slow(n : Int) : Int
    puts \"slow\"

    n
  end
end
";
    assert_eq!(app.read("app/patches/http_page.dzg"), expected);
    let expected = "# dynamic\n\npatch Http\n  internal def own\n  end\nend\n";
    assert_eq!(app.read("app/patches/http.dzg"), expected);
    app.runs("slow\n1\n1\n");
}

#[test]
fn wrong_names_for_the_command() {
    let app = App::new(
        "command_names",
        &[
            (
                "app/Spinfile",
                "spin \"http\", path: \"../http\"\nspin \"json\", path: \"../json\"\n",
            ),
            ("json/Spinfile", ""),
            ("json/json.dzg", "module Json\n  def parse\n  end\nend\n"),
        ],
    );
    for (spin, name, words) in [
        ("htp", "Http.join", "the project has no spin `htp`"),
        (
            "http",
            "Http::Clent#get",
            "has no `Http::Clent`. Did you mean `Client`?",
        ),
        (
            "http",
            "Http::Client#gte",
            "has no `Http::Client#gte`. Did you mean `get`?",
        ),
        ("http", "Http::Client.get", "has no `Http::Client.get`"),
        ("http", "Http#join", "has no `Http#join`"),
        ("http", "Json.parse", "`Json` is not in spin `http`"),
    ] {
        let (out, errors, code) = app.done("app", &["patch", spin, name], "");
        assert_eq!((&*out, code), ("", 1), "{name}: {errors}");
        assert!(errors.contains(words), "{errors}");
    }
    for args in [
        &["patch"][..],
        &["patch", "http"],
        &["patch", "http", "read_body"],
        &["patch", "a", "B.c", "d"],
    ] {
        let (_, errors, code) = app.done("app", args, "");
        assert_eq!(code, 2, "{errors}");
        assert!(errors.starts_with("dzyga: "), "{errors}");
    }
    app.save("json/json.dzg", "module Json\n  def parse\n");
    let (_, errors, code) = app.done("app", &["patch", "json", "Json.parse"], "");
    assert_eq!(code, 1);
    assert!(errors.contains("spin `json` has an error"), "{errors}");
    assert!(!app.has("app/patches") && !app.has("app/Spinfile.lock"));
    let (help, _, _) = app.done("app", &["--help"], "");
    assert!(help.contains("dzyga patch SPIN NAME"), "{help}");
}

#[test]
fn other_code_in_the_file_of_the_command() {
    let app = App::new("busy", &[("app/patches/http.dzg", "puts 1\n")]);
    let (_, errors, code) = app.done("app", &["patch", "http", "Http.join"], "");
    assert_eq!(code, 1);
    assert!(
        errors.contains("`patches/http.dzg` already has other code"),
        "{errors}"
    );
    assert_eq!(app.read("app/patches/http.dzg"), "puts 1\n");
    assert!(!app.has("app/Spinfile.lock"));
}

// `dzyga check`

#[test]
fn list_of_patches() {
    let client = "patch Http::Client, until: \"1.4.0\"
  private def read_body(socket : Socket, times : Int) : String raises Timeout
    original
  end

  def self.open(name : String) : String
    name
  end
end
";
    let app = App::ready(
        "list",
        &[
            ("app/patches/client.dzg", client),
            ("app/patches/http.dzg", JOIN),
            ("app/z.dzg", "puts [1].first!\n"),
        ],
    );
    app.check(
        &["check"],
        "z.dzg:1:10: first!
patches/client.dzg:2:3: patch Http::Client#read_body, until 1.4.0
patches/client.dzg:6:3: patch Http::Client.open, until 1.4.0
patches/http.dzg:2:3: patch Http.join
",
    );
}

// Several projects in one repository

#[test]
fn members() {
    let app = App::new(
        "members",
        &[
            ("app/Spinfile", "members \"apps/*\"\n"),
            (
                "app/apps/web/Spinfile",
                "spin \"http\", path: \"../../../http\"\n",
            ),
            ("app/apps/web/main.dzg", "puts Http.join(1)\n"),
            (
                "app/apps/web/a_test.dzg",
                "test \"a\" do\n  assert Http.join(1) == 30\nend\n",
            ),
            (
                "app/apps/api/Spinfile",
                "spin \"http\", path: \"../../../http\"\n",
            ),
            ("app/apps/api/main.dzg", "puts Http.join(2)\n"),
            ("app/apps/cli/Spinfile", ""),
            ("app/apps/cli/main.dzg", "puts 1\n"),
        ],
    );
    let web = "app/apps/web";
    app.check_in(
        web,
        &["patch", "http", "Http.join"],
        "../../patches/http.dzg\n",
    );
    assert!(
        app.has("app/patches/http.dzg")
            && app.read("app/Spinfile.lock").contains("patch Http.join\n")
    );
    app.save("app/patches/http.dzg", JOIN);
    app.check_in(web, &["run", "main.dzg"], "30\n");
    app.check_in("app/apps/api", &["run", "main.dzg"], "40\n");
    app.check_in("app/apps/cli", &["run", "main.dzg"], "1\n");
    app.check(&["check"], "patches/http.dzg:2:3: patch Http.join\n");
    app.check_in("app/apps/cli", &["check"], "");
    for folder in ["app", "app/apps/cli", web] {
        let (out, errors, code) = app.done(folder, &["test"], "");
        assert_eq!((&*errors, code), ("", 0), "{out}");
    }
    let lock = app.read("app/Spinfile.lock");
    let (_, errors, code) = app.done(web, &["install"], "");
    assert_eq!((&*errors, code), ("", 0));
    assert_eq!(app.read("app/Spinfile.lock"), lock);
    // No program has this spin.
    app.save(
        "app/patches/b.dzg",
        "patch Htp::Client\n  def a\n  end\nend\n",
    );
    for command in ["check", "test"] {
        let (_, errors, code) = app.done("app", &[command], "");
        let place = "patches/b.dzg:1:7: the program has no spin with module `Htp`";
        assert_eq!((errors.matches(place).count(), code), (1, 1), "{errors}");
        assert_eq!(errors.matches(".dzg:").count(), 1, "{errors}");
    }
    fs::remove_file(app.0.join("app/patches/b.dzg")).unwrap();
    // A patch of a member.
    app.save("app/apps/web/a.dzg", JOIN);
    app.fails_in(
        web,
        &["run", "main.dzg"],
        "a.dzg:1:1",
        &["only in its root", "`../..`"],
    );
}

// Other commands

#[test]
fn build() {
    let http = "module Http\n  def join(a : Int, b : Int = 2) : Int\n    a + b\n  end\nend\n";
    let app = patched("build", http, JOIN, "puts Http.join(1)\n", "30\n");
    let (_, errors, code) = app.done("app", &["build", "main.dzg"], "");
    assert_eq!((&*errors, code), ("", 0));
    let done = Command::new(app.0.join("app/main")).output().unwrap();
    assert_eq!(String::from_utf8(done.stdout).unwrap(), "30\n");
}

#[test]
fn tests_and_contracts() {
    let http = "module Http
  def twice(n : Int) : Int
    ensures result == n * 2
    n
  end
end
";
    let patch = "patch Http
  def twice(n : Int) : Int
    ensures result == n * 2
    n + n
  end
end
";
    let test = "test \"patched\" do\n  assert Http.twice(4) == 8\nend\n";
    let app = App::ready(
        "tests",
        &[
            ("http/http.dzg", http),
            ("app/patches/a.dzg", patch),
            ("app/a_test.dzg", test),
        ],
    );
    let (out, errors, code) = app.done("app", &["test"], "");
    assert_eq!((&*errors, code), ("", 0), "{out}");
    assert_eq!(out.matches("contract Http.twice").count(), 1, "{out}");
    assert!(out.ends_with("Tests: 2, all passed\n"), "{out}");
    assert!(!out.contains("original"), "{out}");
}

#[test]
fn contract_of_a_patched_class() {
    let http = "module Http
  class Page
    def twice(n : Int) : Int
      ensures result == n * 2
      n
    end
  end
end
";
    let patch = |body: &str| {
        format!(
            "patch Http::Page\n  def twice(n : Int) : Int\n    ensures result == n * 2\n    {body}\n  end\nend\n"
        )
    };
    let app = App::ready(
        "contract_class",
        &[
            ("http/http.dzg", http),
            ("app/patches/a.dzg", &patch("n + n")),
        ],
    );
    let (out, errors, code) = app.done("app", &["test"], "");
    assert_eq!((&*errors, code), ("", 0), "{out}");
    assert_eq!(out.matches("contract Http::Page.twice").count(), 1, "{out}");
    app.save("app/patches/a.dzg", &patch("n + 1"));
    let (out, _, code) = app.done("app", &["test"], "");
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("(patches/a.dzg:2)"), "{out}");
}

#[test]
fn debugger() {
    let app = App::ready(
        "debugger",
        &[
            ("app/patches/a.dzg", JOIN),
            ("app/main.dzg", "debugger\nputs 1\n"),
        ],
    );
    let input = "Http.join(1)\npatch Http\nexit\n";
    let (out, errors, _) = app.done("app", &["run", "main.dzg"], input);
    let all = out + &errors;
    assert!(
        all.contains("30") && all.contains("`patch` is only allowed"),
        "{all}"
    );
}

#[test]
fn format() {
    let messy = "patch Http::Client,until:\"1.4.0\"\nprivate def read_body(socket : Socket, times : Int) : String raises Timeout\n        original\n  end\n    end\n";
    let app = App::ready("fmt", &[("app/patches/a.dzg", messy)]);
    app.done("app", &["fmt"], "");
    let neat = "patch Http::Client, until: \"1.4.0\"\n  private def read_body(socket : Socket, times : Int) : String raises Timeout\n    original\n  end\nend\n";
    assert_eq!(app.read("app/patches/a.dzg"), neat);
    app.check(&["fmt", "--check"], "");
}

#[test]
fn doc() {
    let app = App::ready(
        "doc",
        &[
            ("app/patches/a.dzg", JOIN),
            ("app/a.dzg", "# Mine.\ndef own\nend\n"),
        ],
    );
    let (out, errors, code) = app.done("app", &["doc", "--json"], "");
    assert_eq!((&*errors, code), ("", 0));
    assert!(out.contains("own") && !out.contains("join"), "{out}");
}

#[test]
fn console() {
    let app = App::ready("console", &[("app/patches/a.dzg", JOIN)]);
    let (out, errors, _) = app.done(
        "app",
        &["console"],
        "Http.join(1)\npatch Http\n  def join\n  end\nend\n",
    );
    assert!(out.contains("30"), "{out} {errors}");
    let all = out + &errors;
    assert!(
        all.contains("`patch` is only allowed in a file of the project"),
        "{all}"
    );
}
