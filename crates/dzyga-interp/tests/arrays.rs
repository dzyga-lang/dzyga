//! Сценарии спеки `arrays` и цикла `for` по массиву из `execution`.

mod common;
use common::{check, check_panic, execute};

const EMPTY: &str = "items : Array(Int) = []\n";
const WALKED: &str = "`<<` меняет размер массива, а его сейчас обходят";

#[test]
fn new_array() {
    check(
        &format!("{EMPTY}puts([5, 2, 8].size, items.size)"),
        "3\n0\n",
    );
    check(
        "for n in 1..2\n  row : Array(Int) = []\n  row << n\n  puts row\nend",
        "[1]\n[2]\n",
    );
}

#[test]
fn array_is_one_object() {
    check("a = [1, 2]\nb = a\nb << 3\nputs a", "[1, 2, 3]\n");
    check(
        "def add(items : Array(Int))\n  items << 5\nend\na = [1]\nadd(a)\nputs a",
        "[1, 5]\n",
    );
}

#[test]
fn reading_by_index() {
    check("puts [5, 2, 8][0]\nputs [[1, 2]][0][1]", "5\n2\n");
    let items = "items = [5, 2, 8]\n";
    for (code, message) in [
        ("items[3]", "элемента с индексом 3 нет, размер массива 3"),
        ("items[-1]", "элемента с индексом -1 нет, размер массива 3"),
        ("items[\"a\"]", "индекс массива это `String`, а нужен `Int`"),
        ("items[0, 1]", "у массива один индекс, а здесь 2"),
        ("5[0]", "`[]` не подходит для `Int`"),
    ] {
        check_panic(&format!("{items}x = {code}"), code, message);
    }
}

#[test]
fn writing_by_index() {
    check("items = [1, 2]\nitems[0] = 5\nputs items", "[5, 2]\n");
    check("items = [1, 2]\nitems[1] *= 5\nputs items", "[1, 10]\n");
    let message = "элемента с индексом 2 нет, размер массива 2";
    check_panic("items = [1, 2]\nitems[2] = 1", "items[2]", message);
    check_panic("items = [1, 2]\nitems[2] += 1", "items[2]", message);
}

#[test]
fn compound_assignment_computes_the_index_once() {
    let source = "def next_index : Int
  puts \"index\"
  1
end
def list(items : Array(Int)) : Array(Int)
  puts \"list\"
  items
end
items = [1, 2]
list(items)[next_index()] += 1
puts items";
    check(source, "list\nindex\n[1, 3]\n");
}

#[test]
fn adding_an_element() {
    check(&format!("{EMPTY}items << 1 << 2\nputs items"), "[1, 2]\n");
    check_panic("1 << 2", "1 << 2", "`<<` не подходит для `Int` и `Int`");
    check_panic(
        "\"a\" << \"b\"",
        "\"a\" << \"b\"",
        "`<<` не подходит для `String` и `String`",
    );
}

#[test]
fn each_map_and_select() {
    check("puts [1, 2].each { |n| puts n }", "1\n2\n[1, 2]\n");
    check(
        "items = [5, 2, 8, 1]
puts items.map { |n| n * 10 }
puts items.select { |n| n > 1 }
puts items",
        "[50, 20, 80, 10]\n[5, 2, 8]\n[5, 2, 8, 1]\n",
    );
    // «Да» по правилам условия.
    check("puts [1, nil, 0, false].select { |n| n }", "[1, 0]\n");
    check(
        &format!("{EMPTY}puts items.map {{ |n| panic \"вызвали\" }}"),
        "[]\n",
    );
}

#[test]
fn array_does_not_grow_while_walked() {
    check_panic(
        "items = [1]\nitems.each { |n| items << n }",
        "items << n",
        WALKED,
    );
    check_panic(
        "items = [1]\nitems.each do |n|\n  items << n\n  break\nend",
        "items << n",
        WALKED,
    );
    check_panic(
        "items = [1]\nx = items.map { |n| items << n }",
        "items << n",
        WALKED,
    );
    check_panic(
        "items = [1]\nx = items.select { |n| items << n }",
        "items << n",
        WALKED,
    );
    check_panic(
        "items = [1]\nfor n in items\n  items << n\nend",
        "items << n",
        WALKED,
    );
    // Внутренний обход закончился, внешний ещё идёт.
    for inner in ["items.each { |m| m }", "for m in items\n  break\nend"] {
        let source = format!("items = [1]\nitems.each do |n|\n{inner}\nitems << 2\nend");
        check_panic(&source, "items << 2", WALKED);
        let source = format!("items = [1]\nfor n in items\n{inner}\nitems << 2\nend");
        check_panic(&source, "items << 2", WALKED);
    }
}

#[test]
fn elements_change_while_walked() {
    check(
        "items = [1, 2]\nitems.each { |_| items[1] = 5 }\nputs items",
        "[1, 5]\n",
    );
    check(
        "items = [1, 2]\nfor n in items\n  items[1] = 5\n  puts n\nend",
        "1\n5\n",
    );
    check(
        "items = [1, 2]\nother = [0]\nitems.each { |n| other << n }\nputs other",
        "[0, 1, 2]\n",
    );
}

#[test]
fn array_grows_after_the_walk() {
    for walk in [
        "items.each { |n| n }",
        "items.each { |n| break }",
        "items.map { |n| break }",
        "for n in items\n  next\nend",
        "for n in items\n  break\nend",
        // `return` и `break` снимают вызов, внутри которого идёт `for`.
        "leave(items)",
        "leave_from_block(items)",
        "pass(items) { |n| break }",
    ] {
        let source = format!(
            "def leave(items : Array(Int))
  for n in items
    return
  end
end
def leave_from_block(items : Array(Int))
  for n in items
    items.each {{ |m| return }}
  end
end
def pass(items : Array(Int), &block : Int -> nil)
  for n in items
    try block.call(n)
  end
end
items = [1, 2]
{walk}
items << 3
puts items"
        );
        check(&source, "[1, 2, 3]\n");
    }
}

#[test]
fn sorting() {
    check(
        "items = [3, 1, 2]\nputs items.sort\nputs items",
        "[1, 2, 3]\n[3, 1, 2]\n",
    );
    check(
        "items = [3, 1, 2]\nputs items.sort_in_place\nputs items",
        "[1, 2, 3]\n[1, 2, 3]\n",
    );
    check("puts [\"б\", \"а\", \"Я\"].sort", "[\"Я\", \"а\", \"б\"]\n");
    // Равные сохраняют порядок.
    check(
        "puts [2, 1.0, 1, 0.5].sort\nputs [2, 1, 1.0].sort",
        "[0.5, 1.0, 1, 2]\n[1, 1.0, 2]\n",
    );
    check(&format!("{EMPTY}puts items.sort"), "[]\n");
}

#[test]
fn sorting_big_integers_with_floats() {
    // Все три равны через `Float`, но целые между собой различаются.
    check(
        "puts [9007199254740993, 9007199254740992.0, 9007199254740992].sort",
        "[9007199254740992.0, 9007199254740992, 9007199254740993]\n",
    );
}

#[test]
fn sorting_what_has_no_order() {
    for (items, types) in [
        ("[1, \"a\"]", "`Int` и `String`"),
        ("[1, 2, nil]", "`Int` и `nil`"),
        ("[true, false]", "`Bool` и `Bool`"),
        ("[[1], [2]]", "`Array` и `Array`"),
    ] {
        for method in ["sort", "sort_in_place"] {
            let code = format!("{items}.{method}");
            check_panic(&code, &code, &format!("`<` не подходит для {types}"));
        }
    }
}

#[test]
fn sum() {
    check(
        &format!("{EMPTY}puts([1, 2, 3].sum, [1.5, 2.0].sum, items.sum)"),
        "6\n3.5\n0\n",
    );
    check_panic(
        "[\"a\", \"b\"].sum",
        "[\"a\", \"b\"].sum",
        "`sum`: `+` не подходит для `Int` и `String`",
    );
    assert!(execute("[9223372036854775807, 1].sum").1.is_some());
}

#[test]
fn simple_methods() {
    check(
        &format!("{EMPTY}puts [[5, 2].first, [5, 2].last, items.first, items.last]"),
        "[5, 2, nil, nil]\n",
    );
    check(
        "puts [[1, 2].include?(2), [1, 2].include?(3), [1].include?(1.0)]",
        "[true, false, true]\n",
    );
    check(
        &format!("{EMPTY}puts [items.empty?, [1].empty?]"),
        "[true, false]\n",
    );
}

#[test]
fn wrong_call_of_a_method() {
    for (code, message) in [
        ("[1].map", "методу `map` нужен блок"),
        ("[1].size { |n| n }", "метод `size` блок не принимает"),
        (
            "[1].each { puts \"x\" }",
            "у блока для `each` должен быть один параметр, а здесь 0",
        ),
        (
            "[1].each { |a, b| puts a }",
            "у блока для `each` должен быть один параметр, а здесь 2",
        ),
        ("[1].sort_all", "у `Array` нет метода `sort_all`"),
        ("[1].sort_all { 1 }", "у `Array` нет метода `sort_all`"),
        ("5.each { |n| n }", "у `Int` нет метода `each`"),
        ("[1].size(2)", "у метода `size` нет аргументов"),
        ("[1].each(2) { |n| n }", "у метода `each` нет аргументов"),
        (
            "[1].include?",
            "у метода `include?` должен быть один аргумент",
        ),
    ] {
        check_panic(code, code, message);
    }
}

#[test]
fn comparing_arrays() {
    check(
        "puts([1, 2] == [1, 2], [1] == [1.0], [[1]] == [[1]])",
        "true\ntrue\ntrue\n",
    );
    check(
        "puts([1, 2] == [2, 1], [1] == [1, 2], [1] == nil)",
        "false\nfalse\nfalse\n",
    );
    check("puts([1] != [2])", "true\n");
    check_panic(
        "[1] == [\"a\"]",
        "[1] == [\"a\"]",
        "`==` не подходит для `Int` и `String`",
    );
    for op in ["<", "<=", ">", ">="] {
        let code = format!("[1] {op} [2]");
        let message = format!("`{op}` не подходит для `Array` и `Array`");
        check_panic(&code, &code, &message);
    }
}

#[test]
fn array_inside_itself() {
    let message = "слишком глубокая вложенность массивов";
    for code in ["puts a", "a == a", "\"#{a}\"", "a.to_s", "panic a"] {
        check_panic(&format!("a = [1]\na << a\n{code}"), code, message);
    }
}

#[test]
fn many_levels() {
    let source = "a = [1]\nfor _ in 1..200_000\n  a = [a]\nend\nputs \"конец\"";
    check(source, "конец\n");
}

#[test]
fn for_over_an_array() {
    check("for n in [5, 2, 8]\n  puts n\nend", "5\n2\n8\n");
    check(
        "def items : Array(Int)\n  puts \"items\"\n  [1, 2]\nend\nfor n in items\n  puts n\nend",
        "items\n1\n2\n",
    );
    check(
        "n = 10\nfor n in [1, 2]\n  puts n\n  n = 5\nend\nputs n",
        "1\n2\n10\n",
    );
    check(
        "for n in [1, 2, 3]\n  next if n == 1\n  puts n\n  break if n == 2\nend",
        "2\n",
    );
    check_panic(
        "x = 5\nfor n in x\nend",
        "x",
        "`for` обходит диапазон, массив, `Hash` или `Set`, а это `Int`",
    );
}
