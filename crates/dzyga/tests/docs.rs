//! `dzyga doc`, `doc` in the console and `dzyga check --docs`.

mod common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The files of a project, `Spinfile` is added.
fn save(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let mut all: Vec<(&str, &[u8])> = vec![("Spinfile", b"")];
    all.extend(files.iter().map(|(name, text)| (*name, text.as_bytes())));
    common::save_project(&format!("docs_{name}"), &all)
}

fn dzyga(folder: &Path, args: &[&str], input: &str) -> (Option<i32>, String, String) {
    let mut process = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .args(args)
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The command may end without reading the input.
    let _ = process.stdin.take().unwrap().write_all(input.as_bytes());
    let out = process.wait_with_output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (out.status.code(), text(out.stdout), text(out.stderr))
}

#[track_caller]
fn check_doc(folder: &Path, name: &str, expected: &str) {
    let done = (Some(0), expected.to_string(), String::new());
    assert_eq!(dzyga(folder, &["doc", name], ""), done);
}

#[track_caller]
fn check_no_doc(folder: &Path, name: &str, parts: &[&str]) {
    let (code, out, errors) = dzyga(folder, &["doc", name], "");
    assert_eq!((code, &*out), (Some(1), ""), "{errors}");
    for part in parts {
        assert!(errors.contains(part), "no {part}: {errors}");
    }
}

const ACCOUNT: &str = "error NotEnoughMoney
end

# Money.
class Account
  # What is left.
  balance : Int = 0
  private pin : String = \"\"

  # Takes money.
  #
  #   acc.withdraw(80)  # => 20
  def withdraw(sum : Int) : Int raises NotEnoughMoney
    raise NotEnoughMoney.new if sum > balance
    balance -= sum
  end

  # Adds money.
  # And nothing else.
  def deposit(sum : Int)
    balance += sum
  end

  private def check
  end
end

# At most.
LIMIT = 5

def with_fee(sum : Int) : Int
  sum + LIMIT
end

puts \"never printed\"
";

#[test]
fn method() {
    let folder = save("method", &[("account.dzg", ACCOUNT)]);
    let withdraw = "Account.withdraw(sum : Int) : Int\n\nTakes money.\n\nErrors:   NotEnoughMoney\n\
                    Example:  acc.withdraw(80)  # => 20\nFile:     account.dzg:13\n";
    check_doc(&folder, "Account.withdraw", withdraw);
    let with_fee = "with_fee(sum : Int) : Int\n\nFile:     account.dzg:31\n";
    check_doc(&folder, "with_fee", with_fee);
    let balance = "Account.balance : Int\n\nWhat is left.\n\nFile:     account.dzg:7\n";
    check_doc(&folder, "Account.balance", balance);
    check_doc(
        &folder,
        "LIMIT",
        "LIMIT\n\nAt most.\n\nFile:     account.dzg:29\n",
    );
}

#[test]
fn long_header_and_examples() {
    let source = "error A
end
error B
end
# Text.
#
#   x = 5
#   if true
#     x
#   end
#
# More.
#
#   f(1)
#
#   2
@logged(tag: \"a\")
def f(
  a : Int, # first
  b : Array(Int) = [
    1,
  ],
) : Int raises A, B
  raise A.new if a > 1
  raise B.new if a > 2
  5
end
def g(forall : Int) : Int
  forall
end
def id(x : T) : T forall T
  x
end
# Writes.
decorator logged(tag : String)
  around do |call|
    call.run
  end
end
# Makes nothing.
macro nothing(name)
  quote
  end
end
";
    let folder = save("long_header", &[("a.dzg", source)]);
    let f = "f(a : Int, b : Array(Int) = [1]) : Int\n\nText.\n\nMore.\n\nErrors:   A, B\n\
             Example:  x = 5\n          if true\n            x\n          end\n\
             Example:  f(1)\n\n          2\nFile:     a.dzg:18\n";
    check_doc(&folder, "f", f);
    let g = "g(forall : Int) : Int\n\nFile:     a.dzg:28\n";
    check_doc(&folder, "g", g);
    check_doc(&folder, "id", "id(x : T) : T\n\nFile:     a.dzg:31\n");
    let logged = "logged(tag : String)\n\nWrites.\n\nFile:     a.dzg:35\n";
    check_doc(&folder, "logged", logged);
    let nothing = "nothing(name)\n\nMakes nothing.\n\nFile:     a.dzg:41\n";
    check_doc(&folder, "nothing", nothing);
}

#[test]
fn where_the_method_is() {
    let source = "class User
  # Its name.
  def name : String
    \"a\"
  end
  def self.find : Int
    1
  end
  def find : Int
    2
  end
  private def closed
  end
end
class Admin < User
end
mixin Drafts
  # From a mixin.
  def drafts : Int
    0
  end
end
module Shop
  class Boss < Admin
    include Drafts
    state(\"draft\")
  end
end
macro state(name)
  quote
    # It is not shown.
    def $(\"#{name.value}?\") : Bool
      true
    end
  end
end
extend Int
  # Two times.
  def twice : Int
    self * 2
  end
end
";
    let folder = save("where", &[("a.dzg", source)]);
    let name = "User.name : String\n\nIts name.\n\nFile:     a.dzg:3\n";
    check_doc(&folder, "Admin.name", name);
    check_doc(&folder, "Shop::Boss.name", name);
    let drafts = "Drafts.drafts : Int\n\nFrom a mixin.\n\nFile:     a.dzg:19\n";
    check_doc(&folder, "Shop::Boss.drafts", drafts);
    let both = "User.find : Int\n\nFile:     a.dzg:9\n\nUser.self.find : Int\n\n\
                File:     a.dzg:6\n";
    check_doc(&folder, "User.find", both);
    let own = "User.self.find : Int\n\nFile:     a.dzg:6\n";
    check_doc(&folder, "User.self.find", own);
    let made = "Shop::Boss.draft? : Bool\n\nFile:     a.dzg:26\n";
    check_doc(&folder, "Shop::Boss.draft?", made);
    let twice = "Int.twice : Int\n\nTwo times.\n\nFile:     a.dzg:39\n";
    check_doc(&folder, "Int.twice", twice);
    // `private` belongs only to its own type.
    check_no_doc(&folder, "Admin.closed", &["there is no `Admin.closed`"]);
    check_no_doc(&folder, "String", &["`String` is a part of the language"]);
}

#[test]
fn types() {
    let folder = save("types", &[("account.dzg", ACCOUNT)]);
    let account = "class Account\n\nMoney.\n\nbalance : Int\n  What is left.\n\n\
                   withdraw(sum : Int) : Int\n  Takes money.\ndeposit(sum : Int)\n  \
                   Adds money.\n\nFile:     account.dzg:5\n";
    check_doc(&folder, "Account", account);
    let error = "error NotEnoughMoney\n\nFile:     account.dzg:1\n";
    check_doc(&folder, "NotEnoughMoney", error);

    let errors =
        "# Any.\nerror Failed\n  # Which one.\n  id : Int\nend\nerror Lost < Failed\nend\n";
    let folder = save("error_parent", &[("a.dzg", errors)]);
    check_doc(
        &folder,
        "Lost",
        "error Lost < Failed\n\nFile:     a.dzg:6\n",
    );

    let source = "enum Pay(T)
  # Done.
  paid(sum : Int, by : T)
  lost
end
class Box(T) < Base(T)
  def self.make : Int
    1
  end
end
class Base(T)
end
struct Point
  x : Int = 0
end
mixin Shape
  abstract def area : Int
end
";
    let folder = save("other_types", &[("a.dzg", source)]);
    let pay = "enum Pay(T)\n\npaid(sum : Int, by : T)\n  Done.\nlost\n\nFile:     a.dzg:1\n";
    check_doc(&folder, "Pay", pay);
    let paid = "Pay.paid(sum : Int, by : T)\n\nDone.\n\nFile:     a.dzg:3\n";
    check_doc(&folder, "Pay.paid", paid);
    let boxed = "class Box(T) < Base(T)\n\nself.make : Int\n\nFile:     a.dzg:6\n";
    check_doc(&folder, "Box", boxed);
    let point = "struct Point\n\nx : Int\n\nFile:     a.dzg:13\n";
    check_doc(&folder, "Point", point);
    let shape = "mixin Shape\n\narea : Int\n\nFile:     a.dzg:16\n";
    check_doc(&folder, "Shape", shape);
}

#[test]
fn modules() {
    let first = "# First.
module Shop
  def total : Int
    1
  end
  # In it.
  class Cart
    def inside
    end
  end
  internal class Parser
    def go
    end
  end
end
";
    let second = "# Second.
module Shop
  def other
  end
end
";
    let folder = save("modules", &[("lib/a.dzg", first), ("lib/b.dzg", second)]);
    let shop = "module Shop\n\nFirst.\n\nSecond.\n\ntotal : Int\nclass Shop::Cart\n  In it.\n\
                other\n\nFile:     lib/a.dzg:2\nFile:     lib/b.dzg:2\n";
    check_doc(&folder, "Shop", shop);
    check_no_doc(&folder, "Shop::Parser", &["`Shop::Parser` is `internal`"]);
    check_no_doc(&folder, "Shop::Parser.go", &["is `internal`"]);
    // Names of files start from the current folder.
    let total = "Shop.total : Int\n\nFile:     a.dzg:3\n";
    check_doc(&folder.join("lib"), "Shop.total", total);
}

#[test]
fn wrong_names() {
    let folder = save("wrong_names", &[("account.dzg", ACCOUNT)]);
    let typo = ["`Account.withdrw`", "maybe you meant `Account.withdraw`"];
    check_no_doc(&folder, "Account.withdrw", &typo);
    check_no_doc(&folder, "Account.check", &["`Account.check` is `private`"]);
    // A closed name is not suggested.
    let (_, _, errors) = dzyga(&folder, &["doc", "Account.chek"], "");
    assert_eq!(errors, "dzyga: there is no `Account.chek`\n");
    check_no_doc(&folder, "", &["there is no ``"]);
    check_no_doc(&folder, "Account.", &["there is no `Account.`"]);
    // They are in the language, not in the project.
    check_no_doc(&folder, "gets", &["there is no `gets`"]);
    check_no_doc(&folder, "InputError", &["a part of the language"]);
}

#[track_caller]
fn check_usage(folder: &Path, args: &[&str], problem: &str) {
    let (code, out, errors) = dzyga(folder, args, "");
    assert_eq!((code, &*out), (Some(2), ""), "{errors}");
    assert!(
        errors.starts_with(&format!("dzyga: {problem}\n")),
        "{errors}"
    );
    assert!(errors.contains("Usage: dzyga run"), "{errors}");
}

#[test]
fn wrong_calls() {
    let folder = save("wrong_calls", &[("a.dzg", "class A\nend\n")]);
    let outside = common::save_project("docs_no_project", &[("a.dzg", b"class A\nend\n")]);
    let no_name = "no name given, for example `dzyga doc Account.deposit`";
    check_usage(&folder, &["doc"], no_name);
    check_usage(
        &folder,
        &["doc", "A", "B"],
        "`dzyga doc` takes one name, `B` is extra",
    );
    check_usage(&folder, &["doc", "--pdf"], "unknown option `--pdf`");
    check_usage(
        &outside,
        &["doc", "A"],
        "there is no `Spinfile` here or above",
    );

    let extra = "`dzyga check --docs` takes one file, `b.dzg` is extra";
    check_usage(&folder, &["check", "--docs", "a.dzg", "b.dzg"], extra);
    let no_file = "no file given, and there is no `Spinfile` here or above";
    check_usage(&outside, &["check", "--docs"], no_file);
    let late = "`--docs` goes before the file name";
    check_usage(&folder, &["check", "a.dzg", "--docs"], late);
    let (code, _, errors) = dzyga(&folder, &["check", "--docs", "missing.dzg"], "");
    assert_eq!(code, Some(1));
    assert!(errors.contains("`missing.dzg`"), "{errors}");

    let (_, help, _) = dzyga(&folder, &["--help"], "");
    assert!(help.contains("dzyga doc NAME"), "{help}");
    assert!(help.contains("dzyga check --docs [FILE.dzg]"), "{help}");
}

#[test]
fn errors_in_other_files() {
    let good = "# Text.\nclass A\nend\nputs missing\n";
    let made = "macro bad\n  panic(\"no\")\nend\nclass B\n  bad()\nend\n";
    let files = [
        ("lib/a.dzg", good),
        ("lib/b.dzg", "def (\n"),
        ("lib/c.dzg", made),
    ];
    let folder = save("errors_in_other", &files);
    let (code, out, errors) = dzyga(&folder, &["doc", "A"], "");
    let expected = "class A\n\nText.\n\nFile:     lib/a.dzg:2\n";
    assert_eq!((code, &*out), (Some(0), expected));
    assert!(errors.starts_with("lib/b.dzg:1:5: "), "{errors}");
    assert!(errors.contains("lib/c.dzg:2:"), "{errors}");
    // What is written in the file with a broken macro is known.
    let (code, out, _) = dzyga(&folder, &["doc", "B"], "");
    let expected = "class B\n\nFile:     lib/c.dzg:4\n";
    assert_eq!((code, &*out), (Some(0), expected));
}

#[track_caller]
fn check_console(folder: &Path, input: &str, expected: &str) {
    let done = (Some(0), expected.to_string(), String::new());
    assert_eq!(dzyga(folder, &["console"], input), done, "{input}");
}

#[test]
fn console() {
    let source = ACCOUNT.split("puts").next().unwrap();
    let folder = save("console", &[("account.dzg", source)]);
    let deposit = "Account.deposit(sum : Int)\n\nAdds money.\nAnd nothing else.\n\n\
                   File:     account.dzg:20\n=> 5\n";
    check_console(&folder, "doc Account.deposit\n5\n", deposit);
    let twice = "def twice(x : Int) : Int\n  x * 2\nend\n";
    let described = "twice(x : Int) : Int\n\nDoubles.\n";
    check_console(
        &folder,
        &format!("# Doubles.\n{twice}doc twice\n"),
        described,
    );
    let lines = "twice(x : Int) : Int\n\nDoubles.\nFast.\n\nExample:  twice(1)  # => 2\n";
    let comment = "# Doubles.\n# Fast.\n#\n#   twice(1)  # => 2\n";
    check_console(&folder, &format!("{comment}{twice}doc twice\n"), lines);
    // An empty line and another input cancel the comment.
    let bare = "twice(x : Int) : Int\n";
    check_console(&folder, &format!("# No.\n\n{twice}doc twice\n"), bare);
    let between = format!("# No.\n1\n{twice}doc twice\n");
    check_console(&folder, &between, &format!("=> 1\n{bare}"));
    // A new declaration replaces the old one.
    let again =
        "# Old.\nclass A\n  x : Int = 0\nend\n# New.\nclass A\n  # Its.\n  y : Int = 0\nend\n";
    let new = "class A\n\nNew.\n\ny : Int\n  Its.\n";
    check_console(&folder, &format!("{again}doc A\n"), new);
    // A refused input does not leave a declaration.
    let (code, out, errors) = dzyga(&folder, &["console"], "def bad\n  nope\nend\ndoc bad\n2\n");
    assert_eq!((code, &*out), (Some(0), "=> 2\n"));
    let unknown = "(console 2):1:5: there is no `bad`\ndoc bad\n    ^^^\n";
    assert!(errors.ends_with(unknown), "{errors}");
}

#[test]
fn own_doc_in_the_console() {
    let source = "def doc(x : Int) : Int\n  x + 1\nend\nLIMIT = 5\n";
    let folder = save("own_doc", &[("a.dzg", source)]);
    check_console(&folder, "doc(5)\ndoc LIMIT\n", "=> 6\n=> 6\n");
    let folder = save("no_own_doc", &[("a.dzg", "LIMIT = 5\n")]);
    check_console(&folder, "doc = 5\ndoc + 1\ndoc\n", "=> 5\n=> 6\n=> 5\n");
}

/// Remarks of `dzyga check --docs` about the files `lib/a.dzg`, `lib/b.dzg` and so on.
#[track_caller]
fn check_remarks(name: &str, files: &[&str], expected: &str) {
    let names = ["lib/a.dzg", "lib/b.dzg"];
    let files: Vec<(&str, &str)> = names.into_iter().zip(files.iter().copied()).collect();
    let folder = save(name, &files);
    let code = i32::from(!expected.is_empty());
    let done = (Some(code), expected.to_string(), String::new());
    assert_eq!(dzyga(&folder, &["check", "--docs"], ""), done);
}

#[test]
fn without_a_description() {
    let source = "\n\nclass Cart\n  # Sum.\n  def total : Int\n    1\n  end\nend\n";
    check_remarks(
        "no_text",
        &[source],
        "lib/a.dzg:3: Cart has no description\n",
    );

    let all = "enum Status\n  ok\nend\nmacro m\n  quote\n  end\nend\nLIMIT = 5\ndef f\nend\n\
               mixin Named\nend\nclass A\n  x : Int = 0\n  def self.to_s2 : Int\n    1\n  end\n  \
               def go\n  end\nend\n";
    let expected = "lib/a.dzg:1: Status has no description\nlib/a.dzg:4: m has no description\n\
                    lib/a.dzg:9: f has no description\nlib/a.dzg:11: Named has no description\n\
                    lib/a.dzg:13: A has no description\n\
                    lib/a.dzg:15: A.self.to_s2 has no description\n\
                    lib/a.dzg:18: A.go has no description\n";
    check_remarks("all_kinds", &[all], expected);

    let closed = "# Text.\nclass Cart\n  private def check\n  end\n  def to_s : String\n    \"a\"\n  \
                  end\nend\ninternal class Parser\n  def go\n  end\nend\n";
    check_remarks("closed", &[closed], "");
    // An example alone is enough, an empty comment is not.
    check_remarks("example", &["#   f\ndef f\nend\n"], "");
    let empty = "lib/a.dzg:2: f has no description\n";
    check_remarks("empty", &["#\ndef f\nend\n"], empty);
}

#[test]
fn macros_and_modules_without_a_description() {
    let first = "# Text.\nmacro state(name)\n  quote\n    def $(\"#{name.value}?\") : Bool\n      \
                 true\n    end\n  end\nend\nmodule Shop\nend\n";
    let second = "# Text.\nmodule Shop\n  # Text.\n  class A\n    state(\"draft\")\n  end\nend\n";
    check_remarks("made", &[first, second], "");
    let expected = "lib/a.dzg:1: Shop has no description\n";
    let bare = "module Shop\nend\n";
    check_remarks("bare_module", &[bare, bare], expected);
}

#[test]
fn methods_that_replace_others() {
    let source = "# Text.
mixin Shape
  # Its area.
  abstract def area : Int
  abstract def side : Int
end
# Text.
class Square
  include Shape
  def area : Int
    1
  end
  def side : Int
    1
  end
end
# Text.
class Small < Square
  def area : Int
    2
  end
end
";
    let expected = "lib/a.dzg:5: Shape.side has no description\n\
                    lib/a.dzg:13: Square.side has no description\n";
    check_remarks("replace", &[source], expected);
}

#[test]
fn links() {
    let source = "# Text.
class Account
  # Adds. [withdraw] [Account] [Account.sum] [LIMIT] [Shop::Cart] [Status.ok]
  # See [Account.depozit].
  def deposit
  end
  sum : Int = 0
end
LIMIT = 5
# See [Cart], [Shop::Cart.total], [Cart.total], [Account.deposit] and [Lost].
module Shop
  # [Cart.total] [Cart] [Hidden] [Cart.closed]
  class Cart
    # [Cart] [LIMIT]
    def total
    end
    private def closed
    end
  end
  # [Nowhere]
  internal class Hidden
  end
end
# Text.
enum Status
  ok
end
# [Ruby](https://www.ruby-lang.org), [x], [String], `items[LAST]`
#
#   items[LAST]
def last
end
";
    let expected = "lib/a.dzg:4: no Account.depozit\nlib/a.dzg:10: no Lost\n\
                    lib/a.dzg:12: no Hidden\nlib/a.dzg:12: no Cart.closed\n";
    check_remarks("links", &[source], expected);
}

#[test]
fn remarks_about_one_file() {
    let bare = "class Cart\nend\nputs 1\n";
    let files = [
        ("lib/a.dzg", "# See [Cart].\nclass A\nend\n"),
        ("lib/b.dzg", bare),
    ];
    let folder = save("one_file", &files);
    let clean = (Some(0), String::new(), String::new());
    assert_eq!(dzyga(&folder, &["check", "--docs", "lib/a.dzg"], ""), clean);
    let remark = "lib/b.dzg:1: Cart has no description\n".to_string();
    let found = (Some(1), remark, String::new());
    assert_eq!(dzyga(&folder, &["check", "--docs", "lib/b.dzg"], ""), found);
    // Without a project.
    let outside = common::save_project("docs_one_file", &[("a.dzg", bare.as_bytes())]);
    let remark = "a.dzg:1: Cart has no description\n".to_string();
    let found = (Some(1), remark, String::new());
    assert_eq!(dzyga(&outside, &["check", "--docs", "a.dzg"], ""), found);
}

#[test]
fn errors_come_before_remarks() {
    let folder = save("only_errors", &[("a.dzg", "class A\nend\nputs nope\n")]);
    let (code, out, errors) = dzyga(&folder, &["check", "--docs"], "");
    assert_eq!((code, &*out), (Some(1), ""));
    assert!(errors.starts_with("a.dzg:3:6: "), "{errors}");
    assert!(!errors.contains("description"), "{errors}");
}

const SINGLE: &str = "# Counts everything.\nsingle actor Metrics\n  n : Int = 0\n\n  def on_start\n    \
                      puts \"start\"\n  end\n\n  # Adds one.\n  def add : Int\n    self.n += 1\n  \
                      end\nend\n\nmain actor Ui\nend\n";

#[test]
fn single_actor() {
    let folder = save("single_actor", &[("lib/a.dzg", SINGLE)]);
    let metrics = "single actor Metrics\n\nCounts everything.\n\nn : Int\n\non_start\n\
                   add : Int\n  Adds one.\n\nFile:     lib/a.dzg:2\n";
    check_doc(&folder, "Metrics", metrics);
    check_doc(&folder, "Ui", "main actor Ui\n\nFile:     lib/a.dzg:15\n");
    // In a project it starts at the first call.
    let started = "=> 1\nstart\n=> 1\n=> 2\n";
    check_console(&folder, "1\nMetrics.add\nMetrics.add\n", started);
}

/// Timers and `on` are not methods that somebody can call.
#[test]
fn timers() {
    let text = "class Changed\nend\nactor A\n  every 1.minutes do\n  end\n  on Changed do\n  end\n  \
                def go\n  end\nend\n";
    let folder = save("docs_timers", &[("lib/a.dzg", text)]);
    check_doc(&folder, "A", "actor A\n\ngo\n\nFile:     lib/a.dzg:3\n");
}

#[test]
fn supervisor_in_a_project() {
    let root = format!("{SINGLE}\nsupervisor Root\n  child Metrics\nend\n");
    let folder = save("supervisor", &[("lib/a.dzg", &root)]);
    check_console(&folder, "1\nMetrics.add\n", "=> 1\nstart\n=> 1\n");
}

#[test]
fn shared_table() {
    let text = "# Visits by address.\nshared Hits : Table(String, Int)\n";
    let folder = save("shared_table", &[("hits.dzg", text)]);
    let (code, out, errors) = dzyga(&folder, &["doc", "Hits"], "");
    assert_eq!((code, &*errors), (Some(0), ""));
    assert!(out.contains("Hits : Table(String, Int)"), "{out}");
    assert!(out.contains("Visits by address."), "{out}");
}

/// Two modules with one name.
const TWO_HTTP: &str = "# The top one.
module Http
  # Gets it.
  def get : Int
    1
  end
end
# A shop.
module Shop
  # The near one.
  module Http
  end
  # Uses [::Http.get].
  def load
  end
end
";

#[test]
fn name_from_the_top() {
    let folder = save("top", &[("lib/a.dzg", TWO_HTTP)]);
    for name in ["Http.get", "Http"] {
        let (code, out, _) = dzyga(&folder, &["doc", name], "");
        assert_eq!(code, Some(0));
        check_doc(&folder, &format!("::{name}"), &out);
    }
    check_no_doc(&folder, "::Http.post", &["Http.post"]);
}

#[test]
fn link_from_the_top() {
    let folder = save("top_link", &[("lib/a.dzg", TWO_HTTP)]);
    let clean = (Some(0), String::new(), String::new());
    assert_eq!(dzyga(&folder, &["check", "--docs"], ""), clean);
    let wrong = TWO_HTTP.replace("[::Http.get]", "[::Http.post]");
    let folder = save("top_no_link", &[("lib/a.dzg", &wrong)]);
    let (code, out, _) = dzyga(&folder, &["check", "--docs"], "");
    assert_eq!((code, &*out), (Some(1), "lib/a.dzg:13: no ::Http.post\n"));
}

#[test]
fn error_from_the_top_in_an_example() {
    let source = "module Http\n  # ```\n  # Http.get # => raises ::Http::Timeout\n  # ```\n  \
                  def get raises Timeout\n    raise Timeout.new\n  end\n  error Timeout\n  end\nend\n";
    let folder = save("top_raises", &[("lib/a.dzg", source)]);
    let (code, out, errors) = dzyga(&folder, &["test"], "");
    assert_eq!(code, Some(0), "{out}{errors}");
}

#[test]
fn more_precise_result() {
    let text = "class Animal\n  # One more.\n  def copy : Animal\n    Animal.new\n  end\nend\nclass Dog < \
                Animal\n  # One more dog.\n  def copy : Dog\n    Dog.new\n  end\nend\n";
    let folder = save("more_precise", &[("pets.dzg", text)]);
    let animal = "Animal.copy : Animal\n\nOne more.\n\nFile:     pets.dzg:3\n";
    check_doc(&folder, "Animal.copy", animal);
    let dog = "Dog.copy : Dog\n\nOne more dog.\n\nFile:     pets.dzg:9\n";
    check_doc(&folder, "Dog.copy", dog);
}

#[test]
fn struct_of_one_value() {
    let source = "# A number of an order.\nstruct OrderId(Int)\n  invariant value > 0\n\n  \
                  # Where it is on the site.\n  def link : String\n    \"/orders/#{value}\"\n  \
                  end\nend\n";
    let folder = save("one_value", &[("Spinfile", ""), ("a.dzg", source)]);
    check_doc(
        &folder,
        "OrderId",
        "struct OrderId(Int)\n\nA number of an order.\n\nvalue : Int\n\nlink : String\n  \
         Where it is on the site.\n\nFile:     a.dzg:2\n",
    );
    check_doc(
        &folder,
        "OrderId.value",
        "OrderId.value : Int\n\nFile:     a.dzg:2\n",
    );
}

#[test]
fn second_names_of_types() {
    let source = "# How many of each.\ntype Rows = Hash(String, Int)\n# Two and two.\n\
                  type Pairs(T) = Array((T, T))\n# A shop.\nmodule Shop\n  type Prices = Array(Int)\n\
                  end\n# All of [Rows].\ndef total(rows : Rows) : Int\n  rows.size\nend\n";
    let folder = save("type_names", &[("a.dzg", source)]);
    check_doc(
        &folder,
        "Rows",
        "type Rows = Hash(String, Int)\n\nHow many of each.\n\nFile:     a.dzg:2\n",
    );
    check_doc(
        &folder,
        "Pairs",
        "type Pairs(T) = Array((T, T))\n\nTwo and two.\n\nFile:     a.dzg:4\n",
    );
    check_doc(
        &folder,
        "Shop::Prices",
        "type Shop::Prices = Array(Int)\n\nFile:     a.dzg:7\n",
    );
    let (code, out, _) = dzyga(&folder, &["doc", "--json"], "");
    assert_eq!(code, Some(0));
    let part = "{\"name\":\"Rows\",\"kind\":\"type\",\"in\":null,\"signature\":\"type Rows = Hash(String, Int)\"";
    assert!(out.contains(part), "{out}");
    let (code, out, _) = dzyga(&folder, &["check", "--docs"], "");
    assert_eq!(
        (code, &*out),
        (Some(1), "a.dzg:7: Shop::Prices has no description\n")
    );
    let (code, ..) = dzyga(&folder, &["doc", "--html", "-o", "site"], "");
    assert_eq!(code, Some(0));
    let page = std::fs::read_to_string(folder.join("site/index.html")).unwrap();
    assert!(page.contains("type Rows = Hash(String, Int)"), "{page}");
}
