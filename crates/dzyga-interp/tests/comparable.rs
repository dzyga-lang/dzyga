//! The mixin `Comparable`, `max` and `min`, own `<=>` in `sort`.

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

#[track_caller]
fn check_panic(source: &str, place: &str, message: &str) {
    is_ordinary(source);
    common::check_panic(source, place, message);
}

const VERSION: &str = "struct Version
  include Comparable
  major : Int
  name : String = \"\"
  def <=>(other : Version) : Int
    major <=> other.major
  end
  def to_s : String
    \"#{major}#{name}\"
  end
end
def v(major : Int, name : String = \"\") : Version
  Version.new(major: major, name: name)
end
";

const LATER: &str = "def later?(a : Comparable, b : Comparable) : Bool
  a > b
end
";

/// A class with this body of `<=>`.
fn task(body: &str) -> String {
    format!("class Task\n  id : Int\n  def <=>(other : Task) : Int\n{body}\n  end\nend\n")
}

// `Comparable`

#[test]
fn own_order() {
    check(
        &format!("{VERSION}puts v(1) < v(2), v(1) >= v(2)"),
        "true\nfalse\n",
    );
}

#[test]
fn order_from_a_parent_and_a_mixin() {
    let order = "  def <=>(other : Base) : Int\n    id <=> other.id\n  end\n";
    let user =
        "class User < Base\n  include Comparable\nend\nputs User.new(id: 1) < User.new(id: 2)";
    check(
        &format!("class Base\n  id : Int\n{order}end\n{user}"),
        "true\n",
    );
    let source = "mixin Ordered\n  def <=>(other : Comparable) : Int\n    0\n  end\nend\n\
                  class User\n  include Ordered\n  include Comparable\nend\nputs User.new <= User.new";
    check(source, "true\n");
}

#[test]
fn type_of_a_parameter() {
    let calls = "puts later?(v(2), v(1)), later?(2, 1), later?(\"a\", \"b\"), later?(1, 1.5)";
    check(
        &format!("{VERSION}{LATER}{calls}"),
        "true\ntrue\nfalse\nfalse\n",
    );
}

/// Both values have the mixin, but they are of different types.
#[test]
fn different_types_with_an_order() {
    let start = format!("{VERSION}{LATER}{}", task("    0"));
    let start = start.replace("class Task\n", "class Task\n  include Comparable\n");
    for (call, message) in [
        (
            "later?(1, \"a\")",
            "TypeError: `>` does not work with `Int` and `String`",
        ),
        (
            "later?(1, v(1))",
            "TypeError: `>` does not work with `Int` and `Version`",
        ),
        (
            "later?(v(1), 2)",
            "TypeError: argument `other` of `<=>` of struct `Version`: expected Version, got Int 2",
        ),
        (
            "later?(Task.new(id: 1), v(1))",
            "TypeError: argument `other` of `<=>` of class `Task`: expected Task, got Version",
        ),
    ] {
        check_panic(&format!("{start}{call}"), "a > b", message);
    }
    let compare = "def order(a : Comparable, b : Comparable) : Int\n  a <=> b\nend\norder(v(1), 2)";
    check_panic(
        &format!("{VERSION}{compare}"),
        "a <=> b",
        "TypeError: argument `other` of `<=>` of struct `Version`: expected Version, got Int 2",
    );
}

/// A subclass fits its parent with types in parentheses.
#[test]
fn order_of_a_class_with_types() {
    let source = "class Box(T)\n  value : T\n  n : Int\n  def <=>(other : Box(T)) : Int\n    \
                  n <=> other.n\n  end\nend\nclass IntBox < Box(Int)\nend\n\
                  a = Box(Int).new(value: 1, n: 1)\nb = IntBox.new(value: 1, n: 2)\n\
                  items : Array(Box(Int)) = [b, a]\nputs a < b, items.sort[0].n, items.max!.n";
    check(source, "true\n1\n2\n");
}

/// The language never says that a number is just not equal to a string.
#[test]
fn equality_of_different_types() {
    let start = format!("{VERSION}a : Comparable = 5\n");
    for (value, name) in [("\"a\"", "String"), ("v(5)", "Version")] {
        let source = format!("{start}b : Comparable = {value}\na == b");
        check_panic(
            &source,
            "a == b",
            &format!("TypeError: `==` does not work with `Int` and `{name}`"),
        );
    }
}

#[test]
fn builtin_types_in_a_branch() {
    let show = "def show(x)\n  case x\n  in c : Comparable\n    puts \"yes\"\n  in _\n    puts \"no\"\n  end\nend\n";
    check_dynamic(
        &format!("{show}show(5)\nshow(1.5)\nshow(\"a\")\nshow(true)\nshow(nil)\nshow([1])"),
        "yes\nyes\nyes\nno\nno\nno\n",
    );
}

#[test]
fn own_type_in_a_branch() {
    let show = "def show(x : Comparable) : String\n  case x\n  in Version(major:)\n    \"version #{major}\"\n  \
                in t : Task\n    \"task\"\n  in _\n    \"other\"\n  end\nend\n";
    let task = task("    0").replace("class Task\n", "class Task\n  include Comparable\n");
    check(
        &format!(
            "{VERSION}{task}{show}puts show(v(2)), show(Task.new(id: 1)), show(5), show(\"a\")"
        ),
        "version 2\ntask\nother\nother\n",
    );
}

#[test]
fn equality() {
    let source = "x : Comparable = 5\ny : Comparable = \"a\"\nputs x == 5, 6 == x, y == \"a\", x == x\n\
                  ages : Hash(Comparable, Int) = {1 => 2}\nputs ages[1]";
    check(source, "true\nfalse\ntrue\ntrue\n2\n");
}

// The name

#[test]
fn own_mixin() {
    let own = "mixin Comparable\n  def same?(other : Int) : Bool\n    other == 1\n  end\nend\n";
    check(
        &format!("{own}class User\n  include Comparable\nend\nputs User.new.same?(1)"),
        "true\n",
    );
}

#[test]
fn own_name_in_a_module() {
    let shop = "module Shop\n  class Comparable\n    name : String\n  end\n  \
                def make : Comparable\n    Comparable.new(name: \"own\")\n  end\nend\n";
    check(
        &format!("{shop}{VERSION}{LATER}puts later?(v(2), v(1)), Shop.make.name"),
        "true\nown\n",
    );
}

// `max` and `min`

#[test]
fn largest_and_smallest() {
    check(
        "puts [3, 1, 2].max, [3, 1, 2].min, [\"b\", \"a\"].min, [1.5, 2.0].max, [3, 1].max!, [3, 1].min!",
        "3\n1\na\n2.0\n3\n1\n",
    );
    check(
        "items = [3, 1, 2]\nitems.max\nitems.min\nputs items",
        "[3, 1, 2]\n",
    );
}

#[test]
fn empty_array() {
    let source = "items : Array(Int) = []\nputs items.max, items.min\nitems.max!";
    let (output, stop) = common::execute(source);
    assert_eq!(output, "\n\n");
    let (place, message) = stop.unwrap();
    assert_eq!(place, "items.max!");
    assert!(message.contains("`max!`"), "{message}");
}

#[test]
fn first_of_equal_ones() {
    let items = "items = [v(1), v(2, \"a\"), v(2, \"b\"), v(1, \"c\")]\n";
    check(
        &format!("{VERSION}{items}puts items.max, items.min"),
        "2a\n1\n",
    );
}

/// A struct from an array is a copy, an object is the same one.
#[test]
fn copy_of_the_largest_one() {
    let point =
        "struct Point\n  x : Int\n  def <=>(other : Point) : Int\n    x <=> other.x\n  end\nend\n";
    let source = format!(
        "{point}items = [Point.new(x: 1), Point.new(x: 2)]\nbest = items.max!\nbest.x = 7\n\
         one = [Point.new(x: 1)]\nleast = one.min!\nleast.x = 7\nputs items[1].x, one[0].x"
    );
    check(&source, "2\n1\n");
}

#[test]
fn one_element() {
    let user = "class User\n  name : String\nend\n";
    check_dynamic(
        &format!("{user}puts [User.new(name: \"Anya\")].max.name"),
        "Anya\n",
    );
    // It is sorted too.
    check_dynamic(
        &format!("{user}puts [User.new(name: \"Anya\")].sort[0].name"),
        "Anya\n",
    );
    check(
        &format!("{VERSION}one = [v(1)]\nputs one.sort_in_place, one.sort, one.max"),
        "[1]\n[1]\n1\n",
    );
}

#[test]
fn different_types() {
    for method in ["max", "min", "sort"] {
        let code = format!("[1, \"a\"].{method}");
        check_dynamic_panic(&code, &code, &["`Int`", "`String`"]);
    }
}

// Own `<=>` in `sort`

#[test]
fn sorting() {
    let items = "items = [v(2), v(1, \"a\"), v(3), v(1, \"b\")]\n";
    check(
        &format!(
            "{VERSION}{items}puts items.sort\nputs items\nputs items.sort_in_place\nputs items"
        ),
        "[1a, 1b, 2, 3]\n[2, 1a, 3, 1b]\n[1a, 1b, 2, 3]\n[1a, 1b, 2, 3]\n",
    );
    // `include` is not needed.
    let source = format!(
        "{}puts [Task.new(id: 2), Task.new(id: 1)].sort.map {{ |t| t.id }}",
        task("    id <=> other.id")
    );
    check(&source, "[1, 2]\n");
}

/// The same as sorting pairs of numbers in Rust, for every length.
#[test]
fn long_arrays() {
    for size in (0..40).chain([100, 1000]) {
        let ids = (0..size).map(|i| (i * 7919 + 13) % 17);
        let mut expected: Vec<(i32, i32)> = ids.zip(0..).collect();
        let pairs: Vec<String> = expected
            .iter()
            .map(|(major, place)| format!("v({major}, \"-{place}\")"))
            .collect();
        expected.sort_by_key(|(major, _)| *major);
        let expected: Vec<String> = expected.iter().map(|(a, b)| format!("{a}-{b}")).collect();
        let source = format!(
            "{VERSION}items : Array(Version) = [{}]\nputs items.sort",
            pairs.join(", ")
        );
        check(&source, &format!("[{}]\n", expected.join(", ")));
    }
}

#[test]
fn no_order() {
    let user = "class User\nend\n";
    for method in ["sort", "sort_in_place", "max", "min"] {
        let code = format!("[User.new, User.new].{method}");
        check_dynamic_panic(&format!("{user}{code}"), &code, &["`<`", "`User`"]);
    }
}

#[test]
fn panic_inside() {
    let body = "    count.calls += 1\n    1 / (3 - count.calls)";
    let source = format!(
        "class Count\n  writable calls : Int = 0\nend\nclass Task\n  count : Count\n  \
         def <=>(other : Task) : Int\n{body}\n  end\nend\ncount = Count.new\n\
         items = (1..10).map {{ |n| Task.new(count: count) }}\nitems.sort_in_place"
    );
    check_panic(
        &source,
        "1 / (3 - count.calls)",
        "ZeroDivisionError: division by zero",
    );
}

#[test]
fn caught_error() {
    let source = "error Bad\nend\nclass Task\n  id : Int\n  def <=>(other : Task) : Int\n    \
                  raise Bad.new(message: \"no\") if id == 1\n    id <=> other.id\n  end\nend\n\
                  items = [Task.new(id: 3), Task.new(id: 2), Task.new(id: 1)]\n\
                  begin\n  items.sort_in_place\nrescue e : Bad\n  puts e.message\nend\n\
                  puts items.map { |t| t.id }\nitems << Task.new(id: 5)\nputs items.size";
    check_dynamic(source, "no\n[3, 2, 1]\n4\n");
}

#[test]
fn array_is_changed() {
    let source = "class Owner\n  items : Array(Task) = []\nend\nclass Task\n  owner : Owner\n  \
                  def <=>(other : Task) : Int\n    owner.items << self\n    0\n  end\nend\n\
                  owner = Owner.new\nowner.items << Task.new(owner: owner) << Task.new(owner: owner)\n";
    for method in ["sort", "sort_in_place", "max"] {
        let source = format!("{source}owner.items.{method}");
        is_ordinary(&source);
        let (_, stop) = common::execute(&source);
        let (place, message) = stop.unwrap();
        assert_eq!(place, "owner.items << self");
        assert!(message.contains("being iterated"), "{message}");
    }
}

#[test]
fn answers_without_an_order() {
    for answer in ["1", "-1", "0"] {
        let source = format!(
            "{}items = (1..100).map {{ |n| Task.new(id: n) }}\nids = Set[0]\n\
             items.sort.each {{ |t| ids << t.id }}\nputs ids.size, items.sort.size, items.max!.id > 0",
            task(&format!("    {answer}"))
        );
        check(&source, "101\n100\ntrue\n");
    }
}

#[test]
fn answer_of_another_type() {
    let source = "class A\n  def <=>(other : A) : Int\n    \"\"\n  end\nend\n[A.new, A.new].sort";
    check_dynamic_panic(source, "[A.new, A.new].sort", &["`<=>`", "`String`"]);
}

/// `<=>` sorts another array inside.
#[test]
fn sorting_inside_sorting() {
    let source = "class Bag\n  items : Array(Int)\n  def <=>(other : Bag) : Int\n    \
                  items.sort.first! <=> other.items.max!\n  end\nend\n\
                  puts [Bag.new(items: [9, 8]), Bag.new(items: [2, 1])].sort.map { |b| b.items }";
    check(source, "[[2, 1], [9, 8]]\n");
}
