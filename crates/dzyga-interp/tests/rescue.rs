//! Scenarios of the `rescue` spec: `raise`, `try`, `begin` and `rescue`. `finally` is in
//! `finally.rs`.

mod common;

use common::{check, check_dynamic, check_panic, execute, launch};

/// `find` and `title` are the same as in `examples/errors.dzg`.
const START: &str = "error NotFound
  id : Int
  message : String = \"no user #{id}\"
end
error Invalid
  field : String
end
def find(id : Int) : String raises NotFound
  raise NotFound.new(id: id) if id > 2
  \"user#{id}\"
end
def title(id : Int) : String raises NotFound
  name = try find(id)
  \"Name: #{name}\"
end
";

#[track_caller]
fn shows(code: &str, expected: &str) {
    check(&format!("{START}{code}"), expected);
}

#[track_caller]
fn panics(code: &str, place: &str, message: &str) {
    check_panic(&format!("{START}{code}"), place, message);
}

/// Nobody caught the error: the output before it, the place of `raise` and the text.
#[track_caller]
fn uncaught(code: &str, expected: &str, place: &str, text: &str) {
    let source = format!("{START}{code}");
    let (out, stop) = execute(&source);
    assert_eq!(out, expected);
    assert_eq!(stop, Some((place, text.to_string())));
}

/// `code` raises `NotFound`, and the `rescue` around catches it.
#[track_caller]
fn caught(before: &str, code: &str) {
    let source = format!(
        "{before}\nbegin\n  {code}\n  puts \"next\"\nrescue e : NotFound\n  puts e.id\nend"
    );
    shows(&source, "7\n");
}

// `raise`

#[test]
fn raise_goes_through_functions() {
    caught("", "try title(7)");
}

#[test]
fn rest_of_the_code_does_not_run() {
    shows(
        "x = 1\nbegin\n  x = try find(8)\n  puts \"next\"\nrescue NotFound\nend\nputs x",
        "1\n",
    );
    shows(
        "x = 1\nbegin\n  x += (try find(8)).size\nrescue NotFound\nend\nputs x",
        "1\n",
    );
}

#[test]
fn raise_goes_through_blocks_and_lambdas() {
    shows(
        "f = ->(id : Int) do
  puts id
  try find(id)
end
begin
  try [1, 7, 2].map { |id| try f.call(id) }
rescue e : NotFound
  puts \"no #{e.id}\"
end",
        "1\n7\nno 7\n",
    );
    // The block is called by our own function, and the error goes through it.
    caught(
        "def each_id(&block : Int -> nil)\n  try block.call(7)\n  puts \"rest\"\nend",
        "try each_id { |id| try find(id) }",
    );
    // The built-in `loop` and a lambda after `&`.
    caught("", "try loop { try find(7) }");
    caught("f = ->(id : Int) { try find(id) }", "[7].each(&f)");
}

#[test]
fn raise_in_methods_and_modules() {
    let raise = "raise NotFound.new(id: 7)";
    caught(
        &format!("class User\n  def load\n    {raise}\n  end\nend"),
        "try User.new.load",
    );
    caught(
        &format!("class User\n  def self.load\n    {raise}\n  end\nend"),
        "try User.load",
    );
    caught(
        &format!("module Shop\n  def load\n    {raise}\n  end\nend"),
        "try Shop.load",
    );
}

/// Code that the language itself runs.
#[test]
fn raise_goes_through_the_language() {
    let class = |method: &str| {
        format!(
            "class User\n  age : Int = 1\n  {method}\n    raise NotFound.new(id: 7)\n  end\nend\na = User.new\nb = User.new"
        )
    };
    let to_s = class("def to_s : String");
    for code in ["puts a", "puts \"#{a}\"", "puts [a, a]", "a.to_s"] {
        caught(&to_s, code);
    }
    let equal = class("def hash : Int\n    1\n  end\n  def ==(other : User) : Bool");
    for code in [
        "a == b",
        "a != b",
        "[a] == [b]",
        "[a].include?(b)",
        "{1 => a} == {1 => b}",
    ] {
        caught(&equal, code);
    }
    let order = class("def <=>(other : User) : Int");
    for code in ["a < b", "a <=> b"] {
        caught(&order, code);
    }
    let hash = class("def hash : Int");
    for code in ["a.hash", "(a, 1).hash", "Set[a]", "{a => 1}"] {
        caught(&hash, code);
    }
    // `new` calls the setter before `begin` starts, so not every number gives an error.
    let setter = class("def age=(value : Int)");
    let setter = setter.replace("(id: 7)", "(id: 7) if value == 5\n    age = value");
    caught(&setter, "a.age = 5");
    caught(&class("def age : Int"), "puts a.age");
    caught(&class("def [](i : Int) : Int"), "puts a[0]");
    caught(&class("def +(other : User) : User"), "a + b");
    caught(&class("def size(n : Int = find(7).size) : Int"), "a.size");
}

#[test]
fn raise_in_default_values() {
    caught("class User\n  name : String = find(7)\nend", "User.new");
    caught("struct User\n  name : String = find(7)\nend", "User.new");
    caught("error Bad\n  name : String = find(7)\nend", "Bad.new");
    caught("def show(name : String = find(7))\nend", "try show");
    // The setter works both inside `new` and inside `with`.
    let setter = "struct Point
  x : Int
  def x=(value : Int)
    raise NotFound.new(id: 7) if value > 5
    x = value
  end
end
p = Point.new(x: 1)";
    caught(setter, "Point.new(x: 6)");
    caught(setter, "p.with(x: 6)");
}

// What can be raised

#[test]
fn raise_needs_an_error() {
    let message = "TypeError: expected an error after `raise`, found `Int`";
    panics("x = 5\nraise x", "raise x", message);
    shows(
        "x = 5\nbegin\n  raise x\nrescue Error\n  puts 1\nend",
        "1\n",
    );
}

// `try`

#[test]
fn try_changes_nothing() {
    shows("puts try title(1)", "Name: user1\n");
    shows(
        "def two : Int raises NotFound\n  2\nend\nputs 1 + (try two)",
        "3\n",
    );
    let add = "def add(a : Int, b : Int) : Int\n  a + b\nend\n";
    shows(&format!("{add}puts try add(1, 2)"), "3\n");
    shows(&format!("{add}x = try add(1, 2)\nputs x"), "3\n");
    shows("puts try 5", "5\n");
    // The struct stays in its place.
    shows(
        "struct Point\n  x : Int\nend\np = Point.new(x: 1)\n(try p).x = 5\nputs p.x",
        "5\n",
    );
}

/// Where there is no call with a name: `a += b`, `a[0] += 1`, `a.n += 1` and a getter in a pattern.
#[test]
fn error_without_a_named_call() {
    let source = r#"error Bad
end
struct Vec
  x : Int = 0
  def +(o : Vec) : Vec raises Bad
    raise Bad if o.x > 5
    Vec.new(x: x + o.x)
  end
  def [](i : Int) : Int raises Bad
    raise Bad if i > 0
    x
  end
  def []=(i : Int, v : Int)
    self.x = v
  end
end
class Box
  writable n : Int = 0
  bad : Bool = false
  def n : Int raises Bad
    raise Bad if bad
    1
  end
end
struct P
  k : Int = 0
  def k : Int raises Bad
    raise Bad
  end
end
a = Vec.new(x: 1)
a += Vec.new(x: 2)
begin
  a += Vec.new(x: 9)
rescue Bad
  puts "plus", a.x
end
a[0] += 4
puts a.x
begin
  a[1] += 4
rescue e : Bad
  puts "index", a.x, e.message
end
b = Box.new(bad: true)
begin
  b.n += 1
rescue Bad
  puts "getter"
end
begin
  case P.new
    in P(k: 0) then puts 1
    in _ then puts 2
  end
rescue Bad
  puts "pattern"
end
"#;
    let expected = "plus\n3\n7\nindex\n7\nBad\ngetter\npattern\n";
    check(source, expected);
    check_dynamic(source, expected);
}

// The value of `begin`

#[test]
fn value_of_begin() {
    let begin = |id: i32| {
        format!("x = begin\n  try find({id})\nrescue NotFound\n  \"nobody\"\nend\nputs x")
    };
    shows(&begin(1), "user1\n");
    shows(&begin(8), "nobody\n");
    shows(
        "x = begin\n  try find(8)\nrescue NotFound\nend\nputs [x]",
        "[nil]\n",
    );
    shows("x = begin\nrescue NotFound\n  1\nend\nputs [x]", "[nil]\n");
    shows("x = begin\n  a = 2\n  a * 3\nend\nputs x", "6\n");
}

#[test]
fn begin_changes_outer_variables() {
    let source = |start: &str| {
        format!(
            "{start}begin\n  count += 1\n  try find(8)\nrescue NotFound\n  count += 1\nend\nputs count"
        )
    };
    shows(&source("count = 0\n"), "2\n");
    // The same when the variable is in a cell.
    shows(&source("count = 0\nf = ->() { count }\n"), "2\n");
    shows(
        "count = 0\n[1, 8].each do |id|\n  try find(id)\n  count += 1\nrescue NotFound\n  count += 10\nend\nputs count",
        "11\n",
    );
}

#[test]
fn leaving_begin() {
    shows(
        "def f(id : Int) : String
  begin
    return try find(id)
  rescue NotFound
    return \"nobody\"
  end
  \"rest\"
end
puts f(1)
puts f(8)",
        "user1\nnobody\n",
    );
    shows(
        "for id in [1, 7, 2, 8]
  begin
    next if id == 2
    puts try find(id)
  rescue NotFound
    break if id == 8
    puts \"no\"
  end
end
puts \"end\"",
        "user1\nno\nend\n",
    );
    // `break` and `return` from a block go past `rescue`.
    shows(
        "def f(&block : Int -> nil)
  try block.call(1)
rescue Error
  puts \"caught\"
end
def g : Int
  f { |n| return 5 }
  0
end
x = f { |n| break 7 }
puts x
puts g",
        "7\n5\n",
    );
}

// Choosing a `rescue`

const REPORT: &str = "def rename(id : Int, name : String) : String raises NotFound, Invalid
  raise Invalid.new(field: \"name\") if name == \"\"
  user = try find(id)
  \"#{user} -> #{name}\"
end
def report(id : Int, name : String)
  puts try rename(id, name)
rescue NotFound
  puts \"not found\"
rescue e : Error
  puts \"error: #{e.message}\"
end
";

#[test]
fn first_that_fits() {
    shows(
        &format!("{REPORT}report(1, \"Anya\")\nreport(9, \"Anya\")\nreport(1, \"\")"),
        "user1 -> Anya\nnot found\nerror: Invalid\n",
    );
    shows(
        "begin\n  try find(8)\nrescue Error\n  puts 1\nrescue NotFound\n  puts 2\nend",
        "1\n",
    );
}

#[test]
fn nothing_fits() {
    shows(
        "begin
  begin
    raise Invalid.new(field: \"a\")
  rescue NotFound
    puts 1
  end
  puts 2
rescue Invalid
  puts 3
end",
        "3\n",
    );
}

#[test]
fn raise_in_rescue() {
    shows(
        "begin
  begin
    try find(8)
  rescue NotFound
    raise Invalid.new(field: \"a\")
  rescue Invalid
    puts 1
  end
rescue e : Error
  puts e.message
end",
        "Invalid\n",
    );
    // `begin` inside `rescue`.
    shows(
        "begin\n  try find(8)\nrescue NotFound\n  begin\n    try find(9)\n  rescue e : NotFound\n    puts e.id\n  end\nend",
        "9\n",
    );
}

#[test]
fn error_from_a_module() {
    shows(
        "module Shop
  error NotFound
  end
end
begin
  raise Shop::NotFound.new
rescue NotFound
  puts 1
rescue Shop::NotFound
  puts 2
end",
        "2\n",
    );
}

// The name of the error

#[test]
fn name_of_the_error() {
    shows(
        "begin\n  try find(7)\nrescue e : NotFound\n  puts e.id\n  puts e.message\nend",
        "7\nno user 7\n",
    );
    shows(
        "e = 5\nbegin\n  try find(7)\nrescue e : NotFound\n  puts e.id\nend\nputs e",
        "7\n5\n",
    );
    shows(
        "def f(e : Int)\n  try find(7)\nrescue e : NotFound\n  puts e.id\nend\nf(1)",
        "7\n",
    );
    shows(
        "f = begin\n  try find(7)\n  ->() { 0 }\nrescue e : NotFound\n  ->() { e.id }\nend\nputs f.call",
        "7\n",
    );
}

/// Each iteration of the loop has its own `e`.
#[test]
fn lambdas_keep_their_own_errors() {
    shows(
        "all : Array(() -> Int) = []
for id in [7, 8]
  begin
    try find(id)
  rescue e : NotFound
    all << ->() { e.id }
  end
end
for f in all
  puts f.call
end",
        "7\n8\n",
    );
}

// `rescue` without `begin`

#[test]
fn rescue_in_a_function() {
    shows(
        "def name(id : Int) : String\n  try find(id)\nrescue NotFound\n  \"nobody\"\nend\nputs name(1)\nputs name(8)",
        "user1\nnobody\n",
    );
    shows(
        "def f\n  try find(8)\nrescue NotFound\n  5\nend\nputs f == nil",
        "true\n",
    );
}

#[test]
fn rescue_in_methods() {
    shows(
        "class Money
  sum : Int
  def load
    try find(8)
  rescue NotFound
    puts \"method #{sum}\"
  end
  def self.load
    try find(8)
  rescue NotFound
    puts \"self.\"
  end
  def sum=(value : Int)
    sum = value
    try find(value)
  rescue e : NotFound
    puts \"setter #{e.id}\"
  end
  def +(other : Money) : Money
    try find(8)
    other
  rescue NotFound
    puts \"operator\"
    self
  end
end
m = Money.new(sum: 1)
m.load
Money.load
m.sum = 8
puts (m + Money.new(sum: 2)).sum",
        "method 1\nself.\nsetter 8\noperator\n8\n",
    );
}

#[test]
fn rescue_in_blocks_and_lambdas() {
    shows(
        "users = [2, 6].map do |id|\n  try find(id)\nrescue NotFound\n  \"nobody\"\nend
puts users",
        "[\"user2\", \"nobody\"]\n",
    );
    shows(
        "f = ->(id : Int) do\n  try find(id)\nrescue NotFound\n  \"nobody\"\nend\nputs f.call(8)\nputs f.call(1)",
        "nobody\nuser1\n",
    );
}

#[test]
fn rescue_after_branches() {
    shows(
        "def text(n : Int) : String\n  in 0 then try find(8)\n  in _ then \"found\"\nrescue NotFound\n  \"no\"\nend\nputs text(0)\nputs text(1)",
        "no\nfound\n",
    );
}

#[test]
fn default_value_is_outside() {
    let source = |show: &str, call: &str| {
        format!("{show}\nbegin\n  {call}\nrescue NotFound\n  puts \"outside\"\nend")
    };
    let show =
        "def show(name : String = find(8))\n  puts name\nrescue NotFound\n  puts \"inside\"\nend";
    shows(&source(show, "show"), "outside\n");
    let class = format!("class User\n{show}\nend");
    shows(&source(&class, "User.new.show"), "outside\n");
}

// `rescue` at the end of a line

#[test]
fn rescue_in_line() {
    shows(
        "guest = title(5) rescue \"guest\"\nname = title(1) rescue \"guest\"\nputs guest\nputs name",
        "guest\nName: user1\n",
    );
    shows(
        "def load : String\n  puts \"load\"\n  \"\"\nend\nx = find(1) rescue load()\nputs x",
        "user1\n",
    );
    shows("puts title(5) rescue \"guest\"\nputs \"next\"", "next\n");
    shows("puts (title(5) rescue \"guest\")", "guest\n");
    shows(
        "puts [1, 5].map { |id| find(id) rescue \"guest\" }",
        "[\"user1\", \"guest\"]\n",
    );
    shows(
        "def f : String\n  return find(8) rescue \"nobody\"\nend\nputs f",
        "nobody\n",
    );
}

#[test]
fn rescue_in_line_does_not_catch_its_own_right_side() {
    shows(
        "begin\n  x = find(7) rescue find(8)\nrescue e : NotFound\n  puts e.id\nend",
        "8\n",
    );
}

#[test]
fn rescue_after_a_block() {
    shows(
        "def f(&block : Int -> Int) : Int\n  value = block.call(1) rescue 0\n  value\nend\n\
         puts f { |n| n + 1 }\nx = try f { |n| raise NotFound.new(id: n) }\nputs x",
        "2\n0\n",
    );
    shows(
        "names = [1, 7].map { |id| try find(id) } rescue []\nputs names",
        "[]\n",
    );
}

// Errors in the code itself, the rest is in `code_errors.rs`

#[test]
fn deep_recursion_is_caught() {
    // Each call can catch it, so the last one does.
    shows(
        "def f(n : Int) : Int\n  f(n + 1)\nrescue Error\n  n\nend\nputs f(1)\n\
         def g\n  g\nend\nbegin\n  g\nrescue Error\n  puts 2\nend",
        "10000\n2\n",
    );
}

// Raising again

const AGAIN: &str = "def again
  try find(7)
rescue e : Error
  puts e.message
  raise e
end
";

#[test]
fn raise_again() {
    shows(
        &format!("{AGAIN}begin\n  try again\nrescue e : NotFound\n  puts e.id\nend"),
        "no user 7\n7\n",
    );
    uncaught(
        &format!("{AGAIN}try again"),
        "no user 7\n",
        "raise NotFound.new(id: id)",
        "NotFound: no user 7",
    );
}

#[test]
fn error_in_a_constant() {
    uncaught(
        "MISSING = NotFound.new(id: 7)
begin
  raise MISSING
rescue NotFound
end
raise MISSING if true",
        "",
        "raise MISSING",
        "NotFound: no user 7",
    );
    let source = format!(
        "{START}MISSING = NotFound.new(id: 7)\nbegin\n  raise MISSING\nrescue NotFound\nend\nraise MISSING"
    );
    let Some(dzyga_interp::Stop::Raised(error)) = launch(&source).1 else {
        panic!("nobody caught the error");
    };
    assert_eq!(error.span.start, source.rfind("raise MISSING").unwrap());
}

// Uncaught error

#[test]
fn nobody_caught() {
    let raise = "raise NotFound.new(id: id)";
    let text = "NotFound: no user 7";
    uncaught("puts \"a\"\nputs try title(7)", "a\n", raise, text);
    uncaught("try [1, 7].each { |id| try find(id) }", "", raise, text);
    uncaught(
        "f = ->(id : Int) { try find(id) }\nf.call(7)",
        "",
        raise,
        text,
    );
    let invalid = "raise Invalid.new(field: \"name\")";
    uncaught(invalid, "", invalid, "Invalid");
    // Before the type check `message` can hold more than a string.
    let odd = "raise Invalid.new(field: \"a\", message: [1])";
    uncaught(odd, "", odd, "Invalid: [1]");
}

// Collections after an error

#[test]
fn walks_end_with_the_error() {
    for walk in [
        "for n in items\n    try find(7)\n  end",
        "try items.each { |n| try find(7) }",
        "try items.map { |n| try find(7) }",
        "try items.select { |n| (try find(7)) == \"a\" }",
        "for n in items\n    for m in items\n      try find(7)\n    end\n  end",
    ] {
        shows(
            &format!(
                "items = [1, 2]\nbegin\n  {walk}\nrescue NotFound\nend\nitems << 5\nputs items"
            ),
            "[1, 2, 5]\n",
        );
    }
    for (items, add) in [("{1 => 2}", "items[5] = 6"), ("Set[1]", "items << 5")] {
        let walk = if items.starts_with('{') { "k, v" } else { "k" };
        for code in [
            format!("for {walk} in items\n    try find(7)\n  end"),
            format!("try items.each {{ |{walk}| try find(7) }}"),
        ] {
            shows(
                &format!(
                    "items = {items}\nbegin\n  {code}\nrescue NotFound\nend\n{add}\nputs items.size"
                ),
                "2\n",
            );
        }
    }
    shows(
        "items = [1]\nx = items.map { |n| try find(7) } rescue [\"no\"]\nitems << 5\nputs items",
        "[1, 5]\n",
    );
}

#[test]
fn outer_walk_goes_on() {
    let source = |last: &str| {
        format!(
            "rows = [1, 2]
items = [1]
for a in rows
  begin
    for b in items
      try find(7)
    end
  rescue NotFound
    items << 5
    {last}
  end
end
puts items"
        )
    };
    shows(&source("puts a"), "1\n2\n[1, 5, 5]\n");
    let source = format!("{START}{}", source("rows << 5"));
    let (_, stop) = execute(&source);
    let (place, message) = stop.unwrap();
    assert_eq!(place, "rows << 5");
    assert!(message.starts_with("ChangedWhileReadError: "), "{message}");
}

/// The key lookup was interrupted: the collection is as before, and it can be changed again.
#[test]
fn search_ends_with_the_error() {
    let key = |method: &str| {
        format!(
            "class Key
  id : Int
  def hash : Int
    {}
  end
  def ==(other : Key) : Bool
    {}
  end
end
ids = Set[Key.new(id: 1)]
ages = {{Key.new(id: 1) => 1}}
bad = Key.new(id: 7)
good = Key.new(id: 2)
",
            if method == "hash" {
                "try find(7) if id == 7\n    id"
            } else {
                "1"
            },
            if method == "==" {
                "try find(7) if id == 7 || other.id == 7\n    id == other.id"
            } else {
                "id == other.id"
            },
        )
    };
    for method in ["hash", "=="] {
        for code in [
            "ids << bad",
            "ages[bad] = 5",
            "ids.delete(bad)",
            "ages[bad]",
        ] {
            shows(
                &format!(
                    "{}begin\n  {code}\n  puts \"next\"\nrescue NotFound\nend
puts ids.size
puts ages.size
ids << good
ages[good] = 5
puts ids.size
puts ages.size",
                    key(method)
                ),
                "1\n1\n2\n2\n",
            );
        }
    }
}

// A number and a symbol

#[test]
fn numbers_follow_the_type() {
    shows(
        "def load : Float\n  try find(8)\n  1.5\nend
price : Float = load() rescue 0
puts price
def rate : Float\n  load()\nrescue Error\n  1\nend
puts rate
a : Float = begin\n  1\nend
puts a
b : Float = begin\n  2\nrescue Error\n  3\nend
puts b
c : Float = try 4
puts c",
        "0.0\n1.0\n1.0\n2.0\n4.0\n",
    );
    shows(
        "def load : Float?\n  nil\nend\nputs (try load) ?? 1\nputs (load rescue nil) ?? 2",
        "1.0\n2.0\n",
    );
}

#[test]
fn symbols_follow_the_type() {
    shows(
        "enum Status
  ok
  bad
end
status : Status = begin
  try find(8)
  :bad
rescue Error
  :ok
end
puts [status] == [Status.ok]
other : Status = try :bad
puts [other] == [Status.bad]",
        "true\ntrue\n",
    );
}

// Many errors and deep calls

#[test]
fn error_from_a_deep_call() {
    let deep = "def deep(n : Int)\n  try find(7) if n == 0\n  try deep(n - 1)\nend\n";
    shows(
        &format!(
            "{deep}begin\n  try deep(5000)\nrescue e : NotFound\n  puts e.id\nend\nputs \"next\""
        ),
        "7\nnext\n",
    );
    // At each level the error is caught and raised again.
    shows(
        "def deep(n : Int)
  try find(7) if n == 0
  try deep(n - 1)
rescue e : NotFound
  raise e
end
x = deep(5000) rescue 5
puts x",
        "5\n",
    );
}

#[test]
fn many_rescues() {
    let mut source = String::new();
    for i in 0..10_000 {
        source += &format!("error E{i}\nend\n");
    }
    source += "begin\n  raise E9999.new\n";
    for i in 0..10_000 {
        source += &format!("rescue E{i}\n  puts {i}\n");
    }
    check(&format!("{source}end"), "9999\n");
}

// What is not checked before stage 2b

#[test]
fn not_checked_yet() {
    uncaught(
        "puts title(7)",
        "",
        "raise NotFound.new(id: id)",
        "NotFound: no user 7",
    );
    shows(
        "def f\n  raise NotFound.new(id: 1)\nend\nbegin\n  f\nrescue NotFound\n  puts 1\nend",
        "1\n",
    );
    shows(
        "begin\n  x = 1\nrescue NotFound\n  puts 1\nend\nputs 2",
        "2\n",
    );
    for raises in ["", " raises Invalid", " raises Nope"] {
        shows(
            &format!(
                "class A\n  def load : Int raises NotFound\n    1\n  end\nend
class B < A\n  def load : Int{raises}\n    2\n  end\nend\nputs B.new.load"
            ),
            "2\n",
        );
    }
}

// Several types in `rescue`

const MORE: &str = "error Timeout\nend\n";

#[test]
fn several_types_in_rescue() {
    shows(
        &format!(
            "{MORE}def f(n : Int) raises NotFound, Timeout, Invalid
  raise NotFound.new(id: 1) if n == 1
  raise Timeout if n == 2
  raise Invalid.new(field: \"x\")
end
for n in 1..3
  begin
    try f(n)
  rescue NotFound, Timeout
    puts \"first\"
  rescue Invalid
    puts \"second\"
  end
end"
        ),
        "first\nfirst\nsecond\n",
    );
    shows(
        &format!(
            "{MORE}begin\n  raise Timeout\nrescue e : NotFound, Timeout\n  puts e.message\nend"
        ),
        "Timeout\n",
    );
    for types in ["NotFound, Error", "Error, NotFound", "Invalid, Invalid"] {
        shows(
            &format!("begin\n  raise Invalid.new(field: \"x\")\nrescue {types}\n  puts 1\nend"),
            "1\n",
        );
    }
}

#[test]
fn field_of_one_of_the_errors() {
    let source = format!(
        "{START}{MORE}begin\n  raise Timeout\nrescue e : NotFound, Timeout\n  puts e.id\nend"
    );
    let (_, stop) = execute(&source);
    let (place, message) = stop.unwrap();
    assert_eq!(place, "e.id");
    assert!(
        message.starts_with("NoMethodError: ")
            && message.contains("`id`")
            && message.contains("Timeout"),
        "{message}"
    );
}

#[test]
fn several_types_without_begin() {
    shows(
        &format!(
            "{MORE}def f : Int
  raise Timeout
rescue NotFound, Timeout
  1
end
g = ->() do
  raise Timeout
rescue NotFound, Timeout
  2
end
puts f, g.call
items = [0].map do |n|
  raise Timeout
rescue NotFound, Timeout
  3
end
puts items"
        ),
        "1\n2\n[3]\n",
    );
}

// `raise` without `new`

/// The default value is computed again for every error.
#[test]
fn raise_without_new_makes_a_new_error() {
    let source = "error Late\n  at : String? = gets rescue nil\nend
for _ in 1..2
  begin
    raise Late
  rescue e : Late
    puts e.at
  end
end";
    let (out, stop) = common::launch_with(source, &[], b"first\nsecond\n");
    assert_eq!(out, "first\nsecond\n");
    assert!(stop.is_none());
}

#[test]
fn raise_without_new() {
    shows(
        &format!(
            "{MORE}module Shop\n  error Lost\n    id : Int = 0\n  end\nend
begin\n  raise Timeout\nrescue e : Error\n  puts e.message\nend
begin\n  raise Shop::Lost\nrescue e : Shop::Lost\n  puts e.id\nend"
        ),
        "Timeout\n0\n",
    );
    shows(
        "def tick : Int
  puts \"counting\"
  1
end
error Late
  at : Int = tick()
end
for _ in 1..2
  begin
    raise Late
  rescue e : Late
    puts e.at
  end
end",
        "counting\n1\ncounting\n1\n",
    );
    shows(
        "MISSING = NotFound.new(id: 7)\nbegin\n  raise MISSING\nrescue e : NotFound\n  puts e.id\nend",
        "7\n",
    );
}

// `raise` after `??`

const NAMES: &str = "def name(id : Int) : String?
  in 1 then \"Anya\"
  in _ then nil
end
def lost(id : Int) : NotFound
  puts \"new\"
  NotFound.new(id: id)
end
";

#[test]
fn raise_after_coalesce() {
    shows(
        &format!("{NAMES}name = name(1) ?? raise lost(1)\nputs name"),
        "Anya\n",
    );
    shows(
        &format!(
            "{NAMES}begin\n  puts(name(9) ?? raise lost(9))\nrescue e : NotFound\n  puts e.id\nend"
        ),
        "new\n9\n",
    );
    shows(
        &format!(
            "{NAMES}def load(id : Int) : String raises NotFound\n  name(id) ?? raise NotFound.new(id: id)\nend
puts try load(1)\nbegin\n  try load(9)\nrescue e : NotFound\n  puts e.id\nend"
        ),
        "Anya\n9\n",
    );
    shows(
        &format!(
            "{MORE}begin\n  begin\n    x = nil ?? raise Timeout\n    puts x\n  finally\n    puts \"end\"\n  end\nrescue Timeout\n  puts \"caught\"\nend"
        ),
        "end\ncaught\n",
    );
}

#[test]
fn place_of_raise_after_coalesce() {
    uncaught(
        "puts 1\nx = nil ?? raise NotFound.new(id: 9)",
        "1\n",
        "raise NotFound.new(id: 9)",
        "NotFound: no user 9",
    );
}

/// An error from a part of `?:` flies as usual, and the `rescue` around sees it.
#[test]
fn raise_inside_a_ternary() {
    let map = "[1, 2].map { |n| n == 1 ? \"one\" : (name(9) ?? raise lost(n)) }";
    shows(
        &format!("{NAMES}begin\n  puts try {map}\nrescue e : NotFound\n  puts e.id\nend"),
        "new\n2\n",
    );
}

// `raise` after `||`, `&&` and in `?:`

const LOGIC: &str = "error Timeout
end
def check(age : Int) : Bool raises Invalid
  age > 0 || raise Invalid.new(field: \"age\")
end
def label(n : Int) : String raises Invalid
  n > 0 ? \"No. #{n}\" : raise Invalid.new(field: \"n\")
end
";

#[test]
fn raise_after_or() {
    shows(
        &format!(
            "{LOGIC}begin\n  puts try check(5)\n  puts try check(0)\nrescue e : Invalid\n  puts e.field\nend"
        ),
        "true\nage\n",
    );
    // Without `new`.
    uncaught(
        "error Timeout\nend\nputs true || raise Timeout\nputs false || raise Timeout",
        "true\n",
        "raise Timeout",
        "Timeout",
    );
}

#[test]
fn raise_after_and() {
    let code = "[false, true].each do |done|\n  x = done && raise Timeout\n  puts x\nrescue Timeout\n  puts \"caught\"\nend";
    shows(&format!("{LOGIC}{code}"), "false\ncaught\n");
}

#[test]
fn raise_in_both_parts_of_a_ternary() {
    shows(
        &format!(
            "{LOGIC}begin\n  puts try label(5)\n  puts try label(0)\nrescue e : Invalid\n  puts e.field\nend"
        ),
        "No. 5\nn\n",
    );
    shows(
        &format!("{LOGIC}bad = false\nx = bad ? raise Timeout : 5\nputs x"),
        "5\n",
    );
    shows(
        &format!("{LOGIC}ok = true\nx : Float = ok ? 1 : raise Timeout\nputs x"),
        "1.0\n",
    );
}

/// If there is nothing to raise, the expression after `raise` is not computed.
#[test]
fn value_after_raise_is_lazy() {
    let make = "def make : Invalid\n  puts \"created\"\n  Invalid.new(field: \"a\")\nend\nok = true\nbad = false\n";
    shows(
        &format!(
            "{make}ok || raise make()\nbad && raise make()\nx = ok ? 1 : raise make()\ny = bad ? raise make() : 2\nputs x, y"
        ),
        "1\n2\n",
    );
}

#[test]
fn raise_after_logic_in_a_block() {
    caught(
        "",
        "try [1, 7].each { |id| id < 5 || raise NotFound.new(id: id) }",
    );
    caught(
        "",
        "try [1, 7].each { |id| id > 5 && raise NotFound.new(id: id) }",
    );
    caught(
        "",
        "try [1, 7].map { |id| id < 5 ? id : raise NotFound.new(id: id) }",
    );
}
