//! `dzyga test` calls functions with contracts with random arguments.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn folder(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("contract_tests_{name}"));
    let _ = fs::remove_dir_all(&folder);
    for (file, text) in files {
        let path = folder.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    folder
}

fn dzyga(folder: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (out.status.code(), text(out.stdout), text(out.stderr))
}

/// The exit code and the report of `dzyga test a.dzg`.
#[track_caller]
fn report(name: &str, source: &str) -> (i32, String) {
    let folder = folder(name, &[("a.dzg", source)]);
    let (code, stdout, stderr) = dzyga(&folder, &["test", "a.dzg"]);
    assert_eq!(stderr, "");
    (code.unwrap(), stdout)
}

#[track_caller]
fn check(name: &str, source: &str, code: i32, expected: &str) {
    assert_eq!(report(name, source), (code, expected.to_string()));
}

/// The lines of the report before the section about failures.
fn lines(report: &str) -> Vec<&str> {
    report.split("\n\n").next().unwrap().lines().collect()
}

/// What stands after `broken by:`.
fn calls(report: &str) -> Vec<&str> {
    let lines = report.lines();
    lines
        .filter_map(|line| line.strip_prefix("broken by: "))
        .collect()
}

/// All these functions are broken by these calls.
#[track_caller]
fn check_calls(name: &str, source: &str, expected: &[&str]) {
    let (code, report) = report(name, source);
    assert_eq!(calls(&report), expected, "{report}");
    assert_eq!(code, 1);
}

const CUT: &str = "\
def cut(n : Int) : Int
  ensures result == n

  n > 41 ? 0 : n
end
";

#[test]
fn right_function() {
    let source = "\
def half(n : Int) : Int
  requires n >= 0
  ensures result * 2 <= n

  n / 2
end
";
    let expected = "✓ contract half\n\nTests: 1, all passed\n";
    check("right", source, 0, expected);
}

#[test]
fn broken_function() {
    let source = "\
def half(n : Int) : Int
  requires n >= 0
  ensures result * 2 <= n

  n - 1
end
";
    let (code, report) = report("broken", source);
    assert_eq!(code, 1);
    assert_eq!(lines(&report), ["✗ contract half"]);
    let failure = "\nFailed:\n\n1. contract half (a.dzg:1)\nbroken by: half(3)\na.dzg:3:3: ";
    assert!(report.contains(failure), "{report}");
    let line = "\n  ensures result * 2 <= n\n  ^^^^^^^^^^^^^^^^^^^^^^^\n";
    assert!(report.contains(line), "{report}");
    assert!(report.ends_with("\nTests: 1, failed: 1\n"), "{report}");
}

#[test]
fn methods_of_every_kind() {
    let source = "\
struct Point
  x : Int

  def right(by : Int) : Int
    ensures result == x + by

    x + by
  end

  def move(by : Int) : Int
    ensures x == old(x) + by

    x += by
    x
  end
end

class Account
  balance : Int

  def self.new(sum : Int) : Account
    ensures result.balance == sum

    super(balance: sum)
  end

  def self.open : Account
    ensures result.balance == 0

    Account.new(0)
  end
end

module Shop
  def tax(sum : Int) : Int
    ensures result == sum

    sum
  end
end

extend Int
  def double : Int
    requires self < 1000 && self > -1000
    ensures result == self + self

    self * 2
  end
end
";
    let expected = "\
✓ contract Point.right
✓ contract Point.move
✓ contract Account.new
✓ contract Account.open
✓ contract Shop.tax
✓ contract Int.double

Tests: 6, all passed
";
    check("methods", source, 0, expected);
}

const ACCOUNT: &str = "\
class Account
  balance : Int
  invariant balance >= 0

  def spend(sum : Int)
    balance -= sum
  end
end
";

#[test]
fn invariant() {
    let (code, report) = report("invariant", ACCOUNT);
    assert_eq!(code, 1);
    assert_eq!(lines(&report), ["✗ contract Account.spend"]);
    assert!(report.contains("`invariant balance >= 0`"), "{report}");
    assert_eq!(calls(&report), ["Account.new(balance: 0).spend(1)"]);
}

#[test]
fn method_of_a_parent() {
    let source = "\
class Cart
  items : Array(Int) = []
  invariant items.size >= 0

  def add(price : Int)
    items << price
  end
end

class A < Cart
end

class B < Cart
  invariant items.size < 1000
end
";
    let expected = "✓ contract Cart.add\n✓ contract B.add\n\nTests: 2, all passed\n";
    check("parent", source, 0, expected);
}

#[test]
fn functions_without_a_check() {
    let source = "\
def positive(n : Int) : Int
  requires n > 0

  n
end

class Box
  size : Int

  def grow : Int
    twice
  end

  private def twice : Int
    ensures result == 0

    size * 2
  end
end
";
    check("no_check", source, 0, "No tests\n");

    let source = "\
mixin Zero
  def zero(n : Int) : Int
    ensures result == 0

    0
  end
end

describe \"a\" do
  include Zero

  it \"b\" do
    assert zero(5) == 0
  end
end
";
    let expected = "a\n  ✓ b\n\nTests: 1, all passed\n";
    check("function_of_a_group", source, 0, expected);
}

#[test]
fn simplest_arguments() {
    let source = format!(
        "{CUT}
def pair(items : Array(Int)) : Bool
  ensures result

  items.size < 2
end

def no_b(text : String) : Bool
  ensures result

  !text.include?(\"b\")
end
"
    );
    let expected = ["cut(42)", "pair([0, 0])", "no_b(\"b\")"];
    check_calls("simplest", &source, &expected);
}

#[test]
fn simplest_object() {
    let source = "\
class Cart
  items : Array(Int) = []
  limit : Int = 3
  invariant items.size <= limit

  def add(price : Int)
    items << price
  end
end
";
    check_calls("object", source, &["Cart.new(limit: 0).add(0)"]);
}

#[test]
fn other_tests_run_too() {
    let source =
        format!("test \"one\" do\n  puts 1\nend\n\n{CUT}\ntest \"two\" do\n  puts 2\nend\n");
    let (code, report) = report("others", &source);
    assert_eq!(code, 1);
    let expected = ["✓ one", "  | 1", "✗ contract cut", "✓ two", "  | 2"];
    assert_eq!(lines(&report), expected);
    assert!(report.contains("1. contract cut (a.dzg:5)\n"), "{report}");
    assert!(report.ends_with("\nTests: 3, failed: 1\n"), "{report}");
}

/// Nothing simpler that is close to these arguments breaks the contract, so the report depends on
/// the first ones.
const EXACT: &str = "\
def mix(a : Int, b : Int) : Int
  ensures (a * 7 + b * 10) % 23 != 5

  a
end
";

#[test]
fn same_arguments() {
    let folder = folder("same", &[("a.dzg", EXACT)]);
    for args in [&["test", "a.dzg"][..], &["test", "--seed", "7", "a.dzg"]] {
        let first = dzyga(&folder, args);
        assert_eq!(first.0, Some(1), "{first:?}");
        assert_eq!(first, dzyga(&folder, args));
    }
}

#[test]
fn other_function_changes_nothing() {
    let (_, alone) = report("alone", EXACT);
    let (_, both) = report("both", &format!("{EXACT}\n{CUT}"));
    assert_eq!(calls(&alone)[0], calls(&both)[0]);
}

#[test]
fn seed_changes_arguments() {
    let folder = folder("seeds", &[("a.dzg", EXACT)]);
    let mut found: Vec<String> = Vec::new();
    for seed in ["1", "2", "3", "4", "5"] {
        let (_, report, _) = dzyga(&folder, &["test", "--seed", seed, "a.dzg"]);
        found.extend(calls(&report).iter().map(|call| call.to_string()));
    }
    found.sort();
    found.dedup();
    assert!(found.len() > 1, "{found:?}");
}

#[test]
fn wrong_seed() {
    let folder = folder("wrong_seed", &[("a.dzg", CUT)]);
    let need = "`--seed` needs a whole number from 0";
    for (args, problem) in [
        (&["test", "--seed"][..], need),
        (&["test", "--seed", "abc"], need),
        (&["test", "--seed", "-1"], need),
        (
            &["test", "--seed", "1", "--seed", "2"],
            "`--seed` is given twice",
        ),
        (
            &["test", "a.dzg", "--seed", "1"],
            "`--seed` goes before the file name",
        ),
    ] {
        let (code, stdout, stderr) = dzyga(&folder, args);
        assert_eq!((code, &*stdout), (Some(2), ""), "{args:?}");
        assert!(stderr.contains(problem), "{stderr}");
    }
}

#[test]
fn choice_of_arguments() {
    let source = "\
def same(n : Int) : Int
  requires n > 0
  ensures result > 0

  n
end

def share(a : Int, b : Int) : Int
  ensures result * b <= a || b < 0

  a / b
end

def rare(a : Int, b : Int) : Int
  requires a * a == b + 7919
  ensures result == 1

  1
end

def later(n : Int) : Int
  ensures result == n

  panic \"todo\"
end
";
    let (code, report) = report("choice", source);
    assert_eq!(code, 0, "{report}");
    let expected = "\
✓ contract same
✓ contract share
- contract rare: not checked, almost no arguments fit the contracts
- contract later: not checked, almost every call ends with an error

Tests: 2, all passed
";
    assert_eq!(report, expected);
}

/// Random arguments are always different arrays, and the same array inside a function is an error in
/// the code like any other.
#[test]
fn borrowed_arguments() {
    let source = "\
def copy(from : borrow Array(Int), to : borrow mut Array(Int)) : Int
  ensures result >= from.size

  from.each { |n| to << n }
  to.size
end

def twice(n : Int) : Int
  ensures result == n

  a = [n]
  b = a
  copy(a, b)
end
";
    let (code, report) = report("borrowed", source);
    assert_eq!(code, 0, "{report}");
    let expected = [
        "✓ contract copy",
        "- contract twice: not checked, almost every call ends with an error",
    ];
    assert_eq!(lines(&report), expected);
}

/// `rescue` does not hide a wrong method, but a wrong call can be caught.
#[test]
fn caught_errors() {
    let source = "\
def half(n : Int) : Int
  requires n >= 0
  ensures result * 2 == n

  n / 2
end

def quiet(n : Int) : Int
  ensures result >= 0

  half(n)
rescue RequiresError
  0
end

def hidden(n : Int) : Int
  ensures result >= 0

  half(n)
rescue e : Error
  0
end

def share(a : Int, b : Int) : Int
  ensures result == a / b

  a / b
rescue ZeroDivisionError
  panic \"b is zero\"
end

def stop(n : Int) : Int
  ensures result == n

  begin
    half(-1)
  rescue RequiresError
    1 / 0
  end
end
";
    let (code, report) = report("caught", source);
    assert_eq!(code, 1);
    let expected = [
        "✗ contract half",
        "✗ contract quiet",
        "✗ contract hidden",
        "✓ contract share",
        "- contract stop: not checked, almost every call ends with an error",
    ];
    assert_eq!(lines(&report), expected, "{report}");
    assert_eq!(calls(&report), ["half(1)", "quiet(1)", "hidden(1)"]);
    let text = "a.dzg:3:3: EnsuresError: contract of `half` is broken: `ensures result * 2 == n`";
    assert_eq!(report.matches(text).count(), 3, "{report}");
}

#[test]
fn caught_requires_is_not_a_failure() {
    let source = "\
class Box
  size : Int
  invariant size > 0
end

def positive(n : Int) : Int
  requires n > 0
  n
end

def quiet(n : Int) : Int
  ensures result >= 0

  positive(n)
rescue e : Error
  0
end

def make(n : Int) : Int
  ensures result > 0

  Box.new(size: n).size
rescue InvariantError
  1
end
";
    let (code, report) = report("caught_requires", source);
    assert_eq!(code, 0, "{report}");
    assert_eq!(lines(&report), ["✓ contract quiet", "✓ contract make"]);
}

#[test]
fn value_from_a_condition() {
    let source = "\
def pay(kind : String) : Int
  requires kind == \"card\"
  ensures result == 2

  1
end
";
    check_calls("condition", source, &["pay(\"card\")"]);
}

#[test]
fn error_from_raises() {
    let source = "\
error NoMoney
end

class Account
  balance : Int = 0
  invariant balance >= 0

  def spend(sum : Int) : Int raises NoMoney
    ensures result == 100

    balance -= sum
    raise NoMoney.new
  end
end
";
    let (code, report) = report("raises", source);
    assert_eq!(code, 1);
    assert_eq!(calls(&report), ["Account.new.spend(1)"]);
    assert!(report.contains("`invariant balance >= 0`"), "{report}");
}

#[test]
fn all_types() {
    let source = "\
enum Status
  open
  paid(sum : Int)
end

struct Order
  id : Int
  status : Status = :open
end

class User
  name : String
  age : Int = 0
end

class Page
  id : Int

  def self.new(id : Int, extra : Int) : Page
    super(id: id + extra)
  end
end

class Book < Page
  title : String
end

mixin Named
  abstract def name : String
end

class Dog
  include Named
  name : String
end

def f1(a : Int, b : Float, c : Bool, d : String, e : Symbol, f : Range) : Bool
  ensures result

  b - b == 0.0
end

def f2(a : Int?, b : Array(String), c : Hash(String, Int), d : Set(Int), e : (Int, String)) : Bool
  ensures result

  true
end

def f3(a : Status, b : Order, c : User, d : Page, e : Book, f : Named) : Bool
  ensures result

  f.name.size >= 0
end
";
    let (code, report) = report("types", source);
    assert_eq!(code, 0, "{report}");
    assert_eq!(
        lines(&report),
        ["✓ contract f1", "✓ contract f2", "✓ contract f3"]
    );
}

#[test]
fn arguments_as_code() {
    let source = "\
class Page
  id : Int

  def self.new(id : Int, extra : Int) : Page
    super(id: id + extra)
  end
end

class Book < Page
  title : String

  def [](line : Int) : Bool
    ensures result

    title.size != 1
  end
end

extend Int
  def even : Bool
    ensures result

    self != -1
  end
end

def f1(a : Set(Int), b : Hash(Int, Bool)) : Bool
  ensures result

  a.size == 0 || b.size == 0
end

def f2(*parts : Int, name : (Int, String)) : Bool
  ensures result

  parts.size < 2
end
";
    let expected = [
        "Book.new(0, 0, title: \"a\")[0]",
        "(-1).even",
        "f1(Set[0], {0 => false})",
        "f2(0, 0, name: (0, \"\"))",
    ];
    check_calls("code", source, &expected);
}

#[test]
fn types_inside_types() {
    let source = "\
enum Status
  open
  paid(sum : Int)
end

struct Order
  id : Int
  status : Status?
end

def count(orders : Array(Order)) : Int
  ensures result == 0

  found = orders.select do |order| order.status == :open end
  found.size
end
";
    let expected = ["count([Order.new(id: 0, status: :open)])"];
    check_calls("nested", source, &expected);
}

#[test]
fn type_inside_itself() {
    let source = "\
class Node
  value : Int
  next_node : Node? = nil
end

enum Tree
  leaf
  fork(left : Tree, right : Tree)
end

def first(node : Node, tree : Tree) : Int
  ensures result == node.value

  node.value
end
";
    let expected = "✓ contract first\n\nTests: 1, all passed\n";
    check("recursive", source, 0, expected);
}

#[test]
fn generics() {
    let source = "\
def second(items : Array(T)) : T? forall T
  ensures items.size > 1 || result == nil

  items.size > 1 ? items[1] : nil
end

class Stack(T)
  items : Array(T) = []

  def push(item : T) : Int
    ensures result < 2

    items << item
    items.size
  end

  def self.load(items : Array(T)) : Stack(T)
    ensures result.items.size == items.size

    Stack(T).new(items: items)
  end
end
";
    let (code, report) = report("generics", source);
    assert_eq!(code, 1);
    let expected = [
        "✓ contract second",
        "✗ contract Stack.push",
        "✓ contract Stack.load",
    ];
    assert_eq!(lines(&report), expected);
    assert_eq!(calls(&report), ["Stack(Int).new(items: [0]).push(0)"]);
}

#[test]
fn functions_that_are_not_checked() {
    let source = "\
actor Counter
  count : Int = 0

  def add : Int
    ensures result > 0

    count += 1
  end
end

def ask(n : Int) : Int
  ensures result > 0

  Counter.spawn.add
end

def apply(f : Int -> Int) : Int
  ensures result == 1

  f.call(1)
end

def notify(n : Int)
  puts n
end

def save(n : Int) : Int
  ensures result == n

  notify(n)
  n
end

def note(n : Int) : Int
  ensures result == n

  Log.info(\"n\", n: n)
  n
end

def read(n : Int) : Int raises InputError
  ensures result == n

  gets
  n
end

def leave(n : Int) : Int
  ensures result == n

  exit 3
end

def twice(n : Int, &block : Int -> Int) : Int raises Error
  ensures result == n

  block.call(n)
end
";
    let (code, report) = report("not_checked", source);
    let expected = "\
- contract Counter.add: not checked, it is a method of an actor
- contract ask: not checked, it uses an actor
- contract apply: not checked, there is no way to make a value of type `Int -> Int`
- contract save: not checked, it prints
- contract note: not checked, it writes to the log
- contract read: not checked, it reads input
- contract leave: not checked, it ends the program
- contract twice: not checked, it takes a block

No tests
";
    assert_eq!((code, &*report), (0, expected));
}

#[test]
fn only_invariant() {
    let source = "\
class Box
  size : Int = 0
  invariant size >= 0

  def show
    puts size
  end

  def fail
    panic \"todo\"
  end
end
";
    check("only_invariant", source, 0, "No tests\n");
}

#[test]
fn dbg_is_hidden() {
    let source = "\
def same(n : Int) : Int
  ensures result == n

  dbg(n)
end
";
    let expected = "✓ contract same\n\nTests: 1, all passed\n";
    check("dbg", source, 0, expected);
}

#[test]
fn every_run_starts_from_scratch() {
    let source = "\
test_setup do
  before do
    puts \"before\"
  end
  before_worker do
    puts \"worker\"
  end
end

SEEN : Array(Int) = []
shared Prices : Table(String, Int)

def see(n : Int) : Int
  ensures SEEN.size == 1

  SEEN << n
  n
end

def price(n : Int) : Int
  ensures Prices.size == 1

  Prices[n.to_s] = n
  n
end
";
    let expected = "✓ contract see\n✓ contract price\n\nTests: 2, all passed\n";
    check("scratch", source, 0, expected);
}

#[test]
fn endless_loops() {
    let source = "\
def forever(n : Int) : Int
  ensures result == 1

  loop { }
  1
end

def partly(n : Int) : Int
  ensures result < 0

  loop { } if n < 0
  n
end
";
    let started = Instant::now();
    let (code, report) = report("loops", source);
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(code, 1);
    let expected = [
        "- contract forever: not checked, it runs too long",
        "✗ contract partly",
    ];
    assert_eq!(lines(&report), expected);
    assert_eq!(calls(&report), ["partly(0)"]);

    let forever = source.split("\n\ndef partly").next().unwrap();
    let expected = "- contract forever: not checked, it runs too long\n\nNo tests\n";
    check("only_loop", forever, 0, expected);
}

#[test]
fn endless_recursion() {
    let source = "\
def deep(n : Int) : Int
  ensures result == 0

  deep(n + 1)
end
";
    let expected = "- contract deep: not checked, it runs too long\n\nNo tests\n";
    check("recursion", source, 0, expected);
}

#[test]
fn contracts_of_other_functions() {
    let source = "\
def outer(n : Int) : Int
  ensures result == n

  inner(n)
end

def inner(n : Int) : Int
  requires n > 5

  n
end
";
    let expected = "✓ contract outer\n\nTests: 1, all passed\n";
    check("other_contracts", source, 0, expected);
}

#[test]
fn heavy_constants() {
    let source = "\
SQUARES = (1..200_000).to_a.map do |n| n * n end

def first(n : Int) : Int
  ensures result == n

  n
end
";
    let expected = "\
- contract first: not checked, the constants of the program take too long

No tests
";
    check("constants", source, 0, expected);
}

#[test]
fn rest_of_a_method() {
    let source = "\
struct Team
  size : Int = 0

  def add(*names : String) : Int
    ensures result < 2

    names.size
  end
end
";
    check_calls("rest", source, &["Team.new.add(\"\", \"\")"]);
}

#[test]
fn tags() {
    let source = format!("{CUT}\ntest \"base\", tags: [:db] do\n  assert true\nend\n");
    let folder = folder("tags", &[("a.dzg", &source)]);
    let (code, report, _) = dzyga(&folder, &["test", "--tag", "db", "a.dzg"]);
    assert_eq!(
        (code, &*report),
        (Some(0), "✓ base\n\nTests: 1, all passed\n")
    );
    let (code, report, _) = dzyga(&folder, &["test", "--skip", "db", "a.dzg"]);
    assert_eq!(code, Some(1));
    assert_eq!(lines(&report), ["✗ contract cut"]);
}

#[test]
fn project() {
    let half = "def half(n : Int) : Int\n  ensures result <= n || n < 0\n\n  n / 2\nend\n";
    let files = [
        ("Spinfile", ""),
        ("lib/a.dzg", half),
        (
            "tests/a.dzg",
            "test \"half\" do\n  assert half(4) == 2\nend\n",
        ),
    ];
    let folder = folder("project", &files);
    let (code, report, stderr) = dzyga(&folder, &["test"]);
    let expected = "\
lib/a.dzg
  ✓ contract half
tests/a.dzg
  ✓ half

Tests: 2, all passed
";
    assert_eq!((code, &*report, &*stderr), (Some(0), expected, ""));
    let (code, report, _) = dzyga(&folder, &["test", "tests/a.dzg"]);
    assert_eq!(
        (code, &*report),
        (Some(0), "✓ half\n\nTests: 1, all passed\n")
    );
}

#[test]
fn other_commands_check_nothing() {
    let folder = folder("commands", &[("a.dzg", CUT)]);
    for args in [
        &["run", "a.dzg"][..],
        &["check", "a.dzg"],
        &["build", "-o", "a", "a.dzg"],
    ] {
        let (code, stdout, stderr) = dzyga(&folder, args);
        assert_eq!(code, Some(0), "{stderr}");
        assert!(!format!("{stdout}{stderr}").contains("contract"));
    }
}

#[test]
fn struct_of_one_value() {
    let source = "struct Size(Int)\n  invariant value > 0\nend\n\
                  def half(size : Size) : Int\n  ensures result > 0\n  size.value / 2\nend\n\
                  def same(size : Size) : Int\n  ensures result > 0\n  size.value\nend\n";
    // `invariant` allows only these: without it the call would be with 0.
    let (code, report) = report("one_value", source);
    assert_eq!(code, 1, "{report}");
    assert_eq!(calls(&report), ["half(Size.new(1))"]);
    assert_eq!(lines(&report), ["✗ contract half", "✓ contract same"]);
}
