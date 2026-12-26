//! Parameters with `borrow` get the value of the caller itself and not a copy. What is not allowed
//! is checked in `dzyga-ir`.

mod common;
use dzyga_ir::lower;
use dzyga_syntax::parse;

#[track_caller]
fn check(source: &str, expected: &str) {
    let errors = lower(&parse(source).unwrap()).type_errors;
    assert_eq!(errors, [], "{source}");
    common::check(source, expected);
}

const START: &str = "\
struct Point
  x : Int = 0
  def move(n : Int)
    x += n
  end
  def shift
    move_right(self, 2)
  end
  def push(other : borrow mut Point)
    other.x += x
  end
  def self.pull(other : borrow mut Point, by : Int = 7)
    other.x += by
  end
  def <<(other : borrow mut Point)
    other.x += 100
  end
  def [](other : borrow mut Point) : Int
    other.x += 200
    1
  end
end
struct Line
  from : Point = Point.new
  to : Point = Point.new
end
class User
  writable place : Point = Point.new
  def go
    move_right(place, 2)
    move_right(self.place, 2)
    push(place)
  end
  def push(other : borrow mut Point)
    move_right(other, 10)
  end
  def last=(other : borrow mut Point)
    other.x = 50
  end
  def -(other : borrow mut Point) : Int
    other.x += 20
  end
  def []=(index : Int, other : borrow mut Point)
    other.x += index
  end
  def set(other : borrow mut Point)
    self.last = other
  end
end
mixin Pushes
  def shove(other : borrow mut Point)
    other.x += 3
  end
end
class Pusher
  include Pushes
end
extend Int
  def onto(point : borrow mut Point)
    point.x += self
  end
end
def move_right(point : borrow mut Point, by : Int)
  point.x += by
end
";

#[track_caller]
fn check_after(code: &str, expected: &str) {
    check(&format!("{START}{code}"), expected);
}

#[test]
fn a_struct_changes_where_it_lies() {
    for (made, place) in [
        ("p = Point.new(x: 1)", "p"),
        ("points = [Point.new(x: 1)]", "points[0]"),
        ("line = Line.new(from: Point.new(x: 1))", "line.from"),
        ("lines = [Line.new(to: Point.new(x: 1))]", "lines[0].to"),
        ("user = User.new(place: Point.new(x: 1))", "user.place"),
    ] {
        check_after(
            &format!("{made}\nmove_right({place}, 2)\nputs {place}.x"),
            "3\n",
        );
        check_after(
            &format!("{made}\nmove_right(by: 2, point: {place})\nputs {place}.x"),
            "3\n",
        );
        check_after(
            &format!("{made}\nmove_right({place}, *[2])\nputs {place}.x"),
            "3\n",
        );
    }
}

#[test]
fn every_kind_of_call_gives_the_place() {
    let p = "p = Point.new(x: 1)\nq = Point.new(x: 5)\n";
    for (code, expected) in [
        ("q.push(p)", "6"),
        ("q.push(other: p)", "6"),
        ("q.push(*[], other: p)", "6"),
        ("Point.pull(p)", "8"),
        ("Point.pull(p, by: 1)", "2"),
        ("q << p", "101"),
        ("puts q[p]", "1\n201"),
        ("User.new.last = p", "50"),
        ("User.new.set(p)", "50"),
        ("User.new - p", "21"),
        ("user = User.new\nuser[7] = p", "8"),
        ("Pusher.new.shove(p)", "4"),
        ("5.onto(p)", "6"),
        (
            "def pass(x : Pushes, point : borrow mut Point)\n  x.shove(point)\nend\n\
             pass(Pusher.new, p)",
            "4",
        ),
        ("maybe : User? = User.new\nmaybe?.push(p)", "11"),
        ("[1, 2].each { |n| move_right(p, n) }", "4"),
        ("[1].each { |n| [2].each { |m| move_right(p, m) } }", "3"),
        ("further = q.push(p)", "6"),
    ] {
        check_after(&format!("{p}{code}\nputs p.x"), &format!("{expected}\n"));
    }
    check_after("p = Point.new(x: 1)\np.shift\nputs p.x", "3\n");
    check_after("user = User.new\nuser.go\nputs user.place.x", "14\n");
    check_after(
        "def twice(point : borrow mut Point)\n  move_right(point, 1)\n  point.move(1)\n  \
         [1].each { |n| point.x += n }\nend\np = Point.new\ntwice(p)\nputs p.x",
        "3\n",
    );
}

#[test]
fn a_function_with_types_in_parentheses_gets_the_place() {
    let code = "struct Pair(A)\n  left : A\nend\n\
                def set(pair : borrow mut Pair(T), value : T) forall T\n  pair.left = value\nend\n\
                pair = Pair(Int).new(left: 1)\nset(pair, 5)\nputs pair.left";
    check(code, "5\n");
}

#[test]
fn wrappers_pass_the_place_on() {
    let add = "def add(point : borrow mut Point, by : Int = 2)";
    check_after(
        &format!(
            "{add}\n  requires by > 0\n  ensures point.x > by\n  point.x += by\nend\n\
             p = Point.new(x: 1)\nadd(p)\nputs p.x"
        ),
        "3\n",
    );
    check_after(
        &format!(
            "decorator logged\n  around do |call|\n    puts \"start\"\n    try call.run\n  end\nend\n\
             @logged\n{add}\n  point.x += by\nend\np = Point.new(x: 1)\nadd(p)\nputs p.x"
        ),
        "start\n3\n",
    );
    check_after(
        "class Base\n  def add(point : borrow mut Point)\n    point.x += 1\n  end\nend\n\
         class Child < Base\n  def add(point : borrow mut Point)\n    super\n    super(point)\n  \
         end\nend\np = Point.new\nChild.new.add(p)\nputs p.x",
        "2\n",
    );
}

#[test]
fn the_other_parameters_get_copies() {
    check_after(
        "def both(a : borrow mut Point, b : Point)\n  a.x = 5\n  puts b.x\n  b.x = 7\nend\n\
         p = Point.new(x: 1)\nboth(p, p)\nputs p.x",
        "1\n5\n",
    );
    // A copy of the field and of the whole struct.
    check_after(
        "def look(line : borrow Line)\n  a = line.with\n  b = line.from\n  a.from.x = 5\n  \
         b.x = 5\nend\nline = Line.new\nlook(line)\nputs line.from.x",
        "0\n",
    );
}

/// `borrow` without `mut` does not make a copy either.
#[test]
fn reading_sees_the_struct_itself() {
    check_after(
        "def look(point : borrow Point, user : User)\n  user.place.x = 5\n  puts point.x\nend\n\
         user = User.new\nlook(user.place, user)",
        "5\n",
    );
}

#[test]
fn a_hash_and_a_set() {
    check(
        "def fill(ages : borrow mut Hash(String, Int), ids : borrow mut Set(Int))\n  \
         ages[\"b\"] = 2\n  ages.delete(\"a\")\n  ids << 5\nend\n\
         ages = {\"a\" => 1}\nids = Set[1]\nfill(ages, ids)\nputs ages, ids",
        "{\"b\" => 2}\nSet[1, 5]\n",
    );
    check(
        "def show(prices : borrow Hash(String, Float), sizes : borrow Set(Float))\n  \
         puts prices, sizes\nend\nshow({\"a\" => 1}, Set[2])\nshow({}, Set[])",
        "{\"a\" => 1.0}\nSet[2.0]\n{}\nSet[]\n",
    );
}

/// The function can throw away the collection that the struct came from.
#[test]
fn the_place_outlives_the_collection() {
    check_after(
        "class Bag\n  writable points : Array(Point) = [Point.new]\nend\n\
         def drop(point : borrow mut Point, bag : Bag)\n  bag.points = []\n  point.x = 1\n  \
         puts bag.points, point\nend\nbag = Bag.new\ndrop(bag.points[0], bag)\nputs bag.points",
        "[]\nPoint(x: 1)\n[]\n",
    );
}

/// `item` is a variable with a copy, as in `item.x += 1`.
#[test]
fn a_variable_of_a_loop_is_a_copy() {
    for change in ["item.x += 1", "move_right(item, 1)"] {
        check_after(
            &format!("items = [Point.new]\nfor item in items\n  {change}\nend\nputs items[0].x"),
            "0\n",
        );
    }
}

// One value under two names: the call itself finds out about it

const COPY: &str = "\
def copy(from : borrow Array(Int), to : borrow mut Array(Int))
  puts \"body\"
  to << from[0]
rescue e : CodeError
  puts \"inside\"
end
a = [1]
b = a
c = [1]
";

fn borrowed_twice(params: [&str; 2], function: &str, what: &str) -> String {
    let [first, second] = params;
    format!(
        "BorrowError: `{first}` and `{second}` of `{function}` are the same {what}, but one of \
         them is `borrow mut`"
    )
}

/// The program prints `output`, and then `place` gets one value twice.
#[track_caller]
fn check_twice(source: &str, output: &str, place: &str, message: &str) {
    let errors = lower(&parse(source).unwrap()).type_errors;
    assert_eq!(errors, [], "{source}");
    let expected = (output.to_string(), Some((place, message.to_string())));
    assert_eq!(common::execute(source), expected, "{source}");
}

#[test]
fn a_call_gets_one_array_under_two_names() {
    let message = borrowed_twice(["from", "to"], "copy", "array");
    check_twice(&format!("{COPY}copy(a, b)"), "", "copy(a, b)", &message);
    // Equal arrays are different.
    check(
        &format!("{COPY}copy(a, c)\nputs a, c"),
        "body\n[1]\n[1, 1]\n",
    );
    let same = "def same(x : borrow Array(Int), y : borrow Array(Int))\n  puts x == y\nend\n";
    check(&format!("{COPY}{same}same(a, b)"), "true\n");
}

#[test]
fn a_hash_and_a_set_under_two_names() {
    let start = "def merge(one : borrow Hash(String, Int), two : borrow mut Hash(String, Int))\nend\n\
                 def join(x : borrow mut Set(Int), y : borrow mut Set(Int))\nend\n\
                 h = {\"a\" => 1}\ng = h\ns = Set[1]\nt = s\nmerge({\"a\" => 1}, h)\n\
                 join(Set[1], s)\n";
    let hash = borrowed_twice(["one", "two"], "merge", "hash");
    check_twice(&format!("{start}merge(h, g)"), "", "merge(h, g)", &hash);
    let set = borrowed_twice(["x", "y"], "join", "set");
    check_twice(&format!("{start}join(s, t)"), "", "join(s, t)", &set);
}

#[test]
fn rescue_around_the_call_catches_it() {
    for error in ["BorrowError", "CodeError", "Error"] {
        check(
            &format!(
                "{COPY}begin\n  copy(a, b)\nrescue e : {error}\n  puts e.message\nend\nputs a"
            ),
            "`from` and `to` of `copy` are the same array, but one of them is `borrow mut`\n[1]\n",
        );
    }
    // No `raises` is needed.
    check(
        &format!(
            "{COPY}def go(x : Array(Int))\n  copy(x, x[0..])\n  y = x\n  copy(x, y)\nend\n\
                  puts (go(a) rescue 5)"
        ),
        "body\n5\n",
    );
}

#[test]
fn every_kind_of_call_is_checked() {
    let start = "\
struct Pen
  n : Int = 0
  def pour(from : borrow Array(Int), to : borrow mut Array(Int)) : Int
    1
  end
end
mixin Pours
  def mix(from : borrow Array(Int), to : borrow mut Array(Int))
  end
end
class Base
  def pour(from : borrow Array(Int), to : borrow mut Array(Int))
  end
end
class Jug < Base
  include Pours
  def pour(from : borrow Array(Int), to : borrow mut Array(Int))
    puts \"jug\"
  end
  def self.fill(from : borrow Array(Int), to : borrow mut Array(Int))
  end
  def []=(from : borrow Array(Int), to : borrow mut Array(Int))
  end
end
class Cup < Base
  def pour(from : borrow Array(Int), to : borrow mut Array(Int))
    super(from, to)
  end
  def twice(x : Array(Int), y : Array(Int))
    other = x
    pour(x, other)
  end
end
class Made
  n : Int
  def self.new(from : borrow Array(Int), to : borrow mut Array(Int)) : Made
    super(n: 1)
  end
end
class Guarded
  n : Int = 0
  invariant n == 0
  def pour(from : borrow Array(Int), to : borrow mut Array(Int))
  end
end
extend Int
  def pour(from : borrow Array(Int), to : borrow mut Array(Int))
  end
end
decorator loud
  around do |call|
    puts \"loud\"
    try call.run
  end
end
@loud
def wrapped(from : borrow Array(Int), to : borrow mut Array(Int))
end
def any(from : borrow Array(T), to : borrow mut Array(T)) forall T
end
def last(from : borrow Array(Int), n : Int = 1, to : borrow mut Array(Int))
end
def with(from : borrow Array(Int), to : borrow mut Array(Int), &block : Int -> nil)
end
a = [1]
b = a
c = [1]
copies = ->(x : Array(Int), y : Array(Int)) { any(x, y) }
";
    for (call, function) in [
        ("any(to: b, from: a)", "any"),
        ("any(a, *[], to: b)", "any"),
        ("last(a, to: b)", "last"),
        ("with(a, b) { |n| puts n }", "with"),
        ("Pen.new.pour(a, b)", "Pen.pour"),
        ("Jug.new.pour(a, b)", "Jug.pour"),
        ("Jug.new.mix(a, b)", "Pours.mix"),
        ("Jug.fill(a, b)", "Jug.fill"),
        ("Jug.new[a] = b", "Jug.[]="),
        ("Cup.new.pour(a, b)", "Cup.pour"),
        ("Made.new(a, b)", "Made.new"),
        ("Guarded.new.pour(a, b)", "Guarded.pour"),
        ("5.pour(a, b)", "Int.pour"),
        ("wrapped(a, b)", "wrapped"),
    ] {
        let source = format!("{start}{call}");
        let message = borrowed_twice(["from", "to"], function, "array");
        let place = call.strip_suffix(" = b").unwrap_or(call);
        check_twice(&source, "", place, &message);
        check(
            &source.replace("b = a\n", "b = [1]\n"),
            match function {
                "wrapped" => "loud\n",
                "Jug.pour" => "jug\n",
                _ => "",
            },
        );
    }
    for (code, place, function) in [
        ("[1].each { |n| any(a, b) }", "any(a, b)", "any"),
        ("copies.call(a, b)", "any(x, y)", "any"),
        ("Cup.new.twice(a, c)", "pour(x, other)", "Cup.pour"),
    ] {
        let message = borrowed_twice(["from", "to"], function, "array");
        check_twice(&format!("{start}{code}"), "", place, &message);
    }
}

#[test]
fn super_gets_one_array_twice() {
    let source = "\
class Base
  def pour(from : borrow Array(Int), to : borrow mut Array(Int))
  end
end
class Cup < Base
  other : Array(Int) = [1]
  def pour(from : borrow Array(Int), to : borrow mut Array(Int))
    puts \"cup\"
    super(other, to)
  end
end
cup = Cup.new
cup.pour([1], [2])
cup.pour([1], cup.other)";
    let message = borrowed_twice(["from", "to"], "Base.pour", "array");
    check_twice(source, "cup\ncup\n", "super(other, to)", &message);
}

#[test]
fn one_array_in_two_places() {
    let start = format!(
        "{COPY}struct Bag\n  items : Array(Int) = []\nend\nclass Box\n  items : Array(Int) = []\n\
         end\nbag = Bag.new(items: a)\nbox = Box.new(items: a)\nrows = [a]\n"
    );
    let message = borrowed_twice(["from", "to"], "copy", "array");
    for call in [
        "copy(bag.items, box.items)",
        "copy(rows[0], bag.items)",
        "copy(box.items, a)",
    ] {
        check_twice(&format!("{start}{call}"), "", call, &message);
    }
}

#[test]
fn values_by_default_are_ready_before_the_check() {
    let source = "LIST = [1]\ndef number : Int\n  puts \"number\"\n  1\nend\n\
                  def fill(to : borrow mut Array(Int), from : borrow Array(Int) = LIST, \
                  n : Int = number)\nend\nfill([1])\nfill(LIST)";
    let message = borrowed_twice(["to", "from"], "fill", "array");
    check_twice(source, "number\nnumber\n", "fill(LIST)", &message);
}

#[test]
fn it_goes_before_contracts() {
    let start = "def copy(from : borrow Array(Int), to : borrow mut Array(Int))\n  \
                 requires from.size > 5\nend\na = [1]\nb = a\n";
    let message = borrowed_twice(["from", "to"], "copy", "array");
    check_twice(&format!("{start}copy(a, b)"), "", "copy(a, b)", &message);
}

#[test]
fn an_actor_goes_on_after_it() {
    let source = format!(
        "{COPY}actor Store\n  items : Array(Int) = [1]\n  def add : Int\n    other = items\n    \
         copy(items, other)\n    1\n  rescue BorrowError\n    items.size\n  end\n  def fall : Int\n    \
         other = items\n    copy(items, other)\n    1\n  end\nend\ns = Store.spawn\nputs s.add\n\
         begin\n  puts s.fall\nrescue ActorDown\n  puts \"down\"\nend"
    );
    check(&source, "1\ndown\n");
}

#[test]
fn other_ways_to_the_array_are_not_checked() {
    let start = "\
struct Bag
  items : Array(Int) = []
end
def both(x : borrow mut Array(Int), y : Array(Int))
  x << 5
  puts y
end
def plain(x : Array(Int), y : Array(Int))
  x << 6
  puts y
end
def add(bag : borrow Bag, to : borrow mut Array(Int))
  to << 7
  puts bag.items
end
def fill(to : borrow mut Array(Int), &block : () -> Int)
  to << 8
  puts (try block.call)
end
extend Array
  def pour(to : borrow mut Array(Int))
    to << self.size
  end
end
a = [1]
b = a
";
    for (code, expected) in [
        ("both(a, b)", "[1, 5]\n"),
        ("plain(a, b)", "[1, 6]\n"),
        ("plain(a, a)", "[1, 6]\n"),
        ("add(Bag.new(items: a), b)", "[1, 7]\n"),
        ("fill(a) { b.size }", "2\n"),
        ("a.pour(b)\nputs a", "[1, 1]\n"),
    ] {
        check(&format!("{start}{code}"), expected);
    }
}

#[test]
fn a_slice_is_another_array() {
    check(&format!("{COPY}copy(a[0..], a)\nputs a"), "body\n[1, 1]\n");
}
