//! Actors: messages, copies of data and actors that will not answer.

use dzyga_interp::{Sequences, TestEnv, run_test};
use dzyga_ir::lower_tests;
use dzyga_syntax::{Sources, parse};

mod common;

use common::{check, check_dynamic_panic, check_exit, execute};

const COUNTER: &str = "actor Counter
  count : Int = 0
  step : Int = 1
  def add(n : Int) : Int
    self.count += n
    count
  end
  def take(n : Int = step) : Int
    add(n)
  end
end
";

const BOX: &str = "class Item
  writable name : String = \"a\"
  writable tags : Array(Int) = []
  writable after : Item? = nil
end
actor Box
  items : Array(Int) = []
  def put(value : Array(Int))
    self.items = value
  end
  def items : Array(Int)
    items
  end
  def change(item : Item)
    item.name = \"b\"
    item.tags << 5
  end
  def both(a : Array(Int), b : Array(Int)) : Array(Int)
    a << 9
    b
  end
  def is_circle(item : Item) : Bool
    item.after == item
  end
  def find(names : Hash(Item, String), key : Item) : String?
    names[key]
  end
end
";

/// The program stops with a `panic` at this code, the text has these words.
#[track_caller]
fn check_stops(source: &str, output: &str, place: &str, words: &[&str]) {
    let (out, stop) = execute(source);
    let (code, message) = stop.unwrap_or_else(|| panic!("{source}\n{out}"));
    assert_eq!((out.as_str(), code), (output, place), "{source}\n{message}");
    let name = message.split(": ").next().unwrap();
    assert!(name.ends_with("Error") || name == "ActorDown", "{message}");
    for word in words {
        assert!(message.contains(word), "{message}");
    }
}

fn counter(code: &str) -> String {
    format!("{COUNTER}{code}\n")
}

fn in_box(code: &str) -> String {
    format!("{BOX}box = Box.spawn\n{code}\n")
}

// Declaration and `spawn`

#[test]
fn actor_in_a_module() {
    let source = "module Bank\n  actor Account\n    balance : Int = 5\n    def total : Int\n      \
                  balance\n    end\n  end\nend\nputs Bank::Account.spawn.total";
    check(source, "5\n");
}

#[test]
fn method_of_the_type_itself() {
    let source = "actor Account\n  balance : Int\n  def self.open(sum : Int) : Account\n    \
                  Account.spawn(balance: sum)\n  end\n  def total : Int\n    balance\n  end\nend\n\
                  puts Account.open(7).total";
    check(source, "7\n");
}

#[test]
fn values_of_fields() {
    let source = "actor Account\n  owner : String\n  balance : Int = 0\n  def text : String\n    \
                  \"#{owner} #{balance}\"\n  end\nend\nputs Account.spawn(owner: \"Anya\").text";
    check(source, "Anya 0\n");
}

#[test]
fn two_actors() {
    let code = "a = Counter.spawn\nb = Counter.spawn\na.add(1)\na.add(1)\nputs a.add(0)\n\
                puts b.add(0)";
    check(&counter(code), "2\n0\n");
}

#[test]
fn spawn_copies_arguments() {
    let code = "items = [1]\nother = Box.spawn(items: items)\nitems << 2\nputs other.items";
    check(&in_box(code), "[1]\n");
}

/// What two arguments share stays shared in the actor.
#[test]
fn spawn_copies_arguments_together() {
    let source = "actor A\n  a : Array(Int)\n  b : Array(Int)\n  def go\n    a << 2\n    puts b\n  \
                  end\nend\nx = [1]\nA.spawn(a: x, b: x).go\nputs x";
    check(source, "[1, 2]\n[1]\n");
}

// Calls

#[test]
fn answers() {
    let code = "a = Counter.spawn\nputs a.add(2)\nputs a.add(n: 3)";
    check(&counter(code), "2\n5\n");
}

#[test]
fn actor_calls_an_actor() {
    let code = "actor Boss\n  def go(worker : Counter) : Int\n    worker.add(5) + worker.add(1)\n  \
                end\nend\na = Counter.spawn\nputs Boss.spawn.go(a)\nputs a.add(0)";
    check(&counter(code), "11\n6\n");
}

#[test]
fn own_methods_are_ordinary_calls() {
    let source = "actor A\n  items : Array(Int) = [1]\n  def add(items : Array(Int)) : Array(Int)\n    \
                  items << 2\n    items\n  end\n  def go\n    me = self\n    add(items)\n    \
                  self.add(items)\n    me.add(items)\n    puts items\n  end\nend\nA.spawn.go";
    check(source, "[1, 2, 2, 2]\n");
}

#[test]
fn error_goes_to_the_one_who_called() {
    let source = "error Low\n  left : Int\nend\nactor A\n  sum : Int = 5\n  def take(n : Int) : Int \
                  raises Low\n    raise Low.new(left: sum) if n > sum\n    self.sum -= n\n  \
                  end\nend\na = A.spawn\nbegin\n  try a.take(9)\nrescue e : Low\n  puts e.left\n\
                  end\nputs try a.take(2)";
    check(source, "5\n3\n");
}

#[test]
fn default_value_of_a_parameter() {
    let code = "a = Counter.spawn(step: 4)\nputs a.take\nputs a.take(1)";
    check(&counter(code), "4\n5\n");
}

/// The default value calls another actor and has its own message.
#[test]
fn default_value_calls_another_actor() {
    let code = "actor A\n  other : Counter\n  def go(x : Int, n : Int = other.add(3)) : Int\n    \
                x + n\n  end\nend\nc = Counter.spawn\nputs A.spawn(other: c).go(10)\nputs c.add(0)";
    check(&counter(code), "13\n3\n");
}

#[test]
fn setter_and_operator() {
    let source = "actor Box\n  limit : Int = 0\n  def limit=(value : Int)\n    limit = value\n  \
                  end\n  def [](key : String) : Int\n    limit + key.size\n  end\nend\n\
                  box = Box.spawn\nbox.limit = 5\nputs box[\"a\"]";
    check(source, "6\n");
}

#[test]
fn many_calls() {
    let code = "a = Counter.spawn\nfor _ in 1..100_000\n  a.add(1)\nend\nputs a.add(0)";
    check(&counter(code), "100000\n");
}

// Closed fields

#[test]
fn fields_in_a_dynamic_file() {
    let read = counter("a = Counter.spawn\nputs a.count");
    check_dynamic_panic(&read, "a.count", &["`count`", "only methods"]);
    let write = counter("a = Counter.spawn\na.count = 5");
    check_dynamic_panic(&write, "a.count", &["`count`", "only methods"]);
}

#[test]
fn getter() {
    check(&in_box("puts box.items"), "[]\n");
}

// Data between actors

#[test]
fn array_in_an_argument() {
    let code = "list = [1]\nbox.put(list)\nlist << 2\nputs box.items";
    check(&in_box(code), "[1]\n");
}

#[test]
fn array_in_an_answer() {
    let code = "box.items << 2\nputs box.items";
    check(&in_box(code), "[]\n");
}

#[test]
fn object() {
    let code = "item = Item.new\nbox.change(item)\nputs item.name\nputs item.tags";
    check(&in_box(code), "a\n[]\n");
}

#[test]
fn error_with_data() {
    let source = "error Bad\n  items : Array(Int)\nend\nactor A\n  items : Array(Int) = [1]\n  \
                  def go raises Bad\n    raise Bad.new(items: items)\n  end\n  def show\n    \
                  puts items\n  end\nend\na = A.spawn\nbegin\n  try a.go\nrescue e : Bad\n  \
                  e.items << 2\n  puts e.items\nend\na.show";
    check(source, "[1, 2]\n[1]\n");
}

#[test]
fn one_array_twice() {
    let code = "list = [1]\nputs box.both(list, list)\nputs list";
    check(&in_box(code), "[1, 9]\n[1]\n");
}

#[test]
fn value_inside_itself() {
    let code = "item = Item.new\nitem.after = item\nputs box.is_circle(item)";
    check(&in_box(code), "true\n");
}

#[test]
fn keys_of_a_hash() {
    let code = "keys = [Item.new, Item.new, Item.new]\nnames = {keys[0] => \"x\", keys[1] => \"y\", \
                keys[2] => \"z\"}\nputs box.find(names, keys[1])\nputs box.find(names, Item.new) == nil";
    check(&in_box(code), "y\ntrue\n");
}

#[test]
fn other_kinds_of_data() {
    let source = "enum Shape\n  dot\n  line(points : Array(Int))\nend\nstruct Pair\n  items : \
                  Array(Int)\nend\nactor A\n  def go(shape : Shape, pair : Pair, both : (Int, \
                  Array(Int)), set : Set(Int)) : String\n    _, inside = both\n    inside << 2\n    pair.items << 3\n    \
                  \"#{shape} #{pair} #{both} #{set}\"\n  end\nend\nlist = [1]\n\
                  puts A.spawn.go(Shape.line(points: list), Pair.new(items: list), (0, list), Set[7])\n\
                  puts list";
    let expected = "line(points: [1, 2, 3]) Pair(items: [1, 2, 3]) (0, [1, 2, 3]) Set[7]\n[1]\n";
    check(source, expected);
}

#[test]
fn reference_to_an_actor() {
    let code = "actor Boss\n  def go(all : Array(Counter))\n    all[0].add(5)\n  end\nend\n\
                a = Counter.spawn\nBoss.spawn.go([a])\nputs a.add(0)";
    check(&counter(code), "5\n");
}

#[test]
fn lambda() {
    let source = "actor A\n  def one(f : Int -> Int) : Int\n    f.call(1)\n  end\n  def many(all : \
                  Array(Int -> Int))\n  end\nend\na = A.spawn\nf = ->(x : Int) { x + 1 }\n";
    let words = &["not supported yet", "lambda"];
    check_stops(&format!("{source}a.one(f)"), "", "a.one(f)", words);
    check_stops(&format!("{source}a.many([f])"), "", "a.many([f])", words);
}

#[test]
fn deep_data() {
    let code = "item = Item.new\nfor _ in 1..100_000\n  item = Item.new(after: item)\nend\n\
                puts box.is_circle(item)";
    check(&in_box(code), "false\n");
}

// Actors wait for each other

#[test]
fn circle() {
    let source = "actor A\n  def go(b : B)\n    b.back(self)\n  end\n  def ping\n  end\nend\nactor B\n  \
                  def back(a : A)\n    a.ping\n  end\nend\nA.spawn.go(B.spawn)";
    check_stops(source, "", "a.ping", &["ActorDown: ", "`A`", "waits"]);
}

#[test]
fn endless_chain() {
    let actors = "actor A\n  def go\n    A.spawn.go\n  end\nend\nA.spawn.go";
    let (_, actors) = execute(actors);
    let message = "ActorDown: A is down: recursion is too deep";
    assert_eq!(actors.unwrap().1, message);
}

// `panic` and `exit`

const DIVIDER: &str = "actor A
  def div(n : Int) : Int
    10 / n
  end
end
";

#[test]
fn panic_in_an_actor() {
    let source = format!("{DIVIDER}begin\n  A.spawn.div(0)\nfinally\n  puts \"finally\"\nend");
    check_stops(
        &source,
        "finally\n",
        "10 / n",
        &["ActorDown: A is down: division by zero"],
    );
}

#[test]
fn call_to_an_actor_that_is_down() {
    let source = format!("{DIVIDER}a = A.spawn\nbegin\n  a.div(0)\nfinally\n  a.div(1)\nend");
    check_stops(
        &source,
        "",
        "10 / n",
        &["ActorDown: A is down: division by zero"],
    );
}

#[test]
fn test_after_the_actor_is_down() {
    let source = format!(
        "{DIVIDER}describe \"a\" do\n  let a = A.spawn\n  after do\n    a.div(1)\n  end\n  \
         it \"b\" do\n    a.div(0)\n  end\nend"
    );
    let program = lower_tests(&parse(&source).unwrap()).checked().unwrap();
    let mut failures = Vec::new();
    let env = TestEnv {
        sequences: &mut Sequences::default(),
        sources: &Sources::one("a.dzg", &source),
        settings: &dzyga_interp::Settings::default(),
        out: &mut Vec::new(),
        errors: &mut std::io::sink(),
        failed: &mut |error| {
            failures.push(error.message);
            Ok(())
        },
    };
    run_test(&program, 0, env).unwrap();
    let [first, second] = &failures[..] else {
        panic!("{failures:?}");
    };
    assert!(first.contains("zero"), "{first}");
    assert!(second.contains("ActorDown: A is down: "), "{second}");
}

#[test]
fn exit_in_an_actor() {
    check_exit(
        "actor A\n  def go\n    puts 1\n    exit 3\n  end\nend\nA.spawn.go\nputs 2",
        "1\n",
        3,
    );
}

// An actor as a value

#[test]
fn text() {
    check(
        &counter("a = Counter.spawn\nputs a\nputs [a]"),
        "Counter\n[Counter]\n",
    );
    let source = "actor A\n  name : String\n  def to_s : String\n    \"<#{name}>\"\n  end\nend\n\
                  puts A.spawn(name: \"x\")";
    check(source, "<x>\n");
}

#[test]
fn equality() {
    let code = "a = Counter.spawn\nb = Counter.spawn\nc = a\nputs a == b\nputs a == c\n\
                puts({a => 1}[c])";
    check(&counter(code), "false\ntrue\n1\n");
}

#[test]
fn factory_is_not_supported_yet() {
    let source = "actor A\nend\nfactory A do\nend\ntest \"a\" do\nend";
    let errors = lower_tests(&parse(source).unwrap()).checked().unwrap_err();
    let [error] = &errors[..] else {
        panic!("{errors:?}");
    };
    assert_eq!(&source[error.span.start..error.span.end], "A");
    assert!(
        error.message.contains("not supported yet: `factory`"),
        "{error:?}"
    );
}

/// `send` and `<=>` are messages too.
#[test]
fn hidden_calls_are_messages() {
    let source = "# dynamic\nactor A\n  items : Array(Int) = []\n  def put(x : Array(Int))\n    \
                  self.items = x\n  end\n  def to_s : String\n    \"A#{items}\"\n  end\nend\n\
                  a = A.spawn\nlist = [1]\na.send(:put, list)\nlist << 2\nputs a";
    common::check_dynamic(source, "A[1]\n");
}

#[test]
fn lambda_in_an_answer() {
    let source = "actor A\n  def go : (Int -> Int)\n    ->(x : Int) { x + 1 }\n  end\nend\n\
                  A.spawn.go";
    let words = &["not supported yet", "lambda"];
    check_stops(source, "", "A.spawn.go", words);
}

#[test]
fn lambda_in_an_error() {
    let source = "error Bad\n  f : Int -> Int\nend\nactor A\n  def go raises Bad\n    \
                  raise Bad.new(f: ->(x : Int) { x + 1 })\n  end\nend\nbegin\n  try A.spawn.go\n\
                  rescue e : Bad\n  puts 1\nend";
    let words = &["not supported yet", "lambda"];
    let place = "raise Bad.new(f: ->(x : Int) { x + 1 })";
    check_stops(source, "", place, words);
}

/// A struct with the actor gives a reference to it, and a call through it is a message too.
#[test]
fn actor_in_a_field() {
    let code = "struct Pair\n  box : Box\nend\nlist = [1]\npair = Pair.new(box: box)\n\
                pair.box.put(list)\n[pair][0].box.put(list)\nlist << 2\nputs box.items";
    check(&in_box(code), "[1]\n");
}
