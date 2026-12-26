//! Shared tables: reading, writing, copies and how long the data lives.

use dzyga_interp::{Sequences, TestEnv, run_test};
use dzyga_ir::lower_tests;
use dzyga_syntax::{Sources, parse};

mod common;

use common::{check, check_dynamic, check_dynamic_panic, execute};

const HITS: &str = "shared Hits : Table(String, Int)\n";

const USERS: &str = "class User
  writable name : String = \"Anna\"
  writable tags : Array(String) = []
  writable after : User? = nil
end
shared Sessions : Table(String, User)
";

const KEYS: &str = "class User
  writable id : Int
  def ==(other : User) : Bool
    id == other.id
  end
  def hash : Int
    id.hash
  end
end
shared Hits : Table(User, Int)
";

const COUNTER: &str = "actor Counter
  count : Int = 0
  def add : Int
    count += 1
    count
  end
end
";

#[track_caller]
fn check_hits(code: &str, output: &str) {
    check(&format!("{HITS}{code}"), output);
}

#[track_caller]
fn check_users(code: &str, output: &str) {
    check(&format!("{USERS}{code}"), output);
}

/// The program stops with a `panic`, its text has these words.
#[track_caller]
fn check_stops(source: &str, output: &str, words: &[&str]) {
    let (out, stop) = execute(source);
    let (_, message) = stop.unwrap_or_else(|| panic!("{source}\n{out}"));
    assert_eq!(out, output, "{source}\n{message}");
    let name = message.split(": ").next().unwrap();
    assert!(name.ends_with("Error") || name == "ActorDown", "{message}");
    for word in words {
        assert!(message.contains(word), "{message}");
    }
}

// Declaration

#[test]
fn above_the_declaration() {
    check(
        "def note\n  Hits[\"a\"] = 1\nend\nnote\nshared Hits : Table(String, Int)\n\
         puts Hits[\"a\"] ?? 0",
        "1\n",
    );
}

#[test]
fn in_a_module() {
    check(
        "module Shop\n  shared Carts : Table(String, Int)\n  def fill\n    Carts[\"a\"] = 5\n  \
         end\nend\nShop.fill\nputs Shop::Carts[\"a\"]\nputs Shop::Carts.size",
        "5\n1\n",
    );
}

#[test]
fn own_type_table() {
    check_hits(
        "struct Table\n  x : Int\nend\nHits[\"a\"] = Table.new(x: 3).x\nputs Hits[\"a\"]",
        "3\n",
    );
}

#[test]
fn word_shared_is_an_ordinary_name() {
    check("shared = 1\nputs shared", "1\n");
}

// Keys

#[test]
fn object_with_its_own_equality() {
    let code = "a = User.new(id: 1)\nHits[a] = 1\nputs Hits[User.new(id: 1)]\n\
                puts Hits[User.new(id: 2)] ?? 0";
    check(&format!("{KEYS}{code}"), "1\n0\n");
}

#[test]
fn key_changed_after_the_write() {
    let code = "user = User.new(id: 1)\nHits[user] = 1\nuser.id = 2\n\
                puts Hits[User.new(id: 1)] ?? 0, Hits[user] ?? 0";
    check(&format!("{KEYS}{code}"), "1\n0\n");
}

#[test]
fn actor_as_a_key() {
    let code = "shared Hits : Table(Counter, Int)\na = Counter.spawn\nHits[a] = 7\n\
                puts Hits[a] ?? 0, Hits[Counter.spawn] ?? 0";
    check(&format!("{COUNTER}{code}"), "7\n0\n");
}

// Reading and writing

#[test]
fn key_is_there_or_not() {
    check_hits(
        "Hits[\"a\"] = 1\nHits[\"a\"] = 2\nputs Hits[\"a\"] ?? 0, Hits[\"b\"] ?? 0, Hits.size",
        "2\n0\n1\n",
    );
}

#[test]
fn numbers_and_symbols() {
    let source = "enum State\n  ready\n  done\nend\nshared Prices : Table(String, Float)\n\
                  shared States : Table(Int, State)\nPrices[\"a\"] = 2\nStates[1] = :ready\n\
                  puts Prices[\"a\"], States[1] == State.ready";
    check(source, "2.0\ntrue\n");
    check_dynamic(source, "2.0\ntrue\n");
}

#[test]
fn value_of_a_write() {
    check_hits("def f : Int\n  Hits[\"a\"] = 5\nend\nputs f", "5\n");
}

// Copies

#[test]
fn changed_after_the_write() {
    check_users(
        "user = User.new\nSessions[\"a\"] = user\nuser.name = \"Boris\"\nuser.tags << \"x\"\n\
         puts Sessions[\"a\"]?.name, Sessions[\"a\"]?.tags",
        "Anna\n[]\n",
    );
}

#[test]
fn changed_after_the_read() {
    let read = "user = Sessions[\"a\"]\nif user\n  user.name = \"Boris\"\n  user.tags << \"x\"\n";
    let show = "end\nputs Sessions[\"a\"]?.name, Sessions[\"a\"]?.tags";
    let start = "Sessions[\"a\"] = User.new\n";
    check_users(&format!("{start}{read}{show}"), "Anna\n[]\n");
    check_users(
        &format!("{start}{read}  Sessions[\"a\"] = user\n{show}"),
        "Boris\n[\"x\"]\n",
    );
}

#[test]
fn structs_are_copied() {
    check(
        "struct Point\n  x : Int\nend\nshared Points : Table(String, Point)\n\
         a = Point.new(x: 1)\nPoints[\"a\"] = a\na.x = 2\nputs Points[\"a\"]?.x\n\
         b = Points[\"a\"]\nif b\n  b.x = 3\n  puts b.x\nend\nputs Points[\"a\"]?.x",
        "1\n3\n1\n",
    );
}

#[test]
fn object_inside_itself() {
    check_users(
        "user = User.new\nuser.after = user\nSessions[\"a\"] = user\ncopy = Sessions[\"a\"]\n\
         puts copy?.after == copy, copy == user",
        "true\nfalse\n",
    );
}

#[test]
fn actor_stays_the_same() {
    check(
        &format!(
            "{COUNTER}shared Counters : Table(String, Counter)\na = Counter.spawn\n\
             Counters[\"a\"] = a\nCounters[\"a\"]?.add\nCounters[\"a\"]?.add\nputs a.add"
        ),
        "3\n",
    );
}

#[test]
fn lambda_in_an_object() {
    check_stops(
        "class Rule\n  writable run : ((Int) -> Int)? = nil\n  writable n : Int = 1\nend\n\
         shared Rules : Table(String, Rule)\nRules[\"a\"] = Rule.new\n\
         rule = Rule.new(n: 2, run: ->(x : Int) { x + 1 })\n\
         begin\n  Rules[\"a\"] = rule\nfinally\n  puts Rules[\"a\"]?.n\nend",
        "1\n",
        &["not supported yet", "lambda"],
    );
}

// Methods

#[test]
fn size_key_and_delete() {
    check_hits(
        "Hits[\"a\"] = 1\nHits[\"b\"] = 2\nputs Hits.size, Hits.empty?, Hits.key?(\"a\")\n\
         puts Hits.delete(\"a\") ?? 0, Hits.delete(\"a\") ?? 0, Hits.key?(\"a\")",
        "2\nfalse\ntrue\n1\n0\nfalse\n",
    );
}

#[test]
fn keys_and_values() {
    check_users(
        "Sessions[\"b\"] = User.new(name: \"B\")\nSessions[\"a\"] = User.new(name: \"A\")\n\
         for key in Sessions.keys\n  puts key, Sessions[key]?.name\nend\n\
         for user in Sessions.values\n  user.name = \"C\"\n  user.tags << \"x\"\nend\n\
         puts Sessions.values.map { |user| user.name }, Sessions[\"a\"]?.tags",
        "b\nB\na\nA\n[\"B\", \"A\"]\n[]\n",
    );
}

#[test]
fn delete_while_going_over_the_keys() {
    check_hits(
        "Hits[\"a\"] = 1\nHits[\"b\"] = 2\nfor key in Hits.keys\n  Hits.delete(key)\nend\n\
         puts Hits.empty?",
        "true\n",
    );
}

// One key, one operation

#[test]
fn write_from_the_hash_of_a_key() {
    check_stops(
        "class Bad\n  n : Int\n  def ==(other : Bad) : Bool\n    n == other.n\n  end\n  \
         def hash : Int\n    Hits[Bad.new(n: n + 1)] = 1 if n < 3\n    n\n  end\nend\n\
         shared Hits : Table(Bad, Int)\nHits[Bad.new(n: 1)] = 1",
        "",
        &["`Table`"],
    );
}

#[test]
fn another_actor_between_two_operations() {
    check(
        "shared Hits : Table(String, Int)\nactor Writer\n  def write\n    Hits[\"a\"] = 10\n  end\n\
         end\ndef twice(writer : Writer)\n  puts Hits[\"a\"] ?? 0\n  writer.write\n  \
         puts Hits[\"a\"] ?? 0\nend\nHits[\"a\"] = 1\ntwice(Writer.spawn)",
        "1\n10\n",
    );
}

// How long it lives

#[test]
fn two_actors() {
    check_hits(
        "actor Writer\n  def write\n    Hits[\"a\"] = 1\n  end\nend\nactor Reader\n  \
         def read : Int\n    Hits[\"a\"] ?? 0\n  end\nend\nWriter.spawn.write\nputs Reader.spawn.read",
        "1\n",
    );
}

#[test]
fn actor_is_down() {
    check_stops(
        &format!(
            "{HITS}actor Writer\n  def write(n : Int) : Int\n    Hits[\"a\"] = 1\n    1 / n\n  \
             end\nend\nbegin\n  Writer.spawn.write(0)\nfinally\n  puts Hits[\"a\"] ?? 0\nend"
        ),
        "1\n",
        &["zero"],
    );
}

#[test]
fn each_test_has_an_empty_table() {
    let test = "  assert Hits.size == 1\n  Hits[\"b\"] = 2\nend\n";
    let source = format!(
        "{HITS}test_setup do\n  before do\n    Hits[\"a\"] = 1\n  end\nend\n\
         test \"one\" do\n{test}test \"two\" do\n{test}"
    );
    let program = lower_tests(&parse(&source).unwrap()).program.unwrap();
    assert_eq!(program.tests.len(), 2);
    for test in 0..2 {
        let mut failures = Vec::new();
        let env = TestEnv {
            settings: &dzyga_interp::Settings::default(),
            sequences: &mut Sequences::default(),
            sources: &Sources::one("a.dzg", &source),
            out: &mut Vec::new(),
            errors: &mut std::io::sink(),
            failed: &mut |error| {
                failures.push(error.message);
                Ok(())
            },
        };
        run_test(&program, test, env).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
    }
}

// Dynamic files

#[test]
fn wrong_write_in_a_dynamic_file() {
    let words = &["`Table(String, Int)`", "expected Int, got String"];
    let source = format!("{HITS}Hits[\"a\"] = \"x\"");
    check_dynamic_panic(&source, "Hits[\"a\"]", words);
    let words = &["`Table(String, Int)`", "expected String, got Int"];
    check_dynamic_panic(&format!("{HITS}Hits[5] = 1"), "Hits[5]", words);
}

#[test]
fn table_after_a_wrong_write() {
    let source = format!(
        "# dynamic\n{HITS}Hits[\"a\"] = 1\nbegin\n  Hits[\"a\"] = \"x\"\nfinally\n  \
         puts Hits[\"a\"], Hits.size\nend"
    );
    check_stops(&source, "1\n1\n", &["`Table(String, Int)`"]);
}

#[test]
fn key_of_another_type_in_a_dynamic_file() {
    let source = format!("{HITS}Hits[\"a\"] = 1\nputs Hits[5]");
    check_dynamic_panic(&source, "Hits[5]", &["Table", "Int"]);
    check_dynamic(&format!("{HITS}puts Hits[5] ?? 0"), "0\n");
}

// Conditions that must change nothing

#[test]
fn reads_in_a_contract_and_a_branch() {
    check_hits(
        "def f(n : Int) : Int\n  requires (Hits[\"a\"] ?? 0) < 5\n  requires !Hits.key?(\"b\")\n  \
         requires Hits.keys.size == 0\n  n\nend\nputs f(1)\ncase 1\nin 1 if Hits[\"a\"] == nil then \
         puts \"x\"\nin _ then puts \"y\"\nend",
        "1\nx\n",
    );
}
