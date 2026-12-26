//! The program gets a new version while it runs. The command that watches the files is checked in
//! `crates/dzyga/tests/watch.rs`.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use dzyga_interp::{Env, Next, Renewer, Settings, Stop, run_renewed};
use dzyga_ir::lower_files;
use dzyga_ir::reload::Version;
use dzyga_syntax::{Sources, check_together, parse_one};

/// Names and texts, the first file is the one being run.
type Files<'a> = &'a [(&'a str, &'a str)];

/// `None` if the program has errors.
fn try_compile(files: Files) -> Option<Version> {
    let mut sources = Sources::default();
    for (name, text) in files {
        sources.add(*name, *text);
    }
    let trees = sources.files().iter();
    let trees = trees.map(|file| parse_one(&file.text, file.start).ok());
    let trees: Vec<_> = trees.collect::<Option<_>>()?;
    check_together(&trees).ok()?;
    let program = lower_files(&trees, 0, &sources).checked().ok()?;
    Some(Version::new(Rc::new(program), Rc::new(sources)))
}

fn compile(files: Files) -> Version {
    let mut sources = Sources::default();
    for (name, text) in files {
        sources.add(*name, *text);
    }
    let trees = sources.files().iter().map(|file| {
        parse_one(&file.text, file.start).unwrap_or_else(|e| panic!("{}", e[0].render(&sources)))
    });
    let trees: Vec<_> = trees.collect();
    check_together(&trees).unwrap_or_else(|e| panic!("{}", e[0].render(&sources)));
    let program = lower_files(&trees, 0, &sources).checked();
    let program = program.unwrap_or_else(|e| panic!("{}", e[0].render(&sources)));
    Version::new(Rc::new(program), Rc::new(sources))
}

/// What happens while the program waits for input.
enum Step<'a> {
    Edit(Files<'a>),
    Say(&'a str),
    /// A line that is not text.
    Broken,
}

use Step::{Broken, Edit, Say};

/// Edits that the program has not seen yet.
struct Desk {
    current: RefCell<Version>,
    new: RefCell<Option<Version>>,
    flag: Arc<AtomicBool>,
    answers: RefCell<Vec<&'static str>>,
    /// The time of the program: it grows with every look at it.
    time: Cell<Duration>,
}

impl Desk {
    fn edit(&self, files: Files) {
        self.new.replace(Some(compile(files)));
        self.flag.store(true, Ordering::Relaxed);
    }
}

struct Renew(Rc<Desk>);

impl Renewer for Renew {
    fn flag(&self) -> Arc<AtomicBool> {
        self.0.flag.clone()
    }

    fn next(&mut self) -> Next {
        let Some(new) = self.0.new.take() else {
            return Next::Nothing;
        };
        match self.0.current.borrow().reload(&new) {
            Some(reload) => Next::New(Box::new(reload)),
            None => {
                self.0.answers.borrow_mut().push("again");
                Next::Refused
            }
        }
    }

    fn done(&mut self, version: Version) {
        self.0.current.replace(version);
        self.0.answers.borrow_mut().push("done");
    }

    fn refuse(&mut self) {
        self.0.answers.borrow_mut().push("again");
    }
}

/// Gives one line at a time, so that every edit comes right before its line.
struct Script<'a> {
    desk: Rc<Desk>,
    steps: VecDeque<Step<'a>>,
}

impl Read for Script<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        while let Some(step) = self.steps.pop_front() {
            match step {
                Edit(files) => self.desk.edit(files),
                Say(line) => {
                    let line = format!("{line}\n");
                    buffer[..line.len()].copy_from_slice(line.as_bytes());
                    return Ok(line.len());
                }
                Broken => {
                    buffer[..2].copy_from_slice(b"\xFF\n");
                    return Ok(2);
                }
            }
        }
        Ok(0)
    }
}

/// Makes the edit when the program prints `edit`, or when it has printed `wait` and waits.
struct Screen<'a> {
    desk: Rc<Desk>,
    text: Vec<u8>,
    edit: Option<Files<'a>>,
}

impl Write for Screen<'_> {
    fn write(&mut self, text: &[u8]) -> io::Result<usize> {
        self.text.extend(text);
        if self.text.ends_with(b"edit\n")
            && let Some(files) = self.edit.take()
        {
            self.desk.edit(files);
        }
        Ok(text.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.text.ends_with(b"wait\n")
            && let Some(files) = self.edit.take()
        {
            self.desk.edit(files);
        }
        Ok(())
    }
}

struct Ran {
    out: String,
    log: String,
    stop: Option<String>,
    /// `done` or `again` for each version that the program has looked at.
    answers: Vec<&'static str>,
}

fn run<'a>(files: Files, steps: Vec<Step<'a>>, on_print: Option<Files<'a>>) -> Ran {
    run_from(files, steps, on_print, None)
}

/// The version `at_start` is there before the first command.
fn run_from<'a>(
    files: Files,
    steps: Vec<Step<'a>>,
    on_print: Option<Files<'a>>,
    at_start: Option<Files>,
) -> Ran {
    let first = compile(files);
    let (program, sources) = (first.program.clone(), first.sources.clone());
    let desk = Rc::new(Desk {
        current: RefCell::new(first),
        new: RefCell::default(),
        flag: Arc::default(),
        answers: RefCell::default(),
        time: Cell::default(),
    });
    if let Some(files) = at_start {
        desk.edit(files);
    }
    let mut out = Screen {
        desk: desk.clone(),
        text: Vec::new(),
        edit: on_print,
    };
    let mut log = Vec::new();
    let clock = || {
        let now = desk.time.get() + Duration::from_millis(1);
        desk.time.set(now);
        now
    };
    let env = Env {
        sources: &sources,
        settings: &Settings::default(),
        args: Vec::new(),
        input: &mut Script {
            desk: desk.clone(),
            steps: steps.into(),
        },
        out: &mut out,
        errors: &mut log,
    };
    let stop = run_renewed(&program, env, Some(&clock), &mut Renew(desk.clone())).err();
    let stop = stop.and_then(|stop| match stop {
        Stop::Panic(error) | Stop::Raised(error) => {
            Some(error.render(&desk.current.borrow().sources))
        }
        _ => None,
    });
    let answers = desk.answers.borrow().clone();
    Ran {
        out: String::from_utf8(out.text).unwrap(),
        log: String::from_utf8(log).unwrap(),
        stop,
        answers,
    }
}

/// A program of one main file and one library file. The library is edited between the lines.
#[track_caller]
fn check(main: &str, versions: &[&str], expected: &str) {
    let texts: Vec<[(&str, &str); 2]> = versions
        .iter()
        .map(|text| [("main.dzg", main), ("lib.dzg", *text)])
        .collect();
    let mut steps = vec![Say("0")];
    for text in &texts[1..] {
        steps.extend([Edit(text), Say("next")]);
    }
    let ran = run(&texts[0], steps, None);
    assert_eq!(ran.stop, None, "{}", ran.out);
    assert_eq!(ran.out, expected);
    assert_eq!(ran.log, "");
    assert_eq!(ran.answers, vec!["done"; versions.len() - 1]);
}

/// Whether the new version can come into the running program.
#[track_caller]
fn check_answer(old: Files, new: Files, answer: &str) {
    let reload = compile(old).reload(&compile(new));
    let found = if reload.is_some() { "done" } else { "again" };
    assert_eq!(found, answer, "{new:?}");
}

/// The same for one file besides the main one, where a part of the text is replaced.
#[track_caller]
fn check_edit(lib: &str, from: &str, to: &str, answer: &str) {
    assert!(lib.contains(from), "{from}");
    let main = ("main.dzg", "x = gets\n");
    let new = lib.replacen(from, to, 1);
    check_answer(
        &[main, ("lib.dzg", lib)],
        &[main, ("lib.dzg", &new)],
        answer,
    );
}

const READ: &str = "items : Array(String) = []
loop do
  line = gets
  break if !line
  items << line
  puts text(items)
end
";

#[test]
fn function_from_another_file() {
    check(
        READ,
        &[
            "def text(items : Array(String)) : String\n  \"old #{items.join(\",\")}\"\nend\n",
            "def text(items : Array(String)) : String\n  \"new #{items.join(\",\")}\"\nend\n",
        ],
        "old 0\nnew 0,next\n",
    );
}

#[test]
fn method_of_an_old_object() {
    let lib = |word: &str| {
        format!(
            "class Counter
  count : Int = 0
  def add : String
    self.count += 1
    \"{word} #{{count}}\"
  end
end
"
        )
    };
    check(
        "c = Counter.new\nwhile gets\n  puts c.add\nend\n",
        &[&lib("old"), &lib("new")],
        "old 1\nnew 2\n",
    );
}

#[test]
fn methods_of_every_kind() {
    let lib = "struct Point
  x : Int
  def shown : Int
    x + 1
  end
end
class Shop
  size : Int = 0
  def self.title : String
    \"shop1\"
  end
  def width=(value : Int)
    self.size = value * 1
  end
  def to_s : String
    \"text1\"
  end
end
module Tools
  def name : String
    \"tool1\"
  end
end
extend Int
  def twice : Int
    self * 1
  end
end
def add(a : Int, b : Int = 1) : Int
  a + b
end
";
    let new = lib.replace("x + 1", "x + 9").replace("shop1", "shop9");
    let new = new
        .replace("value * 1", "value * 9")
        .replace("text1", "text9");
    let new = new
        .replace("tool1", "tool9")
        .replace("self * 1", "self * 9");
    let new = new.replace("b : Int = 1", "b : Int = 9");
    let main = "use_lib = Point.new(x: 0)
shop = Shop.new
while gets
  shop.width = 1
  puts \"#{use_lib.shown} #{Shop.title} #{shop.size} #{shop} #{Tools.name} #{1.twice}\"
end
";
    // Extensions are seen only in their own file, so the call is there too.
    let main = main.replace("#{1.twice}", "#{double} #{plus}");
    let tail = "def double : Int\n  1.twice\nend\ndef plus : Int\n  add(0)\nend\n";
    check(
        &main,
        &[&(lib.to_string() + tail), &(new + tail)],
        "1 shop1 1 text1 tool1 1 1\n9 shop9 9 text9 tool9 9 9\n",
    );
}

#[test]
fn place_of_an_error() {
    let main = ("main.dzg", "while gets\n  puts half(0)\nend\n");
    let old = [main, ("lib.dzg", "def half(n : Int) : Int\n  n\nend\n")];
    let new = [
        main,
        (
            "lib.dzg",
            "# One more line.\ndef half(n : Int) : Int\n  10 / n\nend\n",
        ),
    ];
    let ran = run(&old, vec![Say("a"), Edit(&new), Say("b")], None);
    assert_eq!(ran.out, "0\n");
    let stop = ran.stop.unwrap();
    assert!(stop.contains("lib.dzg:3:"), "{stop}");
    assert!(stop.contains("10 / n"), "{stop}");
    // The place of the call is in code that has started before the edit.
    let old = [
        ("main.dzg", "wait\n"),
        (
            "lib.dzg",
            "def wait\n  gets rescue nil\n  panic(\"here\")\nend\n",
        ),
    ];
    let new = [
        ("main.dzg", "wait\n"),
        ("lib.dzg", "# One.\n# Two.\ndef wait\n  puts 1\nend\n"),
    ];
    let ran = run(&old, vec![Edit(&new), Say("b")], None);
    let stop = ran.stop.unwrap();
    assert!(stop.contains("lib.dzg:3:"), "{stop}");
    assert!(stop.contains("panic(\"here\")"), "{stop}");
}

#[test]
fn new_class_in_a_new_file() {
    let main = ("main.dzg", "while gets\n  puts text\nend\n");
    let old = [main, ("lib.dzg", "def text : String\n  \"old\"\nend\n")];
    let new = [
        main,
        (
            "lib.dzg",
            "def text : String\n  User.new(name: \"Anya\", kind: :big).hello\nend\n",
        ),
        (
            "user.dzg",
            "enum Kind
  big
  small
end
mixin Named
  abstract def name : String
  def hello : String
    \"Hello, #{name}#{all.sum}\"
  end
end
class Box(T)
  items : Array(T) = []
  def add(item : T) : Array(T)
    items << item
    items
  end
end
class User
  include Named
  name : String
  kind : Kind
  def all : Array(Int)
    Box(Int).new.add(kind == :big ? 7 : 1)
  end
end
",
        ),
    ];
    let new: Vec<(&str, String)> = new
        .iter()
        .map(|(name, text)| (*name, text.replace("#{all.sum}", "")))
        .collect();
    let new: Vec<(&str, &str)> = new.iter().map(|(a, b)| (*a, b.as_str())).collect();
    let ran = run(&old, vec![Say("a"), Edit(&new), Say("b")], None);
    assert_eq!(ran.stop, None);
    assert_eq!(ran.out, "old\nHello, Anya\n");
    assert_eq!(ran.answers, ["done"]);
}

#[test]
fn new_override() {
    let old = "class Animal
  def name : String
    \"animal\"
  end
end
class Dog < Animal
end
";
    let new = old.replace(
        "class Dog < Animal\n",
        "class Dog < Animal\n  def name : String\n    \"dog\"\n  end\n",
    );
    check(
        "d = Dog.new\nwhile gets\n  puts d.name\nend\n",
        &[old, &new],
        "animal\ndog\n",
    );
}

#[test]
fn started_call_keeps_its_code() {
    let lib = |word: &str| {
        format!(
            "def ask(n : Int) : String
  [n].each do |one|
    puts \"{word} #{{one}}\"
    gets rescue nil
    puts \"{word} #{{one}} end\"
  end
  \"{word}\"
end
"
        )
    };
    let main = "puts ask(1)\nputs ask(2)\n";
    let (old, new) = (lib("old"), lib("new"));
    let old = [("main.dzg", main), ("lib.dzg", old.as_str())];
    let new = [("main.dzg", main), ("lib.dzg", new.as_str())];
    let ran = run(&old, vec![Edit(&new), Say("a"), Say("b")], None);
    assert_eq!(ran.stop, None);
    assert_eq!(ran.out, "old 1\nold 1 end\nold\nnew 2\nnew 2 end\nnew\n");
}

#[test]
fn old_lambda() {
    let lib = |word: &str| {
        format!(
            "def make(n : Int) : (() -> String)
  ->() {{ \"{word} #{{n}} #{{name}}\" }}
end
def name : String
  \"{word}\"
end
"
        )
    };
    check(
        "f = make(1)\nwhile gets\n  puts f.call\n  puts make(2).call\nend\n",
        &[&lib("old"), &lib("new")],
        "old 1 old\nold 2 old\nold 1 new\nnew 2 new\n",
    );
}

#[test]
fn endless_loop() {
    let main = ("main.dzg", "loop { step }\n");
    let old = [main, ("lib.dzg", "def step\n  puts \"edit\"\nend\n")];
    let new = [
        main,
        ("lib.dzg", "def step\n  puts \"new\"\n  exit 0\nend\n"),
    ];
    let ran = run(&old, Vec::new(), Some(&new));
    assert!(ran.out.ends_with("edit\nnew\n"), "{}", ran.out);
    assert_eq!(ran.answers, ["done"]);
}

#[test]
fn right_after_the_input() {
    let main = ("main.dzg", "name = gets ?? \"\"\nputs greeting(name)\n");
    let old = [
        main,
        (
            "lib.dzg",
            "def greeting(n : String) : String\n  \"old #{n}\"\nend\n",
        ),
    ];
    let new = [
        main,
        (
            "lib.dzg",
            "def greeting(n : String) : String\n  \"new #{n}\"\nend\n",
        ),
    ];
    let ran = run(&old, vec![Edit(&new), Say("Anya")], None);
    assert_eq!(ran.out, "new Anya\n");
}

const CART: &str = "class Cart
  writable count : Int = 1
  lazy total : Int = price * 2
  def price : Int
    puts \"price\"
    10
  end
  def put(n : Int)
    self.total = n
  end
end
class Other
  def name : String
    \"old\"
  end
end
";

#[test]
fn lazy_is_computed_again() {
    let new = CART.replace("10", "20");
    check(
        "c = Cart.new\nwhile gets\n  puts c.total\n  puts c.total\nend\n",
        &[CART, &new],
        "price\n20\n20\nprice\n40\n40\n",
    );
}

#[test]
fn lazy_of_a_subclass() {
    let old = "class Base
  def price : Int
    1
  end
end
class Cart < Base
  lazy total : Int = price * 2
end
";
    check(
        "c = Cart.new\nwhile gets\n  puts c.total\nend\n",
        &[old, &old.replace("    1\n", "    5\n")],
        "2\n10\n",
    );
}

#[test]
fn written_lazy_stays() {
    let new = CART.replace("10", "20");
    check(
        "c = Cart.new\nc.put(5)\nwhile gets\n  puts c.total\nend\n",
        &[CART, &new],
        "5\n5\n",
    );
}

#[test]
fn memoized_is_computed_again() {
    let old = "class Cart
  @memoized
  def total(n : Int) : Int
    puts \"run\"
    n * price
  end
  def price : Int
    2
  end
end
";
    check(
        "c = Cart.new\nwhile gets\n  puts c.total(5)\n  puts c.total(5)\nend\n",
        &[old, &old.replace("    2\n", "    3\n")],
        "run\n10\n10\nrun\n15\n15\n",
    );
}

#[test]
fn other_class_is_not_touched() {
    check(
        "c = Cart.new\no = Other.new\nwhile gets\n  puts c.total\n  puts o.name\nend\n",
        &[CART, &CART.replace("old", "new")],
        "price\n20\nold\n20\nnew\n",
    );
}

const ACTORS: &str = "actor Account
  owner : String = \"nobody\"
  count : Int = 0
  def on_start
    puts \"start #{owner}\"
  end
  def add : Int
    self.count += 1
    count
  end
  def about : String
    \"#{owner} #{count}\"
  end
  def wait : String
    gets rescue nil
    \"old\"
  end
end
actor Other
  count : Int = 0
  def add : Int
    self.count += 1
    count
  end
end
single actor Metrics
  count : Int = 0
  def add : Int
    self.count += 1
    count
  end
end
";

#[test]
fn actor_keeps_its_fields() {
    let new = ACTORS.replacen("+= 1", "+= 10", 1);
    check(
        "a = Account.spawn\na.add\nwhile gets\n  puts a.add\nend\n",
        &[ACTORS, &new],
        "start nobody\n2\n12\n",
    );
}

#[test]
fn message_that_has_started() {
    let main = "a = Account.spawn\nputs a.wait\nputs a.wait\n";
    let new = ACTORS.replace("\"old\"", "\"new\"");
    let old = [("main.dzg", main), ("lib.dzg", ACTORS)];
    let new = [("main.dzg", main), ("lib.dzg", new.as_str())];
    let ran = run(&old, vec![Edit(&new), Say("1"), Say("2")], None);
    assert_eq!(ran.out, "start nobody\nold\nnew\n");
}

#[test]
fn message_in_the_queue() {
    let main = "a = Account.spawn
one = a.async.wait
two = a.async.wait
puts one.await
puts two.await
";
    // The new body has more variables than the old one.
    let new = ACTORS.replace(
        "    \"old\"",
        "    parts = [\"n\", \"e\", \"w\"]\n    last = parts.join(\"\")\n    last",
    );
    let old = [("main.dzg", main), ("lib.dzg", ACTORS)];
    let new = [("main.dzg", main), ("lib.dzg", new.as_str())];
    let ran = run(&old, vec![Edit(&new), Say("1"), Say("2")], None);
    assert_eq!(ran.stop, None);
    assert_eq!(ran.out, "start nobody\nold\nnew\n");
}

#[test]
fn single_actor() {
    let place = ACTORS.find("single").unwrap();
    let new = ACTORS[..place].to_string() + &ACTORS[place..].replace("+= 1", "+= 10");
    check(
        "while gets\n  puts Metrics.add\nend\n",
        &[ACTORS, &new],
        "1\n11\n",
    );
}

#[test]
fn new_field_of_an_actor() {
    let new = ACTORS.replacen("  owner : String", "  limit : Int = 5\n  owner : String", 1);
    let new = new.replacen("\"#{owner} #{count}\"", "\"#{owner} #{count} #{limit}\"", 1);
    check(
        "a = Account.spawn(owner: \"Anya\")
o = Other.spawn
a.add
while gets
  o.add
  puts \"#{a.about} #{o.add}\"
  a.add
end
",
        &[ACTORS, &new],
        "start Anya\nAnya 1 2\nstart Anya\nAnya 0 5 4\n",
    );
}

#[test]
fn new_value_of_a_single_actor() {
    let place = ACTORS.find("single").unwrap();
    let new = ACTORS[..place].to_string() + &ACTORS[place..].replace("Int = 0", "Int = 100");
    check(
        "while gets\n  puts Metrics.add\nend\n",
        &[ACTORS, &new],
        "1\n101\n",
    );
}

#[test]
fn busy_actor() {
    let main = "a = Account.spawn\nputs a.wait\nputs a.about\n";
    let new = ACTORS.replacen("  owner :", "  limit : Int = 5\n  owner :", 1);
    let old = [("main.dzg", main), ("lib.dzg", ACTORS)];
    let new = [("main.dzg", main), ("lib.dzg", new.as_str())];
    let ran = run(&old, vec![Edit(&new), Say("1")], None);
    assert_eq!(ran.stop, None);
    assert_eq!(ran.out, "start nobody\nstart nobody\nold\nnobody 0\n");
    assert_eq!(ran.answers, ["done"]);
}

#[test]
fn actor_that_is_never_free() {
    let main = "a = Account.spawn\na.within(1000.seconds).spin\n";
    let spin = "  def spin\n    puts \"edit\"\n    n = 0\n    while n < 5000\n      n += 1\n    end\n  end\n";
    let old = ACTORS.replacen("  def on_start", &format!("{spin}  def on_start"), 1);
    let new = old.replacen("  owner :", "  limit : Int = 5\n  owner :", 1);
    let old = [("main.dzg", main), ("lib.dzg", old.as_str())];
    let new = [("main.dzg", main), ("lib.dzg", new.as_str())];
    let ran = run(&old, Vec::new(), Some(&new));
    assert_eq!(ran.stop, None);
    assert_eq!(ran.answers, ["again"]);
}

#[test]
fn owned_actors_stop() {
    let lib = "actor Child
  def name : String
    \"child\"
  end
end
actor Boss
  size : Int = 1
  child : Child? = nil
  def on_start
    self.child = Child.spawn
  end
  def give : Child?
    child
  end
end
def ask(child : Child?) : String
  child ? child.name : \"none\"
rescue e : ActorDown
  e.message
end
";
    let new = lib.replace("size : Int = 1", "size : Int = 2");
    check(
        "b = Boss.spawn\nchild = b.give\nwhile gets\n  puts ask(child)\n  puts ask(b.give)\nend\n",
        &[lib, &new],
        "child\nchild\nChild has stopped\nchild\n",
    );
}

#[test]
fn field_without_a_value() {
    let old = "actor Account\n  count : Int = 0\nend\ndef make : Account\n  Account.spawn\nend\n";
    let new = old.replace("  count", "  owner : String\n  count");
    let new = new.replace("Account.spawn", "Account.spawn(owner: \"Anya\")");
    let main = ("main.dzg", "a = make\ngets\n");
    check_answer(
        &[main, ("lib.dzg", old)],
        &[main, ("lib.dzg", &new)],
        "again",
    );
}

#[test]
fn commands_and_constants() {
    let old = "NAME = \"a\"\nshared Users : Table(Int, Int)\ndef f\nend\n";
    for (from, to) in [
        ("\"a\"", "\"b\""),
        ("Table(Int, Int)", "Table(Int, String)"),
        ("def f", "OTHER = 1\ndef f"),
        ("def f", "single actor M\nend\ndef f"),
    ] {
        check_edit(old, from, to, "again");
    }
    let lib = ("lib.dzg", old);
    check_answer(
        &[("main.dzg", "puts 1\ngets\n"), lib],
        &[("main.dzg", "puts 2\ngets\n"), lib],
        "again",
    );
    // Only the lines have moved.
    check_answer(
        &[("main.dzg", "puts 1\ngets\n"), lib],
        &[("main.dzg", "# Text.\nputs 1\n\ngets\n"), lib],
        "done",
    );
}

const TYPES: &str = "mixin Loud
  def shout : String
    \"loud\"
  end
end
class Animal
end
class Dog < Animal
  include Loud
  age : Int = 1
  invariant age > 0
  def name : String
    \"dog\"
  end
end
struct Point
  x : Int = 1
end
enum Kind
  big
  small
end
extend Int
  def twice : Int
    self * 2
  end
end
";

#[test]
fn types() {
    for (from, to) in [
        ("age : Int = 1", "age : Int = 2"),
        ("age : Int = 1", "age : Int = 1\n  size : Int = 1"),
        ("x : Int = 1", "x : Int = 1\n  y : Int = 1"),
        ("Dog < Animal", "Dog"),
        ("age > 0", "age >= 0"),
        ("\"loud\"", "\"louder\""),
        ("  include Loud\n", ""),
        ("  small", "  small\n  middle"),
        (
            "extend Int\n",
            "extend Float\n  def half : Float\n    self\n  end\nend\nextend Int\n",
        ),
    ] {
        check_edit(TYPES, from, to, "again");
    }
    check_edit(TYPES, "\"dog\"", "\"cat\"", "done");
    check_edit(TYPES, "self * 2", "self * 3", "done");
}

const CALLS: &str = "error Lost
end
error Broken
end
def find(id : Int) : Int raises Lost
  raise Lost.new if id == 0
  id
end
def other : Int
  1
end
";

#[test]
fn signature_and_removal() {
    for (from, to) in [
        ("find(id : Int)", "find(key : Int, id : Int)"),
        ("find(id : Int)", "find(id : Int = 1)"),
        ("other : Int\n  1", "other : Float\n  1.0"),
        ("raises Lost\n", "raises Lost, Broken\n"),
        ("def other : Int\n  1\nend\n", ""),
        ("def other", "def another"),
    ] {
        check_edit(CALLS, from, to, "again");
    }
    check_edit(CALLS, "  id\nend", "  id + 1\nend", "done");
}

/// A `rescue` that is running now may not know about the new parent, so the program starts again.
#[test]
fn parent_of_an_error() {
    const GROUP: &str = "error Failed
  id : Int = 0
end
error Lost
  id : Int = 0
end
error Slow < Failed
end
def text : String
  \"old\"
end
";
    for (from, to) in [
        ("error Lost\n", "error Lost < Failed\n"),
        ("error Slow < Failed\n", "error Slow\n  id : Int = 0\n"),
        ("error Slow < Failed", "error Slow < Lost"),
        (
            "error Slow < Failed\n",
            "error Slow < Failed\n  n : Int = 1\n",
        ),
    ] {
        check_edit(GROUP, from, to, "again");
    }
    check_edit(GROUP, "\"old\"", "\"new\"", "done");
    check_edit(GROUP, "error Lost\n", "error Lost < Error\n", "done");
}

/// The old `rescue` catches an error that has appeared after the start.
#[test]
fn new_error_of_an_old_group() {
    let lib = |heir: &str, raised: &str| {
        format!(
            "error Failed\n  id : Int\nend\n{heir}def text(items : Array(String)) : String raises Failed\n  \
             raise {raised}.new(id: items.size)\nend\n"
        )
    };
    let main = "items : Array(String) = []
loop do
  line = gets
  break if !line
  items << line
  puts text(items)
rescue e : Failed
  puts \"#{e} #{e.id}\"
end
";
    check(
        main,
        &[
            &lib("", "Failed"),
            &lib("error Lost < Failed\nend\n", "Lost"),
        ],
        "Failed 1\nLost 2\n",
    );
}

#[test]
fn configs_and_dynamic_files() {
    let old = "config App\n  size : Int = 1\nend\ndef f : Int\n  1\nend\n";
    check_edit(old, "Int = 1", "Int = 2", "again");
    check_edit(old, "config App", "# dynamic\nconfig App", "again");
    check_edit(old, "  1\nend", "  2\nend", "done");
}

#[test]
fn own_hash() {
    let old = "class Key
  id : Int
  def hash : Int
    small(id)
  end
  def ==(other : Key) : Bool
    id == other.id
  end
  def name : String
    \"old\"
  end
end
def small(n : Int) : Int
  n % 10
end
def far : Int
  1
end
";
    check_edit(old, "n % 10", "n % 5", "again");
    check_edit(old, "id == other.id", "other.id == id", "again");
    check_edit(old, "\"old\"", "\"new\"", "done");
    check_edit(old, "  1\n", "  2\n", "done");
}

#[test]
fn tests_near_the_code() {
    let test = "test \"one\" do
  assert 1 == 1
end
describe \"group\" do
  let x = 1
  before do
    x
  end
  it \"two\" do
    assert x == 1
  end
end
";
    let code = "class User\n  def name : String\n    \"old\"\n  end\nend\ndef text : String\n  \"old\"\nend\n";
    let both = code.to_string() + test;
    let changed = both.replace("1 == 1", "2 == 2").replace("x = 1", "x = 2");
    let versions = [code, &both, &changed, code, &code.replace("old", "new")];
    check(
        "u = User.new\nn = 0\nwhile gets\n  n += 1\n  puts \"#{n} #{u.name} #{text}\"\nend\n",
        &versions,
        "1 old old\n2 old old\n3 old old\n4 old old\n5 new new\n",
    );
}

/// The new version has one more error, so `InputError` has another number there.
#[test]
fn wrong_line_after_an_edit() {
    let main = (
        "main.dzg",
        "loop do\n  line = gets\n  break if !line\n  puts text(line)\nrescue InputError\n  \
         puts \"bad\"\nend\n",
    );
    let old = "def text(line : String) : String\n  \"old #{line}\"\nend\n";
    let new = format!("error Other\nend\n{}", old.replace("old", "new"));
    let new = [main, ("lib.dzg", new.as_str())];
    let steps = vec![Say("a"), Broken, Edit(&new), Broken, Say("b"), Broken];
    let ran = run(&[main, ("lib.dzg", old)], steps, None);
    assert_eq!(ran.out, "old a\nbad\nbad\nnew b\nbad\n");
    assert_eq!(ran.answers, ["done"]);
    assert_eq!(ran.stop, None);
}

#[test]
fn many_versions() {
    let lib = |n: i32| {
        format!("def text(items : Array(String)) : String\n  \"{n} #{{items.size}}\"\nend\n")
    };
    let texts: Vec<String> = (1..=4).map(lib).collect();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    check(READ, &texts, "1 1\n2 2\n3 3\n4 4\n");
}

#[test]
fn two_edits_before_one_line() {
    let main = ("main.dzg", "n = 1\ngets\nn += 1\nputs text(n)\n");
    let lib = |word: &str| format!("def text(n : Int) : String\n  \"{word} #{{n}}\"\nend\n");
    let texts = [lib("one"), lib("two"), lib("three")];
    let files = texts
        .each_ref()
        .map(|text| [main, ("lib.dzg", text.as_str())]);
    let steps = vec![Edit(&files[1]), Edit(&files[2]), Say("a")];
    let ran = run(&files[0], steps, None);
    assert_eq!(ran.out, "three 2\n");
    assert_eq!(ran.answers, ["done"]);
}

#[test]
fn same_program_gives_no_changes() {
    for lib in [ACTORS, CART, TYPES, CALLS] {
        let files = [("main.dzg", "gets\n"), ("lib.dzg", lib)];
        let reload = compile(&files).reload(&compile(&files));
        let reload = reload.expect("nothing has changed");
        assert!(reload.moved.is_empty() && reload.actors.is_empty());
        assert!(reload.classes.is_empty());
    }
}

/// An actor starts again in the middle of a loop, and the condition of the loop is not lost.
#[test]
fn new_field_in_an_endless_loop() {
    let lib = "actor Steps
  count : Int = 0
  def on_start
    puts \"start\"
  end
  def step : Int
    self.count += 1
    puts \"edit\" if count == 3
    count
  end
end
def last(n : Int) : Bool
  false
end
";
    let main = "a = Steps.spawn
n = 0
sum = 0
while n < 50 && !last(n)
  n += 1
  sum += 1 if a.step > 0
end
puts \"#{n} #{sum}\"
puts a.step
";
    let new = lib.replace("Int = 0", "Int = 1000");
    let old = [("main.dzg", main), ("lib.dzg", lib)];
    let new = [("main.dzg", main), ("lib.dzg", new.as_str())];
    let ran = run(&old, Vec::new(), Some(&new));
    assert_eq!(ran.stop, None);
    assert_eq!(ran.answers, ["done"]);
    let (start, end) = ran.out.split_once("edit\n").unwrap();
    assert_eq!(start, "start\n");
    let lines: Vec<&str> = end.lines().collect();
    assert_eq!(lines[..2], ["start", "50 50"], "{}", ran.out);
    assert!(lines[2].parse::<i32>().unwrap() > 1000, "{}", ran.out);
}

/// The first child has already stopped when `Child` gets a field.
#[test]
fn stopped_actor_stays_stopped() {
    let old = "actor Child
  def name : String
    \"child\"
  end
end
actor Boss
  size : Int = 1
  child : Child? = nil
  def on_start
    self.child = Child.spawn
  end
  def give : Child?
    child
  end
end
def ask(child : Child?) : String
  child ? child.name : \"none\"
rescue e : ActorDown
  e.message
end
";
    let second = old.replace("size : Int = 1", "size : Int = 2");
    let third = second.replace("actor Child\n", "actor Child\n  limit : Int = 5\n");
    check(
        "b = Boss.spawn
child = b.give
while gets
  puts ask(child)
  puts ask(b.give)
end
",
        &[old, &second, &third],
        "child\nchild\nChild has stopped\nchild\nChild has stopped\nchild\n",
    );
}

/// The text without numbers of lines: `on_error` can print the place of an error, and a new body moves
/// it.
fn no_places(text: &str) -> String {
    let mut parts = text.split(".dzg:");
    let first = parts.next().unwrap_or_default().to_owned();
    parts.fold(first, |known, part| {
        let rest = part.trim_start_matches(|c: char| c.is_ascii_digit() || c == ':');
        known + ".dzg" + rest
    })
}

/// Every method of an example gets another body that does the same, and the output stays the same.
#[test]
fn examples_with_new_bodies() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let mut done = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|end| end != "dzg") {
            continue;
        }
        let name = path.file_name().unwrap().to_str().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let old = [(name, text.as_str())];
        let Some(first) = try_compile(&old) else {
            continue;
        };
        let same = first.reload(&compile(&old)).expect(name);
        assert!(same.moved.is_empty(), "{name}");
        assert!(same.actors.is_empty(), "{name}");
        // The first command of each method.
        let mut new = String::from("# One more line.\n");
        for line in text.lines() {
            new += &format!("{line}\n");
            if line.trim_start().starts_with("def ") && !line.contains(" = ") {
                new += "swapped_here = 0\n";
            }
        }
        let new = [(name, new.as_str())];
        let is_possible = |new| first.reload(&new).is_some();
        if !try_compile(&new).is_some_and(is_possible) {
            continue;
        }
        let expected = run(&old, Vec::new(), None);
        for steps in [vec![], vec![Edit(&new)]] {
            let has_input = !steps.is_empty();
            let ran = run_from(&old, steps, None, (!has_input).then_some(&new[..]));
            assert_eq!(no_places(&ran.out), no_places(&expected.out), "{name}");
            assert_eq!(ran.stop.is_some(), expected.stop.is_some(), "{name}");
            done += ran.answers.len();
        }
    }
    println!("{done}");
    assert!(done > 20, "{done}");
}

/// The message did not answer in time and goes on after the edit: with its old code, and the next
/// one with the new code.
#[test]
fn message_that_was_put_aside() {
    let lib = "actor Slow
  def work : String
    n = 0
    while n < 3000
      n += 1
    end
    puts \"old end\"
    \"old\"
  end
end
";
    let main = "a = Slow.spawn
puts (a.within(1.seconds).work rescue \"late\")
gets
puts a.within(100.seconds).work
";
    let new = lib.replace("old", "new");
    let old = [("main.dzg", main), ("lib.dzg", lib)];
    let new = [("main.dzg", main), ("lib.dzg", new.as_str())];
    let ran = run(&old, vec![Edit(&new), Say("a")], None);
    assert_eq!(ran.stop, None);
    assert_eq!(ran.out, "late\nold end\nnew end\nnew\n");
    assert_eq!(ran.answers, ["done"]);
}

const TEAM: &str = "supervisor Root
  child Metrics
  pool Mailer, size: 2
end
single actor Metrics
  count : Int = 0
  def add : Int
    self.count += 1
    count
  end
end
actor Mailer
  count : Int = 0
  def on_start
    puts \"start\"
  end
  def add : Int
    self.count += 1
    count
  end
end
";

#[test]
fn supervisor() {
    let main = "gets\nwhile gets\n  puts \"#{Metrics.add} #{Mailer.add}\"\nend\n";
    let faster = TEAM.replace("+= 1", "+= 10");
    let place = faster.rfind("Int = 0").unwrap();
    let other = faster[..place].to_string() + "Int = 100" + &faster[place + 7..];
    let texts = [TEAM, &faster, &other].map(|text| [("main.dzg", main), ("lib.dzg", text)]);
    let steps = vec![
        Say("0"),
        Say("1"),
        Edit(&texts[1]),
        Say("2"),
        Edit(&texts[2]),
        Say("3"),
    ];
    let ran = run(&texts[0], steps, None);
    assert_eq!(ran.stop, None);
    assert_eq!(ran.out, "start\nstart\n1 1\n11 11\nstart\nstart\n21 110\n");
    assert_eq!(ran.answers, ["done", "done"]);
    for (from, to) in [
        ("size: 2", "size: 3"),
        ("  child Metrics\n", ""),
        ("Root\n", "Root\n  restart :all\n"),
        ("Root\n", "Root\n  limit 5, within: 9.seconds\n"),
    ] {
        check_edit(TEAM, from, to, "again");
    }
}

#[test]
fn on_stop_of_a_running_actor() {
    let lib = |stop: &str| {
        format!(
            "actor Counter\n  n : Int = 0\n  def add : Int\n    self.n += 1\n  end\n{stop}end\n"
        )
    };
    let on_stop = |word: &str| format!("  def on_stop\n    puts \"{word} #{{n}}\"\n  end\n");
    let main = "c = Counter.spawn\nwhile gets\n  puts c.add\nend\n";
    let (none, old, new) = (lib(""), lib(&on_stop("old")), lib(&on_stop("new")));
    check(main, &[&none, &new], "1\n2\nnew 2\n");
    check(main, &[&old, &new], "1\n2\nnew 2\n");
    // Without a method the program starts again.
    let main = ("main.dzg", main);
    check_answer(
        &[main, ("lib.dzg", &old)],
        &[main, ("lib.dzg", &none)],
        "again",
    );
}

#[test]
fn actors_with_a_key() {
    let lib = |add: &str, idle: &str| {
        format!(
            "actor Wallet\n  key id : Int\n{idle}  n : Int = 0\n  def add : Int\n    {add}\n  end\n  def \
             on_start\n    puts \"start\"\n  end\nend\n"
        )
    };
    let main = "while gets\n  puts Wallet.at(5).add\nend\n";
    // The same actor goes on with the new method.
    let (old, new) = (lib("self.n += 1", ""), lib("self.n += 10", ""));
    check(main, &[&old, &new], "start\n1\n11\n");

    let old = lib("self.n += 1", "  idle_stop 5.minutes\n");
    let edit = |from: &str, to: &str, answer: &str| check_edit(&old, from, to, answer);
    edit("+= 1", "+= 2", "done");
    edit("5.minutes", "6.minutes", "again");
    edit("key id : Int", "key user : Int", "again");
    edit(
        "key id : Int\n  idle_stop 5.minutes",
        "id : Int = 1",
        "again",
    );
}

const TICKER: &str = "class Changed
end
class Closed
end
actor Ticker
  count : Int = 0
  every 1.seconds do
    self.count += 1
    puts \"old #{count}\"
    exit if count == 3
  end
  on Changed do
    puts \"old event\"
  end
end
";

/// The library is edited while the program waits for its timers.
#[track_caller]
fn check_waiting(edits: &[(&str, &str)], expected: &str) {
    let main = "t = Ticker.spawn\nputs \"wait\"\n";
    let mut new = TICKER.to_string();
    for (from, to) in edits {
        assert!(new.contains(from), "{from}");
        new = new.replacen(from, to, 1);
    }
    let old = [("main.dzg", main), ("lib.dzg", TICKER)];
    let new = [("main.dzg", main), ("lib.dzg", new.as_str())];
    let ran = run(&old, Vec::new(), Some(&new));
    assert_eq!(ran.stop, None, "{}", ran.out);
    assert_eq!(ran.out, expected);
    assert_eq!(ran.answers, ["done"]);
    assert_eq!(ran.log, "");
}

#[test]
fn body_of_a_timer() {
    let edits = [("\"old #", "\"new #")];
    check_waiting(&edits, "wait\nnew 1\nnew 2\nnew 3\n");
}

/// The time has been counted by the old code, so the actor starts again.
#[test]
fn time_of_a_timer() {
    let edits = [
        (
            "every 1.seconds do",
            "after 5.seconds do\n    exit\n  end\n  every 2.seconds do",
        ),
        ("\"old #", "\"new #"),
    ];
    check_waiting(&edits, "wait\nnew 1\nnew 2\n");
}

#[test]
fn removed_timer() {
    let start = TICKER.find("  every").unwrap();
    let end = TICKER.find("  on Changed").unwrap();
    let after = "  after 1.seconds do\n    puts \"after\"\n  end\n";
    check_waiting(&[(&TICKER[start..end], after)], "wait\nafter\n");
}

/// Its code is still running, and it finishes with the old text.
#[test]
fn code_of_after() {
    let main = "t = Ticker.spawn\nt.go\nputs \"wait\"\n";
    let old = "actor Ticker\n  def go\n    after 1.seconds do\n      puts \"old\"\n      go if \
               1 > 2\n    end\n  end\nend\n";
    let new = old.replace("old", "new");
    let old = [("main.dzg", main), ("lib.dzg", old)];
    let new = [("main.dzg", main), ("lib.dzg", new.as_str())];
    let ran = run(&old, Vec::new(), Some(&new));
    assert_eq!((ran.out.as_str(), ran.stop), ("wait\nold\n", None));
    assert_eq!(ran.answers, ["done"]);
}

const PUBLISH: &str = "t = Ticker.spawn
while gets
  Events.publish(Changed.new)
  Events.publish(Closed.new)
end
exit
";

fn silent(events: &str) -> String {
    format!(
        "class Changed\nend\nclass Closed\nend\nactor Ticker\n  count : Int = 0\n{events}\n  \
         def add : Int\n    self.count += 1\n    count\n  end\nend\n"
    )
}

#[test]
fn events() {
    let old = silent("  on Changed do\n    puts \"old #{add}\"\n  end\n");
    let new = old.replace("\"old", "\"new");
    check(PUBLISH, &[&old, &new], "old 1\nnew 2\n");
    let more = format!(
        "{}  on Closed do\n    puts \"closed #{{add}}\"\n  end\nend\n",
        new.strip_suffix("end\n").unwrap()
    );
    check(
        PUBLISH,
        &[&old, &more, &old, &old.replace("old", "last")],
        "old 1\nnew 1\nclosed 2\nold 1\nlast 2\n",
    );
}

/// `lazy` is also reset in a copy that has come from an actor.
#[test]
fn lazy_of_a_copy() {
    let old = "class Note
  lazy size : Int = count
  def count : Int
    10
  end
end
actor Desk
  def back(note : Note) : Note
    note
  end
end
";
    let main = "note = Note.new
note.size
other = Desk.spawn.back(note)
while gets
  puts [note.size, other.size]
end
";
    let new = old.replace("    10\n", "    20\n");
    check(main, &[old, &new], "[10, 10]\n[20, 20]\n");
}

/// The main function of the old version goes on with its `T`, and the numbers of types are new.
#[test]
fn type_as_an_argument() {
    let main = "def all(type : Type(T)) raises InputError, JsonError forall T
  while gets
    puts load(\"[1]\", Array(T))
  end
end
all(Float)
";
    let load = "def load(text : String, type : Type(T)) : T raises JsonError forall T\n  JSON.parse(text, type)\nend\n";
    let more = "class New(T)\n  a : Hash(String, T)\nend\ndef more : New(Set(Int))\n  New(Set(Int)).new(a: {})\nend\n";
    let twice = "def load(text : String, type : Type(T)) : T raises JsonError forall T\n  more\n  JSON.parse(\"[2]\", type)\nend\n";
    check(main, &[load, &format!("{more}{twice}")], "[1.0]\n[2.0]\n");
}

#[test]
fn struct_of_one_value() {
    let source = "struct Id(Int)\nstruct Size(Int)\n  invariant value > 0\n  \
                  def twice : Int\n    value * 2\n  end\nend\n";
    for (from, to) in [
        ("struct Id(Int)", "struct Id(String)"),
        ("struct Id(Int)", "struct Id\n  value : Int\nend"),
        ("value > 0", "value >= 0"),
    ] {
        check_edit(source, from, to, "again");
    }
    check_edit(source, "value * 2", "value * 3", "done");
    // The value that is already there gets the new method.
    let lib = |text: &str| format!("struct Id(Int)\n  def shown : String\n    {text}\n  end\nend");
    check(
        "id = Id.new(5)\nwhile gets\n  puts id.shown, [id]\nend\n",
        &[&lib("\"a#{value}\""), &lib("\"b#{value}\"")],
        "a5\n[Id(5)]\nb5\n[Id(5)]\n",
    );
}

/// A list from `marks` cannot learn that an heir has its own method now.
#[test]
fn override_of_a_marked_method() {
    let lib = "decorator m\n  mark do |method|\n    method.name\n  end\nend\nclass Page\n  @m\n  def a \
               : Int\n    1\n  end\n  def b : Int\n    1\n  end\nend\nclass Site < Page\n  \
               # methods\nend\n";
    check_edit(lib, "# methods", "def b : Int\n    2\n  end", "done");
    check_edit(lib, "# methods", "def a : Int\n    2\n  end", "again");
}

#[test]
fn second_names_of_types() {
    let lib = "type Rows = Array(Int)\ndef total(rows : Rows) : Int\n  rows.size\nend\n\
               class Shop\n  rows : Rows = []\nend\n";
    check_edit(lib, "rows.size", "rows.size + 1", "done");
    check_edit(
        lib,
        "type Rows = Array(Int)",
        "type Rows = Array(String)",
        "again",
    );
    let full = lib
        .replace("type Rows = Array(Int)\n", "")
        .replace(": Rows", ": Array(Int)");
    check_edit(&full, "Array(Int) = []", "Array(String) = []", "again");
}
