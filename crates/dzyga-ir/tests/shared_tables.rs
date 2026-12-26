//! Shared tables: what is wrong with a program before the run.

use dzyga_ir::lower;
use dzyga_syntax::parse;

const TABLES: &str = "class User
  writable name : String = \"a\"
  writable tags : Array(String) = []
end
struct Point
  x : Int
end
shared Hits : Table(String, Int)
shared Sessions : Table(String, User)
shared Points : Table(String, Point)
shared Tags : Table(String, Array(String))
";

/// Without tables: `code` is the whole program. There is exactly one error, it points to the last
/// `place` in the code and has these words.
#[track_caller]
fn check_program(source: &str, place: &str, words: &[&str]) {
    let lowered = lower(&parse(source).unwrap());
    // As in the command: errors of types are shown when there are no others.
    let errors = lowered.program.err().unwrap_or(lowered.type_errors);
    let [error] = &errors[..] else {
        panic!("{source}\n{errors:?}");
    };
    let start = source.rfind(place).unwrap();
    let span = error.span;
    assert_eq!(
        (span.start, &source[span.start..span.end]),
        (start, place),
        "{source}\n{error:?}"
    );
    for word in words {
        assert!(error.message.contains(word), "{source}\n{error:?}");
    }
}

/// The same with this code after the tables.
#[track_caller]
fn check_error(code: &str, place: &str, words: &[&str]) {
    check_program(&format!("{TABLES}{code}\n"), place, words);
}

/// The same in a dynamic file.
#[track_caller]
fn check_dynamic_error(code: &str, place: &str, words: &[&str]) {
    check_program(&format!("# dynamic\n{TABLES}{code}\n"), place, words);
}

#[track_caller]
fn check_ok(source: &str) {
    let lowered = lower(&parse(source).unwrap());
    let errors = lowered.program.err().unwrap_or(lowered.type_errors);
    assert!(errors.is_empty(), "{source}\n{errors:?}");
}

// Declaration

#[test]
fn taken_name() {
    check_error("class Hits\nend", "Hits", &["`Hits`", "already exists"]);
    check_error("shared Hits : Table(Int, Int)", "Hits", &["`Hits`"]);
    check_error("Hits = 5", "Hits = 5", &["`Hits`", "shared table"]);
    check_program(
        "shared String : Table(Int, Int)",
        "String",
        &["built-in type"],
    );
}

#[test]
fn unknown_type() {
    check_program(
        "shared Users : Table(String, Usr)",
        "Usr",
        &["no type `Usr`"],
    );
}

#[test]
fn table_as_a_type() {
    let words = &["shared Sessions : Table(String, User)", "`Hash`"];
    let table = "Table(String, Int)";
    check_program("def load(users : Table(String, Int))\nend", table, words);
    check_program("x : Table(String, Int) = {}", table, words);
}

#[test]
fn own_type_with_this_name() {
    check_ok(
        "struct Table\n  x : Int\nend\nshared Hits : Table(String, Int)\n\
         def f(t : Table) : Int\n  t.x\nend\nHits[\"a\"] = f(Table.new(x: 1))",
    );
}

// Keys and types

#[test]
fn array_as_a_key() {
    check_program(
        "shared Hits : Table(Array(Int), Int)",
        "Array(Int)",
        &["`Array(Int)`", "cannot be a key"],
    );
}

#[test]
fn object_without_its_own_equality_as_a_key() {
    let words = &["`User`", "def ==", "def hash"];
    let user = "class User\nend\n";
    check_program(
        &format!("{user}shared Hits : Table(User, Int)"),
        "User",
        words,
    );
    check_program(
        &format!("{user}shared Hits : Table((User, Int), Int)"),
        "(User, Int)",
        words,
    );
    check_program(
        &format!("{user}struct Pair\n  user : User\nend\nshared Hits : Table(Pair, Int)"),
        "Pair",
        words,
    );
    check_program(
        "mixin Named\nend\nclass User\n  include Named\nend\nshared Hits : Table(Named, Int)",
        "Named",
        words,
    );
}

#[test]
fn lambda_in_a_type() {
    let words = &["not supported yet", "lambda"];
    check_program(
        "shared Rules : Table(String, (Int) -> Int)",
        "(Int) -> Int",
        words,
    );
    check_program(
        "# dynamic\nshared Rules : Table(String, Array((Int) -> Int))",
        "Array((Int) -> Int)",
        words,
    );
}

// Reading and writing

#[test]
fn what_is_read_can_be_nil() {
    check_error("puts Hits[\"a\"] + 1", "Hits[\"a\"]", &["`Int?`", "`nil`"]);
    check_error(
        "puts Sessions[\"a\"].name",
        "Sessions[\"a\"]",
        &["`User?`", "`nil`"],
    );
}

#[test]
fn wrong_types() {
    check_error("Hits[5] = 1", "Hits[5]", &["`String`", "`Int`"]);
    check_error("Hits[\"a\"] = \"x\"", "Hits[\"a\"]", &["`Int`", "`String`"]);
    check_error("puts Hits[5] ?? 0", "5", &["`String`", "`Int`"]);
}

#[test]
fn compound_assignment() {
    for op in ["+=", "??=", "-=", "&&="] {
        let code = format!("Hits[\"a\"] {op} 1");
        let words = &[
            &*format!("`{op}`"),
            "a read and a write",
            "`Hits.update(key) { |old| ... }`",
        ];
        if parse(&code).is_ok() {
            check_error(&code, "Hits[\"a\"]", words);
            check_dynamic_error(&code, "Hits[\"a\"]", words);
        }
    }
}

#[test]
fn change_of_a_copy() {
    let words = &["a copy", "write it back"];
    let cases = [
        "Sessions[\"a\"].name = \"Boris\"",
        "Sessions[\"a\"].name += \"Boris\"",
        "Points[\"a\"].x = 5",
        "Tags[\"a\"] << \"x\"",
        "Tags[\"a\"][0] = \"x\"",
        "Sessions[\"a\"].tags << \"x\"",
        "Sessions[\"a\"].tags[0] = \"x\"",
    ];
    for code in cases {
        let source = format!("# dynamic\n{TABLES}{code}\n");
        let lowered = lower(&parse(&source).unwrap());
        let errors = lowered.program.err().unwrap_or_default();
        let [error] = &errors[..] else {
            panic!("{code}\n{errors:?}");
        };
        let start = source.rfind(code).unwrap();
        assert_eq!(error.span.start, start, "{code}\n{error:?}");
        for word in words {
            assert!(error.message.contains(word), "{code}\n{error:?}");
        }
    }
    let code = "Sessions[\"a\"]?.tags << \"x\"";
    check_error(code, code, words);
}

#[test]
fn change_of_a_copy_in_a_variable() {
    check_ok(&format!(
        "{TABLES}user = Sessions[\"a\"]\nif user\n  user.name = \"b\"\n  user.tags << \"x\"\n  \
         Sessions[\"a\"] = user\nend\nTags[\"a\"] = (Tags[\"a\"] ?? []) << \"x\""
    ));
}

// Methods

#[test]
fn other_method() {
    let cases = [
        ("each", "Hits.each { |k, v| puts k }"),
        ("map", "Hits.map { |k, v| v }"),
        ("sizee", "Hits.sizee"),
        ("to_s", "Hits.to_s"),
        ("clear", "Hits.clear"),
    ];
    for (name, code) in cases {
        let name = format!("`{name}`");
        let words = &["`Hits`", &*name, "`size`", "`keys`", "`delete`", "`update`"];
        check_error(code, code, words);
        check_dynamic_error(code, code, words);
    }
}

#[test]
fn wrong_call() {
    check_error("Hits.key?", "Hits.key?", &["`key?`", "one argument"]);
    check_error("Hits.size(1)", "Hits.size(1)", &["`size`", "no arguments"]);
    check_error("Hits.keys { 1 }", "Hits.keys { 1 }", &["`keys`", "block"]);
    check_error("Hits.delete(5)", "5", &["`delete`", "`String`", "`Int`"]);
}

// Not a value

#[test]
fn table_is_not_a_value() {
    let cases = [
        "x = Hits",
        "puts Hits",
        "puts \"#{Hits}\"",
        "def save(x)\nend\nsave(Hits)",
        "for key in Hits\n  puts key\nend",
        "Hits << 1",
        "puts [Hits]",
        "puts Hits ?? 1",
        "a, b = Hits",
        "if Hits\n  puts 1\nend",
    ];
    for code in cases {
        check_error(code, "Hits", &["`Hits`", "not a value"]);
        check_dynamic_error(code, "Hits", &["`Hits`", "not a value"]);
    }
}

#[test]
fn assignment_to_a_table() {
    check_error("Hits = {}", "Hits = {}", &["`Hits`", "shared table"]);
}

#[test]
fn table_cannot_be_nil() {
    check_error("Hits?.size", "Hits?.size", &["`Hits`", "cannot be `nil`"]);
}

#[test]
fn delete_in_a_contract() {
    let place = "Hits.delete(\"a\")";
    let code = format!("def f(n : Int) : Int\n  requires {place} == nil\n  n\nend");
    check_error(&code, place, &["`requires` must change nothing"]);
}

// `update`

/// More for the blocks of `update`: another table, an actor, an event and functions.
const MORE: &str = "shared Names : Table(String, String)
struct Paid
  id : Int
end
error Missing
end
actor Counter
  count : Int = 0
  def add : Int
    self.count += 1
  end
end
def find(id : Int) : Int raises Missing
  raise Missing if id == 0
  id
end
def save(n : Int) : Int
  store(n)
end
def store(n : Int) : Int
  Names[\"a\"] = \"x\"
  n
end
counter = Counter.spawn
waiting = counter.async.add
";

/// One error at the last `place` in `Hits.update("a") { |old| ... }` with this in the block.
#[track_caller]
fn check_block_error(inside: &str, place: &str, words: &[&str]) {
    let code = format!("{MORE}Hits.update(\"a\") {{ |old|\n  {inside}\n  1\n}}");
    check_error(&code, place, &[&["`update`"], words].concat());
}

#[test]
fn old_value_can_be_nil() {
    let code = "Hits.update(\"a\") { |old| old + 1 }";
    check_program(&format!("{TABLES}{code}"), "old", &["`Int?`", "`nil`"]);
    check_ok(&format!(
        "{TABLES}n : Int = Hits.update(\"a\") {{ |old| (old ?? 0) + 1 }}\nputs n + 1"
    ));
}

#[test]
fn wrong_types_in_update() {
    check_error("Hits.update(5) { |old| 1 }", "5", &["`String`", "`Int`"]);
    check_error(
        "Hits.update(\"a\") { |old| \"x\" }",
        "\"x\"",
        &["`Int`", "`String`"],
    );
    check_error(
        "Hits.update(\"a\") { |old| old }",
        "old",
        &["`Int`", "`Int?`"],
    );
}

#[test]
fn wrong_call_of_update() {
    let cases = [
        "Hits.update(\"a\")",
        "Hits.update { |old| 1 }",
        "Hits.update(\"a\", 1) { |old| 1 }",
        "Hits.update(key: \"a\") { |old| 1 }",
        "Hits.update(*keys) { |old| 1 }",
    ];
    for code in cases {
        let source = format!("keys = [\"a\"]\n{code}");
        check_error(&source, code, &["`update`"]);
        check_dynamic_error(&source, code, &["`update`"]);
    }
    let code = "Hits.update(\"a\") { 1 }";
    check_error(code, "{ 1 }", &["`update`"]);
    let code = "Hits.update!(\"a\") { |old| 1 }";
    check_error(code, code, &["`update`"]);
}

#[test]
fn usual_hash_has_no_update() {
    let code = "h = {\"a\" => 1}\nh.update(\"a\") { |old| 1 }";
    check_error(code, "h.update(\"a\") { |old| 1 }", &["`update`", "Hash"]);
}

#[test]
fn error_in_update_goes_further() {
    let block = "|x| try find(x ?? 0) }";
    let find = "error Missing\nend\ndef find(id : Int) : Int raises Missing\n  \
                raise Missing if id == 0\n  id\nend\n";
    let message = |code: &str| {
        let source = format!("{TABLES}{find}def go\n  {code}\nend\n");
        let lowered = lower(&parse(&source).unwrap());
        let errors = lowered.program.err().unwrap_or(lowered.type_errors);
        let [error] = &errors[..] else {
            panic!("{code}\n{errors:?}");
        };
        let place = &source[error.span.start..error.span.end];
        assert_eq!(place, "find(x ?? 0)");
        error.message.clone()
    };
    let of_map = message(&format!("[1].map {{ {block}"));
    let of_update = message(&format!("Hits.update(\"a\") {{ {block}"));
    assert_eq!(of_update, of_map);
    for code in [
        "try Hits.update(\"a\") { ",
        "Hits.update(\"a\") { ",
        "Hits.update!(\"a\") { ",
    ] {
        check_ok(&format!(
            "{TABLES}{find}def go : Int raises Missing\n  {code}{block}\nend"
        ));
    }
    check_ok(&format!(
        "{TABLES}{find}n = Hits.update(\"a\") {{ {block} rescue 0"
    ));
}

#[test]
fn table_in_the_block_of_update() {
    for code in [
        "puts Hits[\"b\"]",
        "Hits[\"b\"] = 1",
        "puts Hits.size",
        "Hits.update(\"b\") { |n| 2 }",
    ] {
        check_block_error(code, "Hits", &["shared table `Hits`"]);
    }
    check_block_error("puts Names[\"a\"]", "Names", &["shared table `Names`"]);
}

#[test]
fn actor_in_the_block_of_update() {
    let actor = "actor `Counter`";
    check_block_error("counter.add", "counter.add", &["calls", actor]);
    check_block_error("Counter.spawn", "Counter.spawn", &["starts", actor]);
    check_block_error("counter.async.add", "counter.async.add", &["calls", actor]);
    let within = "counter.within(1.seconds).add";
    check_block_error(within, within, &["calls", actor]);
    check_block_error("waiting.await", "waiting.await", &["waits for an actor"]);
    let publish = "Events.publish(Paid.new(id: 1))";
    check_block_error(publish, publish, &["publishes an event"]);
}

#[test]
fn input_in_the_block_of_update() {
    check_block_error("gets rescue nil", "gets", &["`gets`"]);
}

#[test]
fn function_in_the_block_of_update() {
    let words = &["`save` calls `store`", "shared table `Names`"];
    check_block_error("save(1)", "save(1)", words);
    check_block_error(
        "store(1)",
        "store(1)",
        &["`store` uses shared table `Names`"],
    );
}

#[test]
fn block_in_the_block_of_update() {
    let code = "[1].each { |n| puts Names[\"a\"] }";
    check_block_error(code, "Names", &["it uses shared table `Names`"]);
}

/// `invariant` is checked after `new`, after a method and after a change of a field.
#[test]
fn invariant_in_the_block_of_update() {
    let class = "shared Names : Table(String, Int)\nclass Cart\n  writable n : Int\n  invariant n < (Names.size + 9)\n  \
                 def add : Int\n    self.n += 1\n  end\nend\n\
                 class Own\n  n : Int\n  invariant n < Names.size\n  def self.new(x : Int) : Own\n    \
                 super(n: x)\n  end\nend\n\
                 def make : Int\n  Cart.new(n: 1).n\nend\n\
                 def add(cart : Cart) : Int\n  Hits.update(\"a\") { |old| cart.add }\nend\n\
                 cart = Cart.new(n: 1)\n";
    let block = |code: &str| format!("{class}Hits.update(\"a\") do |old|\n  {code}\n  1\nend");
    let full = |code: &str| format!("{TABLES}{}", block(code));
    let words = &["`update`", "`Cart.invariant` uses shared table `Names`"];
    check_error(&block("Cart.new(n: 1)"), "Cart.new(n: 1)", words);
    check_error(&block("cart.add"), "cart.add", words);
    check_error(&block("cart.n = 2"), "cart.n", words);
    let words = &["`make` calls `Cart.invariant`", "shared table `Names`"];
    check_error(&block("make"), "make", words);
    let words = &["`Own.new` calls `Own.invariant`"];
    check_error(&block("Own.new(1)"), "Own.new(1)", words);
    // Reading a field checks nothing.
    check_ok(&full("cart.n"));
    // A method of the cart can be running here: only the interpreter knows.
    check_ok(&full("[1].each { |i| cart.add }"));
    let inside = "shared Names : Table(String, Int)\nclass Box\n  n : Int\n  invariant n < Names.size + 9\n  def one : Int\n    1\n  end\n  \
                  def go : Int\n    Hits.update(\"a\") { |old| one + self.one }\n  end\nend";
    check_ok(&format!("{TABLES}{inside}"));
}

#[test]
fn lambda_right_in_update() {
    let code = "Hits.update(\"a\", &->(old : Int?) { Hits.size })";
    check_error(code, "Hits", &["`update`", "shared table `Hits`"]);
}

#[test]
fn own_actor_in_the_block_of_update() {
    check_ok(&format!(
        "{TABLES}actor Shop\n  count : Int = 0\n  def add(n : Int) : Int\n    self.count += n\n  \
         end\n  def go : Int\n    Hits.update(\"a\") {{ |old| add(count) + self.add(1) }}\n  end\n\
         end"
    ));
}

#[test]
fn update_in_a_contract() {
    let place = "Hits.update(\"a\") { |old| 1 }";
    let code = format!("def f(n : Int) : Int\n  requires {place} == 1\n  n\nend");
    check_error(&code, place, &["`requires` must change nothing", "`Hits`"]);
}
