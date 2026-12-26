//! Strings of compiled programs: where they lie, their methods and their memory.

use super::memory::memory;
use super::*;

#[test]
fn all_places_and_methods() {
    let source = r##"struct User
  name : String
  city : String? = nil
  age : Int = 0

  def title(prefix : String, suffix : String = "(#{name.size})") : String
    "#{prefix} #{name} #{suffix}"
  end

  def rename(new : String)
    name = "#{new} #{name}"
  end
end

struct Money
  cents : Int
  unit : String

  def to_s : String
    "#{cents / 100}.#{(cents % 100).to_s.rjust(2, "0")} #{unit}"
  end
end

struct Bill
  sum : Money
  note : String?
end

enum Status
  ok
  failed(reason : String)
  paid(sum : Money, by : String)
end

GREETING = "hel" * 1
NAMES = User.new(name: "const #{GREETING}")

def pick(flag : Bool) : String?
  return nil if flag
  "picked"
end

def nothing(flag : Bool) : String?
  nil
end

def wrap(text : String, times : Int) : String
  return text if times == 0
  "<#{wrap(text, times - 1)}>"
end

def same(x : T, y : T) : Bool forall T
  x == y
end

def first_of(x : T, y : T) : T forall T
  x
end

def show(items : borrow Array(String))
  puts items
  for item in items
    puts "#{item}, #{item.size}"
  end
end

def add(items : borrow mut Array(User), name : String)
  items << User.new(name: "#{name}!")
  items[0].rename("mr")
end

long = "abc " * 40
puts long.size
name = "Olena"
puts name
copy = name
name = "#{name} #{long}"
puts copy
puts name.size
u = User.new(name: "Ivan")
v = u
v.name = "Petro #{v.name}"
v.rename("Dr")
puts u
puts v
puts v.title("sir")
puts v.title("sir", "x")
puts u.city
puts "city: #{u.city}|"
u.city = "Київ"
puts u
puts u.city?.size
puts u.city?.upcase
puts [u, v]
m = Money.new(cents: 1205, unit: "грн")
puts m
puts "#{m} and #{[m, m]}"
bill = Bill.new(sum: m, note: nil)
puts bill
puts "#{bill} #{bill.to_s.size}"
s = Status.failed(reason: "a \"quoted\"\n\t\\ \#{x}")
puts s
puts Status.paid(sum: m, by: "card")
puts (1, "a", nil)
puts pick(true)
puts pick(false)
puts nothing(true) ?? "none"
puts wrap("deep", 30)
puts same("a", "a")
puts same("ab", "a#{"b"}")
puts first_of("one", "two")
puts same((1, "x"), (1, "x"))
puts u == u
puts u == v
words = "one two  three".split
show(words)
show("a,b,,c,,".split(","))
show("їжа".chars)
show("a\nb\nc".lines)
words << "four"
puts words.join("-")
puts words.join
puts [1, 2, 3].join(", ")
puts [m, m].join(" + ")
puts [:a, :b].join(" ")
users = [u]
add(users, "New")
puts users
puts users[0].name
puts "42".to_i ?? 0
puts "x".to_i
puts "1.5".to_f
puts "abc".index("c")
puts "abc".index("z")
puts "abc"[0]
puts "abc"[1..]
puts "привіт"[1..3]
puts "привіт"[2]
puts "-" * 20
puts "ab".ljust(5, ".")
puts "ab".rjust(5)
puts "aXbX".sub("X", "-")
puts "aXbX".gsub("X", "-")
puts "  hi ".strip
puts "hi".include?("h")
puts "hi".start_with?("i")
puts "hi".end_with?("i")
puts "".empty?
puts "a" < "b"
puts "a" <=> "b"
puts "b" >= "c"
text = "x"
i = 0
keep : Array(String) = []
while i < 200
  text = "#{i}:#{text}"[0..100]
  keep << "item #{i}" if i % 20 == 0
  i += 1
end
puts text
puts keep
puts NAMES
puts GREETING
def kind(x : String) : Int
  case x
  in "yes" | "y"
    1
  in "no"
    2
  in _
    3
  end
end
puts kind("yes")
puts kind("no")
puts kind("?")
maybe : String? = pick(false)
case maybe
in "picked"
  puts "p"
in nil
  puts "n"
in other
  puts other
end
maybe = nil
puts maybe
puts :sym.to_s.size
puts 5.to_s.size
puts 1.5.to_s
puts true.to_s
puts (1..3).to_s
puts Status.ok.to_s
puts nil.to_s.size
puts ["b", "a", "c"].sort
puts ["bb", "a", "ccc"].map { |x| x.size }
puts [1, 2].map { |x| "n#{x}" }
puts ["bb", "a", "ccc"].sort_by { |x| x.size }
puts ["bb", "a", "ccc"].max
puts ["bb", "a", "ccc"].select { |x| x.size > 1 }
puts ["bb", "a", "ccc"].find { |x| x.size > 1 }
puts ["bb", "a", "ccc"].include?("a")"##;
    same_with_gc("strings_all", source);
}

/// Each of them stays the same while the program makes many others.
#[test]
fn living_strings() {
    let source = r##"struct Name
  text : String
  note : String? = nil
end

struct Deep
  name : Name
  other : Name?
  pair : (String, Int)
end

enum Shape
  empty
  named(name : String, deep : Name)
  many(count : Int)
end

struct Box(T)
  value : T
end

WORD = "con" * 2
PEOPLE = Name.new(text: "static #{WORD}", note: "x#{WORD}")
MAYBE : String? = "maybe #{WORD}"

def garbage(n : Int) : Int
  size = 0
  for i in 0...n
    text = "garbage #{i}"
    size += text.size
  end
  size
end

def make(n : Int) : Deep
  name = Name.new(text: "n#{n}")
  garbage(50)
  Deep.new(name: name, other: Name.new(text: "o#{n}", note: "z#{n}"), pair: ("p#{n}", n))
end

def through(a : String, b : Name, c : (String, String?), d : Shape, e : String?) : String
  garbage(300)
  "#{a} #{b} #{c} #{d} #{e}"
end

def early(n : Int) : String?
  text = "early #{n}"
  garbage(20)
  return nil if n % 3 == 0
  return text if n % 3 == 1
  "#{text}!"
end

a = "a#{1}"
b = Name.new(text: "b#{2}")
c = make(3)
d : String? = "d#{4}"
e = ("e#{5}", b, "e#{6}")
f = Shape.named(name: "f#{7}", deep: Name.new(text: "f#{8}", note: "f#{9}"))
g = ["g#{1}", "g#{2}"]
h = [c, make(4)]
i : Array(String?) = [nil, "i#{1}"]
j = Box(String).new(value: "j#{1}")
k = [f, Shape.empty, Shape.many(3)]
l = "one two three #{a}".split
long = "long #{a}" * 50
puts garbage(100_000)
puts a
puts b
puts c
puts d
puts e
puts f
puts g
puts h
puts i
puts j
puts k
puts l
puts long.size
puts WORD
puts PEOPLE
puts MAYBE
puts through("t#{1}", Name.new(text: "t#{2}"), ("t#{3}", nil), Shape.named(name: "t#{4}", deep: b), "t#{5}")
puts through("t#{1}", make(5).name, ("t#{3}", early(4)), f, early(3))
for n in 0...6
  puts early(n)
  puts early(n) ?? "none #{n}"
end
c = make(7)
f = Shape.many(1)
d = nil
g = ["new #{1}"]
puts garbage(1000)
puts c
puts f
puts d
puts g"##;
    same_with_gc("strings_living", source);
}

#[test]
fn comparisons() {
    let source = r##"struct S
  a : String
  b : String?
end
struct Own
  a : String
  def ==(other : Own) : Bool
    "#{a}#{1}".upcase == "#{other.a}1".upcase
  end
  def hash : Int
    a.size
  end
end
struct Holds
  o : Own
  t : (String, Own?)
end
def opt(n : Int) : String?
  n == 0 ? nil : "o#{n}"
end
a : String? = opt(1)
b : String? = opt(0)
puts a == b
puts a == "o1"
puts "o1" == a
puts a == nil
puts nil == a
puts b == nil
puts b == opt(0)
puts a != b
puts S.new(a: "x#{1}", b: nil) == S.new(a: "x1", b: nil)
puts S.new(a: "x#{1}", b: a) == S.new(a: "x1", b: opt(1))
puts S.new(a: "x#{1}", b: a) == S.new(a: "x1", b: nil)
puts Own.new(a: "q") == Own.new(a: "Q")
h = Holds.new(o: Own.new(a: "q"), t: ("t#{1}", Own.new(a: "w")))
i = Holds.new(o: Own.new(a: "Q"), t: ("t1", Own.new(a: "W")))
puts h == i
puts [h].include?(i)
puts ["a", "b"].include?("b")
puts ("a", nil) == ("a", "b")
puts ("a", 1) == ("a", 1.0)
x = "k#{1}"
puts x == x
puts x > "k0""##;
    same_with_gc("strings_equal", source);
}

#[test]
fn branches_loops_and_calls() {
    let source = r##"def loud(n : Int) : String
  puts "loud #{n}"
  "L#{n}"
end
text = if loud(1).size > 1 then "a#{1}" else "b" end
puts text
text = "z" if text == "a1"
puts text
puts "#{loud(1)} #{loud(2)} #{"in #{loud(3)}"}"
i = 0
while i < 5
  i += 1
  t = "t#{i}"
  next if t == "t2"
  break if t == "t4"
  puts t
end
for c in "abc".chars
  for d in "xy".chars
    next if d == "x" && c == "b"
    puts "#{c}#{d}"
  end
end
words = "b a c".split
words = words.sort
puts words
words = "q w".split
puts words
words[0] = "changed #{words[1]}"
puts words
puts words[5] if words.size > 10
def many(a : String, b : String = "d#{a}", c : String = "#{b}#{a}".upcase, d : (String, Int) = ("t#{a}", 1)) : String
  "#{a}|#{b}|#{c}|#{d}"
end
puts many("x")
puts many("x", "y")
puts many(b: "q", a: "w")
def fact(n : Int) : String
  requires n >= 0
  ensures result.size > 0
  n == 0 ? "1" : "#{n}*#{fact(n - 1)}"
end
puts fact(5)
name : String? = "n#{1}"
if name
  puts name.upcase
end
puts name?.size ?? 0
name ??= "q"
puts name
puts (name ?? "x").upcase
s = "text"
s = s.upcase
s = "#{s}#{s}"
s = s * 2
puts s
puts "abc".split("b").map { |v| v * 2 }
puts ["b c", "a"].flat_map { |v| v.split }
["a"].each { |v| puts v.upcase }
puts ["b", "a"].min_by { |v| v }
total = ""
["a", "b"].each { |v| total = "#{total}#{v}" }
puts total
puts [("b", 1), ("a", 2)].map { |v| "#{v}" }
puts ["b", "a"].all? { |v| v.size == 1 }"##;
    same_with_gc("strings_flow", source);
}

/// A method works with the struct of a `T?` that has become `nil`.
#[test]
fn place_that_became_nil() {
    let source = r##"struct P
  name : String
  def slow(&block : Int -> nil) : String
    text = ""
    for i in 0...100
      text = "#{i}"
      block.call(i)
    end
    "#{name} #{text}"
  end
end
x : P? = P.new(name: "first#{1}")
puts x?.slow { |n| x = nil }
puts x"##;
    assert_eq!(same_with_gc("strings_nil_place", source), "first1 99\n\n");
    let source = r##"y : String? = "abc#{5}"
puts y?.ljust(begin
  y = nil
  9
end, ".")
puts y"##;
    assert_eq!(same_with_gc("strings_nil_text", source), "abc5.....\n\n");
    let source = r##"y : String? = "abc#{5}"
if y
  z = "#{y}#{if y.size > 1 then (y ?? "").upcase else "q" end}"
  puts z
end
a = "a#{1}"
puts a.ljust(begin
  a = "zz"
  9
end, ".")
puts "a#{1}" < begin
  a = "b"
  a
end
b = "q#{1}"
puts (b, begin
  b = "new"
  1
end)
puts b * begin
  b = "w"
  2
end"##;
    same_with_gc("strings_changed_before", source);
}

/// A string that only a block has, and a string that leaves the block.
#[test]
fn strings_in_blocks() {
    let source = r##"struct Named
  name : String

  def each_letter(&block : String -> Bool) : Int
    count = 0
    for letter in name.chars
      count += 1 if block.call("#{letter}#{count}")
    end
    count
  end

  def to_s : String
    "<#{name}>"
  end
end

def found(items : borrow Array(String), n : Int) : String
  items.each do |item|
    text = "#{item}-#{n}"
    return text if text.size > n
  end
  "none #{n}"
end

def with(n : Int, &block : String -> T) : T forall T
  block.call("n#{n}")
end

def many(items : borrow Array(String)) : String?
  items.find { |item| "#{item}!" == "a3!" }
end

names = (0...5).map { |i| "a#{i}" }
puts names.map { |name| "#{name}#{name}" }.map { |name| name.upcase }
sizes = 0
names.each do |name|
  inside = "#{name} only here"
  for i in 0...20
    inside = "#{inside[0..5]}#{i}"
  end
  sizes += inside.size
end
puts sizes
x = loop { break "#{names[2]} stop" }
puts x
y = loop do
  z = "z#{sizes}"
  sizes += 1
  next if sizes % 7 != 0
  break z.ljust(9, "*")
end
puts y
puts found(names, 3), found(names, 40)
puts with(4) { |text| "#{text}#{text}" }, with(5) { |text| text.size }
puts many(names), many(["q"])
puts Named.new(name: "abc").each_letter { |letter| letter != "b1" }
puts names.select { |name| "#{name}" > "a1" }.reject { |name| name == "a3" }
puts names.reduce("") { |all, name| "#{all}#{name}" }
puts names.flat_map { |name| [name, "#{name}+"] }
puts names.flat_map { |name| name.chars }.join
puts names.sort_by { |name| "#{9 - (name[1].to_i ?? 0)}" }
puts names.max_by { |name| "#{name}x" }, names.min_by { |name| name.size }
puts names.map { |name| Named.new(name: "#{name}n") }
puts names.map { |name| (name, "#{name}t") }
names.each_with_index { |name, i| puts "#{i}#{name}" }
names.each_slice(2) { |part| puts part.join("+") }
puts names.any? { |name| "#{name}" == "a4" }, names.count { |name| name.include?("a") }
total = ""
names.each do |name|
  names.each do |other|
    break if "#{other}" == "a2"
    total = "#{total}#{name}#{other}"
  end
end
puts total
puts names"##;
    same_with_gc("strings_blocks", source);
}

#[test]
fn methods_of_any_text() {
    let texts = [
        "",
        " ",
        "abc",
        "  Привіт, Світ!  ",
        "👍🏽 é ß",
        "a,b,,c,",
        "one\\ntwo\\n\\nthree",
        "-12",
        "1.5e3",
        "\\\"q\\\" \\\\ \\#{x} \\t",
    ];
    let mut source = String::from(
        "def all(t : String, u : String)\n  puts t, t.size, t.empty?, t.strip, t.upcase, t.downcase\n  \
         puts t.chars, t.lines, t.split, t.split(u), t.split(\",\")\n  \
         puts t.include?(u), t.start_with?(u), t.end_with?(u), t.index(u), t.index(\"b\")\n  \
         puts t.sub(u, \"<>\"), t.gsub(u, \"<>\"), t.gsub(\"b\", u)\n  \
         puts t.ljust(8), t.rjust(8, \"їж\"), t.to_i, t.to_f, t.to_s, t * 3, t * 0\n  \
         puts t == u, t != u, t < u, t > u, t <= u, t >= u, t <=> u\n  \
         puts t[0..], t[0...1], t[0...t.size / 2], [t, u], (t, u), [t, u].join(t)\n  \
         puts t[0], t[t.size - 1] if t.size > 0\nend\n",
    );
    for text in texts {
        for other in ["", ",", "abc", "п"] {
            writeln!(source, "all(\"{text}\", \"{other}\")").unwrap();
        }
    }
    same_with_gc("strings_methods", &source);
}

/// Short strings lie in the heap and long ones do not.
#[test]
fn any_length() {
    let source = r##"struct Named
  name : String
  other : String?
end

def check(n : Int)
  a = "x" * n
  b = "#{"x" * (n - 1)}#{"x"}"
  puts a == b, a <=> b, a.size, a[1..].size, a[0...n - 1] == b[1..], a.upcase == b
  c = Named.new(name: a, other: "#{b}y")
  items = [a, b, "#{a}#{b}"]
  items << "#{a}z"
  for i in 0...50
    items[0] = "#{b}#{i}"
  end
  puts c, items, a.sub("x", "yy"), a.gsub("x", "яя").size, a.chars.size
end

for n in [1, 63, 64, 65, 1000]
  check(n)
end"##;
    same_with_gc("strings_length", source);
}

#[test]
fn panics() {
    for (i, (code, reason)) in [
        ("\"a\" * -1", ""),
        ("\"abc\"[5..9]", ""),
        ("\"abc\"[-9..]", ""),
        (
            "\"abc\"[9]",
            "there is no character with index 9, the string size is 3",
        ),
        ("\"a\".ljust(5, \"\")", ""),
        ("\"a\" * 2_000_000_000", ""),
        ("\"a\".rjust(2_000_000_000)", ""),
    ]
    .into_iter()
    .enumerate()
    {
        let source =
            format!("def f(n : Int) : String\n  \"#{{n}}\"\nend\nputs f(1)\nputs {code}, 1");
        same_panic(&format!("strings_panic_{i}"), &source, "5:6", reason);
    }
    // The started line is not printed.
    let source = "def f(n : Int) : String\n  \"abc\"[n]\nend\nputs \"a #{f(1)} b #{f(7)}\"";
    same_panic("strings_panic_line", source, "2:3", "there is no character");
    let source = "def f(name : String) : Int\n  requires name.size > 2\n  1\nend\nputs f(\"abc\")\n\
                  puts f(\"a#{1}\")";
    same_panic("strings_panic_contract", source, "6:6", "");
    let source = "name = \"a#{1}\"\npanic \"no #{name.upcase}\"";
    same_panic("strings_panic_own", source, "2:1", "no A1");
}

#[test]
fn wrong_order_of_repeat() {
    let expected = "`*` does not work with `Int` and `String`";
    check_errors("strings_order", "puts 2 * \"a\"", &[("1:6", expected)]);
}

#[test]
fn hash_is_not_supported() {
    let expected = [("1:6", "not supported yet: method `hash`")];
    check_errors("strings_hash", "puts \"a\".hash", &expected);
}

#[test]
fn deep_recursion() {
    let source = "def count(n : Int, text : String) : String\n  return text if n == 0\n  \
                  next_one = \"#{text[0..2]}#{n}\"\n  \
                  \"#{count(n - 1, next_one).size}#{next_one}\"\nend\n";
    let done = format!("{source}puts count(9_990, \"a\")");
    same_done("strings_deep", &done);
    let over = format!("{source}puts count(10_001, \"a\")");
    let (code, output, _) = same("strings_too_deep", &over);
    assert_eq!((code, &*output), (Some(1), ""));
}

fn short(count: usize) -> String {
    format!(
        "size = 0\nlast = \"\"\nfor i in 0...{count}\n  text = \"item #{{i % 10}}\"\n  \
         last = text.upcase if i % 3 == 0\n  size += last.size\nend\nputs size"
    )
}

#[test]
fn memory_of_short_strings() {
    let few = memory("strings_few", &short(100_000), "600000\n");
    let many = memory("strings_many", &short(10_000_000), "60000000\n");
    assert!(many <= few + 3, "{few} MB and {many} MB");
}

#[test]
fn memory_of_long_strings() {
    let source = |count: usize| {
        format!(
            "base = \"0123456789\" * 10_000\nsize = 0\nfor i in 0...{count}\n  \
             text = \"#{{base}}#{{i % 10}}\"\n  size += 1 if text.end_with?(\"7\")\nend\nputs size"
        )
    };
    let few = memory("strings_long_few", &source(1000), "100\n");
    let many = memory("strings_long_many", &source(20_000), "2000\n");
    assert!(many <= few + 5, "{few} MB and {many} MB");
}

/// Strings in memory that programs without them do not pay for.
#[test]
fn program_without_strings_has_no_heap() {
    // Then every array is in the heap.
    if env::var_os("DZYGA_SHARED").is_some() {
        return;
    }
    let source = "struct P\n  x : Int\nend\ndef f(n : Int) : Int\n  puts \"n is #{n}, #{[n]}\"\n  \
                  n\nend\nputs \"a #{f(1)} #{P.new(x: 1)}\"\npanic \"b #{1.5}\"";
    for (name, code, expected) in [
        ("without", source.to_string(), false),
        (
            "with",
            format!("t = \"#{{f(3)}}\"\nputs t.size\n{source}"),
            true,
        ),
    ] {
        let folder = save(&format!("strings_heap_{name}"), &code);
        let copy = format!("w {}", folder.join("copy.ll").display());
        assert_eq!(changed(&folder, &copy, ""), done(""));
        let text = fs::read_to_string(folder.join("copy.ll")).unwrap();
        let body = text.lines().filter(|line| !line.starts_with("declare"));
        let body: String = body.collect::<Vec<_>>().join("\n");
        for word in ["@dzyga_heap(", "%heap", "%frame", "%top"] {
            assert_eq!(body.contains(word), expected, "{name}: {word}");
        }
    }
}

/// `DZYGA_GC` finds a string that the GC does not see.
#[test]
fn gc_every_time_finds_a_lost_string() {
    let source = "a = \"a#{1}\"\nb = \"b#{2}\"\nputs a, b";
    let folder = save("strings_lost", source);
    assert_eq!(changed(&folder, ALWAYS, ""), done(""));
    assert_eq!(program(&folder, "a"), done("a1\nb2\n"));
    let lost = format!("{ALWAYS}\n/store ptr %next, ptr %heap/d");
    assert_eq!(changed(&folder, &lost, ""), done(""));
    let (code, output, _) = program(&folder, "a");
    assert_ne!((code, &*output), (Some(0), "a1\nb2\n"));
}

/// The text of the program can look like the code that the build makes.
#[test]
fn text_like_the_code_of_the_build() {
    let source = r##"puts "@c0 = #{1}".size
puts "@c0 = internal global ptr null"
text = "call void @text_symbol(i64 #{2})"
puts text
puts "@symbols %heap = \"#{text}\" }\n!0 = !{}""##;
    same_with_gc("strings_like_code", source);
    // A constant with a string next to such a text is still known to the GC.
    let source = r##"NAME = "a" * 3
puts "@c0 = #{NAME}"
puts "@c1 = #{NAME.size}""##;
    same_with_gc("strings_like_code_constant", source);
}

/// Scenarios "Возврат каретки внутри строки" and "Строка с возвратом каретки без массива"
#[test]
fn carriage_return() {
    let source = r##"struct Line
  text : String
end
line = "a\rb#{1}"
puts line, line.size, Line.new(text: line), "a\r\nb".lines.size"##;
    let expected = "a\rb1\n4\nLine(text: \"a\\rb1\")\n2\n";
    assert_eq!(same_done("strings_carriage_return", source), expected);
}
