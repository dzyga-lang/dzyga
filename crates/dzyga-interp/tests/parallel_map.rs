//! `parallel_map`: the results, the copies each call of the block works with, and what the block
//! cannot do when it is seen only at run time.

mod common;

use common::{check_dynamic, check_dynamic_panic};
use dzyga_ir::lower;
use dzyga_syntax::parse;

/// There are no errors of types in an ordinary program.
#[track_caller]
fn is_ordinary(source: &str) {
    let errors = lower(&parse(source).unwrap()).type_errors;
    assert!(errors.is_empty(), "{errors:?}\n{source}");
}

#[track_caller]
fn check(source: &str, expected: &str) {
    is_ordinary(source);
    common::check(source, expected);
}

/// The same result in an ordinary file and in a dynamic one.
#[track_caller]
fn check_both(source: &str, expected: &str) {
    check(source, expected);
    check_dynamic(source, expected);
}

/// The program stops here with these words after this output.
#[track_caller]
fn check_stops(source: &str, output: &str, place: &str, words: &[&str]) {
    is_ordinary(source);
    let (printed, stop) = common::execute(source);
    let (found, message) = stop.unwrap_or_else(|| panic!("it has not stopped\n{source}"));
    assert_eq!((printed.as_str(), found), (output, place), "{message}");
    for word in words {
        assert!(message.contains(word), "no {word:?} in {message:?}");
    }
}

const FIND: &str = "error NotFound\nend
def find(n : Int) : Int raises NotFound
  puts n
  raise NotFound.new if n == 2
  n
end
";

const BOX: &str = "class Box
  writable count : Int = 0
  def add : Int
    count += 1
    count
  end
end
";

// The call

#[test]
fn order_of_results() {
    check_both(
        "puts [3, 1, 2].parallel_map(limit: 2) { |n| n * 10 }",
        "[30, 10, 20]\n",
    );
}

#[test]
fn other_collections() {
    check_both(
        "class Bag
  include Enumerable(Int)
  def each(&block : Int -> nil)
    try block.call(5)
    try block.call(6)
  end
end
empty : Array(Int) = []
puts Set[3, 1].parallel_map(limit: 2) { |n| n + 1 }
puts (1..3).parallel_map(limit: 2) { |n| n + 1 }
puts empty.parallel_map(limit: 2) { |n| n + 1 }
puts Bag.new.parallel_map(limit: 2) { |n| n + 1 }",
        "[4, 2]\n[2, 3, 4]\n[]\n[6, 7]\n",
    );
}

#[test]
fn next_and_a_method_name() {
    check_both(
        "list = [1, 2].parallel_map(limit: 2) do |n|
  next 0 if n == 1
  n
end
puts list, [\"a\", \"bb\"].parallel_map(limit: 2, &:size)",
        "[0, 2]\n[1, 2]\n",
    );
}

#[test]
fn super_in_an_own_method() {
    check(
        "class Bag
  include Enumerable(Int)
  def each(&block : Int -> nil)
    try block.call(5)
  end
  def parallel_map(limit : Int, &block : Int -> Int) : Array(Int)
    puts limit
    [1, 2].parallel_map(limit: limit, &block)
  end
end
puts Bag.new.parallel_map(limit: 3) { |n| n + 1 }",
        "3\n[2, 3]\n",
    );
}

#[test]
fn range_without_an_end() {
    let source = "(1..).parallel_map(limit: 2) { |n| puts n }";
    check_stops(source, "", source, &["`parallel_map`", "has no end"]);
    let source = "(..5).parallel_map(limit: 2) { |n| puts n }";
    check_stops(source, "", source, &["`parallel_map`", "has no start"]);
}

// `limit`

#[test]
fn limit_below_one() {
    let source = "[1].parallel_map(limit: 0) { |n| puts n }";
    check_stops(source, "", source, &["limit: 0"]);
}

#[test]
fn wrong_calls_in_a_dynamic_file() {
    for (source, word) in [
        ("[1].parallel_map { |n| n }", "limit: 10"),
        ("[1].parallel_map(10) { |n| n }", "limit: 10"),
        ("[1].parallel_map(size: 10) { |n| n }", "limit: 10"),
        ("[1].parallel_map(limit: \"10\") { |n| n }", "`Int`"),
        ("[1].parallel_map(limit: 10)", "needs a block"),
        ("[1].parallel_map(limit: 10) { 5 }", "one parameter"),
    ] {
        check_dynamic_panic(source, source, &["parallel_map", word]);
    }
}

// Errors

#[test]
fn first_error() {
    check(
        &format!(
            "{FIND}begin
  try [1, 2, 3].parallel_map(limit: 1) {{ |n| try find(n) }}
rescue NotFound
  puts \"none\"
end"
        ),
        "1\n2\nnone\n",
    );
}

#[test]
fn error_handled_in_the_block() {
    check(
        &format!("{FIND}puts [1, 2, 3].parallel_map(limit: 2) {{ |n| find(n) rescue 0 }}"),
        "1\n2\n3\n[1, 0, 3]\n",
    );
}

#[test]
fn panic_in_the_block() {
    check_stops(
        "[1, 0].parallel_map(limit: 2) { |n| 1 / n }",
        "",
        "1 / n",
        &["zero"],
    );
    check(
        "begin\n  [1, 0].parallel_map(limit: 2) { |n| 1 / n }\nrescue ZeroDivisionError\n  puts \"caught\"\nend",
        "caught\n",
    );
}

#[test]
fn one_after_another() {
    check(
        "[1, 2].parallel_map(limit: 3) do |n|
  puts \"start #{n}\"
  puts \"end #{n}\"
end",
        "start 1\nend 1\nstart 2\nend 2\n",
    );
}

// Copies

#[test]
fn copy_of_an_element() {
    check_both(
        "rows = [[1], [2]]
sizes = rows.parallel_map(limit: 2) do |row|
  row << 0
  row.size
end
puts sizes, rows",
        "[2, 2]\n[[1], [2]]\n",
    );
}

#[test]
fn copy_of_an_outer_value() {
    check_both(
        &format!(
            "{BOX}box = Box.new
puts [1, 2].parallel_map(limit: 2) {{ |n| box.add + box.add }}
counts = [1, 2].parallel_map(limit: 2) do |n|
  [5].each {{ |i| box.count = i + n }}
  box.count
end
puts counts, box.count"
        ),
        "[3, 3]\n[6, 7]\n0\n",
    );
}

#[test]
fn copy_of_a_variable_that_a_lambda_sees() {
    check_both(
        &format!(
            "{BOX}box = Box.new
show = ->() {{ box.count }}
puts [1, 2].parallel_map(limit: 2) {{ |n| box.add + show.call }}
puts show.call"
        ),
        "[2, 2]\n0\n",
    );
}

#[test]
fn the_same_value_twice() {
    check_both(
        &format!(
            "{BOX}boxes = [Box.new, Box.new]
first = boxes[0]
counts = boxes.parallel_map(limit: 2) do |box|
  box.count = 7
  first.count
end
puts counts, first.count"
        ),
        "[7, 0]\n0\n",
    );
}

#[test]
fn copy_of_self() {
    check_both(
        "class Box
  count : Int = 0
  def add : Int
    count += 1
    count
  end
  def run : Array(Int)
    [1, 2].parallel_map(limit: 2) { |n| add + count }
  end
end
box = Box.new
puts box.run, box.count",
        "[2, 2]\n0\n",
    );
}

#[test]
fn outer_lambda() {
    check_both(
        "rate = 3
f = ->(x : Int) { x * rate }
fs = [f]
puts [1, 2].parallel_map(limit: 2) { |n| f.call(n) + rate }
puts [1, 2].parallel_map(limit: 2, &f)
puts fs.parallel_map(limit: 2) { |g| g.call(5) }",
        "[6, 9]\n[3, 6]\n[15]\n",
    );
}

#[test]
fn nested_calls() {
    check_both(
        "a = 100
all = [1, 2].parallel_map(limit: 2) do |n|
  b = n * 10
  [3, 4].parallel_map(limit: 2) { |k| [k].map { |i| a + b + n + i } }
end
puts all",
        "[[[114], [115]], [[125], [126]]]\n",
    );
}

#[test]
fn generic_function() {
    check(
        "def twice(items : Array(T), &block : T -> T) : Array(T) forall T
  try items.parallel_map(limit: 2) { |item| [item] }.map { |one| try block.call(one[0]) }
end
puts twice([1, 2]) { |n| n * 2 }",
        "[2, 4]\n",
    );
}

#[test]
fn many_elements() {
    check(
        "puts (1..20000).parallel_map(limit: 8) { |n| n }.size",
        "20000\n",
    );
}

// What the block cannot do, at run time

#[test]
fn forbidden_in_a_dynamic_file() {
    for (code, word) in [
        ("total += n", "`total`"),
        ("[1].each { |i| total += i }", "`total`"),
        ("list << n", "`list`"),
        ("list[0] = n", "`list`"),
        ("point.x = n", "`point`"),
        ("break", "`break`"),
        ("return 1", "`return`"),
        ("[1].each { |i| return i }", "`return`"),
    ] {
        let call =
            format!("[1].parallel_map(limit: 1) do |n|\n    puts n\n    {code}\n    n\n  end");
        let source = format!(
            "struct Point\n  x : Int\nend\ndef f : Int\n  total = 0\n  list = [1]\n  point = Point.new(x: 1)\n  {call}\n  total\nend\nf"
        );
        check_dynamic_panic(&source, &call, &["parallel_map", word]);
    }
}

#[test]
fn shift_of_a_number_is_not_a_change() {
    check_both(
        "one = 1\nputs [1, 2].parallel_map(limit: 2) { |n| one << n }",
        "[2, 4]\n",
    );
}

#[test]
fn allowed() {
    check_both(
        "list = [1, 2].parallel_map(limit: 2) do |n|
  own = 0
  loop do
    own += n
    break if own > 3
  end
  f = ->(x : Int) { return x + 1 }
  f.call(own)
end
puts list",
        "[5, 5]\n",
    );
}

#[test]
fn lambda_that_changes_something() {
    let start = "total = 0\nf = ->(x : Int) { total += x }\n";
    let call = "[1].parallel_map(limit: 1, &f)";
    check_stops(
        &format!("{start}{call}\nputs total"),
        "",
        call,
        &["`total`"],
    );
    let call = "[1].parallel_map(limit: 1) { |n| f.call(n) }";
    check_stops(
        &format!("{start}{call}\nputs total"),
        "",
        call,
        &["`total`"],
    );
}

#[test]
fn passed_block() {
    let source = |code: &str| {
        format!(
            "def each_one(&block : Int -> Int) : Array(Int)
  try [1, 2].parallel_map(limit: 2, &block)
end
puts each_one {{ |n| {code} }}"
        )
    };
    check(&source("n + 1"), "[2, 3]\n");
    check_stops(
        &source("break [n]"),
        "",
        "[1, 2].parallel_map(limit: 2, &block)",
        &["`break`"],
    );
}

// Actors

const COUNTER: &str = "actor Counter
  count : Int = 0
  def add(n : Int) : Int
    count += n
    count
  end
end
";

#[test]
fn call_of_an_actor() {
    check_both(
        &format!(
            "{COUNTER}counter = Counter.spawn
puts [1, 2].parallel_map(limit: 2) {{ |n| counter.add(n) }}
puts counter.add(0)"
        ),
        "[1, 3]\n3\n",
    );
}

/// An actor with this code in its method.
fn worker(code: &str) -> String {
    format!(
        "{COUNTER}actor Worker
  rate : Int = 3
  def add(n : Int) : Int
    rate += n
    rate
  end
  def run(other : Counter) : Array(Int)
    own = rate
    me = self
    {code}
  end
end
worker = Worker.spawn
"
    )
}

#[test]
fn field_of_an_actor_in_a_variable() {
    let code = "[1, 2].parallel_map(limit: 2) { |n| other.add(n) * own }";
    // After the blocks the actor takes messages again.
    check_both(
        &format!(
            "{}puts worker.run(Counter.spawn), worker.add(1)",
            worker(code)
        ),
        "[3, 9]\n4\n",
    );
}

#[test]
fn actor_waits_for_its_blocks() {
    let code = "[1, 2].parallel_map(limit: 2) do |n|\n      other.add(n)\n      me.add(n)\n    end";
    let source = format!("{}worker.run(Counter.spawn)", worker(code));
    check_stops(&source, "", "me.add(n)", &["`Worker` is busy"]);
}

#[test]
fn self_of_an_actor_in_a_dynamic_file() {
    let call = "[1].parallel_map(limit: 1) { |n| rate }";
    let source = format!("{}worker.run(Counter.spawn)", worker(call));
    check_dynamic_panic(&source, call, &["`self`", "variable"]);
}

#[test]
fn actor_falls_in_its_block_and_starts_again() {
    let code = "[1, 0].parallel_map(limit: 2) { |n| other.add(10 / n) * own }";
    let source = format!(
        "{}worker.add(1)\nputs (worker.run(Counter.spawn) rescue [0]), worker.add(1)",
        worker(code)
    );
    // The fall is caught, the field is back to 3, and the actor takes messages.
    check_both(&source, "[0]\n4\n");
}

#[test]
fn called_actor_falls_in_the_block() {
    let source = "actor Calc
  def div(n : Int) : Int
    10 / n
  end
end
calc = Calc.spawn
puts [0, 5].parallel_map(limit: 2) { |n| calc.div(n) rescue -1 }
puts ([5, 0].parallel_map(limit: 2) { |n| calc.div(n) } rescue [])
puts calc.div(2)";
    check_both(source, "[-1, 2]\n[]\n5\n");
}
