//! The mixin `Enumerable` and its methods for own types, arrays, `Set` and ranges.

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

#[track_caller]
fn check_panic(source: &str, place: &str, message: &str) {
    is_ordinary(source);
    common::check_panic(source, place, message);
}

const PLAYLIST: &str = "struct Song
  title : String
  minutes : Int
end
class Playlist
  include Enumerable(Song)
  private songs : Array(Song) = []
  def <<(song : Song) : Playlist
    songs << song
    self
  end
  def each(&block : Song -> nil)
    try songs.each { |song| try block.call(song) }
  end
end
list = Playlist.new
list << Song.new(title: \"Rain\", minutes: 3)
list << Song.new(title: \"Road\", minutes: 7)
list << Song.new(title: \"River\", minutes: 4)
";

fn playlist(code: &str) -> String {
    format!("{PLAYLIST}{code}")
}

// `Enumerable`

#[test]
fn own_class() {
    check_both(
        &playlist("puts list.map(&:title)"),
        "[\"Rain\", \"Road\", \"River\"]\n",
    );
}

#[test]
fn every_method_of_an_own_class() {
    let code = "def titles(songs : Array(Song)) : Array(String)
  songs.map(&:title)
end
puts titles(list.select { |s| s.minutes > 3 }), titles(list.reject { |s| s.minutes > 3 })
puts list.find { |s| s.minutes > 3 }?.title, list.count { |s| s.minutes > 3 }
puts list.any? { |s| s.minutes > 6 }, list.all? { |s| s.minutes > 6 }, list.none? { |s| s.minutes > 7 }
puts list.include?(Song.new(title: \"Rain\", minutes: 3)), list.first?.title, list.first!.title
puts titles(list.to_a), list.reduce(0) { |sum, s| sum + s.minutes }
puts list.flat_map { |s| [s.minutes, s.title.size] }
list.each_with_index { |s, i| puts \"#{i} #{s.title}\" }
list.each_slice(2) { |part| puts part.size }
puts list.group_by { |s| s.minutes > 3 }.keys
long, short = list.partition { |s| s.minutes > 3 }
puts titles(long), titles(short), titles(list.sort_by(&:minutes))
puts list.max_by(&:minutes)?.title, list.min_by!(&:title).title";
    check(
        &playlist(code),
        "[\"Road\", \"River\"]
[\"Rain\"]
Road
2
true
false
true
true
Rain
Rain
[\"Rain\", \"Road\", \"River\"]
14
[3, 4, 7, 4, 4, 5]
0 Rain
1 Road
2 River
2
1
[false, true]
[\"Road\", \"River\"]
[\"Rain\"]
[\"Rain\", \"River\", \"Road\"]
Road
Rain
",
    );
}

#[test]
fn numbers_in_an_own_class() {
    let class = |ty: &str, items: &str| {
        format!(
            "class Bag\n  include Enumerable({ty})\n  def each(&block : {ty} -> nil)\n    \
             try {items}.each {{ |n| try block.call(n) }}\n  end\nend\nbag = Bag.new\n"
        )
    };
    let code = class("Int", "[3, 1, 2]") + "puts bag.sum, bag.sort, bag.max, bag.min, bag.max!";
    check_both(&code, "6\n[1, 2, 3]\n3\n1\n3\n");
    let empty = class("Float", "[1.5].select { |x| x > 2.0 }");
    let code = empty + "puts bag.sum, bag.max, bag.sort, bag.first";
    check(&code, "0.0\n\n[]\n\n");
}

#[test]
fn methods_inside_the_class() {
    let class = PLAYLIST.replacen(
        "  def each(",
        "  def names : Array(String)
    map(&:title)
  end
  def long : Int
    self.select { |s| s.minutes > 3 }.size
  end
  def total : Int
    reduce(0) { |sum, s| sum + s.minutes }
  end
  def each(",
        1,
    );
    let code = class + "puts list.names, list.long, list.total";
    check_both(&code, "[\"Rain\", \"Road\", \"River\"]\n2\n14\n");
}

#[test]
fn own_method() {
    let own = |body: &str| {
        let count = format!("  def count(&block : Song -> Bool) : Int\n    {body}\n  end\n");
        PLAYLIST.replacen("  def each(", &(count + "  def each("), 1)
    };
    check_both(
        &format!("{}puts list.count {{ |s| true }}", own("5")),
        "5\n",
    );
    let code = own("(try super) + 10") + "puts list.count { |s| s.minutes > 3 }";
    let code = code.replace("(try super)", "super");
    check(&code, "12\n");
}

#[test]
fn class_with_parameters_of_types() {
    check(
        "class Pile(T)
  include Enumerable(T)
  private items : Array(T) = []
  def add(item : T)
    items << item
  end
  def each(&block : T -> nil)
    try items.each { |item| try block.call(item) }
  end
end
pile = Pile(String).new
pile.add(\"bb\")
pile.add(\"a\")
puts pile.sort, pile.map(&:size), pile.max!.size",
        "[\"a\", \"bb\"]\n[2, 1]\n2\n",
    );
}

#[test]
fn child_and_another_mixin() {
    check(
        "mixin Numbers
  include Enumerable(Int)
  def twice : Array(Int)
    map { |n| n * 2 }
  end
end
class Parent
  include Numbers
  def each(&block : Int -> nil)
    try [1, 2].each { |n| try block.call(n) }
  end
end
class Child < Parent
end
puts Child.new.twice, Child.new.reject { |n| n == 1 }",
        "[2, 4]\n[2]\n",
    );
}

// Search

#[test]
fn choosing() {
    check_both(
        "items = [1, 2, 3, 4]
puts items.reject { |n| n > 2 }, items.find { |n| n > 2 }, items.find { |n| n > 9 }
puts items.count { |n| n > 1 }",
        "[1, 2]\n3\n\n3\n",
    );
}

#[test]
fn empty_collection() {
    check_both(
        "items : Array(Int) = []
puts items.any? { |n| puts n; true }, items.all? { |n| puts n; false }
puts items.none? { |n| puts n; true }"
            .replace("puts n; ", "")
            .as_str(),
        "false\ntrue\ntrue\n",
    );
    check_both(
        "items : Array(Int) = []\nitems.all? do |n|\n  puts n\n  false\nend\nputs 1",
        "1\n",
    );
}

#[test]
fn no_extra_calls() {
    for name in ["find", "any?"] {
        let code = format!("[1, 2, 3].{name} do |n|\n  puts n\n  n == 2\nend");
        check_both(&code, "1\n2\n");
    }
}

#[test]
fn first_with_a_number() {
    check_both(
        &playlist("puts list.first(2).size, list.first(9).size, list.first(0).size"),
        "2\n3\n0\n",
    );
    check_both("puts [5, 2, 8].first(2), [5].first(3)", "[5, 2]\n[5]\n");
}

#[test]
fn negative_number() {
    let message = "CallError: `first(-1)`: the number of elements cannot be negative";
    for code in ["[1].first(-1)", "(1..).first(-1)", "Set[1].first(-1)"] {
        check_panic(code, code, message);
    }
}

#[test]
fn new_array() {
    check_both(
        "items = [1]\ncopy = items.to_a\ncopy << 2\nputs items, copy",
        "[1]\n[1, 2]\n",
    );
}

// Building

#[test]
fn reduce() {
    check_both(
        "items : Array(Int) = []
puts [1, 2, 3].reduce(10) { |sum, n| sum + n }, items.reduce(10) { |sum, n| sum + n }",
        "16\n10\n",
    );
}

#[test]
fn reduce_without_a_start() {
    let code = "[1, 2].reduce { |sum, n| sum + n }";
    check_dynamic_panic(code, code, &["`reduce`", "a value to start with"]);
}

#[test]
fn flat_map() {
    check_both(
        "puts [1, 2].flat_map { |n| [n, n * 10] }",
        "[1, 10, 2, 20]\n",
    );
    let code = "[1].flat_map { |n| n }";
    check_dynamic_panic(code, code, &["`flat_map`", "`Int`"]);
}

#[test]
fn parts() {
    check_both(
        "(1..5).each_slice(2) { |part| puts part }",
        "[1, 2]\n[3, 4]\n[5]\n",
    );
    check("puts [1].each_slice(3) { |part| part }", "[1]\n");
}

#[test]
fn wrong_size_of_a_part() {
    let code = "[1].each_slice(0) { |part| puts part }";
    let message = "CallError: `each_slice(0)`: the size of a part must be at least 1";
    check_panic(code, code, message);
}

#[test]
fn index() {
    check_both(
        "[\"a\", \"b\"].each_with_index { |text, i| puts \"#{i} #{text}\" }",
        "0 a\n1 b\n",
    );
    check("puts [1].each_with_index { |n, i| n }", "[1]\n");
}

// Groups

#[test]
fn group_by() {
    check_both(
        "puts [\"ab\", \"c\", \"de\"].group_by { |s| s.size }",
        "{2 => [\"ab\", \"de\"], 1 => [\"c\"]}\n",
    );
}

#[test]
fn wrong_key() {
    let code = "[1].group_by { |n| [n] }";
    check_dynamic_panic(code, code, &["`Array`", "`hash`"]);
}

#[test]
fn partition() {
    check_both(
        "big, small = [5, 1, 8].partition { |n| n > 3 }\nputs big, small",
        "[5, 8]\n[1]\n",
    );
}

// Order

#[test]
fn by_answer_of_the_block() {
    check_both(
        "items = [\"ccc\", \"a\", \"bb\"]
puts items.sort_by { |s| s.size }, items.max_by { |s| s.size }, items.min_by { |s| s.size }",
        "[\"a\", \"bb\", \"ccc\"]\nccc\na\n",
    );
}

#[test]
fn equal_answers() {
    check_both(
        "items = [\"bb\", \"a\", \"cc\"]
puts items.sort_by { |s| s.size }, items.max_by { |s| s.size }, items.min_by { |s| 1 }",
        "[\"a\", \"bb\", \"cc\"]\nbb\nbb\n",
    );
}

#[test]
fn one_call_for_an_element() {
    check_both(
        "[5, 3, 4, 1, 2].sort_by do |n|\n  puts n\n  n\nend",
        "5\n3\n4\n1\n2\n",
    );
}

#[test]
fn own_order_of_answers() {
    check_both(
        "struct Level
  n : Int
  def <=>(other : Level) : Int
    other.n <=> n
  end
end
items = [2, 3, 1, 3]
puts items.sort_by { |n| Level.new(n: n) }, items.max_by { |n| Level.new(n: n) }",
        "[3, 3, 2, 1]\n1\n",
    );
}

#[test]
fn no_best_in_an_empty_collection() {
    check(
        "items : Array(Int) = []
puts items.max, items.min, items.max_by { |n| n }, items.min_by { |n| n }, (3..1).max",
        "\n\n\n\n\n",
    );
}

#[test]
fn answers_of_different_types() {
    let code = "[1, 2].max_by { |n| n == 1 ? 1 : \"a\" }";
    check_dynamic_panic(code, code, &["`Int`", "`String`"]);
}

// Built-in collections

#[test]
fn set() {
    check_both(
        "puts Set[3, 1].map { |n| n * 2 }, Set[3, 1].sort, Set[3, 1].select { |n| n > 1 }",
        "[6, 2]\n[1, 3]\n[3]\n",
    );
}

#[test]
fn range() {
    check_both(
        "puts (1..4).partition { |n| n > 2 }, (1..4).max, (1...4).max, (1..4).min, (1..3).sort",
        "([3, 4], [1, 2])\n4\n3\n1\n[1, 2, 3]\n",
    );
}

#[test]
fn range_without_an_end() {
    check_both(
        "puts (1..).find { |n| n * n > 50 }, (5..).first(2), (5..).first",
        "8\n[5, 6]\n5\n",
    );
    for name in ["max", "min", "sort"] {
        let code = format!("(1..).{name}");
        check_panic(
            &code,
            &code,
            &format!("CallError: `{name}`: range `1..` has no end"),
        );
    }
}

#[test]
fn range_without_a_start() {
    for (name, code) in [
        ("max", "(..5).max"),
        ("sort", "(..5).sort"),
        ("first", "(..5).first(2)"),
        ("first", "(..5).first(0)"),
        ("first", "(..5).first"),
        ("find", "(..5).find { |n| true }"),
        ("each_slice", "(..5).each_slice(2) { |part| puts part }"),
    ] {
        check_panic(
            code,
            code,
            &format!("CallError: `{name}`: range `..5` has no start"),
        );
    }
}

#[test]
fn mixin_as_a_type() {
    check_dynamic(
        "def kind(x) : String
  case x
    in e : Enumerable
      \"yes\"
    in _
      \"no\"
  end
end
puts kind([1]), kind(Set[1]), kind(1..2), kind({1 => 2}), kind(5)",
        "yes\nyes\nyes\nno\nno\n",
    );
    check(
        &playlist(
            "def size(items : Enumerable) : Int
  items.reduce(0) { |sum, _| sum + 1 }
end
puts try size([1]), try size(Set[1, 2]), try size(1..4), try size(list)",
        )
        .replace("try size", "size"),
        "1\n2\n4\n3\n",
    );
}

#[test]
fn adding_during_the_walk() {
    let code = "items = [1]\nitems.group_by do |x|\n  items << 1\n  x\nend";
    check_panic(
        code,
        "items << 1",
        "ChangedWhileReadError: `<<` changes the size of the array, but it is being iterated",
    );
}

// Blocks

#[test]
fn break_and_return() {
    check(
        &playlist(
            "def number(list : Playlist) : Int?
  x = list.find { |s| break nil }
  5 if x == nil
end
def part(list : Playlist) : Array(Song)?
  list.each_slice(2) { |part| return part }
  nil
end
puts number(list), (part(list) ?? []).map(&:title)",
        ),
        "5\n[\"Rain\", \"Road\"]\n",
    );
    check_dynamic(
        &playlist("x = list.group_by { |s| break 5 }\nputs x"),
        "5\n",
    );
}

#[test]
fn next_ends_one_call() {
    check_both(
        "puts [1, 2, 3].reject { |n| next true if n == 2\n n > 2 }",
        "[1]\n",
    );
}

#[test]
fn function_instead_of_a_block() {
    check(
        "big = -> (n : Int) { n > 1 }
puts [1, 2].reject(&big), [\"a\"].sort_by(&:size)",
        "[1]\n[\"a\"]\n",
    );
}

#[test]
fn error_from_a_block() {
    let code = "error NotFound
end
begin
  try list.sort_by do |s|
    raise NotFound.new if s.minutes == 7
    s.minutes
  end
rescue NotFound
  puts \"caught\"
end";
    check_both(&playlist(code), "caught\n");
}

#[test]
fn error_from_own_each() {
    check(
        "error Broken
end
class Bag
  include Enumerable(Int)
  def each(&block : Int -> nil) raises Broken
    try block.call(1)
    raise Broken.new
  end
end
begin
  puts try Bag.new.first
  puts try Bag.new.map { |n| n }
rescue Broken
  puts \"broken\"
end",
        "1\nbroken\n",
    );
}

#[test]
fn break_inside_a_method() {
    let call = "[1, \"a\"].sort_by { |x| x }";
    let code = format!("a = 1\nb = 2\nc = 3\nd = 4\ne = 5\n{call}");
    // With `# dynamic` this is line 7.
    check_dynamic_panic(&code, call, &["`Int`", "`String`"]);
    let (_, stop) = common::launch(&format!("# dynamic\n{code}"));
    let text = format!("{:?}", stop.unwrap());
    assert!(!text.contains(".dzg"), "{text}");
}

#[test]
fn place_is_the_call_even_with_own_each() {
    let code = playlist("list.sort_by { |s| s.minutes > 3 ? \"a\" : 1 }");
    let call = "list.sort_by { |s| s.minutes > 3 ? \"a\" : 1 }";
    check_dynamic_panic(&code, call, &["`Int`", "`String`"]);
    let call = "list.flat_map { |s| s.minutes }";
    check_dynamic_panic(&playlist(call), call, &["`flat_map`", "`Int`"]);
}

#[test]
fn no_block() {
    for (call, words) in [
        ("list.group_by", ["`group_by`", "needs a block"]),
        ("list.partition { 5 }", ["`partition`", "one parameter"]),
        ("list.first { |s| s }", ["`first`", "does not take a block"]),
        ("list.map(1) { |s| s }", ["`map`", "takes no arguments"]),
        ("list.first(1, 2)", ["`first`", "takes one argument"]),
        ("list.first(\"a\")", ["`first`", "expected `Int`"]),
        ("list.first(n: 1)", ["`first`", "named arguments"]),
    ] {
        check_dynamic_panic(&playlist(call), call, &words);
    }
}

/// The sum of no elements of type `Float`, and `sum` of a subclass is not lost.
#[test]
fn sum_of_floats() {
    let bag = "class Bag
  include Enumerable(Float)
  def each(&block : Float -> nil)
    nil
  end
  def total : Float
    sum
  end
  def text : String
    sum.to_s
  end
end
class Own < Bag
  def sum : Float
    -0.0
  end
end
class Super < Bag
  def sum : Float
    super - 1
  end
end
";
    for (class, expected) in [("Bag", "0.0"), ("Own", "-0.0"), ("Super", "-1.0")] {
        let code = format!(
            "{bag}def show(bag : Bag)\n  puts bag.sum, bag.sum.to_s\nend\nbag = {class}.new\n\
             puts bag.sum, bag.sum.to_s, bag.total, bag.text\nshow(bag)"
        );
        check(&code, &format!("{expected}\n").repeat(6));
    }
    let pile = "class Pile(T)
  include Enumerable(T)
  private items : Array(T) = []
  def add(item : T)
    items << item
  end
  def each(&block : T -> nil)
    try items.each { |item| try block.call(item) }
  end
end
pile = Pile(Float).new
puts pile.sum, pile.sum.to_s
pile.add(1.5)
puts pile.sum, pile.sum.to_s";
    check(pile, "0.0\n0.0\n1.5\n1.5\n");
}

// `!`, `send` and `respond_to?`

#[test]
fn bang() {
    check_both("puts (1..3).max!, Set[5].first!", "3\n5\n");
    let code = "[1].find! { |n| n > 2 }";
    check_panic(
        code,
        code,
        "PanicError: `find!` got `nil` instead of a value",
    );
}

#[test]
fn call_by_name() {
    check_dynamic(
        &playlist(
            "puts list.send(:map) { |s| s.title }, list.send(:first, 2).size
puts list.respond_to?(:group_by), list.respond_to?(:first!), list.respond_to?(:map!)
puts [1].respond_to?(:partition), {1 => 2}.respond_to?(:partition), \"a\".respond_to?(:sort_by)",
        ),
        "[\"Rain\", \"Road\", \"River\"]\n2\ntrue\ntrue\nfalse\ntrue\nfalse\nfalse\n",
    );
}
