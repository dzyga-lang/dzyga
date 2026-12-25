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
