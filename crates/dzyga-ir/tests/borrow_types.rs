//! Rules of `borrow` for a struct, a hash and a set. The rules for arrays are in `borrow.rs`.

use dzyga_ir::lower;
use dzyga_syntax::parse;

const START: &str = "\
struct Point
  x : Int = 0
  def move(n : Int)
    x += n
  end
  def length : Int
    x
  end
  def take(other : borrow Point)
    x += other.x
  end
  def look(other : borrow mut Point) : Int
    x
  end
  def see(other : borrow Point) : Int
    x
  end
  def go
    move_right(self, 1)
  end
end
struct Line
  from : Point = Point.new
  to : Point = Point.new
  width : Int = 1
  def stretch
    width += 1
  end
  def shift
    move_right(from, 1)
  end
  def size : Int
    width
  end
end
struct Bag
  items : Array(Int) = []
  ages : Hash(String, Int) = {}
  place : Point = Point.new
end
struct Named
  name : String = \"\"
  spot : Point = Point.new
  def name=(value : String)
    name = value
  end
  def spot=(value : Point)
    spot = value
  end
end
struct Pair(A, B)
  left : A
  right : B
end
class User
  writable name : String = \"\"
  writable place : Point = Point.new
  home : Point = Point.new
end
class Shelf
  writable first : Point = Point.new
  writable second : Point = Point.new
  writable ages : Hash(String, Int) = {}
  writable other_ages : Hash(String, Int) = {}
  def put(line : borrow Line, ages : borrow Hash(String, Int))
  end
  def mix
    swap(first, second)
  end
end
enum State
  on
  off
end
ORIGIN = Point.new
def make : Point
  Point.new
end
def move_right(point : borrow mut Point, by : Int)
  point.x += by
end
def show(point : borrow Point)
  puts point
end
def store(point : Point)
end
def swap(a : borrow mut Point, b : borrow mut Point)
end
def same(a : borrow Point, b : borrow Point)
end
def add(a : borrow mut Point, b : Point)
end
def join(line : borrow mut Line, point : borrow Point)
end
def join_all(points : borrow mut Array(Point), point : borrow Point)
end
def fill_bag(bag : borrow mut Bag, items : borrow mut Array(Int))
end
def grow(point : borrow mut Point, &block : () -> Int)
end
def watch(point : borrow Point, &block : () -> Int)
end
def set_age(ages : borrow mut Hash(String, Int))
end
def store_ages(ages : Hash(String, Int))
end
def merge(from : borrow Hash(String, Int), to : borrow mut Hash(String, Int))
end
def at(points : borrow mut Hash(String, Point), point : borrow Point)
end
def add_id(ids : borrow mut Set(Int))
end
def store_ids(ids : Set(Int))
end
def unite(from : borrow Set(Int), to : borrow mut Set(Int))
end
def fill(ages : borrow mut Hash(String, Int), &block : () -> Int)
end
ready = true
p = Point.new
q = Point.new
line = Line.new
points = [Point.new]
user = User.new
shelf = Shelf.new
bag = Bag.new
named = Named.new
ages = {\"a\" => 1}
other_ages = {\"a\" => 1}
ids = Set[1]
other_ids = Set[1]
by_name = {\"a\" => Point.new}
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

const AGES: &str = "Hash(String, Int)";
const IDS: &str = "Set(Int)";

#[test]
fn types_with_borrow() {
    fine("");
    fine(
        "def f(a : borrow Point, b : borrow mut Line, c : borrow Pair(Int, String), \
         d : borrow Hash(String, User), e : borrow mut Set(Int))\nend",
    );
    fine("module Shop\n  struct Size\n  end\nend\ndef f(a : borrow Shop::Size)\nend");
    fine(
        "def f(a : borrow Hash(K, V), b : borrow mut Set(K), c : borrow Pair(K, V)) forall K, V\nend",
    );
    for ty in ["User", "State", "Dynamic"] {
        for word in ["borrow", "borrow mut"] {
            let code = format!("def f(a : {word} {ty})\nend");
            wrong(&code, ty, &["not supported yet", &format!("`{ty}`")]);
        }
    }
    let code = "def f(a : borrow T) forall T\nend";
    wrong(code, "T", &["not supported yet", "`T`"]);
    let method = "class Own\n  def f(a : borrow User)\n  end\nend";
    wrong(method, "User", &["not supported yet"]);
    let method = "class Own\n  def self.f(a : borrow User)\n  end\nend";
    wrong(method, "User", &["not supported yet"]);
    // Only one error if there is no such type.
    let missing = found("def f(a : borrow Missing)\nend");
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(!missing[0].1.contains("borrow"), "{missing:?}");
}

#[test]
fn a_struct_is_only_read() {
    for (code, place) in [
        ("line.width = 5", "line.width"),
        ("line.width += 5", "line.width"),
        ("line.from.x = 5", "line.from.x"),
        ("line.from = Point.new", "line.from"),
        ("line.from.move(3)", "line.from.move(3)"),
        ("line.stretch", "line.stretch"),
        ("line.shift", "line.shift"),
        ("move_right(line.from, 2)", "move_right(line.from, 2)"),
        ("[1].each { |n| line.width = n }", "line.width"),
    ] {
        let words = ["`line`", "`line : borrow mut Line`"];
        wrong(&inside("line : borrow Line", code), place, &words);
        fine(&inside("line : borrow mut Line", code));
    }
    for code in [
        "puts line, line.width, line.from.x, line.size",
        "puts line == Line.new, \"#{line}\", line.from.length",
        "show(line.from)\nsame(line.from, line.to)",
        "p = line.from\np.x = 5",
        "puts line.with(width: 5)",
        "case line.width\nin 1 then puts 1\nin _ then puts 2\nend",
        "puts dbg(line)",
        "puts [Line.new].include?(line)",
        "[1].each { |n| puts line.width + n }",
    ] {
        fine(&inside("line : borrow Line", code));
    }
}

#[test]
fn a_hash_and_a_set_are_only_read() {
    for (ty, code, place) in [
        (AGES, "x[\"a\"] = 1", "x[\"a\"]"),
        (AGES, "x[\"a\"] ??= 1", "x[\"a\"]"),
        (AGES, "x.delete(\"a\")", "x.delete(\"a\")"),
        (AGES, "set_age(x)", "set_age(x)"),
        (AGES, "x.each { |k, v| x[k] = v }", "x[k]"),
        (IDS, "x << 1", "x << 1"),
        (IDS, "x << 1 << 2", "x << 1"),
        (IDS, "x.delete(1)", "x.delete(1)"),
        (IDS, "add_id(x)", "add_id(x)"),
    ] {
        let code_in = |word: &str| inside(&format!("x : {word} {ty}"), code);
        let found = found(&code_in("borrow"));
        assert!(!found.is_empty(), "{code}");
        assert_eq!(found[0].0, place, "{found:?}");
        for (_, message) in &found {
            assert!(
                message.contains(&format!("`x : borrow mut {ty}`")),
                "{message}"
            );
        }
        fine(&code_in("borrow mut"));
    }
    for code in [
        "puts x, x[\"a\"], x.keys, x.size, x.key?(\"a\"), x == {\"a\" => 1}",
        "for name, age in x\n  puts name, age\nend",
        "x.each { |name, age| puts name, age }",
        "x.values.each { |age| puts age }",
    ] {
        fine(&inside(&format!("x : borrow {AGES}"), code));
    }
    for code in [
        "puts x, x.include?(1), x.size, x.sum, x == Set[1]",
        "for id in x\n  puts id\nend",
        "y = x.map { |id| id + 1 }\ny << 1",
    ] {
        fine(&inside(&format!("x : borrow {IDS}"), code));
    }
}

#[test]
fn nothing_is_saved() {
    for (ty, store, fresh) in [
        ("Point", "store", "Point.new"),
        (AGES, "store_ages", "{\"a\" => 1}"),
        (IDS, "store_ids", "Set[1]"),
    ] {
        for word in ["borrow", "borrow mut"] {
            let param = format!("x : {word} {ty}");
            for code in [
                "other = x",
                "other = [x]",
                "other = {1 => x}",
                "other = (1, x)",
                &format!("other = {fresh}\nother = x"),
                &format!("other = ready() ? x : {fresh}"),
                &format!("[1].each {{ |n| {store}(x) }}"),
                &format!("{store}(x)"),
                &format!("g = ->(y : {ty}) {{ 1 }}\ng.call(x)"),
            ] {
                let code = format!("def ready : Bool\n  true\nend\n{}", inside(&param, code));
                wrong(&code, "x", &["`x`", "cannot be saved"]);
            }
            for code in ["return x", "x"] {
                let code = format!("def f({param}) : {ty}\n  {code}\nend");
                wrong(&code, "x", &["`x`", "cannot be saved"]);
            }
            let code = format!("x = {fresh}");
            wrong(
                &inside(&param, &code),
                &code,
                &["`x`", "cannot be assigned"],
            );
        }
    }
    let words = ["the struct belongs to the caller", "`x.with`"];
    wrong(&inside("x : borrow Point", "y = x"), "x", &words);
    let shown = "the hash belongs to the caller";
    wrong(
        &inside(&format!("x : borrow {AGES}"), "y = x"),
        "x",
        &[shown],
    );
    let shown = "another set cannot be assigned";
    let set = inside(&format!("x : borrow mut {IDS}"), "x = Set[1]");
    wrong(&set, "x = Set[1]", &[shown]);
    for code in [
        "user = User.new(place: x)",
        "User.new.place = x",
        "[Point.new] << x",
        "points = [Point.new]\npoints[0] = x",
        "line = Line.new.with(from: x)",
    ] {
        wrong(
            &inside("x : borrow Point", code),
            "x",
            &["`x`", "cannot be saved"],
        );
    }
}

#[test]
fn a_copy_of_a_struct_can_be_saved() {
    let code =
        "a = line.with\nb = line.from\na.width = 5\nb.x = 5\nstore(line.from)\nc = [line.to]";
    fine(&inside("line : borrow Line", code));
    fine("def f(line : borrow Line) : Line\n  line.with\nend");
    fine("def f(line : borrow Line) : Point\n  line.from\nend");
}

#[test]
fn one_struct_twice() {
    for (code, name) in [
        ("swap(p, p)", "`p`"),
        ("swap(b: p, a: p)", "`p`"),
        ("swap(points[0], points[1])", "`points`"),
        ("join(line, line.from)", "`line`"),
        ("join_all(points, points[0])", "`points`"),
        ("p.take(p)", "`p`"),
        ("p.look(p)", "`p`"),
        ("points[0].take(points[1])", "`points`"),
        ("swap(shelf.first, shelf.first)", "`shelf.first`"),
        ("swap(user.place, user.place)", "`user.place`"),
        ("[1].each { |n| swap(p, p) }", "`p`"),
        ("same(p, q)\nswap(p, p)", "`p`"),
    ] {
        let found = found(code);
        assert_eq!(found.len(), 1, "{code}: {found:?}");
        assert!(found[0].1.contains("twice"), "{code}: {found:?}");
        assert!(found[0].1.contains(name), "{code}: {found:?}");
    }
    wrong(
        "swap(p, p)",
        "swap(p, p)",
        &["a struct that is being changed"],
    );
    let words = ["an array that is being changed"];
    wrong(
        "join_all(points, points[0])",
        "join_all(points, points[0])",
        &words,
    );
    let choice = "def f(a : borrow mut Point, b : borrow Point)\nend\nf(p, ready ? p : q)";
    wrong(choice, "f(p, ready ? p : q)", &["`p` twice"]);
    for code in [
        "swap(p, q)",
        "swap(line.from, line.to)",
        "same(p, p)",
        "same(points[0], points[1])",
        "add(p, p)",
        "add(points[0], points[1])",
        "p.see(p)",
        "p.take(q)",
        "p.take(p.with)",
        "move_right(p, p.x)",
        "move_right(p, p.length)",
        "fill_bag(bag, bag.items)",
        "swap(shelf.first, shelf.second)",
        "swap(shelf.first, user.place)",
    ] {
        fine(code);
    }
}

#[test]
fn one_hash_or_set_twice() {
    for (code, name) in [
        ("merge(ages, ages)", "`ages`"),
        ("merge(ages.each { |k, v| puts k }, ages)", "`ages`"),
        ("merge(to: ages, from: ages)", "`ages`"),
        ("merge(shelf.ages, shelf.ages)", "`shelf.ages`"),
        ("merge(ready ? ages : other_ages, ages)", "`ages`"),
        ("unite(ids, ids)", "`ids`"),
        ("unite(ids, ids << 1)", "`ids`"),
    ] {
        wrong(code, code, &[name, "twice"]);
    }
    wrong("merge(ages, ages)", "merge(ages, ages)", &["a hash that"]);
    wrong("unite(ids, ids)", "unite(ids, ids)", &["a set that"]);
    let inner = "point = by_name[\"a\"]\nat(by_name, point) if point";
    fine(inner);
    for code in [
        "merge(ages, other_ages)",
        "merge(shelf.ages, shelf.other_ages)",
        "unite(ids, other_ids)",
        "merge({\"a\" => 1}, ages)",
    ] {
        fine(code);
    }
}

/// One value under two names is not noticed, as with arrays.
#[test]
fn two_names_are_not_noticed() {
    fine("a = ages\nmerge(a, ages)");
    fine("a = ids\nunite(a, ids)");
}

#[test]
fn a_struct_that_nobody_can_change() {
    for (value, reason) in [
        ("Point.new", "it is a copy"),
        ("make()", "it is a copy"),
        ("points.first!", "it is a copy"),
        ("p.with(x: 1)", "it is a copy"),
        ("ready ? p : q", "it is a copy"),
        ("ORIGIN", "constant `ORIGIN`"),
        ("user.home", "field `home`"),
        ("named.spot", "its own setter"),
    ] {
        let code = format!("move_right({value}, 2)");
        wrong(&code, &code, &["`borrow mut`", reason]);
        fine(&format!("show({value})"));
    }
    let code = "error Lost\n  at : Point = Point.new\nend\nbegin\n  raise Lost.new\nrescue e : Lost\n  \
                move_right(e.at, 1)\nend";
    wrong(code, "move_right(e.at, 1)", &["in an error"]);
    let default = "def f(point : borrow mut Point = Point.new)\nend";
    wrong(default, "Point.new", &["`point`", "copy"]);
    fine("def f(point : borrow Point = Point.new)\nend\nf");
    fine("def f(a : borrow Point, b : borrow Point = a)\nend\nf(p)");
    fine("def f(ages : borrow mut Hash(String, Int) = {})\nend\nf");
    let star = "def move_all(point : borrow mut Point)\nend\n";
    wrong(
        &format!("{star}move_all(*points)"),
        "move_all(*points)",
        &["`point`", "`*`"],
    );
    fine(&format!("{star}move_all(*points, point: p)"));
    fine("def many(point : borrow mut Point, *parts : Int)\nend\nmany(p, *[1])");
    fine("show(*points)");
    // The operator works with a copy of `self`.
    let own = "struct Own\n  x : Int = 0\n  def +(n : Int) : Int\n    change(self)\n    n\n  end\nend\n\
               def change(own : borrow mut Own)\nend";
    wrong(own, "change(self)", &["works with a copy"]);
    let lambda = "struct Own\n  x : Int = 0\n  def f\n    g = ->() { change(self) }\n  end\nend\n\
                  def change(own : borrow mut Own)\nend";
    wrong(lambda, "change(self)", &["the lambda sees a copy"]);
}

/// A method that gives `self` to `borrow mut` changes the struct.
#[test]
fn a_method_can_change_through_a_call() {
    wrong("make().go", "make().go", &["`go` changes the struct"]);
    wrong("ORIGIN.go", "ORIGIN.go", &["`go` changes the struct"]);
    wrong("Line.new.shift", "Line.new.shift", &["changes the struct"]);
    fine("p.go\nline.shift");
}

#[test]
fn a_condition_cannot_change() {
    let code = "def f(point : borrow mut Point) : Bool\n  point.x = 1\n  true\nend\n\
                case 1\nin 1 if f(p) then puts 1\nin _ then puts 2\nend";
    let found = found(code);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.contains("changes field `x`"), "{found:?}");
}

#[test]
fn what_borrow_protects() {
    let bag = "bag : borrow Bag";
    fine(&inside(
        bag,
        "bag.items << 1\nbag.ages[\"a\"] = 1\nx = bag.items\nx << 1",
    ));
    wrong(
        &inside(bag, "bag.place.x = 1"),
        "bag.place.x",
        &["borrow mut Bag"],
    );
    wrong(
        &inside(bag, "bag.items = []"),
        "bag.items",
        &["borrow mut Bag"],
    );
    let points = "x : borrow Hash(String, Point)";
    let words = ["`x`", "borrow mut Hash(String, Point)"];
    wrong(
        &inside(points, "x[\"a\"]?.move(3)"),
        "x[\"a\"]?.move(3)",
        &words,
    );
    fine(&inside(
        points,
        "y = x[\"a\"]\ny.x = 1 if y\nputs x[\"a\"]?.length",
    ));
    let users = "x : borrow Hash(String, User)";
    fine(&inside(users, "u = x[\"a\"]\nu.name = \"\" if u"));
}

#[test]
fn blocks_and_lambdas() {
    for (ty, reads, changes) in [
        ("Point", "puts x.x", "x.x = 1"),
        (AGES, "puts x.size", "x[\"a\"] = 1"),
        (IDS, "puts x.size", "x << 1"),
    ] {
        let param = format!("x : borrow {ty}");
        fine(&inside(&param, &format!("[1].each {{ |n| {reads} }}")));
        let found = found(&inside(&param, &format!("[1].each {{ |n| {changes} }}")));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].1.contains("borrow mut"), "{found:?}");
        for param in [param.clone(), format!("x : borrow mut {ty}")] {
            let code = inside(&param, &format!("f = ->() {{ {reads} }}"));
            wrong(&code, "x", &["`x`", "lambda"]);
        }
    }
}

#[test]
fn the_block_of_the_same_call() {
    for (code, place, name) in [
        ("grow(p) { p.x }", "p", "`p`"),
        ("grow(p) { p.x = 1\n1 }", "p", "`p`"),
        (
            "grow(line.from) { line.from.x }",
            "line.from",
            "`line.from`",
        ),
        ("grow(line.from) { line.size }", "line.size", "`line.from`"),
        ("grow(line.from) { puts line\n1 }", "line", "`line.from`"),
        ("grow(points[0]) { points[1].x }", "points", "`points`"),
        ("watch(p) { p.x = 1\n1 }", "p.x", "`p`"),
        (
            "watch(p) { move_right(p, 1)\n1 }",
            "move_right(p, 1)",
            "`p`",
        ),
        (
            "watch(line.from) { line.from = Point.new\n1 }",
            "line.from",
            "`line.from`",
        ),
        ("fill(ages) { ages.size }", "ages", "`ages`"),
    ] {
        wrong(code, place, &[name, "the call of this block"]);
    }
    for code in [
        "grow(p) { q.x }",
        "grow(line.from) { line.to.x }",
        "grow(line.from) { line.width }",
        "watch(p) { p.x }",
        "watch(line.from) { line.to.x = 1\n1 }",
        "fill(ages) { other_ages.size }",
    ] {
        fine(code);
    }
}

#[test]
fn the_block_of_parallel_map() {
    let words = ["works with copies", "`p`"];
    let code = "[1].parallel_map(limit: 2) { |n| move_right(p, n) }";
    wrong(code, "move_right(p, n)", &words);
    let code = "[1].parallel_map(limit: 2) { |n| [1].each { |m| move_right(p, n) } }";
    wrong(code, "move_right(p, n)", &words);
    let own = "[1].parallel_map(limit: 2) { |n|\n  own = p\n  move_right(own, n)\n  own.x\n}";
    fine(own);
    fine("[1].parallel_map(limit: 2) { |n| show(p) }");
    fine(&inside(
        "x : borrow Point",
        "puts [1].parallel_map(limit: 2) { |n| x.x + n }",
    ));
}

#[test]
fn a_child_has_the_same_signature() {
    let code = |own: &str| {
        format!(
            "class Child < Shelf\n  def put(line : {own}, ages : borrow Hash(String, Int))\n  end\nend"
        )
    };
    fine(&code("borrow Line"));
    for own in ["Line", "borrow mut Line"] {
        let source = format!("{START}{}", code(own));
        let errors = lower(&parse(&source).unwrap()).program.unwrap_err();
        assert_eq!(errors.len(), 1, "{own}: {errors:?}");
        assert!(errors[0].message.contains("`line`"), "{errors:?}");
    }
}
