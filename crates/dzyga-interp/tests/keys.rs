//! Правила ключей: одни и те же у `Hash` и `Set`.

mod common;

use common::{check, check_panic, execute};

const POINT: &str = "struct Point
  x : Int
  y : Int
end
";

const PAYMENT: &str = "enum Payment
  pending
  paid(sum : Int)
end
";

/// Свой `==` и `hash` по `id` и `city`.
const USER: &str = "class User
  writable id : Int
  city : String = \"Киев\"
  def ==(other : User) : Bool
    id == other.id && city == other.city
  end
  def hash : Int
    (id, city).hash
  end
end
a = User.new(id: 1)
b = User.new(id: 1)
c = User.new(id: 2)
";

fn not_a_key(ty: &str) -> String {
    format!("у `{ty}` нет `hash`, ключом `Hash` и значением `Set` он быть не может")
}

// Что может быть ключом

#[test]
fn different_keys() {
    for key in [
        "1",
        "1.5",
        "\"b\"",
        ":ok",
        "true",
        "nil",
        "(0, 1)",
        "((1, nil), :a)",
    ] {
        check(&format!("puts({{{key} => \"a\"}}[{key}])"), "a\n");
        check(&format!("puts Set[{key}].include?({key})"), "true\n");
    }
}

#[test]
fn array_as_a_key() {
    let ages = "ages = {\"a\" => 1}\n";
    for (code, place) in [
        ("x = {[1, 2] => \"a\"}", "{[1, 2] => \"a\"}"),
        ("x = Set[[1]]", "Set[[1]]"),
        ("puts ages[[1]]", "ages[[1]]"),
        ("ages[[1]] = 1", "ages[[1]]"),
        ("ages.key?([1])", "ages.key?([1])"),
        ("ages.delete([1])", "ages.delete([1])"),
        ("Set[1] << [1]", "Set[1] << [1]"),
        // Пустая коллекция тоже не принимает.
        ("puts({}[[1]])", "{}[[1]]"),
    ] {
        check_panic(&format!("{ages}{code}"), place, &not_a_key("Array"));
    }
}

#[test]
fn other_types_as_a_key() {
    let double = "double = ->(n : Int) { n * 2 }\n";
    for (code, ty) in [
        ("Set[{}]", "Hash"),
        ("Set[Set[1]]", "Set"),
        ("Set[double]", "лямбда"),
        ("{(1, Set[1]) => 1}", "Set"),
    ] {
        check_panic(&format!("{double}x = {code}"), code, &not_a_key(ty));
    }
}

#[test]
fn array_inside_a_key() {
    check_panic("x = Set[(1, [2])]", "Set[(1, [2])]", &not_a_key("Array"));
    let card = "struct Card\n  tags : Array(Int)\nend\n";
    for code in ["Set[Card.new(tags: [])]", "{Card.new(tags: []) => 1}"] {
        check_panic(&format!("{card}x = {code}"), code, &not_a_key("Array"));
    }
}

#[test]
fn array_in_an_object() {
    check(
        "class User\n  tags : Array(String)\nend\nuser = User.new(tags: [\"a\"])
puts Set[user].include?(user)",
        "true\n",
    );
    // У структуры со своим `hash` тоже можно.
    check(
        "struct Card
  id : Int
  tags : Array(Int)
  def hash : Int
    id
  end
end
puts Set[Card.new(id: 1, tags: [1])].include?(Card.new(id: 1, tags: [1]))
puts Set[Card.new(id: 1, tags: [1])].include?(Card.new(id: 1, tags: [2]))",
        "true\nfalse\n",
    );
}

#[test]
fn hash_of_a_collection() {
    for (code, ty) in [("{}.hash", "Hash"), ("Set[1].hash", "Set")] {
        check_panic(&format!("puts({code})"), code, &not_a_key(ty));
    }
    check_panic(
        "puts 5.hash!",
        "5.hash!",
        "`!` после `hash` ничего не меняет: тип там не `T?`. Пиши `hash`",
    );
}

// Какие ключи одинаковые

#[test]
fn int_and_float() {
    check(
        "puts Set[1, 1.0]\nputs({1 => \"a\"}[1.0])\nputs Set[0.0, -0.0].size
puts Set[9007199254740993, 9007199254740992].size",
        "Set[1]\na\n1\n2\n",
    );
}

#[test]
fn equal_structs() {
    check(
        &format!("{POINT}puts({{Point.new(x: 1, y: 2) => \"дом\"}}[Point.new(x: 1, y: 2)])"),
        "дом\n",
    );
}

#[test]
fn objects_without_own_equality() {
    check(
        "class User\n  name : String\nend\na = User.new(name: \"Аня\")\nb = User.new(name: \"Аня\")
puts Set[a].include?(a), Set[a].include?(b), Set[a, b, a].size",
        "true\nfalse\n2\n",
    );
}

#[test]
fn variant_and_symbol() {
    check(
        &format!(
            "{PAYMENT}counts : Hash(Payment, Int) = {{:pending => 2}}
puts counts[Payment.pending], counts[:pending]
puts Set[Payment.paid(1), Payment.paid(2), Payment.paid(1)].size
puts Set[:pending].include?(Payment.pending)"
        ),
        "2\n2\n2\ntrue\n",
    );
}

// Ключ другого типа

#[test]
fn search_with_another_type() {
    let message = "ключ не подходит: в `Hash` лежит `String`, а здесь `Int`";
    for code in ["ages[5]", "ages.key?(5)", "ages.delete(5)"] {
        check_panic(
            &format!("ages = {{\"Аня\" => 30}}\nputs {code}"),
            code,
            message,
        );
    }
    check_panic("ages = {\"Аня\" => 30}\nages[5] = 1", "ages[5]", message);
}

#[test]
fn creation_with_another_type() {
    check_panic(
        "x = Set[1, \"a\"]",
        "Set[1, \"a\"]",
        "ключ не подходит: в `Set` лежит `Int`, а здесь `String`",
    );
    check_panic(
        "x = {\"a\" => 1, 2 => 3}",
        "{\"a\" => 1, 2 => 3}",
        "ключ не подходит: в `Hash` лежит `String`, а здесь `Int`",
    );
    // Первый ключ это `nil`, поэтому сверяем со вторым.
    check_panic(
        "s = Set[nil, 1]\ns << \"a\"",
        "s << \"a\"",
        "ключ не подходит: в `Set` лежит `Int`, а здесь `String`",
    );
    check_panic(
        &format!("{PAYMENT}x = Set[Payment.pending, :other]"),
        "Set[Payment.pending, :other]",
        "в `enum Payment` нет варианта `other`",
    );
}

#[test]
fn nil_among_keys() {
    check(
        "puts Set[\"a\", nil].include?(nil)\nages = {\"Аня\" => 30}\nputs ages[nil] == nil
s = Set[nil, 1]\ns.delete(1)\ns << \"a\"\nputs s",
        "true\ntrue\nSet[nil, \"a\"]\n",
    );
}

#[test]
fn tuple_of_another_type() {
    let points = "points = {(0, 1) => \"дом\"}\n";
    check_panic(
        &format!("{points}puts points[(\"a\", 1)]"),
        "points[(\"a\", 1)]",
        "ключ не подходит: в `Hash` в части кортежа лежит `Int`, а здесь `String`",
    );
    check_panic(
        &format!("{points}puts points[(0, 1, 2)]"),
        "points[(0, 1, 2)]",
        "ключ не подходит: в `Hash` кортежи, в которых частей 2, а здесь 3",
    );
    check_panic(
        &format!("{points}puts points[5]"),
        "points[5]",
        "ключ не подходит: в `Hash` лежит `кортеж`, а здесь `Int`",
    );
    check(&format!("{points}puts points[(nil, 1)] == nil"), "true\n");
}

#[test]
fn empty_collection_takes_any_key() {
    check(
        "counts : Hash(String, Int) = {}\nputs counts[5] == nil
h = {\"a\" => 1}\nh.delete(\"a\")\nh[5] = 1\nputs h",
        "true\n{5 => 1}\n",
    );
}

// Свои `hash` и `==`

#[test]
fn own_hash_by_several_fields() {
    check(
        &format!("{USER}puts Set[a, b].size, Set[a, b, c].size"),
        "1\n2\n",
    );
}

#[test]
fn own_hash_inside_a_tuple() {
    check(
        &format!("{USER}puts({{(a, 1) => \"x\"}}[(b, 1)])\nputs Set[(a, 1)].include?((c, 1))"),
        "x\nfalse\n",
    );
}

#[test]
fn every_operation_with_own_keys() {
    check(
        &format!(
            "{USER}h = {{a => 1, c => 2}}
puts h[b] ?? 0, h.key?(b), h.key?(User.new(id: 3))
h[b] = 5\nh[b] += 1\nh[User.new(id: 3)] ??= 7\nputs h.values
puts h.delete(b) ?? 0, h.delete(b) == nil, h.size
s = Set[a]\ns << b << c\nputs s.size, s.include?(b), s.delete(b), s.delete(b), s.size"
        ),
        "1\ntrue\nfalse\n[6, 2, 7]\n6\ntrue\n2\n2\ntrue\ntrue\nfalse\n1\n",
    );
}

#[test]
fn own_hash_is_not_int() {
    check_panic(
        "class A\n  def hash : Int\n    \"a\"\n  end\nend\nx = Set[A.new]",
        "Set[A.new]",
        "`hash` класса `A` вернул `String`, а нужен `Int`",
    );
}

#[test]
fn same_hash_of_different_keys() {
    let one = USER.replace("(id, city).hash", "1");
    check(
        &format!(
            "{one}puts Set[a, c].size
h = {{a => 1, c => 2, User.new(id: 3) => 3}}
h.delete(c)\nputs h[User.new(id: 3)] ?? 0, h[b] ?? 0, h[c] == nil\nh[c] = 4\nputs h.values"
        ),
        "2\n3\n1\ntrue\n[1, 3, 4]\n",
    );
}

#[test]
fn field_named_hash() {
    check(
        "class Page\n  hash : String\nend\npage = Page.new(hash: \"abc\")
puts page.hash, Set[page].include?(page)",
        "abc\ntrue\n",
    );
}

#[test]
fn inherited_equality() {
    check(
        "class Animal
  id : Int
  def ==(other : Animal) : Bool
    id == other.id
  end
  def hash : Int
    id
  end
end
class Cat < Animal
end
class Dog < Animal
end
puts Set[Cat.new(id: 1)].include?(Dog.new(id: 1)), Set[Cat.new(id: 1)].include?(Dog.new(id: 2))",
        "true\nfalse\n",
    );
}

#[test]
fn super_in_own_hash() {
    check(
        "class Animal
end
class Dog < Animal
  def ==(other : Dog) : Bool
    true
  end
  def hash : Int
    super
  end
end
dog = Dog.new\nputs Set[dog].include?(dog)",
        "true\n",
    );
}

#[test]
fn incomparable_keys_with_the_same_hash_are_different() {
    // `nil` в первом ключе пропускает другой тип, а `hash` у обоих 1.
    check(
        "class A
  def ==(other : A) : Bool
    true
  end
  def hash : Int
    1
  end
end
class B
  def ==(other : B) : Bool
    true
  end
  def hash : Int
    1
  end
end
puts Set[(nil, 1), (A.new, 1), (B.new, 1), (A.new, 1)].size",
        "3\n",
    );
}

// Ключ изменили после записи

#[test]
fn changed_struct() {
    check(
        &format!("{POINT}p = Point.new(x: 1, y: 2)\nh = {{p => \"дом\"}}\np.x = 9\nputs h"),
        "{Point(x: 1, y: 2) => \"дом\"}\n",
    );
}

#[test]
fn copy_of_a_key() {
    check(
        &format!(
            "{POINT}h = {{Point.new(x: 1, y: 2) => 1}}\nh.each {{ |q, _| q.x = 9 }}
for q, _ in h\n  q.x = 9\nend\nh.keys[0].x = 9
h[Point.new(x: 1, y: 2)] = 5\nputs h"
        ),
        "{Point(x: 1, y: 2) => 5}\n",
    );
}

#[test]
fn changed_object() {
    check(
        &format!(
            "{USER}h = {{a => 1}}\na.id = 2\nputs h.size, h.keys.size, h.key?(a)
for user, _ in h\n  puts user.id\nend\nputs h"
        ),
        "1\n1\nfalse\n2\n{User(id: 2, city: \"Киев\") => 1}\n",
    );
}

// Код программы во время поиска

/// Объект, у которого `==` или `hash` выполняет ещё и `code`. Таблица лежит в `box.h`.
fn busy(equal: &str, hash: &str) -> String {
    format!(
        "class Box
  writable h : Hash(Key, Int) = {{}}
end
class Key
  id : Int
  box : Box
  def ==(other : Key) : Bool
    {equal}
    id == other.id
  end
  def hash : Int
    {hash}
    1
  end
end
box = Box.new
one = Key.new(id: 1, box: box)
two = Key.new(id: 2, box: box)
box.h = {{one => 1}}
"
    )
}

const FIND: &str = "а в нём сейчас ищут ключ";

#[test]
fn removal_during_a_search() {
    let equal = "if id != 9\n      box.h.delete(Key.new(id: 9, box: box))\n    end";
    let source = busy(equal, "");
    // Ключа 9 нет, размер не меняется, всё работает.
    check(&format!("{source}puts box.h.key?(one)"), "true\n");
    let equal = "return id == other.id if id == 1\n    box.h.delete(Key.new(id: 1, box: box))";
    check_panic(
        &format!("{}puts box.h.key?(two)", busy(equal, "")),
        "box.h.delete(Key.new(id: 1, box: box))",
        &format!("`delete` меняет размер `Hash`, {FIND}"),
    );
}

#[test]
fn new_key_during_a_search() {
    let equal = "return id == other.id if id != 2\n    box.h[Key.new(id: 3, box: box)] = 1";
    check_panic(
        &format!("{}puts box.h.key?(two)", busy(equal, "")),
        "box.h[Key.new(id: 3, box: box)]",
        &format!("новый ключ меняет размер `Hash`, {FIND}"),
    );
    let hash = "if id == 2\n      box.h[Key.new(id: 3, box: box)] = 1\n    end";
    check_panic(
        &format!("{}puts box.h.key?(two)", busy("", hash)),
        "box.h[Key.new(id: 3, box: box)]",
        &format!("новый ключ меняет размер `Hash`, {FIND}"),
    );
}

#[test]
fn reading_and_replacing_during_a_search() {
    let equal = "return id == other.id if id == 1
    box.h.each { |_, _| break }
    box.h[Key.new(id: 1, box: box)] = box.h.size + 10";
    check(
        &format!(
            "{}puts box.h.key?(two)\nbox.h[two] = 5\nputs box.h.values, box.h.size",
            busy(equal, "")
        ),
        "false\n[11, 5]\n2\n",
    );
}

#[test]
fn walk_during_a_search_moves_entries() {
    // Обход внутри `==` сжимает таблицу, найденная запись при этом меняет место.
    let equal = "box.h.each { |_, _| break }";
    let source = busy(equal, "");
    check(
        &format!(
            "{source}for i in 2..8\n  box.h[Key.new(id: i, box: box)] = i\nend
box.h.delete(Key.new(id: 3, box: box))
puts box.h[Key.new(id: 7, box: box)] ?? 0
box.h.delete(Key.new(id: 4, box: box))
box.h[Key.new(id: 8, box: box)] = 80\nputs box.h.values"
        ),
        "7\n[1, 2, 5, 6, 7, 80]\n",
    );
}

#[test]
fn panic_in_own_code() {
    let source = busy("panic \"стоп\"", "");
    check_panic(
        &format!("{source}puts box.h[two]"),
        "panic \"стоп\"",
        "стоп",
    );
}

#[test]
fn recursion_in_own_hash() {
    let source = "class A\n  def hash : Int\n    Set[self].size\n  end\nend\nx = Set[A.new]";
    let (_, panic) = execute(source);
    let message = "panic: слишком глубокая рекурсия".to_string();
    assert_eq!(panic, Some(("Set[self]", message)));
}

#[test]
fn own_equality_does_not_return_bool() {
    let source = "class A\n  def ==(other : A) : Bool\n    5\n  end
  def hash : Int\n    1\n  end\nend\nx = Set[A.new, A.new]";
    check_panic(
        source,
        "Set[A.new, A.new]",
        "`==` класса `A` вернул `Int`, а нужен `Bool`",
    );
}

#[test]
fn range_as_a_key() {
    check("puts Set[1..3, 1..3, 1...3].size", "2\n");
    check("puts (1..3).hash == (1..3).hash", "true\n");
    check(
        "puts({1..3 => \"мало\", (4..) => \"много\"}[4..])",
        "много\n",
    );
    check("puts Set[(1..3, 1)].include?((1..3, 1))", "true\n");
    check_panic(
        "Set[1..3].include?(2)",
        "Set[1..3].include?(2)",
        "ключ не подходит: в `Set` лежит `Range`, а здесь `Int`",
    );
}
