//! `def self.` in a class and a struct.

mod common;

use common::{check, check_panic};

const USER: &str = "class User
  name : String
  private token : String = \"t\"
  def self.guest : User
    create(\"Guest\")
  end
  private def self.create(name : String) : User
    new(name: name)
  end
  def self.same?(a : User, b : User) : Bool
    a.token == b.token
  end
  def self.label(n : Int) : String
    \"u#{n}\"
  end
  def other : User
    User.create(\"Other\")
  end
  def again : User
    User.guest
  end
end
";

#[track_caller]
fn user(code: &str, expected: &str) {
    check(&format!("{USER}{code}"), expected);
}

// Calls

#[test]
fn creates_an_object() {
    user("puts User.guest.name", "Guest\n");
    check(
        "struct Point\n  x : Int\n  y : Int\n  def self.zero : Point\n    new(x: 0, y: 0)\n  end\nend\nputs Point.zero",
        "Point(x: 0, y: 0)\n",
    );
}

#[test]
fn call_above_the_class() {
    check(
        &format!("puts User.guest\n{USER}"),
        "User(name: \"Guest\")\n",
    );
}

#[test]
fn block_and_integer_for_float() {
    check(
        "class Calc
  def self.scale(x : Float, &block : Float -> Float) : Float
    try block.call(x)
  end
end
puts Calc.scale(3) { |n| n / 2 }",
        "1.5\n",
    );
}

#[test]
fn default_of_a_parameter() {
    check(
        "class A
  def self.base : Int
    2
  end
  def self.f(a : Int, b : Int = a + base) : Int
    b
  end
end
puts A.f(1), A.f(1, b: 7)",
        "3\n7\n",
    );
}

#[test]
fn call_on_an_object() {
    check_panic(
        &format!("{USER}user = User.guest\nuser.guest"),
        "user.guest",
        "NoMethodError: `User` has no method `guest`, it is a method of the class itself: `User.guest`",
    );
    // A `private` one still cannot be called from outside.
    check_panic(
        &format!("{USER}User.guest.create"),
        "User.guest.create",
        "NoMethodError: `User` has no method `create`",
    );
}

#[test]
fn one_name_for_the_class_and_the_object() {
    check(
        "class User
  def title : String
    \"object\"
  end
  def self.title : String
    \"class\"
  end
  def self.own : String
    title
  end
  def mine : String
    title
  end
end
puts User.new.title, User.title, User.own, User.new.mine",
        "object\nclass\nclass\nobject\n",
    );
}

// Names inside

#[test]
fn parameter_with_the_name_of_a_field() {
    check(
        "class Item
  name : String
  price : Int
  def self.free(name : String) : Item
    new(name: name, price: 0)
  end
end
puts Item.free(\"Bag\")",
        "Item(name: \"Bag\", price: 0)\n",
    );
}

#[test]
fn private_field_of_an_object() {
    user("puts User.same?(User.guest, User.guest)", "true\n");
}

#[test]
fn lambda_and_block_inside() {
    check(
        "class A
  x : Int
  def self.all : Array(A)
    [1, 2].map { |n| new(x: n) }
  end
  def self.later : (() -> A)
    n = 5
    ->() { new(x: n) }
  end
end
puts A.all, A.later.call",
        "[A(x: 1), A(x: 2)]\nA(x: 5)\n",
    );
}

#[test]
fn from_a_method_of_the_object() {
    user(
        "puts User.guest.again, User.guest.other",
        "User(name: \"Guest\")\nUser(name: \"Other\")\n",
    );
}

#[test]
fn from_a_default_of_a_field() {
    check(
        "class A\n  code : Int = A.next_code\n  def self.next_code : Int\n    7\n  end\nend\nputs A.new.code",
        "7\n",
    );
}

// Subclass

#[test]
fn method_of_the_parent() {
    user(
        "class Admin < User\n  def self.root : User\n    guest\n  end\nend\nputs Admin.guest, Admin.root",
        "User(name: \"Guest\")\nUser(name: \"Guest\")\n",
    );
}

#[test]
fn own_method_instead_of_the_parent() {
    check(
        "class User
  def self.title : String
    \"user\"
  end
  def self.guest : String
    title
  end
end
class Admin < User
  def self.title : String
    \"admin\"
  end
end
puts User.title, Admin.title, Admin.guest",
        "user\nadmin\nuser\n",
    );
}

// `super`

#[test]
fn super_in_def_self() {
    let admin = |body: &str| {
        format!(
            "class Admin < User\n  def self.label(n : Int) : String\n    {body}\n  end\nend\nputs Admin.label(5)"
        )
    };
    user(&admin("\"[#{super}]\""), "[u5]\n");
    user(&admin("\"[#{super(n + 1)}]\""), "[u6]\n");
    user(&admin("f = ->() { super }\n    f.call"), "u5\n");
    user(&admin("[1].map { |_| super }[0]"), "u5\n");
}

#[test]
fn super_passes_the_block() {
    check(
        "class A
  def self.f(n : Int, &block : Int -> Int) : Int
    try block.call(n)
  end
end
class B < A
  def self.f(n : Int, &block : Int -> Int) : Int
    super + 1
  end
end
class C < B
end
puts C.f(5) { |n| n * 2 }",
        "11\n",
    );
}
