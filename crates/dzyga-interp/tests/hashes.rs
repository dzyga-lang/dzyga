//! `Hash`: creating, reading and writing by key, methods, iteration, printing and comparing.

mod common;

use common::{check, check_dynamic, check_panic, execute};

const AGES: &str = "ages = {\"Anya\" => 30, \"Boris\" => 25}\n";

const POINT: &str = "struct Point
  x : Int
  y : Int
  def move(n : Int)
    self.x += n
  end
end
points = {\"a\" => Point.new(x: 1, y: 2)}
";

/// Own `==` and `hash` by `id`.
const USER: &str = "class User
  writable id : Int
  def ==(other : User) : Bool
    id == other.id
  end
  def hash : Int
    id.hash
  end
end
";

#[track_caller]
fn check_ages(code: &str, expected: &str) {
    check(&format!("{AGES}{code}"), expected);
}

#[track_caller]
fn check_ages_panic(code: &str, place: &str, message: &str) {
    check_panic(&format!("{AGES}{code}"), place, message);
}

// Creating

#[test]
fn size() {
    check(
        "counts : Hash(String, Int) = {}
puts({\"Anya\" => 30, \"Boris\" => 25}.size)
puts counts.size",
        "2\n0\n",
    );
}

#[test]
fn repeated_key() {
    check(
        "puts({\"a\" => 1, \"b\" => 2, \"a\" => 3})",
        "{\"a\" => 3, \"b\" => 2}\n",
    );
}

#[test]
fn type_is_not_written() {
    check(
        "x : Hash(String, Int) = {}\nx[\"a\"] = 1\nputs x",
        "{\"a\" => 1}\n",
    );
    check_dynamic("x = {}\nx[\"a\"] = 1\nputs x", "{\"a\" => 1}\n");
}

#[test]
fn new_hash_on_every_pass() {
    check(
        "for i in 1..2
  row : Hash(String, Int) = {}
  puts row
  row[\"a\"] = i
  puts row
end",
        "{}\n{\"a\" => 1}\n{}\n{\"a\" => 2}\n",
    );
}

#[test]
fn parts_are_computed_from_left_to_right() {
    check(
        "def show(n : Int) : Int\n  puts n\n  n\nend
puts({show(1) => show(2), show(3) => show(4)})",
        "1\n2\n3\n4\n{1 => 2, 3 => 4}\n",
    );
}

// One object

#[test]
fn two_variables() {
    check(
        "a = {\"x\" => 1}\nb = a\nb[\"y\"] = 2\nputs a",
        "{\"x\" => 1, \"y\" => 2}\n",
    );
}

#[test]
fn change_in_a_function() {
    check(
        "def fill(h : Hash(String, Int))\n  h[\"new\"] = 1\nend
def same(h : Hash(String, Int)) : Hash(String, Int)\n  h\nend
h : Hash(String, Int) = {}\nfill(h)\nsame(h)[\"b\"] = 2\nputs h",
        "{\"new\" => 1, \"b\" => 2}\n",
    );
}

// Reading and writing

#[test]
fn reading() {
    check_ages(
        "puts ages[\"Anya\"] ?? 0\nputs ages[\"Vera\"] == nil\nputs ages[\"Vera\"] ?? 0",
        "30\ntrue\n0\n",
    );
}

#[test]
fn wrong_number_of_keys() {
    let message = "CallError: `Hash` takes one key in `[]`, got: 2";
    for (code, place) in [
        (
            "puts ages[\"Anya\", \"Boris\"]",
            "ages[\"Anya\", \"Boris\"]",
        ),
        ("ages[\"Anya\", \"Boris\"] = 1", "ages[\"Anya\", \"Boris\"]"),
    ] {
        check_ages_panic(code, place, message);
    }
}

#[test]
fn writing() {
    check_ages(
        "ages[\"Vera\"] = 41\nages[\"Anya\"] = 31\nputs ages",
        "{\"Anya\" => 31, \"Boris\" => 25, \"Vera\" => 41}\n",
    );
}

#[test]
fn removed_key_goes_to_the_end() {
    check(
        "h = {\"a\" => 1, \"b\" => 2}\nh.delete(\"a\")\nh[\"a\"] = 3\nputs h",
        "{\"b\" => 2, \"a\" => 3}\n",
    );
}

#[test]
fn value_of_an_assignment() {
    check_ages(
        "def f(ages : Hash(String, Int)) : Int\n  ages[\"Anya\"] = 5\nend\nputs f(ages)",
        "5\n",
    );
}

#[test]
fn many_keys_keep_the_order() {
    check(
        "h : Hash(Int, Int) = {}
for i in 0...1000
  h[i] = i * 2
end
for i in 0...1000
  h.delete(i) if i % 100 != 7
end
h[5] = 1
puts h.keys, h.values, h.size, h[907] ?? 0",
        "[7, 107, 207, 307, 407, 507, 607, 707, 807, 907, 5]
[14, 214, 414, 614, 814, 1014, 1214, 1414, 1614, 1814, 1]
11
1814
",
    );
}

// Compound assignment

#[test]
fn counter() {
    check(
        "counts : Hash(String, Int) = {}
for word in [\"yes\", \"no\", \"yes\"]
  counts[word] = (counts[word] ?? 0) + 1
end
puts counts",
        "{\"yes\" => 2, \"no\" => 1}\n",
    );
}

#[test]
fn hash_and_key_are_computed_once() {
    check(
        "def next_word : String\n  puts \"key\"\n  \"yes\"\nend
def same(h : Hash(String, Int)) : Hash(String, Int)\n  puts \"hash\"\n  h\nend
counts = {\"yes\" => 2}
counts[next_word()] = 3
same(counts)[next_word()] = 15
same(counts)[next_word()] ??= 7
puts counts",
        "key\nhash\nkey\nhash\nkey\n{\"yes\" => 15}\n",
    );
}

#[test]
fn compound_assignment_without_the_key() {
    check_panic(
        "counts : Hash(String, Int) = {}\ncounts[\"a\"] += 1",
        "counts[\"a\"] += 1",
        "TypeError: `+` does not work with `nil` and `Int`",
    );
}

#[test]
fn coalesce_assignment() {
    check(
        "def load : Int\n  puts \"load\"\n  5\nend
counts : Hash(String, Int?) = {\"yes\" => 2, \"empty\" => nil}
counts[\"no\"] ??= 0
counts[\"yes\"] ??= load()
counts[\"empty\"] ??= 1
puts counts",
        "{\"yes\" => 2, \"empty\" => 1, \"no\" => 0}\n",
    );
}

// Methods

#[test]
fn size_and_key() {
    check(
        "ages = {\"Anya\" => 31, \"Boris\" => 25, \"Vera\" => 41}
puts ages.size, ages.empty?, ages.key?(\"Boris\"), ages.key?(\"Gleb\")
empty : Hash(String, Int) = {}\nputs empty.empty?",
        "3\nfalse\ntrue\nfalse\ntrue\n",
    );
}

#[test]
fn removal() {
    check(
        "ages = {\"Anya\" => 31, \"Boris\" => 25, \"Vera\" => 41}
puts ages.delete(\"Boris\") ?? 0
puts ages.delete(\"Boris\") == nil
puts ages.keys, ages.values",
        "25\ntrue\n[\"Anya\", \"Vera\"]\n[31, 41]\n",
    );
}

#[test]
fn nil_in_a_value() {
    check(
        "h : Hash(String, Int?) = {\"a\" => nil}
puts h[\"a\"] == nil, h.key?(\"a\"), h.key?(\"b\")",
        "true\ntrue\nfalse\n",
    );
}

#[test]
fn array_of_keys_is_separate() {
    check_ages(
        "names = ages.keys\nnames << \"Gleb\"\nages.values << 5\nputs ages.size",
        "2\n",
    );
}

#[test]
fn removal_with_a_bang() {
    let source =
        "ages = {\"Anya\" => 30}\nputs ages.delete!(\"Anya\")\nputs ages.delete!(\"Anya\")";
    let (out, panic) = execute(source);
    assert_eq!(out, "30\n");
    let message = "PanicError: `delete!` got `nil` instead of a value".to_string();
    assert_eq!(panic, Some(("ages.delete!(\"Anya\")", message)));
}

#[test]
fn bang_that_changes_nothing() {
    for name in ["size", "keys", "values"] {
        let code = format!("ages.{name}!");
        let message = format!(
            "CallError: `!` after `{name}` changes nothing: the type there is not `T?`. Write `{name}`"
        );
        check_ages_panic(&code, &code, &message);
    }
}

#[test]
fn unknown_method() {
    for (code, name) in [
        ("ages.map { |name, age| age }", "map"),
        ("ages.select { |name, age| age }", "select"),
        ("ages.frst", "frst"),
        ("ages.include?(\"Anya\")", "include?"),
    ] {
        check_ages_panic(
            code,
            code,
            &format!("NoMethodError: `Hash` has no method `{name}`"),
        );
    }
}

#[test]
fn wrong_arguments() {
    for (code, message) in [
        ("ages.key?", "CallError: method `key?` takes one argument"),
        (
            "ages.key?(\"a\", \"b\")",
            "CallError: method `key?` takes one argument",
        ),
        (
            "ages.delete",
            "CallError: method `delete` takes one argument",
        ),
        (
            "ages.size(1)",
            "CallError: method `size` takes no arguments",
        ),
        (
            "ages.keys(1)",
            "CallError: method `keys` takes no arguments",
        ),
        (
            "ages.each(1) { |k, v| k }",
            "CallError: method `each` takes no arguments",
        ),
        ("ages.each", "CallError: method `each` needs a block"),
        (
            "ages.size { 1 }",
            "CallError: method `size` does not take a block",
        ),
        (
            "ages.key?(\"a\") { 1 }",
            "CallError: method `key?` does not take a block",
        ),
    ] {
        check_ages_panic(code, code, message);
    }
}

#[test]
fn push() {
    check_ages_panic(
        "ages << 5",
        "ages << 5",
        "TypeError: `<<` does not work with `Hash` and `Int`",
    );
}

// `each`

const TWO: &str = "ages = {\"Anya\" => 31, \"Vera\" => 41}\n";

#[test]
fn each_with_key_and_value() {
    check(
        &format!("{TWO}ages.each {{ |name, age| puts \"#{{name}}: #{{age}}\" }}"),
        "Anya: 31\nVera: 41\n",
    );
}

#[test]
fn result_of_each() {
    check(
        &format!("{TWO}puts ages.each {{ |_, _| nil }}"),
        "{\"Anya\" => 31, \"Vera\" => 41}\n",
    );
    check(
        &format!("{TWO}puts(ages.each {{ |_, _| break ages if ages.size > 1 }})"),
        "{\"Anya\" => 31, \"Vera\" => 41}\n",
    );
    check_dynamic(&format!("{TWO}puts ages.each {{ |_, _| break 5 }}"), "5\n");
}

#[test]
fn each_with_another_number_of_parameters() {
    for (block, given) in [
        ("{ |pair| puts pair }", 1),
        ("{ |(name, age)| puts name }", 1),
        ("{ puts 1 }", 0),
        ("{ |a, b, c| puts a }", 3),
    ] {
        let code = format!("ages.each {block}");
        let message = format!(
            "CallError: the block for `each` must have parameters: 2, got: {given}. \
             `Hash` gives a key and a value: `|key, value|`"
        );
        check_panic(&format!("{TWO}{code}"), &code, &message);
    }
}

#[test]
fn each_with_a_lambda_and_an_own_block() {
    check(
        &format!(
            "{TWO}show = ->(name : String, age : Int) {{ puts \"#{{name}} #{{age}}\" }}
ages.each(&show)
def walk(ages : Hash(String, Int), &block : (String, Int) -> nil)
  ages.each(&block)
end
walk(ages) {{ |name, age| puts \"#{{age}} #{{name}}\" }}"
        ),
        "Anya 31\nVera 41\n31 Anya\n41 Vera\n",
    );
}

#[test]
fn each_of_an_empty_hash() {
    check(
        "ages : Hash(String, Int) = {}\nputs(ages.each { |k, v| puts k })",
        "{}\n",
    );
}

#[test]
fn tuple_in_a_key() {
    check(
        "points = {(0, 1) => \"house\", (2, 3) => \"school\"}
points.each { |(x, y), title| puts \"#{x},#{y} #{title}\" }
for (x, y), title in points
  puts \"#{x} #{y} #{title}\"
end
for x, (a, b) in {5 => (6, 7)}
  puts x + a + b
end",
        "0,1 house\n2,3 school\n0 1 house\n2 3 school\n18\n",
    );
}

// `for`

#[test]
fn sum_of_values() {
    check(
        &format!("{TWO}total = 0\nfor _, age in ages\n  total += age\nend\nputs total"),
        "72\n",
    );
}

#[test]
fn for_computes_the_hash_once() {
    check(
        "def make : Hash(Int, Int)\n  puts \"make\"\n  {1 => 2, 3 => 4}\nend
for k, v in make()\n  puts k + v\nend",
        "make\n3\n7\n",
    );
}

#[test]
fn for_with_one_name() {
    let message = "TypeError: `Hash` gives a key and a value together, write `for key, value in`";
    for slot in ["pair", "(name, age)", "_"] {
        check_ages_panic(&format!("for {slot} in ages\nend"), "ages", message);
    }
}

#[test]
fn for_with_a_taken_name() {
    check(
        &format!("{TWO}age = 10\nfor _, age in ages\n  age += 1\nend\nputs age"),
        "10\n",
    );
}

#[test]
fn for_after_removals() {
    check(
        "h = {1 => 1, 2 => 2, 3 => 3, 4 => 4, 5 => 5}\nh.delete(1)\nh.delete(3)
for k, v in h\n  next if k == 4\n  puts k\nend\nh.each { |k, _| puts k }",
        "2\n5\n2\n4\n5\n",
    );
}

// The size during iteration

const WALKED: &str =
    "ChangedWhileReadError: a new key changes the size of `Hash`, but it is being iterated";
const DELETED: &str =
    "ChangedWhileReadError: `delete` changes the size of `Hash`, but it is being iterated";

#[test]
fn new_key_during_a_walk() {
    check_ages_panic(
        "ages.each { |name, _| ages[\"#{name}!\"] = 1 }",
        "ages[\"#{name}!\"]",
        WALKED,
    );
    check_ages_panic(
        "for _, _ in ages\n  ages[\"v\"] = 1\nend",
        "ages[\"v\"]",
        WALKED,
    );
}

#[test]
fn removal_during_a_walk() {
    check_ages_panic(
        "for name, _ in ages\n  ages.delete(name)\nend",
        "ages.delete(name)",
        DELETED,
    );
    check_ages_panic(
        "ages.each { |name, _| ages.delete(name) }",
        "ages.delete(name)",
        DELETED,
    );
    // There is no such key, the size does not change.
    check_ages(
        "for _, _ in ages\n  puts ages.delete(\"Vera\") == nil\nend",
        "true\ntrue\n",
    );
}

#[test]
fn replacement_during_a_walk() {
    check(
        "ages = {\"a\" => 1, \"b\" => 2}\nages.each { |k, v| ages[k] = v * 10 }\nputs ages
for k, v in ages\n  ages[k] = v + v\nend\nputs ages",
        "{\"a\" => 10, \"b\" => 20}\n{\"a\" => 20, \"b\" => 40}\n",
    );
}

#[test]
fn changes_after_any_exit() {
    for walk in [
        "ages.each { |_, _| break }",
        "ages.each { |_, _| nil }",
        "for _, _ in ages\n  break\nend",
        "for _, _ in ages\n  next\nend",
        "for _, _ in ages\nend",
        "for _, _ in ages\n  ages.each { |_, _| break }\nend",
        "def f(ages : Hash(String, Int)) : Int\n  for _, _ in ages\n    return 1\n  end\n  2\nend\nf(ages)",
        "def f(ages : Hash(String, Int)) : Int\n  ages.each { |_, _| return 1 }\n  2\nend\nf(ages)",
    ] {
        check_ages(
            &format!("{walk}\nages[\"v\"] = 1\nages.delete(\"Anya\")\nputs ages"),
            "{\"Boris\" => 25, \"v\" => 1}\n",
        );
    }
}

#[test]
fn inner_walk_does_not_unlock_the_outer() {
    check_ages_panic(
        "for name, _ in ages\n  ages.each { |_, _| break }\n  ages.delete(name)\nend",
        "ages.delete(name)",
        DELETED,
    );
}

// Printing

#[test]
fn output() {
    check(
        "puts({\"a\" => 1})\nlost : Hash(Symbol, Int?) = {:ok => nil}\nputs lost
empty : Hash(Symbol, Int) = {}\nputs empty
puts [{\"a\" => [1]}]\nputs \"#{{\"a\" => {\"b\" => 2}}}\"\nputs({1.5 => (1, \"x\")}.to_s)",
        "{\"a\" => 1}\n{:ok => nil}\n{}\n[{\"a\" => [1]}]\n{\"a\" => {\"b\" => 2}}\n{1.5 => (1, \"x\")}\n",
    );
}

#[test]
fn output_with_own_to_s() {
    check(
        "class Counter\n  def to_s : String\n    \"Clicks: 5\"\n  end\nend
counter = Counter.new\nputs({\"a\" => counter})
puts({counter => counter})",
        "{\"a\" => Clicks: 5}\n{Clicks: 5 => Clicks: 5}\n",
    );
}

#[test]
fn output_inside_an_object() {
    check(
        "class Box\n  items : Hash(Int, Int)\nend\nputs Box.new(items: {1 => 2})",
        "Box(items: {1 => 2})\n",
    );
}

// Comparing

#[test]
fn equality() {
    check(
        "puts({\"a\" => 1, \"b\" => 2} == {\"b\" => 2, \"a\" => 1})
h = {\"a\" => 1}
puts h == {\"a\" => 2}, h == {\"b\" => 1}, h == {\"a\" => 1, \"b\" => 2}, h == nil
puts h != {\"a\" => 2}, h == {\"a\" => 1.0}, h == h
none : Hash(String, Int?) = {\"b\" => nil}
puts none == {\"a\" => nil}
puts({\"a\" => {\"b\" => [1]}} == {\"a\" => {\"b\" => [1]}})
empty : Hash(String, Int) = {}
puts empty == {}
puts [h].include?({\"a\" => 1})",
        "true\nfalse\nfalse\nfalse\nfalse\ntrue\ntrue\ntrue\nfalse\ntrue\ntrue\ntrue\n",
    );
}

#[test]
fn own_equality_of_a_value() {
    check(
        &format!(
            "{USER}a = User.new(id: 1)\nb = User.new(id: 1)\nc = User.new(id: 2)
puts({{\"x\" => a}} == {{\"x\" => b}}, {{\"x\" => a}} == {{\"x\" => c}})
puts({{\"x\" => a, \"y\" => a}} == {{\"x\" => b, \"y\" => c}})"
        ),
        "true\nfalse\nfalse\n",
    );
}

#[test]
fn own_equality_of_a_key() {
    check(
        &format!(
            "{USER}a = User.new(id: 1)\nb = User.new(id: 1)\nc = User.new(id: 2)
lost : Hash(User, Int?) = {{c => nil}}
puts({{a => 1, c => 2}} == {{c => 2, b => 1}})
puts({{a => 1}} == {{b => 2}}, {{a => 1}} == {{c => 1}}, lost == {{a => nil}})
puts({{a => {{b => a}}}} == {{b => {{a => b}}}}, {{a => {{b => a}}}} == {{b => {{a => c}}}})
puts({{a => {{b => 1}}, c => {{c => 5}}}} == {{b => {{a => 1}}, c => {{c => 6}}}})
puts [{{a => 1}}, {{c => 1}}].include?({{b => 1}})
puts({{a => 1}} != {{b => 1}})"
        ),
        "true\nfalse\nfalse\nfalse\ntrue\nfalse\nfalse\ntrue\nfalse\n",
    );
}

#[test]
fn comparison_with_another_type() {
    for (code, message) in [
        (
            "{\"a\" => 1} == [1]",
            "TypeError: `==` does not work with `Hash` and `Array`",
        ),
        (
            "{\"a\" => 1} < {\"a\" => 2}",
            "TypeError: `<` does not work with `Hash` and `Hash`",
        ),
        (
            "{1 => 1} == Set[1]",
            "TypeError: `==` does not work with `Hash` and `Set`",
        ),
        (
            "{1 => 1} == {\"a\" => 1}",
            "TypeError: the key does not fit: `Hash` has `String`, found `Int`",
        ),
        (
            "{1 => 1} == {1 => \"a\"}",
            "TypeError: `==` does not work with `Int` and `String`",
        ),
    ] {
        check_panic(&format!("puts({code})"), code, message);
    }
}

// Structs

#[test]
fn write_to_a_field() {
    check_dynamic(
        &format!("{POINT}points[\"a\"].x = 5\npoints[\"a\"].y += 1\nputs points"),
        "{\"a\" => Point(x: 5, y: 3)}\n",
    );
}

#[test]
fn method_that_changes_a_struct() {
    check(
        &format!("{POINT}points[\"a\"]?.move(3)\nputs points[\"b\"]?.move(3) == nil\nputs points"),
        "true\n{\"a\" => Point(x: 4, y: 2)}\n",
    );
}

#[test]
fn field_without_the_key() {
    check_panic(
        &format!("{POINT}points[\"b\"].x = 5"),
        "points[\"b\"].x",
        "NoMethodError: `nil` has no field `x`",
    );
}

#[test]
fn struct_is_copied() {
    check(
        &format!(
            "{POINT}p = points[\"a\"] ?? Point.new(x: 0, y: 0)\np.x = 7
points.each {{ |_, q| q.x = 0 }}
for _, q in points\n  q.x = 0\nend
points.values[0].x = 0
points[\"b\"] = p\np.y = 9
puts points"
        ),
        "{\"a\" => Point(x: 1, y: 2), \"b\" => Point(x: 7, y: 2)}\n",
    );
}

#[test]
fn struct_with_own_keys_is_changed_in_place() {
    check(
        &format!(
            "{POINT}{USER}a = User.new(id: 1)\nh = {{a => Point.new(x: 1, y: 2)}}
h[User.new(id: 1)]?.move(4)\nq = h[a] ?? Point.new(x: 0, y: 0)\nq.x = 9\nputs h.values"
        ),
        "[Point(x: 5, y: 2)]\n",
    );
}

#[test]
fn hash_in_a_constant() {
    let constants = "POINTS = {\"a\" => Point.new(x: 0, y: 0)}
DEEP = {\"a\" => [{\"b\" => Point.new(x: 0, y: 0)}]}
";
    for (code, place, name) in [
        ("POINTS[\"a\"].x = 5", "POINTS[\"a\"].x", "POINTS"),
        ("POINTS[\"a\"].x += 5", "POINTS[\"a\"].x", "POINTS"),
        ("POINTS[\"a\"]?.move(3)", "self.x", "POINTS"),
        (
            "DEEP[\"a\"][0][\"b\"].x = 5",
            "DEEP[\"a\"][0][\"b\"].x",
            "DEEP",
        ),
    ] {
        let message = format!(
            "ReadOnlyError: field `x` of struct `Point` cannot be changed: the struct is in constant `{name}`"
        );
        check_panic(&format!("{POINT}{constants}{code}"), place, &message);
    }
    // A copy can be changed.
    check(
        &format!(
            "{POINT}{constants}p = POINTS[\"a\"] ?? Point.new(x: 1, y: 1)\np.x = 5
POINTS.each {{ |_, q| q.x = 6 }}\nputs p, POINTS"
        ),
        "Point(x: 5, y: 0)\n{\"a\" => Point(x: 0, y: 0)}\n",
    );
}

// Nesting

#[test]
fn hash_inside_itself() {
    for (code, message) in [
        ("puts a", "RecursionError: `Hash` nested too deep"),
        ("puts a == a", "RecursionError: `Hash` nested too deep"),
    ] {
        let place = code.strip_prefix("puts ").filter(|c| c.contains('='));
        check_panic(
            &format!("a = {{\"x\" => 1}}\na[\"a\"] = a\n{code}"),
            place.unwrap_or(code),
            message,
        );
    }
}

#[test]
fn hash_inside_itself_with_own_keys() {
    check_panic(
        &format!("{USER}k = User.new(id: 1)\na = {{k => 1}}\na[k] = a\nputs a == a"),
        "a == a",
        "RecursionError: `Hash` nested too deep",
    );
}

#[test]
fn long_chain_is_released() {
    check_dynamic(
        "a = {\"x\" => 1}\nfor _ in 1..1_000_000\n  a = {\"x\" => a}\nend\nputs \"end\"",
        "end\n",
    );
}

#[test]
fn mixed_long_chain_is_released() {
    check_dynamic(
        "a = {\"x\" => 1}\nfor _ in 1..100_000\n  a = {\"x\" => [(a, 1)]}\nend
f = ->() { a }\na = {}\nputs \"end\"",
        "end\n",
    );
}
