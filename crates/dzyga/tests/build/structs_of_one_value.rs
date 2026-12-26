//! `struct OrderId(Int)`: the compiled program prints the same and costs the same as with `Int`.

use super::*;

const TYPES: &str = r###"def tail(a : String, b : String) : String
  "#{a}#{b}"
end
struct OrderId(Int)
struct UserId(Int)
struct Owner(UserId)
struct Tags(Array(String))
struct Nick(String?)
struct Yes(Bool)
struct Sym(Symbol)
struct Spot((Int, Int))
struct Price(Float)
struct Email(String)
  invariant value.include?("@")

  def domain : String
    value.split("@")[1]
  end

  def self.parse(text : String) : Email
    new(text.strip)
  end
end
struct Money(Int)
  def +(other : Money) : Money
    Money.new(value + other.value)
  end
  def <=>(other : Money) : Int
    value <=> other.value
  end
end
struct Line
  owner : Owner
  id : OrderId?
end
struct Num(Int)
  def to_s : String
    "##{value}"
  end
end
struct Outer(Num)
def name(id : OrderId) : String
  case id
  in OrderId(0) then "none"
  in OrderId(n) then "order #{n}"
  end
end
"###;

#[test]
fn everything_about_one_value() {
    let code = r###"id = OrderId.new(5)
puts id
puts "/orders/#{id}"
puts [id]
s = tail(id.to_s, "!")
puts s
puts id.value + 1
puts Email.new("a@b"), [Email.new("a@b")], tail(Email.new("a@b").to_s, "?")
owner = Owner.new(UserId.new(5))
puts owner, [owner], Line.new(owner: owner, id: id)
puts Num.new(5), [Num.new(5)], Outer.new(Num.new(7)), [Outer.new(Num.new(7))]
puts tail(Outer.new(Num.new(7)).to_s, "x")
puts [id, id].join("-"), [Email.new("a@b"), Email.new("c@d")].join("-")
puts [Tags.new(["a"]), Tags.new([])].join("-")
puts [Nick.new(nil), Nick.new("a")].join("-"), [Yes.new(true), Yes.new(false)].join("-"), [Sym.new(:a)].join("-")
a : Array(Nick?) = [Nick.new(nil), Nick.new("a"), nil]
puts a.join("-"), a
puts [Outer.new(Num.new(7))].join("-")
puts name(OrderId.new(0)), name(id)
puts Tags.new(["a"]), [Tags.new(["a"])], [Nick.new(nil)], [Spot.new((1, 2))], Nick.new(nil), Nick.new("q"), Yes.new(true), Sym.new(:a), [Sym.new(:a)]
puts tail(Tags.new(["a"]).to_s, "!"), tail(Nick.new("a").to_s, "!")
puts Price.new(3)
puts Money.new(2) + Money.new(3), Money.new(1) < Money.new(2)
puts Email.parse(" a@b ").domain
puts id == OrderId.new(5), id == OrderId.new(6)
case owner
in Owner(UserId(n)) then puts n
end
maybe : OrderId? = nil
puts maybe
maybe = id
puts maybe, "<#{maybe}>"
"###;
    let expected = r###"5
/orders/5
[OrderId(5)]
5!
6
a@b
[Email("a@b")]
a@b?
5
[Owner(UserId(5))]
Line(owner: Owner(UserId(5)), id: OrderId(5))
#5
[#5]
#7
[Outer(#7)]
#7x
5-5
a@b-c@d
["a"]-[]
-a
true-false
a
-a-
[Nick(nil), Nick("a"), nil]
#7
none
order 5
["a"]
[Tags(["a"])]
[Nick(nil)]
[Spot((1, 2))]

q
true
a
[Sym(:a)]
["a"]!
a!
3.0
5
true
b
true
false
5

5
<5>
"###;
    let output = same_with_gc("one_value", &format!("{TYPES}{code}"));
    assert_eq!(output, expected);
}

#[test]
fn broken_invariant_of_one_value() {
    let line = TYPES.lines().count();
    let text = "contract of `Email` is broken: `invariant value.include?(\"@\")`";
    let code =
        format!("{TYPES}def make(text : String) : Email\n  Email.new(text)\nend\nmake(\"ab\")");
    same_panic(
        "one_value_invariant",
        &code,
        &format!("{}:3", line + 2),
        text,
    );
    let code = format!("{TYPES}puts Email.parse(\"a@b\")\nputs Email.parse(\"ab\")");
    same_panic("one_value_parse", &code, "21:5", text);
}

#[test]
fn one_value_in_an_array_in_a_function_and_in_an_actor() {
    let code = "ids : Array(OrderId) = []\nfor i in 1..3\n  ids << OrderId.new(i)\nend\n\
                def first(items : Array(T)) : T? forall T\n  items[0]\nend\n\
                total = 0\nfor id in ids\n  total += id.value\nend\n\
                puts total, ids, [first(ids)], ids == [OrderId.new(1)]";
    assert_eq!(
        same_done("one_value_array", &format!("{TYPES}{code}")),
        "6\n[OrderId(1), OrderId(2), OrderId(3)]\n[OrderId(1)]\nfalse\n"
    );
}

/// `ensures` and `invariant` are not in the program at all.
#[test]
fn one_value_with_only_requires() {
    let folder = save(
        "one_value_only_requires",
        &format!("{TYPES}puts Email.new(\"ab\")"),
    );
    let built = dzyga(&folder, &["build", "--only-requires", "a.dzg"]);
    assert_eq!(built, done(""));
    assert_eq!(program(&folder, "a"), done("ab\n"));
}

#[test]
fn one_value_and_classes() {
    let code = r###"class User
  id : OrderId
  writable email : Email
  invariant id.value > 0

  def rename(text : String)
    self.email = Email.new(text)
  end
end
struct Boss(User)
struct Maybe(User?)
class Box(T)
  item : T
end
user = User.new(id: OrderId.new(5), email: Email.new("a@b"))
boss = Boss.new(user)
user.rename("c@d")
puts boss.value.email, [boss], boss == Boss.new(user)
puts Maybe.new(user).value?.id ?? OrderId.new(0)
puts Box(OrderId).new(item: OrderId.new(7)).item
"###;
    let shown = "c@d\n[Boss(User(id: OrderId(5), email: Email(\"c@d\")))]\ntrue\n5\n7\n";
    let code = format!("{TYPES}{code}");
    assert_eq!(same_with_gc("one_value_classes", &code), shown);
    let place = format!("{}:18", TYPES.lines().count() + 7);
    let text = "contract of `Email` is broken: `invariant value.include?(\"@\")`";
    let code = format!("{code}user.rename(\"bad\")\n");
    same_panic("one_value_in_a_class", &code, &place, text);
}
