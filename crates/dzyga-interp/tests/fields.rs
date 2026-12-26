mod common;

use common::{check, check_panic};

// Access from outside

const USER: &str = "class User
  name : String = \"Anya\"
  writable theme : String = \"light\"
  private token : String = \"secret\"
  items : Array(Int) = []
  def same_token?(other : User) : Bool
    token == other.token
  end
  def copy(other : User)
    other.name = name
    other.token = \"new\"
  end
end
user = User.new
";

#[test]
fn fields_from_outside() {
    for (code, expected) in [
        ("puts user.name", "Anya"),
        ("user.theme = \"dark\"\nputs user.theme", "dark"),
        ("puts user.same_token?(User.new)", "true"),
        ("user.items << 1\nputs user.items", "[1]"),
        (
            "other = User.new(name: \"Olya\")\nuser.copy(other)\nputs other.name, user.same_token?(other)",
            "Anya\nfalse",
        ),
    ] {
        check(&format!("{USER}{code}"), &format!("{expected}\n"));
    }
}

#[test]
fn closed_fields() {
    let cases = [
        (
            "user.name = \"Olya\"",
            "user.name",
            "NoMethodError: field `name` of class `User` cannot be changed from outside: it is not `writable`",
        ),
        (
            "puts user.token",
            "user.token",
            "NoMethodError: `token` is a `private` field of class `User`, it is not visible from outside",
        ),
        (
            "user.token = \"x\"",
            "user.token",
            "NoMethodError: `token` is a `private` field of class `User`, it is not visible from outside",
        ),
        (
            "user.age = 5",
            "user.age",
            "NoMethodError: `User` has no field or setter `age`",
        ),
        (
            "x = 1\nx.name = 2",
            "x.name",
            "NoMethodError: `Int` has no field `name`",
        ),
        (
            "user.name(\"x\")",
            "user.name(\"x\")",
            "CallError: `name` is a field of class `User`, it takes no arguments and no block",
        ),
    ];
    for (code, place, message) in cases {
        check_panic(&format!("{USER}{code}"), place, message);
    }
}

// The name of a field in a method

/// Runs the code in a method, then prints `count`.
#[track_caller]
fn check_count(body: &str, expected: &str) {
    let source = format!(
        "class A
  def f
    {body}
  end
  count : Int = 20
end
a = A.new\na.f\nputs a.count"
    );
    check(&source, &format!("{expected}\n"));
}

#[test]
fn bare_name_is_the_field() {
    check_count("count = 5\ncount += 1", "6");
    check_count("count = 0 if count > 10", "0");
    check_count("count = 0 if count > 100", "20");
    check_count("[1, 2].each { |n| count += n }", "23");
    check_count("g = ->() { count = 7 }\ng.call", "7");
    check_count("while count > 3\n  count -= 1\nend", "3");
    check_count("puts count - 1", "19\n20");
}

#[test]
fn bare_name_skips_the_getter() {
    check(
        "class User
  email : String
  def email : String
    email.downcase
  end
  def raw : String
    email
  end
  def through : String
    self.email
  end
end
user = User.new(email: \"A@B\")
puts user.email, user.raw, user.through",
        "a@b\nA@B\na@b\n",
    );
}

#[test]
fn parameter_with_a_field_name() {
    check(
        "class User
  name : String
  def rename(name : String)
    self.name = name
  end
end
user = User.new(name: \"Anya\")
user.rename(\"Olya\")
puts user.name",
        "Olya\n",
    );
}

// Getter

#[test]
fn getter_decides_who_can_read() {
    check(
        "class User\n  private token : String = \"x\"\n  def token : String\n    \"***\"\n  end\nend
puts User.new.token",
        "***\n",
    );
    check_panic(
        "class User\n  name : String = \"x\"\n  private def name : String\n    \"y\"\n  end\nend
puts User.new.name",
        "User.new.name",
        "NoMethodError: `name` is a `private` method of class `User`, it cannot be called from outside",
    );
}

// Setter

#[test]
fn setters() {
    let user = "class User
  email : String = \"\"
  private password : String = \"\"
  def email=(value : String)
    email = value.strip
  end
  def password=(value : String)
    password = value
  end
  def password?(value : String) : Bool
    password == value
  end
end
user = User.new
";
    check(
        &format!("{user}user.email = \" a \"\nputs \"[#{{user.email}}]\""),
        "[a]\n",
    );
    check(
        &format!("{user}user.password = \"x\"\nputs user.password?(\"x\")"),
        "true\n",
    );
    check_panic(
        &format!("{user}user.password = \"x\"\nputs user.password"),
        "user.password",
        "NoMethodError: `password` is a `private` field of class `User`, it is not visible from outside",
    );
    check_panic(
        "class User\n  email : String = \"\"\n  private def email=(value : String)\n    email = value\n  end\nend
User.new.email = \"a\"",
        "User.new.email",
        "NoMethodError: `email=` is a `private` method of class `User`, it cannot be called from outside",
    );
}

#[test]
fn value_of_an_assignment_is_the_right_side() {
    check(
        "class A
  x : Int = 0
  def x=(value : Int)
    x = value * 10
  end
  def f : Int
    self.x = 5
  end
end
a = A.new
puts a.f, a.x
def g(a : A) : Int
  a.x = 7
end
puts g(a), a.x",
        "5\n50\n7\n70\n",
    );
}

#[test]
fn compound_assignment_calls_everything_once() {
    let class = "class A
  count : Int = 0
  def count : Int
    puts \"getter\"
    count
  end
  def count=(value : Int)
    puts \"setter\"
    count = value
  end
  def own
    self.count += 1
  end
end
A.new
";
    check(
        &format!(
            "{class}a = A.new
def find(a : A) : A
  puts \"find\"
  a
end
puts \"start\"
find(a).count += 1
a.own
puts a.count"
        ),
        "setter\nsetter\nstart\nfind\ngetter\nsetter\ngetter\nsetter\ngetter\n2\n",
    );
}

// The setter during creation

#[test]
fn new_uses_setters() {
    let class = |default: &str| {
        format!(
            "class User
  name : String = \"\"
  email : String{default}
  def email=(value : String)
    email = value.strip
  end
end
"
        )
    };
    check(
        &format!("{}puts User.new(name: \"Anya\", email: \" a \")", class("")),
        "User(name: \"Anya\", email: \"a\")\n",
    );
    check(
        &format!("{}puts User.new", class(" = \" a \"")),
        "User(name: \"\", email: \"a\")\n",
    );
}

#[test]
fn field_without_a_value_yet() {
    let class = |body: &str| {
        format!(
            "class User
  email : String
  name : String
  def email=(value : String)
    {body}
    email = value
  end
end
User.new(email: \"a\", name: \"Anya\")"
        )
    };
    let message = "NoValueError: field `name` of class `User` has no value yet";
    check_panic(&class("puts name"), "name", message);
    check_panic(&class("puts self.name"), "self.name", message);
    let email = "NoValueError: field `email` of class `User` has no value yet";
    check_panic(&class("puts self"), "puts self", email);
}

#[test]
fn setter_did_not_write_the_field() {
    check_panic(
        "class User\n  email : String\n  def email=(value : String)\n  end\nend\nUser.new(email: \"a\")",
        "User.new(email: \"a\")",
        "NoValueError: field `email` has no value after `User.new`: the setter did not write it",
    );
}

// The written type of a field

#[test]
fn float_fields() {
    let car = "class Car
  writable speed : Float = 2
  limits : Array(Float) = [1, 2]
  def slow
    speed = 1
  end
  def own
    self.speed = 7
  end
  private def hidden=(value : Float)
    speed = value
  end
  def hide(other : Car)
    other.hidden = 9
  end
end
car = Car.new
";
    for (code, expected) in [
        ("puts Car.new.speed, Car.new(speed: 3).speed", "2.0\n3.0"),
        ("car.speed = 5\nputs car.speed", "5.0"),
        ("car.speed = -5\nputs car.speed", "-5.0"),
        ("n = 5\ncar.speed = n\nputs car.speed", "5"),
        ("car.slow\nputs car.speed", "1.0"),
        ("car.own\nputs car.speed", "7.0"),
        ("car.hide(car)\nputs car.speed", "9.0"),
        (
            "puts car.limits, Car.new(limits: [3]).limits",
            "[1.0, 2.0]\n[3.0]",
        ),
    ] {
        check(&format!("{car}{code}"), &format!("{expected}\n"));
    }
}

#[test]
fn lambda_in_a_field() {
    check(
        "class Button
  on_change : Int -> nil
  def press
    on_change.call(5)
    [6].each(&on_change)
  end
end
Button.new(on_change: ->(n : Int) { puts n }).press",
        "5\n6\n",
    );
}
