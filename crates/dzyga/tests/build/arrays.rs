//! Arrays.

use super::*;

const ARRAYS: &str = "\
struct Point
  x : Int = 0
  y : Int = 0
  def move(n : Int)
    x += n
  end
  def move_by(all : borrow Array(Point))
    x += all.size
  end
  def move_twice(n : Int)
    self.move(n)
  end
  def sum(n : Int) : Int
    x + n
  end
  def look(all : borrow mut Array(Point)) : Int
    x
  end
  def <<(all : borrow mut Array(Point)) : Int
    x
  end
  def +(all : borrow mut Array(Point)) : Int
    x
  end
  def [](all : borrow mut Array(Point)) : Int
    x
  end
end
struct Line
  from : Point = Point.new
  def fix(n : Int)
    from.move(n)
  end
end
def total(items : borrow Array(Int)) : Int
  items.size
end
def reset(items : borrow mut Array(Int))
  items << 5
end
def use(items : borrow Array(Int), n : Int)
end
def copy(from : borrow Array(Int), to : borrow mut Array(Int))
end
def same(a : borrow Array(Int), b : borrow Array(Int))
end
def add(items : borrow mut Array(Int), n : Int)
end
def see_points(items : borrow Array(Point))
end
def reset_points(items : borrow mut Array(Point))
end
ready = true
a = [1]
b = [2]
points = [Point.new]
lines = [Line.new]
";

/// What is wrong with arrays in this code, if it stands after `ARRAYS`: the code each error points
/// to and its text.
pub fn array_errors(code: &str) -> Vec<(String, String)> {
    let source = format!("{ARRAYS}{code}");
    let body = dzyga_syntax::parse(&source).unwrap_or_else(|e| panic!("{code}: {}", e[0].message));
    let lowered = dzyga_ir::lower(&body);
    let program = lowered.program;
    let program = program.unwrap_or_else(|e| panic!("{code}: {}", e[0].message));
    let errors = dzyga_native::check(&program, &lowered.type_errors, &lowered.unsupported);
    let errors = errors.err().unwrap_or_default().into_iter();
    let errors = errors.map(|error| {
        let place = &source[error.span.start..error.span.end];
        (place.to_string(), error.message)
    });
    errors.collect()
}

/// The code is built and gives the same as in the interpreter.
#[track_caller]
pub fn array_ok(code: &str) -> Outcome {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    assert_eq!(array_errors(code), [], "{code}");
    let name = format!("array_{}", COUNT.fetch_add(1, Ordering::Relaxed));
    same(&name, &format!("{ARRAYS}{code}"))
}

/// Both ways the program panics with this reason, `output` is what it prints before that.
#[track_caller]
pub fn array_panic(code: &str, output: &str, reason: &str) {
    let (code_, printed, errors) = array_ok(code);
    assert_eq!((code_, &*printed), (Some(1), output), "{code}\n{errors}");
    assert!(errors.contains(&format!("panic: {reason}")), "{errors}");
}

/// Exactly one error with this place and these words.
#[track_caller]
pub fn array_error(code: &str, place: &str, words: &[&str]) {
    let found = array_errors(code);
    let [(found_place, message)] = &found[..] else {
        panic!("{code}: {found:?}");
    };
    assert_eq!(found_place, place, "{code}: {message}");
    for word in words {
        assert!(message.contains(word), "{code}: {message}");
    }
}

#[test]
fn arrays_that_pass_the_checks() {
    for code in [
        "total([1, 2, 3])\nfor n in [1, 2]\n  puts n\nend\nfor n in [1] << 2\n  puts n\nend",
        "items = if ready then [1] else [2, 3] end\ntotal(items)",
        "items : Array(Int) = ready ? [1] : []\ntotal(items)",
        "total(if ready\n  a = [1, 2, 3]\nelse\n  [1]\nend)",
        "x = ready ? [1] : panic(\"no\")\nputs x",
        "a[0] += 1\na << 2 << 3\na[1] = a[0]\nputs a, a.size, a.empty?, \"#{a}\"",
        "points[0].x = 5\npoints[0].x += 1\npoints[0].move(2)\npoints[0] = points[0].with(x: 1)\n\
         lines[0].from.x = 1\nlines[0].fix(2)\nlines[0].from.move_twice(1)\nputs points, lines",
        "while ready\n  x = [1]\n  total(x)\n  ready = false\nend",
        "a = [a.size]\na = [3]\ntotal(a)",
        "for n in a\n  a[0] = n\nend\na = [9]\nfor n in b\n  a = [n]\nend",
    ] {
        array_ok(code);
    }
}

#[test]
fn parameter_without_borrow() {
    let source = "def total(items : Array(Int)) : Int\n  1\nend\nputs total([1])";
    let expected = [("1:19", "not supported yet: parameter of type `Array(Int)`")];
    check_errors("no_borrow", source, &expected);
    check_errors(
        "no_borrow",
        source,
        &[("1:19", "write `borrow Array(Int)`")],
    );
}

#[test]
fn second_owner_of_an_array() {
    let yet = "not supported yet";
    array_error("x = a", "a", &[yet, "`a`"]);
    array_error("b = a", "a", &[yet, "`a`"]);
    array_error("b = a << 3", "a << 3", &[yet, "`a`"]);
    array_error("a <<= 5", "a <<= 5", &[yet, "`a`"]);
    let assigned = "if ready then a = [1] else [2] end";
    array_error(&format!("x = {assigned}"), assigned, &[yet, "`a`"]);
    array_error("x = [1] << 2", "[1] << 2", &[yet]);
    array_error("x = [[1], [2]]", "[[1], [2]]", &[yet]);
    array_error("x = [a]", "[a]", &[yet]);
    array_error("ITEMS = [1]", "ITEMS = [1]", &[yet, "`ITEMS`"]);
    array_error(
        "def f : Array(Int)\n  [1]\nend\nputs f().size",
        "Array(Int)",
        &[yet],
    );
    array_error(
        "struct Bag\n  items : Array(Int)\nend\nx = Bag.new(items: [1])",
        "Array(Int)",
        &[yet],
    );
}

#[test]
fn array_methods_that_are_not_supported() {
    for (code, place) in [
        ("a.map { |n| n * 2 }", "a.map { |n| n * 2 }"),
        ("a.each { |n| puts n }", "a.each { |n| puts n }"),
        ("puts a.sum", "a.sum"),
        ("x = a.sort", "a.sort"),
        ("puts a.first", "a.first"),
        ("puts a.include?(1)", "a.include?(1)"),
        ("x = a[1..]", "a[1..]"),
        ("r = 0..1\nx = a[r]", "a[r]"),
        ("puts a == b", "a == b"),
        ("puts a.hash", "a.hash"),
        ("puts a.to_s", "a.to_s"),
        ("x = [0, *a]", "[0, *a]"),
        ("for (x, y) in a\nend", "(x, y)"),
        ("for x, y in a\nend", "a"),
    ] {
        let found = array_errors(code);
        let known = found
            .iter()
            .any(|(at, message)| at == place && message.contains("not supported yet"));
        assert!(known, "{code}: {found:?}");
    }
    let found = array_errors("first, *rest = a");
    assert!(found[0].1.contains("not supported yet"), "{found:?}");
}

#[test]
fn elements_that_are_not_supported() {
    let found = array_errors("def f(names : borrow Array(String))\nend\nf([])");
    let places: Vec<&str> = found.iter().map(|(place, _)| &**place).collect();
    assert_eq!(places, ["Array(String)", "[]"], "{found:?}");
    let yet = |(_, text): &(String, String)| text.contains("not supported yet");
    assert!(found.iter().all(yet), "{found:?}");
    array_error(
        "class Car\nend\ncars = [Car.new]",
        "Car.new",
        &["not supported yet", "`Car`"],
    );
    let found = array_errors("x : Array(String?) = [nil]");
    assert!(found.iter().any(|(place, _)| place == "[nil]"), "{found:?}");
    assert!(found.iter().all(yet), "{found:?}");
    let named = "struct Name\n  x : Int = 0\n  def to_s : String\n    \"a\"\n  end\nend\n";
    let code = format!("{named}names = [Name.new]\nputs names");
    array_error(&code, "puts names", &["not supported yet", "`to_s`"]);
    let field = "struct Name\n  name : String\nend\nx : Array(Name) = []";
    array_error(field, "String", &["not supported yet", "`String`"]);
}

#[test]
fn array_with_an_owner_in_a_branch() {
    let yet = "not supported yet";
    let found = array_errors("copy(ready ? a : b, a)");
    let places: Vec<&str> = found.iter().map(|(place, _)| &**place).collect();
    assert_eq!(places, ["copy(ready ? a : b, a)", "a", "b"], "{found:?}");
    assert!(found[1].1.contains(yet), "{found:?}");
    array_error("x = ready ? a : [3]", "a", &[yet, "`a`"]);
    array_error("x = ready ? [3] : a", "a", &[yet, "`a`"]);
    array_error("total(ready ? a << 1 : [3])", "a << 1", &[yet, "`a`"]);
    array_error("total(if ready then a else [3] end)", "a", &[yet, "`a`"]);
    array_error("total(ready ? [1] : (ready ? a : [3]))", "a", &[yet, "`a`"]);
}

#[test]
fn array_as_a_default_value() {
    for call in ["f()", "f([3])"] {
        array_error(
            &format!("def f(items : borrow Array(Int) = [1, 2])\nend\n{call}"),
            "[1, 2]",
            &["not supported yet"],
        );
    }
    array_ok("def f(items : borrow Array(Int), n : Int = items.size)\nend\nf(a)");
}

#[test]
fn new_array_while_the_old_one_is_needed() {
    for code in [
        "use(a, if ready\n  a = [9]\n  1\nelse\n  2\nend)",
        "a << (if ready\n  a = [9]\n  1\nelse\n  2\nend)",
        "a[0] = if ready\n  a = [9]\n  1\nelse\n  2\nend",
        "a[0] += if ready\n  a = [9]\n  1\nelse\n  2\nend",
        "for n in a\n  a = [9]\nend",
        "for n in a << 3\n  a = [9]\nend",
        "for n in a\n  a = [9]\n  break\nend",
        "for n in a\n  for m in b\n    if ready\n      a = [9]\n      panic(\"no\")\n    end\n  end\nend",
        "same(a, if ready\n  a = [9]\nelse\n  [1]\nend)",
    ] {
        array_error(code, "a = [9]", &["not supported yet", "`a`"]);
    }
    let one = "points = [Point.new]";
    let value = format!("if ready\n  {one}\n  1\nelse\n  2\nend");
    for code in [
        format!("points[0].x = {value}"),
        format!("points[0].x += {value}"),
        format!("points[0].move({value})"),
        format!("puts points[0].sum({value})"),
    ] {
        array_error(&code, one, &["not supported yet", "`points`"]);
    }
    let lines = "lines[0].from.move(if ready\n  lines = [Line.new]\n  1\nelse\n  2\nend)";
    array_error(
        lines,
        "lines = [Line.new]",
        &["not supported yet", "`lines`"],
    );
}

// Arrays in machine code

/// They print their names, so the order is seen.
const SHOW: &str = "\
def show(n : Int) : Int
  puts n
  n
end
def index(items : borrow mut Array(Int)) : Int
  puts \"index\"
  items << 10
  1
end
def value(items : borrow mut Array(Int)) : Int
  puts \"value\"
  for n in 0...100
    items << n
  end
  items.size
end
def grow(items : borrow mut Array(Int)) : Int
  for n in 0...1000
    items << n
  end
  1
end
def grow_points(items : borrow mut Array(Point)) : Int
  for n in 0...1000
    items << Point.new(x: n)
  end
  1
end
def push_point(items : borrow mut Array(Point)) : Int
  items << Point.new
  5
end
def swap(items : borrow mut Array(Point)) : Int
  items[0] = Point.new(x: 0)
  7
end
def add_one(items : borrow mut Array(Int)) : Int
  items << 1
  items.size
end
";

#[test]
fn array_grows() {
    let code = "items : Array(Int) = []\nfor n in 0...100_000\n  items << n\nend\nsum = 0\n\
                for n in items\n  sum += n\nend\nputs sum, items.size";
    assert_eq!(array_ok(code), done("4999950000\n100000\n"));
}

#[test]
fn order_with_arrays() {
    for code in [
        "a = [1, 2]\na[index(a)] = value(a)\nputs a",
        "a = [1, 2]\na[index(a)] += 1\nputs a",
        "a = [1, 2]\na[index(a)] += value(a)\nputs a",
        "a = [1, 2]\na << value(a) << index(a)\nputs a",
        "a = [value(a), index(a), a.size]\nputs a",
    ] {
        let (_, output, _) = array_ok(&format!("{SHOW}{code}"));
        let indexes = output.lines().filter(|line| *line == "index").count();
        assert_eq!(indexes, code.matches("index(").count(), "{code}\n{output}");
    }
}

#[test]
fn array_that_grew_before_the_call() {
    let show =
        "def see(items : borrow Array(Int), n : Int)\n  puts items.size, items[1000], n\nend\n";
    let (_, output, _) = array_ok(&format!("{SHOW}{show}see(a, grow(a))"));
    assert_eq!(output, "1001\n999\n1\n");
    for (code, first) in [
        (
            "points[0].move(grow_points(points))\nputs points[0].x",
            "1\n",
        ),
        (
            "points[0].x += grow_points(points)\nputs points[0].x",
            "1\n",
        ),
        ("points[0].x = swap(points)\nputs points[0].x", "7\n"),
        ("points[0].move(swap(points))\nputs points[0].x", "7\n"),
        ("points << points[0] << points[0]\nputs points.size", "3\n"),
    ] {
        assert_eq!(array_ok(&format!("{SHOW}{code}")), done(first), "{code}");
    }
    // The same with a struct inside the element.
    let code = "def grow_lines(items : borrow mut Array(Line)) : Int\n  for n in 0...1000\n    \
                items << Line.new\n  end\n  4\nend\nlines[0].from.move(grow_lines(lines))\n\
                lines[0].from.x += grow_lines(lines)\nputs lines[0]";
    assert_eq!(array_ok(code), done("Line(from: Point(x: 8, y: 0))\n"));
}

#[test]
fn new_value_of_a_variable() {
    let code = "items = [0]\nfor n in 0...100\n  row : Array(Int) = []\n  row << n << n + 1\n  \
                items << row[1]\n  next if n % 3 == 0\n  row << 7\n  items = [n] if n == 50\nend\n\
                puts items\nitems = [5]\nputs items\nitems = [items[0], items.size]\nputs items";
    array_ok(code);
    let code = "a = [1]\ntotal(if ready\n  a = [1, 2, 3]\nelse\n  [1]\nend)\nputs a\n\
                x = if ready\n  if a.empty? then [1] else [2, 3] end\nelse\n  [4]\nend\n\
                x << 1\nputs x, a\nputs total(if ready\n  if a.size == 3\n    a = [8, 9]\n  else\n    \
                [5]\n  end\nelse\n  [1]\nend)\nputs a";
    array_ok(code);
}

#[test]
fn text_of_an_array() {
    for code in [
        "puts \"#{a} #{add_one(a)}\"",
        "puts \"#{\"#{a}\"} #{add_one(a)} #{a}\"",
        "for n in 0...3\n  puts \"#{\"#{a}\"} #{if n == 1 then a.size else a[0] end}\"\nend",
        "def f(a : borrow Array(Int)) : Int\n  puts \"#{\"#{a}\"} #{if a.size == 1 then return 5 else 1 end}\"\n  6\nend\nputs f(a), f([1, 2])",
        "empty : Array(Point) = []\nputs empty, [1.5, -0.0, 1e300], [true, false], [-1]",
        "struct Bag\n  line : Line = Line.new\n  private secret : Int = 5\n  ok : Bool = true\nend\n\
         struct None\nend\nputs [Bag.new, Bag.new(ok: false)], [None.new, None.new]",
    ] {
        array_ok(&format!("{SHOW}{code}"));
    }
    array_panic(
        "puts 1\npanic \"bad: #{a << 2} #{points}\"",
        "1\n",
        "bad: [1, 2] [Point(",
    );
}

const NO_ELEMENT: &str = "there is no element with index";
const WALKED: &str = "`<<` changes the size of the array";

#[test]
fn index_outside() {
    for index in ["2", "-1", "9223372036854775807", "-9223372036854775807 - 1"] {
        for code in [
            "puts a[{}]",
            "a[{}]",
            "a[{}] = 5",
            "a[{}] += 1",
            "puts points[{}].x",
            "points[{}].x = 5",
            "points[{}].move(1)",
            "puts points[{}]",
        ] {
            let code = code.replace("{}", index);
            let before = "a = [1, 2]\npoints = [Point.new, Point.new]\nputs 0\n";
            array_panic(&format!("{before}{code}"), "0\n", NO_ELEMENT);
        }
    }
    array_panic("flags : Array(Bool) = []\nputs flags[0]", "", NO_ELEMENT);
}

#[test]
fn what_is_before_the_check_of_the_index() {
    for (code, output) in [
        ("a[9] = show(1)", "1\n"),
        ("a[9] += show(1)", ""),
        ("points[9].x = show(1)", ""),
        ("points[9].x += show(1)", ""),
        ("points[9].move(show(1))", ""),
        ("points[1].x = push_point(points)", ""),
        ("puts a[show(9)]", "9\n"),
    ] {
        array_panic(&format!("{SHOW}{code}"), output, NO_ELEMENT);
    }
    let code = "points << Point.new\npoints[1] = Point.new(x: push_point(points))\nputs points";
    array_ok(&format!("{SHOW}{code}"));
}

#[test]
fn adding_in_a_loop_over_the_array() {
    for code in [
        "for n in a\n  puts n\n  a << n\nend",
        "for n in a\n  puts n\n  reset(a)\nend",
        "for n in a << 2\n  puts n\n  a << n\nend",
        "for n in a\n  for m in a\n  end\n  puts n\n  a << 1\nend",
        "def f(items : borrow mut Array(Int))\n  for n in items\n    puts n\n    reset(items)\n  \
         end\nend\nf(a)",
        "def f(items : borrow mut Array(Int))\n  for n in items\n    return\n  end\nend\n\
         for n in a\n  f(a)\n  puts n\n  a << 1\nend",
    ] {
        array_panic(code, "1\n", WALKED);
    }
}

#[test]
fn adding_after_a_loop_over_the_array() {
    for code in [
        "for n in a\n  break\nend",
        "for n in a\n  next\nend",
        "for n in a\n  for m in a\n    break\n  end\n  next if n == 1\n  break\nend",
        "def f(items : borrow mut Array(Int)) : Int\n  for n in items\n    for m in items\n      \
         return n if m == 1\n    end\n  end\n  0\nend\nputs f(a)",
        "def f(items : borrow Array(Int)) : Int\n  for n in items\n    return n\n  end\n  0\nend\n\
         puts f(a)",
    ] {
        let (code_, output, errors) = array_ok(&format!("{code}\na << 7\nputs a"));
        assert_eq!(code_, Some(0), "{errors}");
        assert!(output.ends_with("[1, 7]\n"), "{code}\n{output}");
    }
}

#[test]
fn everything_with_arrays() {
    let wide: String = (0..16).map(|i| format!("  f{i} : Int = {i}\n")).collect();
    let structs =
        format!("struct Wide\n  x : Int = 0\n{wide}  def move(n : Int)\n    x += n\n  end\nend\n");
    let numbers = "items[0] += 1\nitems[1] -= 1\nitems[1] *= 2\n";
    let own = "items[0].x = 5\nitems[1].x += 2\nitems[1].move(3)\nputs items[0].x, items[1].x\n\
               copy = items[0]\ncopy.x = 100\n";
    for (ty, a, b, more) in [
        ("Int", "1", "-7", numbers),
        ("Float", "1.5", "2", numbers),
        ("Bool", "true", "false", "items[0] = !items[1]\n"),
        ("Point", "Point.new(x: 1, y: 2)", "Point.new", own),
        ("Wide", "Wide.new(x: 1, f15: 7)", "Wide.new", own),
    ] {
        let code = format!(
            "{structs}def see(items : borrow Array({ty}))\n  puts items.size, items.empty?, items\n  \
             for item in items\n    puts item\n  end\nend\n\
             def fill(items : borrow mut Array({ty}), item : {ty}) : {ty}\n  items << item << item\n  \
             items[0] = item\n  see(items)\n  items[1]\nend\n\
             items : Array({ty}) = []\nputs items.empty?, items\nitems << {a} << {b}\n{more}\
             puts items\nputs fill(items, {b}), fill(items, items[1])\nsee([{a}, {b}])\n\
             other : Array({ty}) = ready ? [{b}] : []\nsee(other)\nitems[2] = other[0]\nputs items\n"
        );
        assert_eq!(array_ok(&code).0, Some(0));
    }
}

#[test]
fn methods_with_borrow() {
    let code = "struct Box\n  n : Int = 1\n  def put(items : borrow mut Array(Int), n : Int = \
                items.size) : Int\n    items << n\n    self.n += items[0]\n    items.size\n  end\n  \
                def self.first(items : borrow Array(Int)) : Int\n    items[0]\n  end\nend\n\
                box = Box.new\nputs box.put(a), box.put(a), box, a, Box.first(a)";
    assert_eq!(array_ok(code), done("2\n3\nBox(n: 3)\n[1, 1, 2]\n1\n"));
}
