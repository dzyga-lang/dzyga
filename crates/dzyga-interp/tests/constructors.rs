//! An own `new`: `def self.new` with `super` that creates the object.

mod common;

use common::{check, check_panic, execute};

/// Runs the lines and compares what they print.
#[track_caller]
fn prints(classes: &str, code: &str, expected: &str) {
    check(&format!("{classes}{code}"), expected);
}

/// The output of a program that ends with a `panic`: its place and words from its text.
#[track_caller]
fn stops(source: &str, out: &str, place: &str, words: &[&str]) {
    let (printed, stop) = execute(source);
    let (at, message) = stop.unwrap_or_else(|| panic!("no panic, it printed {printed:?}"));
    assert_eq!((printed.as_str(), at), (out, place), "{message}\n{source}");
    let has = |word: &&str| message.contains(word);
    assert!(words.iter().all(has), "{message}\n{source}");
}

const USER: &str = "class User
  name : String
  private hash : String
  def self.new(name : String, password : String) : User
    super(name: name, hash: \"#{name}:#{password.size}\")
  end
  def self.guest : User
    new(\"Guest\", password: \"\")
  end
  def check(value : String) : Bool
    hash == value
  end
end
";

#[test]
fn private_field_from_an_argument() {
    prints(
        USER,
        "puts User.new(name: \"Anya\", password: \"secret\").check(\"Anya:6\")",
        "true\n",
    );
}

#[test]
fn bare_new_in_the_class() {
    prints(USER, "puts User.guest.check(\"Guest:0\")", "true\n");
}

#[test]
fn class_without_fields() {
    check(
        "class User\n  def self.new : User\n    super()\n  end\nend\nputs User.new",
        "User()\n",
    );
}

#[test]
fn arguments_like_in_any_class_method() {
    let user = "class User
  name : String
  age : Int
  def self.new(name : String, age : Int = name.size) : User
    super(name: name, age: age)
  end
end
";
    prints(
        user,
        "puts User.new(\"Anya\")\nputs User.new(\"Anya\", age: 5)\nputs User.new(age: 1, name: \"B\")
puts User.new(*[\"Cat\"])",
        "User(name: \"Anya\", age: 4)\nUser(name: \"Anya\", age: 5)\nUser(name: \"B\", age: 1)\n\
         User(name: \"Cat\", age: 3)\n",
    );
}

#[test]
fn field_with_a_setter_and_a_default_value() {
    let user = "class User
  email : String
  count : Int = 0
  def email=(value : String)
    email = value.strip
  end
  def self.new(email : String) : User
    super(email: email)
  end
end
";
    prints(
        user,
        "user = User.new(\" a \")\nputs \"#{user.email}|#{user.count}\"",
        "a|0\n",
    );
}

#[test]
fn setter_that_writes_nothing() {
    let source = "class User
  email : String
  def email=(value : String)
    puts value
  end
  def self.new(email : String) : User
    super(email: email)
  end
end
User.new(\"a\")";
    stops(source, "a\n", "super(email: email)", &["email"]);
}

#[test]
fn work_with_the_ready_object() {
    let source = "class User
  name : String
  def greet
    puts name
  end
  def self.new(name : String) : User
    user = super(name: name)
    user.greet
    user
  end
end
puts User.new(\"Anya\")";
    check(source, "Anya\nUser(name: \"Anya\")\n");
}

const DOWN: &str = "error Down
end
def fetch(id : Int) : String raises Down
  raise Down.new if id == 1
  \"user #{id}\"
end
class User
  name : String
  def self.new(id : Int) : User raises Down
    loaded = fetch(id)
    puts \"super\"
    super(name: loaded)
  end
end
";

#[test]
fn error_before_super() {
    let code =
        "begin\n  puts User.new(2)\n  puts User.new(1)\nrescue e : Down\n  puts \"down\"\nend";
    prints(DOWN, code, "super\nUser(name: \"user 2\")\ndown\n");
}

// Subclasses

const ADMIN: &str = "class User
  name : String
  def self.new(first : String, last : String) : User
    super(name: \"#{first} #{last}\")
  end
end
class Admin < User
  level : Int
end
class Owner < Admin
  share : Int
end
";

#[test]
fn parameters_of_the_parent_and_own_fields() {
    prints(
        ADMIN,
        "puts Admin.new(\"Anya\", \"Koval\", level: 5)
puts Owner.new(\"Anya\", \"Koval\", level: 5, share: 10)
puts Admin.new(level: 1, last: \"B\", first: \"A\")
puts Admin.new(*[\"A\", \"B\"], level: 2)
puts User.new(\"Anya\", \"Koval\")",
        "Admin(name: \"Anya Koval\", level: 5)
Owner(name: \"Anya Koval\", level: 5, share: 10)
Admin(name: \"A B\", level: 1)
Admin(name: \"A B\", level: 2)
User(name: \"Anya Koval\")\n",
    );
}

#[test]
fn arguments_are_computed_as_written() {
    prints(
        ADMIN,
        "def say(text : String) : String
  puts text
  text
end
puts Owner.new(share: say(\"1\").size, first: say(\"2\"), level: say(\"3\").size, last: say(\"4\"))",
        "1\n2\n3\n4\nOwner(name: \"2 4\", level: 1, share: 1)\n",
    );
}

#[test]
fn class_method_of_the_parent() {
    let source = "class User
  name : String
  def self.new(name : String) : User
    super(name: name)
  end
  def self.guest : User
    new(\"Guest\")
  end
end
class Admin < User
end
admin : Admin = Admin.new(\"Anya\")
puts admin
puts Admin.guest";
    check(source, "Admin(name: \"Anya\")\nUser(name: \"Guest\")\n");
}

#[test]
fn field_with_a_default_value() {
    let source = "class Animal
  name : String
  def self.new(nick : String) : Animal
    super(name: nick)
  end
end
class Dog < Animal
  tricks : Int = 0
end
puts Dog.new(\"Rex\", tricks: 3)
puts Dog.new(\"Rex\")";
    check(
        source,
        "Dog(name: \"Rex\", tricks: 3)\nDog(name: \"Rex\", tricks: 0)\n",
    );
}

#[test]
fn fields_of_a_subclass_are_ready_after_super() {
    let source = "def tick : Int
  puts \"tick\"
  1
end
class User
  name : String
  def self.new(name : String) : User
    puts \"before\"
    user = super(name: name)
    puts user
    user
  end
end
class Admin < User
  level : Int = tick()
end
Admin.new(\"Anya\")";
    check(source, "before\ntick\nAdmin(name: \"Anya\", level: 1)\n");
}

#[test]
fn own_default_value_for_a_field_of_the_parent() {
    let source = "class Animal
  legs : Int = 4
  def self.new : Animal
    super()
  end
end
class Bird < Animal
  legs : Int = 2
end
puts Bird.new.legs
puts Animal.new.legs";
    check(source, "2\n4\n");
}

#[test]
fn private_lazy_setter_and_mixin() {
    let source = "mixin Named
  title : String
end
class User
  name : String
  def self.new(name : String) : User
    super(name: name)
  end
end
class Admin < User
  include Named
  private code : Int
  lazy size : Int = name.size + code
  mail : String
  def mail=(value : String)
    mail = value.strip
  end
end
admin = Admin.new(\"Anya\", title: \"boss\", code: 10, mail: \" a \")
puts admin.title
puts admin.size
puts \"#{admin.mail}|\"";
    check(source, "boss\n14\na|\n");
}

#[test]
fn both_have_their_own() {
    let source = "class User
  name : String
  def self.new(name : String) : User
    super(name: name.strip)
  end
end
class Admin < User
  level : Int
  def self.new(level : Int) : Admin
    super(\" Boss \", level: level)
  end
end
class Owner < Admin
  share : Int
end
puts Admin.new(5)
puts Owner.new(6, share: 7)";
    check(
        source,
        "Admin(name: \"Boss\", level: 5)\nOwner(name: \"Boss\", level: 6, share: 7)\n",
    );
}

#[test]
fn only_the_subclass_has_its_own() {
    let source = "class User
  name : String
end
class Admin < User
  def self.new : Admin
    super(name: \"Boss\")
  end
end
puts Admin.new.name
puts User.new(name: \"Anya\")";
    check(source, "Boss\nUser(name: \"Anya\")\n");
}

#[test]
fn three_classes() {
    let class = |head: &str, name: &str| {
        format!(
            "class {head}\n  def self.new : {name}\n    puts \"{name}\"\n    made = super()\n    \
             puts \"{name}\"\n    made\n  end\nend\n"
        )
    };
    let classes = class("User", "User") + &class("Admin < User", "Admin");
    let classes = classes + &class("Owner < Admin", "Owner");
    prints(
        &classes,
        "puts Owner.new",
        "Owner\nAdmin\nUser\nUser\nAdmin\nOwner\nOwner()\n",
    );
}

#[test]
fn error_of_the_parent() {
    prints(
        DOWN,
        "class Admin < User
  level : Int
end
class Owner < User
  def self.new(id : Int) : Owner raises Down
    super(id)
  end
end
begin
  puts Admin.new(2, level: 5)
  puts Owner.new(2)
  puts Admin.new(1, level: 5)
rescue e : Down
  puts \"down\"
end
begin
  Owner.new(1)
rescue e : Down
  puts \"down\"
end",
        "super\nAdmin(name: \"user 2\", level: 5)\nsuper\nOwner(name: \"user 2\")\ndown\ndown\n",
    );
}

// The rest of the language

const ACCOUNT: &str = "class Account
  writable balance : Int
  invariant balance >= 0
  def self.new(sum : Int) : Account
    requires sum != 13
    account = super(balance: sum)
    puts \"made\"
    account.balance = account.balance + 5
    account
  end
  def self.open(sum : Int) : Account
    new(sum)
  end
end
class Saving < Account
  rate : Int
  invariant rate > 0
end
";

#[test]
fn invariant_is_checked_after_the_outer_new() {
    prints(
        ACCOUNT,
        "puts Account.new(-5)\nputs Saving.new(-1, rate: 1)",
        "made\nAccount(balance: 0)\nmade\nSaving(balance: 4, rate: 1)\n",
    );
    for call in [
        "Account.new(-6)",
        "Account.new(*[-6])",
        "Saving.new(-6, rate: 1)",
        "Saving.new(-6, rate: 0)",
    ] {
        let words = ["contract of `Account` is broken: `invariant balance >= 0`"];
        stops(&format!("{ACCOUNT}{call}"), "made\n", call, &words);
    }
    stops(
        &format!("{ACCOUNT}Account.open(-6)"),
        "made\n",
        "new(sum)",
        &["invariant balance >= 0"],
    );
    stops(
        &format!("{ACCOUNT}Saving.new(1, rate: 0)"),
        "made\n",
        "Saving.new(1, rate: 0)",
        &["contract of `Saving` is broken: `invariant rate > 0`"],
    );
    stops(
        &format!("{ACCOUNT}account = Account.new(1)\naccount.balance = -1"),
        "made\n",
        "account.balance",
        &["invariant balance >= 0"],
    );
}

#[test]
fn invariant_with_an_error_and_a_method() {
    let class = "error Down
end
class A
  writable n : Int
  invariant n > 0
  def fix
    n = 1
  end
  def self.new(n : Int) : A raises Down
    raise Down.new if n == 9
    a = super(n: n)
    a.fix if n == -1
    a
  end
end
class B < A
  m : Int = 3
end
";
    prints(
        class,
        "puts A.new(-1)\nputs B.new(-1, m: 4)\nputs B.new(*[-1])",
        "A(n: 1)\nB(n: 1, m: 4)\nB(n: 1, m: 3)\n",
    );
    for call in ["A.new(-2)", "B.new(-2)"] {
        let words = ["contract of `A` is broken: `invariant n > 0`"];
        stops(&format!("{class}{call}"), "", call, &words);
    }
    let source = format!("{class}B.new(-2)");
    stops(&source, "", "B.new(-2)", &["invariant n > 0"]);
}

#[test]
fn invariant_waits_for_new_of_a_subclass() {
    let class = "class Account
  writable balance : Int
  invariant balance >= 0
  def self.new(sum : Int) : Account
    super(balance: sum)
  end
end
class Saving < Account
  rate : Int
  def self.new(fixed : Bool) : Saving
    saving = super(-6, rate: 1)
    saving.balance = 5 if fixed
    puts \"made\"
    saving
  end
end
";
    prints(
        class,
        "puts Saving.new(true)",
        "made\nSaving(balance: 5, rate: 1)\n",
    );
    stops(
        &format!("{class}Saving.new(false)"),
        "made\n",
        "Saving.new(false)",
        &["contract of `Account` is broken: `invariant balance >= 0`"],
    );
}

#[test]
fn requires_of_an_own_new() {
    for call in ["Account.new(13)", "Saving.new(13, rate: 1)"] {
        stops(
            &format!("{ACCOUNT}{call}"),
            "",
            call,
            &["requires sum != 13"],
        );
    }
}

#[test]
fn class_with_a_type_in_parentheses() {
    let source = "class Box(T)
  items : Array(T)
  def self.new(first : T) : Box(T)
    super(items: [first])
  end
  def self.pair(a : T, b : T) : Box(T)
    box = new(a)
    box.items << b
    box
  end
end
class Named < Box(Int)
  name : String
end
class Pair(T) < Box(T)
  second : Array(T)
end
box = Box(Int).new(1)
box.items << 2
puts box
puts Box(String).pair(\"a\", \"b\")
puts Named.new(3, name: \"n\")
puts Pair(Int).new(4, second: [5])";
    check(
        source,
        "Box(items: [1, 2])\nBox(items: [\"a\", \"b\"])\nNamed(items: [3], name: \"n\")
Pair(items: [4], second: [5])\n",
    );
}

#[test]
fn own_new_of_a_subclass_with_types() {
    let source = "class Box(T)
  items : Array(T)
  def self.new(first : T) : Box(T)
    super(items: [first])
  end
end
class Named < Box(Int)
  name : String
  def self.new(n : Int) : Named
    super(n + 1, name: \"n\")
  end
end
class Pair(T) < Box(T)
  second : Array(T)
  def self.new(a : T, b : T) : Pair(T)
    pair = super(a, second: [b])
    pair.items << b
    pair
  end
end
class Triple < Pair(String)
end
puts Named.new(1)
puts Pair(Int).new(1, 2)
puts Triple.new(\"x\", \"y\")";
    check(
        source,
        "Named(items: [2], name: \"n\")\nPair(items: [1, 2], second: [2])\n\
         Triple(items: [\"x\", \"y\"], second: [\"y\"])\n",
    );
}

#[test]
fn to_json_works() {
    let source = "class User
  include Json
  name : String
  def self.new : User
    super(name: \"Anya\")
  end
end
puts User.new.to_json";
    check(source, "{\"name\":\"Anya\"}\n");
}

#[test]
fn number_for_a_float() {
    let source = "class Item
  price : Float
  def self.new(price : Float) : Item
    super(price: price)
  end
end
class Sale < Item
  part : Float
end
puts Sale.new(1, part: 2)";
    check(source, "Sale(price: 1.0, part: 2.0)\n");
}

#[test]
fn new_in_a_lambda_and_a_block() {
    let source = "class User
  name : String
  def self.new(name : String) : User
    parts = [name, \"!\"].map { |part| part * 2 }
    user = super(name: parts.join(\"\"))
    show = ->() { puts user }
    show.call
    user
  end
end
puts [\"a\", \"b\"].map { |name| User.new(name) }.size";
    check(source, "User(name: \"aa!!\")\nUser(name: \"bb!!\")\n2\n");
}

#[test]
fn broken_error_of_a_place() {
    // Keeps the place of a `panic` in the body of `new`.
    check_panic(
        "class User\n  def self.new(n : Int) : User\n    puts 1 / n\n    super()\n  end\nend\nUser.new(0)",
        "1 / n",
        "ZeroDivisionError: division by zero",
    );
}

#[test]
fn new_with_a_bang() {
    let source = format!("{DOWN}User.new!(1)");
    let lowered = dzyga_ir::lower(&dzyga_syntax::parse(&source).unwrap());
    let errors = lowered.checked().err().unwrap();
    let [error] = &errors[..] else {
        panic!("{errors:?}");
    };
    assert_eq!(&source[error.span.start..error.span.end], "User.new!(1)");
    assert!(
        error.message.contains("write `new ?? raise ..."),
        "{error:?}"
    );
}
