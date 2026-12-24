//! `Hash`: создание, чтение и запись по ключу, методы, обход, вывод и сравнение.

mod common;

use common::{check, check_panic, execute};

const AGES: &str = "ages = {\"Аня\" => 30, \"Борис\" => 25}\n";

const POINT: &str = "struct Point
  x : Int
  y : Int
  def move(n : Int)
    self.x += n
  end
end
points = {\"a\" => Point.new(x: 1, y: 2)}
";

/// Свой `==` и `hash` по `id`.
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

// Создание

#[test]
fn size() {
    check(
        "counts : Hash(String, Int) = {}
puts({\"Аня\" => 30, \"Борис\" => 25}.size)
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
    check("x = {}\nx[\"a\"] = 1\nputs x", "{\"a\" => 1}\n");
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

// Один объект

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

// Чтение и запись

#[test]
fn reading() {
    check_ages(
        "puts ages[\"Аня\"] ?? 0\nputs ages[\"Вера\"] == nil\nputs ages[\"Вера\"] ?? 0",
        "30\ntrue\n0\n",
    );
}

#[test]
fn wrong_number_of_keys() {
    let message = "у `Hash` в `[]` один ключ, а здесь 2";
    for (code, place) in [
        ("puts ages[\"Аня\", \"Борис\"]", "ages[\"Аня\", \"Борис\"]"),
        ("ages[\"Аня\", \"Борис\"] = 1", "ages[\"Аня\", \"Борис\"]"),
    ] {
        check_ages_panic(code, place, message);
    }
}

#[test]
fn writing() {
    check_ages(
        "ages[\"Вера\"] = 41\nages[\"Аня\"] = 31\nputs ages",
        "{\"Аня\" => 31, \"Борис\" => 25, \"Вера\" => 41}\n",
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
        "def f(ages : Hash(String, Int)) : Int\n  ages[\"Аня\"] = 5\nend\nputs f(ages)",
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

// Составное присваивание

#[test]
fn counter() {
    check(
        "counts : Hash(String, Int) = {}
for word in [\"да\", \"нет\", \"да\"]
  counts[word] = (counts[word] ?? 0) + 1
end
puts counts",
        "{\"да\" => 2, \"нет\" => 1}\n",
    );
}

#[test]
fn hash_and_key_are_computed_once() {
    check(
        "def next_word : String\n  puts \"ключ\"\n  \"да\"\nend
def same(h : Hash(String, Int)) : Hash(String, Int)\n  puts \"hash\"\n  h\nend
counts = {\"да\" => 2}
counts[next_word()] += 1
same(counts)[next_word()] *= 5
same(counts)[next_word()] ??= 7
puts counts",
        "ключ\nhash\nключ\nhash\nключ\n{\"да\" => 15}\n",
    );
}

#[test]
fn compound_assignment_without_the_key() {
    check_panic(
        "counts : Hash(String, Int) = {}\ncounts[\"а\"] += 1",
        "counts[\"а\"] += 1",
        "`+` не подходит для `nil` и `Int`",
    );
}

#[test]
fn coalesce_assignment() {
    check(
        "def load : Int\n  puts \"load\"\n  5\nend
counts : Hash(String, Int?) = {\"да\" => 2, \"пусто\" => nil}
counts[\"нет\"] ??= 0
counts[\"да\"] ??= load()
counts[\"пусто\"] ??= 1
puts counts",
        "{\"да\" => 2, \"пусто\" => 1, \"нет\" => 0}\n",
    );
}

// Методы

#[test]
fn size_and_key() {
    check(
        "ages = {\"Аня\" => 31, \"Борис\" => 25, \"Вера\" => 41}
puts ages.size, ages.empty?, ages.key?(\"Борис\"), ages.key?(\"Глеб\")
empty : Hash(String, Int) = {}\nputs empty.empty?",
        "3\nfalse\ntrue\nfalse\ntrue\n",
    );
}

#[test]
fn removal() {
    check(
        "ages = {\"Аня\" => 31, \"Борис\" => 25, \"Вера\" => 41}
puts ages.delete(\"Борис\") ?? 0
puts ages.delete(\"Борис\") == nil
puts ages.keys, ages.values",
        "25\ntrue\n[\"Аня\", \"Вера\"]\n[31, 41]\n",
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
        "names = ages.keys\nnames << \"Глеб\"\nages.values << 5\nputs ages.size",
        "2\n",
    );
}

#[test]
fn removal_with_a_bang() {
    let source = "ages = {\"Аня\" => 30}\nputs ages.delete!(\"Аня\")\nputs ages.delete!(\"Аня\")";
    let (out, panic) = execute(source);
    assert_eq!(out, "30\n");
    let message = "panic: `delete!` вместо значения получил `nil`".to_string();
    assert_eq!(panic, Some(("ages.delete!(\"Аня\")", message)));
}

#[test]
fn bang_that_changes_nothing() {
    for name in ["size", "keys", "values"] {
        let code = format!("ages.{name}!");
        let message =
            format!("`!` после `{name}` ничего не меняет: тип там не `T?`. Пиши `{name}`");
        check_ages_panic(&code, &code, &message);
    }
}

#[test]
fn unknown_method() {
    for (code, name) in [
        ("ages.map { |name, age| age }", "map"),
        ("ages.select { |name, age| age }", "select"),
        ("ages.frst", "frst"),
        ("ages.include?(\"Аня\")", "include?"),
    ] {
        check_ages_panic(code, code, &format!("у `Hash` нет метода `{name}`"));
    }
}

#[test]
fn wrong_arguments() {
    for (code, message) in [
        ("ages.key?", "у метода `key?` должен быть один аргумент"),
        (
            "ages.key?(\"а\", \"б\")",
            "у метода `key?` должен быть один аргумент",
        ),
        ("ages.delete", "у метода `delete` должен быть один аргумент"),
        ("ages.size(1)", "у метода `size` нет аргументов"),
        ("ages.keys(1)", "у метода `keys` нет аргументов"),
        (
            "ages.each(1) { |k, v| k }",
            "у метода `each` нет аргументов",
        ),
        ("ages.each", "методу `each` нужен блок"),
        ("ages.size { 1 }", "метод `size` блок не принимает"),
        ("ages.key?(\"а\") { 1 }", "метод `key?` блок не принимает"),
    ] {
        check_ages_panic(code, code, message);
    }
}

#[test]
fn push() {
    check_ages_panic(
        "ages << 5",
        "ages << 5",
        "`<<` не подходит для `Hash` и `Int`",
    );
}

// `each`

const TWO: &str = "ages = {\"Аня\" => 31, \"Вера\" => 41}\n";

#[test]
fn each_with_key_and_value() {
    check(
        &format!("{TWO}ages.each {{ |name, age| puts \"#{{name}}: #{{age}}\" }}"),
        "Аня: 31\nВера: 41\n",
    );
}

#[test]
fn result_of_each() {
    check(
        &format!("{TWO}puts ages.each {{ |_, _| nil }}\nputs ages.each {{ |_, _| break 5 }}"),
        "{\"Аня\" => 31, \"Вера\" => 41}\n5\n",
    );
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
            "у блока для `each` должно быть параметров 2, а здесь {given}. \
             `Hash` даёт ключ и значение: `|key, value|`"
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
        "Аня 31\nВера 41\n31 Аня\n41 Вера\n",
    );
}

#[test]
fn each_of_an_empty_hash() {
    check("puts({}.each { |k, v| puts k })", "{}\n");
}

#[test]
fn tuple_in_a_key() {
    check(
        "points = {(0, 1) => \"дом\", (2, 3) => \"школа\"}
points.each { |(x, y), title| puts \"#{x},#{y} #{title}\" }
for (x, y), title in points
  puts \"#{x} #{y} #{title}\"
end
for x, (a, b) in {5 => (6, 7)}
  puts x + a + b
end",
        "0,1 дом\n2,3 школа\n0 1 дом\n2 3 школа\n18\n",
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
    let message = "`Hash` даёт сразу ключ и значение, пиши `for key, value in`";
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

// Размер во время обхода

const WALKED: &str = "новый ключ меняет размер `Hash`, а его сейчас обходят";
const DELETED: &str = "`delete` меняет размер `Hash`, а его сейчас обходят";

#[test]
fn new_key_during_a_walk() {
    check_ages_panic(
        "ages.each { |name, _| ages[\"#{name}!\"] = 1 }",
        "ages[\"#{name}!\"]",
        WALKED,
    );
    check_ages_panic(
        "for _, _ in ages\n  ages[\"в\"] = 1\nend",
        "ages[\"в\"]",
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
    // Ключа нет, размер не меняется.
    check_ages(
        "for _, _ in ages\n  puts ages.delete(\"Вера\") == nil\nend",
        "true\ntrue\n",
    );
}

#[test]
fn replacement_during_a_walk() {
    check(
        "ages = {\"a\" => 1, \"b\" => 2}\nages.each { |k, v| ages[k] = v * 10 }\nputs ages
for k, v in ages\n  ages[k] += v\nend\nputs ages",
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
            &format!("{walk}\nages[\"в\"] = 1\nages.delete(\"Аня\")\nputs ages"),
            "{\"Борис\" => 25, \"в\" => 1}\n",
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

// Вывод

#[test]
fn output() {
    check(
        "puts({\"a\" => 1})\nputs({:ok => nil})\nputs({})
puts [{\"a\" => [1]}]\nputs \"#{{\"a\" => {\"b\" => 2}}}\"\nputs({1.5 => (1, \"x\")}.to_s)",
        "{\"a\" => 1}\n{:ok => nil}\n{}\n[{\"a\" => [1]}]\n{\"a\" => {\"b\" => 2}}\n{1.5 => (1, \"x\")}\n",
    );
}

#[test]
fn output_with_own_to_s() {
    check(
        "class Counter\n  def to_s : String\n    \"Клики: 5\"\n  end\nend
counter = Counter.new\nputs({\"a\" => counter})
puts({counter => counter})",
        "{\"a\" => Клики: 5}\n{Клики: 5 => Клики: 5}\n",
    );
}

#[test]
fn output_inside_an_object() {
    check(
        "class Box\n  items : Hash(Int, Int)\nend\nputs Box.new(items: {1 => 2})",
        "Box(items: {1 => 2})\n",
    );
}

// Сравнение

#[test]
fn equality() {
    check(
        "puts({\"a\" => 1, \"b\" => 2} == {\"b\" => 2, \"a\" => 1})
h = {\"a\" => 1}
puts h == {\"a\" => 2}, h == {\"b\" => 1}, h == {\"a\" => 1, \"b\" => 2}, h == nil
puts h != {\"a\" => 2}, h == {\"a\" => 1.0}, h == h
puts({\"a\" => nil} == {\"b\" => nil})
puts({\"a\" => {\"b\" => [1]}} == {\"a\" => {\"b\" => [1]}})
puts({} == {})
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
puts({{\"x\" => a, \"y\" => 1}} == {{\"x\" => b, \"y\" => 2}})"
        ),
        "true\nfalse\nfalse\n",
    );
}

#[test]
fn own_equality_of_a_key() {
    check(
        &format!(
            "{USER}a = User.new(id: 1)\nb = User.new(id: 1)\nc = User.new(id: 2)
puts({{a => 1, c => 2}} == {{c => 2, b => 1}})
puts({{a => 1}} == {{b => 2}}, {{a => 1}} == {{c => 1}}, {{a => nil}} == {{c => nil}})
puts({{a => {{b => a}}}} == {{b => {{a => b}}}}, {{a => {{b => a}}}} == {{b => {{a => c}}}})
puts({{a => {{b => 1}}, c => 5}} == {{b => {{a => 1}}, c => 6}})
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
            "`==` не подходит для `Hash` и `Array`",
        ),
        (
            "{\"a\" => 1} < {\"a\" => 2}",
            "`<` не подходит для `Hash` и `Hash`",
        ),
        ("{1 => 1} == Set[1]", "`==` не подходит для `Hash` и `Set`"),
        (
            "{1 => 1} == {\"a\" => 1}",
            "ключ не подходит: в `Hash` лежит `String`, а здесь `Int`",
        ),
        (
            "{1 => 1} == {1 => \"a\"}",
            "`==` не подходит для `Int` и `String`",
        ),
    ] {
        check_panic(&format!("puts({code})"), code, message);
    }
}

// Структуры

#[test]
fn write_to_a_field() {
    check(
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
        "у `nil` нет поля `x`",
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
h[User.new(id: 1)].x = 5\nq = h[a] ?? Point.new(x: 0, y: 0)\nq.x = 9\nputs h.values"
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
        let message =
            format!("поле `x` структуры `Point` менять нельзя: она лежит в константе `{name}`");
        check_panic(&format!("{POINT}{constants}{code}"), place, &message);
    }
    // Копию менять можно.
    check(
        &format!(
            "{POINT}{constants}p = POINTS[\"a\"] ?? Point.new(x: 1, y: 1)\np.x = 5
POINTS.each {{ |_, q| q.x = 6 }}\nputs p, POINTS"
        ),
        "Point(x: 5, y: 0)\n{\"a\" => Point(x: 0, y: 0)}\n",
    );
}

// Вложенность

#[test]
fn hash_inside_itself() {
    for (code, message) in [
        ("puts a", "слишком глубокая вложенность `Hash`"),
        ("puts a == a", "слишком глубокая вложенность `Hash`"),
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
        "слишком глубокая вложенность `Hash`",
    );
}

#[test]
fn long_chain_is_released() {
    check(
        "a = {\"x\" => 1}\nfor _ in 1..1_000_000\n  a = {\"x\" => a}\nend\nputs \"конец\"",
        "конец\n",
    );
}

#[test]
fn mixed_long_chain_is_released() {
    check(
        "a = {\"x\" => 1}\nfor _ in 1..100_000\n  a = {\"x\" => [(a, 1)]}\nend
f = ->() { a }\na = {}\nputs \"конец\"",
        "конец\n",
    );
}
