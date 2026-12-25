//! Scenarios of the `finally` spec: when it runs, in what order, and what happens on leaving
//! it.

mod common;

use common::{check, check_exit, check_panic, execute};

/// The functions are the same as in `examples/errors.dzg`.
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
def rename(id : Int, name : String) : String raises NotFound, Invalid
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
finally
  puts \"done\"
end
def visit(id : Int) : String raises NotFound
  puts \"opened\"
  return try find(id)
finally
  puts \"closed\"
end
class Counter
  writable count : Int = 0
end
";

#[track_caller]
fn shows(code: &str, expected: &str) {
    check(&format!("{START}{code}"), expected);
}

/// The program stopped: the output before that, the place and the text of the error.
#[track_caller]
fn stops(code: &str, expected: &str, place: &str, text: &str) {
    let source = format!("{START}{code}");
    let (out, stop) = execute(&source);
    assert_eq!(out, expected, "{code}");
    assert_eq!(stop, Some((place, text.to_string())), "{code}");
}

// When `finally` runs

#[test]
fn runs_without_an_error() {
    shows("report(1, \"Anya\")", "user1 -> Anya\ndone\n");
}

#[test]
fn runs_once_after_rescue() {
    shows("report(9, \"Anya\")", "not found\ndone\n");
    shows("report(1, \"\")", "error: Invalid\ndone\n");
}

#[test]
fn runs_before_the_outer_rescue() {
    shows(
        "begin
  begin
    raise Invalid.new(field: \"a\")
  rescue NotFound
    puts \"wrong one\"
  finally
    puts \"closed\"
  end
  puts \"next\"
rescue Invalid
  puts \"outside\"
end",
        "closed\noutside\n",
    );
}

#[test]
fn runs_after_an_error_from_rescue() {
    shows(
        "begin
  begin
    try find(7)
  rescue e : NotFound
    puts \"catching\"
    raise e
  finally
    puts \"closed\"
  end
rescue e : NotFound
  puts e.id
end",
        "catching\nclosed\n7\n",
    );
}

#[test]
fn runs_after_return() {
    shows("puts try visit(2)", "opened\nclosed\nuser2\n");
    shows(
        "puts (visit(7) rescue \"nobody\")",
        "opened\nclosed\nnobody\n",
    );
    // `return` from `rescue`.
    shows(
        "def f : Int\n  try find(7)\n  1\nrescue Error\n  return 2\nfinally\n  puts \"closed\"\nend\nputs f",
        "closed\n2\n",
    );
    // A function without a result.
    shows(
        "def f(n : Int)\n  return if n == 1\n  puts \"next\"\nfinally\n  puts \"closed\"\nend\nf(1)\nf(2)",
        "closed\nnext\nclosed\n",
    );
}

#[test]
fn runs_after_break_and_next() {
    let body = "  begin
    next if n == 1
    break if n == 2
    puts \"body\"
  finally
    puts n
  end
";
    shows(&format!("for n in 1..3\n{body}end"), "1\n2\n");
    shows(&format!("for n in [1, 2, 3]\n{body}end"), "1\n2\n");
    shows(
        &format!("n = 0\nwhile n < 3\n  n += 1\n{body}end\nputs \"end\""),
        "1\n2\nend\n",
    );
}

/// A loop that is entirely inside `begin`: its `break` and `next` do not go through `finally`.
#[test]
fn loop_inside_does_not_run_it() {
    shows(
        "begin
  for n in 1..3
    next if n == 1
    break if n == 2
  end
  puts \"next\"
finally
  puts \"closed\"
end",
        "next\nclosed\n",
    );
}

#[test]
fn runs_after_next_in_a_block() {
    shows(
        "items = [1, 2]
items.each do |n|
  next if n == 1
  puts \"next\"
finally
  puts n
end
items = items.map do |n|
  next 5 if n == 1
  n
finally
  9
end
puts items",
        "1\nnext\n2\n[5, 2]\n",
    );
}

#[test]
fn runs_after_return_in_a_lambda() {
    shows(
        "f = ->() do\n  return 5\nfinally\n  puts \"closed\"\nend\nputs f.call",
        "closed\n5\n",
    );
}

#[test]
fn runs_in_methods() {
    shows(
        "class Door
  writable name : String
  def open : Int
    return 1
  finally
    puts \"open\"
  end
  def self.make : Door
    return Door.new(name: \"a\")
  finally
    puts \"make\"
  end
  def +(other : Int) : Int
    other
  finally
    puts \"plus\"
  end
end
door = Door.make
puts door.open
puts door + 3",
        "make\nopen\n1\nplus\n3\n",
    );
}

// `finally` does not change the value

#[test]
fn value_of_finally_is_not_used() {
    shows("x = begin\n  1\nfinally\n  2\nend\nputs x", "1\n");
    shows("def f : Int\n  1\nfinally\n  2\nend\nputs f", "1\n");
    shows(
        "x = begin\n  try find(7)\nrescue Error\n  3\nfinally\n  2\nend\nputs x",
        "3\n",
    );
    shows("x = begin\nfinally\n  2\nend\nputs x == nil", "true\n");
    shows("x = begin\n  1\nfinally\nend\nputs x", "1\n");
}

#[test]
fn value_is_ready_before_finally() {
    shows(
        "def f : Int\n  x = 1\n  begin\n    return x\n  finally\n    x = 5\n  end\nend\nputs f",
        "1\n",
    );
    // A lambda sees the variable, so it is in a cell.
    shows(
        "def f : Int
  x = 1
  g = ->() { x = 7 }
  begin
    return x
  finally
    g.call
    x += 1
    puts x
  end
end
puts f",
        "8\n1\n",
    );
    shows(
        "x = 1\ny = begin\n  x\nfinally\n  x = 5\nend\nputs y\nputs x",
        "1\n5\n",
    );
    shows(
        "x = 1
y = (1..).each do |n|
  break x
finally
  x = 5
end
puts y
z = [1].map do |n|
  next x
finally
  x = 6
end
puts z",
        "1\n[5]\n",
    );
}

#[test]
fn all_parts_change_outer_variables() {
    shows(
        "count = 0
begin
  count += 1
  try find(7)
rescue NotFound
  count += 1
finally
  count += 1
end
puts count",
        "3\n",
    );
}

// Leaving through another function

const CALLS_BLOCK: &str = "def f(&block : Int -> Int) : Int
  try block.call(1)
finally
  puts \"closed\"
end
";

#[test]
fn break_runs_finally_of_the_function() {
    shows(
        &format!("{CALLS_BLOCK}x = try f do |n|\n  break 7\nend\nputs x"),
        "closed\n7\n",
    );
}

#[test]
fn return_runs_finally_of_every_call() {
    shows(
        &format!(
            "{CALLS_BLOCK}def g : Int
  begin
    try f do |n|
      return 5
    finally
      puts \"block\"
    end
    puts \"next\"
  finally
    puts \"g\"
  end
  1
end
puts g"
        ),
        "block\nclosed\ng\n5\n",
    );
}

// Order

#[test]
fn inner_finally_is_first() {
    let nested = |code: &str| {
        format!("begin\n  begin\n    {code}\n  finally\n    puts 1\n  end\nfinally\n  puts 2\nend")
    };
    shows(&format!("{} rescue 0", nested("try find(7)")), "1\n2\n");
    shows(&nested("puts 0"), "0\n1\n2\n");
    shows(
        &format!("def f : Int\n{}\n  1\nend\nputs f", nested("return 5")),
        "1\n2\n5\n",
    );
    for code in ["next", "break"] {
        shows(
            &format!("for i in 1..1\n{}\nend\nputs 3", nested(code)),
            "1\n2\n3\n",
        );
    }
}

#[test]
fn last_call_is_first() {
    shows(
        "def a\n  try b\nfinally\n  puts \"a\"\nend
def b\n  try find(7)\nfinally\n  puts \"b\"\nend
begin\n  try a\nrescue e : NotFound\n  puts e.id\nend",
        "b\na\n7\n",
    );
}

// Leaving `finally` itself

#[test]
fn return_replaces_an_error() {
    shows(
        "def f : Int\n  try find(7)\n  1\nfinally\n  return 5\nend\nputs f",
        "5\n",
    );
}

#[test]
fn return_replaces_return() {
    shows(
        "def f : Int\n  return 1\nfinally\n  return 2\nend\nputs f",
        "2\n",
    );
    // `return` from a block that was called in `finally`.
    shows(
        "def f : Int\n  return 1\nfinally\n  [3].each { |n| return n }\nend\nputs f",
        "3\n",
    );
}

#[test]
fn error_replaces_an_error() {
    shows(
        "begin
  begin
    try find(7)
  finally
    raise Invalid.new(field: \"a\")
  end
rescue NotFound
  puts \"old\"
rescue e : Invalid
  puts e.field
end",
        "a\n",
    );
    // And the earlier `return`.
    shows(
        "def f : Int\n  return 1\nfinally\n  try find(7)\nend\nputs (f() rescue 5)",
        "5\n",
    );
}

#[test]
fn break_and_next_replace_an_error() {
    shows(
        "while true\n  begin\n    try find(7)\n  finally\n    break\n  end\nend\nputs \"next\"",
        "next\n",
    );
    shows(
        "for n in 1..2
  begin
    try find(7)
  finally
    puts n
    next
  end
  puts \"not here\"
end
puts \"next\"",
        "1\n2\nnext\n",
    );
    shows(
        "a = try [1, 2].map do |n|\n  (try find(7)).size\nfinally\n  next n * 2\nend
puts a
b = try (1..).each do |n|\n  try find(7)\nfinally\n  break 9\nend
puts b",
        "[2, 4]\n9\n",
    );
}

/// `break` and `next` of a loop that is entirely in `finally` replace nothing.
#[test]
fn loop_in_finally_replaces_nothing() {
    shows(
        "def f : Int
  return 1
finally
  for n in [1, 2, 3]
    next if n == 1
    break if n == 2
  end
  puts \"closed\"
end
puts f",
        "closed\n1\n",
    );
}

#[test]
fn error_caught_in_finally_changes_nothing() {
    shows(
        "def close\n  raise Invalid.new(field: \"a\")\nend
begin
  begin
    try find(7)
  finally
    close() rescue nil
    begin
      close()
    rescue Invalid
      puts \"closed\"
    finally
      puts \"really\"
    end
  end
rescue e : NotFound
  puts e.id
end",
        "closed\nreally\n7\n",
    );
}

/// After leaving the inner `finally`, the outer one remembers its own exit.
#[test]
fn finally_in_finally() {
    shows(
        "def f : Int
  return 1
finally
  while true
    begin
      try find(7)
    finally
      break
    end
  end
  puts \"closed\"
end
puts f",
        "closed\n1\n",
    );
}

// `panic`

#[test]
fn panic_runs_every_finally() {
    shows(
        "def f : Int\n  1 / 0\nfinally\n  puts \"f\"\nend
begin
  f
rescue Error
  puts \"caught\"
finally
  puts \"outside\"
end
puts \"next\"",
        "f\ncaught\noutside\nnext\n",
    );
}

#[test]
fn panic_is_not_cancelled() {
    for exit in [
        "return 5",
        "raise Invalid.new(field: \"a\")",
        "panic \"second\"",
        "[1].each { |n| return n }",
        "x = [1][5]",
    ] {
        let source = |rescue: &str| {
            format!(
                "def f : Int\n  panic \"first\"\n  1\nfinally\n  puts \"f\"\n  {exit}\nend
begin\n  puts f\nrescue {rescue}\nfinally\n  puts \"outside\"\nend"
            )
        };
        // The second one is seen by nobody.
        shows(
            &source("e : Error\n  puts e.message"),
            "f\nfirst\noutside\n",
        );
        stops(
            &source("IndexError\n  puts 1"),
            "f\noutside\n",
            "panic \"first\"",
            "PanicError: first",
        );
    }
    for exit in ["break", "next"] {
        stops(
            &format!(
                "for n in [1, 2]\n  begin\n    panic \"first\"\n  finally\n    puts n\n    {exit}\n  end\nend\nputs 5"
            ),
            "1\n",
            "panic \"first\"",
            "PanicError: first",
        );
        stops(
            &format!(
                "[1, 2].each do |n|\n  panic \"first\"\nfinally\n  puts n\n  {exit}\nend\nputs 5"
            ),
            "1\n",
            "panic \"first\"",
            "PanicError: first",
        );
    }
}

#[test]
fn panic_replaces_an_error() {
    stops(
        "begin
  begin
    try find(7)
  finally
    panic \"τέλος\"
  end
rescue NotFound
  puts \"caught\"
end",
        "",
        "panic \"τέλος\"",
        "PanicError: τέλος",
    );
}

#[test]
fn endless_recursion_runs_finally() {
    // This many calls fit, and `finally` ran in each of them.
    stops(
        "counter = Counter.new
def f(counter : Counter)
  f(counter)
finally
  counter.count += 1
end
begin
  f(counter)
finally
  puts counter.count
end",
        "10000\n",
        "f(counter)",
        "RecursionError: recursion is too deep",
    );
}

/// The rest about `exit` is in `exit.rs`.
#[test]
fn exit_runs_finally() {
    check_exit(
        "begin\n  exit 3\nfinally\n  puts \"closed\"\nend\nputs \"next\"",
        "closed\n",
        3,
    );
}

// An uncaught error

#[test]
fn uncaught_error_runs_finally() {
    stops(
        "begin\n  raise NotFound.new(id: 7)\nfinally\n  puts \"closed\"\nend\nputs \"next\"",
        "closed\n",
        "raise NotFound.new(id: 7)",
        "NotFound: no user 7",
    );
    // Until `finally` has ended, the error can change.
    stops(
        "begin\n  try find(7)\nfinally\n  raise Invalid.new(field: \"a\")\nend",
        "",
        "raise Invalid.new(field: \"a\")",
        "Invalid",
    );
}

// Code called by the language itself

#[test]
fn runs_in_the_code_called_by_the_language() {
    let class = |fail: &str| {
        format!(
            "class Key
  id : Int
  def to_s : String
    {fail} if id == 7
    \"key\"
  finally
    puts \"to_s\"
  end
  def hash : Int
    {fail} if id == 7
    1
  finally
    puts \"hash\"
  end
  def ==(other : Key) : Bool
    {fail} if id == 8
    id == other.id
  finally
    puts \"==\"
  end
end
keys = Set[Key.new(id: 1)]
bad = Key.new(id: 7)
puts \"started\"
"
        )
    };
    for (code, shown) in [
        ("puts bad", "to_s\n"),
        ("puts [bad]", "to_s\n"),
        ("puts \"#{bad}\"", "to_s\n"),
        ("keys << bad", "hash\n"),
        ("keys.include?(bad)", "hash\n"),
        ("Key.new(id: 8) == bad", "==\n"),
        ("[Key.new(id: 8)] == [bad]", "==\n"),
        ("keys << Key.new(id: 8)", "hash\n==\n"),
    ] {
        shows(
            &format!(
                "{}begin\n  {code}\n  puts \"next\"\nrescue NotFound\n  puts \"caught\"\nfinally\n  puts \"end\"\nend",
                class("try find(7)")
            ),
            &format!("hash\nstarted\n{shown}caught\nend\n"),
        );
        stops(
            &format!(
                "{}begin\n  {code}\nrescue NotFound\n  puts \"caught\"\nfinally\n  puts \"end\"\nend",
                class("panic \"τέλος\"")
            ),
            &format!("hash\nstarted\n{shown}end\n"),
            "panic \"τέλος\"",
            "PanicError: τέλος",
        );
    }
    // An ordinary value gets through too.
    shows(
        &format!(
            "{}puts Key.new(id: 2)\nputs keys.include?(Key.new(id: 1))",
            class("try find(7)")
        ),
        "hash\nstarted\nto_s\nkey\nhash\n==\ntrue\n",
    );
}

// Collections

/// In `finally` the iterations started in the body have ended, and the outer ones still go on.
#[test]
fn collections_are_free_after_the_exit() {
    for exit in ["return", "try find(7)", "panic \"τέλος\""] {
        let source = format!(
            "{START}def f(items : Array(Int))
  begin
    for a in items
      for b in items
        {exit}
      end
    end
  finally
    items << 5
    puts items
  end
end
f([1, 2]) rescue 0"
        );
        assert_eq!(execute(&source).0, "[1, 2, 5]\n", "{exit}");
    }
    for exit in ["next", "break", "try find(7) rescue 0", "0"] {
        shows(
            &format!(
                "items = [1, 2]
for a in items
  begin
    for b in items
      break
    end
    {exit}
  finally
    for c in items
      break
    end
  end
end
items << 5
puts items"
            ),
            "[1, 2, 5]\n",
        );
    }
    // `finally` was left in its own way.
    shows(
        "items = [1, 2]
for a in items
  begin
    for b in items
      try find(7)
    end
  finally
    break
  end
end
items << 5
puts items",
        "[1, 2, 5]\n",
    );
}

/// The outer iteration still goes on, so the collection cannot be changed in `finally`.
#[test]
fn outer_walk_goes_on() {
    check_panic(
        "items = [1, 2]
for a in items
  begin
    for b in [1]
      next
    end
    next
  finally
    items << 5
  end
end",
        "items << 5",
        "ChangedWhileReadError: `<<` changes the size of the array, but it is being iterated",
    );
}

// Depth

#[test]
fn deep_recursion() {
    for (bottom, last) in [("try find(7)", "7"), ("return", "0")] {
        shows(
            &format!(
                "counter = Counter.new
def deep(n : Int, counter : Counter)
  {bottom} if n == 0
  deep(n - 1, counter)
finally
  counter.count += 1
end
id = 0
begin
  try deep(5000, counter)
rescue e : NotFound
  id = e.id
end
puts counter.count
puts id"
            ),
            &format!("5001\n{last}\n"),
        );
    }
}
