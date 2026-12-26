//! The `hash` method: built-in and own.

mod common;

use common::{check, check_panic, execute};

/// All comparisons must give `true`.
#[track_caller]
fn all_true(before: &str, comparisons: &[&str]) {
    for comparison in comparisons {
        check(&format!("{before}puts({comparison})"), "true\n");
    }
}

const POINT: &str = "struct Point
  x : Int
  y : Int
end
enum Payment
  pending
  paid(sum : Int)
end
";

const USER: &str = "class User
  id : Int
  city : String
  def ==(other : User) : Bool
    id == other.id && city == other.city
  end
  def hash : Int
    (id, city).hash
  end
end
a = User.new(id: 1, city: \"Kyiv\")
b = User.new(id: 1, city: \"Kyiv\")
c = User.new(id: 2, city: \"Kyiv\")
";

// Built-in

#[test]
fn equal_values() {
    all_true(
        "",
        &[
            "\"a\".hash == \"a\".hash",
            "1.hash == 1.0.hash",
            "0.0.hash == (-0.0).hash",
            "(1, \"a\").hash == (1, \"a\").hash",
            "(1, 2).hash == (1.0, 2.0).hash",
            "nil.hash == nil.hash",
            "true.hash == true.hash",
            "9007199254740993.hash == 9007199254740992.0.hash",
        ],
    );
}

#[test]
fn different_values() {
    all_true(
        "",
        &[
            "\"a\".hash != \"b\".hash",
            "1.hash != 2.hash",
            "(1, 2).hash != (2, 1).hash",
            "\"a\".hash != :a.hash",
            "true.hash != false.hash",
        ],
    );
}

#[test]
fn struct_and_variant() {
    all_true(
        POINT,
        &[
            "Point.new(x: 1, y: 2).hash == Point.new(x: 1, y: 2).hash",
            "Point.new(x: 1, y: 2).hash != Point.new(x: 2, y: 1).hash",
            "Payment.pending.hash == :pending.hash",
            "Payment.paid(5).hash == Payment.paid(5).hash",
            "Payment.paid(5).hash != Payment.paid(6).hash",
        ],
    );
}

#[test]
fn object_without_its_own_hash() {
    all_true(
        "class A\n  tags : Array(Int) = []\nend\na = A.new\nb = A.new\n",
        &[
            "a.hash == a.hash",
            "a.hash != b.hash",
            "(a, 1).hash == (a, 1).hash",
        ],
    );
}

#[test]
fn not_a_key() {
    let message = |ty| {
        format!("TypeError: `{ty}` has no `hash`, it cannot be a key of `Hash` or a value of `Set`")
    };
    for (code, ty) in [
        ("[1].hash", "Array"),
        ("(1, [2]).hash", "Array"),
        ("(1, ->(n : Int) { n }).hash", "lambda"),
        ("Card.new(tags: []).hash", "Array"),
        ("Tag.list([1]).hash", "Array"),
    ] {
        let source = format!(
            "struct Card\n  tags : Array(Int)\nend\nenum Tag\n  list(items : Array(Int))\nend\n{code}"
        );
        check_panic(&source, code, &message(ty));
    }
}

#[test]
fn extra_argument() {
    let message = "CallError: method `hash` takes no arguments";
    check_panic("5.hash(1)", "5.hash(1)", message);
    check_panic(&format!("{USER}a.hash(1)"), "a.hash(1)", message);
    check_panic(
        "5.hash { 1 }",
        "5.hash { 1 }",
        "CallError: method `hash` does not take a block",
    );
    check_panic(
        "5.hash!",
        "5.hash!",
        "NoMethodError: `Int` has no method `hash!`, `!` does not come by itself: write \
         `hash ?? panic(\"...\")`, and an error from `raises` goes further without it",
    );
}

// Own

#[test]
fn own_hash() {
    all_true(
        USER,
        &[
            "a.hash == b.hash",
            "a.hash == (1, \"Kyiv\").hash",
            "a.hash != c.hash",
            "(a, 1).hash == (b, 1).hash",
            "((0, a), b, 5).hash == ((0, b), a, 5).hash",
            "(a, 1).hash != (c, 1).hash",
            "a?.hash == b.hash",
        ],
    );
    let card = "struct Card\n  owner : User\nend\nenum E\n  of(user : User)\nend\n";
    all_true(
        &format!("{USER}{card}"),
        &[
            "Card.new(owner: a).hash == Card.new(owner: b).hash",
            "E.of(a).hash == E.of(b).hash",
        ],
    );
}

#[test]
fn own_hash_by_a_bare_name_and_through_self() {
    let source = "class A
  id : Int
  def hash : Int
    id * 10
  end
  def bare : Int
    hash
  end
  def through : Int
    self.hash
  end
  def later : (() -> Int)
    ->() { hash + self.hash }
  end
end
class B < A
  def hash : Int
    super + 1
  end
end
struct S
  id : Int
  def hash : Int
    id
  end
  def both : Int
    hash + self.hash
  end
end
";
    check(
        &format!(
            "{source}a = A.new(id: 5)\nputs a.hash, a.bare, a.through, a.later.call
b = B.new(id: 5)\nputs b.hash, b.bare, b.through, b.later.call\nputs S.new(id: 5).both"
        ),
        "50\n50\n50\n100\n51\n51\n51\n102\n10\n",
    );
}

#[test]
fn builtin_hash_through_self() {
    check(
        "class A\n  def same(other : Int) : Bool\n    self.hash == other\n  end\nend
a = A.new\nputs a.same(a.hash), a.same(A.new.hash)",
        "true\nfalse\n",
    );
}

#[test]
fn super_without_a_hash_in_the_parent() {
    let source = "class Animal
end
class Dog < Animal
  id : Int = 1
  def ==(other : Dog) : Bool
    id == other.id
  end
  def hash : Int
    super
  end
end
a = Dog.new
b = Dog.new
";
    all_true(source, &["a.hash == a.hash", "a.hash != b.hash"]);
}

#[test]
fn hash_and_equality_of_the_parent() {
    all_true(
        "class Animal
  id : Int
  def ==(other : Animal) : Bool
    id == other.id
  end
  def hash : Int
    id.hash
  end
end
class Cat < Animal
end
class Dog < Animal
end
",
        &["Cat.new(id: 1).hash == Dog.new(id: 1).hash"],
    );
}

#[test]
fn hash_without_equality() {
    check(
        "class A\n  def hash : Int\n    5\n  end\nend\nputs A.new.hash, A.new == A.new",
        "5\nfalse\n",
    );
}

#[test]
fn struct_with_an_array_and_its_own_hash() {
    check(
        "struct Card\n  id : Int\n  tags : Array(Int)\n  def hash : Int\n    id\n  end\nend
puts Card.new(id: 5, tags: [1]).hash
puts (Card.new(id: 5, tags: []), 1).hash == (Card.new(id: 5, tags: [2]), 1).hash",
        "5\ntrue\n",
    );
}

#[test]
fn hash_works_with_a_copy_of_a_struct() {
    check_panic(
        "struct A\n  x : Int\n  def hash : Int\n    x += 1\n    x\n  end\nend\nA.new(x: 1).hash",
        "x += 1",
        "ReadOnlyError: field `x` of struct `A` cannot be changed: `hash` works with a copy",
    );
}

#[test]
fn own_hash_returns_not_an_int() {
    let class =
        "class A\n  def hash : Int\n    \"a\"\n  end\n  def bare : Int\n    hash\n  end\nend\n";
    let message = "TypeError: `hash` of class `A` returned `String`, expected `Int`";
    for (code, place) in [
        ("A.new.hash", "A.new.hash"),
        ("(A.new, 1).hash", "(A.new, 1).hash"),
        ("A.new.bare", "hash"),
    ] {
        check_panic(&format!("{class}{code}"), place, message);
    }
}

#[test]
fn field_with_the_name_hash() {
    let page = "class Page
  hash : String
  def text : String
    \"#{hash} #{self.hash}\"
  end
end
page = Page.new(hash: \"abc\")
";
    check(
        &format!("{page}puts page.hash, page.text, (page, 1).hash == (page, 1).hash"),
        "abc\nabc abc\ntrue\n",
    );
}

#[test]
fn field_with_the_name_hash_where_only_the_parent_is_known() {
    let source = "class A
  name : String
end
class B < A
  hash : String = \"h\"
end
class C < A
  private hash : Int = 7
end
def of(a : A) : Int
  a.hash
end
def any(a : T) : Int forall T
  a.hash
end
def maybe(a : A?) : Int?
  a?.hash
end
def text(a : A) : String
  a.hash.to_s
end
b = B.new(name: \"x\")
c = C.new(name: \"x\")
puts b.hash, of(b) == any(b), maybe(b) == of(b), text(b) == of(b).to_s
both : Array(A) = [b, c]
puts both.map(&:hash) == [of(b), of(c)], of(c) == 7
puts Set[b].include?(b), {b => 1}[b]
";
    check(source, "h\ntrue\ntrue\ntrue\ntrue\nfalse\ntrue\n1\n");
}

#[test]
fn field_with_the_name_hash_where_only_the_mixin_is_known() {
    let source = "mixin Tagged
  def tag : Int
    self.hash
  end
end
struct Page
  include Tagged
  hash : String
end
def of(a : Tagged) : Int
  a.hash
end
error Bad
  hash : String
end
def code(e : Error) : Int
  e.hash
end
page = Page.new(hash: \"abc\")
bad = Bad.new(message: \"m\", hash: \"q\")
puts page.hash, page.tag == of(page), bad.hash, code(bad) == code(bad)
";
    check(source, "abc\ntrue\nq\ntrue\n");
}

#[test]
fn hash_calls_itself() {
    for body in ["self.hash", "(self, 1).hash"] {
        let source = format!("class A\n  def hash : Int\n    {body}\n  end\nend\nA.new.hash");
        let (_, message) = execute(&source).1.unwrap();
        assert_eq!(message, "RecursionError: recursion is too deep");
    }
}

#[test]
fn deep_values() {
    check_panic(
        "enum E\n  of(e : E?)\nend\ne = E.of(nil)\ni = 0\nwhile i < 1000\n  e = E.of(e)\n  i += 1\nend
e.hash",
        "e.hash",
        "RecursionError: variants nested too deep",
    );
}

#[test]
fn field_with_the_name_hash_of_an_heir_is_not_the_hash() {
    let source = "class A
end
class B < A
  hash : String = \"h\"
end
a : A = B.new
n : Int = a.hash
puts n + 1 == a.hash + 1, a.hash.to_s == \"#{a.hash}\"
";
    check(source, "true\ntrue\n");
}

#[test]
fn field_with_the_name_hash_in_a_caught_error() {
    let source = "error Base
  code : Int = 1
end
error Sub < Base
  hash : String = \"h\"
end
begin
  raise Sub.new(message: \"m\")
rescue e : Base
  n : Int = e.hash
  puts n == e.hash
end
begin
  raise Sub.new(message: \"m\")
rescue e : Sub
  puts e.hash
end
";
    check(source, "true\nh\n");
}

#[test]
fn field_with_the_name_hash_in_keys_and_arrays() {
    let source = "class A
end
class B < A
  hash : String = \"h\"
end
struct P
  hash : String
end
b = B.new
a : A = b
by_a : Hash(A, Int) = {a => 5}
puts by_a[a], by_a[b], by_a.key?(B.new)
by_p = {P.new(hash: \"x\") => 7}
puts by_p[P.new(hash: \"x\")], by_p.key?(P.new(hash: \"y\"))
list : Array(A) = [a, b]
puts list == [b, b], list == [b, B.new], [P.new(hash: \"x\")] == [P.new(hash: \"x\")]
puts [P.new(hash: \"x\")] == [P.new(hash: \"z\")], (a, 1).hash == (b, 1).hash
";
    check(
        source,
        "5\n5\nfalse\n7\nfalse\ntrue\nfalse\ntrue\nfalse\ntrue\n",
    );
}
