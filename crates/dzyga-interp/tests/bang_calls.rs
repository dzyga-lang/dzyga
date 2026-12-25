//! The `bang-calls` spec: calls with `!`. The comments have the names of scenarios.

mod common;

use common::{check, check_panic};

/// The `panic` text when there is `nil` instead of a value.
fn got_nil(name: &str) -> String {
    let error = match name {
        "first!" | "last!" => "EmptyError",
        "to_i!" | "to_f!" => "ParseError",
        _ => "PanicError",
    };
    format!("{error}: `{name}` got `nil` instead of a value")
}

fn useless(name: &str) -> String {
    format!(
        "CallError: `!` after `{name}` changes nothing: the type there is not `T?`. Write `{name}`"
    )
}

const FIND: &str = "class User
  name : String
end
def find(id : Int) : User?
  return User.new(name: \"Boris\") if id == 2
  nil
end
";

// A call with `!`

#[test]
fn function() {
    // There is a value.
    check(&format!("{FIND}puts find!(2).name"), "Boris\n");
    // `nil` instead of a value.
    check_panic(
        &format!("{FIND}puts find!(3).name"),
        "find!(3)",
        &got_nil("find!"),
    );
    // `false`.
    check("def ready : Bool?\n  false\nend\nputs ready!", "false\n");
}

// A method, `def self.` and a module.
#[test]
fn method_and_module() {
    let source = "class User
  def self.find(id : Int) : Int?
    nil
  end
  def find(id : Int) : Int?
    nil
  end
end
module Shop
  def find(id : Int) : Int?
    nil
  end
end
repo = User.new
";
    for call in ["repo.find!(1)", "User.find!(1)", "Shop.find!(1)"] {
        check_panic(&format!("{source}{call}"), call, &got_nil("find!"));
    }
}

// Inside a class.
#[test]
fn inside_a_class() {
    for call in ["find!(3)", "self.find!(3)"] {
        check_panic(
            &format!(
                "class A\n  def find(id : Int) : Int?\n    nil\n  end\n  def run\n    {call}\n  end\nend\nA.new.run"
            ),
            call,
            &got_nil("find!"),
        );
    }
}

// Arguments and a block.
#[test]
fn arguments_and_block() {
    let pick = "def pick(from : Float, step : Int = 1, &block : Float -> Bool) : Float?
  return from if try block.call(from)
  nil
end
";
    check(&format!("{pick}puts pick!(3) {{ |n| n > 1 }}"), "3.0\n");
    check_panic(
        &format!("{pick}pick!(3) {{ |n| n > 5 }}"),
        "pick!(3) { |n| n > 5 }",
        &got_nil("pick!"),
    );
    // The same for a method of an object.
    check(
        &format!("class A\n{pick}end\nputs A.new.pick!(3) {{ |n| n > 1 }}"),
        "3.0\n",
    );
}

// After `?.`.
#[test]
fn after_a_safe_dot() {
    check("items : Array(Int)? = nil\nputs [items?.first!]", "[nil]\n");
    check_panic(
        "items : Array(Int)? = []\nputs [items?.first!]",
        "items?.first!",
        &got_nil("first!"),
    );
}

// `!` calls the current method

#[test]
fn current_method() {
    let source = "class Repo
  def find : Int?
    nil
  end
  def bare : Int
    find!
  end
  def through_self : Int
    self.find!
  end
  def self.find : Int?
    nil
  end
end
class Cache < Repo
  def find : Int?
    5
  end
  def self.find : Int?
    6
  end
end
cache = Cache.new
";
    // A subclass.
    check(&format!("{source}puts cache.find!"), "5\n");
    // From the code of the parent.
    check(
        &format!("{source}puts cache.bare, cache.through_self"),
        "5\n5\n",
    );
    check_panic(
        &format!("{source}Repo.new.bare"),
        "find!",
        &got_nil("find!"),
    );
    // `def self.` of a subclass.
    check(&format!("{source}puts Cache.find!"), "6\n");
}

// `!` on built-in methods

#[test]
fn builtin_methods() {
    // There is a value.
    check(
        "puts [3, 4].first!, [3, 4].last!, \"42\".to_i!, \"1.5\".to_f!",
        "3\n4\n42\n1.5\n",
    );
    // `nil` instead of a value.
    for (call, name) in [
        ("items.first!", "first!"),
        ("items.last!", "last!"),
        ("\"abc\".to_i!", "to_i!"),
        ("\"abc\".to_f!", "to_f!"),
    ] {
        let source = format!("items : Array(Int) = []\n{call}");
        check_panic(&source, call, &got_nil(name));
    }
}

// `!` on a field

#[test]
fn field() {
    // A value and `nil`.
    let user = "class User
  city : String?
  private token : String? = nil
  def bare : String
    city!
  end
  def through_self : String
    self.city!
  end
end
a = User.new(city: \"Kyiv\")
b = User.new(city: nil)
";
    check(
        &format!("{user}puts a.city!, a.bare, a.through_self"),
        "Kyiv\nKyiv\nKyiv\n",
    );
    check_panic(&format!("{user}b.city!"), "b.city!", &got_nil("city!"));
    // Inside the class.
    check_panic(&format!("{user}b.bare"), "city!", &got_nil("city!"));
    check_panic(
        &format!("{user}b.through_self"),
        "self.city!",
        &got_nil("city!"),
    );
    // A `private` field.
    check_panic(
        &format!("{user}a.token!"),
        "a.token!",
        "NoMethodError: `token` is a `private` field of class `User`, it is not visible from outside",
    );
}

// Past the getter.
#[test]
fn bare_field_is_read_without_the_getter() {
    let source = "class User
  city : String?
  def city : String?
    nil
  end
  def show
    puts city!
    puts self.city!
  end
end
User.new(city: \"Kyiv\").show";
    let (out, panic) = common::execute(source);
    assert_eq!(out, "Kyiv\n");
    let panic = panic.unwrap();
    assert_eq!(panic, ("self.city!", got_nil("city!")));
}

// A struct.
#[test]
fn field_with_a_struct_is_a_copy() {
    let source = "struct Point
  x : Int
end
class User
  writable position : Point?
  def move
    position!.x = 5
  end
end
user = User.new(position: Point.new(x: 1))
";
    for (code, place) in [
        ("user.position!.x = 5", "user.position!.x"),
        ("user.move", "position!.x"),
    ] {
        let source = format!("{source}{code}");
        let (found, message) = common::execute(&source).1.unwrap();
        assert_eq!(found, place);
        assert!(message.contains("a copy"), "{message}");
    }
    check(
        &format!("{source}p = user.position!\np.x = 5\nputs user.position!.x"),
        "1\n",
    );
}

#[test]
fn field_and_method_in_a_lambda() {
    check(
        "class User
  city : String? = \"Kyiv\"
  def find : Int?
    7
  end
  def later : (() -> String)
    ->() { \"#{city!} #{find!}\" }
  end
end
puts User.new.later.call",
        "Kyiv 7\n",
    );
}

// A `!` that changes nothing

#[test]
fn useless_bang_after_a_dot() {
    let calc = "class Calc
  name : String = \"\"
  def add(n : Int) : Int
    puts n
    n
  end
  def show
    puts 1
  end
end
calc = Calc.new
";
    // Through a dot.
    for (call, name) in [
        ("calc.add!(1)", "add"),
        ("calc.show!", "show"),
        // A field through a dot.
        ("calc.name!", "name"),
        ("calc.to_s!", "to_s"),
    ] {
        let source = format!("{calc}{call}");
        assert_eq!(common::execute(&source).0, "", "{call}");
        check_panic(&source, call, &useless(name));
    }
    // A built-in method.
    for (call, name) in [
        ("[3].size!", "size"),
        ("2.5.to_i!", "to_i"),
        ("5.to_s!", "to_s"),
        ("[1].map! { |n| n }", "map"),
        ("[2, 1].sort_in_place!", "sort_in_place"),
        ("[2].include?(2).to_s!", "to_s"),
    ] {
        check_panic(call, call, &useless(name));
    }
    check_panic(
        "struct P\n  x : Int\nend\np = P.new(x: 1)\np.with!(x: 2)",
        "p.with!(x: 2)",
        &useless("with"),
    );
}

// `!` on a variable, a lambda and a block

// The type is not written.
#[test]
fn lambda_without_a_type() {
    let source = "handlers = [->(x : Int) { puts x }]\nhandlers[0].call!(1)";
    assert_eq!(common::execute(source).0, "");
    check_panic(
        source,
        "handlers[0].call!(1)",
        "CallError: `call` cannot have `!`, write `f.call(...) ?? panic(\"...\")`",
    );
}

#[test]
fn own_method_named_call() {
    check(
        "class A\n  def call(n : Int) : Int?\n    n\n  end\nend\na = A.new\nputs a.call!(4)",
        "4\n",
    );
}

// `!` on a function with `raises`

const RAISES: &str = "error NotFound
  id : Int
  message : String = \"no user #{id}\"
end
error Invalid
  field : String
end
def find(id : Int) : String raises NotFound
  raise NotFound.new(id: id) if id > 2
  \"user#{id}\"
end
";

/// `code` stops at the call `call`, which got `NotFound` with `id` 5.
#[track_caller]
fn check_raised(code: &str, call: &str) {
    let source = format!("{RAISES}{code}");
    check_panic(&source, call, "PanicError: NotFound: no user 5");
}

#[test]
fn error_becomes_a_panic() {
    // A function.
    check(&format!("{RAISES}puts find!(1)"), "user1\n");
    // An error.
    check_raised("find!(5)", "find!(5)");
    check_raised("def run\n  find!(5)\nend\nrun", "find!(5)");
    // It is another error now.
    check(
        &format!("{RAISES}puts (find!(5) rescue \"guest\")"),
        "guest\n",
    );
    let begin = |name: &str| format!("begin\n  find!(5)\nrescue {name}\n  puts 1\nend");
    check(&format!("{RAISES}{}", begin("PanicError")), "1\n");
    check_raised(&begin("MathError"), "find!(5)");
    // A name instead of a text.
    let source = "error Empty\nend\ndef f raises Empty\n  raise Empty.new\nend\nf!";
    check_panic(source, "f!", "PanicError: Empty");
}

// An error and `nil`, without a result.
#[test]
fn error_and_nil() {
    let source = "class Repo
  def find(id : Int) : String? raises NotFound
    raise NotFound.new(id: id) if id > 2
    nil
  end
  def save(id : Int) raises NotFound
    raise NotFound.new(id: id) if id > 2
  end
  def self.save(id : Int) raises NotFound
  end
  def bare
    puts save!(1) == nil, self.save!(1) == nil
  end
end
def load(id : Int) : String? raises NotFound
  raise NotFound.new(id: id) if id > 2
  nil
end
def save(id : Int) raises NotFound
  raise NotFound.new(id: id) if id > 2
end
repo = Repo.new
";
    let source = |code: &str| format!("{RAISES}{source}{code}");
    for (one, five, name) in [
        ("load!(1)", "load!(5)", "load!"),
        ("repo.find!(1)", "repo.find!(5)", "find!"),
    ] {
        check_panic(&source(one), one, &got_nil(name));
        check_panic(&source(five), five, "PanicError: NotFound: no user 5");
    }
    check(
        &source(
            "x = save!(1)\nputs x == nil, repo.save!(1) == nil, Repo.save!(1) == nil\nrepo.bare",
        ),
        "true\ntrue\ntrue\ntrue\ntrue\n",
    );
}

// Through a dot.
#[test]
fn raises_after_a_dot() {
    let body = "    raise NotFound.new(id: id)\n  end\n";
    let source = format!(
        "class Repo\n  def find(id : Int) : Int raises NotFound\n{body}\
         \x20 def bare\n    find!(5)\n  end\n  def through_self\n    self.find!(5)\n  end\nend\n\
         class User\n  def self.find(id : Int) : Int raises NotFound\n{body}end\n\
         module Shop\n  def find(id : Int) : Int raises NotFound\n{body}end\n\
         repo = Repo.new\n"
    );
    for call in ["repo.find!(5)", "User.find!(5)", "Shop.find!(5)"] {
        check_raised(&format!("{source}{call}"), call);
    }
    check_raised(&format!("{source}repo.bare"), "find!(5)");
    check_raised(&format!("{source}repo.through_self"), "self.find!(5)");
}

const REPO: &str = "class Repo
  def find : Int raises NotFound
    raise NotFound.new(id: 5)
  end
  def self.load : Int raises NotFound
    raise NotFound.new(id: 5)
  end
  def bare : Int
    find!
  end
end
";

// A subclass without `raises`.
#[test]
fn heir_without_raises() {
    let source = format!(
        "{RAISES}{REPO}class Cache < Repo
  def find : Int
    5
  end
  def self.load : Int
    6
  end
  def own : Int
    self.find!
  end
end
class Last < Cache
  def find : Int
    7
  end
end
cache = Cache.new
puts cache.find!, cache.bare, cache.own, Cache.load!, Last.new.find!, Last.new.bare"
    );
    check(&source, "5\n5\n5\n6\n7\n7\n");
    check_raised(&format!("{REPO}Repo.new.bare"), "find!");
}

/// The `private` method of the ancestor is not visible here, this is another method.
#[test]
fn private_method_of_the_parent_says_nothing() {
    let source = "class A
  private def self.find : Int raises NotFound
    1
  end
  def size : Int
    1
  end
end
class B < A
  def size : Int
    2
  end
end
B.new.size!";
    check_panic(
        &format!("{RAISES}{source}"),
        "B.new.size!",
        &useless("size"),
    );
}

#[test]
fn raises_only_in_the_heir() {
    let source = "class Repo
  def find : Int?
    1
  end
  def bare : Int
    find!
  end
  def through_self : Int
    self.find!
  end
end
class Cache < Repo
  def find : Int? raises NotFound
    raise NotFound.new(id: 5)
  end
end
";
    check(&format!("{RAISES}{source}puts Repo.new.bare"), "1\n");
    for (call, place) in [("bare", "find!"), ("through_self", "self.find!")] {
        check_raised(&format!("{source}Cache.new.{call}"), place);
    }
}

// An error from a block.
#[test]
fn error_from_a_block() {
    let each_id = "def each_id(&block : Int -> nil) raises NotFound
  try block.call(5)
end
";
    let call = "each_id! { |id| try find(id) }";
    check_raised(&format!("{each_id}{call}"), call);
    // `break` and `return` from such a block work as usual.
    check(
        &format!(
            "{RAISES}{each_id}def f : Int\n  each_id! {{ |id| return id }}\n  0\nend\n\
             puts f\nx = each_id! {{ |id| break 7 }}\nputs x"
        ),
        "5\n7\n",
    );
}

// An error from an argument.
#[test]
fn error_from_an_argument() {
    let source = "def next_id : Int raises Invalid
  raise Invalid.new(field: \"id\")
end
class Repo
  def find(id : Int) : Int raises NotFound
    id
  end
  def with_block(&block : Int -> Int) : Int raises NotFound
    try block.call(1)
  end
end
def with_block(&block : Int -> Int) : Int raises NotFound
  try block.call(1)
end
def later : (Int -> Int) raises Invalid
  raise Invalid.new(field: \"block\")
end
repo = Repo.new
";
    for call in [
        "find!(try next_id)",
        "repo.find!(try next_id)",
        "with_block!(&(try later))",
        "repo.with_block!(&(try later))",
    ] {
        check(
            &format!("{RAISES}{source}begin\n  {call}\nrescue e : Invalid\n  puts \"caught\"\nend"),
            "caught\n",
        );
    }
}

/// The default value is not written in the call, so its error leaves from `show`.
#[test]
fn error_from_a_default_value() {
    let show = "  def show(name : String = find(5)) : String raises NotFound\n    name\n  end\n";
    check_raised(&format!("{show}show!"), "show!");
    check_raised(&format!("class A\n{show}end\nA.new.show!"), "A.new.show!");
}

// `finally`.
#[test]
fn finally_runs_before_the_panic() {
    let source = format!(
        "{RAISES}def load : String raises NotFound
  try find(5)
finally
  puts \"closed\"
end
begin
  load!
rescue MathError
  puts \"not here\"
finally
  puts \"outside\"
end"
    );
    assert_eq!(common::execute(&source).0, "closed\noutside\n");
    check_panic(&source, "load!", "PanicError: NotFound: no user 5");
}

/// After this error the iterations and the loop around affect nothing, and without an error the loop
/// goes on.
#[test]
fn bang_in_a_loop() {
    check(
        &format!("{RAISES}for id in [1, 2]\n  next if id == 1\n  puts find!(id)\nend"),
        "user2\n",
    );
    check_raised("for id in [1, 5]\n  find!(id)\nend", "find!(id)");
}

// A wrong call with `!`

#[test]
fn wrong_call() {
    // There is no such method.
    check_panic(
        "[1].frst!",
        "[1].frst!",
        "NoMethodError: `Array` has no method `frst`",
    );
    check_panic(
        "nil.first!",
        "nil.first!",
        "NoMethodError: `nil` has no method `first`",
    );
    // A `private` method.
    let repo = "class Repo\n  private def find : Int?\n    1\n  end\n  def get(n : Int) : Int?\n    n\n  end\nend\nrepo = Repo.new\n";
    check_panic(
        &format!("{repo}repo.find!"),
        "repo.find!",
        "NoMethodError: `find` is a `private` method of class `Repo`, it cannot be called from outside",
    );
    check_panic(
        &format!("{repo}repo.get!"),
        "repo.get!",
        "CallError: missing argument `n` in the call to `get` of class `Repo`",
    );
}
