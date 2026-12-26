//! `borrow`.

use super::arrays::{array_error, array_errors, array_ok};
use super::*;

/// The code stands in a function with this parameter.
fn in_function(param: &str, code: &str) -> String {
    let code = code.replace('\n', "\n  ");
    let value = if param.contains("Line") {
        "lines"
    } else if param.contains("Point") {
        "points"
    } else {
        "a"
    };
    format!("def f({param})\n  p = Point.new\n  {code}\nend\nf({value})")
}

#[test]
fn nothing_changes_through_borrow() {
    let advice = &["`items`", "`items : borrow mut Array(Point)`"];
    for (code, place) in [
        ("items << p", "items << p"),
        ("items << p << p", "items << p"),
        ("items[0] = p", "items[0]"),
        ("items[0].x = 5", "items[0].x"),
        ("items[0].x += 5", "items[0].x"),
        ("items[0].move(3)", "items[0].move(3)"),
        ("items[0].move_twice(3)", "items[0].move_twice(3)"),
        ("reset_points(items)", "reset_points(items)"),
        ("reset_points(items: items)", "reset_points(items: items)"),
        ("p.look(items)", "p.look(items)"),
        ("puts p + items", "p + items"),
        ("puts p << items", "p << items"),
        ("puts p[items]", "p[items]"),
        ("puts 1 + p.look(items)", "p.look(items)"),
        ("puts \"#{p.look(items)}\"", "p.look(items)"),
        ("p.move(p.look(items))", "p.look(items)"),
    ] {
        let code = in_function("items : borrow Array(Point)", code);
        let found = array_errors(&code);
        assert!(!found.is_empty(), "{code}");
        let (at, message) = &found[0];
        assert_eq!(at, place, "{code}: {message}");
        for word in advice {
            assert!(message.contains(word), "{code}: {message}");
        }
    }
    for code in [
        "items[0].from.x = 1",
        "items[0].from.move(1)",
        "items[0].fix(1)",
    ] {
        let code = in_function("items : borrow Array(Line)", code);
        let found = array_errors(&code);
        assert_eq!(found.len(), 1, "{code}: {found:?}");
        assert!(found[0].1.contains("borrow mut Array(Line)"), "{found:?}");
    }
    let code = "struct Box\n  def f(items : borrow Array(Int))\n    items << 1\n  end\n  \
                def self.g(items : borrow Array(Int))\n    items[0] = 1\n  end\nend\n\
                Box.new.f(a)\nBox.g(a)";
    let found = array_errors(code);
    assert_eq!(found.len(), 2, "{found:?}");
    let default = "def f(items : borrow Array(Point), n : Int = Point.new.look(items))\nend\n\
                   f(points)";
    array_error(default, "Point.new.look(items)", &["`items`", "borrow mut"]);
}

#[test]
fn reading_through_borrow() {
    for code in [
        "puts items[0].x\np = items[0]\np.x = 5\np.move(2)",
        "puts items.size, items.empty?, items",
        "for p2 in items\n  p2.x = 1\n  puts p2\nend",
        "see_points(items)\nputs items[0].sum(items.size)",
        "x = items[0].with(x: 5)\nx.move(1)",
    ] {
        array_ok(&in_function("items : borrow Array(Point)", code));
    }
    let further = "total(items)\nreset(items)\nitems << 1\nitems[0] = 2\nuse(items, items[0])";
    array_ok(&in_function("items : borrow mut Array(Int)", further));
}

/// Every command shows the same error before the start.
#[test]
fn rules_of_borrow_are_the_same_everywhere() {
    let start = "def add(items : borrow Array(Int))\n  items << 5\nend\n\
                 def copy(from : borrow Array(Int), to : borrow mut Array(Int))\nend\nitems = [1]\n";
    for (i, (code, place, words)) in [
        ("add(items)", "2:3", "`items` is borrowed"),
        ("copy(items, items)", "7:1", "uses `items` twice"),
        (
            "def save(list : borrow Array(Int))\n  x = list\nend",
            "8:7",
            "`list` is borrowed, it cannot be saved",
        ),
        (
            "def set(list : borrow mut Array(Int))\n  list = [1]\nend",
            "8:3",
            "another array cannot be assigned",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let folder = save(&format!("borrow_{i}"), &format!("{start}{code}"));
        let mut seen = Vec::new();
        for command in ["run", "test", "check", "build"] {
            let (status, output, errors) = dzyga(&folder, &[command, "a.dzg"]);
            assert_eq!(status, Some(1), "{command}: {output}");
            seen.push(format!("{output}{errors}"));
        }
        let of_start = seen[0].matches("a.dzg:").count();
        assert_eq!(of_start, if i == 0 { 1 } else { 2 }, "{seen:?}");
        assert!(seen[0].contains(&format!("a.dzg:{place}: ")), "{seen:?}");
        assert!(seen[0].contains(words), "{seen:?}");
        assert!(seen.iter().all(|text| *text == seen[0]), "{seen:?}");
    }
}

#[test]
fn borrowed_strings_work_in_both() {
    let code = "def f(names : borrow Array(String))\n  puts names.size\nend\nf([\"a\"])";
    assert_eq!(same_done("borrow_strings", code), "1\n");
    let code = "def f(rows : borrow Array(Array(Int)))\n  puts rows.size\nend\nf([[1]])";
    assert_eq!(same_done("borrow_rows", code), "1\n");
}

#[test]
fn borrowed_structs_hashes_and_sets_only_run() {
    for (name, param, value) in [
        ("struct", "borrow mut Point", "p"),
        ("struct_read", "borrow Point", "p"),
        ("hash", "borrow Hash(String, Int)", "{\"a\" => 1}"),
        ("set", "borrow Set(Int)", "Set[1]"),
    ] {
        let code = format!(
            "struct Point\n  x : Int = 0\nend\ndef f(value : {param})\n  puts 1\nend\np = Point.new\n\
             f({value})"
        );
        let folder = save(&format!("borrow_only_runs_{name}"), &code);
        for command in ["run", "check"] {
            let (status, output, errors) = dzyga(&folder, &[command, "a.dzg"]);
            assert_eq!(status, Some(0), "{command}: {output}{errors}");
        }
        let (status, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
        assert_eq!(status, Some(1), "{param}");
        assert!(errors.contains("a.dzg:4:"), "{errors}");
        assert!(errors.contains("not supported yet"), "{errors}");
    }
}

/// The rules for structs, hashes and sets are checked before the build says it cannot do them.
#[test]
fn rules_for_a_struct_are_the_same_everywhere() {
    let code = "struct Point\n  x : Int = 0\nend\ndef swap(a : borrow mut Point, b : borrow mut Point)\nend\n\
                p = Point.new\nswap(p, p)";
    let folder = save("borrow_struct_twice", code);
    for command in ["run", "test", "check", "build"] {
        let (status, output, errors) = dzyga(&folder, &[command, "a.dzg"]);
        assert_eq!(status, Some(1), "{command}: {output}");
        let text = format!("{output}{errors}");
        assert!(text.contains("a.dzg:7:1: "), "{command}: {text}");
        assert!(text.contains("uses `p` twice"), "{command}: {text}");
    }
}

#[test]
fn borrowed_array_cannot_be_saved() {
    for param in ["items : borrow Array(Int)", "items : borrow mut Array(Int)"] {
        for (code, place) in [
            ("other = items", "items"),
            ("other = [1]\nother = items", "items"),
            ("other : Array(Int) = items", "items"),
            ("other = [items]", "items"),
            ("other = ready() ? items : [1]", "items"),
        ] {
            let code = format!(
                "def ready : Bool\n  true\nend\n{}",
                in_function(param, code)
            );
            array_error(&code, place, &["`items`"]);
        }
        // The result type itself is not supported either.
        for body in ["return items", "items", "if true then items else items end"] {
            let code = format!("def f({param}) : Array(Int)\n  {body}\nend\nputs f(a).size");
            let found = array_errors(&code);
            let named = found.iter().any(|(at, message)| {
                body.contains(&**at) && message.contains("`items`") && at != "Array(Int)"
            });
            assert!(named, "{code}: {found:?}");
        }
    }
    let param = "items : borrow mut Array(Int)";
    let found = array_errors(&in_function(param, "other = items << 1"));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "items << 1");
    let bag = "struct Bag\n  items : Array(Int) = []\nend\n";
    for code in [
        "bag = Bag.new(items: items)",
        "bag = Bag.new\nbag.items = items",
    ] {
        let found = array_errors(&format!("{bag}{}", in_function(param, code)));
        let named = found
            .iter()
            .any(|(at, message)| at == "items" && message.contains("`items` is borrowed"));
        assert!(named, "{code}: {found:?}");
    }
    array_error(
        &in_function(param, "items = [1]"),
        "items = [1]",
        &["`items`"],
    );
    array_error(
        &in_function(param, "items = items"),
        "items = items",
        &["`items`"],
    );
    array_ok(&in_function(param, "items << 5"));
}

#[test]
fn one_writes_or_many_read() {
    for (code, name) in [
        ("copy(a, a)", "`a`"),
        ("copy(to: a, from: a)", "`a`"),
        ("copy(a << 1, a)", "`a`"),
        ("copy(a, a << 1 << 2)", "`a`"),
        ("points[0].move_by(points)", "`points`"),
        ("points[0].look(points)", "`points`"),
        (
            "lines[0].from.move_by(points)\npoints[0].look(points)",
            "`points`",
        ),
        ("puts points[0] << points", "`points`"),
        ("puts points[0] + points", "`points`"),
        ("puts points[0][points]", "`points`"),
        ("copy(if ready\n  a = [1]\nelse\n  [2]\nend, a)", "`a`"),
        ("puts 1 + points[0].look(points)", "`points`"),
    ] {
        let found = array_errors(code);
        assert_eq!(found.len(), 1, "{code}: {found:?}");
        assert!(found[0].1.contains(name), "{code}: {found:?}");
    }
    let lines = "struct Eye\n  x : Int = 0\n  def look(all : borrow mut Array(Pair)) : Int\n    x\n  \
                 end\nend\nstruct Pair\n  from : Eye = Eye.new\nend\npairs = [Pair.new]\n";
    let code = format!("{lines}puts pairs[0].from.look(pairs)");
    array_error(&code, "pairs[0].from.look(pairs)", &["`pairs`"]);
    // The same through a parameter.
    let code = in_function("items : borrow mut Array(Int)", "copy(items, items)");
    array_error(&code, "copy(items, items)", &["`items`"]);
    for code in [
        "same(a, a)",
        "copy(a, b)",
        "add(a, a[0])",
        "add(a, total(a))",
        "points[0].move(points.size)",
        "p = points[0]\np.look(points)\np.move_by(points)",
        "lines[0].from.move_by(points)",
        "same(a << 1, a << 2)",
    ] {
        array_ok(code);
    }
}

/// `f` puts one array under two names: its code stands right in the place of the call.
fn through_a_block(call: &str, args: &str) -> String {
    format!(
        "\
def copy(from : borrow Array(Int), to : borrow mut Array(Int), depth : Int) : Int
  return copy(from, to, depth - 1) if depth > 0
  before = from.size
  to << 7
  before * 100 + from.size
end
def own(from : borrow Array(T), to : borrow mut Array(T)) : Int forall T
  to << from[0]
  to.size
end
def pour(from : borrow Array(Int), to : borrow mut Array(Int), &block : Int -> nil) : nil
  puts \"body\"
  to << from[0]
  try block.call(to.size)
end
struct Pen
  n : Int = 0
  def draw(from : borrow Array(Int), to : borrow mut Array(Int)) : Int
    to << from[0]
    n
  end
  def +(to : borrow mut Array(Int)) : Int
    to << n
    n
  end
end
def f(x : Array(Int), y : Array(Int), &block : Int -> nil) : nil
  puts \"start\"
  {call}
  try block.call(x.size)
end
a = [1]
c = [1]
f({args}) {{ |n| puts n }}
puts a, c
"
    )
}

#[test]
fn one_array_under_two_names() {
    for (i, (call, function, output)) in [
        ("puts copy(x, y, 3)", "copy", "101\n1\n[1]\n[1, 7]\n"),
        (
            "puts copy(to: y, from: x, depth: 0)",
            "copy",
            "101\n1\n[1]\n[1, 7]\n",
        ),
        ("puts own(x, y)", "own", "2\n1\n[1]\n[1, 1]\n"),
        ("puts Pen.new.draw(x, y)", "Pen.draw", "0\n1\n[1]\n[1, 1]\n"),
        (
            "pour(x, y) { |n| puts n }",
            "pour",
            "body\n2\n1\n[1]\n[1, 1]\n",
        ),
        (
            "pour(from: y << 3, to: x << 4) { |n| puts n }",
            "pour",
            "body\n3\n3\n[1, 4, 1]\n[1, 3]\n",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let place = match call.strip_prefix("puts ") {
            Some(_) => "29:8",
            None => "29:3",
        };
        let reason = format!(
            "`from` and `to` of `{function}` are the same array, but one of them is `borrow mut`"
        );
        let source = through_a_block(call, "a, a");
        same_panic(&format!("borrow_twice_{i}"), &source, place, &reason);
        let source = through_a_block(call, "a, c");
        let expected = format!("start\n{output}");
        assert_eq!(same_done(&format!("borrow_apart_{i}"), &source), expected);
    }
}

/// The runtime check, and not the one in the text of the program: the names are different.
#[test]
fn one_array_under_several_names() {
    let copy = "def copy(from : borrow Array(Int), to : borrow mut Array(Int))\n  to << 1\nend\n";
    let reason = "`from` and `to` of `copy` are the same array, but one of them is `borrow mut`";
    for (name, code, place) in [
        ("name", "a = [1]\nb = a\ncopy(a, b)", "6:1"),
        (
            "field",
            "struct Bag\n  items : Array(Int)\nend\nbag = Bag.new(items: [1])\n\
             rows = [bag.items]\ncopy(bag.items, rows[0])",
            "9:1",
        ),
        (
            "param",
            "def f(a : Array(Int), b : Array(Int))\n  copy(a, b)\nend\nx = [1]\nf(x, x)",
            "5:3",
        ),
    ] {
        let source = format!("{copy}{code}");
        same_panic(&format!("borrow_second_{name}"), &source, place, reason);
    }
    let source = format!("{copy}a = [1]\nb = a\nc = [5]\ncopy(a, c)\nputs b, c");
    assert_eq!(same_done("borrow_second_apart", &source), "[1]\n[5, 1]\n");
}

/// `self` lies in the array that the method gets under another name.
fn element(body: &str, param: &str) -> String {
    format!(
        "\
struct Point
  x : Int = 0
  def go(all : {param} Array(Point), depth : Int) : Int
    return go(all, depth - 1) if depth > 0
    {body}
  end
end
def f(a : Array(Point), b : Array(Point), &block : Int -> nil) : nil
  try block.call(a[0].go(b, 3))
end
points = [Point.new(x: 1)]
f(points, points) {{ |n| puts n }}
f(points, [Point.new(x: 7)]) {{ |n| puts n }}
"
    )
}

#[test]
fn a_method_sees_its_struct_in_the_array() {
    let body = "before = all[0].x\n    x += 5\n    before * 100 + all[0].x";
    let source = element(body, "borrow");
    assert_eq!(same_done("borrow_self", &source), "106\n707\n");
}

/// The array moves to another place, and `self` must go with it.
#[test]
fn an_element_can_grow_its_array() {
    let body =
        "for i in 1..100\n      all << Point.new\n    end\n    x += 5\n    x * 1000 + all[0].x";
    let source = element(body, "borrow mut") + "puts points[0], points.size";
    let output = same_done("borrow_grow", &source);
    assert_eq!(output, "6006\n11007\nPoint(x: 11)\n101\n");
}
