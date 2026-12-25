//! The `nil` spec: `?.`, `??` and `??=`. Comments give the names of the scenarios.

mod common;

use dzyga_ir::lower;
use dzyga_syntax::parse;

use common::{check, check_dynamic, check_dynamic_panic, check_panic, execute};

const USER: &str = "class User
  name : String = \"\"
  city : String? = nil
  def rename(to : String) : String
    to
  end
end
def load : String
  puts \"load\"
  \"x\"
end
def nobody : User?
  nil
end
def find(id : Int) : User?
  puts \"find\"
  return User.new(city: \"Kyiv\") if id == 1
  nil
end
";

fn user(code: &str) -> String {
    format!("{USER}{code}")
}

const POINT: &str = "struct Point
  x : Int
  y : Int = 0
  def move(by : Int)
    x += by
  end
  def <<(by : Int)
    x += by
  end
end
";

fn point(code: &str) -> String {
    format!("{POINT}{code}")
}

const STATUS: &str = "enum Status\n  ok\n  bad\nend\n";

fn status(code: &str) -> String {
    format!("{STATUS}{code}")
}

// Safe call

#[test]
fn safe_call() {
    // A field.
    check(
        &user("a = User.new(city: \"Kyiv\")\nb = nobody\nputs [a?.city, b?.city]"),
        "[\"Kyiv\", nil]\n",
    );
    // Arguments.
    check(&user("x = nobody\nputs [x?.rename(load)]"), "[nil]\n");
    check(
        &user("x = User.new\nputs [x?.rename(load)]"),
        "load\n[\"x\"]\n",
    );
    // A block.
    check(
        "items : Array(Int)? = nil\nputs [items?.map { |n| puts n * 2 }]\nitems = [1, 2]\nputs items?.map { |n| n * 2 }",
        "[nil]\n[2, 4]\n",
    );
    // A call on the left.
    check(&user("puts find(1)?.city"), "find\nKyiv\n");
    // `false`.
    check("x : Bool? = false\nputs [x?.to_s]", "[\"false\"]\n");
    // No method.
    check_panic(
        "x = 5\nx?.run",
        "x?.run",
        "NoMethodError: `Int` has no method `run`",
    );
}

// A lambda.
#[test]
fn safe_call_of_a_lambda() {
    check(
        "def apply(change : (Float -> Float)?) : Float?
  change?.call(3)
end
puts [apply(->(x) { x / 2 }), apply(nil)]",
        "[1.5, nil]\n",
    );
}

// A method changes a struct.
#[test]
fn safe_call_changes_a_struct_in_place() {
    check(
        &point("p : Point? = Point.new(x: 1)\np?.move(3)\nputs p"),
        "Point(x: 4, y: 0)\n",
    );
    // A field in the middle of a chain and on the left of `<<` also stays in place.
    check(
        &point(
            "class User
  writable at : Point
end
user : User? = User.new(at: Point.new(x: 1))
user?.at.move(3)
user?.at << 5
(user?.at).move(10)
puts user?.at.x",
        ),
        "19\n",
    );
}

#[test]
fn safe_call_of_self() {
    check(
        "class A\n  speed : Float? = nil\n  def show\n    puts [self?.speed, self?.speed ?? 2]\n  end\nend\nA.new.show",
        "[nil, 2.0]\n",
    );
}

// A chain after `nil`

#[test]
fn chain_after_nil() {
    let order = "class Order\n  items : Array(Int) = [7]\nend\n";
    // Another dot.
    check(&user("a = nobody\nputs [a?.b.c(load)]"), "[nil]\n");
    // An index.
    check(
        &format!(
            "{order}order : Order? = nil\nputs [order?.items[0]]\norder = Order.new\nputs order?.items[0]"
        ),
        "[nil]\n7\n",
    );
    // `nil` in the middle.
    check_panic(
        &user("user = User.new\nuser?.city.size"),
        "user?.city.size",
        "NoMethodError: `nil` has no method `size`",
    );
    // Two `?.`.
    check(&user("user = User.new\nputs [user?.city?.size]"), "[nil]\n");
    // Parentheses end the chain.
    check_panic(
        "a = nil\n(a?.b).c",
        "(a?.b).c",
        "NoMethodError: `nil` has no method `c`",
    );
    // An operator ends the chain.
    let (_, panic) = execute("a = nil\na?.count + 1");
    let (place, message) = panic.unwrap();
    assert_eq!(place, "a?.count + 1");
    assert!(
        message.contains("`+`") && message.contains("nil"),
        "{message}"
    );
    // Appending to an array.
    let (_, panic) = execute("a = nil\na?.items << 1");
    let (place, message) = panic.unwrap();
    assert_eq!(place, "a?.items << 1");
    assert!(
        message.contains("`<<`") && message.contains("nil"),
        "{message}"
    );
}

#[test]
fn chain_inside_an_argument_of_another_chain() {
    let source = |a: &str, b: &str| {
        user(&format!(
            "a : User? = {a}\nb : User? = {b}\nputs [a?.rename(b?.city ?? \"no\").size]\nputs [a?.rename(\"#{{b?.city}}!\").size]"
        ))
    };
    let someone = "User.new(city: \"Kyiv\")";
    check(&source(someone, someone), "[4]\n[5]\n");
    // `nil` inside ends only the inner chain.
    check(&source(someone, "nil"), "[2]\n[1]\n");
    check(&source("nil", someone), "[nil]\n[nil]\n");
}

#[test]
fn chain_inside_a_block_and_a_loop() {
    check(
        &user(
            "for id in 1..2
  puts [find(id)?.city.size]
end
users : Array(User?) = [nil, User.new(city: \"Lviv\")]
puts users.map { |u| u?.city?.size }",
        ),
        "find\n[4]\nfind\n[nil]\n[nil, 4]\n",
    );
}

// A value instead of `nil`

#[test]
fn coalesce() {
    // `nil` and a value.
    check(
        "items : Array(Int) = []\nputs items.first ?? 0, [3].first ?? 0",
        "0\n3\n",
    );
    // `false`.
    check("x : Bool? = false\nputs x ?? true", "false\n");
    check("x : String? = \"\"\nputs [x ?? \"a\"]", "[\"\"]\n");
    // The right side is not needed.
    check(&user("u = find(1) ?? load\nputs u.city"), "find\nKyiv\n");
    // Several in a row.
    check("a = nil\nb = nil\nputs a ?? b ?? 5", "5\n");
    // After a chain.
    check(
        &user("puts find(3)?.city ?? \"not set\""),
        "find\nnot set\n",
    );
    // `panic` on the right.
    check_panic(
        "x = nil\nputs x ?? panic(\"empty\")",
        "panic(\"empty\")",
        "PanicError: empty",
    );
    // A struct.
    check(
        &point(
            "p : Point? = Point.new(x: 1)\nq = p ?? Point.new(x: 0, y: 0)\nq.x = 5\nputs p?.x, q.x",
        ),
        "1\n5\n",
    );
}

#[test]
fn coalesce_does_not_call_own_equality() {
    let source = "class A
  n : Int? = nil
  writable a : A? = nil
  def ==(other : A) : Bool
    puts \"==\"
    true
  end
  def hash : Int
    1
  end
end
a : A? = A.new
puts (a ?? A.new(n: 5)).n ?? 1
puts a?.n ?? 2
a ??= A.new(n: 5)
puts a.n ?? 3";
    check(source, "1\n2\n3\n");
}

// A number and a symbol next to `??`

#[test]
fn literals_near_coalesce() {
    // The type of the place.
    check_dynamic("n = \"abc\".to_i\nx : Float = n ?? 2\nputs x", "2.0\n");
    check("x : Float = 5 ?? 2\nputs x", "5.0\n");
    // The type on the left.
    check(
        &status(
            "price : Float? = nil\nstatus : Status? = nil\nputs price ?? 2\nputs [status ?? :ok]",
        ),
        "2.0\n[ok]\n",
    );
    // A function on the left.
    check(
        "def rate(n : Int) : Float?\n  nil\nend\nputs (rate(1) ?? 3) / 2",
        "1.5\n",
    );
    // Several in a row.
    check(
        "price : Float? = nil\nold : Float? = nil\nputs price ?? old ?? 2",
        "2.0\n",
    );
    // After a dot.
    let source = "class Car\n  speed : Float? = nil\nend\ncar = Car.new\nputs car.speed ?? 2";
    check(source, "2.0\n");
    check_dynamic(source, "2\n");
}

#[test]
fn place_is_more_important_than_the_left_side() {
    // In an ordinary file `Float` and `Status` do not fit together at all.
    check_dynamic(
        &status("n : Float? = nil\ns : Status = n ?? :ok\nputs [s]"),
        "[ok]\n",
    );
}

#[test]
fn literal_takes_the_type_of_the_left_side() {
    // A parameter.
    check(
        "def f(n : Float?) : String\n  \"#{n ?? 2}\"\nend\nputs f(nil)",
        "2.0\n",
    );
    check(
        "class Car
  speed : Float? = nil
  def limit : Float?
    nil
  end
  def top(n : Int) : Float?
    nil
  end
  def self.usual : Float?
    nil
  end
  def self.own : String
    \"#{usual ?? 1}\"
  end
  def show
    puts [speed ?? 1, self.speed ?? 2, limit ?? 3, self.limit ?? 4, top(1) ?? 5]
  end
end
module Shop
  def rate : Float?
    nil
  end
end
def rate : Float?
  nil
end
Car.new.show
puts Car.usual ?? 6, Car.own, Shop.rate ?? 7, rate ?? 8",
        "[1.0, 2.0, 3.0, 4.0, 5.0]\n6.0\n1.0\n7.0\n8.0\n",
    );
}

// Assignment instead of `nil`

#[test]
fn assign_to_a_variable() {
    // Twice.
    check(
        "port : Int? = nil\nport ??= 8080\nport ??= 3000\nputs port",
        "8080\n",
    );
    // The right side is not needed.
    check(&user("port = 1\nport ??= load\nputs port"), "1\n");
    // `false`.
    check(
        "ready : Bool? = false\nready ??= true\nputs ready",
        "false\n",
    );
    // A variable outside a block and a lambda.
    check(
        "found : Int? = nil\n[1].each { |n| found ??= 5 }\nputs found",
        "5\n",
    );
    check(
        "found : Int? = nil\nf = ->() { found ??= 5 }\nputs f.call\nputs found",
        "5\n5\n",
    );
}

// Remember the result.
#[test]
fn assign_remembers_the_result() {
    check(
        "class A
  cache : Int? = nil
  def count_all : Int
    puts \"counting\"
    42
  end
  def total : Int
    cache ??= count_all
  end
end
a = A.new
puts a.total, a.total",
        "counting\n42\n42\n",
    );
}

// `??=` at the end of a function (the `execution` spec).
#[test]
fn assign_at_the_end_of_a_function() {
    let source = |old: &str| format!("def f : Int\n  x : Int? = {old}\n  x ??= 7\nend\nputs f");
    check(&source("5"), "5\n");
    check(&source("nil"), "7\n");
}

#[test]
fn assigned_struct_is_a_copy() {
    check(
        &point(
            "def f(p : Point?) : Point
  q = p
  q ??= Point.new(x: 1)
end
a = Point.new(x: 9)
b = f(a)
b.x = 5
puts a.x, f(nil).x",
        ),
        "9\n1\n",
    );
}

// `??=` on a field

/// The getter and the setter of `city` say that they were called.
const TOWN: &str = "class User
  city : String? = nil
  def city : String?
    puts \"get\"
    city
  end
  def city=(value : String?)
    puts \"set\"
    city = value
  end
end
def find(user : User) : User
  puts \"find\"
  user
end
";

#[test]
fn assign_to_a_field() {
    // The getter and the setter.
    check(
        &format!("{TOWN}u = User.new(city: nil)\nfind(u).city ??= \"Kyiv\"\nputs u.city"),
        "set\nfind\nget\nset\nget\nKyiv\n",
    );
    // There is already a value.
    check(
        &format!("{TOWN}u = User.new(city: \"Lviv\")\nu.city ??= \"Kyiv\"\nputs u.city"),
        "set\nget\nget\nLviv\n",
    );
    // A closed field.
    check_panic(
        &user("user = User.new\nuser.city ??= \"Kyiv\""),
        "user.city",
        "NoMethodError: field `city` of class `User` cannot be changed from outside: it is not `writable`",
    );
    // A closed field with a value.
    check(
        &user("user = User.new(city: \"Lviv\")\nuser.city ??= load\nputs user.city"),
        "Lviv\n",
    );
    // Through `self`.
    check(
        &user(
            "class Admin < User\n  def fix\n    self.city ??= \"Kyiv\"\n    self.city ??= \"Lviv\"\n  end\nend\na = Admin.new\na.fix\nputs a.city",
        ),
        "Kyiv\n",
    );
}

#[test]
fn assign_to_self_calls_the_setter_of_the_heir() {
    check(
        "class A
  writable n : Int? = nil
  def fix : Int
    self.n ??= 5
  end
end
class B < A
  def n=(value : Int?)
    puts \"set\"
    super
  end
end
b = B.new(n: nil)
puts b.fix, b.fix",
        "set\nset\n5\n5\n",
    );
}

// The value of `??=` on a field with a setter (the `fields` spec)

#[test]
fn value_of_assign_to_a_field_with_a_setter() {
    let source = |email: &str, new: &str| {
        format!(
            "class User
  email : String? = nil
  def email=(value : String?)
    puts \"set\"
    email = value?.strip
  end
end
def f(user : User) : String
  user.email ??= {new}
end
user = User.new(email: {email})
puts [f(user), user.email]"
        )
    };
    // There was no write. The first `set` is `new`.
    check(&source("\"a\"", "\"b\""), "set\n[\"a\", \"a\"]\n");
    // There was a write.
    check(&source("nil", "\" b \""), "set\nset\n[\" b \", \"b\"]\n");
}

// `??=` on an element

const GRID: &str = "class Grid
  cell : Int?
  def [](row : Int, column : Int) : Int?
    puts \"[]\"
    cell
  end
  def []=(row : Int, column : Int, value : Int)
    puts \"[]=\"
    cell = value
  end
end
";

#[test]
fn assign_to_an_item() {
    // The element is `nil`.
    check(
        "items : Array(Int?) = [nil, 2]\nitems[0] ??= 5\nitems[1] ??= 7\nputs items",
        "[5, 2]\n",
    );
    // The index is computed once.
    check(
        "def next_index : Int\n  puts \"index\"\n  0\nend\nitems : Array(Int?) = [nil]\nitems[next_index()] ??= 1\nputs items",
        "index\n[1]\n",
    );
    // Past the end.
    let (_, panic) = execute("items = [1, 2]\nitems[2] ??= 1");
    let (place, message) = panic.unwrap();
    assert_eq!(place, "items[2]");
    let (_, read) = execute("items = [1, 2]\nitems[2]");
    assert_eq!(message, read.unwrap().1);
    assert_eq!(message.matches('2').count(), 2, "{message}");
    // Own `[]`.
    check(
        &format!("{GRID}grid = Grid.new(cell: 3)\ngrid[0, 1] ??= 5"),
        "[]\n",
    );
    check(
        &format!("{GRID}grid = Grid.new(cell: nil)\ngrid[0, 1] ??= 5\nputs grid[0, 1]"),
        "[]\n[]=\n[]\n5\n",
    );
}

// `??=` without a write (the `operators` spec).
#[test]
fn value_of_assign_to_an_item() {
    check(
        &format!(
            "{GRID}def f(grid : Grid) : Int\n  grid[0, 1] ??= 7\nend\nputs f(Grid.new(cell: 5))\nputs f(Grid.new(cell: nil))"
        ),
        "[]\n5\n[]\n[]=\n7\n",
    );
}

// A number and a symbol in `??=`

#[test]
fn literals_in_assign() {
    // A variable.
    check(
        &status(
            "speed : Float? = nil\nstatus : Status? = nil\nspeed ??= 2\nstatus ??= :ok\nputs speed\nputs [status]",
        ),
        "2.0\n[ok]\n",
    );
    // Through a dot.
    let car = "class Car\n  writable speed : Float? = nil\n  def fix\n    speed ??= 6\n  end\n  def fix_self\n    self.speed ??= 7\n  end\nend\ncar = Car.new\n";
    check(&format!("{car}car.speed ??= 5\nputs car.speed"), "5.0\n");
    check(&format!("{car}car.fix\nputs car.speed"), "6.0\n");
    check(&format!("{car}car.fix_self\nputs car.speed"), "7.0\n");
    // An array element.
    let element = "prices : Array(Float?) = [nil]\nprices[0] ??= 2\nputs prices";
    check(element, "[2.0]\n");
    check_dynamic(element, "[2]\n");
    // A typo through a dot.
    check_panic(
        &status(
            "class Order\n  writable status : Status? = nil\nend\norder = Order.new\norder.status ??= :okk",
        ),
        "order.status",
        "TypeError: `enum Status` has no variant `okk`",
    );
}

#[test]
fn literal_for_a_setter_and_own_index() {
    check(
        &status(
            "class Order
  private saved : Status? = nil
  private sum : Float? = nil
  def status : Status?
    saved
  end
  def status=(value : Status)
    saved = value
  end
  def [](i : Int) : Float?
    sum
  end
  def []=(i : Int, value : Float)
    sum = value
  end
end
order = Order.new
order.status ??= :ok
order[0] ??= 3
puts order.status, order[0]",
        ),
        "ok\n3.0\n",
    );
}

// A dynamic file and an ordinary one

/// An ordinary file with the same code does not run.
#[test]
fn panics_of_a_dynamic_file() {
    let source = |code: &str| {
        format!(
            "class Box\n  city : String? = nil\n  items : Array(Int) = []\nend\na : Box? = nil\nb = Box.new\n{code}"
        )
    };
    check_dynamic_panic(&source("a.city"), "a.city", &["city", "nil"]);
    check_dynamic_panic(
        &source("(a?.city).size"),
        "(a?.city).size",
        &["size", "nil"],
    );
    check_dynamic_panic(&source("a?.items << 1"), "a?.items << 1", &["<<", "nil"]);
    check_dynamic_panic(&source("b.city ??= \"Kyiv\""), "b.city", &["city"]);
    check_dynamic_panic("puts [3].size!", "[3].size!", &["size"]);
}

#[test]
fn values_of_a_dynamic_file() {
    let source = "if 0\n  puts 1\nend\nputs 2 if \"\"";
    check_dynamic(source, "1\n2\n");
    let closed = "class User\n  city : String? = \"Lviv\"\nend\nuser = User.new\nuser.city ??= \"Kyiv\"\nputs user.city";
    check_dynamic(closed, "Lviv\n");
    for source in [source, closed] {
        let errors = lower(&parse(source).unwrap()).type_errors;
        assert!(!errors.is_empty(), "{source}");
    }
}

/// After a check or an assignment the variable works as an ordinary one, and nothing is dynamic.
#[test]
fn narrowed_values_run() {
    for (source, expected) in [
        ("x : Int? = nil\nx = 5\nputs x + 1", "6\n"),
        ("port : Int? = nil\nport ??= 8080\nputs port + 1", "8081\n"),
        ("count : Int? = 0\nif count\n  puts count + 1\nend", "1\n"),
    ] {
        assert_eq!(lower(&parse(source).unwrap()).type_errors, [], "{source}");
        check(source, expected);
    }
}
