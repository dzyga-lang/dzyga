//! Marks: `mark` in a decorator and `marks(object, Type)`. The `marks` spec and what it changes in
//! `decorators` and `kernel`.

mod common;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::save_project;

/// The file next to the program. All its names are at the top.
const WEB: &str = "\
mixin Reply
  abstract def body : String
end

extend String
  include Reply

  def body : String
    self
  end
end

class Request
  path : String = \"/\"
end

class Route
  verb : String
  path : String
  handler : Request -> Reply raises Error
end

decorator get(path : String)
  mark do |method|
    Route.new(verb: \"GET\", path: path, handler: method)
  end
end

decorator post(path : String)
  mark do |method|
    Route.new(verb: \"POST\", path: path, handler: method)
  end
end

class Role
  name : String
end

decorator role(name : String)
  mark do |method|
    Role.new(name: name)
  end
end

decorator named
  mark do |method|
    method.name
  end
end

decorator logged
  around do |call|
    puts \"-> #{call.name}\"
    call.run
  end
end

def paths(routes : Array(Route))
  puts routes.map { |route| route.path }.join(\" \")
end

def ask(route : Route) : String raises Error
  route.handler.call(Request.new).body
end
";

fn save(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let ready = [("Spinfile", ""), ("web.dzg", WEB)];
    let old = ready
        .iter()
        .filter(|(name, _)| files.iter().all(|(new, _)| new != name));
    let files = old.chain(files);
    let files = files.map(|(name, text)| (*name, text.as_bytes()));
    let folder = save_project(&format!("marks_{name}"), &files.collect::<Vec<_>>());
    fs::canonicalize(folder).unwrap()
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

/// The program prints this.
#[track_caller]
fn check_files(name: &str, files: &[(&str, &str)], expected: &str) {
    let done = run_with(&save(name, files), &["run", "main.dzg"], "");
    assert_eq!(done, (expected.into(), String::new(), 0));
}

#[track_caller]
fn check(name: &str, main: &str, expected: &str) {
    check_files(name, &[("main.dzg", main)], expected);
}

#[track_caller]
fn check_error(errors: &str, place: &str, words: &[&str]) {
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

/// The program is not run. The only error starts with the place and has these words.
#[track_caller]
fn check_wrong(name: &str, main: &str, place: &str, words: &[&str]) {
    let folder = save(name, &[("main.dzg", main)]);
    let (out, errors, code) = run_with(&folder, &["run", "main.dzg"], "");
    assert_eq!((out.as_str(), code), ("", 1), "{errors}\n{main}");
    check_error(&errors, place, words);
}

/// The class with these marks and methods.
fn site(methods: &str) -> String {
    format!("class Site\n{methods}end\n")
}

/// A decorator in the program itself, the body of its `mark` starts in line 3.
fn mark(body: &str) -> String {
    format!("decorator m\n  mark do |method|\n    {body}\n  end\nend\n")
}

// `mark`

#[test]
fn call_does_not_change() {
    let main = "decorator noisy(path : String)\n  mark do |method|\n    puts \"mark\"\n    path\n  end\n\
                end\nclass Site\n  @noisy(\"/\")\n  def hello : String\n    \"hi\"\n  end\nend\n\
                site = Site.new\nputs site.hello\nputs marks(site, String)[0]\n";
    check("call", main, "hi\nmark\n/\n");
}

#[test]
fn wrong_body() {
    let mark = "  mark do |method|\n    1\n  end\n";
    let around = "  around do |call|\n    call.run\n  end\n";
    for (body, place, word) in [
        (format!("{mark}{around}"), "main.dzg:5:3", "one `mark"),
        (format!("{around}{mark}"), "main.dzg:5:3", "one `mark"),
        (format!("{mark}{mark}"), "main.dzg:5:3", "one `mark"),
        (
            "  mark do\n    1\n  end\n".into(),
            "main.dzg:2:3",
            "`mark do |method|`",
        ),
        (
            "  mark { |method| 1 }\n".into(),
            "main.dzg:2:8",
            "`mark do |method| ... end`",
        ),
        (
            format!("  count : Int = 0\n{mark}"),
            "main.dzg:2:3",
            "fields",
        ),
        (String::new(), "main.dzg:1:11", "`mark do |method| ... end`"),
    ] {
        check_wrong("body", &format!("decorator m\n{body}end\n"), place, &[word]);
    }
}

#[test]
fn mark_is_an_ordinary_name() {
    let main =
        "def mark : Int\n  1\nend\nputs mark\ndef f : Int\n  mark = 2\n  mark\nend\nputs f\n";
    check("name", main, "1\n2\n");
}

// `method`

#[test]
fn name_of_the_method() {
    let methods = "  @named\n  def hello\n  end\n  @named\n  def email=(value : String)\n  end\n  @named\n  \
                   def +(other : Int) : Int\n    other\n  end\n";
    let main = site(methods) + "puts marks(Site.new, String).join(\" \")\n";
    check("method_name", &main, "hello email= +\n");
}

#[test]
fn result_fits_a_mixin() {
    let methods =
        "  @get(\"/\")\n  def hello(req : Request) : String\n    \"hi #{req.path}\"\n  end\n";
    let main = site(methods) + "puts ask(marks(Site.new, Route)[0])\n";
    check("mixin", &main, "hi /\n");
}

#[test]
fn default_value_counts() {
    let methods =
        "  @get(\"/\")\n  def index(req : Request, page : Int = 1) : String\n    \"\"\n  end\n";
    let words = ["needs parameters: 2", "will get: 1"];
    check_wrong("default", &site(methods), "main.dzg:2:3", &words);
}

#[test]
fn method_that_cannot_be_a_lambda() {
    for (head, word) in [
        ("(&block : Int -> nil)", "`&block`"),
        ("(*rest : Int)", "`*rest`"),
        ("(items : borrow Array(Int))", "`borrow`"),
        ("(x : T) forall T", "`forall`"),
    ] {
        let methods = format!("  @get(\"/\")\n  def index{head}\n  end\n");
        check_wrong("not_lambda", &site(&methods), "main.dzg:2:3", &[word]);
        let methods = methods.replace("@get(\"/\")", "@named");
        let main = site(&methods) + "puts marks(Site.new, String)[0]\n";
        check("not_lambda_name", &main, "index\n");
    }
}

/// Without a known type it is a lambda with the types of the method.
#[test]
fn method_as_a_value() {
    let main = mark("f = method\n    \"#{method.name} #{f.call(2)} #{method.call(3)}\"")
        + "class Site\n  @m\n  def twice(x : Int) : Int\n    x * 2\n  end\nend\nputs \
           marks(Site.new, String)[0]\n";
    check("value", &main, "twice 4 6\n");
}

#[test]
fn method_in_a_lambda() {
    let main = "\
decorator m
  mark do |method|
    Route.new(verb: method.name, path: \"/\", handler: ->(req) { \"<#{method.call(req)}>\" })
  end
end
class Site
  @m
  def hello(req : Request) : String
    \"hi\"
  end
end
route = marks(Site.new, Route)[0]
puts route.verb, ask(route)
";
    check("lambda", main, "hello\n<hi>\n");
}

#[test]
fn wrong_use_of_method() {
    for (body, place, word) in [
        ("self\n    1", "main.dzg:3:5", "self"),
        ("method = 5\n    1", "main.dzg:3:5", "`method`"),
        ("method.name(1)", "main.dzg:3:5", "no arguments"),
        ("method?.name", "main.dzg:3:5", "`method.name`"),
    ] {
        check_wrong("use", &mark(body), place, &[word]);
    }
}

// Names in `mark`

/// A spin with `code` in its module, and a program with this text.
#[track_caller]
fn spin(name: &str, code: &str, main: &str) -> PathBuf {
    let web = format!("module Web\n{code}end\n");
    let files: &[(&str, &[u8])] = &[
        ("app/Spinfile", b"spin \"web\", path: \"../web\"\n"),
        ("app/main.dzg", main.as_bytes()),
        ("web/Spinfile", b""),
        ("web/web.dzg", web.as_bytes()),
    ];
    let folder = save_project(&format!("marks_{name}"), files);
    fs::canonicalize(folder).unwrap().join("app")
}

const GET: &str = "  internal def clean(path : String) : String\n    \"clean #{path}\"\n  end\n  class \
                   Route\n    path : String\n  end\n  # Answers to a request.\n  decorator get(path : \
                   String)\n    mark do |method|\n      Route.new(path: clean(path))\n    end\n  end\n";

#[test]
fn names_of_the_package() {
    let main = "class Route\n  path : Int\nend\nclass Site\n  @Web.get(\"/\")\n  def clean(x : Int)\n  \
                end\nend\nputs marks(Site.new, Web::Route)[0].path\nputs marks(Site.new, Route).size\n";
    let done = run_with(&spin("package", GET, main), &["run", "main.dzg"], "");
    assert_eq!(done, ("clean /\n0\n".into(), String::new(), 0));
}

#[test]
fn name_of_the_program() {
    let code = "  decorator m\n    mark do |method|\n      helper\n    end\n  end\n";
    let main = "def helper : Int\n  1\nend\nclass A\n  @Web.m\n  def a\n  end\nend\n";
    let (_, errors, code) = run_with(&spin("program", code, main), &["run", "main.dzg"], "");
    assert_eq!(code, 1);
    check_error(&errors, "../web/web.dzg:4:7", &["`helper`"]);
}

/// A method that is `internal` in the package that marked it.
#[test]
fn internal_method() {
    let code = "  decorator m\n    mark do |method|\n      Box.new(code: method)\n    end\n  end\n  class \
                Box\n    code : () -> Int\n  end\n  class App\n    @m\n    internal def a : Int\n      5\n    \
                end\n  end\n";
    let main = "puts marks(Web::App.new, Web::Box)[0].code.call\n";
    let done = run_with(&spin("internal", code, main), &["run", "main.dzg"], "");
    assert_eq!(done, ("5\n".into(), String::new(), 0));
}

#[test]
fn method_at_a_debugger() {
    let main = mark("debugger\n    1")
        + "class Site\n  @m\n  def a\n  end\nend\nputs marks(Site.new, \
                                            Int)[0]\n";
    let folder = save("debugger", &[("main.dzg", &main)]);
    let (out, errors, code) = run_with(
        &folder,
        &["run", "main.dzg"],
        "method\nmethod.name\ncontinue\n",
    );
    let all = format!("{out}{errors}");
    assert_eq!(
        all.matches("not supported yet: `method`").count(),
        2,
        "{all}"
    );
    assert_eq!(code, 0, "{all}");
}

#[test]
fn leaving_mark() {
    for word in ["break", "next"] {
        check_wrong("leave", &mark(word), "main.dzg:3:5", &["`return`"]);
    }
}

/// The method is `internal` in one package, and the decorator is from another one.
#[test]
fn internal_method_of_another_package() {
    let web = "module Web\n  class Box\n    code : () -> Int\n  end\n  decorator m\n    mark do \
               |method|\n      Box.new(code: method)\n    end\n  end\nend\n";
    let shop = "module Shop\n  class App\n    @Web.m\n    internal def a : Int\n      5\n    end\n  \
                end\nend\n";
    let main = "puts marks(Shop::App.new, Web::Box)[0].code.call\n";
    let files: &[(&str, &[u8])] = &[
        (
            "app/Spinfile",
            b"spin \"web\", path: \"../web\"\nspin \"shop\", path: \"../shop\"\n",
        ),
        ("app/main.dzg", main.as_bytes()),
        ("web/Spinfile", b""),
        ("web/web.dzg", web.as_bytes()),
        ("shop/Spinfile", b"spin \"web\", path: \"../web\"\n"),
        ("shop/shop.dzg", shop.as_bytes()),
    ];
    let folder = save_project("marks_two_spins", files).join("app");
    let done = run_with(&folder, &["run", "main.dzg"], "");
    assert_eq!(done, ("5\n".into(), String::new(), 0));
}

// The check before the start

#[test]
fn wrong_handlers() {
    for (head, words) in [
        (
            "a(id : Int) : String",
            &["`Request -> Reply raises Error`", "`Int -> String`"][..],
        ),
        (
            "a : String",
            &["`Request -> Reply raises Error`", "`() -> String`"],
        ),
        ("a(req : Request) : Int", &["`Int`", "`Reply`"]),
        ("a(req : Request)", &["`nil`", "`Reply`"]),
    ] {
        let methods = format!("  @get(\"/a\")\n  def {head}\n    exit\n  end\n");
        check_wrong("handler", &site(&methods), "main.dzg:2:3", words);
    }
}

#[test]
fn extra_raises() {
    let main = "error NotFound\nend\nclass Page\n  code : () -> Int\nend\n".to_string()
        + &mark("Page.new(code: method)")
        + "class Site\n  @m\n  def a : Int raises NotFound\n    raise NotFound.new\n  end\nend\n";
    check_wrong("raises", &main, "main.dzg:12:3", &["NotFound"]);
}

#[test]
fn arguments_of_the_mark() {
    for (line, place, word) in [
        ("@get(5)", "main.dzg:2:8", "String"),
        ("@get", "main.dzg:2:3", "`path`"),
        ("@get(\"/a\", 1)", "main.dzg:2:14", "1"),
        ("@get(x())", "main.dzg:2:8", "literal"),
    ] {
        let methods = format!("  {line}\n  def a(req : Request) : String\n    \"\"\n  end\n");
        check_wrong("args", &site(&methods), place, &[word]);
    }
    let methods = "  @get(HOME)\n  def a(req : Request) : String\n    \"\"\n  end\n";
    let main = format!(
        "HOME = \"/home\"\n{}paths(marks(Site.new, Route))\n",
        site(methods)
    );
    check("constant", &main, "/home\n");
}

#[test]
fn error_in_mark() {
    let start = "error Lost\nend\ndef find : Int raises Lost\n  raise Lost.new\nend\n";
    let site = "class Site\n  @m\n  def a\n  end\n  @m\n  def b\n  end\nend\n";
    for (body, words) in [
        ("find", &["`Lost`", "`mark`"][..]),
        ("nil", &["`nil`"]),
        ("puts \"a\"", &["`nil`"]),
        ("1 if 2 > 1", &["`nil`"]),
    ] {
        let main = format!("{start}{}{site}", mark(body));
        check_wrong("in_mark", &main, "main.dzg:8:5", words);
    }
}

#[test]
fn return_from_mark() {
    let main = mark("return \"long\" if method.name.size > 3\n    \"short\"")
        + "class Site\n  @m\n  def about\n  end\n  @m\n  def me\n  end\nend\nputs marks(Site.new, \
           String).join(\" \")\n";
    check("return", &main, "long short\n");
}

// What can be marked

#[test]
fn not_a_method_of_a_class() {
    for (before, after) in [
        ("", ""),
        ("module A", "end\n"),
        ("struct A", "end\n"),
        ("actor A", "end\n"),
        ("extend Int", "end\n"),
    ] {
        let main = format!("{before}\n@named\ndef a\nend\n{after}");
        check_wrong("place", &main, "main.dzg:2:1", &["not supported yet"]);
    }
    let main = "class A\n@named\ndef self.a\nend\nend\n";
    check_wrong("place_self", main, "main.dzg:2:1", &["not supported yet"]);
}

#[test]
fn mixin_in_a_struct() {
    let main =
        "mixin Health\n  @named\n  def ping\n  end\nend\nstruct Point\n  include Health\nend\n";
    let words = ["not supported yet", "`ping`"];
    check_wrong("mixin_struct", main, "main.dzg:7:11", &words);
}

#[test]
fn private_method() {
    for methods in [
        "  @named\n  private def hello\n  end\n",
        "  private\n  @named\n  def hello\n  end\n",
    ] {
        let line = if methods.starts_with("  @") { 2 } else { 3 };
        let place = format!("main.dzg:{line}:3");
        check_wrong("private", &site(methods), &place, &["`private`", "`marks`"]);
    }
}

// The list

const ORDERS: &str = "\
class Orders
  count : Int = 0

  @get(\"/orders\")
  def index(req : Request) : String
    \"orders #{count}\"
  end

  @post(\"/orders\")
  def create(req : Request) : String
    count += 1
    \"created\"
  end
end
";

#[test]
fn two_decorators() {
    let main = format!(
        "{ORDERS}routes : Array(Route) = marks(Orders.new, Route)\nputs routes.map {{ |r| r.verb \
         }}.join(\" \")\n"
    );
    check("two", &main, "GET POST\n");
}

#[test]
fn another_type() {
    let methods =
        "  @get(\"/\")\n  @role(\"admin\")\n  def a(req : Request) : String\n    \"\"\n  end\n";
    let main = site(methods)
        + "class Other\nend\nsite = Site.new\npaths(marks(site, Route))\nputs marks(site, Role).map \
           { |role| role.name }.join(\" \")\nputs marks(site, Other).size\nputs marks(Other.new, Route).size\n";
    check("another", &main, "/\nadmin\n0\n0\n");
}

#[test]
fn heir_and_mixin_of_the_type() {
    let main = "\
mixin Shown
  abstract def text : String
end
class Page
end
class Big < Page
  include Shown
  def text : String
    \"big\"
  end
end
decorator big
  mark do |method|
    Big.new
  end
end
class Site
  @big
  def a
  end
end
puts marks(Site.new, Page).size, marks(Site.new, Shown)[0].text
";
    check("heir", main, "1\nbig\n");
}

#[test]
fn real_class_of_the_object() {
    let main = "class App\nend\nclass Site < App\n  @named\n  def a\n  end\nend\ndef list(app : App) : \
                Array(String)\n  marks(app, String)\nend\nputs list(Site.new)[0], list(App.new).size\n";
    check("real", main, "a\n0\n");
}

#[test]
fn every_time_again() {
    let main = "\
class Box
  writable count : Int = 0
end
decorator m(path : String)
  mark do |method|
    puts path
    Box.new
  end
end
class Site
  @m(\"/a\")
  @m(\"/b\")
  def a
  end
end
site = Site.new
marks(site, Box)[0].count = 5
puts marks(site, Box)[0].count
";
    check("again", main, "/a\n/b\n/a\n/b\n0\n");
}

// The order, heirs and mixins

#[test]
fn order() {
    let main = "\
mixin First
  @named
  def one
  end
end
mixin Second
  @named
  def two
  end
end
class Base
  @named
  def show
  end
end
class Site < Base
  include First
  include Second
  @named
  def about
  end
  @named
  def hello
  end
end
puts marks(Site.new, String).join(\" \")
";
    let folder = save("order", &[("main.dzg", main)]);
    let (out, errors, _) = run_with(&folder, &["run", "main.dzg"], "");
    // A method is looked up in the last mixin first.
    assert_eq!(out, "about hello two one show\n", "{errors}");
}

#[test]
fn method_made_by_a_macro() {
    let main = "\
macro page(name)
  quote
    @named
    def $name
    end
  end
end
class Site
  @named
  def a
  end
  page(b)
  @named
  def c
  end
end
puts marks(Site.new, String).join(\" \")
";
    check("macro", main, "a b c\n");
}

#[test]
fn two_marks_of_one_method() {
    let methods = "  @get(\"/\")\n  @get(\"/hello\")\n  def hello(req : Request) : String\n    \"hi\"\n  \
                   end\n";
    let main =
        site(methods) + "for route in marks(Site.new, Route)\n  puts route.path, ask(route)\nend\n";
    check("two_marks", &main, "/\nhi\n/hello\nhi\n");
}

#[test]
fn heirs() {
    let main = "\
decorator p(path : String)
  mark do |method|
    path
  end
end
class Base
  @p(\"/show\")
  def show : Int
    1
  end
  @p(\"/old\")
  def list : Int
    1
  end
  @p(\"/kept\")
  def kept : Int
    1
  end
end
class Site < Base
  def show : Int
    super + 1
  end
  @p(\"/new\")
  def list : Int
    2
  end
end
puts marks(Base.new, String).join(\" \")
puts marks(Site.new, String).join(\" \")
";
    check("heirs", main, "/show /old /kept\n/new /kept\n");
}

#[test]
fn mixin_in_two_classes() {
    let main = "\
mixin Health
  @get(\"/ping\")
  def ping(req : Request) : String
    \"#{title} is fine\"
  end
  abstract def title : String
end
class Site
  include Health
  title : String = \"site\"
end
class Orders
  include Health
  title : String = \"orders\"
end
puts ask(marks(Site.new, Route)[0])
puts ask(marks(Orders.new, Route)[0])
";
    check("two_classes", main, "site is fine\norders is fine\n");
}

// The call

#[test]
fn state_of_the_object() {
    let main = format!(
        "{ORDERS}orders = Orders.new\ncreate = marks(orders, Route)[1]\nputs ask(create), \
         ask(create), orders.count\n"
    );
    check("state", &main, "created\ncreated\n2\n");
}

#[test]
fn together_with_around() {
    for lines in ["@get(\"/\")\n  @logged", "@logged\n  @get(\"/\")"] {
        let methods =
            format!("  {lines}\n  def hello(req : Request) : String\n    \"hi\"\n  end\n");
        let main = site(&methods)
            + "site = Site.new\nputs ask(marks(site, Route)[0]), site.hello(Request.new)\n";
        check("around", &main, "-> hello\n-> hello\nhi\nhi\n");
    }
}

#[test]
fn contracts_and_defaults() {
    let main = "\
class Box
  code : Int -> Int
end
decorator m
  mark do |method|
    Box.new(code: method)
  end
end
class Site
  @m
  @logged
  def half(x : Int) : Int
    requires x > 0
    x / 2
  end
  @m
  def more(x : Int = 7) : Int
    x + 1
  end
end
site = Site.new
puts site.more
for box in marks(site, Box)
  puts box.code.call(4)
end
marks(site, Box)[0].code.call(0)
";
    let folder = save("contracts", &[("main.dzg", main)]);
    let (out, errors, _) = run_with(&folder, &["run", "main.dzg"], "");
    assert_eq!(out, "8\n-> half\n2\n5\n", "{errors}");
    assert!(errors.contains("x > 0"), "{errors}");
}

/// Marks between all other lines with `@`, and a block in `mark`.
#[test]
fn all_kinds_of_decorators() {
    let main = "\
class Page
  name : String
  code : Int -> Int
end
decorator m(name : String)
  mark do |method|
    names = [1].map { |x| \"#{method.name}#{x}\" }
    Page.new(name: \"#{names.join(\"\")}#{name}\", code: method)
  end
end
decorator counted
  count : Int = 0
  around do |call|
    count += 1
    puts \"#{call.name} #{count}\"
    call.run
  end
end
class Site
  base : Int
  @m(\"a\")
  @counted
  @m(\"b\")
  @memoized
  def twice(x : Int) : Int
    ensures result >= x
    puts \"body\"
    x * 2 + base
  end
end
site = Site.new(base: 1)
for page in marks(site, Page)
  puts page.name, page.code.call(5)
end
";
    let out = "twice 1\nbody\ntwice1a\n11\ntwice 2\ntwice1b\n11\n";
    check("all_kinds", main, out);
}

#[test]
fn wrong_method_of_a_mixin() {
    let main = "mixin Health\n  @get(\"/\")\n  def ping : String\n    \"\"\n  end\nend\nclass A\n  include \
                Health\nend\nclass B\n  include Health\nend\n";
    check_wrong("wrong_mixin", main, "main.dzg:2:3", &["`() -> String`"]);
}

#[test]
fn error_of_the_method() {
    let main = "\
error NotFound
end
class Site
  @get(\"/\")
  def hello(req : Request) : String raises NotFound
    raise NotFound.new
  end
end
begin
  puts ask(marks(Site.new, Route)[0])
rescue e : NotFound
  puts \"caught\"
end
";
    check("error", main, "caught\n");
}

/// The list is an ordinary value in a test too.
#[test]
fn marks_in_a_test() {
    let test = "class Site\n  @get(\"/\")\n  def hello(req : Request) : String\n    \"hi\"\n  end\nend\n\
                test \"list\" do\n  assert ask(marks(Site.new, Route)[0]) == \"hi\"\nend\n";
    let folder = save("test", &[("tests/a.dzg", test)]);
    let (out, errors, code) = run_with(&folder, &["test"], "");
    assert_eq!(code, 0, "{out}{errors}");
}

/// `programs/router.dzg` as a project with a spin.
#[test]
fn router_in_a_spin() {
    let programs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../programs");
    let text = fs::read_to_string(programs.join("router.dzg")).unwrap();
    let expected = fs::read_to_string(programs.join("router.out")).unwrap();
    let (web, app) = text.split_once("\nuse Web\n").unwrap();
    let full = app
        .replace("@get", "@Web.get")
        .replace("@post", "@Web.post");
    for main in [format!("use Web\n{app}"), full] {
        let files: &[(&str, &[u8])] = &[
            ("app/Spinfile", b"spin \"web\", path: \"../web\"\n"),
            ("app/main.dzg", main.as_bytes()),
            ("web/Spinfile", b""),
            ("web/web.dzg", web.as_bytes()),
        ];
        let folder = save_project("marks_router", files).join("app");
        let done = run_with(&folder, &["run", "main.dzg"], "");
        assert_eq!(done, (expected.clone(), String::new(), 0));
    }
}

// Wrong calls

#[test]
fn wrong_calls() {
    for (call, column, words) in [
        ("marks(site)", 1, &["a type of marks"][..]),
        ("marks(site, 5)", 13, &["a type"]),
        ("marks(Site, Route)", 7, &["Site"]),
        ("marks(5, Route)", 7, &["`Int`", "object of a class"]),
        ("marks(site, Rout)", 13, &["Rout"]),
        ("marks(site, Route) { 1 }", 20, &["block"]),
        ("marks(site, Route, 1)", 20, &["a type of marks"]),
        ("marks(site, type: Route)", 19, &["named"]),
        ("marks", 1, &["a type of marks"]),
    ] {
        let main = format!("class Site\nend\nsite = Site.new\n{call}\n");
        check_wrong("calls", &main, &format!("main.dzg:4:{column}"), words);
    }
    let main = "error Lost\nend\nputs marks(Lost.new, Route)\n";
    check_wrong(
        "error",
        main,
        "main.dzg:3:12",
        &["`Lost`", "object of a class"],
    );
    let main = "class Site\nend\ndef f(site : Site?)\n  marks(site, Route)\nend\nstruct P\n  x : Int\nend\n";
    check_wrong("nil", main, "main.dzg:4:9", &["`nil`"]);
}

#[test]
fn own_names() {
    let main = "\
class Pupil
  marks : Array(Int)
  @named
  def show
    puts marks[0], Kernel.marks(self, String)[0]
  end
end
Pupil.new(marks: [5]).show
marks = 7
puts marks, Kernel.marks(Pupil.new(marks: [1]), String).size
";
    check("own", main, "5\nshow\n7\n1\n");
    let main = "class A\n  @named\n  def marks(x : Int) : Int\n    x\n  end\n  def b\n    puts marks(3), \
                Kernel.marks(self, String)[0]\n  end\nend\nA.new.b\n";
    check("own_method", main, "3\nmarks\n");
}

#[test]
fn own_functions() {
    let main = "module Shop\n  def marks(x : Int) : Int\n    x\n  end\n  def f : Int\n    marks(3)\n  \
                end\nend\nputs Shop.f, Shop.marks(4)\n";
    check("own_module", main, "3\n4\n");
    let main = "def marks(x : Int)\nend\n";
    check_wrong("own_file", main, "main.dzg:1:1", &["built-in function"]);
}

#[test]
fn type_from_forall() {
    let methods =
        "  @get(\"/\")\n  @role(\"admin\")\n  def a(req : Request) : String\n    \"\"\n  end\n";
    let main = site(methods)
        + "def all(app : Site, type : Type(T)) : Array(T) forall T\n  marks(app, type)\nend\n\
           paths(all(Site.new, Route))\nputs all(Site.new, Role)[0].name\n";
    check("forall", &main, "/\nadmin\n");
}

// Dynamic files

#[test]
fn method_without_types() {
    let main = "# dynamic\nclass Site\n  @get(\"/\")\n  def hello(req) : Dynamic\n    5\n  end\n  @get(\"/a\")\n  def \
                fine(req) : String\n    \"hi\"\n  end\nend\nroutes = marks(Site.new, Route)\nputs \
                routes.size, ask(routes[1])\nputs ask(routes[0])\n";
    let folder = save("dynamic", &[("main.dzg", main)]);
    let (out, errors, code) = run_with(&folder, &["run", "main.dzg"], "");
    assert_eq!((out.as_str(), code), ("2\nhi\n", 1), "{errors}");
    assert!(
        errors.contains("Int") && errors.contains("Reply"),
        "{errors}"
    );
    let main = "# dynamic\nclass Site\n  @get(\"/\")\n  def hello(a, b)\n    5\n  end\nend\n";
    check_wrong("dynamic_count", main, "main.dzg:3:3", &["will get: 1"]);
}

#[test]
fn unknown_type_of_the_mark() {
    let main = "# dynamic\ndecorator m(x : Dynamic)\n  mark do |method|\n    x\n  end\nend\nclass Site\n  \
                @m(1)\n  @m(\"a\")\n  def a\n  end\nend\nputs marks(Site.new, String), marks(Site.new, \
                Int)\n";
    check("dynamic_mark", main, "[\"a\"]\n[1]\n");
}

#[test]
fn not_an_object() {
    let main = "# dynamic\ndef f(x)\n  marks(x, Route)\nend\nf(5)\n";
    let folder = save("dynamic_object", &[("main.dzg", main)]);
    let (_, errors, code) = run_with(&folder, &["run", "main.dzg"], "");
    assert_eq!(code, 1);
    check_error(&errors, "main.dzg:3:3", &["`marks`", "`Int`"]);
}

// Actors

#[test]
fn object_in_an_actor() {
    let main = format!(
        "{ORDERS}actor Worker\n  def work(app : Orders) : Int raises Error\n    route = marks(app, \
         Route)[1]\n    ask(route)\n    ask(route)\n    app.count\n  end\nend\norders = \
         Orders.new\nputs Worker.spawn.work(orders), orders.count\n"
    );
    check("actor", &main, "2\n0\n");
}

#[test]
fn list_in_an_actor() {
    let main = format!(
        "{ORDERS}actor Worker\n  def work(routes : Array(Route))\n  \
         end\nend\nWorker.spawn.work(marks(Orders.new, Route))\n"
    );
    let folder = save("actor_list", &[("main.dzg", &main)]);
    let (_, errors, code) = run_with(&folder, &["run", "main.dzg"], "");
    assert_eq!(code, 1);
    assert!(errors.contains("lambda"), "{errors}");
}

// Commands

#[test]
fn console() {
    let input = "decorator m(path : String)\n  mark do |method|\n    path\n  end\nend\nclass Site\n  \
                 @m(\"/\")\n  def a\n  end\nend\nmarks(Site.new, String).size\nmarks(Site.new, \
                 String)[0]\n";
    let (out, errors, _) = run_with(&save("console", &[]), &["console"], input);
    assert_eq!(out, "=> 1\n=> \"/\"\n", "{errors}");
}

#[test]
fn doc() {
    let folder = spin("doc", GET, "puts 1\n");
    let (out, errors, _) = run_with(&folder, &["doc", "Web.get"], "");
    let expected =
        "Web.get(path : String)\n\nAnswers to a request.\n\nFile:     ../web/web.dzg:9\n";
    assert_eq!(out, expected, "{errors}");
}

#[test]
fn fmt_and_expand() {
    let main = "decorator m(  path : String )\n  mark   do | method |\n    path\n  end\nend\nclass A\n  \
                @m( \"/\" )\n  def a\n  end\nend\nputs marks(A.new,String)\n";
    let pretty = "decorator m(path : String)\n  mark do |method|\n    path\n  end\nend\nclass A\n  \
                  @m(\"/\")\n  def a\n  end\nend\nputs marks(A.new, String)\n";
    let folder = save("fmt", &[("main.dzg", main)]);
    assert_eq!(run_with(&folder, &["fmt", "main.dzg"], "").2, 0);
    let text = fs::read_to_string(folder.join("main.dzg")).unwrap();
    assert_eq!(text.replace("\n\n", "\n"), pretty);
    let (out, errors, _) = run_with(&folder, &["expand", "main.dzg"], "");
    assert!(out.contains("  mark do |method|\n"), "{out}{errors}");
}

#[test]
fn build() {
    let main = "class Site\n  @named\n  def a\n  end\nend\nputs marks(Site.new, String).size\n";
    let folder = save("build", &[("main.dzg", main)]);
    let (_, errors, code) = run_with(&folder, &["build", "-o", "program", "main.dzg"], "");
    assert_eq!(code, 1);
    assert!(errors.contains("not supported yet"), "{errors}");
    assert!(!folder.join("program").exists());
}

/// `mark` works while the program runs, so the limit of macros is not for it.
#[test]
fn long_mark() {
    let long = mark("loop { }\n    1");
    let main = format!(
        "{long}{}puts 1\n",
        site("  @m\n  def a : Int\n    1\n  end\n")
    );
    let folder = save("long", &[("main.dzg", &main)]);
    let done = |out: &str| (out.to_string(), String::new(), 0);
    assert_eq!(run_with(&folder, &["check", "main.dzg"], ""), done(""));
    assert_eq!(run_with(&folder, &["run", "main.dzg"], ""), done("1\n"));
}
