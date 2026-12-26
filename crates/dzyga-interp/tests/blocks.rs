//! Scenarios of the `blocks` spec. The tests of `dzyga-ir` check errors before the start.

mod common;
use common::{check, check_dynamic, check_panic};

const REPEAT: &str = "def repeat(times : Int, start : Int, &block : Int -> Int) : Int
  value = start
  for _ in 1..times
    value = try block.call(value)
  end
  value
end
";

#[test]
fn function_with_a_block() {
    check(&format!("{REPEAT}puts repeat(3, 1) {{ |x| x * 2 }}"), "8\n");
    check(
        &format!("{REPEAT}x = repeat 3, 1 do |x|\n  x + 1\nend\nputs x"),
        "4\n",
    );
    check(&format!("{REPEAT}puts repeat(3, 1) {{ |_| 5 }}"), "5\n");
}

#[test]
fn block_without_result() {
    check(
        "def f(&block : Int -> nil)\n  puts (try block.call(1)) == nil\nend\nf { |n| 5 }",
        "true\n",
    );
    check_dynamic(
        "def f(&block)\n  puts [try block.call(1)]\nend\nf { |_| }",
        "[nil]\n",
    );
}

#[test]
fn block_without_type() {
    let f = "def f(&block)\n  try block.call(1)\nend\n";
    check_dynamic(&format!("{f}f {{ |a| puts a }}"), "1\n");
    check_panic(
        &format!("{f}f {{ |a, b| a }}"),
        "block.call(1)",
        "CallError: the block expects arguments: 2, got: 1",
    );
}

#[test]
fn block_with_several_parameters() {
    check(
        "def f(&block : (Int, Int) -> Int) : Int\n  try block.call(5, 3)\nend\n\
         puts f { |a, b| a - b }",
        "2\n",
    );
}

#[test]
fn block_called_from_another_block() {
    let call = "try items.each { |n| try block.call(n) }";
    let source = format!(
        "def f(items : Array(Int), &block : Int -> nil)\n  {call}\nend\n\
         total = 0\nf([1, 2]) {{ |n| total += n }}\nputs total"
    );
    check(&source, "3\n");
}

#[test]
fn block_changes_outer_variables() {
    check(
        "total = 0\n[5, 2, 8, 1].each { |n| total += n }\nputs total",
        "16\n",
    );
    check(
        "def f : Int
  total = 0
  [1, 2].each do |a|
    [10, 20].each { |b| total += a * b }
  end
  total
end
puts f",
        "90\n",
    );
}

#[test]
fn variables_are_new_in_every_call() {
    check(
        "[1, 2].each do |n|\n  row : Array(Int) = []\n  row << n\n  puts row\nend",
        "[1]\n[2]\n",
    );
    check(
        "items = [1, 2]\nitems.each do |n|\n  n += 1\n  puts n\nend\nputs items",
        "2\n3\n[1, 2]\n",
    );
}

#[test]
fn recursion_does_not_mix_variables() {
    let source = "def f(depth : Int) : Int
  total = depth
  [1, 2].each do |n|
    if depth > 0
      inner = f(depth - 1)
      total += inner
    end
    total += n
  end
  total
end
puts f(0)
puts f(1)
puts f(2)";
    // f(0) = 0 + 3, f(1) = 1 + 2 * 3 + 3, f(2) = 2 + 2 * 10 + 3.
    check(source, "3\n10\n25\n");
}

#[test]
fn block_passed_down_the_recursion() {
    let source = "def f(depth : Int, &block : Int -> nil)
  try block.call(depth)
  try f(depth - 1) { |n| try block.call(n * 10) } if depth > 0
end
f(2) { |n| puts n }";
    check(source, "2\n10\n0\n");
}

#[test]
fn next_in_a_block() {
    check(
        "puts [1, -2].map { |n|\n  next 0 if n < 0\n  n * 2\n}",
        "[2, 0]\n",
    );
    check(
        "[1, 2, 3].each do |n|\n  next if n == 2\n  puts n\nend",
        "1\n3\n",
    );
    check("puts [1].map { |n| next }", "[nil]\n");
}

#[test]
fn break_in_a_block() {
    check(
        "x = [1, 2, 3].map { |n| break }\nputs [x]\nputs \"next\"",
        "[nil]\nnext\n",
    );
    check(
        &format!("{REPEAT}puts repeat(3, 1) {{ |x| break 7 }}"),
        "7\n",
    );
    check(
        "def f(&block : Int -> nil)
  try [1, 2].each { |n| try block.call(n) }
  puts \"rest\"
end
x = f { |n| break n * 5 }
puts x",
        "5\n",
    );
}

#[test]
fn break_with_loops_and_blocks() {
    check(
        "[1, 2].each do |n|\n  while true\n    break\n  end\n  puts n\nend",
        "1\n2\n",
    );
    check(
        "a = 0
while a < 2
  a += 1
  [1, 2].each do |n|
    break if n == 2
    puts a * 10 + n
  end
end",
        "11\n21\n",
    );
}

#[test]
fn return_in_a_block() {
    let first_big = "def first_big(items : Array(Int)) : Int?
  items.each { |n|
    puts n
    return n if n > 100
  }
  nil
end
";
    check(
        &format!("{first_big}puts first_big([1, 200, 300]) == 200"),
        "1\n200\ntrue\n",
    );
    check(&format!("{first_big}puts [first_big([1])]"), "1\n[nil]\n");
    check(
        "def f : Int
  [1, 2].each do |a|
    [1, 2].each { |b| return a * 10 + b if b == 2 }
    puts \"rest\"
  end
  0
end
puts f",
        "12\n",
    );
    // Another function called the block, `return` passes through it too.
    check(
        &format!("{REPEAT}def f : Int\n  repeat(3, 1) {{ |x| return 9 }}\n  0\nend\nputs f"),
        "9\n",
    );
}

#[test]
fn loops() {
    check(
        "n = 0\nloop do\n  n += 1\n  break if n == 3\nend\nputs n",
        "3\n",
    );
    check("found = loop do\n  break 7\nend\nputs found", "7\n");
    check("found = loop { break }\nputs found == nil", "true\n");
    check(
        "n = 0\nloop do\n  n += 1\n  next if n < 3\n  puts n\n  break\nend",
        "3\n",
    );
    check("def f : Int\n  loop { return 5 }\nend\nputs f", "5\n");
}

#[test]
fn endless_recursion_through_blocks() {
    let message = "RecursionError: recursion is too deep";
    let (_, panic) = common::execute("def f\n  [1].each { |n| f }\nend\nf");
    assert_eq!(panic.unwrap().1, message.to_string());
    // The limit can also be hit inside the built-in `each`: the place is in the file anyway.
    for calls in ["f", "g", "h"] {
        let source = format!(
            "def f\n  [1].each {{ |n| f }}\nend\ndef g\n  f\nend\ndef h\n  g\nend\n{calls}"
        );
        let (place, text) = common::execute(&source).1.unwrap();
        assert_eq!(text, message.to_string());
        assert!(["f", "[1].each { |n| f }"].contains(&place), "{place}");
    }
}

// Errors of a block. `dzyga-ir` checks them before the start.

const FIND: &str = "error NotFound
  id : Int
end
def find(id : Int) : String raises NotFound
  raise NotFound.new(id: id) if id > 2
  \"user#{id}\"
end
";

#[test]
fn error_leaves_a_call_with_a_block() {
    for before in ["", "try "] {
        check(
            &format!(
                "{FIND}begin\n  puts {before}[1, 5].map {{ |id| {before}find(id) }}\n\
                 rescue e : NotFound\n  puts e.id\nend"
            ),
            "5\n",
        );
    }
    // `do ... end`.
    check(
        &format!("{FIND}try [1, 2].each do |id|\n  puts try find(id)\nend"),
        "user1\nuser2\n",
    );
    // `rescue` after the call.
    check(
        &format!("{FIND}names = [1, 5].map {{ |id| try find(id) }} rescue []\nputs names"),
        "[]\n",
    );
    // `loop`.
    check(
        &format!("{FIND}try loop do\n  puts try find(1)\n  break\nend"),
        "user1\n",
    );
}

// Some of the errors.
#[test]
fn rescue_in_a_block_may_miss_an_error() {
    check(
        &format!(
            "{FIND}error Invalid
end
def load(id : Int) : String raises NotFound, Invalid
  raise Invalid.new if id == 0
  try find(id)
end
begin
  [5, 0].map do |id|
    try load(id)
  rescue NotFound
    puts \"no\"
  end
rescue Invalid
  puts \"Invalid\"
end"
        ),
        "no\nInvalid\n",
    );
}

// `rescue` on the same line.
#[test]
fn block_call_with_rescue() {
    check(
        &format!(
            "{FIND}def f(&block : Int -> Int) : Int\n  value = block.call(1) rescue 0\n  value\nend\n\
             puts try f {{ |n| raise NotFound.new(id: n) }}"
        ),
        "0\n",
    );
}

// `&:name` instead of a block

const USER: &str = "class User
  name : String
  def greeting : String
    \"Hello, #{name}!\"
  end
  private def secret : Int
    name.size
  end
  def secrets(users : Array(User)) : Array(Int)
    users.map(&:secret)
  end
end
users = [User.new(name: \"Anya\"), User.new(name: \"Boris\")]
";

#[test]
fn method_name_reads_a_field_or_calls_a_method() {
    check(
        &format!("{USER}puts users.map(&:name)\nputs users.map(&:greeting)"),
        "[\"Anya\", \"Boris\"]\n[\"Hello, Anya!\", \"Hello, Boris!\"]\n",
    );
    check("puts [\" a \", \"b\"].map(&:strip)", "[\"a\", \"b\"]\n");
    check("puts [[1], [], [2, 3]].select(&:empty?)", "[[]]\n");
    check("names = [1, -2].map &:abs\nputs names", "[1, 2]\n");
    check("puts Set[1, 2].each(&:to_s)", "Set[1, 2]\n");
}

#[test]
fn method_name_of_a_child() {
    let animals = "class Animal
  def sound : String
    \"\"
  end
end
class Dog < Animal
  def sound : String
    \"woof\"
  end
end
class Cat < Animal
  def sound : String
    \"meow\"
  end
end
";
    check(
        &format!("{animals}all : Array(Animal) = [Dog.new, Cat.new]\nputs all.map(&:sound)"),
        "[\"woof\", \"meow\"]\n",
    );
}

#[test]
fn method_name_for_own_functions() {
    check(&format!("{REPEAT}puts repeat(1, -5, &:abs)"), "5\n");
    check(&format!("{REPEAT}x = repeat 1, -5, &:abs\nputs x"), "5\n");
    check(
        "def f(&block : Int -> nil)\n  try block.call(-5)\nend
def g(&block : Int -> nil) : Int?\n  try block.call(-5)\nend
f(&:abs)\nputs [g(&:abs)]",
        "[nil]\n",
    );
    let class = "class A
  n : Int
  def self.twice(&block : Int -> Int) : Int
    try block.call(-2)
  end
  def own(&block : Int -> Int) : Int
    try block.call(n)
  end
end
";
    check(
        &format!("{class}puts A.twice(&:abs), A.new(n: -3).own(&:abs)"),
        "2\n3\n",
    );
}

#[test]
fn method_name_in_super_lambda_and_method() {
    check(
        "class A
  def f(&block : Int -> Int) : Int
    try block.call(-5)
  end
end
class B < A
  def f(&block : Int -> Int) : Int
    super(&:abs) + (try block.call(1))
  end
end
puts B.new.f { |n| n * 10 }",
        "15\n",
    );
    check(
        &format!("{USER}f = ->() {{ users.map(&:name) }}\nputs f.call"),
        "[\"Anya\", \"Boris\"]\n",
    );
    check(
        &format!(
            "{USER}def names(all : Array(User)) : Array(String)\n  all.map(&:name)\nend\nputs names(users)"
        ),
        "[\"Anya\", \"Boris\"]\n",
    );
    check(
        "puts [[1, -2], [-3]].map { |a| a.map(&:abs) }",
        "[[1, 2], [3]]\n",
    );
}

#[test]
fn method_name_with_a_bang() {
    check("puts [\"1\", \"20\"].map(&:to_i!)", "[1, 20]\n");
    check_panic(
        "[\"1\", \"a\"].map(&:to_i!)",
        "&:to_i!",
        "ParseError: `to_i!` got `nil` instead of a value",
    );
}

#[test]
fn method_name_calls_lambdas() {
    check(
        "handlers = [->() { 1 }, ->() { 2 }]\nputs handlers.map(&:call)",
        "[1, 2]\n",
    );
}

#[test]
fn method_name_and_private() {
    check(&format!("{USER}puts users[0].secrets(users)"), "[4, 5]\n");
    check_panic(
        &format!("{USER}users.map(&:secret)"),
        "&:secret",
        "NoMethodError: `secret` is a `private` method of class `User`, it cannot be called from outside",
    );
}

#[test]
fn method_name_gets_a_copy_of_a_structure() {
    let point = "struct Point
  x : Int
  def move
    self.x = 9
  end
end
points = [Point.new(x: 1)]
";
    for call in ["&:move", "{ |p| p.move }"] {
        let call = match call.strip_prefix('&') {
            Some(_) => format!("points.each({call})"),
            None => format!("points.each {call}"),
        };
        check(&format!("{point}{call}\nputs points[0].x"), "1\n");
    }
}

#[test]
fn error_from_a_method_name() {
    check(
        "error NotFound
end
class Page
  def load raises NotFound
    raise NotFound.new
  end
end
pages = [Page.new]
begin
  pages.each(&:load)
rescue NotFound
  puts \"no\"
end",
        "no\n",
    );
}

#[test]
fn wrong_method_names() {
    check_panic(
        "[1].map(&:nope)",
        "&:nope",
        "NoMethodError: `Int` has no method `nope`",
    );
    check_panic(
        "[\"a\", nil].map(&:size)",
        "&:size",
        "NoMethodError: `nil` has no method `size`",
    );
    check_panic(
        "[[1]].map(&:include?)",
        "&:include?",
        "CallError: method `include?` takes one argument",
    );
    check_panic(
        "[[1]].map(&:map)",
        "&:map",
        "CallError: method `map` needs a block",
    );
    check_panic(
        "{\"a\" => 1}.each(&:size)",
        "{\"a\" => 1}.each(&:size)",
        "CallError: the block for `each` must have parameters: 2, got: 1. \
         `Hash` gives a key and a value: `|key, value|`",
    );
    check_panic(
        "name = :size\n[[1]].map(&name)",
        "[[1]].map(&name)",
        "TypeError: expected a lambda after `&`, found `Symbol`",
    );
}
