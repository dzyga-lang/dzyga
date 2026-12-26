//! Arrays with several owners: names, fields, constants, elements, results.

use super::memory::memory;
use super::*;

const NODE: &str = "struct Node\n  n : Int\n  kids : Array(Node)\nend\n";

#[test]
fn every_place_for_an_array() {
    let source = r##"struct Point
  x : Int
end
struct Bag
  items : Array(Int)
  names : Array(String)
  points : Array(Point)?
  def all : Array(Int)
    self.items
  end
end
enum Found
  nothing
  some(items : Array(Int), rows : Array(Array(String)))
end
ITEMS = [1, 2]
NAMES = ["a#{ITEMS.size}"]
def take(items : Array(Int), names : Array(String)) : Array(String)
  items << 0
  names << "t#{items.size}"
  names
end
items = [1]
other = items
bag = Bag.new(items: items, names: NAMES, points: nil)
bag.points = [Point.new(x: 1)]
points = bag.points ?? []
points[0].x = 7
rows = [bag.all, ITEMS, other]
rows[2] << 5
names = take(rows[1], bag.names)
names << "n"
pair = (items, names)
found = Found.some(items: items, rows: [names, NAMES])
case found
in :some(of, all)
  of << 6
  all[0] << "z"
in :nothing then puts "no"
end
maybe : Array(Int)? = nil
puts maybe
maybe = items
maybe << 8 if maybe
made = [1, 2].map { |n| n > 1 ? items : [n] }
made[1] << 9
puts items, other, bag, rows, names, pair, found, maybe, made, ITEMS, NAMES
puts "#{pair} #{maybe} #{found}""##;
    same_with_gc("shared_places", source);
}

#[test]
fn a_second_name_sees_the_same_array() {
    let source = r##"struct Bag
  items : Array(Int)
end
LIMITS = [1, 2, 3]
def give(items : Array(Int)) : Array(Int)
  items
end
def see(name : String, items : Array(Int))
  other = items
  other << 4
  items[0] = 9
  puts name, items, other
  other = [1]
  other << 2
  puts items, other
end
items = [1, 2, 3]
see("name", items)
bag = Bag.new(items: [1])
copy = bag
see("field", copy.items)
puts bag
copy.items = [5]
puts bag, copy
see("constant", LIMITS)
puts LIMITS
rows = [[1], [2]]
see("element", rows[1])
row = rows[0]
rows[0] = [7]
puts rows, row
see("result", give(items))
puts items
items <<= 6
puts items"##;
    same_with_gc("shared_names", source);
}

#[test]
fn tree_of_structs() {
    let source = format!(
        "{NODE}def count(node : Node) : Int\n  sum = node.kids.size\n  for kid in node.kids\n    \
         sum += count(kid)\n  end\n  sum\nend\n\
         root = Node.new(n: 1, kids: [])\nfor i in 2..5\n  \
         root.kids << Node.new(n: i, kids: [Node.new(n: i * 10, kids: [])])\nend\n\
         root.kids[0].kids[0].n = 7\nputs root, count(root), root == root"
    );
    let output = same_with_gc("shared_tree", &source);
    assert!(output.ends_with("\n8\ntrue\n"), "{output}");
}

#[test]
fn array_inside_itself() {
    let source = format!(
        r##"{NODE}enum Tree
  leaf
  node(kids : Array(Tree))
end
root = Node.new(n: 1, kids: [])
root.kids << root
puts root, root.kids
root.kids << Node.new(n: 2, kids: root.kids)
puts root, root.kids[1], "#{{root.kids[0]}} #{{root.kids}}"
copy = root.kids[0]
puts copy
puts [root], (1, root), root.kids.join("|")
kids = [Tree.leaf]
kids << Tree.node(kids: [Tree.leaf])
puts Tree.node(kids: kids)
puts root == copy"##
    );
    let (code, output, errors) = same("shared_ring", &source);
    assert_eq!(code, Some(1));
    assert!(output.starts_with("Node(n: 1, kids: [Node(n: 1, kids: [Node(...)])])\n"));
    assert!(errors.contains("RecursionError: "), "{errors}");
}

/// The limit is 500 for everything together, and an array is a level too. `most` is how many values
/// inside each other are still fine.
#[test]
fn deep_nesting() {
    for (name, start, wrap, most) in [
        (
            "struct",
            "Node.new(n: 0, kids: [])",
            "Node.new(n: i, kids: [t])",
            249,
        ),
        ("enum", "Tree.leaf", "Tree.node(kids: [t])", 250),
        (
            "tuple",
            "Deep.new(rest: [])",
            "Deep.new(rest: [(i, t)])",
            166,
        ),
    ] {
        for (last, counts) in [
            ("puts t.to_s.size", &[most, most + 1, 600][..]),
            ("puts t == t", &[most, most + 1, 499, 600]),
            ("puts [t]", &[most - 1, most]),
            ("puts [t].join", &[most, most + 1]),
        ] {
            for count in counts {
                let source = format!(
                    "{NODE}enum Tree\n  leaf\n  node(kids : Array(Tree))\nend\n\
                     struct Deep\n  rest : Array((Int, Deep))\nend\n\
                     t = {start}\nfor i in 1..{count}\n  t = {wrap}\nend\nputs 1\n{last}\nputs 2"
                );
                let (code, _, errors) = same(&format!("shared_deep_{name}"), &source);
                assert!(*count != most - 1 || code == Some(0), "{errors}");
                assert!(
                    *count <= most || errors.contains("nested too deep"),
                    "{errors}"
                );
            }
        }
    }
}

const NOISY: &str = r##"struct Money
  n : Int
  log : Array(Int)
  def to_s : String
    self.log << self.n
    "$#{self.n}"
  end
end
struct Loose
  n : Int
  all : Array(Loose)
  def ==(other : Loose) : Bool
    self.all << Loose.new(n: 9, all: [])
    self.n == other.n
  end
  def hash : Int
    self.n
  end
end
struct Proud
  n : Int
  all : Array(Proud)
  def to_s : String
    all << Proud.new(n: 0, all: []) if all.size < 9
    all[0].n = 50
    "<#{self.n}>"
  end
end
"##;

#[test]
fn own_methods_change_the_array() {
    let source = format!(
        r##"{NOISY}log = [0]
wallet = [Money.new(n: 1, log: log), Money.new(n: 2, log: log)]
puts wallet, log
puts "a#{{wallet}}b#{{log}}c#{{wallet}}"
puts wallet.join("; "), log.size
puts (wallet, log), log.size
puts [wallet, wallet].to_s, log.size

team : Array(Proud) = []
team << Proud.new(n: 1, all: team) << Proud.new(n: 2, all: team)
puts team
puts team
puts team.join(" "), team.size, team[0]

le : Array(Loose) = []
x = [1, 2, 3].map {{ |n| Loose.new(n: n, all: le) }}
y = [1, 5, 3].map {{ |n| Loose.new(n: n, all: le) }}
puts x == y, le.size
puts x == x, le.size
puts [x] != [y], le.size
puts x == [x[0]], le.size
puts (1, x) == (2, x), le.size
puts (x, 1) == (x, 2), le.size
le << Loose.new(n: 1, all: le)
puts le == le, le.size"##
    );
    same_with_gc("shared_own", &source);
}

/// An own `==` is asked first, and only then the program finds out that it is too deep there.
#[test]
fn own_methods_in_deep_values() {
    for last in ["puts a == a", "puts a == b", "puts a.to_s.size"] {
        let source = format!(
            r##"struct Key
  n : Int
  def ==(other : Key) : Bool
    puts "=="
    self.n == other.n
  end
  def hash : Int
    self.n
  end
  def to_s : String
    puts "to_s"
    "k"
  end
end
struct Link
  key : Key
  more : Array(Link)
end
a = Link.new(key: Key.new(n: 1), more: [])
b = Link.new(key: Key.new(n: 2), more: [])
for i in 1..300
  a = Link.new(key: Key.new(n: i), more: [a])
  b = Link.new(key: Key.new(n: i == 298 ? 0 : i), more: [b])
end
{last}"##
        );
        same("shared_own_deep", &source);
    }
}

#[test]
fn array_grows_under_a_method_of_its_element() {
    let source = r##"struct Inner
  v : Int
  def bump(all : Array(Box)) : Int
    for i in 1..1000
      all << Box.new(name: "n#{i}", inner: Inner.new(v: i))
    end
    self.v += 5
    self.v
  end
end
struct Box
  name : String
  inner : Inner
  def grow(all : Array(Box)) : Int
    got = self.inner.bump(all)
    self.name = "#{self.name}!"
    got + self.inner.v
  end
  def each_part(all : Array(Box), &block : String -> nil) : Int
    block.call(self.name)
    push(all)
    self.name = "changed"
    block.call(self.name)
    self.inner.v
  end
  def also(all : Array(Box), n : Int = push(all), m : Int = self.inner.v) : Int
    self.inner.v += 1
    n + m + self.inner.v
  end
  def looks(all : Array(Box)) : String
    all[0].name = "other"
    push(all)
    self.name
  end
  def <<(all : Array(Box)) : Int
    push(all)
    self.inner.v += 1
    self.inner.v
  end
  def [](all : Array(Box)) : Int
    push(all)
    all[0] = Box.new(name: "new", inner: Inner.new(v: 90))
    self.inner.v
  end
  def +(all : Array(Box)) : Int
    push(all)
    all[0] = Box.new(name: "new", inner: Inner.new(v: 91))
    self.inner.v
  end
end
def push(all : Array(Box)) : Int
  for i in 1..1000
    all << Box.new(name: "p#{i}", inner: Inner.new(v: 0))
  end
  1
end
struct Shelf
  boxes : Array(Box)
end
all = [Box.new(name: "a", inner: Inner.new(v: 1))]
puts all[0].grow(all), all[0]
puts all[0].also(all), all[0], all[0].looks(all), all.size
all[0].each_part(all) do |x|
  puts x
  push(all)
  nil
end
puts all[0], all[0] << all, all[0][all], all[0] + all, all[0], all.size
shelf = Shelf.new(boxes: all)
puts shelf.boxes[0].grow(all), all[0], shelf.boxes[0].inner.bump(all), all[0]
own = Box.new(name: "own", inner: Inner.new(v: 1))
puts own.grow(all), own
rows = [[Box.new(name: "r", inner: Inner.new(v: 1))]]
puts rows[0][0].grow(rows[0]), rows[0][0], rows[0].size"##;
    same_with_gc("shared_self", source);
}

/// Big structs go to functions by pointer.
#[test]
fn big_struct_changes_under_its_method() {
    let wide = wide(17);
    let source = format!(
        "def push(all : Array(Wide)) : Int\n  for i in 1..100\n    all << Wide.new(a0: i)\n  end\n  \
         all[0].a0 = 70\n  1\nend\n\
         {}  def see(all : Array(Wide)) : Int\n    before = a0\n    push(all)\n    \
         before * 1000 + a0\n  end\n  def to_s : String\n    push(ALL) if ALL.size < 5\n    \
         \"wide #{{a0}} #{{a16}}\"\n  end\nend\n\
         ALL : Array(Wide) = []\nall = [Wide.new]\nputs all[0].see(all), all.size\n\
         def value(w : Wide, n : Int) : Int\n  w.a0 + n\nend\nputs value(all[0], all[0].see(all))\n\
         ALL << Wide.new(a0: 3)\nputs ALL[0]\nputs ALL.size, ALL[0]",
        wide.strip_suffix("end\n").unwrap()
    );
    same_with_gc("shared_wide", &source);
}

#[test]
fn adding_under_another_name_in_a_loop() {
    let reason = "`<<` changes the size of the array, but it is being iterated";
    let bag = "struct Bag\n  items : Array(Int)\nend\n";
    for (name, code, place) in [
        (
            "name",
            "a = [1, 2]\nb = a\nfor n in a\n  b << n\nend",
            "4:3",
        ),
        (
            "field",
            &format!(
                "{bag}bag = Bag.new(items: [1, 2])\nfor n in bag.items\n  bag.items << n\nend"
            ),
            "6:3",
        ),
        (
            "param",
            "def f(a : Array(Int), b : Array(Int))\n  for n in a\n    b << n\n  end\nend\nx = [1]\nf(x, x)",
            "3:5",
        ),
        (
            "function",
            "def add(b : Array(Int))\n  b << 1\nend\na = [1]\nfor n in a\n  add(a)\nend",
            "2:3",
        ),
        (
            "borrow",
            "def f(a : borrow Array(Int), b : Array(Int))\n  for n in a\n    b << n\n  end\nend\n\
             x = [1]\nf(x, x)",
            "3:5",
        ),
        ("block", "a = [1, 2]\nb = a\na.each { |n| b << n }", "3:14"),
        (
            "row",
            "rows = [[1]]\nrow = rows[0]\nfor n in rows[0]\n  row << n\nend",
            "4:3",
        ),
        (
            "constant",
            "ITEMS = [1]\ndef add : Int\n  ITEMS << 1\n  1\nend\nfor n in ITEMS\n  add()\nend",
            "3:3",
        ),
    ] {
        same_panic(&format!("shared_walk_{name}"), code, place, reason);
    }
}

/// The count of `for`s must go back whichever way the loop ends.
#[test]
fn adding_after_a_loop_over_a_shared_array() {
    let source = r##"def first(a : Array(Int)) : Int
  for n in a
    for m in a
      return n + m if m > 1
    end
  end
  0
end
def lend(items : borrow Array(Int), other : Array(Int)) : Int
  for n in items
    other << n
    return n if n > 1
  end
  0
end
def quiet(a : Array(Int))
  for n in a
    return if n == 2
  end
end
a = [1, 2]
b = a
puts first(a)
b << 3
puts lend(a, [1])
b << 4
quiet(b)
b << 5
for n in a
  break
end
b << 6
for n in b
  a = [7]
  a << n
  puts n
end
b << 8
puts a.find { |n| n > 3 }, b.any? { |n| n == 3 }
b << 9
puts a, b"##;
    same_with_gc("shared_after_walk", source);
}

#[test]
fn slices_and_stars() {
    let source = r##"def count(*parts : Int) : Int
  parts << 0
  parts.size
end
def words(*parts : String) : Array(String)
  parts
end
items = [1, 2, 3, 4]
puts items[1..], items[1...3], items[..1], items[4..], items[2..1]
part = items[1..2]
part << 9
puts part, items
first, *rest = items
rest << 5
puts first, rest, items
*start, last = items
a, *middle, z = items
puts start, last, a, middle, z
one, *none = [1]
puts one, none, none.size
x, *y = (1, 2, 3)
y << 4
puts x, y
puts [0, *items], [*items, 5, *items[..1]], [*1..3, 7], [*(1, 2), 3], [*items]
copy = [*items]
copy << 1
puts items.size, copy.size
puts count(*items), count(1, *items, 2), count(*1..4), count(*(1, 2)), count(*[])
puts words(*["a#{1}", "b"], "c")
puts(*items)
puts(*["x", "y"], "z")
puts(*1..2)
puts(*[])
maybe = [nil, *items, *1..2, *(8, 9)]
puts maybe
puts [true, *[false, true]], [:a, *[:b]], [[1], *[[2], [3]]], [1.5, *[2.5]]
points = [(1, "a"), (2, "b")]
(n, text), *others = points
puts n, text, others, points[1..]
b = [1, 2, 3, 4]
puts items == b, items != b, items == [1], items[..1] == [1, 2], [] == items, ["a"] == ["a#{""}"]
puts [1.5] == [1.5], [[1], [2]] == [[1], [2]], [true] == [false], [nil, 1] == [nil, 1], [:a] == [:a]
puts (items, 1) == (b, 1), [(1, "a")] == points[..0]"##;
    same_with_gc("shared_stars", source);
}

#[test]
fn slices_and_stars_that_panic() {
    for (name, code, place, reason) in [
        (
            "slice_end",
            "items = [1, 2]\nr = 0..-2\nputs items[r]",
            "3:6",
            "",
        ),
        ("slice_start", "puts [1, 2][5..]", "1:6", ""),
        (
            "parts",
            "a, b, *rest = [1]",
            "1:1",
            "the left side of `=` needs at least",
        ),
        (
            "parts_end",
            "items : Array(Int) = []\n*rest, a = items",
            "2:1",
            "the left side",
        ),
        ("endless", "puts [*(1..)]", "1:7", "range `1..` has no end"),
        (
            "no_start",
            "r = ..3\nputs [*r]",
            "2:7",
            "range `..3` has no start",
        ),
        (
            "many",
            "puts(*(1..20_000_000))",
            "1:6",
            "too many arguments: 20000000",
        ),
        (
            "join",
            "rows = [[1], [2]]\nputs rows.join",
            "2:6",
            "`join`: there is an `Array`",
        ),
        (
            "join_nil",
            "rows : Array(Array(Int)?) = [nil, [2]]\nputs rows.join",
            "2:6",
            "`join`: there is an `Array`",
        ),
    ] {
        same_panic(&format!("shared_panic_{name}"), code, place, reason);
    }
    assert_eq!(
        same_done(
            "shared_join_empty",
            "x : Array(Array(Int)) = []\nputs x.join, 1"
        ),
        "\n1\n"
    );
}

#[test]
fn panic_in_the_middle() {
    let fail = "def fail(n : Int) : Int\n  panic(\"no #{n}\")\nend\n\
                def use(a : Array(Int), b : Array(Int))\nend\nitems = [1]\nrows = [items]\n";
    for (name, code, place) in [
        ("push", "rows << [1, fail(2)]", "2:3"),
        ("call", "use(items, [fail(2)])", "2:3"),
        ("star", "puts [0, *items, fail(2)]", "2:3"),
        ("index", "rows[0] = [items[fail(2)]]", "2:3"),
    ] {
        same_panic(
            &format!("shared_middle_{name}"),
            &format!("{fail}{code}"),
            place,
            "no 2",
        );
    }
    let source = "rows : Array(Array(Int)) = [[1]]\nputs rows[0][3]";
    same_panic(
        "shared_middle_element",
        source,
        "2:6",
        "there is no element",
    );
}

/// A value for a call or a text is taken when it is computed, whatever happens after that.
#[test]
fn values_are_taken_in_order() {
    let source = r##"struct P
  x : Int
end
struct Box
  pos : P
  tags : Array(String)
end
def two(p : P, n : Int) : String
  "#{p} #{n}"
end
def change(all : Array(Box)) : Int
  all[0].pos.x = 50
  all[0].pos = P.new(x: all.size)
  all[0].tags << "t#{all.size}"
  for i in 1..50
    all << all[0]
  end
  all.size
end
def replace(rows : Array(Array(Int)), n : Int) : Int
  rows[0] = [n]
  n
end
all = [Box.new(pos: P.new(x: 1), tags: [])]
puts two(all[0].pos, change(all))
puts "#{all[0].pos} #{all[0].tags} #{change(all)} #{all[0]}"
puts all[0].pos, change(all), all[0].tags
box = all[0]
box.pos.x = 1
puts (box, change(all)), box == all[0], all[0].pos == P.new(x: change(all))
rows = [[1, 2]]
puts "#{rows[0]} #{replace(rows, 5)} #{rows[0]}"
row = rows[0]
row << replace(rows, 6)
rows[0] << replace(rows, 7)
rows[0][0] = replace(rows, 8)
puts row, rows
rows[0] += [] if false
puts rows"##;
    same_with_gc(
        "shared_order",
        &source.replace("rows[0] += [] if false\n", ""),
    );
}

// Memory

/// All of this must not take more memory with more passes.
#[test]
fn shared_arrays_are_freed() {
    let start = "struct Bag\n  items : Array(Int)\n  rows : Array(Array(Int))\nend\n\
                 def give(n : Int) : Array(Int)\n  [n, 1]\nend\nsum = 0\n";
    let pass = "a = [i, 2]\n  b = a\n  b << 3\n  bag = Bag.new(items: b, rows: [a, [i]])\n  \
                bag.rows << give(i)\n  c = [*a[1..], *bag.rows[2]]\n  \
                sum += bag.items.size + bag.rows[2].size + c.size\n";
    let code = format!("{start}for i in 1..2_000_000\n  {pass}end\nputs sum");
    let size = memory("shared_many", &code, "18000000\n");
    assert!(size < 100, "{size} MB");

    let code = "sum = 0\nfor i in 1..100_000\n  items : Array(Int) = []\n  other = items\n  \
                for n in 0...1000\n    other << n\n  end\n  more = [*(1..1000)]\n  \
                sum += items.size + more.size\nend\nputs sum";
    let size = memory("shared_big", code, "200000000\n");
    assert!(size < 100, "{size} MB");

    let code = format!(
        "{NODE}enum Ring\n  none\n  some(all : Array(Array(Ring)))\nend\nsum = 0\n\
         for i in 1..100_000\n  a = Node.new(n: i, kids: [])\n  \
         for k in 1..20\n    a.kids << Node.new(n: k, kids: a.kids)\n  end\n  \
         rows : Array(Array(Ring)) = [[]]\n  rows[0] << Ring.some(all: rows)\n  \
         sum += a.kids.size + rows.size\nend\nputs sum"
    );
    let size = memory("shared_rings", &code, "2100000\n");
    assert!(size < 100, "{size} MB");
}

#[test]
fn live_arrays_stay() {
    let source = r##"struct Bag
  names : Array(String)
  more : Array(Array(String))?
end
KEPT = ["const#{1}"]
def make(n : Int) : Array(String)
  ["a#{n}", "b#{n}"]
end
def hold(names : Array(String), n : Int) : Array(String)
  own = ["own#{n}"]
  trash(2000)
  [*names, *own, *names[1..]]
end
def trash(count : Int) : Int
  sum = 0
  for i in 1..count
    row = ["x#{i}"]
    other = [row, row]
    sum += other.size
  end
  sum
end
names = make(1)
bag = Bag.new(names: make(2), more: [make(3), names])
rows = [make(4), bag.names]
pair = (make(5), 1)
puts trash(100_000)
puts names, bag, rows, pair, KEPT
puts hold(make(6), 7)
rows[0] << "new#{8}"
puts trash(100_000), rows, bag"##;
    same_done("shared_live", source);
}

/// The GC goes over the arrays without calling itself, so it does not matter how long the chain is.
#[test]
fn long_chain_of_arrays() {
    let source = format!(
        "{NODE}top = Node.new(n: 0, kids: [])\nfor i in 1..100_000\n  \
         top = Node.new(n: i, kids: [top])\nend\nsum = 0\nfor i in 1..200_000\n  \
         a = [\"s#{{i}}\"]\n  b = a\n  sum += b.size\nend\nputs sum, top.kids[0].n"
    );
    let folder = save("shared_chain", &source);
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""));
    assert_eq!(program(&folder, "a"), done("200000\n99999\n"));
}

/// The code of a program whose arrays have one owner knows nothing about the GC.
#[test]
fn arrays_with_one_owner_need_no_heap() {
    // Then every array is in the heap.
    if env::var_os("DZYGA_SHARED").is_some() {
        return;
    }
    for name in ["sieve", "matrix"] {
        let source = fs::read_to_string(repo(&format!("bench/{name}.dzg"))).unwrap();
        let folder = save(&format!("shared_{name}"), &source);
        let copy = folder.with_extension("ll");
        // The script of `changed` can only change the code, so it writes a copy.
        let sed = format!("w {}", copy.display());
        assert_eq!(changed(&folder, &sed, ""), done(""));
        let code = fs::read_to_string(copy).unwrap();
        assert!(code.contains("define void @dzyga_main()"), "{name}");
        for word in ["call ptr @dzyga_heap", "ptr %heap", "%frame"] {
            assert!(!code.contains(word), "{name}: {word}");
        }
    }
}
