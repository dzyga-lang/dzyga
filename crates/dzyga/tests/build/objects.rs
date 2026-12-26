//! Objects of classes: compiled programs do the same as the interpreter.

use super::memory::memory;
use super::*;

#[test]
fn one_object_has_many_names() {
    let source = r##"struct Held
  item : Item
end
class Item
  writable name : String
end
class Shelf
  item : Item
  all : Array(Item)
end
enum Slot
  empty
  full(item : Item)
end
item = Item.new(name: "a")
held = Held.new(item: item)
shelf = Shelf.new(item: item, all: [item, item])
pair = (item, 1)
slot = Slot.full(item)
maybe : Item? = item
def all(item : Item, held : Held, shelf : Shelf, pair : (Item, Int), slot : Slot, maybe : Item?)
  inside, count = pair
  names = [item.name, held.item.name, shelf.item.name, shelf.all[1].name, inside.name]
  puts names, slot, maybe
end
shelf.all[0].name = "array"
all(item, held, shelf, pair, slot, maybe)
held.item.name = "struct"
all(item, held, shelf, pair, slot, maybe)
shelf.item.name = "field"
all(item, held, shelf, pair, slot, maybe)
case slot
in :full(found) then found.name = "variant"
in :empty then nil
end
all(item, held, shelf, pair, slot, maybe)
maybe.name = "nil"
all(item, held, shelf, pair, slot, maybe)"##;
    same_with_gc("two_names", source);
}

#[test]
fn methods_of_heirs() {
    let source = r##"class Animal
  name : String
  age : Int = 1
  def voice(times : Int = 1) : String
    "?" * times
  end
  def title : String
    "#{name}, #{age}"
  end
  def +(n : Int) : Int
    age + n
  end
  def [](i : Int) : Int
    i
  end
  def info(before : String, after : String = "!") : String
    "#{before}#{title}#{voice}#{after}"
  end
end
class Dog < Animal
  age : Int = 5
  tail : Bool = true
  def voice(times : Int = 2) : String
    "Woof" * times
  end
  def [](i : Int) : Int
    i * age
  end
end
class Puppy < Dog
  def title : String
    "little #{name}"
  end
  def +(n : Int) : Int
    -n
  end
  def age : Int
    0
  end
end
class Fish < Animal
  def voice(times : Int = 3) : String
    ""
  end
end
animals = [Animal.new(name: "a"), Dog.new(name: "b"), Puppy.new(name: "c"), Fish.new(name: "d", age: 7)]
for animal in animals
  puts animal.voice, animal.voice(3), animal.title, animal.age, animal + 2, animal[3]
  puts animal.info("<"), animal.info("<", after: ">"), animal
end
maybe : Animal? = animals[2]
puts maybe?.title ?? "nobody""##;
    same_with_gc("heirs", source);
}

#[test]
fn super_goes_to_the_parent() {
    let source = r##"class A
  n : Int
  def go(k : Int) : String
    "A#{n + k}"
  end
  def +(k : Int) : Int
    n + k
  end
  def ==(other : A) : Bool
    n == other.n
  end
  def hash : Int
    n.hash
  end
end
class B < A
end
class C < B
  m : Int = 3
  def go(k : Int) : String
    "C#{super} #{super(k + 1)}"
  end
  def +(k : Int) : Int
    super * 10
  end
  def ==(other : A) : Bool
    super && m < 4
  end
  def hash : Int
    m.hash
  end
  def to_s : String
    "to_s of #{super}"
  end
end
class D < C
  def go(k : Int) : String
    "D#{super}"
  end
  def to_s : String
    "D: #{super}"
  end
end
d = D.new(n: 1)
c = C.new(n: 1)
puts d.go(5), c.go(6), d + 1, c, d, [d, c], c == d, d == c, D.new(n: 1) == d, C.new(n: 1, m: 4) == c"##;
    same_with_gc("super", source);
}

#[test]
fn own_new() {
    let source = r##"def told(name : String, n : Int) : Int
  puts "default #{name}"
  n
end
class Shape
  name : String
  sides : Int = told("sides", 4)
  color : Int = told("color", 1)
  def sides=(value : Int)
    puts "sides = #{value}"
    sides = value * 10
  end
  def self.new(sides : Int) : Shape
    puts "new Shape"
    super(name: "shape#{sides}", sides: sides)
  end
  def self.plain : Shape
    Shape.new(7)
  end
  def info : String
    "#{name} #{sides}"
  end
end
class Square < Shape
  size : Float
  extra : Int = told("extra", 2)
  def self.new(size : Float, extra : Int = 3) : Square
    puts "new Square"
    square = super(4, size: size, extra: extra)
    puts "made #{square}"
    square
  end
end
class Big < Square
  how : String
  def self.new(how : String) : Big
    super(9.5, how: how)
  end
end
class Named < Shape
  tags : Array(String) = ["a"]
end
puts Shape.new(3), Square.new(2.5), Big.new("very"), Shape.plain.info, Named.new(5)
class Counted
  n : Int
  def self.new(from : Array(Int)) : Counted
    sum = 0
    for i in from
      sum += i
    end
    super(n: sum)
  end
end
puts Counted.new([]), Counted.new([1, 2])"##;
    same_with_gc("own_new", source);
}

#[test]
fn default_values_in_an_own_new() {
    let source = r##"class Square
  size : Int
  def self.new(size : Int, extra : Int = size * 2) : Square
    super(size: size + extra)
  end
end
class Cube < Square
  z : Array(Int) = [1]
  def self.new(z : Array(Int) = [4, 5], s : Int = z.size) : Cube
    super(s, z: z)
  end
end
puts Square.new(2), Square.new(2, 3), Cube.new, Cube.new([1]), Cube.new([], 7)"##;
    same_with_gc("own_new_defaults", source);
}

#[test]
fn field_without_a_value() {
    for (i, source) in [
        r##"class T
  deg : Int
  def deg=(value : Int)
    puts "set #{value}"
    deg = value if value > 0
  end
end
t = T.new(deg: 5)
t.deg = 7
t.deg = -1
puts t.deg
t.deg += 2
puts t
T.new(deg: -5)"##,
        r##"class T
  a : Int
  b : Int
  def a=(v : Int)
    puts b if v > 5
    a = v
  end
end
puts T.new(a: 1, b: 2)
puts T.new(a: 9, b: 2)"##,
        r##"class T
  a : Int
  b : Int
  def a=(v : Int)
    a = v
    puts self
  end
end
puts T.new(a: 1, b: 2)"##,
    ]
    .into_iter()
    .enumerate()
    {
        let (code, _, errors) = same(&format!("no_value{i}"), source);
        assert_eq!(code, Some(1), "{source}");
        assert!(errors.contains(": NoValueError: field `"), "{errors}");
    }
}

#[test]
fn array_in_a_field_grows() {
    let source = r##"class Bag
  items : Array(String) = []
  points : Array(Point) = []
  def add(text : String) : Bag
    items << text
    points << Point.new(x: items.size)
    self
  end
end
struct Point
  x : Int
  def move(bag : Bag) : Int
    bag.add("moved")
    x += 1
    x
  end
end
bag = Bag.new
other = bag.items
bag.add("a").add("b#{1}")
i = 0
while i < 20
  bag.add("c#{i}")
  i += 1
end
puts other, other.size == bag.items.size
puts bag.points.last?.x ?? 0
mine = ["x"]
second = Bag.new(items: mine)
second.add("y")
puts mine, second"##;
    same_with_gc("array_in_field", source);
}

#[test]
fn structs_in_fields() {
    let source = r##"struct P
  x : Int
  y : Int = 0
  def bump(by : Int) : Int
    x += by
    x
  end
  def far(o : O) : Int
    o.p = P.new(x: 100)
    x += 1
    x
  end
end
class O
  writable p : P
  writable opt : P? = nil
  arr : Array(P) = []
  writable s : String = "s"
end
o = O.new(p: P.new(x: 1))
o.p.x = 5
o.p.x += 1
puts o.p.bump(3), o
q = o.p
q.x = 0
puts o.p.x
puts o.p.far(o), o
o.arr << P.new(x: 1)
o.arr[0].x = 9
puts o.arr[0].bump(1), o
o.opt = P.new(x: 4)
puts o.opt?.x ?? 0
o.opt?.x
o.opt = nil
puts o
def make(n : Int) : O
  O.new(p: P.new(x: n), s: "made #{n}")
end
v = make(1)
def swap(v : O) : Int
  v.p = P.new(x: 77)
  1
end
v.p.x = swap(v) + 10
puts v
items = [make(1), make(2)]
items[0].p.x = 50
items[0].s = "zz"
puts items
puts items[1].p.bump(5), items"##;
    same_with_gc("struct_places", source);
}

#[test]
fn lazy_fields() {
    let source = r##"class R
  n : Int
  private count : Int = 0
  lazy area : Int = compute
  lazy text : String = "t#{area}"
  def compute : Int
    count += 1
    puts "computing"
    n * n
  end
  def counted : Int
    count
  end
end
r = R.new(n: 4)
puts r
puts r.area, r.area
puts r
puts r.text, r
puts r.counted"##;
    same_with_gc("lazy", source);
}

#[test]
fn lazy_field_that_reads_itself() {
    let class = "class Loop\n  lazy a : Int = b\n  lazy b : Int = a\nend\n";
    let reason = "field `a` of class `Loop` is still being computed, but its expression reads the \
                  same field again";
    same_panic(
        "lazy_loop",
        &format!("{class}puts Loop.new.a"),
        "3:18",
        reason,
    );
}

#[test]
fn panic_in_a_class() {
    let class = r##"class A
  n : Int = 10 / zero
  m : Int = 1
  def m=(value : Int)
    panic("setter #{value}") if value == 3
    m = value
  end
  def half : Int
    m / (n - 1)
  end
  def go(k : Int = 1 / n) : Int
    k
  end
end
class B < A
  def go(k : Int = 2 / n) : Int
    panic "heir #{k}"
  end
end
class C
  n : Int
  def self.new(n : Int) : C
    panic "new" if n == 1
    super(n: 10 / n)
  end
end
def zero : Int
  0
end
"##;
    for (i, code) in [
        "A.new",
        "A.new(n: 1, m: 3)",
        "a = A.new(n: 1)\na.half",
        "a : A = B.new(n: 1)\nputs a.go(5)",
        "a : A = B.new(n: 0)\nputs a.go",
        "A.new(n: 0).go",
        "C.new(1)",
        "C.new(0)",
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!("{class}puts \"start\"\n{code}");
        let (code, output, errors) = same(&format!("class_panic{i}"), &source);
        assert_eq!((code, &*output), (Some(1), "start\n"), "{errors}");
    }
}

#[test]
fn depth_of_calls() {
    let class = r##"class A
  n : Int = 0
  m : Int = one
  def go(k : Int = one) : Int
    k
  end
  def up : Int
    n
  end
  def n=(value : Int)
    n = value
  end
  def to_s : String
    "A"
  end
  def ==(other : A) : Bool
    n == other.n
  end
  def hash : Int
    1
  end
end
class B < A
  def go(k : Int = one) : Int
    super(k) + one
  end
  def up : Int
    1
  end
end
class Own
  n : Int
  def self.new : Own
    super(n: one)
  end
end
class Safe
  writable n : Int = 0
  lazy z : Int = one
  invariant fine
  def fine : Bool
    n >= 0
  end
  def go(k : Int = one) : Int
    n + k
  end
  def to_s : String
    "Safe"
  end
end
def one : Int
  1
end
a : A = B.new
s = Safe.new
"##;
    let args = "a : A, s : Safe";
    for (i, action) in [
        "a.go",
        "a.go(1)",
        "a.up",
        "a.n = 5",
        "A.new",
        "Own.new",
        "puts a",
        "puts a == a",
        "puts [a] == [a]",
        "s.go",
        "s.n = 2",
        "s.z",
        "puts s",
        "Safe.new",
    ]
    .into_iter()
    .enumerate()
    {
        for depth in 9994..=9999 {
            let source = format!(
                "{class}def down(k : Int, {args})\n  if k == 0\n    {action}\n    puts \"done\"\n  \
                 else\n    down(k - 1, a, s)\n  end\nend\ndown({depth}, a, s)"
            );
            same(&format!("class_depth{i}_{depth}"), &source);
        }
    }
}

#[test]
fn objects_in_a_ring() {
    let source = r##"class Node
  name : String
  writable peer : Node? = nil
  kids : Array(Node) = []
end
a = Node.new(name: "a")
b = Node.new(name: "b", peer: a)
a.peer = b
puts a
a.kids << b
a.kids << a
puts a, b
puts [a, b]
puts "#{a}"
c = a
puts c == a, a == b, a != b
puts [a] == [c], [a] == [b]"##;
    same_with_gc("ring", source);
}

#[test]
fn own_to_s_of_objects() {
    let source = r##"class Tag
  name : String
  owner : Box? = nil
  def to_s : String
    "<#{name} #{owner}>"
  end
end
class Box
  tags : Array(Tag) = []
  n : Int = 1
end
b = Box.new
t = Tag.new(name: "x", owner: b)
b.tags << t
b.tags << Tag.new(name: "y")
puts b
puts t
class Root
  r : Int = 0
end
class Plain < Root
  a : Int = 1
  writable me : Plain? = nil
  def to_s : String
    "plain #{super}"
  end
end
p = Plain.new
puts p
p.me = p
puts p
class Heir < Plain
  z : Tag = Tag.new(name: "q")
  def to_s : String
    "heir #{super}"
  end
end
h = Heir.new(me: p)
puts h, [h]
class Quiet < Plain
  q : Int = 3
end
puts Quiet.new(me: h)
x : Plain = Quiet.new
puts x.to_s.size
struct Pt
  t : Tag
  k : Int
end
puts Pt.new(t: Tag.new(name: "in"), k: 3)
puts (Tag.new(name: "tu"), 2)"##;
    same_with_gc("object_to_s", source);
}

#[test]
fn own_equality_of_objects() {
    let source = r##"class Money
  sum : Int
  def ==(other : Money) : Bool
    sum == other.sum
  end
  def hash : Int
    sum.hash
  end
end
class Euro < Money
  c : Int = 0
end
class Other
  m : Money
end
a = Money.new(sum: 3)
b = Money.new(sum: 3)
e = Euro.new(sum: 3)
puts a == b, a == e, e == a, a != b, [a] == [b], [a, a] == [b, Money.new(sum: 4)]
o = Other.new(m: a)
puts o == Other.new(m: b), o == o
x : Money? = nil
puts x == a, x == nil, (a, 1) == (b, 1)
struct S
  m : Money
end
puts S.new(m: a) == S.new(m: e)
class Base
  n : Int
end
class L < Base
  def ==(other : L) : Bool
    n == other.n
  end
  def hash : Int
    n.hash
  end
end
class R < Base
end
l : Base = L.new(n: 1)
r : Base = R.new(n: 1)
l2 : Base = L.new(n: 1)
puts l == r, r == l, l == l2, r == r"##;
    same_with_gc("object_equal", source);
}

#[test]
fn objects_nested_too_deep() {
    let source = r##"class N
  v : Int
  after : N? = nil
end
n = N.new(v: 0)
i = 1
while i < DEPTH
  n = N.new(v: i, after: n)
  i += 1
end
puts "#{n}".size
puts n"##;
    for depth in 499..=501 {
        let source = source.replace("DEPTH", &depth.to_string());
        let (code, ..) = same(&format!("object_depth{depth}"), &source);
        assert_eq!(code, Some(i32::from(depth == 501)));
    }
}

#[test]
fn fields_named_like_methods() {
    let source = r##"class A
  to_s : String
  size : Int = 3
  hash : Int = 4
end
a = A.new(to_s: "mine")
puts a.to_s, a, "#{a}", a.size
class B
  to_s : Int
end
puts B.new(to_s: 4).to_s
class C
  n : Int = 5
  private m : Int = 6
  internal def f : Int
    m
  end
end
puts C.new, C.new.n, C.new.f"##;
    same_with_gc("field_to_s", source);
}

#[test]
fn classes_with_types() {
    let source = r##"class Box(T)
  private items : Array(T) = []
  def put(x : T) : Box(T)
    items << x
    self
  end
  def get(i : Int) : T
    items[i]
  end
  def all : Array(T)
    items
  end
  def size : Int
    items.size
  end
end
class Ints < Box(Int)
  def total : Int
    s = 0
    for x in all
      s += x
    end
    s
  end
  def size : Int
    super + 100
  end
end
b = Box(String).new
b.put("a").put("b")
puts b.all, b.size, b.get(1)
i = Ints.new
i.put(1).put(2)
puts i.total, i.size
c : Box(Int) = i
puts c.size
puts Box(Box(Int)).new.put(i).put(Box(Int).new)
class Node(T)
  value : T
  after : Node(T)? = nil
end
n = Node(Int).new(value: 1, after: Node(Int).new(value: 2))
puts n
puts n.after?.value ?? 0"##;
    same_with_gc("generic_class", source);
}

/// The same program with a different number of passes takes the same memory.
#[track_caller]
fn stays_small(name: &str, code: &str, [few, many]: [u32; 2]) {
    let sizes = [few, many].map(|count| {
        let source = code.replace("COUNT", &count.to_string());
        memory(&format!("{name}_{count}"), &source, &format!("{count}\n"))
    });
    assert!(sizes[1] <= sizes[0] + 8, "{sizes:?} MB");
}

#[test]
fn memory_of_objects_is_used_again() {
    let class = "class User\n  name : String\n  tags : Array(Int)\nend\n";
    let code = "sum = 0\nfor i in 0...COUNT\n  user = User.new(name: \"user #{i}\", tags: [i, 2])\n  \
                sum += user.tags.size - 1\nend\nputs sum";
    stays_small("objects", &format!("{class}{code}"), [100_000, 5_000_000]);
}

#[test]
fn rings_are_freed() {
    let class = "class Pair\n  writable other : Pair? = nil\n  n : Int = 1\nend\n";
    let code = "sum = 0\nfor i in 0...COUNT\n  a = Pair.new\n  b = Pair.new(other: a)\n  a.other = b\n  \
                sum += b.n\nend\nputs sum";
    stays_small("rings", &format!("{class}{code}"), [100_000, 3_000_000]);
}

#[test]
fn long_chain_of_objects() {
    let source = "class N\n  after : N? = nil\nend\nfirst = N.new\ni = 1\nwhile i < 1_000_000\n  \
                  first = N.new(after: first)\n  i += 1\nend\nsize = 0\ntext = \"\"\n\
                  for k in 0...300_000\n  text = \"text #{k}\"\nend\n\
                  at : N? = first\nwhile at != nil\n  size += 1\n  at = at.after\nend\nputs size, text";
    let folder = save("object_chain", source);
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""));
    assert_eq!(program(&folder, "a"), done("1000000\ntext 299999\n"));
}

#[test]
fn objects_that_can_be_nil_and_objects_in_generics() {
    let source = r##"class User
  writable name : String = "anna"
  boss : User? = nil
  def hi(n : Int = 1) : String
    "hi " * n
  end
end
struct Pair(T)
  a : T
  b : T?
end
class Stack(T)
  items : Array(T) = []
  def push(item : T) : Stack(T)
    items << item
    self
  end
  def top : T?
    items.last
  end
end
def same(x : T) : T forall T
  x
end
def find(users : Array(User), name : String) : User?
  for user in users
    return user if user.name == name
  end
  nil
end
boss = User.new(name: "boss")
anna = User.new(boss: boss)
none : User? = nil
puts none, none == nil, none?.name ?? "nobody", none?.hi(2), anna.boss?.boss?.name
puts find([anna, boss], "boss") ?? anna, find([anna], "x"), find([anna], "anna") == anna
none ??= anna
none.name = "changed"
puts anna, if none != nil then none.name else "" end
pair = Pair(User).new(a: anna, b: nil)
puts pair, same(anna) == anna, same(pair).a.hi, Pair(User?).new(a: nil, b: boss)
stack = Stack(User).new.push(anna).push(boss)
puts stack.top?.name, stack, Stack(Stack(Int)).new.push(Stack(Int).new.push(4))
sorted = [anna, boss].sort_by { |u| u.name }.map { |u| u.name }
puts sorted, [anna, boss].find { |u| u.name == "boss" }, [anna].include?(anna)"##;
    same_with_gc("optional_objects", source);
}
