//! `to_s` and `join` of compiled programs.

use super::*;

#[test]
fn to_s_of_every_value() {
    let source = r##"struct P
  x : Int
  name : String?
end

enum E
  none
  some(value : Float)
end

texts = [5.to_s, 1.5.to_s, true.to_s, "a#{1}".to_s, :ok.to_s, (1..3).to_s]
texts << P.new(x: 1, name: nil).to_s
texts << P.new(x: 1, name: "a\"b").to_s
texts << E.none.to_s
texts << E.some(2.0).to_s
texts << (1, "a", nil).to_s
texts << [1, 2].to_s
texts << nil.to_s
maybe : Int? = 5
texts << (maybe?.to_s ?? "none")
maybe = nil
texts << (maybe?.to_s ?? "none")
puts texts
puts texts.map { |text| text.size }"##;
    same_with_gc("to_s_all", source);
}

#[test]
fn joins() {
    let source = r##"struct P
  x : Int
end
struct Own
  x : Int

  def to_s : String
    puts "own #{x}"
    "<#{x}>"
  end
end
names = ["a#{1}", "b", "a#{2}" * 40]
puts names.join(", "), names.join, names.join("#{1}-")
puts [1, 2].join, [1.5].join("x"), [true, false].join("|"), [:a, :b].join(" ")
puts ["a", nil, "c"].join("-"), [nil, 1].join("-"), [(1, "a"), (2, "b")].join(" ")
puts [P.new(x: 1), P.new(x: 2)].join("+")
puts [Own.new(x: 1), Own.new(x: 2)].join("+")
none : Array(String) = []
puts none.join("-").size
puts "a b c".split.join("-"), (0...5).map { |i| "n#{i}" }.join(",")"##;
    same_with_gc("to_s_join", source);
}

/// An own `to_s` is called wherever such a struct lies, as many times and in the same order.
#[test]
fn own_to_s_inside_values() {
    let source = r##"struct In
  n : Int
  def to_s : String
    puts "in to_s #{n}"
    "<#{n}>"
  end
end
struct Out
  a : In
  b : In?
end
enum E
  none
  some(value : In)
end
struct Box(T)
  v : T
  def to_s : String
    "Box(#{v})"
  end
end
struct Mut
  n : Int
  def to_s : String
    puts "mut"
    "#{n}"
  end
end
i = In.new(n: 1)
puts i
puts "x #{i} y #{In.new(n: 2)} z"
puts Out.new(a: i, b: nil)
puts "a #{Out.new(a: i, b: In.new(n: 3))} b"
puts [i, In.new(n: 4)]
puts (i, 5)
puts E.some(i)
puts "#{E.none} #{E.some(i)}"
o : In? = i
puts o
puts "[#{o}]"
o = nil
puts "[#{o}]"
puts i.to_s.size
puts Out.new(a: i, b: i).to_s.size
puts [i].to_s
puts [i, i].join("-")
puts Box(In).new(v: i)
puts Box(String).new(v: "text")
puts Box(Box(Int)).new(v: Box(Int).new(v: 1))
m = Mut.new(n: 1)
puts m
puts m
puts "#{m}"
puts [m]
puts m.to_s
t = "#{i}"
puts t
puts i == i"##;
    same_with_gc("to_s_own", source);
}

/// The same for a `to_s` that takes no memory, and `String` next to `nil`.
#[test]
fn own_to_s_gives_a_literal() {
    let source = r##"struct Point
  x : Int = 0
  def to_s : String
    "p"
  end
end
struct Box
  point : Point
end
enum E
  a(p : Point)
end
t = "a#{1}"
puts "a" == nil, nil == "a", "a" != nil, nil != "a", t == nil, nil == t, t != nil
p = Point.new
puts p, "#{p}", p.to_s, p.to_s.size
box = Box.new(point: p)
puts "#{box}", box
q : Point? = nil
puts q, [q]
q = p
puts q, "[#{q}]"
ps : Array(Point?) = [nil, p]
puts ps, ps.join("-")
e = E.a(p)
puts e, (p, 2), [e]
def some(b : Bool) : String?
  b ? "s" : nil
end
puts some(true) == nil, nil == some(false), "s" == some(true), some(false) != "s"
puts (t, nil) == ("a1", nil)"##;
    same_with_gc("to_s_literal", source);
}

#[test]
fn panic_in_own_to_s() {
    let own = "struct Z\n  n : Int\n  def to_s : String\n    \"#{10 / n}\"\n  end\nend\n";
    for (i, code) in [
        "puts \"start #{1} #{Z.new(n: 0)} end\"",
        "puts [Z.new(n: 1), Z.new(n: 0)]",
        "puts Z.new(n: 0).to_s",
        "puts (1, Z.new(n: 0))",
        "text = [Z.new(n: 0)].join",
        "panic \"a #{Z.new(n: 0)}\"",
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!("{own}puts \"ok\"\n{code}");
        let (_, output, _) = same(&format!("to_s_zero_{i}_output"), &source);
        assert_eq!(output, "ok\n");
        same_panic(&format!("to_s_zero_{i}"), &source, "4:8", "");
    }
}

/// A text of a value in the message of `panic` does not call an own `to_s`.
#[test]
fn value_in_a_message_of_panic() {
    let own =
        "struct Z\n  n : Int\n  def to_s : String\n    puts \"called\"\n    \"z\"\n  end\nend\n";
    let source = format!(
        "{own}def f(z : Z, name : String) : Int\n  requires z.n > 0 && name.size > 1\n  1\nend\n\
         puts f(Z.new(n: 1), \"ab\")\nputs f(Z.new(n: 1), \"a\")"
    );
    let (code, output, _) = same("to_s_message", &source);
    assert_eq!((code, &*output), (Some(1), "1\n"));
}

#[test]
fn depth_of_own_to_s() {
    let source =
        "struct R\n  n : Int\n  def to_s : String\n    \"#{self}\"\n  end\nend\nputs R.new(n: 1)";
    let (code, output, _) = same("to_s_deep", source);
    assert_eq!((code, &*output), (Some(1), ""));
    // The struct calls itself through a function, and the last calls fit or do not fit.
    let common = "struct R\n  n : Int\n  def to_s : String\n    n == 0 ? \"end\" : \"#{R.new(n: n - 1)}\"\n  \
                  end\nend\n";
    for n in 4990..=5002 {
        for (i, code) in [
            format!("puts R.new(n: {n})"),
            format!("puts [R.new(n: {n})]"),
            format!("puts R.new(n: {n}).to_s"),
            format!("puts [R.new(n: {n})].join"),
        ]
        .iter()
        .enumerate()
        {
            if i == 0 || n >= 4998 {
                same(&format!("to_s_depth_{i}_{n}"), &format!("{common}{code}"));
            }
        }
    }
}

/// A field with the name of a method that every value has is still a field.
#[test]
fn fields_with_names_of_methods() {
    let source = r##"struct S
  to_s : String
  hash : Int
  size : Int
  join : String
end

struct N
  to_s : Int
end

struct Box(T)
  to_s : T
end

def quiet(n : N) : Int
  n.to_s * 2
end

s = S.new(to_s: "field", hash: 5, size: 6, join: "j")
puts s.to_s
puts s.hash + s.size
puts s.join
puts s
puts "#{s.to_s} of #{s}"
text = "#{s}"
puts text.size
maybe : S? = s
puts maybe?.to_s
puts [s].map { |one| one.to_s }
puts [s].to_s
n = N.new(to_s: 5)
n.to_s += 1
puts n.to_s + 1
puts quiet(n)
puts n
puts Box(Float).new(to_s: 1.5).to_s
puts Box(String).new(to_s: "in a box").to_s.size"##;
    let output = "field\n11\nj\nS(to_s: \"field\", hash: 5, size: 6, join: \"j\")\n";
    let printed = same_with_gc("to_s_fields", source);
    assert!(printed.starts_with(output), "{printed}");
}
