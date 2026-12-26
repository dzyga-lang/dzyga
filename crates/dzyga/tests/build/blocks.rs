//! Blocks: own functions and methods with `&block`, `loop`, `break`, `next` and `return`.

use super::*;

#[test]
fn example_with_blocks() {
    let folder = save("blocks_example", "");
    let example = repo("examples/blocks.dzg");
    let example = example.to_str().unwrap();
    let output = folder.join("blocks");
    let output = output.to_str().unwrap();
    let built = dzyga(&folder, &["build", "-o", output, example]);
    assert_eq!(built, done(""));
    let expected = fs::read_to_string(repo("examples/blocks.out")).unwrap();
    assert_eq!(program(&folder, "blocks"), done(&expected));
}

#[test]
fn leaving_a_block() {
    let source = r##"
def first_big(items : borrow Array(Int), limit : Int) : Int
  for i in 0...3
    items.each do |x|
      items.each do |y|
        next if y < limit
        return x * 100 + y + i if y > limit
      end
    end
  end
  -1
end
items = [1, 5, 9]
puts first_big(items, 5), first_big(items, 50)
r = items.map { |x| next 0 if x == 5
  x }
puts r
def early(items : borrow Array(Int)) : nil
  items.each { |x| return nil if x == 5
  puts x }
  puts "end"
end
early(items)
early([1])
for i in 0..2
  items.each { |x| break if x == i * 4 + 1
  puts x }
  items << i
end
puts items
z = loop { break }
puts z == nil
"##;
    same_done("blocks_leave", source);
}

#[test]
fn break_with_a_value() {
    let source = r##"
xs = [1, 2, 3]
xs.each_slice(2) { |p| break }
puts "a"
a = xs.find { |x| break 7 if x == 2
  x == 9 }
puts a ?? 0
b = xs.any? { |x| break x == 2 if x > 1
  false }
puts b
def f(xs : borrow Array(Int)) : Int
  xs.map { |x| return x + 40 if x > 1
    x }
  0
end
puts f(xs)
c = xs.reduce(0) { |s, x| break 99 if x == 3
  s + x }
puts c
k = xs.map { |x| loop { break x * 3 } }
puts k
xs.each do |x|
  loop do
    x += 1
    break if x > 5
    next if x == 4
    puts x
  end
end
w = 0
while w < 3
  w += 1
  xs.each { |x| next if x == 2
    puts x * w }
end
"##;
    same_done("blocks_break", source);
}

#[test]
fn loops_that_only_return() {
    let source = r##"
def f(n : Int) : Int
  loop do
    n += 1
    return n if n > 10
  end
end
puts f(1)
x = loop { break 5 }
puts x + 1
"##;
    same_done("blocks_loop", source);
}

#[test]
fn variables_outside() {
    let source = r##"
name = 0
last : Int? = nil
f = 0.5
items = [1, 2, 3]
items.each do |x|
  name += x
  last = x if x < 3
  f *= 2.0
  items2 = [x]
  items2.each { |y| name += y * 10
  f += 0.25 }
end
puts name, last ?? -1, f
sum = 0
(1..4).each { |i| (i..4).each { |j| sum += i * j } }
puts sum
kept = [0]
items.each { |x| kept = [x, x] }
puts kept
items.each { |x| kept << x }
puts kept
struct Counter
  n : Int
end
c = Counter.new(n: 0)
items.each do |x|
  [10, 20].each do |y|
    c.n += y
    items[0] += 1
    c = Counter.new(n: c.n + x)
    items[x - x] += 1
  end
end
puts c, items
"##;
    same_done("blocks_outside", source);
}

#[test]
fn block_passed_on() {
    let source = r##"
def twice(&block : Int -> Int) : Int
  (try block.call(1)) + (try block.call(2))
end
def more(items : borrow Array(Int), &block : Int -> nil) : nil
  try items.each(&block)
  puts "after"
end
def deep(items : borrow Array(Int), &block : Int -> nil) : nil
  try more(items, &block)
  puts "after deep"
end
puts twice { |x| x * 10 }
deep([1, 2, 3]) { |x| puts x }
deep([1, 2, 3]) { |x| puts x
  break if x == 2 }
puts "x"
puts [1, 2].map(&:abs)
def find_in(items : borrow Array(Int), wanted : Int) : Int
  deep(items) { |x| return x * 100 if x == wanted }
  -1
end
puts find_in([1, 2, 3], 2), find_in([1, 2], 9)
def quiet(items : borrow Array(Int), &block : Int -> nil) : nil
  try items.each { |x| try block.call(x) }
  nil
end
quiet([1]) { |x| puts x }
"##;
    same_done("blocks_passed", source);
}

#[test]
fn values_of_blocks() {
    let source = r##"
struct Point
  x : Int
  y : Int
  def +(other : Point) : Point
    Point.new(x: x + other.x, y: y + other.y)
  end
  def sum : Int
    x + y
  end
end
enum Shape
  circle(r : Float)
  square(side : Int)
  empty
end
ps = [1, 2, 3].map { |i| Point.new(x: i, y: i * i) }
puts ps
puts ps.map { |p| p.sum }
puts ps.map(&:sum), ps.map(&:y)
total = ps.reduce(Point.new(x: 0, y: 0)) { |a, b| a + b }
puts total
found = ps.find { |p| p.x == 2 }
puts found
puts found?.y ?? 0
puts ps.find { |p| p.x == 20 }?.y ?? -1
ms = ps.map { |p| p.x > 1 ? p.x : nil }
puts ms
ss = ps.map { |p| p.x == 1 ? Shape.circle(1.5) : Shape.square(p.y) }
puts ss
ss.each do |s|
  case s
  in :circle(r) then puts r
  in :square(n) then puts n
  in :empty then puts "e"
  end
end
puts ps.map { |p| (p.x, p.y > 1) }
puts ps.map { |p| p.x > 1 }
puts ps.select { |p| p.x > 1 }.map { |p| p.x..p.y }
xs = ps.map { |p| p.with(x: 0) }
puts xs, ps
ps.each { |p| p.x = 100
  puts p }
puts ps
puts ps.sort_by { |p| -p.x }, ps.max_by { |p| p.y }, ps.min_by { |p| p.y }
"##;
    same_done("blocks_values", source);
}

#[test]
fn values_and_defaults() {
    let source = r##"
struct P
  x : Int
  def big?(&block : Int -> Bool) : Bool
    try block.call(x)
  end
  def <=>(o : P) : Int
    x <=> o.x
  end
end
ps = [P.new(x: 1), P.new(x: 5)]
ps[0].x = 7
ps.each { |p| puts p.big? { |x| x > 2 } }
def mut(items : borrow mut Array(P), &block : P -> Int) : nil
  for i in 0...items.size
    items[i].x = try block.call(items[i])
  end
  items << P.new(x: 0)
  nil
end
mut(ps) { |p| p.x * 2 }
puts ps, ps.sort, ps.max?.x ?? 0, ps.sort[0].x, ps.sort.first?.x ?? 1
def deflt(n : Int = 3, m : Int = n * 2, &block : Int -> nil) : nil
  try block.call(n + m)
end
deflt { |x| puts x }
deflt(1) { |x| puts x }
deflt(m: 1) { |x| puts x }
opt : Int? = 4
puts [1, 2].map { |x| opt }, [1, nil, 3].map { |x| x ?? 9 }, [1, nil, 3].select { |x| x }
puts [1, nil].include?(nil), [:a, :b].include?(:b), [:a, :b].map { |s| s == :a }
puts [(1, 2), (3, 4)].map { |(a, b)| a * b }
[(1, 2), (3, 4)].each { |(a, b)| puts a + b }
puts [(2, 1), (1, 5)].map { |t| t == (2, 1) }
def fl(x : Float, &block : Float -> Float) : Float
  try block.call(x)
end
puts fl(2) { |x| x / 4 }
puts fl(2) { |x| 3.0 }
v = [1, 2].each { |x| puts x }.map { |x| x * 5 }
puts v
w = if v.size > 1 then v.map { |x| x } else [0] end
puts w
puts "#{v.map { |x| x + 1 }} and #{v.any? { |x| x > 5 }}"
q = v.find { |x| x > 5 }
if q != nil
  puts q + 1
end
puts v.first! + v.max!
puts v.find! { |x| x == 5 }
puts v.each_with_index { |x, i| puts i }.size
def g : Int
  [1, 2, 3].each do |x|
    [4, 5].each do |y|
      return x * y if x + y == 7
    end
  end
  0
end
puts g
def nothing(xs : borrow Array(Int))
  xs.each { |x| break if x == 2 }
end
nothing([1, 2])
def nobody(xs : borrow Array(Int)) : nil
  xs.map { |x| x }
  nil
end
nobody([1])
"##;
    same_done("blocks_mix", source);
}

#[test]
fn methods_with_a_block() {
    let source = r##"
struct Box
  private n : Int
  w : Int
  def grow(times : Int, by : Int = n + 1, &block : (Int, Int) -> Int) : Int
    for i in 0...times
      n += try block.call(n, i)
      w += by
    end
    hidden + n
  end
  private def hidden : Int
    n * 1000
  end
  def show(&block : Int -> nil) : nil
    try block.call(n)
  end
end
b = Box.new(n: 1, w: 2)
puts b.grow(3) { |a, i| a + i }
puts b.w
b.show { |n| puts n }
b.show { |n| b.w = 7
  puts b.w }
puts b.grow(2, by: 5) { |a, i| 1 }, b.w
bs = [b, b]
bs[1].grow(1) { |a, i| 5 }
bs[0].show { |n| puts n }
bs[1].show { |n| puts n }
puts b.w
"##;
    same_done("blocks_methods", source);
}

#[test]
fn blocks_with_forall() {
    let source = r##"
def apply(x : T, &block : T -> U) : U forall T, U
  try block.call(x)
end
def both(a : T, b : T, &block : (T, T) -> Bool) : T forall T
  (try block.call(a, b)) ? a : b
end
def each_two(items : borrow Array(T), &block : T -> nil) : nil forall T
  for item in items
    try block.call(item)
    try block.call(item)
  end
end
struct Pair(A, B)
  a : A
  b : B
  def swap(&block : (A, B) -> C) : C forall C
    try block.call(a, b)
  end
  def on(&block : A -> nil) : nil
    try block.call(a)
  end
end
puts apply(5) { |x| x * 1.5 }
puts apply(5) { |x| x > 1 }
puts apply(1.5) { |x| apply(x) { |y| y + x } }
puts both(1, 2) { |a, b| a > b }, both(1.5, 0.5) { |a, b| a > b }
each_two([1, 2]) { |x| puts x }
each_two([true]) { |x| puts x }
p = Pair(Int, Float).new(a: 1, b: 2.5)
puts p.swap { |a, b| b * a }
puts p.swap { |a, b| (b, a) }
p.on { |a| puts a }
Pair(Bool, Int).new(a: true, b: p.a).on { |a| puts a }
struct P
  x : Int
end
def all(items : borrow Array(T), &block : T -> U) : Array(U) forall T, U
  try items.map(&block)
end
puts all([1, 2]) { |x| x * 0.5 }, all([1.5]) { |x| P.new(x: 1) }, all([P.new(x: 4)]) { |one| one.x }
"##;
    same_done("blocks_forall", source);
}

/// Nobody calls the block, so nobody builds it.
#[test]
fn block_that_is_not_called() {
    let source = "def f(&block : Int -> nil) : nil\n  puts 1\nend\nf { |x| puts ENV[\"A\"] }";
    same_done("blocks_unused", source);
}

#[test]
fn panics_in_blocks() {
    for (name, source, place, reason) in [
        (
            "own",
            "def run(&block : Int -> Int) : Int\n  try block.call(5)\nend\nxs = [1, 2]\n\
             xs.each do |x|\n  run { |n| xs[n + x] }\nend",
            "6:13",
            "",
        ),
        (
            "function",
            "def run(n : Int, &block : Int -> Int) : Int\n  (try block.call(n)) / (n - n)\nend\n\
             puts [1].map { |x| run(x) { |y| y } }",
            "2:3",
            "",
        ),
        (
            "requires",
            "def half(n : Int, &block : Int -> Int) : Int\n  requires n > 0\n  \
             try block.call(n / 2)\nend\n[1, 0].each { |n| puts half(n) { |x| x } }",
            "5:24",
            "contract of `half` is broken: `requires n > 0`",
        ),
        (
            "ensures",
            "def half(n : Int, &block : Int -> Int) : Int\n  ensures result > 1\n  \
             try block.call(n / 2)\nend\nputs half(8) { |x| x }\nputs half(2) { |x| x }",
            "2:3",
            "contract of `half` is broken: `ensures result > 1`",
        ),
        (
            "overflow",
            "puts [9223372036854775807].map { |x| x + 1 }",
            "1:38",
            "`Int` overflow",
        ),
        (
            "nil",
            "puts [1].find! { |x| x == 5 }",
            "1:6",
            "`find!` got `nil`",
        ),
        (
            "constant",
            "def f(&block : Int -> Int) : Int\n  (try block.call(1)) + LIMIT\nend\n\
             puts f { |x| x }\nLIMIT = 5",
            "2:25",
            "",
        ),
    ] {
        same_panic(&format!("blocks_panic_{name}"), source, place, reason);
    }
}

#[test]
fn adding_while_a_block_goes_over_the_array() {
    let source = "xs = [1, 2]\nxs.each { |x| xs << x }";
    same_panic("blocks_push", source, "2:15", "");
    let source = r##"
def stop(items : borrow mut Array(Int)) : Int
  items.each { |x| [1].each { |y| return x if x == 2 } }
  0
end
xs = [1, 2, 3]
xs.each { |x| break if x == 2 }
xs << 4
puts stop(xs)
xs << 5
for i in 0...2
  xs.each { |x| xs.each { |y| break } }
  xs << i
end
puts xs, xs.map { |x| x }.size
"##;
    same_done("blocks_push_after", source);
}

/// Each way to call a block takes its own number of calls out of the ten thousand.
#[test]
fn depth_of_calls() {
    for (name, call, cost) in [
        ("each", "[n].each { |x| down(x) }", 3),
        ("map", "[n].map { |x| down(x) }", 3),
        ("reject", "[n].reject { |x| down(x) == 5 }", 5),
        ("own", "run(n) { |x| down(x) }", 3),
        ("loop", "loop { break down(n) }", 3),
        ("native", "[n].sort_by { |x| down(x) }", 5),
    ] {
        let source = |start: usize| {
            format!(
                "def run(n : Int, &block : Int -> Int) : Int\n  try block.call(n)\nend\n\
                 def down(n : Int) : Int\n  return 0 if n == 0\n  n -= 1\n  {call}\n  n\nend\n\
                 def start(n : Int) : Int\n  n == 0 ? down({deep}) : start(n - 1)\nend\n\
                 puts start({start})",
                deep = 1000,
            )
        };
        let edge = 10_000 - 1000 * cost;
        let mut codes = Vec::new();
        for start in edge - 6..edge + 4 {
            codes.push(same(&format!("blocks_depth_{name}"), &source(start)).0);
        }
        assert!(codes.contains(&Some(0)), "{name} {codes:?}");
        assert!(codes.contains(&Some(1)), "{name} {codes:?}");
    }
}

/// An own comparison inside a method is a call too.
#[test]
fn depth_of_comparisons() {
    for (name, call) in [
        ("sort", "vs.sort.size"),
        ("max", "vs.max?.n ?? 0"),
        ("sort_by", "vs.sort_by { |v| v }.size"),
        ("min_by", "vs.min_by { |v| v }?.n ?? 0"),
        ("include", "vs.include?(V.new(n: 2)) ? 1 : 0"),
        ("each", "vs.each { |v| return 5 if v == vs[1] }.size"),
        ("one", "[vs[0]].sort.size"),
    ] {
        let mut codes = Vec::new();
        for start in 9988..10_000 {
            let source = format!(
                "struct V\n  n : Int\n  def <=>(other : V) : Int\n    zero + n - other.n\n  end\n  \
                 def ==(other : V) : Bool\n    zero + n == other.n\n  end\n  def hash : Int\n    n\n  end\nend\n\
                 def zero : Int\n  0\nend\n\
                 def start(vs : borrow Array(V), n : Int) : Int\n  \
                 n == 0 ? last(vs) : start(vs, n - 1)\nend\n\
                 def last(vs : borrow Array(V)) : Int\n  {call}\nend\n\
                 puts start([V.new(n: 1), V.new(n: 2)], {start})"
            );
            codes.push(same(&format!("blocks_compare_{name}"), &source).0);
        }
        assert!(codes.contains(&Some(0)), "{name} {codes:?}");
    }
}

#[test]
fn blocks_that_are_not_supported() {
    let text = |what: &str| format!("not supported yet: {what}");
    let lambda = "f = ->(x : Int) { x + 1 }\nputs [1].map(&f)";
    check_errors(
        "blocks_no_lambda",
        lambda,
        &[
            ("1:5", &text("a lambda")),
            ("2:6", &text("a call with a block")),
        ],
    );
    let methods = "xs = [1, 2]\nyes, no = xs.partition { |x| x > 1 }\ng = xs.group_by { |x| x }\n\
                   m = xs.parallel_map(limit: 2) { |x| x }";
    check_errors(
        "blocks_no_methods",
        methods,
        &[
            ("2:11", &text("method `partition`")),
            ("3:5", &text("method `group_by`")),
            ("4:5", &text("method `parallel_map`")),
        ],
    );
    let rescue = "error Bad\nend\ndef f(x : Int) : Int raises Bad\n  raise Bad.new if x > 1\n  x\nend\n\
                  [1].each do |x|\n  begin\n    puts try f(x)\n  rescue e : Bad\n    puts 2\n  end\nend";
    let folder = save("blocks_no_rescue", rescue);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1), "{errors}");
    assert!(
        errors.contains(&format!("a.dzg:8:3: {}", text("handling errors here"))),
        "{errors}"
    );
}

#[test]
fn elements_that_the_build_cannot_keep() {
    let source = "xs = [1]\nputs xs.map { |x| {1 => x} }\nputs xs.map { |x| nil }";
    let folder = save("blocks_elements", source);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1), "{errors}");
    for (place, ty) in [("2:6", "Hash(Int, Int)"), ("3:6", "nil")] {
        let start = format!("a.dzg:{place}: not supported yet: elements of type `{ty}`");
        assert!(errors.contains(&start), "{errors}");
    }
}

#[test]
fn owners_of_arrays_in_blocks() {
    for (name, source, expected) in [
        (
            "second_owner",
            "kept = [0]\n[1, 2, 3].each_slice(2) { |part| kept = part }\nkept << 4\nputs kept",
            "[3, 4]\n",
        ),
        (
            "new_array",
            "items = [1, 2]\nitems.each do |x|\n  items = [x]\n  items << 7\nend\nputs items",
            "[2, 7]\n",
        ),
        (
            "all_owners",
            "all : Array(Array(Int)) = []\n[1, 2, 3].each_slice(2) { |part| all << part }\n\
             all[0] << 9\nputs all, all.map { |x| [x] }, all.flat_map { |x| [x, [0]] }",
            "[[1, 2, 9], [3]]\n[[[1, 2, 9]], [[3]]]\n[[1, 2, 9], [0], [3], [0]]\n",
        ),
    ] {
        let output = same_with_gc(&format!("blocks_{name}"), source);
        assert_eq!(output, expected, "{source}");
    }
}

#[test]
fn array_without_borrow_in_a_function_with_a_block() {
    let source = "def f(items : Array(Int), more : Array(Int), &block : Int -> nil) : nil\n  \
                  items << 1\n  try more.each { |x| try block.call(x) }\n  nil\nend\na = [5]\n\
                  f(a, a) { |x| puts x }\nf([1], a.map { |x| x }) { |x| puts x }\n\
                  f(a, [3]) { |x| a << x }\nputs a";
    let end = same("blocks_no_borrow", source);
    assert_eq!(end, done("5\n1\n5\n1\n[5, 1, 1, 3]\n"));
    // The parameter gets another array, and the variable of the caller keeps its own.
    let source = "def f(items : Array(Int), &block : Int -> nil) : nil\n  items = [9]\n  \
                  try block.call(items[0])\nend\na = [5]\nf(a) { |x| puts x }\nputs a";
    assert_eq!(same_done("blocks_no_borrow_new", source), "9\n[5]\n");
}

/// The code of such a function has no end.
#[test]
fn function_calls_itself_with_a_block() {
    for (name, call) in [
        ("same", "walk(n - 1, &block)"),
        ("new", "walk(n - 1) { |x| try block.call(x) }"),
        ("inside", "[n - 1].each { |m| try walk(m, &block) }"),
    ] {
        let source = format!(
            "def walk(n : Int, &block : Int -> nil) : nil\n  return nil if n == 0\n  \
             try block.call(n)\n  try {call}\nend\nwalk(3) {{ |x| puts x }}"
        );
        let folder = save(&format!("blocks_endless_{name}"), &source);
        let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
        assert_eq!(code, Some(1), "{errors}");
        let start = "not supported yet: `walk` calls itself with a block";
        assert!(errors.starts_with("a.dzg:4:"), "{errors}");
        assert!(errors.contains(start), "{errors}");
    }
}

#[test]
fn too_many_blocks_inside_each_other() {
    let mut source = String::new();
    for i in 0..30 {
        let call = match i {
            0 => "  try block.call()\n".into(),
            i => format!("  try f{} {{ try block.call() }}\n", i - 1),
        };
        write!(
            source,
            "def f{i}(&block : () -> nil) : nil\n{call}{call}end\n"
        )
        .unwrap();
    }
    source += "f29 { puts 1 }";
    let folder = save("blocks_too_many", &source);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1), "{errors}");
    assert!(
        errors.contains("not supported yet: too many calls with blocks inside each other"),
        "{errors}"
    );
}
