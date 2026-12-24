//! `Set`: создание, добавление, методы, обход, вывод и сравнение.

mod common;

use common::{check, check_panic, execute};

const IDS: &str = "ids = Set[1, 2, 3]\n";

#[track_caller]
fn check_ids_panic(code: &str, place: &str, message: &str) {
    check_panic(&format!("{IDS}{code}"), place, message);
}

// Создание

#[test]
fn repeated_value() {
    check("puts Set[1, 2, 2]", "Set[1, 2]\n");
}

#[test]
fn empty() {
    check(
        "seen : Set(Int) = Set[]\nputs seen\nputs seen.empty?",
        "Set[]\ntrue\n",
    );
}

#[test]
fn type_is_not_written() {
    check("x = Set[]\nx << 1\nputs x", "Set[1]\n");
}

#[test]
fn two_variables() {
    check("a = Set[1]\nb = a\nb << 2\nputs a", "Set[1, 2]\n");
}

// Добавление

#[test]
fn new_and_old_values() {
    check(
        "ids = Set[1, 2, 2]\nids << 3\nids << 1\nputs ids",
        "Set[1, 2, 3]\n",
    );
}

#[test]
fn chain_of_pushes() {
    check(
        "ids = Set[1]\nputs ids << 2 << 1\nputs ids",
        "Set[1, 2]\nSet[1, 2]\n",
    );
}

// Методы

#[test]
fn search_and_removal() {
    check(
        &format!(
            "{IDS}puts ids.include?(2), ids.include?(5)
puts ids.delete(2), ids.delete(2), ids.size, ids.empty?
ids << 2\nputs ids"
        ),
        "true\nfalse\ntrue\nfalse\n2\nfalse\nSet[1, 3, 2]\n",
    );
}

#[test]
fn unknown_method() {
    for (code, name) in [
        ("ids.first", "first"),
        ("ids.map { |id| id }", "map"),
        ("ids.keys", "keys"),
        ("ids.key?(1)", "key?"),
    ] {
        check_ids_panic(code, code, &format!("у `Set` нет метода `{name}`"));
    }
}

#[test]
fn index() {
    let message = "`[]` не подходит для `Set`";
    check_ids_panic("puts ids[0]", "ids[0]", message);
    check_ids_panic("ids[0] = 5", "ids[0]", message);
}

#[test]
fn wrong_arguments() {
    for (code, message) in [
        (
            "ids.include?",
            "у метода `include?` должен быть один аргумент",
        ),
        ("ids.size(1)", "у метода `size` нет аргументов"),
        ("ids.each", "методу `each` нужен блок"),
        ("ids.delete(1) { 1 }", "метод `delete` блок не принимает"),
        ("ids.size { 1 }", "метод `size` блок не принимает"),
    ] {
        check_ids_panic(code, code, message);
    }
}

#[test]
fn removal_with_a_bang() {
    check_ids_panic(
        "ids.delete!(2)",
        "ids.delete!(2)",
        "`!` после `delete` ничего не меняет: тип там не `T?`. Пиши `delete`",
    );
    let source = "class A
  def ==(other : A) : Bool
    puts \"==\"
    true
  end
  def hash : Int
    puts \"hash\"
    1
  end
end
ids = Set[A.new]\nputs ids.size\nids.delete!(A.new)";
    let (out, panic) = execute(source);
    // До поиска, а значит и до удаления, дело не дошло.
    assert_eq!(out, "hash\n1\n");
    assert_eq!(panic.unwrap().0, "ids.delete!(A.new)");
}

// Обход

#[test]
fn each() {
    check(
        "ids = Set[3, 1]\nputs ids.each { |id| puts id }",
        "3\n1\nSet[3, 1]\n",
    );
}

#[test]
fn for_over_a_set() {
    check(
        "ids = Set[3, 1]\nfor id in ids\n  puts id\nend
for (x, y) in Set[(1, 2)]\n  puts x + y\nend
Set[(3, 4)].each { |(x, y)| puts x + y }",
        "3\n1\n3\n7\n",
    );
}

#[test]
fn two_names() {
    check_ids_panic(
        "for a, b in ids\nend",
        "ids",
        "`Set` даёт по одному значению, кортеж разбирают в скобках: `for (a, b) in`",
    );
    let message = "у блока для `each` должен быть один параметр, а здесь 2";
    check_ids_panic(
        "ids.each { |a, b| puts a }",
        "ids.each { |a, b| puts a }",
        message,
    );
    let code = "Set[(1, 2)].each { |a, b| puts a }";
    let hint = ". Кортеж разбирают в скобках: `|(a, b)|`";
    check_panic(code, code, &format!("{message}{hint}"));
}

const PUSHED: &str = "`<<` меняет размер `Set`, а его сейчас обходят";
const DELETED: &str = "`delete` меняет размер `Set`, а его сейчас обходят";

#[test]
fn new_value_during_a_walk() {
    check_panic(
        "ids = Set[1]\nids.each { |id| ids << id + 1 }",
        "ids << id + 1",
        PUSHED,
    );
}

#[test]
fn removal_during_a_walk() {
    check_ids_panic(
        "for id in ids\n  ids.delete(id)\nend",
        "ids.delete(id)",
        DELETED,
    );
}

#[test]
fn old_value_during_a_walk() {
    check(
        &format!(
            "{IDS}ids.each {{ |id| ids << id }}\nfor id in ids\n  ids << id\n  ids.delete(9)\nend\nputs ids"
        ),
        "Set[1, 2, 3]\n",
    );
}

#[test]
fn changes_after_any_exit() {
    for walk in [
        "ids.each { |_| break }",
        "ids.each { |_| nil }",
        "for _ in ids\n  break\nend",
        "for _ in ids\n  next\nend",
        "def f(ids : Set(Int)) : Int\n  for _ in ids\n    return 1\n  end\n  2\nend\nf(ids)",
        "def f(ids : Set(Int)) : Int\n  ids.each { |_| return 1 }\n  2\nend\nf(ids)",
    ] {
        check(
            &format!("{IDS}{walk}\nids << 9\nids.delete(1)\nputs ids"),
            "Set[2, 3, 9]\n",
        );
    }
}

// Вывод и сравнение

#[test]
fn output() {
    check(
        "puts Set[\"a\", \"b\"]\nputs Set[:ok, nil]\nputs [Set[1]]\nputs \"#{Set[1]}\"",
        "Set[\"a\", \"b\"]\nSet[:ok, nil]\n[Set[1]]\nSet[1]\n",
    );
}

#[test]
fn equality() {
    check(
        "s = Set[1, 2]
puts s == Set[2, 1], s == Set[1], s == Set[1, 3], s == nil, s != Set[1, 3]
puts Set[(1, \"a\")] == Set[(1.0, \"a\")], Set[] == Set[]",
        "true\nfalse\nfalse\nfalse\ntrue\ntrue\ntrue\n",
    );
}

#[test]
fn comparison_with_another_type() {
    for (code, message) in [
        ("Set[1] == [1]", "`==` не подходит для `Set` и `Array`"),
        ("Set[1] < Set[2]", "`<` не подходит для `Set` и `Set`"),
        ("Set[1] + Set[2]", "`+` не подходит для `Set` и `Set`"),
    ] {
        check_panic(&format!("puts({code})"), code, message);
    }
}

// Структуры и вложенность

#[test]
fn struct_is_copied() {
    check(
        "struct Point\n  x : Int\nend\np = Point.new(x: 1)\nids = Set[p]\np.x = 7
ids.each { |q| q.x = 0 }\nfor q in ids\n  q.x = 0\nend\nputs ids\nids << p\np.x = 8\nputs ids",
        "Set[Point(x: 1)]\nSet[Point(x: 1), Point(x: 7)]\n",
    );
}

#[test]
fn long_chain_is_released() {
    check(
        "class Node\n  prev : Node?\nend\nnode = Node.new(prev: nil)
for _ in 1..1_000_000\n  node = Node.new(prev: node)\nend
ids = Set[node]\nnode = Node.new(prev: nil)\nputs ids.size",
        "1\n",
    );
}
