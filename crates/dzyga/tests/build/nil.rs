//! `nil` and `T?`: numbers, `Bool` and structs.

use super::*;

#[test]
fn safe_calls() {
    let source = "\
struct Money
  cents : Int
  prev : Int? = nil

  def add(n : Int) : Money
    Money.new(cents: cents + n, prev: cents)
  end
end

def find(id : Int) : Money?
  puts \"find #{id}\"
  return nil if id == 0
  Money.new(cents: id, prev: id - 5)
end

def load : Int
  puts \"load\"
  7
end

def show(x : Money?)
  puts x?.prev
  puts x?.prev?.abs
  puts x?.add(load())
  puts x?.add(1).cents
  puts x?.cents ?? -1
end

show(nil)
show(Money.new(cents: 3))
show(Money.new(cents: 3, prev: -8))
puts find(0)?.prev
puts find(1)?.prev
puts find(1)?.prev?.to_f
puts \"[#{find(0)}] [#{find(9)}]\"";
    let expected = "\n\n\n\n\
-1


load
Money(cents: 10, prev: 3)
4
3
-8
8
load
Money(cents: 10, prev: 3)
4
3
find 0

find 1
-4
find 1
-4.0
find 0
find 9
[] [Money(cents: 9, prev: 4)]
";
    assert_eq!(same_done("nil_safe_calls", source), expected);
}

#[test]
fn structs_change_in_place() {
    let source = "\
struct Point
  x : Int
  y : Int? = nil

  def move(by : Int)
    x += by
    y ??= 0
  end

  def sum : Int
    x + (y ?? 0)
  end
end

struct Line
  at : Point?
  to : Point

  def go
    at?.move(2)
    if at
      at?.move(3)
    end
    at ??= Point.new(x: 50)
    at?.move(1)
  end
end

p : Point? = Point.new(x: 1)
p?.move(3)
puts p
if p
  p.move(5)
  puts p.sum
end
q = p
q?.move(100)
puts p
puts q
p = nil
p?.move(1)
puts p
puts q

l = Line.new(at: nil, to: Point.new(x: 1))
l.at?.move(1)
puts l
l.go
puts l
l.at?.move(10)
puts l
l.at = nil
puts l
l.go
puts l
m : Line? = l
m?.at?.move(7)
m?.to.move(2)
puts m
puts l

points : Array(Point?) = [Point.new(x: 1), nil]
points[0]?.move(3)
points[1]?.move(3)
puts points
points[1] ??= Point.new(x: 9)
points[1]?.move(1)
points << nil
points << Point.new(x: 5)
puts points
lines = [l]
lines[0].at?.move(1000)
puts lines
puts l
for item in points
  puts item?.sum ?? -1
end";
    let expected = "\
Point(x: 4, y: 0)
9
Point(x: 9, y: 0)
Point(x: 109, y: 0)

Point(x: 109, y: 0)
Line(at: nil, to: Point(x: 1, y: nil))
Line(at: Point(x: 51, y: 0), to: Point(x: 1, y: nil))
Line(at: Point(x: 61, y: 0), to: Point(x: 1, y: nil))
Line(at: nil, to: Point(x: 1, y: nil))
Line(at: Point(x: 51, y: 0), to: Point(x: 1, y: nil))
Line(at: Point(x: 58, y: 0), to: Point(x: 3, y: 0))
Line(at: Point(x: 51, y: 0), to: Point(x: 1, y: nil))
[Point(x: 4, y: 0), nil]
[Point(x: 4, y: 0), Point(x: 10, y: 0), nil, Point(x: 5, y: nil)]
[Line(at: Point(x: 1051, y: 0), to: Point(x: 1, y: nil))]
Line(at: Point(x: 51, y: 0), to: Point(x: 1, y: nil))
4
10
-1
5
";
    assert_eq!(same_done("nil_structs_change_in_place", source), expected);
}

#[test]
fn chain_in_parentheses_is_read() {
    let source = "\
struct P
  x : Int
  def add(n : Int) : Int
    x + n
  end
  def sum : Int
    x
  end
  def move(n : Int) : Int
    x += n
    x
  end
end
struct L
  at : P? = nil
  def go : Int
    (at ?? P.new(x: 9)).add(bump) + (at ?? P.new(x: 9)).sum
  end
  def bump : Int
    at?.move(100)
    1
  end
end
l = L.new(at: P.new(x: 1))
puts (l.at ?? P.new(x: 9)).sum
puts (l.at ?? P.new(x: 9)).add(4)
p : P? = P.new(x: 3)
puts (p ?? P.new(x: 9)).sum
puts (p ?? P.new(x: 9)).add(p?.move(4) ?? 0)
puts (l.at ?? P.new(x: 9)).add(l.bump)
puts l.go
puts (l.at ?? P.new(x: 9)).x
puts (l?.at)?.x";
    let expected = "\
1
5
3
10
2
303
201
201
";
    assert_eq!(
        same_done("nil_chain_in_parentheses_is_read", source),
        expected
    );
}

#[test]
fn reads_before_a_change() {
    let source = "\
struct P
  x : Int
  def move(n : Int)
    x += n
  end
  def +(o : P) : P
    P.new(x: x + o.x)
  end
  def [](n : Int) : Int
    x + n
  end
end
struct L
  at : P? = nil
  def bump : Int
    at?.move(100)
    1
  end
end
def pick(p : P?, n : Int) : Int
  p?.x ?? 0
end
m = L.new(at: P.new(x: 1))
k : L? = m
if k
puts k?.at == P.new(x: k.bump)
puts k?.at == P.new(x: k.bump)
puts pick(k?.at, k.bump)
puts [k?.at, P.new(x: k.bump)]
puts L.new(at: (k?.at)).at == P.new(x: 401)
end";
    let expected = "\
true
false
201
[P(x: 301), P(x: 1)]
true
";
    assert_eq!(same_done("nil_reads_before_a_change", source), expected);
}

#[test]
fn value_instead_of_nil() {
    let source = "\
struct Point
  x : Int
end

def say(n : Int) : Int
  puts \"say #{n}\"
  n
end

def maybe(n : Int) : Int?
  n > 0 ? n : nil
end

def fill(n : Int?) : Int
  n ??= say(3)
end

def flag(b : Bool?) : Bool
  b ?? true
end

def price(f : Float?) : Float
  f ?? 2
end

def make(p : Point?) : Point
  p ?? Point.new(x: 0)
end

puts maybe(0) ?? 1
puts maybe(4) ?? say(1)
puts maybe(0) ?? maybe(-1) ?? 5
puts fill(nil)
puts fill(8)
puts flag(nil)
puts flag(false)
puts price(nil)
puts price(1.5)
puts price(3)
puts make(nil)
puts make(Point.new(x: 4))
a : Int? = nil
a ??= say(4)
a ??= say(5)
puts a + 1
b : Int? = nil
b ??= maybe(0)
puts b == nil
items : Array(Int?) = [nil, 2]
items[0] ??= 5
items[1] ??= say(6)
puts items
nums : Array(Float?) = [1, nil, 2.5]
puts nums
bs : Array(Bool?) = [true, nil, false]
puts bs
puts items.size
c : Int? = nil
puts c ?? panic(\"empty\")";
    let (code, output, errors) = same("nil_value_instead_of_nil", source);
    assert_eq!(
        (code, &*output),
        (
            Some(1),
            "\
1
4
5
say 3
3
8
true
false
2.0
1.5
3.0
Point(x: 0)
Point(x: 4)
say 4
5
true
[5, 2]
[1.0, nil, 2.5]
[true, nil, false]
2
"
        )
    );
    let expected = "a.dzg:59:11: PanicError: empty";
    assert!(errors.starts_with(expected), "{errors}");
}

#[test]
fn checks() {
    let source = "\
struct P
  x : Int
end

LIMIT : Int? = nil
TOP : Int? = 5
NONE = nil
START : P? = P.new(x: 2)

def half(n : Int?) : Int?
  return nil if n == nil
  return nil if n % 2 != 0
  n / 2
end

def kind(n : Int?) : Int
  if n
    n
  elsif true
    -1
  else
    0
  end
end

def go(p : P?) : Int
  return 0 if p == nil
  p.x
end

def need(n : Int?) : Int
  n || panic(\"no\")
  n
end

w : Int? = 40
while w
  puts w
  w = half(w)
end
puts w
puts kind(nil)
puts kind(0)
puts go(nil)
puts go(P.new(x: 8))
n : Int? = 3
puts n && n > 2
puts !n
puts n ? n + 1 : 0
m : Int? = nil
puts !m
puts (m && m > 2) || false
puts m == nil
puts m != nil
puts LIMIT
puts TOP
puts NONE
puts LIMIT ?? 1
puts START
puts START?.x
v = if n > 100
  5
end
puts v
puts need(5)
puts need(nil)";
    let (code, output, errors) = same("nil_checks", source);
    assert_eq!(
        (code, &*output),
        (
            Some(1),
            "\
40
20
10
5

-1
0
0
8
true
false
4
true
false
true
false

5

1
P(x: 2)
2

5
"
        )
    );
    let expected = "a.dzg:32:8: PanicError: no";
    assert!(errors.starts_with(expected), "{errors}");
}

#[test]
fn comparison() {
    let source = "\
struct P
  x : Int
  y : Float? = nil
end
struct O
  x : Int
  def ==(other : O) : Bool
    puts \"own #{x} #{other.x}\"
    x % 10 == other.x % 10
  end
  def hash : Int
    x % 10
  end
end
struct W
  o : O?
  p : P? = nil
end
def cmp(a : Int?, b : Int?)
  puts a == b
  puts a != b
  puts a == 1
  puts a == nil
  puts nil != b
end
cmp(nil, nil)
cmp(1, nil)
cmp(nil, 1)
cmp(1, 1)
cmp(1, 2)
f : Float? = nil
puts f == 0.0
puts f != 0.0
f = 0.0 / 1
puts f == 0.0
puts f == 0
i : Int? = 2
puts i == 2.0
b : Bool? = false
puts b == false
puts b == nil
p : P? = P.new(x: 1)
puts p == P.new(x: 1)
puts p == P.new(x: 1, y: 2)
puts p != nil
puts p == nil
o : O? = O.new(x: 1)
z : O? = nil
puts o == z
puts z == o
puts z == nil
puts o == O.new(x: 11)
puts O.new(x: 3) != o
puts W.new(o: o) == W.new(o: z)
puts W.new(o: z) == W.new(o: z)
puts W.new(o: o) == W.new(o: O.new(x: 21))
puts W.new(o: z, p: p) == W.new(o: z, p: P.new(x: 1))
puts W.new(o: z, p: p) == W.new(o: z, p: P.new(x: 1, y: 0))
puts nil == nil";
    let expected = "\
true
false
false
true
false
false
true
true
false
false
false
true
false
true
true
true
false
true
false
true
false
true
true
false
true
false
true
true
true
true
true
false
true
false
true
false
false
false
true
own 1 11
true
own 3 1
true
false
true
own 1 21
true
true
false
true
";
    assert_eq!(same_done("nil_comparison", source), expected);
}

#[test]
fn own_equality_with_nil() {
    let source = "\
struct P
  x : Int
  def ==(other : P?) : Bool
    puts \"own\"
    return false if other == nil
    x == other.x
  end
  def hash : Int
    x
  end
end
a = P.new(x: 1)
b : P? = nil
puts a == a
puts a == b
puts b == a
puts a == nil";
    let expected = "\
own
true
false
false
false
";
    assert_eq!(same_done("nil_own_equality_with_nil", source), expected);
}

#[test]
fn printing() {
    let source = "\
struct P
  x : Int?
  f : Float? = nil
  b : Bool? = nil
  private z : Int? = 4
end
struct Q
  p : P?
end
x : Int? = nil
puts nil
puts x
puts \"#{x}\"
puts \"a#{x}b\"
puts \"a#{nil}b\"
puts \"#{nil}\", 3, x
y : P? = nil
puts \"<#{y}>\"
y = P.new(x: nil)
puts \"<#{y}>\"
puts P.new(x: 1, f: 2, b: false)
puts Q.new(p: nil)
puts Q.new(p: y)
x = 5
puts \"#{x} and #{y}\"
x = 7
a : Array(Int?) = [1, nil, 3]
puts a
puts \"#{a} #{x}\"
e : Array(Int?) = []
puts e
qs : Array(Q?) = [nil, Q.new(p: nil)]
puts qs
puts nil, x";
    let expected = "\n\n\n\
ab
ab

3

<>
<P(x: nil, f: nil, b: nil)>
P(x: 1, f: 2.0, b: false)
Q(p: nil)
Q(p: P(x: nil, f: nil, b: nil))
5 and P(x: nil, f: nil, b: nil)
[1, nil, 3]
[1, nil, 3] 7
[]
[nil, Q(p: nil)]

7
";
    assert_eq!(same_done("nil_printing", source), expected);
}

#[test]
fn everywhere_in_structs_and_functions() {
    let source = "\
struct V
  x : Int
  k : Float? = 3
  def +(other : V?) : V?
    return nil if other == nil
    V.new(x: x + other.x)
  end
  def [](i : Int) : Int?
    i == 0 ? x : nil
  end
  def []=(i : Int, v : Int?)
    puts \"set #{i} #{v}\"
    x = v ?? 0
  end
  def add(n : Int? = nil, m : Int? = 5, f : Float? = 2, p : V? = V.new(x: 1), q : V? = nil) : Int
    puts \"#{n} #{m} #{f} #{p} #{q}\"
    (n ?? 100) + (m ?? 1000)
  end
end
struct E
end
def opt(a : Int? = nil, b : Float? = 1, v : V? = nil, e : E? = nil) : Float?
  puts \"#{a} #{b} #{v} #{e}\"
  b
end
def flip(b : Bool?) : Bool?
  return nil if b == nil
  !b
end
def none
end
v = V.new(x: 1)
puts v + nil
puts v + v
puts (v + v)?.x
puts v[0]
puts v[1]
v[1] ??= 4
v[0] ??= 5
puts v
puts v.add
puts v.add(1, nil, nil, nil, v)
puts v.add(q: V.new(x: 2), n: 7)
puts opt
puts opt(3, nil, v, E.new)
puts opt(b: 7)
puts flip(true)
puts flip(false)
puts flip(nil)
e : E? = E.new
puts e == E.new
puts e == nil
puts e
e = nil
puts e == E.new
t : Int? = nil
for i in 0..4
  t = t ? t + i : (i > 1 ? i : nil)
  puts t
end
u = t ?? 0
t = nil
puts u
k : Int? = 9223372036854775807
if k
  puts k - 1
  puts k + 1
end";
    let (code, output, errors) = same("nil_everywhere_in_structs_and_functions", source);
    assert_eq!(
        (code, &*output),
        (
            Some(1),
            "\n\
V(x: 2, k: 3.0)
2
1

set 1 4
V(x: 4, k: 3.0)
 5 2.0 V(x: 1, k: 3.0) 
105
1    V(x: 4, k: 3.0)
1001
7 5 2.0 V(x: 1, k: 3.0) V(x: 2, k: 3.0)
12
 1.0  
1.0
3  V(x: 4, k: 3.0) E()

 7.0  
7.0
false
true

true
false
E()
false


2
5
9
9
9223372036854775806
"
        )
    );
    let expected = "a.dzg:67:8: OverflowError: `Int` overflow: 9223372036854775807 + 1";
    assert!(errors.starts_with(expected), "{errors}");
}

#[test]
fn contracts() {
    let source = "\
struct A
  prev : Int? = nil
  def set(n : Int?) : Int?
    requires n == nil || n > 0
    ensures old(prev) != 5
    ensures result == n
    prev = n
    n
  end
end
def half(n : Int?) : Int?
  requires n != 7
  ensures result == nil || result * 2 == n
  return nil if n == nil
  n / 2
end
puts half(4)
puts half(nil)
a = A.new
puts a.set(3)
puts a.set(nil)
puts a.set(5)
puts a
puts a.set(6)";
    let (code, output, errors) = same("nil_contracts", source);
    assert_eq!(
        (code, &*output),
        (
            Some(1),
            "\
2

3

5
A(prev: 5)
"
        )
    );
    let expected =
        "a.dzg:5:5: EnsuresError: contract of `A.set` is broken: `ensures old(prev) != 5`";
    assert!(errors.starts_with(expected), "{errors}");
}

#[test]
fn contract_of_a_method() {
    let source = "\
struct A
  prev : Int? = nil
  def set(n : Int?) : Int?
    requires n == nil || n > 0
    ensures old(prev) != 5
    ensures result == n
    prev = n
    n
  end
end
def half(n : Int?) : Int?
  requires n != 7
  ensures result == nil || result * 2 == n
  return nil if n == nil
  n / 2
end
puts half(4)
puts half(nil)
a = A.new
puts a.set(3)
puts a.set(nil)
puts a.set(5)
puts a
puts a.set(-1)";
    let (code, output, errors) = same("nil_contract_of_a_method", source);
    assert_eq!(
        (code, &*output),
        (
            Some(1),
            "\
2

3

5
A(prev: 5)
"
        )
    );
    let expected =
        "a.dzg:24:6: RequiresError: contract of `A.set` is broken: `requires n == nil || n > 0`";
    assert!(errors.starts_with(expected), "{errors}");
}

#[test]
fn deep_calls() {
    let source = "\
struct P
  x : Int
end
def down(n : Int?, p : P?) : Int?
  return p?.x if n == nil
  return down(nil, p) if n == 0
  down(n - 1, p)
end
puts down(500, P.new(x: 3))
def forever(n : Int?) : Int?
  r = forever((n ?? 0) + 1)
  r ?? 1
end
puts forever(nil)";
    let (code, output, errors) = same("nil_deep_calls", source);
    assert_eq!(
        (code, &*output),
        (
            Some(1),
            "\
3
"
        )
    );
    let expected = "a.dzg:11:7: RecursionError: recursion is too deep";
    assert!(errors.starts_with(expected), "{errors}");
}

#[test]
fn big_structs() {
    let source = "\
struct Big
  f0 : Int = 0
  f1 : Int = 1
  f2 : Int = 2
  f3 : Int = 3
  f4 : Int = 4
  f5 : Int = 5
  f6 : Int = 6
  f7 : Int = 7
  f8 : Int = 8
  f9 : Int = 9
  f10 : Int = 10
  f11 : Int = 11
  f12 : Int = 12
  f13 : Int = 13
  f14 : Int = 14
  f15 : Int = 15
  f16 : Int = 16
  f17 : Int = 17
  f18 : Int = 18
  f19 : Int = 19
  f20 : Int = 20
  f21 : Int = 21
  f22 : Int = 22
  f23 : Int = 23
  f24 : Int = 24
  f25 : Int = 25
  f26 : Int = 26
  f27 : Int = 27
  f28 : Int = 28
  f29 : Int = 29
  f30 : Int = 30
  f31 : Int = 31
  f32 : Int = 32
  f33 : Int = 33
  f34 : Int = 34
  f35 : Int = 35
  f36 : Int = 36
  f37 : Int = 37
  f38 : Int = 38
  f39 : Int = 39
  last : Int? = nil

  def move(by : Int)
    f0 += by
    last = f0
  end

  def next : Big?
    f0 > 5 ? nil : self.with(f0: f0 + 1)
  end
end

struct Holder
  big : Big? = nil
  small : Int? = 2
end

def pass(b : Big?) : Big?
  b?.move(100)
  b
end

def pick(b : Big?, h : Holder?) : Big
  b ?? h?.big ?? Big.new(f1: -1)
end

b : Big? = Big.new
c = pass(b)
puts b
puts c
puts c == b
puts pass(nil) == nil
puts pick(nil, nil)
puts pick(nil, Holder.new(big: c)).f0
puts pick(b, Holder.new(big: c)).f0
h = Holder.new(big: b)
h.big?.move(7)
puts h.big?.f0
puts b?.f0
all : Array(Big?) = [b, nil, c]
all[0]?.move(3)
all[1] ??= h.big
all << nil
puts all
b = nil
puts all.size
puts h == Holder.new(big: Big.new)
w : Big? = Big.new
while w
  puts w.f0
  w = w.next
end
puts pick(w, nil) == Big.new(f1: -1)";
    let expected = "\
Big(f0: 0, f1: 1, f2: 2, f3: 3, f4: 4, f5: 5, f6: 6, f7: 7, f8: 8, f9: 9, f10: 10, f11: 11, f12: 12, f13: 13, f14: 14, f15: 15, f16: 16, f17: 17, f18: 18, f19: 19, f20: 20, f21: 21, f22: 22, f23: 23, f24: 24, f25: 25, f26: 26, f27: 27, f28: 28, f29: 29, f30: 30, f31: 31, f32: 32, f33: 33, f34: 34, f35: 35, f36: 36, f37: 37, f38: 38, f39: 39, last: nil)
Big(f0: 100, f1: 1, f2: 2, f3: 3, f4: 4, f5: 5, f6: 6, f7: 7, f8: 8, f9: 9, f10: 10, f11: 11, f12: 12, f13: 13, f14: 14, f15: 15, f16: 16, f17: 17, f18: 18, f19: 19, f20: 20, f21: 21, f22: 22, f23: 23, f24: 24, f25: 25, f26: 26, f27: 27, f28: 28, f29: 29, f30: 30, f31: 31, f32: 32, f33: 33, f34: 34, f35: 35, f36: 36, f37: 37, f38: 38, f39: 39, last: 100)
false
true
Big(f0: 0, f1: -1, f2: 2, f3: 3, f4: 4, f5: 5, f6: 6, f7: 7, f8: 8, f9: 9, f10: 10, f11: 11, f12: 12, f13: 13, f14: 14, f15: 15, f16: 16, f17: 17, f18: 18, f19: 19, f20: 20, f21: 21, f22: 22, f23: 23, f24: 24, f25: 25, f26: 26, f27: 27, f28: 28, f29: 29, f30: 30, f31: 31, f32: 32, f33: 33, f34: 34, f35: 35, f36: 36, f37: 37, f38: 38, f39: 39, last: nil)
100
0
7
0
[Big(f0: 3, f1: 1, f2: 2, f3: 3, f4: 4, f5: 5, f6: 6, f7: 7, f8: 8, f9: 9, f10: 10, f11: 11, f12: 12, f13: 13, f14: 14, f15: 15, f16: 16, f17: 17, f18: 18, f19: 19, f20: 20, f21: 21, f22: 22, f23: 23, f24: 24, f25: 25, f26: 26, f27: 27, f28: 28, f29: 29, f30: 30, f31: 31, f32: 32, f33: 33, f34: 34, f35: 35, f36: 36, f37: 37, f38: 38, f39: 39, last: 3), Big(f0: 7, f1: 1, f2: 2, f3: 3, f4: 4, f5: 5, f6: 6, f7: 7, f8: 8, f9: 9, f10: 10, f11: 11, f12: 12, f13: 13, f14: 14, f15: 15, f16: 16, f17: 17, f18: 18, f19: 19, f20: 20, f21: 21, f22: 22, f23: 23, f24: 24, f25: 25, f26: 26, f27: 27, f28: 28, f29: 29, f30: 30, f31: 31, f32: 32, f33: 33, f34: 34, f35: 35, f36: 36, f37: 37, f38: 38, f39: 39, last: 7), Big(f0: 100, f1: 1, f2: 2, f3: 3, f4: 4, f5: 5, f6: 6, f7: 7, f8: 8, f9: 9, f10: 10, f11: 11, f12: 12, f13: 13, f14: 14, f15: 15, f16: 16, f17: 17, f18: 18, f19: 19, f20: 20, f21: 21, f22: 22, f23: 23, f24: 24, f25: 25, f26: 26, f27: 27, f28: 28, f29: 29, f30: 30, f31: 31, f32: 32, f33: 33, f34: 34, f35: 35, f36: 36, f37: 37, f38: 38, f39: 39, last: 100), nil]
4
false
0
1
2
3
4
5
6
true
";
    assert_eq!(same_done("nil_big_structs", source), expected);
}

/// The same methods where the elements are objects, structs and arrays.
#[test]
fn methods_with_a_bang_of_all_elements() {
    let source = "\
class User
  name : String
  tags : Array(String) = []
  boss : User? = nil
  def <=>(other : User) : Int
    name.size <=> other.name.size
  end
  def boss! : User
    boss ?? panic(\"no boss of #{name}\")
  end
  def save! : Int
    tags << \"saved\"
    tags.size
  end
  def self.make!(name : String) : User
    User.new(name: name)
  end
end
class Admin < User
  def save! : Int
    super + 10
  end
end
a = User.make!(\"Anya\")
b = Admin.new(name: \"Bo\", boss: a)
all : Array(User) = [a, b]
all.first!.tags << \"x\"
puts all.first!.tags, all.last!.name, all.max!.name, all.min!.name
puts a.save!, b.save!, b.boss!.name
(1..20000).each { |i| all << User.new(name: \"n#{i}\") if i % 5000 == 0 }
puts all.max!.name, all.last!.name, all.map(&:save!).max!, all.map(&:name).first!
puts \"12\".to_i! + all.size
none : Array(User) = []
maybe : Array(User?) = [nil, a]
puts maybe.first! == nil
rows = [[1], [2]]
rows.last! << 5
last = rows.last!
last << 6
rows << [9]
puts rows, last, rows.last!.last!, [1.5].last! + 1, [\"a\", \"b\"].last!, [true].last!, [:x].last!
opt : Array(Int?) = [1, nil]
puts opt.last! == nil
struct P
  x : Int
  s : String
end
ps = [P.new(x: 1, s: \"a\")]
p = ps.last!
p.x = 9
puts ps, p, ps.last!.x";
    let output = same_done("nil_bang_elements", source);
    let end = "[[1], [2, 5, 6], [9]]\n[2, 5, 6]\n9\n2.5\nb\ntrue\nx\ntrue\n[P(x: 1, s: \"a\")]\n\
               P(x: 9, s: \"a\")\n1\n";
    assert!(output.ends_with(end), "{output}");
}

/// Methods of the library with `!`, and own names with it.
#[test]
fn names_with_a_bang() {
    let common = "\
struct Money
  cents : Int

  def <=>(other : Money) : Int
    puts \"#{cents} #{other.cents}\"
    cents <=> other.cents
  end

  def twice! : Int
    cents * 2
  end
end

def find(id : Int) : Money?
  id == 1 ? Money.new(cents: 4) : nil
end

def find!(id : Int) : Money
  find(id) ?? panic(\"no money\")
end

none : Array(Int) = []
puts find!(1), find!(1).twice!
puts [3, 1, 2].first!, [3, 1, 2].max!, [3, 1, 2].min!
puts [2.5].first! + 1, [\"b\", \"a\"].max!, [[5], [6]].first!
puts [Money.new(cents: 4), Money.new(cents: 7)].max!.cents
puts (2..4).first!, (2..4).max!, (2..4).min!, (2..).first!
items : Array(Int?) = [nil, 1]
puts items.first!, \"42\".to_i! + 1, \"1.5\".to_f! + 1";
    let expected = "\
Money(cents: 4)
8
3
3
1
3.5
b
[5]
7 4
7
2
4
2
2

43
2.5
";
    assert_eq!(same_done("nil_bang", common), expected);
    let empty = |name: &str| format!("`{name}` needs at least one element, and there are none");
    for (i, (code, place, reason)) in [
        ("find!(2)", "19:15", "no money".into()),
        ("puts none.first!", "30:6", empty("first!")),
        ("puts none.last!", "30:6", empty("last!")),
        ("puts none.max!", "30:6", empty("max!")),
        ("puts none.min!", "30:6", empty("min!")),
        ("puts (3...3).first!", "30:6", empty("first!")),
        ("puts (3...3).max!", "30:6", empty("max!")),
        ("puts (3...3).min!", "30:6", empty("min!")),
        (
            "puts (3..).max!",
            "30:6",
            "`max!`: range `3..` has no end".into(),
        ),
        (
            "puts \"a\".to_i!",
            "30:6",
            "`to_i!` needs a text with `Int`, found \"a\"".into(),
        ),
        (
            "puts \"a\".to_f!",
            "30:6",
            "`to_f!` needs a text with `Float`, found \"a\"".into(),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!("{common}\n{code}");
        same_panic(&format!("nil_bang_{i}"), &source, place, &reason);
    }
}

/// What is written in the array and which call can end the program.
#[test]
fn assignment_at_the_end_of_an_array() {
    let source = "\
def at(n : Int) : Int
  puts \"at #{n}\"
  n
end
items : Array(Int?) = [nil, 2]
items[at(0)] ??= at(5)
items[at(1)] ??= at(6)
puts items
items[at(2)] ??= at(7)";
    let (code, output, errors) = same("nil_after_the_end", source);
    let expected = "at 0\nat 5\nat 1\n[5, 2]\nat 2\n";
    assert_eq!((code, &*output), (Some(1), expected));
    assert!(errors.starts_with("a.dzg:9:1: IndexError: "), "{errors}");
}

#[test]
fn assignment_to_a_field() {
    let source = "\
struct Point
  x : Int
end
struct Line
  at : Point? = nil
  size : Float? = nil
end
def one(n : Int) : Int
  puts \"one #{n}\"
  n
end
line = Line.new
line.size ??= 2
line.size ??= one(3).to_f
line.at ??= Point.new(x: one(1))
line.at ??= Point.new(x: one(2))
puts line
lines : Array(Line?) = [line, nil]
lines[1] ??= Line.new(size: 1)
puts lines
line.at = nil
line.size = nil
puts line";
    let expected = "\
one 1
Line(at: Point(x: 1), size: 2.0)
[Line(at: Point(x: 1), size: 2.0), Line(at: nil, size: 1.0)]
Line(at: nil, size: nil)
";
    assert_eq!(same_done("nil_fields", source), expected);
}

/// The error about a constant is the same with and without `?`.
#[test]
fn constants_that_change_or_are_not_ready() {
    let point = "struct Point\n  x : Int\n  def move(n : Int)\n    x += n\n  end\nend\n";
    let source = format!("{point}START : Point? = Point.new(x: 1)\nSTART?.move(3)");
    let folder = save("nil_constant_changes", &source);
    let built = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(built, dzyga(&folder, &["run", "a.dzg"]));
    assert!(built.2.starts_with("a.dzg:8:1: "), "{}", built.2);

    for (i, value) in ["nil", "5"].into_iter().enumerate() {
        let source = format!("def top : Int?\n  TOP\nend\nputs top\nTOP : Int? = {value}");
        let (code, output, _) = same(&format!("nil_constant_early_{i}"), &source);
        assert_eq!((code, &*output), (Some(1), ""));
    }
}

#[test]
fn other_types_are_not_supported() {
    for (i, (before, ty)) in [
        ("", "Array(Hash(Int, Int))"),
        ("", "(Int, Hash(Int, Int))"),
        ("", "Hash(Int, Int)"),
        ("", "(Int -> Int)"),
        ("struct Pair(T)\n  a : T\nend\n", "Pair(Hash(Int, Int))"),
    ]
    .into_iter()
    .enumerate()
    {
        let line = before.lines().count() + 1;
        let expected = format!("not supported yet: type `{ty}?`");
        for (j, (code, place)) in [
            (format!("x : {ty}? = nil"), 5),
            (format!("def f(x : {ty}?)\nend\nf(nil)"), 11),
            (format!("def f : {ty}?\n  nil\nend\nputs f == nil"), 9),
        ]
        .into_iter()
        .enumerate()
        {
            let folder = save(&format!("nil_type_{i}_{j}"), &format!("{before}{code}"));
            let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
            assert_eq!(code, Some(1), "{errors}");
            let expected = format!("a.dzg:{line}:{place}: {expected}");
            assert!(errors.contains(&expected), "{expected}\n{errors}");
        }
    }
    let field = "struct Box\n  name : Hash(Int, Int)\nend\nx : Box? = nil\nputs x";
    check_errors(
        "nil_type_field",
        field,
        &[("2:10", "type `Hash(Int, Int)`")],
    );
}

const PLACES: &str = "\
struct Point
  x : Int
  def move(by : Int)
    x += by
  end
end
struct Line
  at : Point?
  def go
    at?.move(swap())
  end
  def swap : Int
    at = nil
    at = Point.new(x: 100)
    1
  end
end
line : Line? = Line.new(at: Point.new(x: 1))
p : Point? = Point.new(x: 1)
";

#[test]
fn change_after_a_chain_in_parentheses() {
    check_errors(
        "nil_parentheses",
        &format!("{PLACES}(line?.at)?.move(1)"),
        &[("20:1", "write it without parentheses: `a?.b?.call`")],
    );
    let source = format!("{PLACES}line?.at?.move(1)\nputs (line?.at)?.x");
    assert_eq!(same_done("nil_no_parentheses", &source), "2\n");
}

/// `run` goes on with the old struct, here the new one lies in the same place.
#[test]
fn struct_replaced_before_a_call() {
    let reason = "not supported yet: a new value in the place of this `Point?`";
    check_errors(
        "nil_replaced",
        &format!("{PLACES}p?.move(if true\n  p = nil\n  p = Point.new(x: 5)\n  1\nelse\n  2\nend)"),
        &[("20:1", reason)],
    );
    check_errors(
        "nil_replaced_inside",
        &format!("{PLACES}line?.go"),
        &[("10:5", reason)],
    );
    // Here only another struct changes.
    let source = format!(
        "{PLACES}def other(line : Line) : Int\n  line.at = nil\n  line.at = Point.new(x: 7)\n  \
         line.at?.x ?? 0\nend\nline?.at?.move(other(line ?? Line.new(at: nil)))\nputs line"
    );
    let output = same_done("nil_other_replaced", &source);
    assert_eq!(output, "Line(at: Point(x: 8))\n");
}

/// Every `return` of such a function goes through one block.
#[test]
fn results_of_functions_with_arrays() {
    let source = "\
struct P
  x : Int
end
struct Big
  f0 : Int = 0
  f1 : Int = 1
  f2 : Int = 2
  f3 : Int = 3
  f4 : Int = 4
  f5 : Int = 5
  f6 : Int = 6
  f7 : Int = 7
  f8 : Int = 8
  f9 : Int = 9
  f10 : Int = 10
  f11 : Int = 11
  f12 : Int = 12
  f13 : Int = 13
  f14 : Int = 14
  f15 : Int = 15
  f16 : Int = 16
  f17 : Int = 17
  f18 : Int = 18
  f19 : Int = 19
end
def last(n : Int) : Int?
  a = [1, 2]
  a << n
  return nil if n == 0
  a[a.size - 1]
end
def point(n : Int) : P?
  a : Array(P?) = [P.new(x: n), nil]
  return a[1] if n == 0
  a[0]
end
def big(n : Int) : Big?
  a : Array(Big?) = [Big.new(f0: n), nil]
  return a[1] if n == 0
  a[0]
end
def flag(n : Int) : Bool?
  a : Array(Bool?) = [n > 1, nil]
  n == 0 ? a[1] : a[0]
end
def plain(n : Int) : Int?
  a = [n]
  a[0]
end
for i in 0..2
  puts last(i), point(i), big(i), flag(i), plain(i)
end";
    let expected = "\n\n\n\n\
0
1
P(x: 1)
Big(f0: 1, f1: 1, f2: 2, f3: 3, f4: 4, f5: 5, f6: 6, f7: 7, f8: 8, f9: 9, f10: 10, f11: 11, f12: 12, f13: 13, f14: 14, f15: 15, f16: 16, f17: 17, f18: 18, f19: 19)
false
1
2
P(x: 2)
Big(f0: 2, f1: 1, f2: 2, f3: 3, f4: 4, f5: 5, f6: 6, f7: 7, f8: 8, f9: 9, f10: 10, f11: 11, f12: 12, f13: 13, f14: 14, f15: 15, f16: 16, f17: 17, f18: 18, f19: 19)
true
2
";
    assert_eq!(
        same_done("nil_results_of_functions_with_arrays", source),
        expected
    );
}

/// A default value sees the parameters before it.
#[test]
fn default_values() {
    let source = "\
struct P
  x : Int
end
def f(a : Int? = nil, b : Int = a ?? 3, c : Bool = a == nil) : Int
  puts \"#{a} #{b} #{c}\"
  b
end
def g(a : Bool? = nil, b : Bool = a ?? true, n : Int? = a == nil ? nil : 4) : Bool
  puts \"#{a} #{b} #{n}\"
  b
end
def h(p : P? = nil, q : P = p ?? P.new(x: 7), r : P? = p, s : Int? = p?.x) : Int
  puts \"#{p} #{q} #{r} #{s}\"
  q.x
end
def k(a : Float? = 2, b : Float = (if a then a + 1 else 0.5 end), t : Int = a ? 1 : 2) : Float
  puts \"#{a} #{b} #{t}\"
  b
end
def same(a : Int? = 5, b : Int? = a, c : Int? = b) : Int?
  c
end
struct S
  v : Int? = 1
  def m(a : Int? = v, b : Int = a ?? 3, c : Int = pick(a, b), p : P? = nil, x : Int = p?.x ?? 0) : Int
    puts \"#{a} #{b} #{c} #{p} #{x}\"
    b
  end
  def pick(a : Int?, b : Int) : Int
    (a ?? 0) + b
  end
end
f
f(1)
f(b: 9)
g
g(false)
h
h(P.new(x: 1))
k
k(nil)
puts same
puts same(nil)
puts same(a: 4)
S.new.m
S.new(v: nil).m
S.new.m(8, p: P.new(x: 5))";
    let expected = " 3 true
1 1 false
 9 true
 true 
false false 4
 P(x: 7)  
P(x: 1) P(x: 1) P(x: 1) 1
2.0 3.0 1
 0.5 2
5

4
1 1 2  0
 3 3  0
8 8 16 P(x: 5) 5
";
    assert_eq!(same_done("nil_default_values", source), expected);
}

/// An integer that can be `nil` next to a fraction.
#[test]
fn integer_or_nil_and_float() {
    let source = "\
struct Point
  x : Int?
end
def opt(n : Int) : Int?
  n > 0 ? n : nil
end
def half(n : Int) : Float?
  n > 0 ? 0.5 : nil
end
def checked(n : Int?) : Int
  requires n != 2.5
  1
end
x = opt(1)
puts x == 1.0, 1.0 == x, x != 2.5, opt(0) == 1.0, opt(0) != 1.0
puts opt(1) == half(1), opt(0) == half(0), Point.new(x: 3).x == 3.0
puts checked(2)";
    let expected = "true\ntrue\ntrue\nfalse\ntrue\nfalse\ntrue\ntrue\n1\n";
    assert_eq!(same_done("integer_or_nil_and_float", source), expected);
}
