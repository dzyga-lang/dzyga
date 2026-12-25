//! `update` of a shared table: reads and writes a key as one operation.

use dzyga_interp::Stop;

mod common;
#[path = "common/time.rs"]
mod time;

use common::{
    check, check_dynamic, check_dynamic_panic, check_exit, dynamic, execute, launch_program,
};

const HITS: &str = "shared Hits : Table(String, Int)\n";
const TAGS: &str = "shared Tags : Table(String, Array(String))\n";

const COUNTER: &str = "actor Counter
  def add(key : String) : Int
    Hits.update(key) { |old| (old ?? 0) + 1 }
  end
end
";

#[track_caller]
fn check_hits(code: &str, output: &str) {
    check(&format!("{HITS}{code}"), output);
}

/// The same in a usual file and in a dynamic one.
#[track_caller]
fn check_both(source: &str, output: &str) {
    check(source, output);
    check_dynamic(source, output);
}

/// The program prints this and stops with an error, its text has these words.
#[track_caller]
fn check_stops(source: &str, output: &str, words: &[&str]) {
    let (out, stop) = execute(source);
    let (_, message) = stop.unwrap_or_else(|| panic!("{source}\n{out}"));
    assert_eq!(out, output, "{source}\n{message}");
    for word in words {
        assert!(message.contains(word), "{source}\n{message}");
    }
}

// The new value

#[test]
fn counter() {
    check_both(
        &format!(
            "{HITS}(1..2).each {{ |i| puts Hits.update(\"a\") {{ |old| (old ?? 0) + 1 }} }}\n\
             puts Hits[\"a\"], Hits.size"
        ),
        "1\n2\n2\n1\n",
    );
}

#[test]
fn many_actors() {
    let code = "actors = (1..10).map { |i| Counter.spawn }\n\
                all = (1..100).flat_map { |i| actors.map { |a| a.async.add(\"a\") } }\n\
                all.each { |one| one.await }\nputs Hits[\"a\"]";
    check(&format!("{HITS}{COUNTER}{code}"), "1000\n");
}

/// Nobody waits for the answers one by one, so the actors take turns on their own.
#[test]
fn many_actors_with_reads_between() {
    let source = format!(
        "{HITS}actor Worker\n  def work : Int\n    (1..100).each do |i|\n      \
         Hits.update(\"a\") {{ |old| (old ?? 0) + 1 }}\n      Hits.update(\"b\") do |old|\n        \
         sum = old ?? 0\n        (1..20).each {{ |j| sum += 1 }}\n        sum\n      end\n    end\n    1\n  \
         end\nend\nall = (1..10).map {{ |i| Worker.spawn.async.work }}\n\
         all.each {{ |one| one.await }}\nputs Hits[\"a\"], Hits[\"b\"]"
    );
    check(&source, "1000\n20000\n");
}

#[test]
fn numbers_and_symbols() {
    check_both(
        "enum State\n  ready\n  done\nend\nshared Prices : Table(String, Float)\n\
         shared States : Table(Int, State)\nputs Prices.update(\"a\") { |old| 2 }\n\
         States.update(1) { |old| :ready }\nputs Prices[\"a\"], States[1] == State.ready",
        "2.0\n2.0\ntrue\n",
    );
}

#[test]
fn value_that_can_be_nil() {
    check_both(
        "shared Notes : Table(String, String?)\nNotes.update(\"a\") { |old| nil }\n\
         puts Notes.key?(\"a\"), Notes[\"a\"] == nil",
        "true\ntrue\n",
    );
}

#[test]
fn lambda_and_passed_block() {
    check_hits(
        "add = ->(old : Int?) { (old ?? 0) + 1 }\nputs Hits.update(\"a\", &add)\n\
         def change(key : String, &block : (Int?) -> Int) : Int\n  Hits.update(key, &block)\nend\n\
         puts change(\"a\") { |old| (old ?? 0) + 10 }, Hits[\"a\"]",
        "1\n11\n11\n",
    );
}

#[test]
fn usual_hash_has_no_update() {
    let code = "h = {\"a\" => 1}\nh.update(\"a\") { |old| 1 }";
    check_dynamic_panic(code, "h.update(\"a\") { |old| 1 }", &["`update`", "Hash"]);
}

#[test]
fn table_in_a_module() {
    check(
        "module Shop\n  shared Stock : Table(String, Int)\n  def add : Int\n    \
         Stock.update(\"a\") { |old| (old ?? 0) + 1 }\n  end\nend\nShop.add\n\
         puts Shop::Stock.update(\"a\") { |old| (old ?? 0) * 10 }",
        "10\n",
    );
}

// Copies and outer variables

#[test]
fn changed_copy() {
    check(
        &format!(
            "{TAGS}Tags[\"a\"] = [\"x\"]\nnew = Tags.update(\"a\") do |old|\n  list = old ?? []\n  \
             list << \"y\"\n  list\nend\nnew << \"z\"\nputs Tags[\"a\"], new"
        ),
        "[\"x\", \"y\"]\n[\"x\", \"y\", \"z\"]\n",
    );
}

#[test]
fn outer_variables() {
    check_hits(
        "Hits[\"a\"] = 5\nstep = 2\nbefore = 0\nHits.update(\"a\") do |old|\n  before = old ?? 0\n  \
         before + step\nend\nputs before, Hits[\"a\"]",
        "5\n7\n",
    );
}

#[test]
fn key_changed_in_the_block() {
    let source = "class User\n  writable id : Int\n  def ==(other : User) : Bool\n    id == other.id\n  \
                  end\n  def hash : Int\n    id.hash\n  end\nend\nshared Hits : Table(User, Int)\n\
                  user = User.new(id: 1)\nHits.update(user) do |old|\n  user.id = 2\n  (old ?? 0) + 1\n\
                  end\nputs Hits[User.new(id: 1)] ?? 0, Hits[User.new(id: 2)] ?? 0\n\
                  Hits.update(User.new(id: 1)) { |old| (old ?? 0) + 1 }\n\
                  puts Hits[User.new(id: 1)] ?? 0, Hits.size";
    check_both(source, "1\n0\n2\n1\n");
}

// The block did not get to the end

#[test]
fn error_in_the_block() {
    check(
        &format!(
            "{TAGS}error Bad
end
def change : Int raises Bad
  try Tags.update(\"a\") do |old|
    list = old ?? []
    list << \"y\"
    raise Bad if list.size > 1
    list
  end
  1
end
Tags[\"a\"] = [\"x\"]
puts (change rescue 0)
puts Tags[\"a\"]
Tags.update(\"a\") {{ |old| [\"z\"] }}
puts Tags[\"a\"]"
        ),
        "0\n[\"x\"]\n[\"z\"]\n",
    );
}

#[test]
fn next_break_and_return() {
    let source = "Hits[\"a\"] = 1\nHits.update(\"a\") do |old|\n  next 5 if old == 1\n  0\nend\n\
                  puts Hits[\"a\"]\nputs Hits.update(\"a\") { |old| break 7 }\nputs Hits[\"a\"]\n\
                  def change : Bool\n  Hits.update(\"a\") { |old| return false }\n  true\nend\n\
                  puts change, Hits[\"a\"]\nputs Hits.update(\"a\") { |old| (old ?? 0) + 1 }";
    check_hits(source, "5\n7\n5\nfalse\n5\n6\n");
}

#[test]
fn exit_in_the_block() {
    check_exit(
        &format!(
            "{HITS}actor Shop\n  def on_stop\n    puts Hits[\"a\"] ?? 0\n    \
             puts Hits.update(\"a\") {{ |old| (old ?? 0) + 1 }}\n  end\n  def go : Int\n    1\n  end\nend\n\
             Shop.spawn.go\nHits[\"a\"] = 1\nHits.update(\"a\") do |old|\n  exit 3\n  5\nend"
        ),
        "1\n2\n",
        3,
    );
}

#[test]
fn actor_is_down() {
    let source = format!(
        "{HITS}actor Shop\n  def go(n : Int) : Int\n    Hits.update(\"a\") {{ |old| 1 / n }}\n  end\nend\n\
         Hits[\"a\"] = 4\nputs (Shop.spawn.go(0) rescue 0)\n\
         puts Hits.update(\"a\") {{ |old| (old ?? 0) + 1 }}, Hits[\"a\"]"
    );
    check(&source, "0\n5\n5\n");
}

#[test]
fn lambda_in_the_value() {
    check_stops(
        "class Rule\n  writable run : ((Int) -> Int)? = nil\n  writable n : Int = 1\nend\n\
         shared Rules : Table(String, Rule)\nRules[\"a\"] = Rule.new\nbegin\n  \
         Rules.update(\"a\") { |old| Rule.new(n: 2, run: ->(x : Int) { x + 1 }) }\nfinally\n  \
         puts Rules[\"a\"]?.n\nend",
        "1\n",
        &["not supported yet", "lambda"],
    );
}

// What the block cannot do

#[test]
fn own_actor() {
    check_both(
        &format!(
            "{HITS}actor Shop\n  count : Int = 5\n  def add(n : Int) : Int\n    self.count += n\n  end\n  \
             def go : Int\n    Hits.update(\"a\") {{ |old| add(count) + self.add(1) }}\n  end\n  \
             def count : Int\n    count\n  end\nend\nshop = Shop.spawn\nputs shop.go, shop.count, Hits[\"a\"]"
        ),
        "21\n11\n21\n",
    );
}

#[test]
fn value_that_was_read_before() {
    check_hits(
        "shared Names : Table(String, Int)\nNames[\"a\"] = 3\nn = Names[\"a\"] ?? 0\n\
         puts Hits.update(\"a\") { |old| n + 1 }",
        "4\n",
    );
}

const CASES: [(&str, &str); 7] = [
    ("Hits[\"a\"] ?? 0", "shared table `Hits`"),
    ("Hits.update(\"b\") { |n| 1 }", "shared table `Hits`"),
    ("counter.add(\"b\")", "calls actor `Counter`"),
    ("counter.async.add(\"b\")\n  1", "calls actor `Counter`"),
    ("Counter.spawn\n  1", "starts actor `Counter`"),
    ("Events.publish(Paid.new(id: 1))\n  1", "publishes an event"),
    (
        "begin\n    gets\n  rescue InputError\n    nil\n  end\n  1",
        "calls `gets`",
    ),
];

const START: &str = "struct Paid\n  id : Int\nend\ncounter = Counter.spawn\nHits[\"a\"] = 1\n";
const SHOW: &str = "finally\n  puts Hits[\"a\"], Hits.size\nend";

#[test]
fn banned_in_a_lambda() {
    for (code, word) in CASES {
        let source = format!(
            "{HITS}{COUNTER}{START}run = ->() do\n  {code}\nend\nbegin\n  \
             Hits.update(\"a\") {{ |old| run.call }}\n{SHOW}"
        );
        check_stops(&source, "1\n1\n", &["CallError: ", "`update`", word]);
    }
}

#[test]
fn banned_in_a_dynamic_file() {
    let wait = ("waiting.await", "waits for an actor");
    for (code, word) in CASES.into_iter().chain([wait]) {
        let source = format!(
            "# dynamic\n{HITS}{COUNTER}{START}def id(x) : Dynamic\n  x\nend\ncounter = id(counter)\n\
             waiting = id(counter.async.add(\"c\"))\nHits[\"d\"] = 1\nbegin\n  \
             Hits.update(\"a\") do |old|\n  {code}\nend\nfinally\n  puts Hits[\"a\"]\nend"
        );
        // What is seen in the types is an error before the run in a dynamic file too.
        let (out, program) = (&mut Vec::new(), dynamic(&source));
        let (input, errors) = (&mut std::io::empty(), &mut std::io::sink());
        let stop = launch_program(&program, &source, &[], input, out, errors);
        let Some(Stop::Panic(error)) = stop else {
            panic!("{source}\n{stop:?}");
        };
        for word in ["`update`", word] {
            assert!(error.message.contains(word), "{source}\n{}", error.message);
        }
        assert_eq!(out, b"1\n", "{source}");
    }
}

/// Such code can be written far from the block, so it is not an error before the run. The same about
/// a constant of another file is in `project.rs`.
#[test]
fn value_that_is_first_needed_in_the_block() {
    let words = &["`update`", "shared table `Hits`"];
    let lazy = "class Page\n  lazy size : Int = Hits.size\nend\npage = Page.new\nbegin\n  \
                Hits.update(\"a\") { |old| page.size }\nfinally\n  puts Hits.size, page.size\nend";
    check_stops(&format!("{HITS}{lazy}"), "0\n0\n", words);
}

#[test]
fn single_actor_and_pool() {
    let one = "single actor One\n  n : Int = 0\n  def on_start\n    puts \"one\"\n    self.n = 5\n  \
               end\n  def get : Int\n    n\n  end\nend\n";
    let many = "actor Many\n  def get : Int\n    7\n  end\nend\nsupervisor Root\n  \
                pool Many, size: 2\nend\n";
    let run = |actor: &str, call: &str| {
        format!(
            "{HITS}{actor}run = ->() {{ {call} }}\nbegin\n  \
             Hits.update(\"a\") {{ |old| run.call }}\nfinally\n  puts Hits.size\n  puts {call}\nend"
        )
    };
    let words = &["`update`", "calls actor `One`"];
    check_stops(&run(one, "One.get"), "one\n0\n5\n", words);
    let words = &["`update`", "calls actor `Many`"];
    check_stops(&run(many, "Many.get"), "0\n7\n", words);
}

#[test]
fn keyed_actor() {
    let source = format!(
        "{HITS}actor Wallet\n  key id : Int\n  def get : Int\n    id\n  end\nend\n\
         run = ->() {{ Wallet.at(5).get }}\nbegin\n  Hits.update(\"a\") {{ |old| run.call }}\n\
         finally\n  puts Hits.size, Wallet.at(5).get\nend"
    );
    check_stops(&source, "0\n5\n", &["`update`", "actor `Wallet`"]);
}

/// The table is free again after a ban, a caught error and `break`.
#[test]
fn table_is_free_after_the_block() {
    check(
        &format!(
            "{HITS}{COUNTER}counter = Counter.spawn
actor Bad
  def ban : Int
    run = ->() {{ Hits.size }}
    Hits.update(\"a\") {{ |old| run.call }}
  end
end
puts (Bad.spawn.ban rescue -1)
puts counter.add(\"a\"), Hits[\"a\"]
Hits.update(\"a\") {{ |old| break 1 }}
puts counter.add(\"a\"), Hits.size"
        ),
        "-1\n1\n1\n2\n1\n",
    );
}

/// A ban is an ordinary error of the code: `rescue` catches it inside the block and outside.
#[test]
fn ban_can_be_caught() {
    check_both(
        &format!(
            "{HITS}size = ->() {{ Hits.size }}\n\
             puts Hits.update(\"a\") {{ |old| size.call rescue 5 }}, Hits[\"a\"]\n\
             begin\n  Hits.update(\"a\") {{ |old| size.call }}\nrescue e : CallError\n  \
             puts \"caught\", Hits[\"a\"]\nend\n\
             puts Hits.update(\"a\") {{ |old| (old ?? 0) + 1 }}"
        ),
        "5\n5\ncaught\n5\n6\n",
    );
}

/// `within`, a block in the lambda and a lambda in the lambda.
#[test]
fn other_kinds_of_calls() {
    for (code, word) in [
        (
            "counter.within(1.seconds).add(\"b\")",
            "calls actor `Counter`",
        ),
        (
            "[counter].each { |one| one.add(\"b\") }\n  1",
            "calls actor `Counter`",
        ),
        ("->() { counter.add(\"b\") }.call", "calls actor `Counter`"),
    ] {
        let source = format!(
            "{HITS}{COUNTER}{START}run = ->() do\n  {code}\nend\nbegin\n  \
             Hits.update(\"a\") {{ |old| run.call }}\n{SHOW}"
        );
        check_stops(&source, "1\n1\n", &["CallError: ", "`update`", word]);
    }
}

// Dynamic files

#[test]
fn wrong_update_in_a_dynamic_file() {
    let code = "Hits.update(\"a\") { |old| \"x\" }";
    let words = &["`Table(String, Int)`", "expected Int, got String"];
    check_dynamic_panic(&format!("{HITS}{code}"), code, words);
    let code = "Hits.update(5) { |old| 1 }";
    let words = &["`Table(String, Int)`", "expected String, got Int"];
    check_dynamic_panic(&format!("{HITS}{code}"), code, words);
    for code in [
        "Hits.update(\"a\") { |old| \"x\" }",
        "Hits.update(5) { |old| puts \"no\" }",
    ] {
        let source = format!(
            "# dynamic\n{HITS}Hits[\"a\"] = 1\nbegin\n  {code}\nfinally\n  puts Hits[\"a\"], Hits.size\nend"
        );
        check_stops(&source, "1\n1\n", &["`Table(String, Int)`"]);
    }
}

#[test]
fn block_with_other_parameters() {
    let source = format!(
        "# dynamic\n{HITS}def run(block)\n  Hits.update(\"a\", &block)\nend\n\
         run(->(a, b) {{ 1 }})"
    );
    check_stops(&source, "", &["`update`", "parameters: 1, got: 2"]);
}

// Time

/// The clock goes on when the program prints `pass 2`.
const SLOW: &str = "actor Slow
  def add : Int
    Hits.update(\"a\") do |old|
      puts \"pass 2\"
      (old ?? 0) + 1
    end
  end
end
actor Shop
  slow : Slow
  def add : Int
    slow.add
  end
end
";

#[test]
fn time_is_over_in_the_block() {
    let source = |call: &str| {
        format!(
            "{HITS}{SLOW}slow = Slow.spawn\nshop = Shop.spawn(slow:)\nbegin\n  puts {call}\n\
             rescue ActorTimeout\n  puts \"late\"\nend\n\
             puts Hits.update(\"a\") {{ |old| (old ?? 0) + 10 }}\nputs slow.add\nputs Hits[\"a\"]"
        )
    };
    for call in ["slow.within(1.seconds).add", "shop.within(1.seconds).add"] {
        time::check(&source(call), "", "2 late, 2 11, 4 12, 4 12");
    }
}
