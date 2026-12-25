//! Rules of `borrow`: what a function can do with an array of the caller.

use dzyga_ir::{Console, lower, lower_files};
use dzyga_syntax::{Sources, parse, parse_one, parse_part};

const START: &str = "\
class User
  writable name : String = \"\"
end
struct Point
  x : Int = 0
  tags : Array(Int) = []
  def move(n : Int)
    x += n
  end
  def move_by(all : borrow Array(Point))
    x += all.size
  end
  def look(all : borrow mut Array(Point)) : Int
    x
  end
end
struct Line
  from : Point = Point.new
end
class Box
  writable items : Array(Int) = []
  writable others : Array(Int) = []
  others_read : Array(Int) = []
  writable rows : Array(Array(Int)) = []
  writable points : Array(Point) = []
  def same_items : Array(Int)
    items
  end
  def take(list : borrow Array(Int), to : borrow mut Array(Int))
  end
  def self.keep(list : Array(Int))
  end
  def saved=(list : borrow Array(Int))
  end
end
class Child < Box
  def go
    copy(items, self.items)
  end
  def fine
    copy(items, others)
  end
end
def copy(from : borrow Array(Int), to : borrow mut Array(Int))
end
def same(a : borrow Array(Int), b : borrow Array(Int))
end
def add(items : borrow mut Array(Int), n : Int)
end
def count(items : borrow Array(Int)) : Int
  items.size
end
def store(items : Array(Int))
end
def reset(items : borrow mut Array(Int))
end
def reset_points(items : borrow mut Array(Point))
end
def see_points(items : borrow Array(Point))
end
def fill(items : borrow mut Array(Int), &block : () -> Int)
end
def see(items : borrow Array(Int), &block : () -> Int)
end
def twice(&block : () -> nil)
end
ready = true
a = [1]
b = [2]
points = [Point.new]
lines = [Line.new]
rows = [[1], [2]]
table = {\"a\" => [1]}
box = Box.new
other_box = Box.new
";

/// The code each error points to and its text. `code` stands after `START`.
fn found(code: &str) -> Vec<(String, String)> {
    let source = format!("{START}{code}");
    let body = parse(&source).unwrap_or_else(|e| panic!("{code}: {}", e[0].message));
    let lowered = lower(&body);
    if let Err(errors) = &lowered.program {
        panic!("{code}: {}", errors[0].message);
    }
    let errors = lowered.type_errors.into_iter();
    // `Child.go` in `START` is wrong on purpose.
    let errors = errors.filter(|error| error.span.start >= START.len());
    let errors = errors.map(|error| {
        let place = &source[error.span.start..error.span.end];
        (place.to_string(), error.message)
    });
    errors.collect()
}

#[track_caller]
fn wrong(code: &str, place: &str, words: &[&str]) {
    let found = found(code);
    let [(at, message)] = &found[..] else {
        panic!("{code}: {found:?}");
    };
    assert_eq!(at, place, "{code}: {message}");
    for word in words {
        assert!(message.contains(word), "{code}: {message}");
    }
}

#[track_caller]
fn fine(code: &str) {
    assert_eq!(found(code), [], "{code}");
}

/// The code in a function with this parameter.
fn inside(param: &str, code: &str) -> String {
    let code = code.replace('\n', "\n  ");
    format!("def f({param})\n  {code}\nend")
}

const READ: &str = "list : borrow Array(Int)";
const WRITE: &str = "list : borrow mut Array(Int)";

#[test]
fn the_beginning_has_one_error() {
    let source = format!("{START}{}", "");
    let lowered = lower(&parse(&source).unwrap());
    let [error] = &lowered.type_errors[..] else {
        panic!("{:?}", lowered.type_errors);
    };
    assert!(error.message.contains("`items` twice"), "{error:?}");
}

#[test]
fn nothing_changes_through_borrow() {
    for (code, place) in [
        ("list << p", "list << p"),
        ("list[0] = p", "list[0]"),
        ("list[0].x = 5", "list[0].x"),
        ("list[0].x += 5", "list[0].x"),
        ("list[0].move(3)", "list[0].move(3)"),
        ("reset_points(list)", "reset_points(list)"),
        ("puts p.look(list)", "p.look(list)"),
    ] {
        let code = inside(
            "list : borrow Array(Point)",
            &format!("p = Point.new\n{code}"),
        );
        let words = ["`list`", "`list : borrow mut Array(Point)`"];
        wrong(&code, place, &words);
    }
    let words = ["`list`", "`list : borrow mut Array(Int)`"];
    let changes = [
        "list.sort_in_place",
        "list.sort_in_place.each { |n| puts n }",
        "list.each { |n| puts n } << 5",
        "(ready() ? list : [1]) << 5",
        "list[0] += 1",
        "list[0] ??= 1",
    ];
    for code in changes {
        let code = format!("def ready : Bool\n  true\nend\n{}", inside(READ, code));
        let found = found(&code);
        let told = found.iter().filter(|(_, text)| text.contains("borrowed"));
        let told: Vec<_> = told.collect();
        assert_eq!(told.len(), 1, "{code}: {found:?}");
        assert!(
            words.iter().all(|word| told[0].1.contains(word)),
            "{code}: {told:?}"
        );
    }
    for code in [
        "p = list[0]\np.x = 5",
        "puts list[0].x, list.size, list",
        "for p in list\n  p.x = 5\nend",
        "see_points(list)",
    ] {
        fine(&inside("list : borrow Array(Point)", code));
    }
    fine(&inside(
        WRITE,
        "reset(list)\nsame(list, list)\nlist << 5\nlist[0] = 1",
    ));
}

#[test]
fn what_reading_is() {
    for code in [
        "puts list, \"#{list}\", list.first, list.sum, list.sort, list.max, list.include?(1)",
        "puts list == [1], [1] == list, list != list",
        "puts list.map { |n| n + 1 }, list.select { |n| n > 1 }, list.join(\" \")",
        "x = [*list]\nx << 1",
        "x = list.sort\nx << 1",
        "for n in list\n  puts n\nend",
        "list.each { |n| puts n }",
        "x = list.size > 1 ? count(list) : 0",
        "puts dbg(list)",
        "x = {1 => 2}\nputs x[list[0]]",
        "case list.size\nin 1 then puts 1\nin _ then puts 2\nend",
    ] {
        fine(&inside(READ, code));
    }
}

#[test]
fn borrowed_array_is_not_saved() {
    for param in [READ, WRITE] {
        for code in [
            "x = list",
            "x = [1]\nx = list",
            "x = [list]",
            "x = ready() ? list : [1]",
            "x = ready() ? [1] : list",
            "x = {1 => list}",
            "x = (1, list)",
            "store(list)",
            "Box.keep(list)",
            "box = Box.new(items: list)",
            "Box.new.items = list",
            "Box.new.rows << list",
            "Box.new.rows[0] = list",
            "g = ->(n : Array(Int)) { n.size }\ng.call(list)",
            "x = [[1]].map { |n| list }",
            "x = [1]\n[1].each { |n| x = list }",
            "x : Array(Int)? = list",
            "in_struct = Point.new(tags: list)",
            "in_struct = Point.new.with(tags: list)",
        ] {
            let code = format!("def ready : Bool\n  true\nend\n{}", inside(param, code));
            wrong(&code, "list", &["`list`", "cannot be saved"]);
        }
        for code in ["return list", "list", "if true then list else [1] end"] {
            let code = format!("def f({param}) : Array(Int)\n  {code}\nend");
            wrong(&code, "list", &["`list`", "cannot be saved"]);
        }
        let from_block = "[1].each { |n| return list }\n  [1]";
        let code = format!("def f({param}) : Array(Int)\n  {from_block}\nend");
        wrong(&code, "list", &["cannot be saved"]);
    }
    wrong(&inside(WRITE, "x = list << 1"), "list << 1", &["`list`"]);
    wrong(
        &inside(READ, "x = list.each { |n| puts n }"),
        "list.each { |n| puts n }",
        &["`list`"],
    );
    // The own setter only borrows it, and nobody needs these values.
    fine(&inside(READ, "Box.new.saved = list"));
    fine(&inside(WRITE, "list << 5"));
    fine(&inside(WRITE, "[1].each { |n| list << n }"));
    fine(&inside(WRITE, "twice { list << 1 }"));
    fine(&inside(READ, "[1].each { |n| list }"));
    let method = inside(WRITE, "list << 5").replace('\n', "\n  ");
    for kind in ["class", "struct"] {
        fine(&format!("{kind} Last\n  {method}\nend"));
        let own = method.replace("def f", "def self.f");
        fine(&format!("{kind} Last\n  {own}\nend"));
    }
    let own_block = "def f(list : borrow Array(Int), &block : (Array(Int)) -> nil)\n  \
                     try block.call(list)\nend";
    wrong(own_block, "list", &["`list`", "cannot be saved"]);
}

#[test]
fn borrowed_parameter_keeps_its_array() {
    for code in ["list = [1]", "list = list", "list = [1] if true"] {
        wrong(
            &inside(WRITE, code),
            &code.replace(" if true", ""),
            &["`list`"],
        );
    }
    let code = inside(WRITE, "[1].each { |n| list = [n] }");
    wrong(&code, "list = [n]", &["`list`"]);
    let words = ["`list`", "cannot be saved"];
    let default = "def f(list : borrow Array(Int), other : Array(Int) = list)\nend";
    wrong(default, "list", &words);
    fine("def f(list : borrow Array(Int), other : borrow Array(Int) = list)\nend");
    let both = "def f(list : borrow mut Array(Int), other : borrow Array(Int) = list)\nend";
    wrong(both, "list", &["`list`", "twice"]);
    fine("def f(list : borrow Array(Int), n : Int = list.size)\nend");
}

#[test]
fn one_writes_or_many_read() {
    for (code, name) in [
        ("copy(a, a)", "`a`"),
        ("copy(to: a, from: a)", "`a`"),
        ("copy(a << 1, a)", "`a`"),
        ("copy(a.sort_in_place, a)", "`a`"),
        ("copy(a.each { |n| puts n }, a)", "`a`"),
        ("points[0].move_by(points)", "`points`"),
        ("points[0].look(points)", "`points`"),
        (
            "lines[0].from.look(points)\npoints[0].look(points)",
            "`points`",
        ),
        ("copy(ready ? a : b, a)", "`a`"),
        ("copy(if ready then b else a end, a)", "`a`"),
        ("copy(rows[0], rows[1])", "`rows`"),
        ("copy(rows.first!, rows[1])", "`rows`"),
        ("copy(table[\"a\"] ?? a, table[\"b\"] ?? b)", "`table`"),
        ("copy(box.items, box.items)", "`box.items`"),
        ("copy(box.rows[0], box.rows[1])", "`box.rows`"),
        ("box.points[0].look(box.points)", "`box.points`"),
        ("box.take(a, a)", "`a`"),
        ("[1].each { |n| copy(a, a) }", "`a`"),
        ("[1].each { |n| copy(box.items, box.items) }", "`box.items`"),
        ("f = ->() { copy(a, a) }", "`a`"),
    ] {
        let found = found(code);
        let told: Vec<_> = found
            .iter()
            .filter(|(_, message)| message.contains("twice"))
            .collect();
        assert_eq!(told.len(), 1, "{code}: {found:?}");
        assert!(told[0].1.contains(name), "{code}: {told:?}");
        assert_eq!(found.len(), 1, "{code}: {found:?}");
    }
    for code in [
        "same(a, a)",
        "same(rows[0], rows[1])",
        "copy(a, b)",
        "add(a, a[0])",
        "add(a, count(a))",
        "copy(box.items, box.others)",
        "copy(box.items, other_box.items)",
        "copy(box.same_items, box.items)",
        "copy([1], [1])",
        "points[0].move(points.size)",
        "reset(box.others_read)",
        "copy(a.sort, a)",
        "copy(a.map { |n| n }, a)",
    ] {
        fine(code);
    }
}

#[test]
fn what_borrow_protects() {
    let points = "list : borrow Array(Point)";
    wrong(
        &inside(points, "list[0].x = 5"),
        "list[0].x",
        &["borrow mut"],
    );
    fine(&inside(points, "list[0].tags << 1"));
    let lines = "list : borrow Array(Line)";
    wrong(
        &inside(lines, "list[0].from.x = 1"),
        "list[0].from.x",
        &["borrow mut"],
    );
    let users = "list : borrow Array(User)";
    fine(&inside(
        users,
        "list[0].name = \"Olya\"\nu = list[0]\nu.name = \"\"",
    ));
    let rows = "list : borrow Array(Array(Int))";
    let code = inside(
        rows,
        "list[0] << 1\nx = list[0]\nstore(list[0])\nlist << [1]",
    );
    wrong(&code, "list << [1]", &["borrow mut"]);
    fine(&inside(
        "list : borrow Array(Hash(String, Int))",
        "list[0][\"a\"] = 1",
    ));
}

#[test]
fn borrow_in_a_block() {
    let total = "total = 0\nlist.each { |n| total += n }\nputs total";
    fine(&inside(READ, total));
    fine(&inside(
        READ,
        "[1].each { |n| [2].each { |m| puts list.size } }",
    ));
    for code in [
        "list.each { |n| list << n }",
        "[1].each { |n| [2].each { |m| list << n } }",
    ] {
        wrong(&inside(READ, code), "list << n", &["`list`", "borrow mut"]);
    }
}

#[test]
fn a_lambda_does_not_see_it() {
    for param in [READ, WRITE] {
        for code in [
            "f = ->() { list.size }",
            "puts ->() { list.size }.call",
            "f = ->() { [1].each { |n| puts list.size } }",
            "[1].each { |n| f = ->() { list.size } }",
            "f = ->() { ->() { list.size } }",
        ] {
            wrong(&inside(param, code), "list", &["`list`", "lambda"]);
        }
    }
    fine(&inside(READ, "n = list.size\nf = ->() { n }"));
    fine("f = ->() { a.size }\ncopy(b, a)");
}

#[test]
fn the_block_of_the_same_call() {
    for (code, place) in [
        ("fill(a) { a.size }", "a"),
        ("fill(a) { a << 1\n1 }", "a"),
        ("fill(a) { [1].each { |n| puts a.size }\n1 }", "a"),
        ("fill(a) { count(a) }", "a"),
        ("fill(box.items) { box.items.size }", "box.items"),
        ("see(a) { a << 1\n1 }", "a << 1"),
        ("see(a) { reset(a)\n1 }", "reset(a)"),
    ] {
        wrong(
            code,
            place,
            &[
                &format!(
                    "`{}`",
                    if code.contains("box") {
                        "box.items"
                    } else {
                        "a"
                    }
                ),
                "block",
            ],
        );
    }
    for code in [
        "fill(a) { b.size }",
        "see(a) { a.size }",
        "fill(box.items) { box.others.size }",
        "a.each { |n| a << n }",
        "f = ->() { a.size }\nfill(b) { a.size }",
    ] {
        fine(code);
    }
}

#[test]
fn arrays_in_fields() {
    let in_box = |code: &str| {
        let code = code.replace('\n', "\n    ");
        format!(
            "class Shelf\n  items : Array(Int) = []\n  rows : Array(Array(Int)) = []\n  def f(list : borrow Array(Int))\n    {code}\n  end\nend"
        )
    };
    wrong(
        &in_box("copy(items, @items)").replace('@', "self."),
        "copy(items, self.items)",
        &["`items`"],
    );
    wrong(
        &in_box("copy(items, items)"),
        "copy(items, items)",
        &["`items`"],
    );
    wrong(
        &in_box("[1].each { |n| copy(items, items) }"),
        "copy(items, items)",
        &["`items`"],
    );
    fine(&in_box("copy(list, items)"));
    for code in [
        "items = list",
        "rows << list",
        "x = Box.new(items: list)",
        "self.items = list",
    ] {
        wrong(&in_box(code), "list", &["`list`"]);
    }
}

#[test]
fn borrow_with_types_in_parentheses() {
    let pair = "struct Pair(A, B)\n  left : A\n  right : B\nend\n";
    let code = format!(
        "{pair}{}",
        inside("list : borrow Array(Pair(Int, Int))", "list[0].left = 1")
    );
    wrong(&code, "list[0].left", &["borrow mut Array(Pair(Int, Int))"]);
    let code = "def f(list : borrow Array(T), x : T) forall T\n  list << x\nend";
    wrong(code, "list << x", &["borrow mut Array(T)"]);
    let stack = "class Stack(T)\n  items : Array(T) = []\n  def take(from : borrow Array(T), to : borrow mut Array(T))\n  end\n  def go\n    take(items, items)\n  end\nend\n";
    wrong(stack, "take(items, items)", &["`items`"]);
    let call = stack.replace("take(items, items)", "take([], items)");
    wrong(
        &format!("{call}Stack(Int).new.take(a, a)"),
        "Stack(Int).new.take(a, a)",
        &["`a`"],
    );
    let swap = "def swap(x : borrow Array(T), y : borrow mut Array(T)) forall T\nend\n";
    wrong(&format!("{swap}swap(a, a)"), "swap(a, a)", &["`a`"]);
}

#[test]
fn arguments_after_a_star() {
    let many = "def many(list : borrow mut Array(Int), *parts : Int)\nend\n";
    fine(&format!("{many}{}", inside(WRITE, "many(list, *list)")));
    let named =
        "def many(list : borrow mut Array(Int), other : borrow Array(Int), *parts : Int)\nend\n";
    wrong(
        &format!("{named}many(a, a, *a)"),
        "many(a, a, *a)",
        &["`a`"],
    );
}

#[test]
fn borrow_in_a_dynamic_file() {
    let message = "`borrow` is only allowed in a file with types: a dynamic file cannot check it";
    for signature in [
        "def add(items : borrow Array(Int))\nend",
        "def add(items : borrow mut Array(Int))\nend",
        "class A\n  def add(n : Int, items : borrow Array(Int))\n  end\nend",
    ] {
        let source = format!("# dynamic\n{signature}");
        let tree = parse_one(&source, 0).unwrap();
        let lowered = lower_files(&[tree], 0, &Sources::one("a.dzg", &*source));
        let errors = lowered.program.expect_err("nobody can check it");
        assert_eq!(errors.len(), 1, "{signature}");
        assert_eq!(errors[0].message, message);
        assert_eq!(&source[errors[0].span.start..errors[0].span.end], "borrow");
    }
}

#[test]
fn borrow_in_the_console() {
    let mut sources = Sources::default();
    let mut console = Console::open(&[], &sources).console.unwrap();
    for (input, is_right) in [
        (
            "def copy(a : borrow Array(Int), b : borrow mut Array(Int))\nend",
            true,
        ),
        ("x = [1]", true),
        ("copy(x, [1])", true),
        ("copy(x, x)", false),
    ] {
        let start = sources.next_start();
        sources.add("(console)", input);
        let tree = parse_part(input, start, &console.vars()).unwrap();
        let added = console.add(&tree);
        assert_eq!(added.func.is_ok(), is_right, "{input}");
    }
}

/// Values without a name in a block and around it have the same numbers.
#[test]
fn new_array_in_a_block_is_not_the_borrowed_one() {
    let over = "def over(list : borrow Array(Int), &block : Int -> nil) : nil\n  nil\nend\n";
    for count in 0..6 {
        let before: String = (0..count).map(|i| format!("  a{i} = n + {i}\n")).collect();
        let call = "  over([n, 2]) { |x| [x, 5] << 3 }\n";
        fine(&format!("{over}def f(n : Int)\n{before}{call}end"));
    }
}
